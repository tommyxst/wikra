use std::process::Command;

use serde_json::{Value, json};

use crate::dto::AppError;
use crate::dto::wikra::*;
use crate::platform::display_local_path;
use crate::workspace::{LEGACY_STATE_DIR, STATE_DIR};

use super::super::tests::TestDir;
use super::documents::{Catalog, filename_date};
use super::inbox::{CompileMode, prepare_clip};
use super::organize::Source;
use super::organize::edit_ops::fixture_output;
use super::*;

fn write(dir: &TestDir, path: &str, body: &str) {
    let file = dir.0.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, body).unwrap();
}

#[test]
fn config_keeps_legacy_db_and_capture_and_recovers_both_error_states() {
    let dir = TestDir::new();
    write(&dir, "wiki/Page.md", "# 已有文件");
    let legacy = Storage::open(&dir.0, Path::new("old-capture"), LEGACY_STATE_DIR).unwrap();
    let id = legacy.workspace_id().to_owned();
    assert_eq!(
        legacy.get_vault_config().unwrap().config_status,
        ConfigStatus::StandardDefault
    );
    assert!(!dir.0.join(".flash-marking-down/config.json").exists());
    drop(legacy);

    write(
        &dir,
        ".wikra/config.json",
        r#"{
        "version":1, "capture_dir":"./New//Inbox/", "wiki_roots":["wiki"], "unknown_key":true
    }"#,
    );
    let mut storage =
        Storage::open(&dir.0, Path::new("other-workspace-capture"), STATE_DIR).unwrap();
    let loaded = storage.get_vault_config().unwrap();
    assert_eq!(storage.workspace_id(), id);
    assert!(!dir.0.join(".wikra/state.sqlite").exists());
    assert_eq!(loaded.config_path, ".wikra/config.json");
    assert_eq!(loaded.config_status, ConfigStatus::Configured);
    assert_eq!(storage.capture_dir(), "New/Inbox");
    assert_eq!(loaded.config.0.clips_dir, "New/Inbox/clips");
    assert!(loaded.diagnostics.iter().any(|d| d.contains("unknown_key")));
    let serialized = serde_json::to_value(&loaded).unwrap();
    assert_eq!(serialized["configStatus"], "configured");
    assert_eq!(serialized["config"]["captureDir"], "New/Inbox");
    assert!(serialized["config"].get("capture_dir").is_none());
    let config: VaultConfigDto = serde_json::from_value(serialized["config"].clone()).unwrap();
    let saved = storage
        .save_vault_config(&loaded.revision, config.0)
        .unwrap();
    assert_ne!(saved.revision, loaded.revision);
    assert_eq!(storage.get_vault_config().unwrap().revision, saved.revision);
    let legacy_capture: String = storage
        .connection
        .query_row(
            "SELECT value FROM workspace_settings WHERE key='capture_dir'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(legacy_capture, "old-capture");
    let disk: Value =
        serde_json::from_slice(&fs::read(dir.0.join(".wikra/config.json")).unwrap()).unwrap();
    assert_eq!(disk["capture_dir"], "New/Inbox");
    for absent in ["raw_origins", "skill_path", "unknown_key"] {
        assert!(disk.get(absent).is_none());
    }
    assert_eq!(
        storage
            .save_vault_config("none", saved.config.0.clone())
            .err()
            .unwrap()
            .code,
        "VERSION_CONFLICT"
    );
    write(
        &dir,
        ".wikra/config.json",
        r#"{"version":1,"wiki_roots":["Wiki"],"human_dirs":["wiki"]}"#,
    );
    let tie = storage.get_vault_config().unwrap();
    assert_eq!(tie.config_status, ConfigStatus::Configured);
    assert_eq!(tie.config.0.classify("wiki/Page.md"), Zone::Human);
    assert_eq!(
        storage
            .save_vault_config(&tie.revision, tie.config.0)
            .err()
            .unwrap()
            .code,
        "INVALID_INPUT"
    );

    for broken in [
        "{ broken",
        r#"{"version":2}"#,
        r#"{"version":1,"wiki_roots":["../escape"]}"#,
    ] {
        write(&dir, ".wikra/config.json", broken);
        let loaded = storage.get_vault_config().unwrap();
        assert_eq!(loaded.config_status, ConfigStatus::Corrupt);
        assert!(!loaded.diagnostics.is_empty());
        assert_ne!(loaded.revision, "none");
    }
    fs::remove_file(dir.0.join(".wikra/config.json")).unwrap();
    let missing = storage.get_vault_config().unwrap();
    assert_eq!(missing.config_status, ConfigStatus::MigratedMissing);
    assert_eq!(missing.revision, "none");
    assert!(!missing.diagnostics.is_empty());
    drop(storage);
    let mut repair =
        Storage::open(&dir.0, Path::new("other-workspace-capture"), STATE_DIR).unwrap();
    assert_eq!(
        repair.read_document_detail("wiki/Page.md").unwrap().body,
        "# 已有文件"
    );
    repair.save_draft("draft", 1, "正文可以复制").unwrap();
    assert_eq!(
        repair.load_draft("draft").unwrap().unwrap().body,
        "正文可以复制"
    );
    assert!(
        repair
            .preview_vault_metadata(None)
            .unwrap()
            .candidates
            .is_empty()
    );
    assert_eq!(
        repair
            .save_vault_config("none", saved.config.0)
            .unwrap()
            .config_status,
        ConfigStatus::Configured
    );
}

#[test]
fn path_roles_and_meta_match_whole_segments_and_exact_paths() {
    for invalid in [
        "C:relative",
        "C:/absolute",
        "/absolute",
        r"\\server\share",
        "a/../b",
        "dir/Con.txt",
        "aux",
        "LPT¹.md",
        "a/file.md:stream",
        "a/.WIKRA/b",
        "a/.FLASH-MARKING-DOWN/b",
        ".",
    ] {
        assert!(normalize_path(invalid).is_err(), "{invalid}");
    }
    assert_eq!(
        normalize_path(r" ./Team\Notes//Today/ ").unwrap(),
        "Team/Notes/Today"
    );
    let mut map = VaultConfig::standard();
    map.wiki_roots
        .extend(["wiki/Drafts/Keep".into(), "raw/notes/sub".into()]);
    map.human_dirs
        .extend(["wiki/Drafts".into(), "wiki/Copy".into()]);
    map.exclude_dirs.push("wiki/Drafts/Keep/Private".into());
    assert_eq!(map.classify(r"WiKi\Drafts\Keep\Plan.md"), Zone::Wiki);
    assert_eq!(
        map.classify("wiki/Drafts/Keep/Private/Plan.md"),
        Zone::Exclude
    );
    assert_eq!(
        map.classify("wiki/Drafts/Keep/Private2/Plan.md"),
        Zone::Wiki
    );
    assert_eq!(map.classify("wiki/Drafts/Plan.md"), Zone::Human);
    assert_eq!(map.classify("raw/notes/sub/Plan.md"), Zone::Raw);
    assert_eq!(map.classify("wiki/.Obsidian/workspace.md"), Zone::Exclude);
    assert_eq!(map.classify("README.md"), Zone::Human);
    assert_eq!(map.classify("wiki2/Drafts/Plan.md"), Zone::Human);
    assert!(map.is_meta_path("wiki/INDEX.md"));
    assert!(map.is_meta_path("skill.md"));
    assert!(!map.is_meta_path("wiki/concepts/index.md"));
    assert!(!map.is_meta_path("wiki/SKILL.md"));
    assert!(!map.is_meta_path("wiki/SCHEMA.md"));
    map.wiki_roots.push("wiki/Drafts".into());
    assert_eq!(map.classify("wiki/Drafts/Plan.md"), Zone::Human);
    assert!(map.normalize().is_err());
    for changed in [
        (Some("SKILL.md"), None, None),
        (Some("raw/schema.md"), None, None),
        (Some(".git/schema.md"), None, None),
        (None, Some("human/index.md"), None),
        (None, Some("wiki/LOG.md"), Some("wiki/log.md")),
    ] {
        let mut config = VaultConfig::standard();
        config.schema_path = changed.0.map(str::to_owned);
        config.index_path = changed.1.map(str::to_owned);
        config.log_path = changed.2.map(str::to_owned);
        assert!(config.normalize().is_err(), "{changed:?}");
    }
}

#[test]
fn junctions_and_images_check_both_logical_and_real_paths() {
    let dir = TestDir::new();
    write(&dir, "wiki/Visible.md", "# public");
    write(&dir, "private/Secret.md", "# secret");
    fs::write(dir.0.join("private/secret.png"), b"image").unwrap();
    let junction = |link: &str, target: &str| {
        let output = Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(display_local_path(&dir.0.join(link)))
            .arg(display_local_path(&dir.0.join(target)))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    junction("wiki/hidden-link", "private");
    junction("private/public-link", "wiki");
    junction("visible-link", "wiki");
    let mut storage = Storage::open(&dir.0, Path::new("notes"), STATE_DIR).unwrap();
    let mut config = VaultConfig::standard();
    config.exclude_dirs.push("private".into());
    storage.save_vault_config("none", config).unwrap();
    let files = storage.workspace_files();
    assert_eq!(files.markdown_paths().unwrap().0, ["wiki/Visible.md"]);
    assert!(files.read_markdown("visible-link/Visible.md").is_ok());
    for path in [
        "./PRIVATE/public-link/Visible.md",
        "wiki/hidden-link/Secret.md",
    ] {
        assert!(files.read_markdown(path).is_err(), "{path}");
    }
    assert!(
        files
            .read_local_image(Some("wiki/Visible.md"), "hidden-link/secret.png")
            .is_err()
    );
    assert!(
        storage
            .create_wiki_target("wiki/hidden-link/new/Hidden.md")
            .is_err()
    );
    assert!(!dir.0.join("private/new").exists());
    for link in ["wiki/hidden-link", "private/public-link", "visible-link"] {
        fs::remove_dir(dir.0.join(link)).unwrap();
    }
}

#[test]
fn synthetic_outter_brain_binds_in_place_and_keeps_private_material_out_of_all_writers() {
    let dir = TestDir::new();
    for (path, body) in [
        ("00-inbox/Notes.md", "# 待整理"),
        ("10-people/Team.md", "# 人工资料\nprivate-human-sentinel"),
        ("20-projects/Start.md", "# 项目"),
        ("20-projects/A/README.md", "# A"),
        ("20-projects/B/README.md", "# B"),
        ("20-projects/B/plan.txt", "source material"),
        (
            "30-decisions/2026-07-01-Cache.md",
            "# Cache\n\n## 策略\n人工决策",
        ),
        ("50-work/work-weekly/Week.md", "# 周报"),
        (
            "70-knowledge/SCHEMA.md",
            "# 规则\n\n## 全局\n需保留可验证短引",
        ),
        ("70-knowledge/系统/Overview.md", "# 架构"),
        ("70-knowledge/流程/Flow.md", "# 流程"),
        ("70-knowledge/drafts/Draft.md", "# 人工草稿"),
        ("90-raw/Research.md", "# 调研"),
        ("output/Dump.md", "# 生成缓存"),
        ("99-private/Hidden.md", "# private-index-sentinel"),
        ("99-private/Nested/SCHEMA.md", "# secret schema"),
    ] {
        write(&dir, path, body);
    }
    let mut storage = Storage::open(&dir.0, Path::new("50-work/work-weekly"), STATE_DIR).unwrap();
    let state = storage.get_vault_config().unwrap();
    assert_eq!(state.config_status, ConfigStatus::Sidecar);
    assert_eq!(state.revision, "none");
    assert!(state.config.0.wiki_roots.is_empty());
    assert!(!dir.0.join(".wikra/config.json").exists());
    assert!(!dir.0.join("raw").exists());
    assert_eq!(
        storage
            .read_document_detail("70-knowledge/系统/Overview.md")
            .unwrap()
            .zone,
        Zone::Human
    );

    storage.save_draft("draft", 1, "历史登记随手记").unwrap();
    let history = storage
        .save_record("old-capture", "draft", 1, "历史登记随手记")
        .unwrap();
    let hidden = "99-private/Hidden.md";
    let hidden_id = storage.ensure_note_for_source(hidden).unwrap();
    storage
        .connection
        .execute(
            "UPDATE notes SET draft_id='legacy-capture' WHERE id = ?1",
            [&hidden_id],
        )
        .unwrap();
    storage.connection.execute("INSERT INTO capture_buffer_queue (note_id, queued_at, due_at) VALUES (?1, '2026-11-30', 0)", [&hidden_id]).unwrap();
    let mut search = storage.search_reader().unwrap();
    assert_eq!(
        search
            .search_records("private-index-sentinel", None, None, 0)
            .unwrap()
            .0
            .len(),
        1
    );
    let old_turn = storage
        .prepare_chat_turn(None, "private-index-sentinel")
        .unwrap();
    assert_eq!(old_turn.citations[0].path, hidden);
    let old_chat = storage
        .commit_chat_turn(&old_turn, "旧问题", "private-old-answer")
        .unwrap();
    storage
        .create_conflict(
            "private-conflict",
            None,
            Some(hidden),
            "private-old-conflict",
            None,
            None,
            "本地文字",
        )
        .unwrap();

    let scan = storage
        .scan_vault_mapping(&["99-private".into()], None)
        .unwrap();
    let private = scan
        .dirs
        .iter()
        .find(|row| row.path == "99-private")
        .unwrap();
    assert!(
        private.excluded_by_draft && private.md_count.is_none() && private.non_md_count.is_none()
    );
    assert!(
        !scan
            .dirs
            .iter()
            .any(|row| row.path.starts_with("99-private/"))
    );
    assert_eq!(scan.schema_candidates, ["70-knowledge/SCHEMA.md"]);
    let risks: HashSet<_> = scan
        .dirs
        .iter()
        .flat_map(|row| row.risks.iter().map(|r| r.kind))
        .collect();
    assert_eq!(
        risks,
        HashSet::from([
            "mixed_directory",
            "duplicate_stem",
            "domain_bucket_subdirs",
            "nested_schema_found"
        ])
    );
    let mut config = scan.recommended_config.0;
    assert_eq!(config.new_page_dir.as_deref(), Some("70-knowledge/_wikra"));
    assert_eq!(config.type_dirs.decision.as_deref(), Some("30-decisions"));
    assert_eq!(config.classify("70-knowledge/drafts/Draft.md"), Zone::Human);
    config.capture_dir = "00-inbox".into();
    config.clips_dir = "00-inbox/clips".into();
    config.wiki_roots.push("50-work".into());
    config.index_path = Some("70-knowledge/_wikra/Index.md".into());
    config.log_path = Some("70-knowledge/_wikra/Log.md".into());
    let error = AppError::from(
        storage
            .save_vault_config("none", config.clone())
            .err()
            .unwrap(),
    );
    assert_eq!(error.code, "RAW_ORIGIN_CONFLICT");
    assert!(error.safe_message.contains("50-work/work-weekly"));
    assert!(!dir.0.join(".wikra/config.json").exists());

    config.raw_dirs.push("50-work/work-weekly".into());
    let state = storage.save_vault_config("none", config).unwrap();
    assert_eq!(state.config_status, ConfigStatus::Configured);
    assert!(
        state
            .registered_raw_dirs
            .iter()
            .any(|r| r.path == "50-work/work-weekly" && r.count == 1)
    );
    assert_eq!(
        storage
            .read_document_detail(&history.relative_path)
            .unwrap()
            .zone,
        Zone::Raw
    );
    assert!(storage.read_document_detail(hidden).is_err());
    assert!(
        search
            .search_records("private-index-sentinel", None, None, 0)
            .unwrap()
            .0
            .is_empty()
    );
    assert!(storage.connection.query_row("SELECT NOT EXISTS(SELECT 1 FROM search_documents WHERE relative_path LIKE '99-private/%')", [], |r| r.get::<_, bool>(0)).unwrap());
    assert!(storage.prepare_buffer_batch(&[hidden_id]).is_err());
    assert!(storage.read_note_markdown(hidden).is_err());
    assert!(storage.read_note_markdown("10-people/Team.md").is_err());
    assert!(storage.create_wiki_target("10-people/Denied.md").is_err());
    let chat = storage
        .prepare_chat_turn(
            Some(&old_chat.conversation.id),
            "private-conflict private-human-sentinel",
        )
        .unwrap();
    let prompt = json!(chat.model_messages("当前问题")).to_string();
    for secret in [
        "private-index-sentinel",
        "private-old-answer",
        "private-old-conflict",
        "private-human-sentinel",
    ] {
        assert!(!prompt.contains(secret), "{secret} in {prompt}");
    }

    let lint = storage.run_structure_lint().unwrap();
    assert!(
        lint.findings.iter().any(|issue| issue.rule == "index_drift"
            && issue.page_path == "70-knowledge/_wikra/Index.md")
    );
    assert!(
        lint.findings
            .iter()
            .all(|issue| !issue.page_path.starts_with("99-private")
                && !issue.page_path.contains("/drafts/"))
    );
    let non_meta = storage
        .preview_semantic_lint(&SemanticLintScope::Folder {
            path: "70-knowledge".into(),
        })
        .unwrap();
    assert_eq!(non_meta.page_count, 2);

    let clip = storage
        .create_inbox_item(
            prepare_clip(
                "[[Cache]] 使用本地索引。\n\n更新必须可重放。".into(),
                Some("工作材料".into()),
            )
            .unwrap(),
        )
        .unwrap();
    let item = storage
        .prepare_inbox_compile(&clip.summary.id, CompileMode::Full)
        .unwrap()
        .unwrap();
    let context = storage.prepare_compilation(&item.sources).unwrap();
    assert!(
        context.input["schema"]
            .as_str()
            .unwrap()
            .contains("需保留可验证短引")
    );
    assert!(!context.single_step);
    let decision = context
        .candidates
        .iter()
        .position(|&i| context.catalog.docs[i].path == "30-decisions/2026-07-01-Cache.md")
        .unwrap();
    let output = fixture_output(
        context,
        &item.sources,
        json!({
            "summary":"本地索引设计",
            "routes":[
                {"target":format!("c{}", decision + 1),"units":["s1"],"relation":"extends"},
                {"target":{"new":{"type":"concept","title":"本地索引"}},"units":["s1","s2"],"relation":"extends"}
            ],
            "ops":[
                {"op":"append_section","page":"p1","heading":"补充","claims":[
                    {"source":"s1","quote":"使用本地索引。","text":"采用本地索引"}
                ]},
                {"op":"create_page","page":"n1","lead":"","sections":[{"heading":"原理","claims":[
                    {"source":"s1","quote":"使用本地索引。","text":"采用本地索引"},
                    {"source":"s2","quote":"更新必须可重放。","text":"支持重放"}
                ]}]}
            ]
        }),
    );
    let result = storage
        .apply_inbox_compilation(&item, "fixture", output)
        .unwrap()
        .compile_summary
        .unwrap();
    assert_eq!((result.applied, result.pending), (1, 1));
    assert!(dir.0.join("70-knowledge/_wikra/本地索引.md").is_file());
    assert!(dir.0.join("70-knowledge/_wikra/Index.md").is_file());
    assert!(
        fs::read_to_string(dir.0.join("70-knowledge/_wikra/Log.md"))
            .unwrap()
            .contains("本地索引设计")
    );
    assert!(!dir.0.join("wiki").exists());
    assert!(
        storage
            .prepare_compilation(&[Source {
                path: hidden.into(),
                title: "私密".into(),
                text: "不许送出".into()
            }])
            .is_err()
    );
}

#[test]
fn fills_only_safe_metadata_preserves_exact_bytes_and_can_revert_each_page() {
    let dir = TestDir::new();
    let first = "30-decisions/2026-07-01-Choice.md";
    let second = "30-decisions/2024-02-29-Plan.md";
    let original = "\u{feff}---\r\n# 用户注释\r\nplugin:\r\n  categories:\r\n    - 中文\r\ntitle: 我的选择\r\n---\r\n# 保留正文\r\n\r\n<!-- wikra-protect:start -->\r\n人工段落\r\n<!-- wikra-protect:end -->";
    let bare = "# 没有 Frontmatter\n\n正文";
    for (path, text) in [
        (first, original),
        (second, bare),
        ("70-knowledge/Topic.md", "# 不猜类型或日期"),
        ("30-decisions/2026-02-30-Impossible.md", "# 非法日期"),
        (
            "30-decisions/Existing.md",
            "---\ndoctype: decision\ncreatedAt: 2020-01-01\n---\n# 兼容旧字段",
        ),
        (
            "30-decisions/Manual.md",
            "---\nwikra-managed: false\n---\n# 手工",
        ),
        (
            "30-decisions/Open.md",
            "<!-- wikra-protect:start -->\n人工区",
        ),
        ("30-decisions/OpenYaml.md", "---\ntitle: no end\n"),
        (
            "30-decisions/Quote.md",
            "---\n\"type\": decision\n---\n# 引号键",
        ),
        ("30-decisions/Merge.md", "---\n<<: *defaults\n---\n# 合并键"),
        (
            "30-decisions/Duplicate.md",
            "---\ntitle: A\ntitle: B\n---\n# 重复键",
        ),
        (
            "30-decisions/Multiline.md",
            "---\ntitle: \"multiline\n  value\"\n---\n# 需人工处理",
        ),
        ("30-decisions/Index.md", "# 配置的索引"),
        ("70-knowledge/Drafts/2026-01-01-Draft.md", "# 人工区"),
        ("70-knowledge/Private/2026-01-01-Hidden.md", "# 排除区"),
    ] {
        write(&dir, path, text);
    }
    let mut storage = Storage::open(&dir.0, Path::new("raw/notes"), STATE_DIR).unwrap();
    let mut config = VaultConfig::unbound("raw/notes".into());
    config.wiki_roots = vec!["30-decisions".into(), "70-knowledge".into()];
    config.type_dirs.decision = Some("30-decisions".into());
    config.human_dirs = vec!["70-knowledge/Drafts".into()];
    config.exclude_dirs.push("70-knowledge/Private".into());
    config.index_path = Some("30-decisions/Index.md".into());
    let config = storage.save_vault_config("none", config).unwrap();
    let preview = storage.preview_vault_metadata(None).unwrap();
    assert_eq!(preview.config_revision, config.revision);
    let row = preview
        .candidates
        .iter()
        .find(|row| row.path == first)
        .unwrap();
    assert!(row.has_bom && row.has_comments_or_custom_fields && row.has_frontmatter);
    assert_eq!(row.line_ending, "crlf");
    assert_eq!(row.before_head, original);
    let planned = original.replace(
        "\r\n---\r\n# 保留",
        "\r\ntype: decision\r\ncreated: 2026-07-01\r\n---\r\n# 保留",
    );
    assert_eq!(row.after_head, planned);
    assert_eq!(preview.manual_only[0].path, "70-knowledge/Topic.md");
    assert_eq!(preview.manual_only[0].notes.len(), 2);
    let invalid_date = preview
        .candidates
        .iter()
        .find(|row| row.path.contains("Impossible"))
        .unwrap();
    assert_eq!(invalid_date.suggestions.len(), 1);
    assert_eq!(invalid_date.missing_manual_notes.len(), 1);
    for (kind, count) in [
        ("managed_false", 1),
        ("unclosed_block", 2),
        ("complex_yaml", 4),
    ] {
        assert_eq!(
            preview
                .skipped
                .iter()
                .filter(|row| row.reason_kind == kind)
                .count(),
            count
        );
    }
    let scoped = storage
        .preview_vault_metadata(Some(r"./70-knowledge\"))
        .unwrap();
    assert!(scoped.candidates.is_empty() && scoped.skipped.is_empty());
    assert_eq!(scoped.manual_only.len(), 1);
    assert!(
        storage
            .preview_vault_metadata(Some("70-knowledge/Drafts"))
            .is_err()
    );
    for date in ["2026-02-30", "1900-02-29", "0000-01-01", "2026-01-011"] {
        assert!(filename_date(&format!("{date}.md")).is_none(), "{date}");
    }
    assert_eq!(filename_date("2000-02-29-合法.md"), Some("2000-02-29"));

    let picks: Vec<_> = [first, second]
        .into_iter()
        .map(|path| {
            let row = preview
                .candidates
                .iter()
                .find(|row| row.path == path)
                .unwrap();
            MetadataBackfillSelectionDto {
                path: path.into(),
                expected_hash: row.expected_hash.clone(),
                fields: vec![MetadataField::Type, MetadataField::Created],
            }
        })
        .collect();
    write(&dir, second, "外部编辑");
    let conflict = storage
        .apply_vault_metadata(&preview.config_revision, &picks)
        .err()
        .unwrap();
    assert_eq!(conflict.code, "VERSION_CONFLICT");
    assert!(conflict.safe_message.contains(second));
    assert_eq!(fs::read_to_string(dir.0.join(first)).unwrap(), original);
    assert!(storage.apply_vault_metadata("stale", &picks).is_err());
    write(&dir, second, bare);
    let result = storage
        .apply_vault_metadata(&preview.config_revision, &picks)
        .unwrap();
    assert_eq!(result.updated_count, 2);
    let changeset = result.changeset.unwrap();
    assert_eq!(changeset.trigger, "原位元信息补齐");
    assert_eq!(changeset.pages.len(), 2);
    assert_eq!(fs::read_to_string(dir.0.join(first)).unwrap(), planned);
    let filled_bare = format!("---\ntype: decision\ncreated: 2024-02-29\n---\n{bare}");
    assert_eq!(fs::read_to_string(dir.0.join(second)).unwrap(), filled_bare);

    let done: Vec<_> = [(first, &planned), (second, &filled_bare)]
        .into_iter()
        .map(|(path, body)| MetadataBackfillSelectionDto {
            path: path.into(),
            expected_hash: revision_hash(body.as_bytes()),
            fields: vec![MetadataField::Type, MetadataField::Created],
        })
        .collect();
    let again = storage
        .apply_vault_metadata(&preview.config_revision, &done)
        .unwrap();
    assert_eq!(again.updated_count, 0);
    assert!(again.changeset.is_none());
    assert_eq!(
        storage
            .connection
            .query_row("SELECT count(*) FROM wikra_changesets", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    write(&dir, second, "保留外部编辑");
    let partial = storage.revert_changeset(&changeset.id).unwrap();
    assert_eq!(partial.restored, [first]);
    assert_eq!(partial.kept_modified, [second]);
    assert_eq!(fs::read_to_string(dir.0.join(first)).unwrap(), original);
    assert_eq!(
        fs::read_to_string(dir.0.join(second)).unwrap(),
        "保留外部编辑"
    );
    write(&dir, second, &filled_bare);
    assert_eq!(
        storage.revert_changeset(&changeset.id).unwrap().restored,
        [second]
    );
    assert_eq!(fs::read_to_string(dir.0.join(second)).unwrap(), bare);
    assert!(
        Catalog::load(&storage)
            .unwrap()
            .docs
            .iter()
            .find(|doc| doc.path == first)
            .unwrap()
            .created_at
            .as_deref()
            == Some("2026-07-01")
    );
}

#[test]
fn knowledge_graph_excludes_unlinked_and_human_only_noise_while_keeping_wiki_bridges() {
    let dir = TestDir::new();
    let mut cfg = VaultConfig::unbound("90-raw".into());
    cfg.wiki_roots = vec!["70-knowledge".into()];
    cfg.raw_dirs = vec!["90-raw".into()];
    cfg.human_dirs = vec!["10-people".into(), "20-projects".into()];
    cfg.clips_dir = "90-raw/clips".into();
    write(
        &dir,
        ".wikra/config.json",
        &serde_json::to_string_pretty(&cfg).unwrap(),
    );
    write(&dir, "90-raw/Clip1.md", "# 原文\n\n第一段关键原始依据。");
    write(
        &dir,
        "70-knowledge/ConceptA.md",
        "# 概念 A\n\n参见 [[ConceptB]] 与 [[20-projects/LinkedProj|项目]]。[^c1]\n\n[^c1]: [[90-raw/Clip1|原文]] —— “第一段关键原始依据。”\n",
    );
    write(&dir, "70-knowledge/ConceptB.md", "# 概念 B\n\n补充说明。");
    write(
        &dir,
        "70-knowledge/OrphanWiki.md",
        "# 孤立知识页\n\n暂无双链。",
    );
    write(
        &dir,
        "20-projects/LinkedProj.md",
        "# 关联项目\n\n被知识页引用。",
    );
    write(
        &dir,
        "20-projects/Meeting.md",
        "# 会议纪要\n\n仅指向 [[20-projects/ProjectReadme|总览]]。",
    );
    write(&dir, "20-projects/ProjectReadme.md", "# 项目总览");
    write(
        &dir,
        "10-people/Alice.md",
        "# Alice\n\n无任何关联的人工档案。",
    );

    let storage = Storage::open(&dir.0, Path::new("90-raw"), STATE_DIR).unwrap();
    let graph = storage.get_knowledge_graph(false).unwrap();
    let has_node = |path: &str| graph.nodes.iter().find(|node| node.id == path);

    assert_eq!(
        has_node("70-knowledge/ConceptA.md").unwrap().zone,
        Zone::Wiki
    );
    assert_eq!(
        has_node("70-knowledge/ConceptB.md").unwrap().zone,
        Zone::Wiki
    );
    let orphan = has_node("70-knowledge/OrphanWiki.md").unwrap();
    assert_eq!(orphan.zone, Zone::Wiki);
    assert!(orphan.is_orphan);

    let linked_proj = has_node("20-projects/LinkedProj.md").unwrap();
    assert_eq!(linked_proj.zone, Zone::Human);
    assert_eq!(linked_proj.degree, 1);
    assert!(!linked_proj.is_orphan);

    let raw_clip = has_node("90-raw/Clip1.md").unwrap();
    assert_eq!(raw_clip.zone, Zone::Raw);
    assert_eq!(raw_clip.degree, 1);

    assert!(has_node("20-projects/Meeting.md").is_none());
    assert!(has_node("20-projects/ProjectReadme.md").is_none());
    assert!(has_node("10-people/Alice.md").is_none());
    assert!(
        !graph
            .edges
            .iter()
            .any(|edge| edge.from == "20-projects/Meeting.md"
                && edge.to == "20-projects/ProjectReadme.md")
    );
}
