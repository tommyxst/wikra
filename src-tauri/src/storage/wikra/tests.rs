use serde_json::json;

use crate::workspace::{LEGACY_STATE_DIR, STANDARD_CAPTURE_DIR, STATE_DIR};

use super::super::tests::TestDir;
use super::inbox::{CompileMode, prepare_clip};
use super::organize::edit_ops::fixture_output;
use super::organize::{
    CaptureMode, CompilationOutput, ModelAccess, Source, generate_teachback, local_teachback,
};
use super::*;

pub(super) fn standard_vault(dir: &TestDir) -> Storage {
    let mut storage = Storage::open(&dir.0, Path::new(STANDARD_CAPTURE_DIR), STATE_DIR).unwrap();
    storage.init_standard_vault().unwrap();
    storage
}

fn fixture_response(
    title: &str,
    target: Option<&str>,
    points: &[(usize, &str)],
) -> serde_json::Value {
    let points: Vec<_> = points.iter()
        .map(|(source, quote)| json!({ "source": format!("s{source}"), "quote": quote, "text": format!("要点：{quote}") }))
        .collect();
    let units: Vec<_> = points.iter().map(|point| &point["source"]).collect();
    let (target, op) = if let Some(target) = target {
        (
            json!(target),
            json!({"op":"append_section","page":"p1","heading":title,"claims":points}),
        )
    } else {
        (
            json!({"new":{"type":"entity","title":title}}),
            json!({"op":"create_page","page":"n1","lead":"","sections":[{"heading":"要点","claims":points}]}),
        )
    };
    json!({"routes":[{"units":units,"target":target,"relation":"extends","why":""}],"summary":"整理摘要","ops":[op]})
}

fn compiled_output(
    storage: &mut Storage,
    sources: &[Source],
    title: &str,
    target: Option<&str>,
    points: &[(usize, &str)],
) -> CompilationOutput {
    let context = storage.prepare_compilation(sources).unwrap();
    fixture_output(context, sources, fixture_response(title, target, points))
}

#[test]
fn initializes_standard_vault_without_replacing_existing_schema() {
    let dir = TestDir::new();
    let schema = dir.0.join("SCHEMA.md");
    fs::write(&schema, "# 自定义管理规则").unwrap();
    let storage = standard_vault(&dir);
    storage
        .workspace_files()
        .initialize_standard_layout()
        .unwrap();
    assert_eq!(fs::read_to_string(schema).unwrap(), "# 自定义管理规则");
    assert_eq!(storage.capture_dir(), "raw/notes");
    for subdir in ["decisions", "concepts", "syntheses", "entities"] {
        assert!(dir.0.join("wiki").join(subdir).is_dir());
    }
    assert!(dir.0.join("raw/clips").is_dir());
    assert!(dir.0.join(".wikra/state.sqlite").is_file());
    assert!(dir.0.join(".wikra/config.json").is_file());

    let fresh = TestDir::new();
    standard_vault(&fresh);
    assert!(
        fs::read_to_string(fresh.0.join("SCHEMA.md"))
            .unwrap()
            .contains("Wikra")
    );
}

#[test]
fn opens_existing_obsidian_vault_without_creating_default_raw_dir() {
    let dir = TestDir::new();
    fs::create_dir(dir.0.join(".obsidian")).unwrap();
    fs::write(dir.0.join("Existing.md"), "# Obsidian 知识页").unwrap();
    let storage = Storage::open(&dir.0, Path::new("daily"), STATE_DIR).unwrap();
    assert_eq!(storage.raw_dir(), "raw");
    assert_eq!(storage.list_library_tree().unwrap().raw_dir, "raw");
    assert!(!dir.0.join("raw").exists());

    storage
        .connection
        .execute(
            "INSERT INTO workspace_settings VALUES ('raw_dir', '.wikra/sources')",
            [],
        )
        .unwrap();
    drop(storage);
    let reopened = Storage::open(&dir.0, Path::new("daily"), STATE_DIR).unwrap();
    assert_eq!(reopened.raw_dir(), "raw");
    assert!(!dir.0.join("raw").exists());
}

#[test]
fn custom_raw_dir_persists_and_uses_existing_obsidian_files_in_place() {
    let dir = TestDir::new();
    let raw_dir = "00-Raw/sources";
    let source = "00-Raw/sources/evidence.md";
    let source_body = "# 采样记录\n\n极光观测原始数据";
    let page = "Topics/summary.md";
    let old_raw = "raw/legacy.md";
    fs::create_dir_all(dir.0.join(raw_dir)).unwrap();
    fs::create_dir_all(dir.0.join("Topics").join(raw_dir)).unwrap();
    fs::write(dir.0.join(source), source_body).unwrap();
    fs::write(dir.0.join("Topics").join(source), "# 同名知识页").unwrap();
    fs::write(
        dir.0.join(page),
        format!("# 极光观测\n\n参考原文[^s1]\n\n[^s1]: [[{source}|数据]] —— “采样记录”"),
    )
    .unwrap();

    let mut storage = Storage::open(&dir.0, Path::new("daily"), STATE_DIR).unwrap();
    assert_eq!(
        storage.read_document_detail(page).unwrap().zone,
        Zone::Human
    );
    assert!(
        storage
            .global_search("极光观测", 20)
            .unwrap()
            .iter()
            .any(|hit| hit.target_path == page && hit.kind_label == "人工")
    );
    let old_clip = storage
        .create_inbox_item(prepare_clip("极光观测旧收藏".into(), Some("旧收藏".into())).unwrap())
        .unwrap()
        .summary
        .raw_path;
    fs::write(dir.0.join(old_raw), "# 旧有原始文件").unwrap();

    let (updated_raw, capture_dir) = storage
        .set_workspace_dirs(Path::new(r"00-Raw\sources"), None)
        .unwrap();
    assert_eq!(updated_raw, raw_dir);
    assert_eq!(capture_dir, "daily");
    let loaded = storage.loaded_vault();
    let mut config = loaded.config;
    config.wiki_roots = vec!["Topics".into()];
    config.clips_dir = format!("{raw_dir}/clips");
    storage.save_vault_config(&loaded.revision, config).unwrap();
    let clip = storage
        .create_inbox_item(prepare_clip("极光观测新收藏".into(), Some("新收藏".into())).unwrap())
        .unwrap()
        .summary
        .raw_path;
    assert!(clip.starts_with("00-Raw/sources/clips/"));
    assert_eq!(
        fs::read_to_string(dir.0.join(&clip)).unwrap(),
        "极光观测新收藏"
    );
    drop(storage);

    let mut storage = Storage::open(&dir.0, Path::new("daily"), STATE_DIR).unwrap();
    assert_eq!(storage.read_document_detail(page).unwrap().zone, Zone::Wiki);
    assert_eq!(storage.raw_dir(), raw_dir);
    let tree = storage.list_library_tree().unwrap();
    assert_eq!(tree.raw_dir, raw_dir);
    assert!(
        tree.raw_files
            .iter()
            .any(|doc| doc.path == source && doc.kind == "note")
    );
    for path in [&old_clip, &clip] {
        assert!(
            tree.raw_files
                .iter()
                .any(|doc| &doc.path == path && doc.kind == "clip")
        );
    }
    assert_eq!(
        storage.read_document_detail(page).unwrap().citations[0].raw_path,
        source
    );
    for path in [source, old_clip.as_str()] {
        assert_eq!(
            storage
                .append_human_understanding(path, "人工理解")
                .unwrap_err()
                .code,
            "INVALID_INPUT",
        );
    }
    assert_eq!(fs::read_to_string(dir.0.join(source)).unwrap(), source_body);
    assert_eq!(
        fs::read_to_string(dir.0.join(old_raw)).unwrap(),
        "# 旧有原始文件"
    );
    assert_eq!(
        fs::read_to_string(dir.0.join(&old_clip)).unwrap(),
        "极光观测旧收藏"
    );
    assert!(!dir.0.join(raw_dir).join("legacy.md").exists());

    let hits = storage.global_search("极光观测", 20).unwrap();
    for (path, kind) in [
        (page, "wiki"),
        (source, "raw"),
        (&old_clip, "raw"),
        (&clip, "raw"),
    ] {
        assert!(
            hits.iter()
                .any(|hit| hit.target_path == path && hit.kind == kind),
            "{path}"
        );
    }
}

#[test]
fn rejects_raw_dirs_outside_document_scope() {
    let dir = TestDir::new();
    let root = dir.0.join("workspace");
    fs::create_dir(&root).unwrap();
    let mut storage = Storage::open(&root, Path::new("daily"), STATE_DIR).unwrap();
    for path in [
        Path::new(""),
        Path::new("."),
        Path::new(".."),
        Path::new("../outside"),
        Path::new("folder/../raw"),
        dir.0.as_path(),
        root.as_path(),
        Path::new(".wikra"),
        Path::new(".flash-marking-down"),
        Path::new("nested/.WiKrA/sources"),
        Path::new("invalid?/sources"),
    ] {
        assert!(storage.set_workspace_dirs(path, None).is_err(), "{path:?}");
    }
    assert_eq!(storage.raw_dir(), "raw");
    assert!(!root.join("raw").exists());
    assert!(!root.join("nested").exists());
    assert!(!dir.0.join("outside").exists());
}

#[test]
fn migrates_v1_v2_v5_and_v6_in_place_and_reopens_legacy_state() {
    for version in [1, 2, 5, 6] {
        let dir = TestDir::new();
        let old_state = dir.0.join(LEGACY_STATE_DIR);
        fs::create_dir(&old_state).unwrap();
        let conn = Connection::open(old_state.join("state.sqlite")).unwrap();
        conn.execute_batch(super::super::SCHEMA).unwrap();
        conn.execute_batch(
            "INSERT INTO workspace_settings VALUES ('id','legacy-id');
             INSERT INTO drafts VALUES ('draft','旧版草稿',3,3,'2026-11-26T08:00:00Z');",
        )
        .unwrap();
        if version == 2 {
            conn.execute_batch("CREATE TABLE search_documents (
                relative_path TEXT PRIMARY KEY, captured_at TEXT, revision TEXT NOT NULL, body TEXT NOT NULL);
                CREATE TABLE search_status (id INTEGER PRIMARY KEY, generation INTEGER NOT NULL, skipped INTEGER NOT NULL);").unwrap();
        }
        if version >= 5 {
            conn.execute_batch(search::SCHEMA).unwrap();
            conn.execute_batch(super::super::NOTES_SCHEMA).unwrap();
            conn.execute_batch(wiki::SCHEMA).unwrap();
            conn.execute_batch(m2_answer::SCHEMA).unwrap();
        }
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        drop(conn);

        for _ in 0..2 {
            let storage = Storage::open(&dir.0, Path::new("old-notes"), STATE_DIR).unwrap();
            assert_eq!(storage.workspace_id(), "legacy-id");
            assert_eq!(
                storage.load_draft("draft").unwrap().unwrap().body,
                "旧版草稿"
            );
            let version: i64 = storage
                .connection
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, 8);
            for name in [
                "inbox_items",
                "inbox_paragraphs",
                "wikra_changesets",
                "capture_buffer_queue",
                "dismissed_suggestions",
                "dismissed_graph_gaps",
            ] {
                assert!(table_exists(&storage.connection, name).unwrap(), "{name}");
            }
            assert!(!dir.0.join(STATE_DIR).exists());
        }
    }
}

#[test]
fn library_and_detail_unify_registered_raw_and_wiki_markdown() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let article = storage
        .create_inbox_item(
            prepare_clip("原始引文\n\n次段".to_owned(), Some("网页原文".into())).unwrap(),
        )
        .unwrap();
    storage
        .create_markdown_document("wiki/entities/Subject.md", "# 实体\n")
        .unwrap();
    let body = format!(
        r#"---
title: "续传: 决策"
type: decision
aliases: ['恢复,别名', "另一个"]
tags:
  - 播放
  - wikra-core
updated: 2026-11-26
fmd_pending_conflicts: [legacy-id]
wikra_pending_conflicts:
  - "待复核"
---
# 运行时标题
## 正常章节

- [ ] 复核结论
  2. [X] 原文已确认

引用[^s1]。关联 [[wiki/entities/Subject|对象]]。

~~~
## 代码示例
- [ ] 忽略
[[不存在]]
~~~

<!-- fmd-protect:start -->
## 我的理解

人工内容。
<!-- fmd-protect:end -->

[^s1]: [[{}#段落|原文标题]] —— “原始引文”
"#,
        article.summary.raw_path
    );
    let decision = "wiki/decisions/Resume.md";
    storage.create_markdown_document(decision, &body).unwrap();
    storage.connection.execute(
        "INSERT INTO notes (id,request_id,source_id,relative_path,captured_at,content_hash,draft_id,draft_revision,body_hash,saved_at,updated_at)
         VALUES ('old','old','old','旧日记.md','2026-11-25','hash','quick-capture',1,'hash','2026-11-25','2026-11-25')",
        [],
    ).unwrap();
    fs::write(dir.0.join("旧日记.md"), "已登记的历史随手记").unwrap();
    fs::create_dir(dir.0.join(LEGACY_STATE_DIR)).unwrap();
    for dir_name in [STATE_DIR, LEGACY_STATE_DIR] {
        fs::write(dir.0.join(dir_name).join("secret.md"), "# internal").unwrap();
        fs::write(dir.0.join(dir_name).join("secret.png"), b"png").unwrap();
    }
    fs::write(dir.0.join("wiki/bad.md"), [0xff]).unwrap();

    let tree = storage.list_library_tree().unwrap();
    assert!(
        tree.raw_files
            .iter()
            .any(|doc| doc.path == "旧日记.md" && doc.kind == "note")
    );
    assert!(
        tree.raw_files
            .iter()
            .any(|doc| doc.path == article.summary.raw_path && doc.linked_page_paths == [decision])
    );
    assert!(tree.wiki_pages.iter().any(|doc| doc.path == decision
        && doc.wikra_core
        && doc.citation_count == 1
        && doc.pending_conflict_count == 2));
    assert!(
        !tree
            .wiki_pages
            .iter()
            .any(|doc| doc.path.contains("secret") || doc.path.contains("bad"))
    );
    let detail = storage.read_document_detail(decision).unwrap();
    assert_eq!(detail.title, "续传: 决策");
    assert_eq!(detail.kind, "wiki");
    assert_eq!(detail.updated_at.as_deref(), Some("2026-11-26"));
    assert_eq!(detail.aliases, ["恢复,别名", "另一个"]);
    assert_eq!(detail.outline, ["正常章节", "我的理解"]);
    assert_eq!(detail.tasks.len(), 2);
    assert!(!detail.tasks[0].done && detail.tasks[1].done);
    assert_eq!(
        body.lines().nth(detail.tasks[1].line_number - 1),
        Some(detail.tasks[1].expected_line.as_str())
    );
    assert!(detail.has_protected_section);
    assert_eq!(detail.citations[0].raw_path, article.summary.raw_path);
    assert_eq!(detail.citations[0].quote, "原始引文");
    let task = &detail.tasks[1];
    assert_eq!(task.id, format!("line:{}", task.line_number));
    assert!(
        storage
            .toggle_task(decision, &task.id, &task.expected_line, false)
            .unwrap()
    );
    let updated = storage.read_document_detail(decision).unwrap();
    assert!(!updated.tasks[1].done);
    assert!(updated.body.contains("2. [ ] 原文已确认"));
    let original = storage
        .read_document_detail(&article.summary.raw_path)
        .unwrap();
    assert_eq!(original.linked_wiki_paths, [decision]);
    assert_eq!(original.backlinks[0].page_path, decision);
    let entity = storage
        .read_document_detail("wiki/entities/Subject.md")
        .unwrap();
    assert_eq!(entity.backlinks[0].page_path, decision);
    let view = serde_json::to_value(detail).unwrap();
    assert!(view["contentHash"].is_string() && view["tasks"][0]["expectedLine"].is_string());
    assert_eq!(view["citations"][0]["refLabel"], "s1");
    for name in [STATE_DIR, LEGACY_STATE_DIR] {
        assert!(
            storage
                .read_document_detail(&format!("{name}/secret.md"))
                .is_err()
        );
        assert!(
            storage
                .workspace_files()
                .read_local_image(Some("wiki/page.md"), &format!("../{name}/secret.png"))
                .is_err()
        );
    }
}

#[test]
fn saves_with_disk_version_conflict_and_updates_fts_without_a_rescan() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let path = "wiki/concepts/Version.md";
    storage
        .create_markdown_document(path, "# 第一版\nformer-keyword")
        .unwrap();
    let stale = storage.read_document_detail(path).unwrap();
    assert_eq!(
        storage
            .create_markdown_document(path, "")
            .err()
            .unwrap()
            .code,
        "VERSION_CONFLICT"
    );
    fs::write(dir.0.join(path), "# 外部改动\nexternally-edited").unwrap();
    assert_eq!(
        storage
            .save_markdown_document(path, &stale.content_hash, "# 不能覆盖")
            .unwrap_err()
            .code,
        "VERSION_CONFLICT",
    );
    let current = storage.read_document_detail(path).unwrap();
    assert!(current.body.contains("externally-edited"));
    storage
        .save_markdown_document(path, &current.content_hash, "# 最新文档\nupdated-keyword")
        .unwrap();
    let hits: i64 = storage.connection.query_row(
        "SELECT count(*) FROM search_documents_fts WHERE search_documents_fts MATCH '\"updated-keyword\"'",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(hits, 1);
    assert!(
        storage
            .create_markdown_document("../escape.md", "无")
            .is_err()
    );
    assert!(
        storage
            .create_markdown_document("wiki\\..\\.wikra\\escape.md", "无")
            .is_err()
    );
}

#[test]
fn failed_metadata_commit_restores_the_file_and_fts() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let path = "wiki/Stable.md";
    storage
        .create_markdown_document(path, "original-keyword")
        .unwrap();
    let tx = storage
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    tx.pragma_update(None, "defer_foreign_keys", true).unwrap();
    tx.execute(
        "INSERT INTO inbox_paragraphs (item_id, position, heading, text) VALUES ('missing',0,'','')", [],
    ).unwrap();
    let edit = MarkdownEdit::load(&storage.workspace.files, path, false, "test").unwrap();
    assert_eq!(
        edit.commit(tx, Some("new-keyword"), "test")
            .unwrap_err()
            .code,
        "WRITE_FAILED"
    );
    assert_eq!(
        fs::read_to_string(dir.0.join(path)).unwrap(),
        "original-keyword"
    );
    let indexed: String = storage
        .connection
        .query_row(
            "SELECT body FROM search_documents WHERE relative_path = ?1",
            [path],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed, "original-keyword");
}

#[test]
fn adds_understanding_before_footnotes_or_inside_either_protected_marker() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    for marker in ["wikra", "fmd"] {
        let path = format!("wiki/{marker}.md");
        let body = format!(
            "# 标题\r\n\r\n<!-- {marker}-protect:start -->\r\n原保留句\r\n<!-- {marker}-protect:end -->\r\n\r\n[^s1]: 引文\r\n"
        );
        storage.create_markdown_document(&path, &body).unwrap();
        storage
            .append_human_understanding(&path, "我的新增领悟")
            .unwrap();
        let file = fs::read_to_string(dir.0.join(&path)).unwrap();
        assert!(file.contains("原保留句\r\n\r\n我的新增领悟\r\n"));
        assert!(
            file.find("我的新增领悟").unwrap()
                < file.find(&format!("{marker}-protect:end")).unwrap()
        );
        assert_eq!(file.matches("-protect:start").count(), 1);
    }
    let path = "wiki/no-protect.md";
    storage
        .create_markdown_document(path, "# 标题\n\n[^s1]: 引文\n")
        .unwrap();
    storage
        .append_human_understanding(path, "我的新增领悟")
        .unwrap();
    let body = storage.read_document_detail(path).unwrap().body;
    assert!(body.contains("<!-- wikra-protect:end -->\n\n[^s1]: 引文"));
    let bad = "wiki/malformed.md";
    let before = "# 标题\n<!-- wikra-protect:start -->\n尚未闭合";
    storage.create_markdown_document(bad, before).unwrap();
    assert_eq!(
        storage
            .append_human_understanding(bad, "无")
            .unwrap_err()
            .code,
        "VERSION_CONFLICT"
    );
    assert_eq!(fs::read_to_string(dir.0.join(bad)).unwrap(), before);
}

#[test]
fn saves_stub_receipts_and_only_completes_the_original_once() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let clip = prepare_clip("http://127.0.0.1:19/only-synthetic".to_owned(), None).unwrap();
    let stub = storage.create_inbox_item(clip).unwrap();
    assert_eq!(stub.summary.fetch_status, "stub");
    assert!(stub.paragraphs.is_empty());
    assert!(stub.summary.raw_path.starts_with("raw/clips/"));
    let path = dir.0.join(&stub.summary.raw_path);
    let receipt = fs::read_to_string(&path).unwrap();
    assert!(receipt.contains("/only-synthetic"));
    fs::write(&path, "外部编辑的收据").unwrap();
    assert_eq!(
        storage
            .complete_inbox_stub(&stub.summary.id, "替换")
            .err()
            .unwrap()
            .code,
        "VERSION_CONFLICT"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "外部编辑的收据");
    fs::write(&path, receipt).unwrap();

    let pasted = "## 正文\r\n\r\n第一段\r\n\r\n第二段";
    let full = storage
        .complete_inbox_stub(&stub.summary.id, pasted)
        .unwrap();
    assert_eq!(full.summary.fetch_status, "full");
    assert_eq!(full.paragraphs.len(), 2);
    assert_eq!(fs::read_to_string(path).unwrap(), pasted);
    assert_eq!(storage.list_inbox_items().unwrap().len(), 1);
    let raw = storage
        .read_document_detail(&full.summary.raw_path)
        .unwrap();
    assert_eq!(raw.source_url.as_deref(), full.summary.url.as_deref());
    // 人工编辑网页剪藏允许保存并同步收件箱段落，但旧 update_note 命令仍拒绝直接覆盖收件箱记录
    storage
        .toggle_inbox_paragraph(&full.summary.id, &full.paragraphs[0].id)
        .unwrap();
    let edited_clip = "## 正文\r\n\r\n第一段\r\n\r\n修改后的第二段";
    storage
        .save_markdown_document(&raw.path, &raw.content_hash, edited_clip)
        .unwrap();
    let after_edit = storage.inbox_item(&full.summary.id).unwrap();
    assert_eq!(after_edit.paragraphs.len(), 2);
    assert!(after_edit.paragraphs[0].highlighted);
    assert_eq!(after_edit.paragraphs[1].text, "修改后的第二段");
    assert!(!after_edit.paragraphs[1].highlighted);
    let edited_raw = storage
        .read_document_detail(&full.summary.raw_path)
        .unwrap();
    storage
        .save_markdown_document(&edited_raw.path, &edited_raw.content_hash, pasted)
        .unwrap();
    let restored_raw = storage
        .read_document_detail(&full.summary.raw_path)
        .unwrap();
    assert_eq!(
        storage
            .update_note(
                &restored_raw.path,
                &restored_raw.content_hash,
                "旧命令也不能覆写"
            )
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );
    assert!(
        storage
            .complete_inbox_stub(&full.summary.id, "第二次补全")
            .is_err()
    );
    let archived = storage.archive_inbox_item(&full.summary.id).unwrap();
    assert_eq!(archived.summary.state, "archived");
    assert_eq!(fs::read_to_string(dir.0.join(&raw.path)).unwrap(), pasted);
}

#[test]
fn compiles_only_marked_inbox_paragraphs_preserves_protection_and_reverts_safely() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let source = "# 合并规范\n\n第一段可引用\n\n[[第一轮]] 第二段待阅读\r\n";
    let clip = storage
        .create_inbox_item(prepare_clip(source.to_owned(), None).unwrap())
        .unwrap();
    let id = &clip.summary.id;
    assert!(ModelAccess::load(&storage).unwrap().is_none());
    assert_eq!(
        storage
            .prepare_inbox_compile(id, CompileMode::Excerpt)
            .err()
            .unwrap()
            .code,
        "INVALID_INPUT"
    );
    storage
        .toggle_inbox_paragraph(id, &clip.paragraphs[0].id)
        .unwrap();
    let plan = storage
        .prepare_inbox_compile(id, CompileMode::Excerpt)
        .unwrap()
        .unwrap();
    assert_eq!(plan.sources.len(), 1);
    assert_eq!(plan.sources[0].text, "第一段可引用");
    let invalid = compiled_output(
        &mut storage,
        &plan.sources,
        "伪造",
        None,
        &[(1, "不在选段中的引文")],
    );
    assert_eq!(
        storage
            .apply_inbox_compilation(&plan, "fixture-model", invalid)
            .err()
            .unwrap()
            .code,
        "INVALID_INPUT",
    );
    let output = compiled_output(
        &mut storage,
        &plan.sources,
        "第一轮",
        None,
        &[(1, "第一段可引用")],
    );
    let partial = storage
        .apply_inbox_compilation(&plan, "fixture-model", output)
        .unwrap();
    assert!(partial.paragraphs[0].compiled);
    assert!(!partial.paragraphs[1].compiled);
    assert!(
        storage
            .toggle_inbox_paragraph(id, &clip.paragraphs[0].id)
            .is_err()
    );
    let first_change = storage
        .list_organize_overview()
        .unwrap()
        .changesets
        .remove(0);
    let page = &partial.related_page_paths[0];
    storage
        .append_human_understanding(page, "人工整理，不得丢失")
        .unwrap();
    let protected = storage.read_document_detail(page).unwrap().body;

    let plan = storage
        .prepare_inbox_compile(id, CompileMode::Full)
        .unwrap()
        .unwrap();
    assert!(plan.sources.len() == 1 && plan.sources[0].text.contains("第二段待阅读"));
    let output = compiled_output(
        &mut storage,
        &plan.sources,
        "第二轮",
        Some("c1"),
        &[(1, "第二段待阅读")],
    );
    let full = storage
        .apply_inbox_compilation(&plan, "fixture-model", output)
        .unwrap();
    assert!(full.paragraphs.iter().all(|p| p.compiled));
    let page_after = storage.read_document_detail(page).unwrap();
    assert!(page_after.body.contains("人工整理，不得丢失"));
    assert_eq!(page_after.citations.len(), 2);
    assert_eq!(page_after.citations[0].raw_path, clip.summary.raw_path);
    let change = storage
        .list_organize_overview()
        .unwrap()
        .changesets
        .remove(0);
    assert_eq!(change.page_paths, [page.as_str()]);
    assert_eq!(
        storage
            .revert_changeset(&change.id)
            .unwrap()
            .changeset
            .status,
        "reverted"
    );
    assert_eq!(storage.read_document_detail(page).unwrap().body, protected);
    let first_revert = storage.revert_changeset(&first_change.id).unwrap();
    assert_eq!(first_revert.changeset.status, "partially_reverted");
    assert_eq!(first_revert.kept_modified, [page.as_str()]);
    let reverted = storage.inbox_item(id).unwrap();
    assert!(reverted.paragraphs[0].compiled && !reverted.paragraphs[1].compiled);
    assert_eq!(
        fs::read_to_string(dir.0.join(&clip.summary.raw_path)).unwrap(),
        source
    );
}

#[test]
fn capture_queue_is_idempotent_keeps_the_first_deadline_and_reverts_a_new_page() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let record = |s: &mut Storage, id, revision, body, mode| {
        s.save_record_with_buffer(id, "draft", revision, body, Some(mode))
            .unwrap()
    };
    let local = record(&mut storage, "local", 1, "仅存", CaptureMode::Only);
    assert!(!storage.capture_receipt(local).unwrap().queued);
    let a = record(
        &mut storage,
        "queue-a",
        2,
        "缓冲原文一",
        CaptureMode::Queue(60),
    );
    let first_deadline: i64 = storage
        .connection
        .query_row("SELECT due_at FROM capture_buffer_queue", [], |row| {
            row.get(0)
        })
        .unwrap();
    let b = record(
        &mut storage,
        "queue-b",
        3,
        "待移出原文",
        CaptureMode::Queue(300),
    );
    let b_deadline: i64 = storage
        .connection
        .query_row(
            "SELECT due_at FROM capture_buffer_queue WHERE note_id=?1",
            [&b.record_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(first_deadline, b_deadline);
    assert!((1..=60).contains(&storage.buffer_seconds_left().unwrap()));
    assert!(storage.due_buffer_items().unwrap().is_empty());
    storage.cancel_buffer_item(&b.record_id).unwrap();
    let retried = record(
        &mut storage,
        "queue-b",
        3,
        "待移出原文",
        CaptureMode::Queue(60),
    );
    assert_eq!(retried.record_id, b.record_id);
    assert!(!storage.capture_receipt(retried).unwrap().queued);
    assert_eq!(
        storage.get_note_detail(&b.record_id).unwrap().body,
        "待移出原文"
    );

    storage.flush_buffer_now().unwrap();
    assert_eq!(storage.due_buffer_items().unwrap(), [a.record_id.clone()]);
    storage.pause_buffer_items(&[a.record_id.clone()]).unwrap();
    assert!(storage.due_buffer_items().unwrap().is_empty());
    assert_eq!(
        storage.list_organize_overview().unwrap().buffer_queue.len(),
        1
    );
    let c = record(&mut storage, "queue-c", 4, "立即原文二", CaptureMode::Now);
    let ids = storage.due_buffer_items().unwrap();
    assert_eq!(ids, [a.record_id.clone(), c.record_id.clone()]);
    let batch = storage.prepare_buffer_batch(&ids).unwrap();
    let output = compiled_output(
        &mut storage,
        &batch.sources,
        "合批",
        None,
        &[(1, "缓冲原文一"), (2, "立即原文二")],
    );
    let (changeset, _) = storage
        .apply_buffer_compilation(&batch, "fixture-model", output)
        .unwrap();
    assert!(
        storage
            .list_organize_overview()
            .unwrap()
            .buffer_queue
            .is_empty()
    );
    let compiled = storage
        .read_document_detail(&changeset.page_paths[0])
        .unwrap();
    assert_eq!(compiled.citations.len(), 2);
    assert!(
        compiled
            .citations
            .iter()
            .all(|citation| citation.raw_path == a.relative_path)
    );
    let change = storage.revert_changeset(&changeset.id).unwrap();
    assert_eq!(change.changeset.status, "reverted");
    assert!(!dir.0.join(&changeset.page_paths[0]).exists());
    assert!(dir.0.join(&a.relative_path).is_file());
}

#[test]
fn graph_links_citations_gaps_dismissals_and_three_search_sources_are_real() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let raw = "raw/notes/协议.md";
    let a = "wiki/concepts/A.md";
    let hub = "wiki/entities/B.md";
    let other = "wiki/concepts/Other.md";
    storage
        .create_markdown_document(raw, "# 引文原文\n\n光学信号是可检索的原始证据")
        .unwrap();
    storage
        .create_markdown_document(hub, "---\naliases: [B 的别名]\n---\n# B")
        .unwrap();
    storage.create_markdown_document(a, &format!(
        "# 光学信号\n## 采样条件\n\n参见 [[B 的别名]] 和 [[缺失页]]。[^s1]\n\n[^s1]: [协议](<../../{raw}>) —— “光学信号”\n",
    )).unwrap();
    storage
        .create_markdown_document(
            other,
            &format!("# 记录\n\n使用原文[^s1]\n\n[^s1]: [[{raw}|协议]] —— “光学信号”"),
        )
        .unwrap();
    storage
        .create_markdown_document("wiki/C.md", "# C\n\n[[B]]")
        .unwrap();
    storage
        .create_markdown_document("wiki/D.md", "# D\n\n[[wiki/entities/B#标题|B]]")
        .unwrap();
    storage
        .create_markdown_document(
            "wiki/Orphan.md",
            r"# 孤立页

\[[B]] 不建立边。",
        )
        .unwrap();
    storage
        .create_markdown_document("wiki/index.md", "# 导航\n[[B]]")
        .unwrap();
    storage
        .create_markdown_document("wiki/log.md", "# 日志\n[[B]]")
        .unwrap();
    storage
        .create_markdown_document("outside.md", "# 光学信号（其他目录）")
        .unwrap();

    let orphans = storage.orphan_wiki_pages().unwrap();
    assert!(orphans.iter().any(|(path, _)| path == "wiki/Orphan.md"));
    assert!(
        !orphans
            .iter()
            .any(|(path, _)| path == hub || path == a || path == other)
    );
    assert!(
        !orphans
            .iter()
            .any(|(path, _)| path == "wiki/index.md" || path == "wiki/log.md")
    );
    let mut overview = storage.list_organize_overview().unwrap();
    let orphan = overview
        .suggestions
        .iter()
        .find(|s| s.page_path == "wiki/Orphan.md")
        .unwrap();
    storage.dismiss_suggestion(&orphan.id).unwrap();
    overview = storage.list_organize_overview().unwrap();
    assert!(
        !overview
            .suggestions
            .iter()
            .any(|s| s.page_path == "wiki/Orphan.md")
    );

    let hits = storage.global_search("光学信号", 20).unwrap();
    for source in ["wiki", "raw", "citation"] {
        assert!(hits.iter().any(|hit| hit.kind == source));
    }
    assert!(
        hits.iter()
            .any(|hit| hit.target_path == "outside.md" && hit.kind_label == "人工")
    );
    assert_eq!(storage.global_search("光", 1).unwrap().len(), 1);
    assert!(storage.global_search(" ", 50).unwrap().is_empty());
    let page = storage.read_document_detail(a).unwrap();
    assert!(hits.iter().any(|hit| hit.target_path == a
        && hit.citation_id.as_deref() == Some(page.citations[0].id.as_str())));
    assert!(local_teachback(&page, 1, None).prompt.contains("采样条件"));
    assert!(
        local_teachback(&page, 2, Some("信号"))
            .feedback
            .contains("光学信号")
    );
    assert_eq!(
        local_teachback(&page, 3, Some("先验证采样条件"))
            .suggested_insight
            .as_deref(),
        Some("先验证采样条件")
    );
}

#[test]
fn enabled_model_receives_selected_evidence_and_generates_teachback() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let config = crate::model::ModelSettings::new(&endpoint, "fixture-model", true).unwrap();
    storage.save_service_config("model", &config, "").unwrap();
    let server = std::thread::spawn(move || {
        for stage in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = BufReader::new(stream);
            let mut length = None;
            loop {
                let mut header = String::new();
                assert!(request.read_line(&mut header).unwrap() > 0);
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut bytes = vec![0; length.unwrap()];
            request.read_exact(&mut bytes).unwrap();
            let request_json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(request_json["model"], "fixture-model");
            let input: serde_json::Value =
                serde_json::from_str(request_json["messages"][1]["content"].as_str().unwrap())
                    .unwrap();
            let completion = if stage == 0 {
                assert_eq!(input["sources"].as_array().unwrap().len(), 1);
                assert_eq!(input["sources"][0]["text"], "这句获准送入整理");
                fixture_response("选段整理", None, &[(1, "这句获准送入整理")])
            } else {
                assert_eq!(input["step"], 2);
                assert_eq!(input["citations"][0]["quote"], "这句获准送入整理");
                json!({"prompt":"适用边界是什么？","feedback":"补充触发条件。","suggestedInsight":null})
            };
            let response = json!({
                "choices": [{ "finish_reason": "stop", "message": { "content": completion.to_string() } }]
            }).to_string();
            write!(request.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        }
    });
    let body = "# 两段\n\n这句获准送入整理\n\n不发送的另一段";
    let inbox = storage
        .create_inbox_item(prepare_clip(body.to_owned(), None).unwrap())
        .unwrap();
    storage
        .toggle_inbox_paragraph(&inbox.summary.id, &inbox.paragraphs[0].id)
        .unwrap();
    let plan = storage
        .prepare_inbox_compile(&inbox.summary.id, CompileMode::Excerpt)
        .unwrap()
        .unwrap();
    let model = ModelAccess::load(&storage).unwrap().unwrap();
    let context = storage.prepare_compilation(&plan.sources).unwrap();
    let output = model.compile(context, &plan.sources, false).unwrap();
    let compiled = storage
        .apply_inbox_compilation(&plan, &model.alias, output)
        .unwrap();
    let page = storage
        .read_document_detail(&compiled.related_page_paths[0])
        .unwrap();
    let recalled = generate_teachback(&model, &page, 2, Some("我的试答")).unwrap();
    assert_eq!(recalled.prompt, "适用边界是什么？");
    assert_eq!(recalled.feedback, "补充触发条件。");
    server.join().unwrap();
}

#[test]
fn global_search_and_uncompiled_inbox_rank_nonconsecutive_terms() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let weak = "wiki/concepts/000-仅SQLite.md";
    let full = "wiki/concepts/SQLite配置.md";
    let footnote = "wiki/entities/引用页.md";
    for (path, body) in [
        (weak, "# SQLite\n"),
        (
            full,
            "---\naliases: [WAL]\n---\n# SQLite\n\n如何处理并发读取。",
        ),
        (
            footnote,
            "# 备忘\n\n[^s1]: [原话](<raw/reference.md>) —— “sqlite 打开 wal 即可处理并发”",
        ),
        ("wiki/index.md", "# SQLite WAL 并发"),
    ] {
        storage.create_markdown_document(path, body).unwrap();
    }
    let hits = storage.global_search("SQLite，WAL 并发", 10).unwrap();
    let order = |path| hits.iter().position(|hit| hit.target_path == path).unwrap();
    assert!(order(full) < order(weak));
    assert!(hits[order(full)].subtitle.contains("并发读取"));
    assert!(
        hits.iter()
            .any(|hit| hit.kind == "citation" && hit.target_path == footnote)
    );
    assert!(
        storage
            .global_search("如何并发读取", 8)
            .unwrap()
            .iter()
            .any(|hit| hit.target_path == full)
    );
    assert!(
        storage
            .global_search("SQLite并发", 8)
            .unwrap()
            .iter()
            .any(|hit| hit.target_path == full)
    );
    let clip = storage
        .create_inbox_item(
            prepare_clip(
                "# SQLite\n\n如何用 WAL 拆分读写？\n\n控制并发读取。".into(),
                None,
            )
            .unwrap(),
        )
        .unwrap();
    let item = storage.inbox_item(&clip.summary.id).unwrap();
    assert!(item.compile_summary.is_none() && item.paragraphs.iter().all(|p| !p.compiled));
    assert_eq!(item.related_page_paths[0], full);
    assert!(
        item.related_page_paths
            .iter()
            .all(|path| path != "wiki/index.md")
    );
}

#[test]
fn chat_uses_current_page_and_both_link_directions_then_prefers_wiki() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let active = "wiki/concepts/阅读页.md";
    let outbound = "wiki/concepts/出链.md";
    let inbound = "wiki/concepts/反链.md";
    let wiki = "wiki/concepts/整理结果.md";
    let raw = "raw/clips/原文.md";
    let human = "private/手工笔记.md";
    let excluded = "ignored/排除页.md";
    for (path, body) in [
        (
            active,
            "# 阅读页\n\n当前页要点。[[出链]] [[private/手工笔记]] [[ignored/排除页]]",
        ),
        (outbound, "# 出链\n\n出链资料。[[阅读页]]"),
        (inbound, "# 反链\n\n反链资料。[[wiki/concepts/阅读页]]"),
        (wiki, "# SQLite\n\n知识整理后的结论。"),
        (raw, "# sqlite wal 并发\n\n原文细节。"),
        (human, "# sqlite wal 并发\n\n禁止发送手工页。[[阅读页]]"),
        (excluded, "# sqlite wal 并发\n\n禁止发送排除页。[[阅读页]]"),
    ] {
        storage.create_markdown_document(path, body).unwrap();
    }
    let loaded = storage.get_vault_config().unwrap();
    let mut config = loaded.config.0;
    config.exclude_dirs.push("ignored".into());
    storage.save_vault_config(&loaded.revision, config).unwrap();
    let question = "sqlite wal 并发";
    let prepared = storage
        .prepare_chat_turn(None, question, Some(active), true)
        .unwrap();
    assert_eq!(
        prepared
            .citations
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        [active, outbound, inbound, wiki, raw],
    );
    assert!(prepared.citations.iter().all(|c| c.kind == "local"));
    let messages = prepared.model_messages(question);
    let context = messages.last().unwrap()["content"].as_str().unwrap();
    for text in [
        "[1] [当前阅读] [知识页]",
        "当前页要点",
        "出链资料",
        "反链资料",
        "[4] [知识页]",
        "[5] [原文]",
    ] {
        assert!(context.contains(text), "{text}");
    }
    assert!(!context.contains("禁止发送"));
    assert_eq!(
        storage
            .prepare_chat_turn(None, question, Some(active), false)
            .unwrap()
            .citations
            .len(),
        3
    );
    for path in [human, excluded, "../outside.md"] {
        let prepared = storage
            .prepare_chat_turn(None, question, Some(path), true)
            .unwrap();
        assert_eq!(
            prepared
                .citations
                .iter()
                .map(|c| c.path.as_str())
                .collect::<Vec<_>>(),
            [wiki, raw],
        );
    }
}

#[test]
fn manually_reorganizes_latest_raw_text_into_multiple_revertible_pages() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let path = "raw/clips/fixture.md";
    storage
        .create_markdown_document(path, "# 原文\n旧内容")
        .unwrap();
    let raw = "# 原文\n\n先备份，再校验。备份保留七天。\n\n访问量翻倍。";
    fs::write(dir.0.join(path), raw).unwrap();
    storage
        .create_markdown_document("raw/notes/capture.md", "随手记")
        .unwrap();
    assert!(
        storage
            .prepare_raw_reorganization("raw/notes/capture.md", false)
            .is_err()
    );
    let source = storage.prepare_raw_reorganization(path, false).unwrap();
    assert_eq!(source.text, raw);
    let sources = std::slice::from_ref(&source);
    let context = storage.prepare_compilation(sources).unwrap();
    let output = fixture_output(
        context,
        sources,
        json!({
            "routes": [
                {"units": ["s1"],"target":{"new":{"type":"concept","title":"备份规则"}},"relation":"extends"},
                {"units": ["s1"],"target":{"new":{"type":"entity","title":"访问记录"}},"relation":"extends"}
            ],
            "summary":"拆成两个主题",
            "ops": [
                {"op":"create_page","page":"n1","lead":"","sections":[{"heading":"操作","claims":[
                    {"text":"备份后执行校验","quote":"先备份，再校验。","source":"s1"},
                    {"text":"保留一周的备份","quote":"备份保留七天。","source":"s1"}
                ]}]},
                {"op":"create_page","page":"n2","lead":"","sections":[{"heading":"记录","claims":[
                    {"text":"流量上升","quote":"访问量翻倍。","source":"s1"}
                ]}]}
            ],
        }),
    );
    let current_raw = format!("{raw}\n\n");
    fs::write(dir.0.join(path), &current_raw).unwrap();
    let (change, summary) = storage
        .apply_raw_compilation(&source, "fixture", output, false)
        .unwrap();
    assert_eq!(change.trigger, "手动重新整理");
    assert_eq!(summary.applied, 2);
    assert_eq!(change.page_paths.len(), 2);
    for page in &change.page_paths {
        assert!(storage.prepare_raw_reorganization(page, true).is_err());
        let detail = storage.read_document_detail(page).unwrap();
        assert_eq!(detail.citations[0].raw_path, path);
        assert!(
            storage
                .read_citation_context(page, &detail.citations[0].ref_label)
                .unwrap()
                .verified
        );
    }
    let result = storage.revert_changeset(&change.id).unwrap();
    assert_eq!(result.restored.len(), 2);
    assert_eq!(fs::read_to_string(dir.0.join(path)).unwrap(), current_raw);
}

#[test]
fn saves_chat_under_a_custom_title_with_only_verified_quotes_and_undo() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let source = "raw/notes/citation.md";
    storage
        .create_markdown_document(source, "# 本地原文\n\n证据  句。")
        .unwrap();
    let wiki = "wiki/concepts/知识整理.md";
    storage
        .create_markdown_document(wiki, "# 知识整理\n只是二次整理的说法。")
        .unwrap();
    let collision = "wiki/syntheses/SQLite 并发记录.md";
    storage
        .create_markdown_document(collision, "# 已有同名文件")
        .unwrap();
    storage
        .connection
        .execute(
            "INSERT INTO conversations VALUES ('conv','如何回查', '2026-11-26', '2026-11-26')",
            [],
        )
        .unwrap();
    let citations = json!([
        { "index": 1, "kind": "local", "path": source, "title": "原文",
          "snippet": "证据 句。", "capturedAt": null },
        { "index": 2, "kind": "local", "path": wiki, "title": "知识整理",
          "snippet": "只是二次整理的说法。", "capturedAt": null },
        { "index": 3, "kind": "local", "path": source, "title": "未核验原文",
          "snippet": "证据 句。编造的后半句。", "capturedAt": null },
        { "index": 4, "kind": "ov_memory", "path": "viking://user/fixture/memories/a",
          "title": "旧记忆", "snippet": "跨库记忆", "capturedAt": null }
    ])
    .to_string();
    storage
        .connection
        .execute(
            "INSERT INTO chat_messages (id,conversation_id,role,content,citations_json,created_at)
         VALUES ('reply','conv','assistant',?2,?1,'2026-11-26')",
            params![
                citations,
                "结论来自原文[1]，也见 [2][3][4]。\n\n[^伪造]: 模型生成的脚注"
            ],
        )
        .unwrap();
    let path = storage
        .save_answer_to_wiki("conv", "reply", None, Some(" SQLite 并发记录 "))
        .unwrap();
    assert_eq!(path, "wiki/syntheses/SQLite 并发记录-2.md");
    let page = storage.read_document_detail(&path).unwrap();
    assert_eq!(page.title, "SQLite 并发记录");
    assert_eq!(page.citations.len(), 1);
    assert_eq!(page.citations[0].raw_path, source);
    assert_eq!(page.citations[0].quote, "证据  句。");
    assert!(
        storage
            .read_citation_context(&path, &page.citations[0].ref_label)
            .unwrap()
            .verified
    );
    assert!(page.body.contains("参考来源（未经原文逐字核验）"));
    assert!(page.body.contains("[2][3][4]"));
    assert!(!page.body.contains("[^伪造]:"));
    assert_eq!(
        storage
            .save_answer_to_wiki("conv", "reply", None, Some("SQLite 并发记录"))
            .unwrap(),
        path
    );
    assert_eq!(storage.read_document_detail(&path).unwrap().body, page.body);
    let overview = storage.list_organize_overview().unwrap();
    assert_eq!(overview.changesets.len(), 1);
    let change = &overview.changesets[0];
    assert_eq!(change.trigger, "问答保存");
    assert_eq!(change.summary, "保存对话回答至《SQLite 并发记录》");
    assert_eq!(change.status, "applied");
    assert!(
        fs::read_to_string(dir.0.join("wiki/index.md"))
            .unwrap()
            .contains("SQLite 并发记录-2")
    );
    assert!(
        fs::read_to_string(dir.0.join("wiki/log.md"))
            .unwrap()
            .contains(&change.summary)
    );
    assert_eq!(
        storage.revert_changeset(&change.id).unwrap().restored,
        [path.clone()]
    );
    assert!(!dir.0.join(&path).exists());
    assert_eq!(
        storage.read_document_detail(collision).unwrap().title,
        "已有同名文件"
    );
    let target = "wiki/concepts/Old.md";
    storage
        .create_markdown_document(target, "# 原知识\n")
        .unwrap();
    storage
        .append_human_understanding(target, "手工内容")
        .unwrap();
    let original = storage.read_document_detail(target).unwrap().body;
    storage
        .save_answer_to_wiki("conv", "reply", Some(target), None)
        .unwrap();
    let page = storage.read_document_detail(target).unwrap();
    assert!(page.has_protected_section && page.body.contains("手工内容"));
    let change = storage
        .list_organize_overview()
        .unwrap()
        .changesets
        .remove(0);
    storage.revert_changeset(&change.id).unwrap();
    assert_eq!(storage.read_document_detail(target).unwrap().body, original);
    assert!(
        storage
            .save_answer_to_wiki("conv", "reply", Some(source), None)
            .is_err()
    );
}

#[test]
fn resolve_new_page_dir_falls_back_to_first_wiki_root_when_unset() {
    let mut config = VaultConfig::standard();
    config.wiki_roots = vec!["70-knowledge".to_owned()];
    config.raw_dirs = vec!["90-raw".to_owned(), "00-inbox/webclip".to_owned()];
    config.capture_dir = "90-raw".to_owned();
    config.clips_dir = "00-inbox/webclip".to_owned();
    config.new_page_dir = None;
    config.type_dirs = crate::vault_config::VaultTypeDirs::default();

    assert_eq!(config.resolve_new_page_dir("concept"), Some("70-knowledge"));
    assert_eq!(
        config.resolve_new_page_dir("synthesis"),
        Some("70-knowledge")
    );

    config.wiki_roots.clear();
    assert_eq!(config.resolve_new_page_dir("concept"), None);
}

#[test]
fn manual_save_allows_raw_capture_edit_and_keeps_ai_raw_immutable() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let saved = storage
        .save_record_with_buffer(
            "req-raw-edit",
            "draft-raw-edit",
            1,
            "# 仅保存草稿\n\n第一版正文内容",
            Some(CaptureMode::Only),
        )
        .unwrap();
    let receipt = storage.capture_receipt(saved).unwrap();
    let before = storage.read_document_detail(&receipt.path).unwrap();
    let updated_body = before
        .body
        .replace("第一版正文内容", "手动修改后的随手记正文");
    storage
        .save_markdown_document(&before.path, &before.content_hash, &updated_body)
        .unwrap();
    let after = storage.read_document_detail(&receipt.path).unwrap();
    assert!(after.body.contains("手动修改后的随手记正文"));
    let notes = storage.list_notes().unwrap();
    assert!(notes[0].body_preview.contains("手动修改后的随手记正文"));
    let hits = storage.global_search("手动修改后的随手记", 10).unwrap();
    assert!(hits.iter().any(|hit| hit.target_path == receipt.path));

    // AI 仍严格禁止修改 raw/ 原件
    assert!(
        storage
            .append_human_understanding(&receipt.path, "不能写入原文区")
            .is_err()
    );
    let source = storage
        .prepare_raw_reorganization(&receipt.path, true)
        .unwrap();
    let output = compiled_output(
        &mut storage,
        std::slice::from_ref(&source),
        "误写原文",
        Some(&receipt.path),
        &[(1, "手动修改后的随手记正文")],
    );
    assert!(
        storage
            .apply_raw_compilation(&source, "fixture", output, false)
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(dir.0.join(&receipt.path)).unwrap(),
        updated_body
    );
}

#[test]
fn noop_compilation_records_reason_source_path_and_excludes_heatmap() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let raw_path = "raw/notes/2026-12-08.md";
    storage
        .create_markdown_document(raw_path, "晚上吃什么好呢？随便记一句测试。")
        .unwrap();
    let source = storage.prepare_raw_reorganization(raw_path, true).unwrap();
    let context = storage
        .prepare_compilation(std::slice::from_ref(&source))
        .unwrap();
    let output = fixture_output(
        context,
        std::slice::from_ref(&source),
        json!({
            "routes": [],
            "noop": true,
            "summary": "该记录偏日常随感，暂未包含需要沉淀为长期知识页的事实或结论。",
            "ops": []
        }),
    );
    let (change, summary) = storage
        .apply_raw_compilation(&source, "fixture", output, false)
        .unwrap();
    assert!(summary.noop);
    assert_eq!(summary.applied, 0);
    assert_eq!(summary.source_paths, vec![raw_path.to_owned()]);
    assert!(summary.summary.contains("日常随感"));
    assert_eq!(change.status, "noop");
    assert_eq!(change.source_path.as_deref(), Some(raw_path));
    assert!(change.page_paths.is_empty());

    let overview = storage.list_organize_overview().unwrap();
    assert_eq!(overview.changesets[0].status, "noop");
    assert_eq!(
        overview.changesets[0].source_path.as_deref(),
        Some(raw_path)
    );
    let vault_overview = storage.get_wikra_overview().unwrap();
    assert_eq!(vault_overview.total_compiles_18w, 0);
    assert!(vault_overview.heatmap.iter().all(|day| day.compiles == 0));

    let revert = storage.revert_changeset(&change.id).unwrap();
    assert!(revert.restored.is_empty());
    assert!(revert.kept_modified.is_empty());
}

#[test]
fn promote_raw_to_wiki_creates_reversible_page_in_custom_wiki_root() {
    let dir = TestDir::new();
    fs::create_dir_all(dir.0.join("70-knowledge")).unwrap();
    fs::create_dir_all(dir.0.join("90-raw")).unwrap();
    let mut storage = Storage::open(&dir.0, Path::new("90-raw"), STATE_DIR).unwrap();
    let loaded = storage.read_vault_config();
    let mut config = VaultConfig::standard();
    config.wiki_roots = vec!["70-knowledge".to_owned()];
    config.raw_dirs = vec!["90-raw".to_owned()];
    config.capture_dir = "90-raw".to_owned();
    config.clips_dir = "90-raw".to_owned();
    config.new_page_dir = None;
    config.type_dirs = crate::vault_config::VaultTypeDirs::default();
    config.index_path = Some("70-knowledge/index.md".to_owned());
    config.log_path = Some("70-knowledge/log.md".to_owned());
    storage
        .persist_vault_config(&loaded.revision, config)
        .unwrap();

    let saved = storage
        .save_record_with_buffer(
            "req-promote",
            "draft-promote",
            1,
            "# 本地检索设计\n\n采用 FTS5 trigram 支持中文零分词召回。",
            Some(CaptureMode::Only),
        )
        .unwrap();
    let receipt = storage.capture_receipt(saved).unwrap();
    let created_path = storage
        .promote_raw_to_wiki(&receipt.path, Some("本地检索设计"))
        .unwrap();
    assert!(created_path.starts_with("70-knowledge/"));
    let wiki = storage.read_document_detail(&created_path).unwrap();
    assert!(wiki.body.contains("FTS5 trigram"));
    assert!(!wiki.body.contains("<!-- fmd-note:"));
    assert!(wiki.body.contains("## 原文出处"));

    let raw = storage.read_document_detail(&receipt.path).unwrap();
    assert!(raw.linked_wiki_paths.contains(&created_path));

    let overview = storage.list_organize_overview().unwrap();
    assert_eq!(overview.changesets[0].trigger, "手动存为知识页");
    assert_eq!(overview.changesets[0].status, "applied");
    let reverted = storage
        .revert_changeset(&overview.changesets[0].id)
        .unwrap();
    assert_eq!(reverted.restored, vec![created_path.clone()]);
    assert!(!dir.0.join(&created_path).exists());
}

#[test]
fn force_compile_injects_force_instruction_into_model_prompt() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    let config = crate::model::ModelSettings::new(&endpoint, "fixture-model", true).unwrap();
    storage.save_service_config("model", &config, "").unwrap();
    let server = std::thread::spawn(move || {
        for expected_force in [false, true] {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = BufReader::new(stream);
            let mut length = None;
            loop {
                let mut header = String::new();
                assert!(request.read_line(&mut header).unwrap() > 0);
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut bytes = vec![0; length.unwrap()];
            request.read_exact(&mut bytes).unwrap();
            let request_json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let system_prompt = request_json["messages"][0]["content"].as_str().unwrap();
            assert_eq!(
                system_prompt.contains("用户本次明确要求强制整理这份笔记"),
                expected_force
            );
            let completion = fixture_response("强制整理测试", None, &[(1, "测试强制整理语句")]);
            let response = json!({
                "choices": [{ "finish_reason": "stop", "message": { "content": completion.to_string() } }]
            })
            .to_string();
            write!(
                request.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )
            .unwrap();
        }
    });
    let raw_path = "raw/notes/2026-12-08.md";
    storage
        .create_markdown_document(raw_path, "# 笔记\n\n测试强制整理语句")
        .unwrap();
    let source = storage.prepare_raw_reorganization(raw_path, true).unwrap();
    let model = ModelAccess::load(&storage).unwrap().unwrap();
    let ctx1 = storage
        .prepare_compilation(std::slice::from_ref(&source))
        .unwrap();
    model
        .compile(ctx1, std::slice::from_ref(&source), false)
        .unwrap();
    let ctx2 = storage
        .prepare_compilation(std::slice::from_ref(&source))
        .unwrap();
    model
        .compile(ctx2, std::slice::from_ref(&source), true)
        .unwrap();
    server.join().unwrap();
}

#[test]
fn review_regressions_protect_block_boundaries_scoped_promote_and_relative_images() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);
    let first = storage
        .save_record_with_buffer(
            "req-first",
            "draft-first",
            1,
            "第一条仅保存内容，不应被第二条带走",
            Some(CaptureMode::Only),
        )
        .unwrap();
    let first_receipt = storage.capture_receipt(first).unwrap();
    let second = storage
        .save_record_with_buffer(
            "req-second",
            "draft-second",
            1,
            "第二条独立快记\n\n![架构图](diagram.png)",
            Some(CaptureMode::Only),
        )
        .unwrap();
    let second_receipt = storage.capture_receipt(second).unwrap();
    assert_eq!(first_receipt.path, second_receipt.path);

    // 破坏每日快记的 ## HH:MM <!-- fmd-note:... --> 标记必须被拒绝保存
    let daily = storage.read_document_detail(&first_receipt.path).unwrap();
    let broken = daily.body.replacen("## ", "### ", 1);
    assert_eq!(
        storage
            .save_markdown_document(&daily.path, &daily.content_hash, &broken)
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );

    // 按单条定位符存为知识页：仅包含第二条快记，并改写相对图片路径
    let second_block: String = storage
        .connection
        .query_row(
            "SELECT block_id FROM notes WHERE id = ?1",
            [&second_receipt.note_id],
            |row| row.get(0),
        )
        .unwrap();
    let second_locator = format!("{}#fmd-note:{second_block}", second_receipt.path);
    let wiki_path = storage
        .promote_raw_to_wiki(&second_locator, Some("单条快记转知识页"))
        .unwrap();
    let wiki = storage.read_document_detail(&wiki_path).unwrap();
    assert!(wiki.body.contains("第二条独立快记"));
    assert!(!wiki.body.contains("第一条仅保存内容"));
    assert!(wiki.body.contains("![架构图](../../raw/notes/diagram.png)"));

    // 重启后仍能识别数据库里已暂停（due_at IS NULL）的整理队列
    let queued = storage
        .save_record_with_buffer(
            "req-paused",
            "draft-paused",
            1,
            "待暂停测试记录",
            Some(CaptureMode::Queue(60)),
        )
        .unwrap();
    storage.pause_buffer_items(&[queued.record_id]).unwrap();
    let ov = storage.list_organize_overview().unwrap();
    assert_eq!(ov.buffer_queue.len(), 1);
    assert!(ov.buffer_error.is_some());
}

#[test]
fn review_regressions_inbox_edit_keeps_stub_dedups_flags_and_remaps_revert_positions() {
    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);

    // 1. 编辑 stub 收据的标题不会误将其变为 full
    let stub_clip = prepare_clip(
        "http://127.0.0.1:19/stub-edit-check".to_owned(),
        Some("网页收藏".to_owned()),
    )
    .unwrap();
    let stub = storage.create_inbox_item(stub_clip).unwrap();
    assert_eq!(stub.summary.fetch_status, "stub");
    let stub_doc = storage
        .read_document_detail(&stub.summary.raw_path)
        .unwrap();
    storage
        .save_markdown_document(
            &stub_doc.path,
            &stub_doc.content_hash,
            &format!("# 修改后的收据标题\n\n{}", stub_doc.body),
        )
        .unwrap();
    let after_stub_edit = storage.inbox_item(&stub.summary.id).unwrap();
    assert_eq!(after_stub_edit.summary.fetch_status, "stub");

    // 2. 相同文本段落分别保留状态，且开头插入新段后撤销仍清对段落
    let clip_body = "# 双节剪藏\n\n重复段落\n\n待提炼段落\n\n重复段落\n";
    let clip = storage
        .create_inbox_item(prepare_clip(clip_body.to_owned(), None).unwrap())
        .unwrap();
    storage
        .toggle_inbox_paragraph(&clip.summary.id, &clip.paragraphs[0].id)
        .unwrap();
    storage
        .toggle_inbox_paragraph(&clip.summary.id, &clip.paragraphs[1].id)
        .unwrap();
    // 提炼第 2 段（index 1）
    let plan = storage
        .prepare_inbox_compile(&clip.summary.id, CompileMode::Excerpt)
        .unwrap()
        .unwrap();
    let output = compiled_output(
        &mut storage,
        &plan.sources,
        "剪藏测试页",
        None,
        &[(2, "待提炼段落")],
    );
    let compiled = storage
        .apply_inbox_compilation(&plan, "fixture", output)
        .unwrap();
    let cs_id = compiled
        .compile_summary
        .as_ref()
        .unwrap()
        .changeset_id
        .clone();

    // 在开头插入一段并保存：原 0 -> 1（重复段落，仅第一处高亮），原 1 -> 2（待提炼段落，已提炼），原 2 -> 3（重复段落，未高亮）
    let raw_doc = storage
        .read_document_detail(&clip.summary.raw_path)
        .unwrap();
    let edited = raw_doc
        .body
        .replacen("# 双节剪藏\n\n", "# 双节剪藏\n\n新增开头段落\n\n", 1);
    storage
        .save_markdown_document(&raw_doc.path, &raw_doc.content_hash, &edited)
        .unwrap();
    let shifted = storage.inbox_item(&clip.summary.id).unwrap();
    assert_eq!(shifted.paragraphs.len(), 4);
    assert!(shifted.paragraphs[1].highlighted);
    assert!(!shifted.paragraphs[3].highlighted);
    assert!(shifted.paragraphs[2].compiled);

    // 撤销原变更集：应当清掉位移后的第 2 段（“待提炼段落”）的 compiled 标记
    storage.revert_changeset(&cs_id).unwrap();
    let after_revert = storage.inbox_item(&clip.summary.id).unwrap();
    assert!(!after_revert.paragraphs[2].compiled);

    // 3. 收件箱 noop 不应把选段锁成 compiled，且 noop 优先记录 noopReason
    let plan2 = storage
        .prepare_inbox_compile(&clip.summary.id, CompileMode::Excerpt)
        .unwrap()
        .unwrap();
    let ctx2 = storage.prepare_compilation(&plan2.sources).unwrap();
    let noop_out = fixture_output(
        ctx2,
        &plan2.sources,
        json!({
            "noop": true,
            "noopReason": "仅包含例行提示，无需写入知识页",
            "summary": "无改动",
            "routes": [],
            "ops": []
        }),
    );
    let noop_res = storage
        .apply_inbox_compilation(&plan2, "fixture", noop_out)
        .unwrap();
    let noop_summary = noop_res.compile_summary.unwrap();
    assert!(noop_summary.noop);
    assert!(noop_summary.summary.contains("例行提示"));
    // 撤销收件箱 noop 记录后，选段应恢复为未提炼状态以允许重新勾选重试
    storage
        .revert_changeset(&noop_summary.changeset_id)
        .unwrap();
    let after_noop_revert = storage.inbox_item(&clip.summary.id).unwrap();
    assert!(after_noop_revert.paragraphs.iter().all(|p| !p.compiled));
}

#[test]
fn browser_clip_ingest_supports_obsidian_frontmatter_idempotency_stub_completion_and_reclip() {
    use crate::storage::wikra::inbox::BrowserClipInput;

    let dir = TestDir::new();
    let mut storage = standard_vault(&dir);

    // 1. 先写入一个抓取失败的 URL stub，再由浏览器剪藏自动原地补全
    let stub_url = "https://example.com/articles/wikra-clip";
    let stub = storage
        .create_inbox_item(
            prepare_clip(stub_url.to_owned(), Some("待补全文章".to_owned())).unwrap(),
        )
        .unwrap();
    assert_eq!(stub.summary.fetch_status, "stub");
    let stub_id = stub.summary.id.clone();

    let req1 = "0123456789abcdef0123456789abcdef".to_owned();
    let completed = storage
        .ingest_browser_clip(BrowserClipInput {
            request_id: req1.clone(),
            url: stub_url.to_owned(),
            title: "Wikra 网页剪藏设计".to_owned(),
            markdown: "# Wikra 网页剪藏设计\n\n第一段正文内容。\n\n第二段关键结论。".to_owned(),
            author: Some("Alice: Reviewer".to_owned()),
            published: Some("2026-12-08".to_owned()),
            tags: vec![
                "#clippings".to_owned(),
                "架构/笔记".to_owned(),
                "clippings".to_owned(),
            ],
            note: Some("重点关注幂等与单实例唤起".to_owned()),
            scope: "full".to_owned(),
        })
        .unwrap();
    assert!(completed.stub_completed);
    assert!(!completed.duplicated);
    assert_eq!(completed.item.summary.id, stub_id);
    assert_eq!(completed.item.summary.fetch_status, "full");
    let raw_text = fs::read_to_string(dir.0.join(&completed.item.summary.raw_path)).unwrap();
    assert!(raw_text.starts_with("---\n"));
    assert!(raw_text.contains("source: \"https://example.com/articles/wikra-clip\""));
    assert!(raw_text.contains("author: \"Alice: Reviewer\""));
    assert!(raw_text.contains("  - \"clippings\""));
    assert!(raw_text.contains("  - \"架构/笔记\""));
    assert!(raw_text.contains("> 批注：重点关注幂等与单实例唤起"));
    // 顶部重复 H1 不应双写
    assert_eq!(raw_text.matches("# Wikra 网页剪藏设计").count(), 1);

    // 2. 新请求（新 request_id）剪藏同一 URL：新增独立快照，绝不覆写原件，并附带 previous_clip_date
    let req2 = "fedcba9876543210fedcba9876543210".to_owned();
    let reclip = storage
        .ingest_browser_clip(BrowserClipInput {
            request_id: req2.clone(),
            url: stub_url.to_owned(),
            title: "Wikra 网页剪藏设计".to_owned(),
            markdown: "精选摘录段落：只保留关键一句。".to_owned(),
            author: None,
            published: None,
            tags: vec![],
            note: None,
            scope: "selection".to_owned(),
        })
        .unwrap();
    assert!(!reclip.stub_completed);
    assert!(!reclip.duplicated);
    assert_eq!(reclip.item.summary.id, req2);
    assert_ne!(
        reclip.item.summary.raw_path,
        completed.item.summary.raw_path
    );
    assert!(reclip.previous_clip_date.is_some());
    assert!(reclip.item.summary.raw_path.starts_with("raw/clips/"));
    // 第一次剪藏的文件保持完好
    assert_eq!(
        fs::read_to_string(dir.0.join(&completed.item.summary.raw_path)).unwrap(),
        raw_text
    );

    // 3. 同一 request_id 重放必须幂等返回同一条记录，不新建文件
    let replay = storage
        .ingest_browser_clip(BrowserClipInput {
            request_id: req2.clone(),
            url: stub_url.to_owned(),
            title: "重复发送的标题".to_owned(),
            markdown: "不应写入".to_owned(),
            author: None,
            published: None,
            tags: vec![],
            note: None,
            scope: "selection".to_owned(),
        })
        .unwrap();
    assert!(replay.duplicated);
    assert_eq!(replay.item.summary.id, req2);
    assert_eq!(replay.item.summary.raw_path, reclip.item.summary.raw_path);

    // 4. 手动编辑剪藏原件同步更新收件箱标题与 source URL，AI 仍不可修改 raw/
    let raw_doc = storage
        .read_document_detail(&reclip.item.summary.raw_path)
        .unwrap();
    let edited = raw_doc
        .body
        .replace("title: \"Wikra 网页剪藏设计\"", "title: \"人工修订标题\"")
        .replace(
            "source: \"https://example.com/articles/wikra-clip\"",
            "source: \"https://example.com/articles/updated-url\"",
        );
    storage
        .save_markdown_document(&raw_doc.path, &raw_doc.content_hash, &edited)
        .unwrap();
    let after_edit = storage.inbox_item(&req2).unwrap();
    assert_eq!(after_edit.summary.title, "人工修订标题");
    assert_eq!(
        after_edit.summary.url.as_deref(),
        Some("https://example.com/articles/updated-url")
    );

    // 5. 非法 requestId 或非 http(s) URL 必须拒绝
    assert_eq!(
        storage
            .ingest_browser_clip(BrowserClipInput {
                request_id: "not-hex".to_owned(),
                url: stub_url.to_owned(),
                title: "t".to_owned(),
                markdown: "body".to_owned(),
                author: None,
                published: None,
                tags: vec![],
                note: None,
                scope: "full".to_owned(),
            })
            .err()
            .unwrap()
            .code,
        "INVALID_INPUT"
    );
    assert_eq!(
        storage
            .ingest_browser_clip(BrowserClipInput {
                request_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                url: "javascript:alert(1)".to_owned(),
                title: "t".to_owned(),
                markdown: "body".to_owned(),
                author: None,
                published: None,
                tags: vec![],
                note: None,
                scope: "full".to_owned(),
            })
            .err()
            .unwrap()
            .code,
        "INVALID_INPUT"
    );

    // 6. 回归测试：重启后重放原 stub 补全 requestId 仍保持幂等，不生成重复快照
    let replay_completed = storage
        .ingest_browser_clip(BrowserClipInput {
            request_id: req1.clone(),
            url: stub_url.to_owned(),
            title: "重启后重放".to_owned(),
            markdown: "不应新建文件".to_owned(),
            author: None,
            published: None,
            tags: vec![],
            note: None,
            scope: "full".to_owned(),
        })
        .unwrap();
    assert!(replay_completed.duplicated);
    assert!(replay_completed.stub_completed);
    assert_eq!(replay_completed.item.summary.id, stub_id);

    // 7. 回归测试：超过 120 字符的长 URL 保留完整，url_only 保留标签与批注，且手工编辑过的 stub 绝不被自动补全覆盖
    let long_url = format!(
        "https://example.com/very/long/article/path/{}?utm=1&ref=wikra-browser-clipper-regression-check",
        "segment-".repeat(16)
    );
    assert!(long_url.len() > 140);
    let url_only_req = "11112222333344445555666677778888".to_owned();
    let stub_bookmark = storage
        .ingest_browser_clip(BrowserClipInput {
            request_id: url_only_req.clone(),
            url: long_url.clone(),
            title: "长链接书签".to_owned(),
            markdown: String::new(),
            author: None,
            published: None,
            tags: vec!["bookmark".to_owned(), "长链测试".to_owned()],
            note: Some("稍后补全全文".to_owned()),
            scope: "url_only".to_owned(),
        })
        .unwrap();
    assert_eq!(stub_bookmark.item.summary.fetch_status, "stub");
    let stub_file_text =
        fs::read_to_string(dir.0.join(&stub_bookmark.item.summary.raw_path)).unwrap();
    assert!(stub_file_text.contains(&long_url));
    assert!(stub_file_text.contains("长链测试"));
    assert!(stub_file_text.contains("> 批注：稍后补全全文"));

    // 人工在「编辑原文」里修改这个 stub 并保存
    let stub_detail = storage
        .read_document_detail(&stub_bookmark.item.summary.raw_path)
        .unwrap();
    let manually_edited_stub = format!("{}\n我的手写补充笔记，绝不能被覆盖。\n", stub_detail.body);
    storage
        .save_markdown_document(
            &stub_detail.path,
            &stub_detail.content_hash,
            &manually_edited_stub,
        )
        .unwrap();
    // 修改后长 URL 在收件箱里也保持完整不被 120 字符截断
    assert_eq!(
        storage
            .inbox_item(&url_only_req)
            .unwrap()
            .summary
            .url
            .as_deref(),
        Some(long_url.as_str())
    );

    // 再次从扩展剪藏同一长 URL 正文：必须另存为新快照，绝不覆盖人工修改过的 stub！
    let full_after_manual_req = "99998888777766665555444433332222".to_owned();
    let full_after_manual = storage
        .ingest_browser_clip(BrowserClipInput {
            request_id: full_after_manual_req.clone(),
            url: long_url.clone(),
            title: "长链接全文".to_owned(),
            markdown: "这是后来剪藏的完整正文内容。".to_owned(),
            author: None,
            published: None,
            tags: vec!["clippings".to_owned()],
            note: None,
            scope: "full".to_owned(),
        })
        .unwrap();
    assert!(!full_after_manual.stub_completed);
    assert_ne!(
        full_after_manual.item.summary.raw_path,
        stub_bookmark.item.summary.raw_path
    );
    assert!(
        fs::read_to_string(dir.0.join(&stub_bookmark.item.summary.raw_path))
            .unwrap()
            .contains("我的手写补充笔记，绝不能被覆盖。")
    );
}
