use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::capture_commands::{
    active_or_resumed_workspace, active_workspace, active_workspace_root, capture_is_active,
    ensure_main_window, show_workbench_window,
};
use crate::dto::AppError;
use crate::dto::wikra::{ClipperStatusDto, PendingClipOpenDto, PendingClipperPairDto};
use crate::platform::{
    credential_exists, display_local_path, open_folder_in_explorer, read_credential,
    register_wikra_protocol, unregister_wikra_protocol, wikra_protocol_status, write_credential,
};
use crate::settings::{self, DEFAULT_CLIPPER_PORT};
use crate::storage::wikra::inbox::BrowserClipInput;

const STAGE: &str = "clipper";
const CLIPPER_TOKEN_TARGET: &str = "Wikra/clipper/token";
const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(5);
const PAIR_TTL: Duration = Duration::from_secs(60);
const COMPLETED_CACHE_LIMIT: usize = 64;
const PORT_PROBE_SPAN: u16 = 4;
const MAX_CONCURRENT_CONNS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PairDecision {
    Pending,
    Approved,
    Rejected,
}

struct PendingPair {
    pair_id: String,
    origin: String,
    code: String,
    client_name: String,
    expires_at: Instant,
    decision: PairDecision,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClipHttpResponse {
    item_id: String,
    raw_path: String,
    duplicated: bool,
    stub_completed: bool,
    previous_clip_date: Option<String>,
    opened: bool,
    focus_deferred_reason: Option<String>,
}

struct ServerHandle {
    stop: Arc<AtomicBool>,
    bound_port: u16,
    thread: Option<JoinHandle<()>>,
}

struct ClipperRuntime {
    configured_enabled: bool,
    configured_port: u16,
    bound_port: Option<u16>,
    last_error: Option<String>,
    server: Option<ServerHandle>,
    pending_pair: Option<PendingPair>,
    pending_open: Option<PendingClipOpenDto>,
    main_frontend_ready: bool,
    completed_order: VecDeque<String>,
    completed_cache: HashMap<String, ClipHttpResponse>,
}

impl Default for ClipperRuntime {
    fn default() -> Self {
        Self {
            configured_enabled: true,
            configured_port: DEFAULT_CLIPPER_PORT,
            bound_port: None,
            last_error: None,
            server: None,
            pending_pair: None,
            pending_open: None,
            main_frontend_ready: false,
            completed_order: VecDeque::new(),
            completed_cache: HashMap::new(),
        }
    }
}

pub(crate) fn mark_main_window_destroyed(app: &AppHandle) {
    let inner = &app.state::<ClipperState>().runtime;
    if let Ok(mut rt) = inner.lock() {
        rt.main_frontend_ready = false;
    }
}

pub(crate) struct ClipperState {
    runtime: Arc<Mutex<ClipperRuntime>>,
    lifecycle: Arc<Mutex<()>>,
    active_conns: Arc<AtomicUsize>,
}

impl Default for ClipperState {
    fn default() -> Self {
        Self {
            runtime: Arc::new(Mutex::new(ClipperRuntime::default())),
            lifecycle: Arc::new(Mutex::new(())),
            active_conns: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) fn init(app: &AppHandle) {
    let prefs = settings::settings_path(app)
        .and_then(|path| settings::read(&path))
        .unwrap_or_default();
    let _ = ensure_clipper_token();
    let _ = reconfigure_server(app, prefs.clipper_enabled, prefs.clipper_port);
}

pub(crate) fn shutdown(app: &AppHandle) {
    if let Some(state) = app.try_state::<ClipperState>() {
        let _guard = state.lifecycle.lock().unwrap();
        stop_server_locked(&state.runtime);
    }
}

fn stop_server_locked(inner: &Arc<Mutex<ClipperRuntime>>) {
    let handle = {
        let mut rt = inner.lock().unwrap();
        rt.bound_port = None;
        rt.server.take()
    };
    if let Some(mut handle) = handle {
        handle.stop.store(true, Ordering::SeqCst);
        let addr: SocketAddr = ([127, 0, 0, 1], handle.bound_port).into();
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(120));
        if let Some(thread) = handle.thread.take() {
            let _ = thread.join();
        }
    }
}

fn reconfigure_server(app: &AppHandle, enabled: bool, port: u16) -> Result<(), AppError> {
    let state = app.state::<ClipperState>();
    let _lifecycle_guard = state.lifecycle.lock().unwrap();
    let inner = state.runtime.clone();
    let active_conns = state.active_conns.clone();

    stop_server_locked(&inner);
    {
        let mut rt = inner.lock().unwrap();
        rt.configured_enabled = enabled;
        rt.configured_port = port;
        rt.last_error = None;
    }
    if !enabled {
        return Ok(());
    }
    let mut last_err = None;
    let mut bound = None;
    for offset in 0..=PORT_PROBE_SPAN {
        let Some(candidate) = port.checked_add(offset) else {
            break;
        };
        match TcpListener::bind(("127.0.0.1", candidate)) {
            Ok(listener) => {
                bound = Some((candidate, listener));
                break;
            }
            Err(err) => last_err = Some(err.to_string()),
        }
    }
    let Some((bound_port, listener)) = bound else {
        let msg = format!(
            "无法监听本机剪藏端口 {port}–{}（{}）",
            port.saturating_add(PORT_PROBE_SPAN),
            last_err.unwrap_or_else(|| "端口被占用".to_owned())
        );
        inner.lock().unwrap().last_error = Some(msg.clone());
        return Err(AppError::from_message("PORT_UNAVAILABLE", STAGE, true, msg));
    };
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let app_handle = app.clone();
    let state_arc = inner.clone();
    let conns_arc = active_conns.clone();
    let thread = thread::Builder::new()
        .name("wikra-clipper-http".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    continue;
                };
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                // Enforce bounded concurrent worker threads.
                let prev = conns_arc.fetch_add(1, Ordering::SeqCst);
                if prev >= MAX_CONCURRENT_CONNS {
                    conns_arc.fetch_sub(1, Ordering::SeqCst);
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                    write_http_response(
                        &mut stream,
                        503,
                        "Service Unavailable",
                        None,
                        Some(&json_err("BUSY", "本地剪藏服务繁忙，请稍后重试")),
                    );
                    continue;
                }
                let guard = ConnGuard(conns_arc.clone());
                let app_clone = app_handle.clone();
                let state_clone = state_arc.clone();
                let worker_stop = stop_flag.clone();
                if thread::Builder::new()
                    .name("wikra-clipper-req".into())
                    .spawn(move || {
                        let _conn_guard = guard;
                        handle_connection(
                            stream,
                            bound_port,
                            &app_clone,
                            &state_clone,
                            &worker_stop,
                        );
                    })
                    .is_err()
                {
                    // Guard drops automatically if thread spawn fails.
                }
            }
        })
        .map_err(|err| {
            AppError::from_message(
                "THREAD_FAILED",
                STAGE,
                true,
                format!("无法启动本机剪藏监听线程：{err}"),
            )
        })?;
    let mut rt = inner.lock().unwrap();
    rt.bound_port = Some(bound_port);
    rt.last_error = None;
    rt.server = Some(ServerHandle {
        stop,
        bound_port,
        thread: Some(thread),
    });
    Ok(())
}

fn generate_random_hex(bytes: usize) -> Result<String, String> {
    let mut raw = vec![0u8; bytes];
    getrandom::fill(&mut raw).map_err(|err| err.to_string())?;
    let mut out = String::with_capacity(bytes * 2);
    for b in raw {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn generate_pair_code() -> Result<String, String> {
    // Uniform rejection sampling over u32 to avoid modulo bias.
    const LIMIT: u32 = (u32::MAX / 1_000_000) * 1_000_000;
    loop {
        let mut buf = [0u8; 4];
        getrandom::fill(&mut buf).map_err(|err| err.to_string())?;
        let val = u32::from_be_bytes(buf);
        if val < LIMIT {
            return Ok(format!("{:06}", val % 1_000_000));
        }
    }
}

fn ensure_clipper_token() -> Result<String, String> {
    if let Ok(Some(existing)) = read_credential(CLIPPER_TOKEN_TARGET, false)
        && existing.len() >= 32
    {
        return Ok(existing);
    }
    let token = generate_random_hex(32)?;
    write_credential(CLIPPER_TOKEN_TARGET, &token).map_err(|err| err.to_string())?;
    Ok(token)
}

fn reset_clipper_token_internal() -> Result<String, String> {
    let token = generate_random_hex(32)?;
    write_credential(CLIPPER_TOKEN_TARGET, &token).map_err(|err| err.to_string())?;
    Ok(token)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn token_matches(candidate: Option<&str>) -> bool {
    let Some(candidate) = candidate.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok(Some(expected)) = read_credential(CLIPPER_TOKEN_TARGET, false) else {
        return false;
    };
    ct_eq(candidate.as_bytes(), expected.as_bytes())
}

// ============================================================================
// Bounded Two-Phase HTTP/1.1 Parser & Security Guard (httparse 1.10.1)
// ============================================================================

struct ParsedHttpHead {
    method: String,
    path: String,
    query: String,
    host: Option<String>,
    origin: Option<String>,
    content_type: Option<String>,
    token: Option<String>,
    content_length: usize,
    preloaded_body: Vec<u8>,
}

enum ParseError {
    BadRequest(&'static str),
    HeadersTooLarge,
    LengthRequired,
    PayloadTooLarge,
    Timeout,
}

trait DeadlineReader: Read {
    fn set_deadline_timeout(&mut self, remaining: Duration);
}

impl DeadlineReader for TcpStream {
    fn set_deadline_timeout(&mut self, remaining: Duration) {
        let _ = self.set_read_timeout(Some(remaining.max(Duration::from_millis(1))));
    }
}

#[cfg(test)]
impl<T: AsRef<[u8]>> DeadlineReader for std::io::Cursor<T> {
    fn set_deadline_timeout(&mut self, _remaining: Duration) {}
}

fn read_http_headers<R: DeadlineReader>(
    reader: &mut R,
    deadline: Instant,
) -> Result<ParsedHttpHead, ParseError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            if pos + 4 > MAX_HEADER_BYTES {
                return Err(ParseError::HeadersTooLarge);
            }
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(ParseError::HeadersTooLarge);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(ParseError::Timeout);
        };
        reader.set_deadline_timeout(remaining);
        let n = reader
            .read(&mut chunk)
            .map_err(|_| ParseError::BadRequest("读取请求失败"))?;
        if n == 0 {
            return Err(ParseError::BadRequest("空请求"));
        }
        // Keep full chunk so body bytes arriving right after \r\n\r\n are never truncated.
        buf.extend_from_slice(&chunk[..n]);
    };

    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    let body_start = match req.parse(&buf[..header_end + 4]) {
        Ok(httparse::Status::Complete(offset)) => offset,
        _ => return Err(ParseError::BadRequest("无效 HTTP 请求头")),
    };

    let method = req
        .method
        .ok_or(ParseError::BadRequest("缺少请求方法"))?
        .to_ascii_uppercase();
    let raw_target = req.path.ok_or(ParseError::BadRequest("缺少请求路径"))?;
    let (path, query) = raw_target
        .split_once('?')
        .map_or((raw_target.to_owned(), String::new()), |(p, q)| {
            (p.to_owned(), q.to_owned())
        });

    let mut host: Option<String> = None;
    let mut origin: Option<String> = None;
    let mut content_type: Option<String> = None;
    let mut token: Option<String> = None;
    let mut content_length: Option<usize> = None;

    for h in req.headers.iter() {
        let val = std::str::from_utf8(h.value)
            .map_err(|_| ParseError::BadRequest("请求头编码无效"))?
            .trim();
        if h.name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                return Err(ParseError::BadRequest("重复的 Host 请求头"));
            }
            host = Some(val.to_owned());
        } else if h.name.eq_ignore_ascii_case("origin") {
            if origin.is_some() {
                return Err(ParseError::BadRequest("重复的 Origin 请求头"));
            }
            origin = Some(val.to_owned());
        } else if h.name.eq_ignore_ascii_case("content-type") {
            if content_type.is_some() {
                return Err(ParseError::BadRequest("重复的 Content-Type 请求头"));
            }
            content_type = Some(val.to_owned());
        } else if h.name.eq_ignore_ascii_case("x-wikra-token") {
            if token.is_some() {
                return Err(ParseError::BadRequest("重复的认证请求头"));
            }
            token = Some(val.to_owned());
        } else if h.name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(ParseError::BadRequest("重复的 Content-Length 请求头"));
            }
            let parsed = val
                .parse::<usize>()
                .map_err(|_| ParseError::BadRequest("无效 Content-Length"))?;
            if parsed > MAX_BODY_BYTES {
                return Err(ParseError::PayloadTooLarge);
            }
            content_length = Some(parsed);
        } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ParseError::LengthRequired);
        }
    }

    let expected_len = content_length.unwrap_or(0);
    let preloaded_body = if body_start < buf.len() {
        let already = &buf[body_start..];
        already[..already.len().min(expected_len)].to_vec()
    } else {
        Vec::new()
    };

    Ok(ParsedHttpHead {
        method,
        path,
        query,
        host,
        origin,
        content_type,
        token,
        content_length: expected_len,
        preloaded_body,
    })
}

fn read_http_body<R: DeadlineReader>(
    reader: &mut R,
    head: &mut ParsedHttpHead,
    deadline: Instant,
) -> Result<Vec<u8>, ParseError> {
    let expected_len = head.content_length;
    if expected_len > MAX_BODY_BYTES {
        return Err(ParseError::PayloadTooLarge);
    }
    let mut body = std::mem::take(&mut head.preloaded_body);
    if body.len() < expected_len {
        body.reserve((expected_len - body.len()).min(64 * 1024));
    }
    let mut chunk = [0u8; 8192];
    while body.len() < expected_len {
        let Some(remaining_time) = deadline.checked_duration_since(Instant::now()) else {
            return Err(ParseError::Timeout);
        };
        reader.set_deadline_timeout(remaining_time);
        let remaining_bytes = expected_len - body.len();
        let to_read = remaining_bytes.min(chunk.len());
        let n = reader
            .read(&mut chunk[..to_read])
            .map_err(|_| ParseError::BadRequest("读取请求正文中断"))?;
        if n == 0 {
            return Err(ParseError::BadRequest("请求正文不完整"));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Ok(body)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn is_allowed_host(host: Option<&str>, bound_port: u16) -> bool {
    let Some(host) = host.map(str::trim) else {
        return false;
    };
    host.eq_ignore_ascii_case(&format!("127.0.0.1:{bound_port}"))
        || host.eq_ignore_ascii_case(&format!("localhost:{bound_port}"))
}

fn is_allowed_extension_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    let Some(rest) = trimmed
        .strip_prefix("chrome-extension://")
        .or_else(|| trimmed.strip_prefix("extension://"))
    else {
        return false;
    };
    !rest.is_empty()
        && !rest.contains('/')
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn write_http_response<W: Write>(
    writer: &mut W,
    status: u16,
    reason: &str,
    allowed_origin: Option<&str>,
    body: Option<&str>,
) {
    let body_bytes = body.map(str::as_bytes).unwrap_or(b"");
    let mut resp = format!(
        "HTTP/1.1 {status} {reason}\r\nX-Wikra-App: wikra\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n"
    );
    if let Some(origin) = allowed_origin {
        resp.push_str(&format!(
            "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-Wikra-Token\r\nAccess-Control-Expose-Headers: X-Wikra-App\r\nAccess-Control-Max-Age: 600\r\n"
        ));
    }
    if body.is_some() {
        resp.push_str("Content-Type: application/json; charset=utf-8\r\n");
    }
    resp.push_str(&format!("Content-Length: {}\r\n\r\n", body_bytes.len()));
    let _ = writer.write_all(resp.as_bytes());
    if !body_bytes.is_empty() {
        let _ = writer.write_all(body_bytes);
    }
    let _ = writer.flush();
}

fn json_err(code: &str, message: &str) -> String {
    serde_json::json!({ "ok": false, "code": code, "message": message }).to_string()
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

fn write_parse_error(stream: &mut TcpStream, allowed_origin: Option<&str>, err: ParseError) {
    match err {
        ParseError::BadRequest(msg) => {
            write_http_response(
                stream,
                400,
                "Bad Request",
                allowed_origin,
                Some(&json_err("BAD_REQUEST", msg)),
            );
        }
        ParseError::HeadersTooLarge => {
            write_http_response(
                stream,
                431,
                "Request Header Fields Too Large",
                allowed_origin,
                Some(&json_err("HEADERS_TOO_LARGE", "HTTP 请求头超过上限")),
            );
        }
        ParseError::LengthRequired => {
            write_http_response(
                stream,
                411,
                "Length Required",
                allowed_origin,
                Some(&json_err("LENGTH_REQUIRED", "请提供明确 Content-Length")),
            );
        }
        ParseError::PayloadTooLarge => {
            write_http_response(
                stream,
                413,
                "Payload Too Large",
                allowed_origin,
                Some(&json_err(
                    "PAYLOAD_TOO_LARGE",
                    "剪藏正文超过 2 MiB 上限，请改用「选中内容」分段剪藏",
                )),
            );
        }
        ParseError::Timeout => {
            write_http_response(
                stream,
                408,
                "Request Timeout",
                allowed_origin,
                Some(&json_err("TIMEOUT", "读取剪藏请求超时")),
            );
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    bound_port: u16,
    app: &AppHandle,
    inner: &Arc<Mutex<ClipperRuntime>>,
    server_stop: &Arc<AtomicBool>,
) {
    let deadline = Instant::now() + SOCKET_TIMEOUT;
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));

    // Phase 1: Parse headers only so Host / Origin / Auth checks reject before reading large bodies.
    let mut head = match read_http_headers(&mut stream, deadline) {
        Ok(head) => head,
        Err(err) => {
            write_parse_error(&mut stream, None, err);
            return;
        }
    };

    if !is_allowed_host(head.host.as_deref(), bound_port) {
        write_http_response(
            &mut stream,
            403,
            "Forbidden",
            None,
            Some(&json_err("FORBIDDEN_HOST", "仅接受本机请求")),
        );
        return;
    }

    let allowed_origin_owned = match head.origin.as_deref() {
        Some(origin) if is_allowed_extension_origin(origin) => Some(origin.to_owned()),
        Some(_) => {
            write_http_response(
                &mut stream,
                403,
                "Forbidden",
                None,
                Some(&json_err(
                    "FORBIDDEN_ORIGIN",
                    "禁止普通网页直接访问本地剪藏接口",
                )),
            );
            return;
        }
        None => None,
    };
    let allowed_origin = allowed_origin_owned.as_deref();

    if head.method == "OPTIONS" {
        write_http_response(&mut stream, 204, "No Content", allowed_origin, None);
        return;
    }

    if server_stop.load(Ordering::SeqCst) {
        write_http_response(
            &mut stream,
            503,
            "Service Unavailable",
            allowed_origin,
            Some(&json_err(
                "SERVER_STOPPED",
                "本地剪藏监听已停止或正在切换端口",
            )),
        );
        return;
    }

    match (head.method.as_str(), head.path.as_str()) {
        ("GET", "/v1/health") => {
            handle_health(&mut stream, bound_port, allowed_origin, &head, app);
        }
        ("POST", "/v1/pair/start") => {
            handle_pair_start(
                &mut stream,
                allowed_origin,
                &mut head,
                deadline,
                app,
                inner,
                server_stop,
            );
        }
        ("GET", "/v1/pair/poll") => {
            handle_pair_poll(&mut stream, allowed_origin, &head, inner);
        }
        ("POST", "/v1/clip") => {
            handle_clip(
                &mut stream,
                allowed_origin,
                &mut head,
                deadline,
                app,
                inner,
                server_stop,
            );
        }
        ("POST", "/v1/focus") => {
            handle_focus(
                &mut stream,
                allowed_origin,
                &mut head,
                deadline,
                app,
                inner,
                server_stop,
            );
        }
        _ => {
            write_http_response(
                &mut stream,
                404,
                "Not Found",
                allowed_origin,
                Some(&json_err("NOT_FOUND", "接口不存在")),
            );
        }
    }
}

fn vault_display_name(root: &str) -> String {
    Path::new(root)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(root)
        .to_owned()
}

fn handle_health(
    stream: &mut TcpStream,
    bound_port: u16,
    allowed_origin: Option<&str>,
    head: &ParsedHttpHead,
    app: &AppHandle,
) {
    let authed = token_matches(head.token.as_deref());
    let ws = active_workspace(app).ok().flatten();
    let workspace_open = ws.is_some();
    if !authed {
        let body = serde_json::json!({
            "ok": true,
            "app": "wikra",
            "version": "1",
            "workspaceOpen": workspace_open,
            "paired": false
        })
        .to_string();
        write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
        return;
    }
    let root = active_workspace_root(app);
    let clips_dir = ws.as_ref().map(|w| w.loaded_vault().config.clips_dir);
    let body = serde_json::json!({
        "ok": true,
        "app": "wikra",
        "version": "1",
        "workspaceOpen": workspace_open,
        "paired": true,
        "vaultName": root.as_deref().map(vault_display_name),
        "vaultRoot": root,
        "clipsDir": clips_dir,
        "boundPort": bound_port
    })
    .to_string();
    write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairStartPayload {
    #[serde(default)]
    client_name: Option<String>,
}

fn handle_pair_start(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
    head: &mut ParsedHttpHead,
    deadline: Instant,
    app: &AppHandle,
    inner: &Arc<Mutex<ClipperRuntime>>,
    server_stop: &Arc<AtomicBool>,
) {
    if allowed_origin.is_none() {
        write_http_response(
            stream,
            403,
            "Forbidden",
            None,
            Some(&json_err("FORBIDDEN_ORIGIN", "仅允许浏览器扩展发起配对")),
        );
        return;
    }
    let body = match read_http_body(stream, head, deadline) {
        Ok(b) => b,
        Err(err) => {
            write_parse_error(stream, allowed_origin, err);
            return;
        }
    };
    if server_stop.load(Ordering::SeqCst) {
        write_http_response(
            stream,
            503,
            "Service Unavailable",
            allowed_origin,
            Some(&json_err("SERVER_STOPPED", "本地剪藏服务已停止")),
        );
        return;
    }
    let payload: PairStartPayload = if body.is_empty() {
        PairStartPayload { client_name: None }
    } else {
        match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(_) => {
                write_http_response(
                    stream,
                    400,
                    "Bad Request",
                    allowed_origin,
                    Some(&json_err("BAD_REQUEST", "配对请求格式无效")),
                );
                return;
            }
        }
    };
    let client_name = payload
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(48).collect::<String>())
        .unwrap_or_else(|| "Chrome / Edge 浏览器扩展".to_owned());

    let (Ok(pair_id), Ok(code)) = (generate_random_hex(16), generate_pair_code()) else {
        write_http_response(
            stream,
            500,
            "Internal Server Error",
            allowed_origin,
            Some(&json_err("INTERNAL_ERROR", "无法生成配对验证码")),
        );
        return;
    };
    let dto = PendingClipperPairDto {
        pair_id: pair_id.clone(),
        code: code.clone(),
        client_name: client_name.clone(),
        expires_in_sec: PAIR_TTL.as_secs(),
    };
    let origin_str = allowed_origin.unwrap_or_default().to_owned();
    {
        let mut rt = inner.lock().unwrap();
        rt.pending_pair = Some(PendingPair {
            pair_id: pair_id.clone(),
            origin: origin_str,
            code: code.clone(),
            client_name,
            expires_at: Instant::now() + PAIR_TTL,
            decision: PairDecision::Pending,
        });
    }
    // Never interrupt an active Quick Capture window when pairing arrives.
    if !capture_is_active(app)
        && let Ok(existed) = show_workbench_window(app)
        && existed
    {
        let _ = app.emit_to("main", "wikra-clipper-pair-requested", &dto);
    }
    let body = serde_json::json!({
        "ok": true,
        "pairId": pair_id,
        "code": code,
        "expiresInSec": PAIR_TTL.as_secs()
    })
    .to_string();
    write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
}

fn handle_pair_poll(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
    head: &ParsedHttpHead,
    inner: &Arc<Mutex<ClipperRuntime>>,
) {
    if allowed_origin.is_none() {
        write_http_response(
            stream,
            403,
            "Forbidden",
            None,
            Some(&json_err(
                "FORBIDDEN_ORIGIN",
                "仅允许浏览器扩展查询配对状态",
            )),
        );
        return;
    }
    let Some(pair_id) = query_param(&head.query, "pairId").filter(|s| !s.is_empty()) else {
        write_http_response(
            stream,
            400,
            "Bad Request",
            allowed_origin,
            Some(&json_err("BAD_REQUEST", "缺少 pairId 参数")),
        );
        return;
    };
    let now = Instant::now();
    let origin_str = allowed_origin.unwrap_or_default();
    let status = {
        let mut rt = inner.lock().unwrap();
        match rt.pending_pair.as_ref() {
            Some(p) if p.pair_id == pair_id && p.origin == origin_str && p.expires_at > now => {
                match p.decision {
                    PairDecision::Pending => "pending",
                    PairDecision::Rejected => {
                        rt.pending_pair = None;
                        "rejected"
                    }
                    PairDecision::Approved => {
                        rt.pending_pair = None;
                        "approved"
                    }
                }
            }
            Some(p) if p.expires_at <= now => {
                rt.pending_pair = None;
                "expired"
            }
            _ => "expired",
        }
    };
    if status == "approved" {
        match ensure_clipper_token() {
            Ok(token) => {
                let body = serde_json::json!({
                    "ok": true,
                    "status": "approved",
                    "token": token
                })
                .to_string();
                write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
            }
            Err(err) => {
                write_http_response(
                    stream,
                    500,
                    "Internal Server Error",
                    allowed_origin,
                    Some(&json_err(
                        "CREDENTIAL_FAILED",
                        &format!("无法读取系统安全存储中的配对密钥：{err}"),
                    )),
                );
            }
        }
        return;
    }
    let body = serde_json::json!({ "ok": true, "status": status }).to_string();
    write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClipHttpPayload {
    request_id: String,
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    markdown: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    published: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default = "default_scope")]
    scope: String,
    #[serde(default = "default_open_wikra")]
    open_wikra: bool,
    #[serde(default)]
    expected_vault: Option<String>,
}

fn default_scope() -> String {
    "full".to_owned()
}

fn default_open_wikra() -> bool {
    true
}

fn deliver_or_queue_open(
    app: &AppHandle,
    inner: &Arc<Mutex<ClipperRuntime>>,
    pending_dto: PendingClipOpenDto,
    event_name: &str,
    focus_only: bool,
) -> bool {
    let frontend_ready = { inner.lock().unwrap().main_frontend_ready };
    match show_workbench_window(app) {
        Ok(true) if frontend_ready => {
            if focus_only {
                let _ = app.emit_to(
                    "main",
                    event_name,
                    serde_json::json!({ "inboxId": pending_dto.inbox_id }),
                );
            } else {
                let _ = app.emit_to("main", event_name, &pending_dto);
            }
            true
        }
        Ok(_) => {
            inner.lock().unwrap().pending_open = Some(pending_dto);
            true
        }
        Err(_) => {
            inner.lock().unwrap().pending_open = Some(pending_dto);
            false
        }
    }
}

fn handle_clip(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
    head: &mut ParsedHttpHead,
    deadline: Instant,
    app: &AppHandle,
    inner: &Arc<Mutex<ClipperRuntime>>,
    server_stop: &Arc<AtomicBool>,
) {
    // Authenticate & check Content-Type BEFORE reading potentially large body.
    if !token_matches(head.token.as_deref()) {
        write_http_response(
            stream,
            401,
            "Unauthorized",
            allowed_origin,
            Some(&json_err(
                "UNAUTHORIZED",
                "配对密钥无效或已重置，请重新配对",
            )),
        );
        return;
    }
    let is_json = head
        .content_type
        .as_deref()
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("application/json"));
    if !is_json {
        write_http_response(
            stream,
            415,
            "Unsupported Media Type",
            allowed_origin,
            Some(&json_err(
                "UNSUPPORTED_MEDIA_TYPE",
                "仅支持 application/json",
            )),
        );
        return;
    }

    let body = match read_http_body(stream, head, deadline) {
        Ok(b) => b,
        Err(err) => {
            write_parse_error(stream, allowed_origin, err);
            return;
        }
    };
    if server_stop.load(Ordering::SeqCst) {
        write_http_response(
            stream,
            503,
            "Service Unavailable",
            allowed_origin,
            Some(&json_err(
                "SERVER_STOPPED",
                "本地剪藏服务已停止或正在切换端口",
            )),
        );
        return;
    }

    let payload: ClipHttpPayload = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(_) => {
            write_http_response(
                stream,
                400,
                "Bad Request",
                allowed_origin,
                Some(&json_err("BAD_REQUEST", "剪藏请求 JSON 格式无效")),
            );
            return;
        }
    };

    let workspace_res = active_or_resumed_workspace(app);
    let (workspace, vault_root) = match workspace_res {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            if payload.open_wikra && !capture_is_active(app) {
                let _ = show_workbench_window(app);
            }
            write_http_response(
                stream,
                422,
                "Unprocessable Entity",
                allowed_origin,
                Some(&json_err(
                    "NO_WORKSPACE",
                    "Wikra 尚未打开本地知识库，请先在 Wikra 窗口中选择知识库后再重试",
                )),
            );
            return;
        }
        Err(err) => {
            write_http_response(
                stream,
                500,
                "Internal Server Error",
                allowed_origin,
                Some(&json_err(&err.code, &err.safe_message)),
            );
            return;
        }
    };

    if let Some(expected) = payload
        .expected_vault
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !expected.eq_ignore_ascii_case(&vault_root)
    {
        write_http_response(
            stream,
            409,
            "Conflict",
            allowed_origin,
            Some(&json_err(
                "VAULT_CHANGED",
                "Wikra 当前已切换到其他知识库，请刷新弹窗确认目标库后再剪藏",
            )),
        );
        return;
    }

    let req_id_key = format!(
        "{}::{}",
        vault_root.to_ascii_lowercase(),
        payload.request_id.trim().to_ascii_lowercase()
    );
    // Clone and release lock BEFORE touching window or `inner` again (avoids same-thread deadlock).
    let cached_hit = {
        inner
            .lock()
            .unwrap()
            .completed_cache
            .get(&req_id_key)
            .cloned()
    };
    if let Some(mut replay) = cached_hit {
        replay.duplicated = true;
        if payload.open_wikra && !capture_is_active(app) {
            let pending_dto = PendingClipOpenDto {
                vault_root: vault_root.clone(),
                inbox_id: replay.item_id.clone(),
                title: String::new(),
                raw_path: replay.raw_path.clone(),
                duplicated: true,
                stub_completed: replay.stub_completed,
                previous_clip_date: replay.previous_clip_date.clone(),
                silent: false,
                focus_deferred_reason: None,
            };
            replay.opened =
                deliver_or_queue_open(app, inner, pending_dto, "wikra-clip-focus", true);
        }
        let body = serde_json::to_string(&replay).unwrap_or_else(|_| "{}".to_owned());
        write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
        return;
    }

    let clip_input = BrowserClipInput {
        request_id: payload.request_id.clone(),
        url: payload.url.clone(),
        title: payload.title.clone(),
        markdown: payload.markdown.clone(),
        author: payload.author.clone(),
        published: payload.published.clone(),
        tags: payload.tags.clone(),
        note: payload.note.clone(),
        scope: payload.scope.clone(),
    };

    let receipt = match workspace.with_storage(|storage| storage.ingest_browser_clip(clip_input)) {
        Ok(receipt) => receipt,
        Err(err) => {
            if payload.open_wikra && !capture_is_active(app) {
                let _ = show_workbench_window(app);
            }
            let status = match err.code {
                "INVALID_INPUT" => 422,
                "VERSION_CONFLICT" => 409,
                _ => 500,
            };
            write_http_response(
                stream,
                status,
                if status == 422 {
                    "Unprocessable Entity"
                } else if status == 409 {
                    "Conflict"
                } else {
                    "Internal Server Error"
                },
                allowed_origin,
                Some(&json_err(&err.code, &err.safe_message)),
            );
            return;
        }
    };

    let capture_active = capture_is_active(app);
    let silent = !payload.open_wikra;
    let focus_deferred_reason = if silent {
        Some("silent".to_owned())
    } else if capture_active {
        Some("capture_active".to_owned())
    } else {
        None
    };

    let pending_dto = PendingClipOpenDto {
        vault_root: vault_root.clone(),
        inbox_id: receipt.item.summary.id.clone(),
        title: receipt.item.summary.title.clone(),
        raw_path: receipt.item.summary.raw_path.clone(),
        duplicated: receipt.duplicated,
        stub_completed: receipt.stub_completed,
        previous_clip_date: receipt.previous_clip_date.clone(),
        silent,
        focus_deferred_reason: focus_deferred_reason.clone(),
    };

    let opened = if silent || capture_active {
        let frontend_ready = { inner.lock().unwrap().main_frontend_ready };
        if frontend_ready {
            let _ = app.emit_to("main", "wikra-clip-received", &pending_dto);
        }
        false
    } else {
        deliver_or_queue_open(app, inner, pending_dto, "wikra-clip-received", false)
    };

    let response = ClipHttpResponse {
        item_id: receipt.item.summary.id,
        raw_path: receipt.item.summary.raw_path,
        duplicated: receipt.duplicated,
        stub_completed: receipt.stub_completed,
        previous_clip_date: receipt.previous_clip_date,
        opened,
        focus_deferred_reason,
    };
    {
        let mut rt = inner.lock().unwrap();
        if !rt.completed_cache.contains_key(&req_id_key) {
            if rt.completed_order.len() >= COMPLETED_CACHE_LIMIT
                && let Some(oldest) = rt.completed_order.pop_front()
            {
                rt.completed_cache.remove(&oldest);
            }
            rt.completed_order.push_back(req_id_key.clone());
        }
        rt.completed_cache.insert(req_id_key, response.clone());
    }
    let body = serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_owned());
    write_http_response(stream, 200, "OK", allowed_origin, Some(&body));
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FocusPayload {
    #[serde(default)]
    inbox_id: Option<String>,
}

fn handle_focus(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
    head: &mut ParsedHttpHead,
    deadline: Instant,
    app: &AppHandle,
    inner: &Arc<Mutex<ClipperRuntime>>,
    server_stop: &Arc<AtomicBool>,
) {
    if !token_matches(head.token.as_deref()) {
        write_http_response(
            stream,
            401,
            "Unauthorized",
            allowed_origin,
            Some(&json_err("UNAUTHORIZED", "未授权的唤醒请求")),
        );
        return;
    }
    let body = match read_http_body(stream, head, deadline) {
        Ok(b) => b,
        Err(err) => {
            write_parse_error(stream, allowed_origin, err);
            return;
        }
    };
    if server_stop.load(Ordering::SeqCst) {
        write_http_response(
            stream,
            503,
            "Service Unavailable",
            allowed_origin,
            Some(&json_err("SERVER_STOPPED", "本地剪藏服务已停止")),
        );
        return;
    }
    let payload: FocusPayload = if body.is_empty() {
        FocusPayload { inbox_id: None }
    } else {
        serde_json::from_slice(&body).unwrap_or(FocusPayload { inbox_id: None })
    };
    if !capture_is_active(app) {
        if let Some(inbox_id) = payload.inbox_id.filter(|s| !s.trim().is_empty())
            && let Some(root) = active_workspace_root(app)
        {
            let pending_dto = PendingClipOpenDto {
                vault_root: root,
                inbox_id,
                title: String::new(),
                raw_path: String::new(),
                duplicated: false,
                stub_completed: false,
                previous_clip_date: None,
                silent: false,
                focus_deferred_reason: None,
            };
            let _ = deliver_or_queue_open(app, inner, pending_dto, "wikra-clip-focus", true);
        } else {
            let _ = show_workbench_window(app);
        }
    }
    write_http_response(stream, 200, "OK", allowed_origin, Some(r#"{"ok":true}"#));
}

// ============================================================================
// Extension Folder Discovery & Tauri Commands (Main Window Only)
// ============================================================================

fn resolve_extension_dir() -> (String, bool) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join("browser-extension"));
        candidates.push(exe_dir.join("resources").join("browser-extension"));
        // Dev layout: src-tauri/target/debug/wikra.exe -> repo/browser-extension/dist
        if let Some(repo_root) = exe_dir
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
        {
            candidates.push(repo_root.join("browser-extension").join("dist"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("browser-extension").join("dist"));
    }
    for dir in &candidates {
        if dir.join("manifest.json").is_file() {
            return (display_local_path(dir), true);
        }
    }
    let fallback = candidates
        .into_iter()
        .find(|p| p.ends_with("dist"))
        .unwrap_or_else(|| PathBuf::from("browser-extension").join("dist"));
    (display_local_path(&fallback), false)
}

fn build_status(app: &AppHandle) -> ClipperStatusDto {
    let inner = &app.state::<ClipperState>().runtime;
    let (enabled, port, bound_port, last_error) = {
        let rt = inner.lock().unwrap();
        (
            rt.configured_enabled,
            rt.configured_port,
            rt.bound_port,
            rt.last_error.clone(),
        )
    };
    let current_exe = std::env::current_exe().unwrap_or_default();
    let (protocol_registered, protocol_matches_current_exe, protocol_target_path) =
        wikra_protocol_status(&current_exe);
    let token_linked = credential_exists(CLIPPER_TOKEN_TARGET).unwrap_or(false);
    let (extension_dir_path, extension_dir_exists) = resolve_extension_dir();
    ClipperStatusDto {
        enabled,
        listening: bound_port.is_some(),
        port,
        bound_port,
        protocol_registered,
        protocol_matches_current_exe,
        protocol_target_path,
        token_linked,
        extension_dir_path,
        extension_dir_exists,
        last_error,
    }
}

#[tauri::command]
pub(crate) async fn get_clipper_status(
    window: WebviewWindow,
) -> Result<ClipperStatusDto, AppError> {
    ensure_main_window(&window)?;
    Ok(build_status(window.app_handle()))
}

#[tauri::command]
pub(crate) async fn update_clipper_settings(
    window: WebviewWindow,
    enabled: bool,
    port: u16,
) -> Result<ClipperStatusDto, AppError> {
    ensure_main_window(&window)?;
    if port < 1024 {
        return Err(AppError::invalid(STAGE, "端口须在 1024–65535 之间"));
    }
    let app = window.app_handle();
    let path = settings::settings_path(app)?;
    settings::update(&path, |s| {
        s.clipper_enabled = enabled;
        s.clipper_port = port;
    })?;
    if enabled {
        let _ = ensure_clipper_token();
    }
    let _ = reconfigure_server(app, enabled, port);
    Ok(build_status(app))
}

#[tauri::command]
pub(crate) async fn register_wikra_protocol_cmd(
    window: WebviewWindow,
) -> Result<ClipperStatusDto, AppError> {
    ensure_main_window(&window)?;
    let exe = std::env::current_exe()
        .map_err(|err| AppError::from_message("PROTOCOL_FAILED", STAGE, false, err.to_string()))?;
    register_wikra_protocol(&exe)
        .map_err(|msg| AppError::from_message("PROTOCOL_FAILED", STAGE, true, msg))?;
    Ok(build_status(window.app_handle()))
}

#[tauri::command]
pub(crate) async fn unregister_wikra_protocol_cmd(
    window: WebviewWindow,
) -> Result<ClipperStatusDto, AppError> {
    ensure_main_window(&window)?;
    unregister_wikra_protocol()
        .map_err(|msg| AppError::from_message("PROTOCOL_FAILED", STAGE, true, msg))?;
    Ok(build_status(window.app_handle()))
}

#[tauri::command]
pub(crate) async fn copy_clipper_token(window: WebviewWindow) -> Result<String, AppError> {
    ensure_main_window(&window)?;
    ensure_clipper_token().map_err(|msg| {
        AppError::from_message(
            "CREDENTIAL_FAILED",
            STAGE,
            true,
            format!("无法读取系统安全存储中的配对密钥：{msg}"),
        )
    })
}

#[tauri::command]
pub(crate) async fn reset_clipper_token(
    window: WebviewWindow,
) -> Result<ClipperStatusDto, AppError> {
    ensure_main_window(&window)?;
    reset_clipper_token_internal().map_err(|msg| {
        AppError::from_message(
            "CREDENTIAL_FAILED",
            STAGE,
            true,
            format!("无法重置系统安全存储中的配对密钥：{msg}"),
        )
    })?;
    Ok(build_status(window.app_handle()))
}

#[tauri::command]
pub(crate) async fn get_pending_clipper_pair(
    window: WebviewWindow,
) -> Result<Option<PendingClipperPairDto>, AppError> {
    ensure_main_window(&window)?;
    let inner = &window.app_handle().state::<ClipperState>().runtime;
    let mut rt = inner.lock().unwrap();
    let now = Instant::now();
    match rt.pending_pair.as_ref() {
        Some(p) if p.decision == PairDecision::Pending && p.expires_at > now => {
            Ok(Some(PendingClipperPairDto {
                pair_id: p.pair_id.clone(),
                code: p.code.clone(),
                client_name: p.client_name.clone(),
                expires_in_sec: p.expires_at.saturating_duration_since(now).as_secs(),
            }))
        }
        Some(p) if p.expires_at <= now => {
            rt.pending_pair = None;
            Ok(None)
        }
        _ => Ok(None),
    }
}

#[tauri::command]
pub(crate) async fn decide_clipper_pairing(
    window: WebviewWindow,
    pair_id: String,
    allow: bool,
) -> Result<bool, AppError> {
    ensure_main_window(&window)?;
    let inner = &window.app_handle().state::<ClipperState>().runtime;
    let mut rt = inner.lock().unwrap();
    let now = Instant::now();
    if let Some(pending) = rt.pending_pair.as_mut()
        && pending.pair_id == pair_id
        && pending.decision == PairDecision::Pending
        && pending.expires_at > now
    {
        pending.decision = if allow {
            PairDecision::Approved
        } else {
            PairDecision::Rejected
        };
        return Ok(true);
    }
    if rt
        .pending_pair
        .as_ref()
        .is_some_and(|pending| pending.expires_at <= now)
    {
        rt.pending_pair = None;
    }
    Ok(false)
}

#[tauri::command]
pub(crate) async fn take_pending_clip_open(
    window: WebviewWindow,
    session: String,
) -> Result<Option<PendingClipOpenDto>, AppError> {
    ensure_main_window(&window)?;
    // Verify session is active before marking frontend ready and consuming pending clip open.
    let _ = crate::capture_commands::workspace_for_session(window.clone(), session).await?;
    let current_root = active_workspace_root(window.app_handle());
    let inner = &window.app_handle().state::<ClipperState>().runtime;
    let mut rt = inner.lock().unwrap();
    rt.main_frontend_ready = true;
    let matches = rt.pending_open.as_ref().is_some_and(|pending| {
        current_root
            .as_deref()
            .is_some_and(|root| root.eq_ignore_ascii_case(&pending.vault_root))
    });
    if matches {
        Ok(rt.pending_open.take())
    } else {
        Ok(None)
    }
}

#[tauri::command]
pub(crate) async fn open_extension_folder(window: WebviewWindow) -> Result<(), AppError> {
    ensure_main_window(&window)?;
    let (dir, exists) = resolve_extension_dir();
    if !exists {
        return Err(AppError::from_message(
            "NOT_FOUND",
            STAGE,
            false,
            format!("未找到扩展目录：{dir}，请先在 browser-extension 目录运行构建或解压发布包"),
        ));
    }
    open_folder_in_explorer(Path::new(&dir))
        .map_err(|msg| AppError::from_message("OPERATION_FAILED", STAGE, true, msg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn parse_full(raw: &[u8]) -> Result<(ParsedHttpHead, Vec<u8>), ParseError> {
        let deadline = Instant::now() + SOCKET_TIMEOUT;
        let mut cursor = Cursor::new(raw);
        let mut head = read_http_headers(&mut cursor, deadline)?;
        let body = read_http_body(&mut cursor, &mut head, deadline)?;
        Ok((head, body))
    }

    #[test]
    fn http_parser_enforces_host_origin_and_payload_limits() {
        assert!(is_allowed_host(Some("127.0.0.1:39812"), 39812));
        assert!(is_allowed_host(Some("LOCALHOST:39812"), 39812));
        assert!(!is_allowed_host(Some("evil.example:39812"), 39812));
        assert!(!is_allowed_host(Some("127.0.0.1:12345"), 39812));

        assert!(is_allowed_extension_origin(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
        ));
        assert!(!is_allowed_extension_origin("https://evil.example"));
        assert!(!is_allowed_extension_origin("http://127.0.0.1:39812"));
        assert!(!is_allowed_extension_origin("null"));
        assert!(!is_allowed_extension_origin("chrome-extension://bad/path"));

        let oversized = format!(
            "POST /v1/clip HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        assert!(matches!(
            parse_full(oversized.as_bytes()),
            Err(ParseError::PayloadTooLarge)
        ));

        let valid = "POST /v1/clip?foo=bar HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nOrigin: chrome-extension://abcdef\r\nX-Wikra-Token: secret123\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";
        let (head, body) = parse_full(valid.as_bytes()).ok().unwrap();
        assert_eq!(head.method, "POST");
        assert_eq!(head.path, "/v1/clip");
        assert_eq!(head.query, "foo=bar");
        assert_eq!(head.token.as_deref(), Some("secret123"));
        assert_eq!(body, b"{\"ok\":true}");
    }

    #[test]
    fn constant_time_compare_and_os_csprng_generators_work() {
        assert!(ct_eq(b"abcdef", b"abcdef"));
        assert!(!ct_eq(b"abcdef", b"abcdeg"));
        assert!(!ct_eq(b"abc", b"abcd"));

        let token = generate_random_hex(32).unwrap();
        let token2 = generate_random_hex(32).unwrap();
        assert_eq!(token.len(), 64);
        assert_ne!(token, token2);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        let code = generate_pair_code().unwrap();
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|b| b.is_ascii_digit()));
    }

    #[test]
    fn http_parser_rejects_duplicate_headers_transfer_encoding_and_preserves_body_near_header_limit()
     {
        // Reject any Transfer-Encoding (chunked or gzip)
        let te =
            "POST /v1/clip HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nTransfer-Encoding: gzip\r\n\r\n";
        assert!(matches!(
            parse_full(te.as_bytes()),
            Err(ParseError::LengthRequired)
        ));

        // Reject duplicate Host / Origin / Content-Length
        for dup in [
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nHost: evil.example\r\n\r\n",
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nOrigin: chrome-extension://a\r\nOrigin: https://evil.test\r\n\r\n",
            "POST /v1/clip HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\n{}",
        ] {
            assert!(
                matches!(parse_full(dup.as_bytes()), Err(ParseError::BadRequest(_))),
                "{dup}"
            );
        }

        // Valid header close to 8 KiB + body arriving in the same read must NOT truncate body prefix!
        let pad_len = MAX_HEADER_BYTES - 160;
        let padding = "x".repeat(pad_len);
        let payload = r#"{"requestId":"0123456789abcdef0123456789abcdef"}"#;
        let req = format!(
            "POST /v1/clip HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nX-Pad: {padding}\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        let (_, body) = parse_full(req.as_bytes()).ok().unwrap();
        assert_eq!(body, payload.as_bytes());

        // Header actually exceeding MAX_HEADER_BYTES must return HeadersTooLarge
        let too_big = format!(
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:39812\r\nX-Pad: {}\r\n\r\n",
            "y".repeat(MAX_HEADER_BYTES + 16)
        );
        assert!(matches!(
            parse_full(too_big.as_bytes()),
            Err(ParseError::HeadersTooLarge)
        ));

        assert_eq!(
            query_param("a=1&pairId=deadbeef1234&b=2", "pairId").as_deref(),
            Some("deadbeef1234")
        );
        assert_eq!(query_param("a=1", "pairId"), None);
    }
}
