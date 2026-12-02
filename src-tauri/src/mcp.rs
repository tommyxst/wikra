use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::storage::wikra::documents::{
    Catalog, Document, RAW_READ_NOT_ALLOWED, SearchQuery, find_excerpt_for_terms, in_directory,
};
use crate::storage::wikra::organize::apply::index_block;
use crate::storage::{APPLICATION_ID, SCHEMA_VERSION, physical_path};
use crate::vault_config::{ConfigStatus, VaultConfig, Zone, load_parts, normalize_path};
use crate::workspace::{DEFAULT_CAPTURE_DIR, WorkspaceFiles};

pub(crate) const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
pub(crate) const TOOL_NAMES: [&str; 3] = ["search", "read_page", "get_evidence"];
const SCHEMA_URI: &str = "wikra://vault/schema";
const INDEX_URI: &str = "wikra://vault/index";

pub fn main_stdio() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1);
    let root = match args.next().as_deref() {
        Some(arg) if arg == OsStr::new("--vault") => args.next(),
        None => std::env::var_os("WIKRA_VAULT"),
        _ => None,
    };
    let Some(root) = root.filter(|_| args.next().is_none()) else {
        eprintln!("Usage: wikra-mcp --vault <absolute path>");
        return std::process::ExitCode::FAILURE;
    };
    let result = Server::open(Path::new(&root))
        .and_then(|mut server| server.serve(io::stdin().lock(), io::stdout().lock()));
    if result.is_err() {
        eprintln!("Wikra MCP: 无法打开知识库或 stdio 已断开");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}

struct Server {
    files: WorkspaceFiles,
    cache: Option<Cache>,
}

struct Cache {
    signature: (Vec<(String, i64, u64)>, Option<Vec<u8>>, bool),
    status: ConfigStatus,
    registered_raw: std::collections::HashSet<String>,
    catalog: Catalog,
}

impl Server {
    fn open(root: &Path) -> io::Result<Self> {
        Ok(Self {
            files: WorkspaceFiles::open_read_only(root)?,
            cache: None,
        })
    }

    fn serve(&mut self, reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
        for message in reader.lines() {
            let response = match serde_json::from_str::<Value>(&message?) {
                Ok(request) => self.request(request),
                Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
            };
            if let Some(response) = response {
                serde_json::to_writer(&mut writer, &response)?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    fn request(&mut self, request: Value) -> Option<Value> {
        let id = request.get("id");
        if request["jsonrpc"] != "2.0"
            || request["method"].as_str().is_none()
            || id.is_some_and(|id| !id.is_string() && !id.is_number())
        {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        }
        let method = request["method"].as_str()?;
        let id = id?.clone(); // JSON-RPC notifications, including initialized, have no response.
        let params = &request["params"];
        if !params.is_null() && !params.is_object() {
            return Some(rpc_error(id, -32602, "Invalid params"));
        }
        let result = match method {
            "initialize" => {
                let Some(version) = params["protocolVersion"].as_str() else {
                    return Some(rpc_error(id, -32602, "Invalid params"));
                };
                let protocol = VERSIONS
                    .iter()
                    .find(|&&supported| supported == version)
                    .copied()
                    .unwrap_or(VERSIONS[0]);
                Ok(
                    json!({"protocolVersion":protocol, "capabilities":{"tools":{},"resources":{}},
                    "serverInfo":{"name":"wikra","version":env!("CARGO_PKG_VERSION")}}),
                )
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools":tools()})),
            "tools/call" => self.call(params).map_err(|error| error.code()),
            "resources/list" => self
                .view()
                .map(|view| view.resources())
                .map_err(ToolError::code),
            "resources/read" => self.resource(params).map_err(|error| error.code()),
            _ => Err((-32601, "Method not found")),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err((code, message)) => rpc_error(id, code, message),
        })
    }

    fn view(&mut self) -> Result<View<'_>, ToolError> {
        self.files = WorkspaceFiles::open_read_only(self.files.root_path())
            .map_err(|_| ToolError::Unavailable)?;
        let mut db = readonly_database(&self.files);
        let path = self.files.config_path();
        let source = self.files.read_config(&path);
        loop {
            let (config, status, _) = load_parts(
                &self.files,
                db.as_ref(),
                DEFAULT_CAPTURE_DIR,
                source.as_ref(),
            );
            if status.needs_repair() {
                self.cache = None;
                return Err(ToolError::Unavailable);
            }
            let (conflicts, registered_raw) = database_metadata(db.as_ref(), &self.files, &config);
            let (mut entries, unreadable) = if status == ConfigStatus::Sidecar {
                (Vec::new(), 0)
            } else {
                self.files
                    .markdown_entries_filtered(&config)
                    .map_err(|_| ToolError::Unavailable)?
            };
            entries.retain(|entry| {
                matches!(
                    config.classify(&entry.relative_path),
                    Zone::Wiki | Zone::Raw
                ) || config.is_schema_path(&entry.relative_path)
            });
            entries.sort_unstable_by(|a, b| a.relative_path.cmp(&b.relative_path));
            let signature = (
                entries
                    .iter()
                    .map(|e| (e.relative_path.clone(), e.mtime_ns, e.file_size as u64))
                    .collect(),
                source.as_ref().ok().cloned().flatten(),
                db.is_some(),
            );
            let reuse = self.cache.as_ref().is_some_and(|cache| {
                cache.signature == signature
                    && cache.status == status
                    && cache.catalog.config == config
                    && cache.registered_raw == registered_raw
            });
            if !reuse {
                let catalog =
                    match Catalog::load_from(&self.files, db.as_ref(), config, entries, unreadable)
                    {
                        Ok(catalog) => catalog,
                        Err(_) if db.take().is_some() => continue,
                        Err(_) => return Err(ToolError::Unavailable),
                    };
                self.cache = Some(Cache {
                    signature,
                    status,
                    registered_raw,
                    catalog,
                });
            }
            return Ok(View {
                files: &self.files,
                cache: self.cache.as_ref().expect("catalog populated"),
                conflicts,
                db: db.is_some(),
            });
        }
    }

    fn call(&mut self, params: &Value) -> Result<Value, ToolError> {
        let name = params["name"].as_str().ok_or(ToolError::Params)?;
        let empty = json!({});
        let args = params.get("arguments").unwrap_or(&empty);
        if !args.is_object() {
            return Err(ToolError::Params);
        }
        let response = match name {
            "search" => {
                let args: Search = parse_args(args)?;
                if args.query.trim().is_empty() || !(1..=20).contains(&args.limit) {
                    return Err(ToolError::Params);
                }
                self.view().and_then(|view| view.search(args))
            }
            "read_page" => {
                let args: ReadPage = parse_args(args)?;
                if args.path.is_some() == args.title.is_some() || args.max_chars == 0 {
                    return Err(ToolError::Params);
                }
                self.view().and_then(|view| view.read(args))
            }
            "get_evidence" => {
                let args: Evidence = parse_args(args)?;
                self.view()
                    .and_then(|view| view.evidence(&args.citation_ref))
            }
            _ => return Err(ToolError::Params),
        };
        match response {
            Ok((mut value, prefix)) => {
                let text = format!(
                    "{prefix}{}",
                    serde_json::to_string_pretty(&value).expect("JSON value")
                );
                // Existing get_evidence clients match this value in structuredContent.
                if name == "get_evidence" && value["reason"] == RAW_READ_NOT_ALLOWED {
                    value["reason"] = json!("raw 未授权");
                }
                Ok(json!({"content":[{"type":"text","text":text}], "structuredContent":value}))
            }
            Err(ToolError::Params) => Err(ToolError::Params),
            Err(error) => {
                Ok(json!({"isError":true,"content":[{"type":"text","text":error.message()}]}))
            }
        }
    }

    fn resource(&mut self, params: &Value) -> Result<Value, ToolError> {
        let uri = params["uri"].as_str().ok_or(ToolError::Params)?;
        let view = self.view()?;
        let catalog = &view.cache.catalog;
        let text = match uri {
            SCHEMA_URI if view.cache.status != ConfigStatus::Sidecar => catalog
                .schema()
                .filter(|doc| matches!(doc.zone, Zone::Wiki | Zone::Human))
                .ok_or(ToolError::Unavailable)?
                .body
                .clone(),
            INDEX_URI if view.cache.status != ConfigStatus::Sidecar => {
                index_block(catalog, true, |doc| view.visible(doc))
            }
            _ => return Err(ToolError::Unavailable),
        };
        Ok(json!({"contents":[{"uri":uri,"mimeType":"text/markdown","text":text}]}))
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

#[derive(Clone, Copy)]
enum ToolError {
    Params,
    Unavailable,
    Ambiguous,
}

impl ToolError {
    fn message(self) -> &'static str {
        match self {
            Self::Params => "Invalid params",
            Self::Unavailable => "页面不存在、不可读取或未获得授权",
            Self::Ambiguous => "名称对应多篇页面，请使用路径",
        }
    }

    fn code(self) -> (i32, &'static str) {
        (
            if matches!(self, Self::Params) {
                -32602
            } else {
                -32002
            },
            self.message(),
        )
    }
}

fn parse_args<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, ToolError> {
    serde_json::from_value(value.clone()).map_err(|_| ToolError::Params)
}

fn readonly_database(files: &WorkspaceFiles) -> Option<Connection> {
    let path = files.existing_database_path().ok()?;
    let mut header = [0; 20];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    let mut flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
    let conn = if header[18..20] == [2, 2] {
        let sidecar = |suffix: &str| {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            PathBuf::from(name)
        };
        let wal = sidecar("-wal");
        let shm = sidecar("-shm");
        match (wal.try_exists().ok()?, shm.try_exists().ok()?) {
            (true, true) => Connection::open_with_flags(path, flags).ok()?,
            (false, false) => {
                // SQLite may otherwise create WAL sidecars even on a read-only connection.
                let shell = crate::platform::display_local_path(path);
                let mut uri = tauri::Url::from_file_path(&shell).ok()?;
                uri.set_query(Some("immutable=1"));
                flags |= OpenFlags::SQLITE_OPEN_URI;
                let conn = Connection::open_with_flags(uri.as_str(), flags).ok()?;
                if wal.try_exists().ok()? || shm.try_exists().ok()? {
                    return None;
                }
                conn
            }
            _ => return None,
        }
    } else {
        Connection::open_with_flags(path, flags).ok()?
    };
    conn.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 2000;")
        .ok()?;
    let application = conn
        .pragma_query_value(None, "application_id", |row| row.get::<_, i64>(0))
        .ok()?;
    let version = conn
        .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .ok()?;
    (application == APPLICATION_ID && version == SCHEMA_VERSION).then_some(conn)
}

type ConflictTopics = HashMap<String, Vec<(String, String)>>;

fn database_metadata(
    conn: Option<&Connection>,
    files: &WorkspaceFiles,
    config: &VaultConfig,
) -> (ConflictTopics, std::collections::HashSet<String>) {
    let mut topics = HashMap::<_, Vec<_>>::new();
    let mut raw = std::collections::HashSet::new();
    if let Some(conn) = conn {
        if let Ok(mut statement) = conn.prepare("SELECT id, topic, current_path, incoming_path FROM conflicts WHERE status = 'open' ORDER BY id")
            && let Ok(rows) = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?, row.get::<_, Option<String>>(3)?)))
        {
            for (id, topic, current, incoming) in rows.filter_map(Result::ok) {
                let visible = |path: &str| {
                    let path = physical_path(path);
                    let allows = |key: &str| config.classify(key) == Zone::Wiki || config.allows_raw(key);
                    allows(path) && files.location_key(path).is_ok_and(|key| allows(&key))
                };
                if [&current, &incoming].into_iter().flatten().any(|path| !visible(path)) {
                    continue;
                }
                for path in current.into_iter().chain(incoming) {
                    topics.entry(physical_path(&path).to_lowercase()).or_default().push((id.clone(), topic.clone()));
                }
            }
        }
        if let Ok(mut statement) = conn.prepare("SELECT raw_path FROM inbox_items UNION SELECT relative_path FROM notes WHERE draft_id <> 'manual'")
            && let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0))
        {
            raw.extend(rows.filter_map(Result::ok).map(|path| path.to_lowercase()));
        }
    }
    (topics, raw)
}

struct View<'a> {
    files: &'a WorkspaceFiles,
    cache: &'a Cache,
    conflicts: ConflictTopics,
    db: bool,
}

type ToolResult = Result<(Value, String), ToolError>;

impl View<'_> {
    fn resources(&self) -> Value {
        let mut resources = Vec::new();
        if self.cache.status != ConfigStatus::Sidecar {
            if self
                .cache
                .catalog
                .schema()
                .is_some_and(|doc| matches!(doc.zone, Zone::Wiki | Zone::Human))
            {
                resources.push(
                    json!({"uri":SCHEMA_URI,"name":"Vault schema","mimeType":"text/markdown"}),
                );
            }
            resources
                .push(json!({"uri":INDEX_URI,"name":"Vault index","mimeType":"text/markdown"}));
        }
        json!({"resources":resources})
    }

    fn allows_raw(&self, path: &str) -> bool {
        self.cache.catalog.config.allows_raw(path)
    }

    fn visible(&self, doc: &Document) -> bool {
        if doc.raw() {
            self.allows_raw(&doc.path) && !doc.meta()
        } else {
            doc.knowledge_page()
        }
    }

    fn by_path(&self, path: &str) -> Result<&Document, ToolError> {
        if self.cache.status == ConfigStatus::Sidecar {
            return Err(ToolError::Unavailable);
        }
        let config = &self.cache.catalog.config;
        let path = normalize_path(path).map_err(|_| ToolError::Unavailable)?;
        let (key, _) = self
            .files
            .markdown_file_with(&path, config, |zone| matches!(zone, Zone::Wiki | Zone::Raw))
            .map_err(|_| ToolError::Unavailable)?;
        self.cache
            .catalog
            .paths
            .get(&key.to_lowercase())
            .map(|&id| &self.cache.catalog.docs[id])
            .filter(|doc| self.visible(doc) && (!doc.raw() || self.allows_raw(&path)))
            .filter(|_| !config.is_meta_path(&path))
            .ok_or(ToolError::Unavailable)
    }

    fn pending(&self, doc: &Document) -> Vec<Value> {
        let mut seen = std::collections::HashSet::new();
        let database = self
            .conflicts
            .get(&doc.path.to_lowercase())
            .into_iter()
            .flatten()
            .filter(|(id, _)| seen.insert(id.clone()))
            .map(|(id, topic)| json!({"id":id,"topic":topic}))
            .collect::<Vec<_>>();
        database
            .into_iter()
            .chain(
                doc.parsed
                    .conflicts()
                    .into_iter()
                    .filter(|id| seen.insert(id.clone()))
                    .map(|id| json!({"id":id,"topic":"待核对冲突"})),
            )
            .collect()
    }

    fn search(&self, request: Search) -> ToolResult {
        let folder = request
            .folder
            .as_deref()
            .map(normalize_path)
            .transpose()
            .map_err(|_| ToolError::Params)?;
        let query = SearchQuery::new(&request.query);
        let mut hits = Vec::new();
        for doc in self
            .cache
            .catalog
            .docs
            .iter()
            .filter(|doc| self.visible(doc))
        {
            if request
                .kind
                .as_ref()
                .is_some_and(|kind| !kind.eq_ignore_ascii_case(&doc.doc_type))
                || folder
                    .as_ref()
                    .is_some_and(|folder| !in_directory(&doc.path, folder))
            {
                continue;
            }
            let body = &doc.body[doc.parsed.content_start..];
            if let Some(rank) = query.rank_document(doc, body) {
                let snippet = find_excerpt_for_terms(body, &query)
                    .unwrap_or_else(|| body.trim().chars().take(160).collect());
                hits.push((
                    rank,
                    json!({"path":doc.path,"title":doc.title,"type":doc.doc_type,
                    "snippet":snippet,
                    "pendingConflictCount":self.pending(doc).len()}),
                ));
            }
        }
        hits.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        let hits: Vec<_> = hits
            .into_iter()
            .take(request.limit)
            .map(|(_, hit)| hit)
            .collect();
        Ok((
            json!({"hits":hits,"indexState":if self.db {"db"} else {"files_only"}}),
            String::new(),
        ))
    }

    fn read(&self, request: ReadPage) -> ToolResult {
        let catalog = &self.cache.catalog;
        let doc = if let Some(path) = request.path.as_deref() {
            self.by_path(path)?
        } else {
            let title = request
                .title
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            let mut matching = catalog
                .names
                .get(&title)
                .into_iter()
                .flatten()
                .map(|&id| &catalog.docs[id])
                .filter(|doc| self.visible(doc));
            let page = matching.next().ok_or(ToolError::Unavailable)?;
            if matching.next().is_some() {
                return Err(ToolError::Ambiguous);
            }
            page
        };
        let pending = self.pending(doc);
        let mut warnings = Vec::new();
        if !pending.is_empty() {
            warnings.push(format!("这页有 {} 处待核对冲突", pending.len()));
        }
        if doc.parsed.blocked() {
            warnings.push("页面含未闭合的 Markdown 结构".into());
        }
        let prefix = if warnings.is_empty() {
            String::new()
        } else {
            format!("{}\n\n", warnings.join("\n"))
        };
        let body = &doc.body[doc.parsed.content_start..];
        let end = body
            .char_indices()
            .nth(request.max_chars)
            .map_or(body.len(), |(i, _)| i);
        let citations: Vec<_> = doc.parsed.footnotes.iter().map(|note| {
            let citation = catalog.citation(doc, note);
            json!({"citationRef":citation.id,"label":citation.ref_label,"rawPath":citation.raw_path,"quote":citation.quote})
        }).collect();
        let backlinks: Vec<_> = catalog
            .docs
            .iter()
            .filter(|source| {
                source.path != doc.path
                    && self.visible(source)
                    && catalog
                        .relations(source)
                        .any(|(to, _, _, _)| catalog.docs[to].path == doc.path)
            })
            .take(20)
            .map(|source| json!({"path":source.path,"title":source.title}))
            .collect();
        let frontmatter = &doc.body[..doc.parsed.content_start];
        Ok((
            json!({"path":doc.path,"title":doc.title,"frontmatter":frontmatter,
            "body":&body[..end],"truncated":end < body.len(),"warnings":warnings,
            "pendingConflicts":pending,"citations":citations,"backlinks":backlinks}),
            prefix,
        ))
    }

    fn evidence(&self, reference: &str) -> ToolResult {
        let (path, label) = reference
            .rsplit_once('#')
            .filter(|(path, label)| !path.is_empty() && !label.is_empty())
            .ok_or(ToolError::Params)?;
        let doc = self.by_path(path)?;
        if !doc.knowledge_page() {
            return Err(ToolError::Unavailable);
        }
        let note = doc
            .parsed
            .footnotes
            .iter()
            .find(|note| note.ref_label == label)
            .ok_or(ToolError::Unavailable)?;
        let citation = self
            .cache
            .catalog
            .citation_context(self.files, doc, note, |path| self.allows_raw(path));
        let context = citation.paragraph.as_ref().map(|body| {
            citation
                .prev
                .as_deref()
                .into_iter()
                .chain(std::iter::once(body.as_str()))
                .chain(citation.next.as_deref())
                .collect::<Vec<_>>()
                .join("\n\n")
                .chars()
                .take(1200)
                .collect::<String>()
        });
        let mut result = json!({"citationRef":reference,"rawPath":citation.raw_path,"quote":citation.quote,
            "verified":citation.verified,"context":if context.is_some() {"paragraph"} else {"quote"},"paragraph":context});
        if let Some(reason @ (RAW_READ_NOT_ALLOWED | "原文缺失")) = citation.reason {
            result["reason"] = json!(reason);
        }
        Ok((result, String::new()))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    folder: Option<String>,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    8
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadPage {
    path: Option<String>,
    title: Option<String>,
    #[serde(default = "default_max_chars")]
    max_chars: usize,
}

fn default_max_chars() -> usize {
    20_000
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Evidence {
    citation_ref: String,
}

fn tools() -> Value {
    json!([
        {"name":"search","description":"搜索已授权的知识库 Markdown","inputSchema":
         {"type":"object","properties":{"query":{"type":"string"},"type":{"type":"string"},"folder":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":20,"default":8}},"required":["query"],"additionalProperties":false}},
        {"name":"read_page","description":"按路径或唯一标题读取页面，先查看冲突提醒","inputSchema":
         {"type":"object","properties":{"path":{"type":"string"},"title":{"type":"string"},"maxChars":{"type":"integer","minimum":1,"default":20000}},
          "oneOf":[{"required":["path"]},{"required":["title"]}],"additionalProperties":false}},
        {"name":"get_evidence","description":"核验知识页短引并返回已授权的原文上下文","inputSchema":
         {"type":"object","properties":{"citationRef":{"type":"string"}},"required":["citationRef"],"additionalProperties":false}}
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Storage, tests::TestDir};
    use crate::workspace::{STANDARD_CAPTURE_DIR, STATE_DIR};

    #[test]
    fn evidence_explains_denied_context_while_preserving_the_protocol_reason() {
        let dir = TestDir::new();
        let mut storage =
            Storage::open(&dir.0, Path::new(STANDARD_CAPTURE_DIR), STATE_DIR).unwrap();
        storage.init_standard_vault().unwrap();
        let raw = "raw/clips/private.md";
        let page = "wiki/concepts/citation.md";
        storage
            .create_markdown_document(raw, "一行短引\n\n私密正文")
            .unwrap();
        storage
            .create_markdown_document(
                page,
                &format!("# 来源\n\n[^s1]: [原话](<{raw}>) —— “一行短引”"),
            )
            .unwrap();
        let result = Server::open(&dir.0)
            .unwrap()
            .call(&json!({
                "name": "get_evidence", "arguments": {"citationRef": format!("{page}#s1")}
            }))
            .unwrap_or_else(|err| panic!("{}", err.message()));
        assert_eq!(result["structuredContent"]["reason"], "raw 未授权");
        let display = result["content"][0]["text"].as_str().unwrap();
        assert!(display.contains(RAW_READ_NOT_ALLOWED));
        assert!(!display.contains("私密正文"));
    }

    #[test]
    fn multiword_search_ranks_phrase_full_and_partial_hits_with_or_without_db() {
        let dir = TestDir::new();
        let mut storage =
            Storage::open(&dir.0, Path::new(STANDARD_CAPTURE_DIR), STATE_DIR).unwrap();
        storage.init_standard_vault().unwrap();
        let database = storage.workspace_handle().database_path().to_owned();
        let pages = [
            ("000-弱命中", "# sqlite\n"),
            ("101-全文", "# 配置\n\nsqlite 采用 wal 模式来处理并发。"),
            (
                "102-含别名",
                "---\naliases: [WAL]\n---\n# SQLite\n\n并发读取说明。",
            ),
            ("103-精确", "# 存储入门\n\n讨论 sqlite wal 并发。"),
        ];
        for (name, body) in pages {
            storage
                .create_markdown_document(&format!("wiki/concepts/{name}.md"), body)
                .unwrap();
        }
        storage
            .create_markdown_document("wiki/entities/outside.md", "# sqlite wal 并发")
            .unwrap();
        let mut server = Server::open(&dir.0).unwrap();
        let search =
            |server: &mut Server| {
                server.call(&json!({"name":"search","arguments":{
                "query":"sqlite wal 并发", "type":"concept", "folder":"wiki/concepts", "limit":4
            }})).unwrap_or_else(|err| panic!("{}", err.message()))["structuredContent"].clone()
            };
        let check = |result: &Value, index_state| {
            assert_eq!(result["indexState"], index_state);
            assert_eq!(
                result["hits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|hit| hit["path"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                [
                    "wiki/concepts/103-精确.md",
                    "wiki/concepts/102-含别名.md",
                    "wiki/concepts/101-全文.md",
                    "wiki/concepts/000-弱命中.md"
                ],
            );
            assert!(
                result["hits"][1]["snippet"]
                    .as_str()
                    .unwrap()
                    .contains("并发读取说明")
            );
        };
        check(&search(&mut server), "db");
        drop(storage);
        fs::remove_file(database).unwrap();
        check(&search(&mut server), "files_only");
    }
}
