#![cfg(windows)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use serde_json::{Value, json};

struct Vault(PathBuf);

impl Vault {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "Wikra MCP {} {now} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        for folder in [
            "wiki/concepts",
            "raw/share",
            "raw/private",
            ".flash-marking-down",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        Self(root)
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

fn call(id: u64, name: &str, args: Value) -> Value {
    rpc(id, "tools/call", json!({"name":name,"arguments":args}))
}

fn exchange(root: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wikra-mcp"))
        .arg("--vault")
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for request in requests {
            writeln!(stdin, "{request}").unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn content(value: &Value) -> &Value {
    &value["result"]["structuredContent"]
}

fn live_exchange(root: &Path, action: impl FnOnce(&mut dyn FnMut(Value) -> Value)) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wikra-mcp"))
        .arg("--vault")
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    action(&mut |request| {
        writeln!(stdin, "{request}").unwrap();
        stdin.flush().unwrap();
        let mut text = String::new();
        stdout.read_line(&mut text).unwrap();
        serde_json::from_str(&text).unwrap()
    });
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
}

#[test]
fn real_stdio_round_trip_without_creating_or_migrating_state_files() {
    let vault = Vault::new();
    fs::write(
        vault.0.join("wiki/concepts/Welcome.md"),
        "# Welcome\n\nA shared overview.",
    )
    .unwrap();
    fs::write(vault.0.join("SCHEMA.md"), "# Vault schema").unwrap();
    fs::write(vault.0.join("README.md"), "# Human root never exported").unwrap();
    fs::write(
        vault.0.join(".flash-marking-down/Hidden.md"),
        "# Secret never exported",
    )
    .unwrap();
    let state = vault.0.join(".flash-marking-down");
    let mut calls = vec![
        rpc(1, "initialize", json!({"protocolVersion":"2025-06-18"})),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        rpc(2, "ping", json!({})),
        rpc(3, "tools/list", json!({})),
        call(4, "search", json!({"query":"welcome"})),
        call(
            5,
            "read_page",
            json!({"path":".flash-marking-down/Hidden.md"}),
        ),
        rpc(6, "resources/list", json!({})),
        rpc(7, "resources/read", json!({"uri":"wikra://vault/schema"})),
        rpc(8, "resources/read", json!({"uri":"wikra://vault/index"})),
        rpc(9, "unknown", json!({})),
        call(10, "search", json!({"query":"q","limit":21})),
        call(11, "read_page", json!({"path":"README.md"})),
    ];
    let result = exchange(&vault.0, &calls);
    assert_eq!(result.len(), 11);
    assert_eq!(result[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(result[1]["result"], json!({}));
    assert_eq!(
        result[2]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["search", "read_page", "get_evidence"]
    );
    assert_eq!(content(&result[3])["indexState"], "files_only");
    assert_eq!(
        content(&result[3])["hits"][0]["path"],
        "wiki/concepts/Welcome.md"
    );
    assert_eq!(result[4]["result"]["isError"], true);
    assert_eq!(
        result[5]["result"]["resources"].as_array().unwrap().len(),
        2
    );
    assert_eq!(result[6]["result"]["contents"][0]["text"], "# Vault schema");
    assert!(
        result[7]["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Welcome")
    );
    assert_eq!(result[8]["error"]["code"], -32601);
    assert_eq!(result[9]["error"]["code"], -32602);
    assert_eq!(result[10]["result"]["isError"], true);
    assert!(!vault.0.join(".wikra").exists());
    assert_eq!(fs::read_dir(&state).unwrap().count(), 1);

    let db = Connection::open(state.join("state.sqlite")).unwrap();
    db.pragma_update(None, "application_id", i64::from_be_bytes(*b"\0\0\0\0FMD1"))
        .unwrap();
    db.pragma_update(None, "user_version", 7).unwrap();
    drop(db);
    calls.truncate(5);
    let before = fs::read(state.join("state.sqlite")).unwrap();
    let result = exchange(&vault.0, &calls);
    assert_eq!(content(&result[3])["indexState"], "files_only");
    assert_eq!(fs::read(state.join("state.sqlite")).unwrap(), before);
    assert_eq!(fs::read_dir(&state).unwrap().count(), 2);
}

#[test]
fn real_stdio_enforces_quote_only_and_explicit_folder_privacy() {
    let vault = Vault::new();
    let page = "wiki/concepts/Source.md";
    let raw = "raw/share/Evidence.md";
    let front = "---\r\nstatus: active\r\nsupersedes: [Older]\r\nsuperseded_by: []\r\nagent_export:\r\n  kind: skill\r\nwikra_pending_conflicts: [legacy]\r\n---\r\n";
    fs::write(
        vault.0.join(page),
        format!(
            "{front}# Source\r\n\r\n公开短引[^w1]。\r\n\r\n[^w1]: [来源](<{raw}>) —— “逐字短引”\r\n"
        ),
    )
    .unwrap();
    fs::write(
        vault.0.join(raw),
        "Previous context。\r\n\r\n共享搜索词，逐字短引旁有原段。\r\n\r\nNext context。",
    )
    .unwrap();
    fs::write(
        vault.0.join("raw/private/Private.md"),
        "# Private\n\n共享搜索词，保密原文。",
    )
    .unwrap();
    fs::create_dir_all(vault.0.join("notes-obsidian")).unwrap();
    fs::write(
        vault.0.join("notes-obsidian/Arch.md"),
        "# Arch\n\nExisting Obsidian knowledge page outside wiki/.",
    )
    .unwrap();
    drop(wikra::storage::Storage::open(&vault.0, Path::new("raw/notes"), ".wikra").unwrap());
    let state = vault.0.join(".wikra");
    let db_path = state.join("state.sqlite");
    let requests = [
        rpc(1, "initialize", json!({"protocolVersion":"unrecognized"})),
        call(2, "search", json!({"query":"共享搜索词"})),
        call(3, "read_page", json!({"title":"Source"})),
        call(4, "read_page", json!({"path":raw})),
        call(
            5,
            "get_evidence",
            json!({"citationRef":format!("{page}#w1")}),
        ),
        call(6, "read_page", json!({"path":"raw/private/Private.md"})),
        call(7, "read_page", json!({"path":"notes-obsidian/Arch.md"})),
    ];
    let result = exchange(&vault.0, &requests);
    assert_eq!(result[0]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(content(&result[1])["indexState"], "db");
    assert_eq!(content(&result[1])["hits"], json!([]));
    assert_eq!(content(&result[2])["frontmatter"], front);
    assert!(
        result[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("这页有")
    );
    assert_eq!(
        content(&result[2])["citations"][0]["citationRef"],
        format!("{page}#w1")
    );
    assert_eq!(result[3]["result"]["isError"], true);
    let evidence = content(&result[4]);
    assert_eq!(evidence["quote"], "逐字短引");
    assert_eq!(evidence["verified"], true);
    assert_eq!(evidence["context"], "quote");
    assert_eq!(evidence["reason"], "raw 未授权");
    assert_eq!(evidence["paragraph"], Value::Null);
    assert!(!result[4].to_string().contains("Previous context"));
    assert_eq!(result[5]["result"]["isError"], true);
    assert_eq!(result[6]["result"]["isError"], true);

    let conn = Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO workspace_settings VALUES ('mcp_raw_allow', ?1)",
        [json!(["raw/share", "wiki", "..", ".flash-marking-down"]).to_string()],
    )
    .unwrap();
    drop(conn);
    let before = fs::read(&db_path).unwrap();
    let allowed = exchange(&vault.0, &requests);
    assert_eq!(content(&allowed[1])["hits"].as_array().unwrap().len(), 1);
    assert_eq!(content(&allowed[1])["hits"][0]["path"], raw);
    assert!(
        content(&allowed[3])["body"]
            .as_str()
            .unwrap()
            .contains("共享搜索词")
    );
    let evidence = content(&allowed[4]);
    assert_eq!(evidence["context"], "paragraph");
    assert!(
        evidence["paragraph"]
            .as_str()
            .unwrap()
            .contains("Previous context")
    );
    assert!(
        evidence["paragraph"]
            .as_str()
            .unwrap()
            .contains("Next context")
    );
    assert_eq!(allowed[5]["result"]["isError"], true);
    assert_eq!(fs::read(&db_path).unwrap(), before);
    assert!(!state.join("state.sqlite-wal").exists());
    assert!(!state.join("state.sqlite-shm").exists());
    fs::write(
        state.join("config.json"),
        json!({
            "version":1, "wiki_roots":["wiki","notes-obsidian"], "raw_dirs":["raw"]
        })
        .to_string(),
    )
    .unwrap();
    let bound = exchange(&vault.0, &requests);
    assert!(
        content(&bound[6])["body"]
            .as_str()
            .unwrap()
            .contains("Existing Obsidian knowledge page")
    );
    assert_eq!(bound[3]["result"]["isError"], true);
}

#[test]
fn running_stdio_observes_raw_permission_revocation_during_wal_use() {
    let vault = Vault::new();
    let raw = "raw/share/Live.md";
    fs::write(vault.0.join(raw), "# Live\n\nprivate context").unwrap();
    let storage =
        wikra::storage::Storage::open(&vault.0, Path::new("raw/notes"), ".wikra").unwrap();
    let path = vault.0.join(".wikra/state.sqlite");
    let mut db = Connection::open(path).unwrap();
    db.execute(
        "INSERT INTO workspace_settings VALUES ('mcp_raw_allow', '[\"raw/share\"]')",
        [],
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_wikra-mcp"))
        .env("WIKRA_VAULT", &vault.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut exchange = |request: Value| -> Value {
        writeln!(stdin, "{request}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let init = exchange(rpc(
        1,
        "initialize",
        json!({"protocolVersion":"2025-03-26"}),
    ));
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    let tx = db.transaction().unwrap();
    tx.execute(
        "UPDATE workspace_settings SET value = '[]' WHERE key = 'mcp_raw_allow'",
        [],
    )
    .unwrap();
    let allowed = exchange(call(2, "read_page", json!({"path":raw})));
    assert!(
        content(&allowed)["body"]
            .as_str()
            .unwrap()
            .contains("private context")
    );
    tx.commit().unwrap();
    let denied = exchange(call(3, "read_page", json!({"path":raw})));
    assert_eq!(denied["result"]["isError"], true);
    let search = exchange(call(4, "search", json!({"query":"private context"})));
    assert_eq!(content(&search)["indexState"], "db");
    assert_eq!(content(&search)["hits"], json!([]));
    drop(stdin);
    assert!(child.wait_with_output().unwrap().status.success());
    drop(storage);
}

#[test]
fn real_stdio_d1_matrix_blocks_unbound_or_damaged_vaults_and_preserves_db_bytes() {
    let vault = Vault::new();
    let custom = "70-knowledge/Local.md";
    fs::create_dir(vault.0.join("70-knowledge")).unwrap();
    fs::write(vault.0.join(custom), "# Matrix marker").unwrap();
    fs::remove_dir(vault.0.join("wiki/concepts")).unwrap();
    fs::remove_dir(vault.0.join("wiki")).unwrap();
    let requests = [
        rpc(1, "initialize", json!({"protocolVersion":"2025-11-25"})),
        rpc(2, "ping", json!({})),
        rpc(3, "tools/list", json!({})),
        call(4, "search", json!({"query":"Matrix marker"})),
        call(5, "read_page", json!({"path":custom})),
        call(
            6,
            "get_evidence",
            json!({"citationRef":format!("{custom}#ref")}),
        ),
        rpc(7, "resources/read", json!({"uri":"wikra://vault/index"})),
        rpc(8, "resources/list", json!({})),
    ];
    let sidecar = exchange(&vault.0, &requests);
    assert_eq!(content(&sidecar[3])["hits"], json!([]));
    assert_eq!(sidecar[4]["result"]["isError"], true);
    assert_eq!(sidecar[5]["result"]["isError"], true);
    assert_eq!(sidecar[6]["error"]["code"], -32002);
    assert_eq!(sidecar[7]["result"]["resources"], json!([]));
    assert!(!vault.0.join(".wikra").exists());

    fs::create_dir(vault.0.join("wiki")).unwrap();
    fs::write(vault.0.join("wiki/Default.md"), "# Matrix marker").unwrap();
    let standard = exchange(&vault.0, &requests);
    assert_eq!(content(&standard[3])["hits"][0]["path"], "wiki/Default.md");
    assert_eq!(standard[4]["result"]["isError"], true);

    let state = vault.0.join(".wikra");
    fs::create_dir(&state).unwrap();
    let path = state.join("config.json");
    let config =
        json!({"version":1, "wiki_roots":["70-knowledge"], "raw_dirs":["raw"]}).to_string();
    fs::write(&path, &config).unwrap();
    assert_eq!(
        content(&exchange(&vault.0, &requests)[3])["indexState"],
        "files_only"
    );
    let storage = wikra::storage::Storage::open(&vault.0, Path::new("notes"), ".wikra").unwrap();
    drop(storage);
    let db_path = state.join("state.sqlite");
    let db = Connection::open(&db_path).unwrap();
    db.execute(
        "INSERT INTO workspace_settings VALUES ('vault_config_migrated','1')",
        [],
    )
    .unwrap();
    drop(db);
    let db_bytes = fs::read(&db_path).unwrap();
    let configured = exchange(&vault.0, &requests);
    assert_eq!(content(&configured[3])["indexState"], "db");
    assert_eq!(content(&configured[3])["hits"][0]["path"], custom);
    assert_eq!(fs::read_to_string(&path).unwrap(), config);
    assert_eq!(fs::read(&db_path).unwrap(), db_bytes);

    let assert_closed = |responses: Vec<Value>| {
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(responses[1]["result"], json!({}));
        assert_eq!(responses[2]["result"]["tools"].as_array().unwrap().len(), 3);
        for reply in &responses[3..6] {
            assert_eq!(reply["result"]["isError"], true, "{reply}");
        }
        for reply in &responses[6..] {
            assert_eq!(reply["error"]["code"], -32002, "{reply}");
        }
    };
    fs::write(&path, "{ damaged").unwrap();
    assert_closed(exchange(&vault.0, &requests));
    fs::remove_file(&path).unwrap();
    assert_closed(exchange(&vault.0, &requests));
    assert_eq!(fs::read(&db_path).unwrap(), db_bytes);
    assert_eq!(fs::read_dir(state).unwrap().count(), 1);
}

#[test]
fn running_stdio_reads_each_config_change_and_equal_length_renames_before_serving() {
    use std::os::windows::fs::OpenOptionsExt;

    let vault = Vault::new();
    let raw = "raw/share/Evidence.md";
    let quoted = "wiki/concepts/Source.md";
    let other = "kb/Extra.md";
    fs::create_dir(vault.0.join("kb")).unwrap();
    fs::write(vault.0.join(other), "# Additional root").unwrap();
    fs::write(vault.0.join(raw), "前一段\n\n逐字核验，私密上下文。").unwrap();
    fs::write(
        vault.0.join(quoted),
        format!("# Source\n\n[^w1]: [出处](<{raw}>) —— “逐字核验”"),
    )
    .unwrap();
    let state = vault.0.join(".wikra");
    fs::create_dir(&state).unwrap();
    let config_path = state.join("config.json");
    let mut config = json!({
        "version":1, "wiki_roots":["wiki","kb"], "raw_dirs":["raw"], "mcp_raw_allow":["raw/share"]
    });
    let save = |config: &Value| fs::write(&config_path, config.to_string()).unwrap();
    save(&config);

    live_exchange(&vault.0, |request| {
        let read = |id, path| call(id, "read_page", json!({"path":path}));
        let search = |id| call(id, "search", json!({"query":"Source"}));
        let evidence = |id| {
            call(
                id,
                "get_evidence",
                json!({"citationRef":format!("{quoted}#w1")}),
            )
        };
        assert_eq!(content(&request(evidence(1)))["context"], "paragraph");
        assert_eq!(content(&request(read(2, other)))["path"], other);
        let original_bytes = fs::read(&config_path).unwrap();
        assert_eq!(content(&request(search(3)))["indexState"], "files_only");
        assert_eq!(fs::read(&config_path).unwrap(), original_bytes);

        config["mcp_raw_allow"] = json!(["raw/other"]);
        save(&config);
        assert_eq!(
            fs::metadata(&config_path).unwrap().len() as usize,
            original_bytes.len()
        );
        let revoked = request(evidence(4));
        assert_eq!(content(&revoked)["verified"], true);
        assert_eq!(content(&revoked)["context"], "quote");
        assert_eq!(content(&revoked)["reason"], "raw 未授权");
        assert!(!revoked.to_string().contains("私密上下文"));

        config["exclude_dirs"] = json!(["raw/share"]);
        save(&config);
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(vault.0.join(raw))
            .unwrap();
        let excluded = request(evidence(5));
        assert_eq!(content(&excluded)["verified"], false);
        assert_eq!(content(&excluded)["reason"], "原文缺失");
        assert_eq!(content(&excluded)["paragraph"], Value::Null);
        assert_eq!(request(read(6, raw))["result"]["isError"], true);

        config["wiki_roots"] = json!(["wiki"]);
        save(&config);
        assert_eq!(request(read(7, other))["result"]["isError"], true);
        let renamed = "wiki/concepts/Renamd.md";
        fs::rename(vault.0.join(quoted), vault.0.join(renamed)).unwrap();
        assert_eq!(content(&request(search(8)))["hits"][0]["path"], renamed);
        assert_eq!(request(read(9, quoted))["result"]["isError"], true);

        fs::write(&config_path, "{ damaged").unwrap();
        assert_eq!(request(search(10))["result"]["isError"], true);
        assert_eq!(request(rpc(11, "ping", json!({})))["result"], json!({}));
        save(&config);
        assert_eq!(content(&request(read(12, renamed)))["path"], renamed);
        assert_eq!(
            fs::read_to_string(&config_path).unwrap(),
            config.to_string()
        );
        assert_eq!(fs::read_dir(&state).unwrap().count(), 1);
    });
}
