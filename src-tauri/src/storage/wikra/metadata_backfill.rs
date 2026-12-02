use std::collections::BTreeMap;

use crate::dto::wikra::*;
use crate::vault_config::same_path;

use super::documents::{Catalog, file_stem, filename_date, inferred_type};
use super::markdown::{FrontmatterInsertion, Markdown, line_ending};
use super::organize::edit_ops::{Action, PreparedOp};
use super::*;

const STAGE: &str = "vault_metadata";

struct SuggestionPlan {
    frontmatter: FrontmatterInsertion,
    suggestions: Vec<MetadataFieldSuggestionDto>,
    notes: Vec<&'static str>,
}

impl SuggestionPlan {
    fn inspect(
        config: &VaultConfig,
        path: &str,
        body: &str,
        parsed: &Markdown,
    ) -> Result<Self, &'static str> {
        let frontmatter = FrontmatterInsertion::inspect(body, parsed)?;
        let mut suggestions = Vec::new();
        let mut notes = Vec::new();
        for (field, alias, value, reason, manual) in [
            (
                MetadataField::Type,
                "doctype",
                inferred_type(config, path),
                "根据所在文件夹自动识别类型",
                "未自动填写类型（该文件夹含多种笔记）",
            ),
            (
                MetadataField::Created,
                "createdat",
                filename_date(path),
                "从文件名开头的日期提取",
                "未自动填写日期（文件名不含日期）",
            ),
        ] {
            if !frontmatter.keys.contains(field.key()) && !frontmatter.keys.contains(alias) {
                if let Some(value) = value {
                    suggestions.push(MetadataFieldSuggestionDto {
                        field,
                        value: value.to_owned(),
                        reason,
                    });
                } else {
                    notes.push(manual);
                }
            }
        }
        Ok(Self {
            frontmatter,
            suggestions,
            notes,
        })
    }
}

impl Storage {
    pub(crate) fn preview_vault_metadata(
        &self,
        scope: Option<&str>,
    ) -> Result<MetadataBackfillPreviewDto, StorageError> {
        let loaded = self.read_vault_config();
        let config = &loaded.config;
        let roots: Vec<String> = match scope {
            Some(scope) => {
                let path = normalize_path(scope)
                    .map_err(|_| invalid(STAGE, "请选择一个已配置的知识目录"))?;
                vec![
                    config
                        .wiki_roots
                        .iter()
                        .find(|root| same_path(root, &path))
                        .ok_or_else(|| invalid(STAGE, "请选择一个已配置的知识目录"))?
                        .clone(),
                ]
            }
            None => config.wiki_roots.clone(),
        };
        let mut view = MetadataBackfillPreviewDto {
            config_revision: loaded.revision,
            wiki_roots: config.wiki_roots.clone(),
            candidates: vec![],
            manual_only: vec![],
            skipped: vec![],
        };
        if loaded.status.needs_repair() || roots.is_empty() {
            return Ok(view);
        }
        let files = &self.workspace.files;
        let (mut entries, unreadable) = files
            .markdown_entries_scoped(config, Some(&roots))
            .map_err(|e| source_error(STAGE, e))?;
        entries.retain(|entry| {
            config.classify(&entry.relative_path) == Zone::Wiki
                && !config.is_meta_path(&entry.relative_path)
                && roots.iter().any(|root| in_dir(&entry.relative_path, root))
        });
        let catalog = Catalog::load_from(
            files,
            Some(&self.connection),
            config.clone(),
            entries,
            unreadable,
        )?;
        for doc in catalog.docs.into_iter().filter(|doc| doc.knowledge_page()) {
            let root = config.wiki_root(&doc.path).unwrap().to_owned();
            match SuggestionPlan::inspect(config, &doc.path, &doc.body, &doc.parsed) {
                Ok(plan) if !plan.suggestions.is_empty() => {
                    let after = plan.frontmatter.insert(
                        &doc.body,
                        plan.suggestions
                            .iter()
                            .map(|s| (s.field.key(), s.value.as_str())),
                    );
                    view.candidates.push(MetadataBackfillPageDto {
                        path: doc.path,
                        title: doc.title,
                        wiki_root: root,
                        expected_hash: revision_hash(doc.body.as_bytes()),
                        has_frontmatter: plan.frontmatter.has_frontmatter,
                        has_bom: plan.frontmatter.has_bom,
                        line_ending: if line_ending(&doc.body) == "\r\n" {
                            "crlf"
                        } else {
                            "lf"
                        },
                        has_comments_or_custom_fields: plan
                            .frontmatter
                            .has_comments_or_custom_fields,
                        suggestions: plan.suggestions,
                        missing_manual_notes: plan.notes,
                        before_head: head(&doc.body, doc.parsed.content_start),
                        after_head: head(
                            &after,
                            doc.parsed.content_start + after.len() - doc.body.len(),
                        ),
                    });
                }
                Ok(plan) if !plan.notes.is_empty() => {
                    view.manual_only.push(MetadataManualPageDto {
                        path: doc.path,
                        title: doc.title,
                        wiki_root: root,
                        notes: plan.notes,
                    })
                }
                Ok(_) => (),
                Err(reason) => {
                    let (label, detail) = match reason {
                        "unclosed_block" => {
                            ("有未闭合的语法块", "请先检查页头属性、代码块或保护标记")
                        }
                        "managed_false" => (
                            "已设为手动维护",
                            "页头设置了 wikra-managed: false，由你手动维护",
                        ),
                        _ => ("元信息结构较复杂", "请手工编辑以保留现有 YAML 结构"),
                    };
                    view.skipped.push(MetadataSkippedPageDto {
                        path: doc.path,
                        title: doc.title,
                        wiki_root: root,
                        reason_kind: reason,
                        reason_label: label,
                        detail,
                    });
                }
            }
        }
        Ok(view)
    }

    pub(crate) fn apply_vault_metadata(
        &mut self,
        config_revision: &str,
        selections: &[MetadataBackfillSelectionDto],
    ) -> Result<MetadataBackfillApplyResultDto, StorageError> {
        let capture = self.capture_dir();
        let files = &self.workspace.files;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| database_error(STAGE, None, e))?;
        let read_config = |conn: &Connection| LoadedVaultConfig::load(files, Some(conn), &capture);
        let loaded = read_config(&tx);
        if loaded.revision != config_revision || loaded.status.needs_repair() {
            return Err(conflict(STAGE, "文件夹设置已变化，请重新扫描"));
        }
        let config = &loaded.config;
        let mut requested = BTreeMap::new();
        for selection in selections {
            let path =
                normalize_path(&selection.path).map_err(|_| page_changed(&selection.path))?;
            if config.is_meta_path(&path) || config.classify(&path) != Zone::Wiki {
                return Err(page_changed(&path));
            }
            let (_, hash, fields) = requested
                .entry(path.to_lowercase())
                .or_insert_with(|| (path.clone(), selection.expected_hash.as_str(), Vec::new()));
            if *hash != selection.expected_hash {
                return Err(page_changed(&path));
            }
            fields.extend_from_slice(&selection.fields);
        }
        let mut edits = Vec::new();
        let mut seen = HashSet::new();
        for (path, hash, selected) in requested.into_values() {
            let edit = MarkdownEdit::load_in(files, &path, false, STAGE, config, |zone| {
                zone == Zone::Wiki
            })
            .map_err(|_| page_changed(&path))?;
            if config.is_meta_path(&edit.key)
                || is_capture(&tx, &edit.key)
                || ensure_editable(&tx, &edit.key, STAGE).is_err()
                || !seen.insert(edit.key.to_lowercase())
            {
                return Err(page_changed(&path));
            }
            let body = edit.before.as_deref().unwrap();
            if revision_hash(body.as_bytes()) != hash {
                return Err(page_changed(&path));
            }
            let parsed = Markdown::parse(body);
            let Ok(plan) = SuggestionPlan::inspect(config, &edit.key, body, &parsed) else {
                return Err(page_changed(&path));
            };
            let fields: Vec<_> = plan
                .suggestions
                .into_iter()
                .filter(|s| selected.contains(&s.field))
                .map(|s| (s.field.key().to_owned(), s.value))
                .collect();
            if fields.is_empty() {
                continue;
            }
            let title = parsed
                .value("title")
                .or(parsed.title.as_deref())
                .unwrap_or_else(|| file_stem(&edit.key))
                .to_owned();
            let after = plan.frontmatter.insert(
                body,
                fields
                    .iter()
                    .map(|(field, value)| (field.as_str(), value.as_str())),
            );
            let op = PreparedOp::new(
                edit.key.clone(),
                title,
                Some(hash.into()),
                Action::FillFrontmatter { fields },
            );
            edits.push((edit, op, after));
        }
        let updated_count = edits.len();
        if updated_count == 0 {
            return Ok(MetadataBackfillApplyResultDto {
                changeset: None,
                updated_count,
            });
        }
        let latest = read_config(&tx);
        if latest.revision != config_revision || latest.config != *config {
            return Err(conflict(STAGE, "文件夹设置已变化，请重新扫描"));
        }
        let id = Self::commit_metadata_batch(tx, edits)?;
        Ok(MetadataBackfillApplyResultDto {
            changeset: Some(self.changeset(&id)?),
            updated_count,
        })
    }
}

fn page_changed(path: &str) -> StorageError {
    error(
        "VERSION_CONFLICT",
        STAGE,
        None,
        true,
        format!("页面「{path}」刚被修改过，请点「重新扫描」后再试"),
        "",
    )
}

fn head(body: &str, metadata_end: usize) -> String {
    let end = body[metadata_end..]
        .match_indices('\n')
        .nth(11)
        .map_or(body.len(), |(offset, _)| metadata_end + offset + 1);
    body[..end].to_owned()
}
