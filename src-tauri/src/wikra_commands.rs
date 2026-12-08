use tauri::{Emitter, Manager, WebviewWindow, async_runtime};

use crate::capture_commands::{with_workspace, workspace_for_session};
use crate::dto::AppError;
use crate::dto::wikra::*;
use crate::storage::wikra::inbox::{CompileMode, prepare_clip};
use crate::storage::wikra::organize::{ModelAccess, generate_teachback, local_teachback};
use crate::storage::{Storage, StorageError};

mod buffer_worker;

pub(crate) use buffer_worker::{
    buffer_runtime_status, clear_buffer_error_if_empty, init_buffer_worker, stop_buffer_worker,
    wake_active_buffer, wake_buffer,
};

type CommandResult<T> = Result<T, AppError>;

const STAGE: &str = "wikra";

async fn blocking<T: Send + 'static>(
    action: impl FnOnce() -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    async_runtime::spawn_blocking(action).await.map_err(|_| {
        AppError::from_message("CANCELLED", STAGE, true, "知识库操作中断，请刷新后重试")
    })?
}

pub(crate) async fn read_workspace<T: Send + 'static>(
    window: WebviewWindow,
    session: String,
    action: impl FnOnce(&mut Storage) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    let workspace = workspace_for_session(window.clone(), session.clone()).await?;
    let result = blocking(move || workspace.with_storage(action)).await;
    workspace_for_session(window, session).await?;
    result
}

#[tauri::command]
pub(crate) async fn get_vault_config(
    window: WebviewWindow,
    session: String,
) -> CommandResult<VaultConfigStateDto> {
    read_workspace(window, session, |storage| Ok(storage.get_vault_config()?)).await
}

#[tauri::command]
pub(crate) async fn scan_vault_mapping(
    window: WebviewWindow,
    session: String,
    draft_excludes: Vec<String>,
    inspect_dirs: Option<Vec<String>>,
) -> CommandResult<VaultMappingScanDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.scan_vault_mapping(&draft_excludes, inspect_dirs.as_deref())?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_vault_config(
    window: WebviewWindow,
    session: String,
    expected_revision: String,
    config: VaultConfigDto,
) -> CommandResult<VaultConfigStateDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.save_vault_config(&expected_revision, config.0)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn preview_vault_metadata(
    window: WebviewWindow,
    session: String,
    scope: Option<String>,
) -> CommandResult<MetadataBackfillPreviewDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.preview_vault_metadata(scope.as_deref())?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn apply_vault_metadata(
    window: WebviewWindow,
    session: String,
    config_revision: String,
    selections: Vec<MetadataBackfillSelectionDto>,
) -> CommandResult<MetadataBackfillApplyResultDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.apply_vault_metadata(&config_revision, &selections)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_library_tree(
    window: WebviewWindow,
    session: String,
) -> CommandResult<LibraryTreeDto> {
    read_workspace(window, session, |storage| Ok(storage.list_library_tree()?)).await
}

#[tauri::command]
pub(crate) async fn get_wikra_overview(
    window: WebviewWindow,
    session: String,
) -> CommandResult<WikraOverviewDto> {
    read_workspace(window, session, |storage| Ok(storage.get_wikra_overview()?)).await
}

#[tauri::command]
pub(crate) async fn read_document_detail(
    window: WebviewWindow,
    session: String,
    relative_path: String,
) -> CommandResult<DocumentDetailDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.read_document_detail(&relative_path)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_markdown_document(
    window: WebviewWindow,
    session: String,
    relative_path: String,
    expected_hash: String,
    body: String,
) -> CommandResult<DocumentDetailDto> {
    let app = window.app_handle().clone();
    let prefs = crate::settings::settings_path(&app)
        .and_then(|path| crate::settings::read(&path))
        .unwrap_or_default();
    let (key, wake) = with_workspace(window.clone(), session.clone(), move |storage| {
        let (key, changed_notes) =
            storage.save_markdown_document_with_notes(&relative_path, &expected_hash, &body)?;
        let mut wake = false;
        if !changed_notes.is_empty() && prefs.auto_sync_memory {
            let memory = crate::m2_commands::memory_config(storage)
                .ok()
                .flatten()
                .filter(|config| {
                    config.enabled && (config.sync_resources || config.commit_memories)
                });
            if let Some(memory) = memory {
                for note_id in &changed_notes {
                    if storage.enqueue_note_jobs(note_id, Some(&memory), true)? {
                        wake = true;
                    }
                }
            }
        }
        Ok((key, wake))
    })
    .await?;
    if wake {
        crate::m2_commands::wake_organize_worker(&app);
    }
    read_document_detail(window, session, key).await
}

#[tauri::command]
pub(crate) async fn create_markdown_document(
    window: WebviewWindow,
    session: String,
    relative_path: String,
    initial_body: String,
) -> CommandResult<DocumentDetailDto> {
    let key = with_workspace(window.clone(), session.clone(), move |storage| {
        Ok(storage.create_markdown_document(&relative_path, &initial_body)?)
    })
    .await?;
    read_document_detail(window, session, key).await
}

#[tauri::command]
pub(crate) async fn append_human_understanding(
    window: WebviewWindow,
    session: String,
    relative_path: String,
    insight_text: String,
) -> CommandResult<DocumentDetailDto> {
    let key = with_workspace(window.clone(), session.clone(), move |storage| {
        Ok(storage.append_human_understanding(&relative_path, &insight_text)?)
    })
    .await?;
    read_document_detail(window, session, key).await
}

#[tauri::command]
pub(crate) async fn list_inbox_items(
    window: WebviewWindow,
    session: String,
) -> CommandResult<Vec<InboxItemSummaryDto>> {
    read_workspace(window, session, |storage| Ok(storage.list_inbox_items()?)).await
}

#[tauri::command]
pub(crate) async fn get_inbox_item(
    window: WebviewWindow,
    session: String,
    id: String,
) -> CommandResult<InboxItemDetailDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.open_inbox_item(&id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn ingest_inbox_input(
    window: WebviewWindow,
    session: String,
    input: String,
    title_hint: Option<String>,
) -> CommandResult<InboxItemDetailDto> {
    workspace_for_session(window.clone(), session.clone()).await?;
    let clip = blocking(move || Ok(prepare_clip(input, title_hint)?)).await?;
    with_workspace(window, session, move |storage| {
        Ok(storage.create_inbox_item(clip)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn complete_inbox_stub(
    window: WebviewWindow,
    session: String,
    id: String,
    pasted_body: String,
) -> CommandResult<InboxItemDetailDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.complete_inbox_stub(&id, &pasted_body)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn toggle_inbox_paragraph(
    window: WebviewWindow,
    session: String,
    id: String,
    paragraph_id: String,
) -> CommandResult<InboxItemDetailDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.toggle_inbox_paragraph(&id, &paragraph_id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn compile_inbox_item(
    window: WebviewWindow,
    session: String,
    id: String,
    mode: String,
) -> CommandResult<InboxItemDetailDto> {
    let mode = CompileMode::parse(&mode)?;
    if mode == CompileMode::Archive {
        return with_workspace(window, session, move |storage| {
            Ok(storage.archive_inbox_item(&id)?)
        })
        .await;
    }
    let item_id = id.clone();
    let prepare = read_workspace(window.clone(), session.clone(), move |storage| {
        let Some(item) = storage.prepare_inbox_compile(&item_id, mode)? else {
            return Ok(None);
        };
        let model = ModelAccess::load(storage)?.ok_or_else(|| {
            AppError::invalid("wikra_inbox", "请先在设置中配置并启用模型，再整理原文")
        })?;
        let context = storage.prepare_compilation(&item.sources)?;
        Ok(Some((item, model, context)))
    })
    .await?;
    let Some((item, model, context)) = prepare else {
        return read_workspace(window, session, move |storage| Ok(storage.inbox_item(&id)?)).await;
    };
    let (item, alias, output) = blocking(move || {
        let output = model.compile(context, &item.sources, false)?;
        Ok((item, model.alias, output))
    })
    .await?;
    with_workspace(window, session, move |storage| {
        Ok(storage.apply_inbox_compilation(&item, &alias, output)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn reorganize_raw_document(
    window: WebviewWindow,
    session: String,
    relative_path: String,
    force: Option<bool>,
) -> CommandResult<CompileSummaryDto> {
    let force = force.unwrap_or(false);
    let app = window.app_handle().clone();
    let preferences = crate::settings::settings_path(&app)
        .and_then(|path| crate::settings::read(&path))
        .map_err(|_| {
            AppError::from_message(
                "SETTINGS_FAILED",
                STAGE,
                true,
                "无法读取发送原文的设置，请检查设置后重试",
            )
        })?;
    let (source, model, context) =
        read_workspace(window.clone(), session.clone(), move |storage| {
            let source = storage.prepare_raw_reorganization(
                &relative_path,
                preferences.allow_note_fulltext_to_model,
            )?;
            let model = ModelAccess::load(storage)?.ok_or_else(|| {
                AppError::invalid("wikra_organize", "请先在设置中配置并启用模型，再整理原文")
            })?;
            let context = storage.prepare_compilation(std::slice::from_ref(&source))?;
            Ok((source, model, context))
        })
        .await?;
    let (source, alias, output) = blocking(move || {
        let output = model.compile(context, std::slice::from_ref(&source), force)?;
        Ok((source, model.alias, output))
    })
    .await?;
    let (changeset, summary) = with_workspace(window, session, move |storage| {
        Ok(storage.apply_raw_compilation(&source, &alias, output, force)?)
    })
    .await?;
    let _ = app.emit_to(
        "main",
        "wikra-organize-finished",
        serde_json::json!({
            "changesetId": changeset.id,
            "compileSummary": summary,
            "quietOrganize": preferences.quiet_organize,
            "manual": true,
            "summary": None::<String>,
        }),
    );
    Ok(summary)
}

#[tauri::command]
pub(crate) async fn promote_raw_to_wiki(
    window: WebviewWindow,
    session: String,
    relative_path: String,
    title: Option<String>,
) -> CommandResult<DocumentDetailDto> {
    let key = with_workspace(window.clone(), session.clone(), move |storage| {
        Ok(storage.promote_raw_to_wiki(&relative_path, title.as_deref())?)
    })
    .await?;
    read_document_detail(window, session, key).await
}

#[tauri::command]
pub(crate) async fn list_organize_overview(
    window: WebviewWindow,
    session: String,
) -> CommandResult<OrganizeOverviewDto> {
    let app = window.app_handle().clone();
    let (mut overview, workspace) = read_workspace(window, session, |storage| {
        Ok((
            storage.list_organize_overview()?,
            storage.workspace_handle(),
        ))
    })
    .await?;
    let (organizing, error) = buffer_runtime_status(&app, &workspace);
    overview.buffer_organizing = organizing;
    overview.buffer_error = if overview.buffer_queue.is_empty() || organizing {
        None
    } else {
        error.or(overview.buffer_error)
    };
    Ok(overview)
}

async fn update_buffer(
    window: WebviewWindow,
    session: String,
    explicit: bool,
    action: impl FnOnce(&mut Storage) -> Result<(), StorageError> + Send + 'static,
) -> CommandResult<OrganizeOverviewDto> {
    let app = window.app_handle().clone();
    let (workspace, seconds, empty) =
        with_workspace(window.clone(), session.clone(), move |storage| {
            action(storage)?;
            let empty = storage.list_organize_overview()?.buffer_queue.is_empty();
            Ok((
                storage.workspace_handle(),
                storage.buffer_seconds_left()?,
                empty,
            ))
        })
        .await?;
    clear_buffer_error_if_empty(&app, &workspace, empty);
    wake_buffer(&app, workspace, seconds, explicit);
    list_organize_overview(window, session).await
}

#[tauri::command]
pub(crate) async fn cancel_buffer_item(
    window: WebviewWindow,
    session: String,
    item_id: String,
) -> CommandResult<OrganizeOverviewDto> {
    update_buffer(window, session, false, move |storage| {
        storage.cancel_buffer_item(&item_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn flush_buffer_now(
    window: WebviewWindow,
    session: String,
) -> CommandResult<OrganizeOverviewDto> {
    update_buffer(window, session, true, |storage| storage.flush_buffer_now()).await
}

#[tauri::command]
pub(crate) async fn revert_changeset(
    window: WebviewWindow,
    session: String,
    changeset_id: String,
) -> CommandResult<RevertChangesetResultDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.revert_changeset(&changeset_id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_changeset_detail(
    window: WebviewWindow,
    session: String,
    changeset_id: String,
) -> CommandResult<ChangesetDetailDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.get_changeset_detail(&changeset_id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn decide_review(
    window: WebviewWindow,
    session: String,
    changeset_id: String,
    path: String,
    decision: ReviewDecision,
) -> CommandResult<ChangesetItemDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.decide_review(&changeset_id, &path, decision)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn run_structure_lint(
    window: WebviewWindow,
    session: String,
) -> CommandResult<LintReportDto> {
    read_workspace(window, session, |storage| Ok(storage.run_structure_lint()?)).await
}

#[tauri::command]
pub(crate) async fn apply_lint_fix(
    window: WebviewWindow,
    session: String,
    finding_ids: Vec<String>,
) -> CommandResult<LintFixResultDto> {
    with_workspace(window, session, move |storage| {
        Ok(storage.apply_lint_fix(&finding_ids)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn undismiss_suggestion(
    window: WebviewWindow,
    session: String,
    suggestion_id: String,
) -> CommandResult<()> {
    with_workspace(window, session, move |storage| {
        Ok(storage.undismiss_suggestion(&suggestion_id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn preview_semantic_lint(
    window: WebviewWindow,
    session: String,
    scope: SemanticLintScope,
) -> CommandResult<SemanticLintPreviewDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.preview_semantic_lint(&scope)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn run_semantic_lint(
    window: WebviewWindow,
    session: String,
    scope: SemanticLintScope,
) -> CommandResult<Vec<LintFindingDto>> {
    let (plan, model) = read_workspace(window.clone(), session.clone(), move |storage| {
        let plan = storage.prepare_semantic_lint(&scope)?;
        let model = if plan.needs_model() {
            Some(ModelAccess::load(storage)?.ok_or_else(|| {
                AppError::invalid(
                    "wikra_lint",
                    "请先在设置中配置并启用模型，再运行 AI 查重与找矛盾",
                )
            })?)
        } else {
            None
        };
        Ok((plan, model))
    })
    .await?;
    let workspace = workspace_for_session(window.clone(), session.clone()).await?;
    let (plan, findings) = blocking(move || {
        let findings = if let Some(model) = model {
            workspace.with_storage(|storage| plan.verify_scope(storage))?;
            plan.run(&model)?
        } else {
            Vec::new()
        };
        Ok((plan, findings))
    })
    .await?;
    with_workspace(window, session, move |storage| {
        Ok(storage.finish_semantic_lint(plan, findings)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn escalate_lint_to_conflict(
    window: WebviewWindow,
    session: String,
    finding_id: String,
) -> CommandResult<crate::dto::ConflictDto> {
    with_workspace(window, session, move |storage| {
        storage.escalate_lint_to_conflict(&finding_id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn resolve_wikilink(
    window: WebviewWindow,
    session: String,
    from_path: String,
    target: String,
) -> CommandResult<WikilinkResolutionDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.resolve_wikilink(&from_path, &target)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_citation_context(
    window: WebviewWindow,
    session: String,
    page_path: String,
    ref_label: String,
) -> CommandResult<CitationContextDto> {
    read_workspace(window, session, move |storage| {
        Ok(storage.read_citation_context(&page_path, &ref_label)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_agent_integration(
    window: WebviewWindow,
    session: String,
) -> CommandResult<AgentIntegrationDto> {
    read_workspace(window, session, |storage| {
        Ok(storage.get_agent_integration()?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_mcp_raw_allow(
    window: WebviewWindow,
    session: String,
    folders: Vec<String>,
) -> CommandResult<Vec<String>> {
    with_workspace(window, session, move |storage| {
        Ok(storage.set_mcp_raw_allow(&folders)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn export_vault_skill(
    window: WebviewWindow,
    session: String,
) -> CommandResult<ExportSkillResultDto> {
    with_workspace(window, session, |storage| Ok(storage.export_vault_skill()?)).await
}

#[tauri::command]
pub(crate) async fn test_mcp_stdio(
    window: WebviewWindow,
    session: String,
) -> CommandResult<McpTestResultDto> {
    read_workspace(window, session, |storage| Ok(storage.test_mcp_stdio())).await
}

#[tauri::command]
pub(crate) async fn dismiss_suggestion(
    window: WebviewWindow,
    session: String,
    suggestion_id: String,
) -> CommandResult<()> {
    with_workspace(window, session, move |storage| {
        Ok(storage.dismiss_suggestion(&suggestion_id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn teachback_turn(
    window: WebviewWindow,
    session: String,
    page_path: String,
    step: i64,
    user_answer: Option<String>,
) -> CommandResult<TeachbackTurnDto> {
    if !(1..=3).contains(&step) {
        return Err(AppError::invalid(
            "wikra_teachback",
            "回忆步骤必须为 1、2 或 3",
        ));
    }
    let step = step as u8;
    let (page, model) = read_workspace(window.clone(), session.clone(), move |storage| {
        let page = storage.read_document_detail(&page_path)?;
        if page.zone != crate::vault_config::Zone::Wiki
            || storage.loaded_vault().config.is_meta_path(&page.path)
        {
            return Err(AppError::invalid("wikra_teachback", "请选择知识页开始回忆"));
        }
        Ok((page, ModelAccess::load(storage)?))
    })
    .await?;
    let answer = user_answer
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let Some(model) = model else {
        return Ok(local_teachback(&page, step, answer));
    };
    let answer = answer.map(str::to_owned);
    let workspace = workspace_for_session(window.clone(), session.clone()).await?;
    let result = blocking(move || {
        workspace.with_storage(|storage| {
            if !storage.vault_policy_current() || !storage.allows_model_source(&page.path) {
                return Err(AppError::from_message(
                    "VERSION_CONFLICT",
                    "wikra_teachback",
                    true,
                    "回忆材料的目录权限已变更",
                ));
            }
            Ok(())
        })?;
        generate_teachback(&model, &page, step, answer.as_deref())
    })
    .await;
    workspace_for_session(window, session).await?;
    result
}

#[tauri::command]
pub(crate) async fn save_answer_to_wiki(
    window: WebviewWindow,
    session: String,
    conversation_id: String,
    message_id: String,
    target_path: Option<String>,
    title: Option<String>,
) -> CommandResult<DocumentDetailDto> {
    let key = with_workspace(window.clone(), session.clone(), move |storage| {
        Ok(storage.save_answer_to_wiki(
            &conversation_id,
            &message_id,
            target_path.as_deref(),
            title.as_deref(),
        )?)
    })
    .await?;
    read_document_detail(window, session, key).await
}

#[tauri::command]
pub(crate) async fn global_search(
    window: WebviewWindow,
    session: String,
    query: String,
    limit: Option<i64>,
) -> CommandResult<Vec<GlobalSearchHitDto>> {
    let limit = usize::try_from(limit.unwrap_or(50))
        .map_err(|_| AppError::invalid("wikra_search", "搜索结果条数必须为非负整数"))?;
    read_workspace(window, session, move |storage| {
        Ok(storage.global_search(&query, limit)?)
    })
    .await
}
