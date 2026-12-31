//! MCP 回环 Streamable HTTP 传输层与 JSON-RPC 2.0 分发。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use e9_core::query::all_items;
use serde_json::{json, Value};

use super::registry::McpRegistry;
use super::tools::{call_tool, tool_definitions};

/// 默认 MCP 监听端口（被占用时向上顺延）。
pub const DEFAULT_PORT: u16 = 18900;
/// 最多尝试顺延的端口数。
const PORT_TRY_COUNT: u16 = 20;
/// 单个请求最大 body 字节数（4 MiB）。
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// 最大并发 HTTP 连接数（防止无上限创建线程）。
const MAX_CONCURRENT_CONNECTIONS: usize = 32;
/// 单个 HTTP 请求允许的最大 Header 行数。
const MAX_HEADER_COUNT: usize = 64;
/// 单行 HTTP 请求行 / Header 最大字节数（8 KiB）。
const MAX_HEADER_LINE_BYTES: usize = 8 * 1024;
/// MCP 服务运行信息（供 UI / 托盘展示与复制）。
#[derive(Clone, Debug)]
pub struct McpServerInfo {
    /// 是否成功启动。
    pub running: bool,
    /// 实际监听端口。
    pub port: u16,
    /// 对外 MCP 接入地址（如 `http://127.0.0.1:18900/mcp`）。
    pub url: String,
    /// 启动失败时的中文错误说明。
    pub error: Option<String>,
}

/// 启动 MCP Streamable HTTP 服务（后台守护线程）。
pub fn start_server(registry: McpRegistry) -> McpServerInfo {
    let mut bound: Option<(TcpListener, u16)> = None;
    for offset in 0..PORT_TRY_COUNT {
        let port = DEFAULT_PORT + offset;
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => {
                bound = Some((listener, port));
                break;
            }
            Err(_) => continue,
        }
    }

    let Some((listener, port)) = bound else {
        let msg = format!("无法绑定 127.0.0.1:{DEFAULT_PORT}..{}，MCP 服务未启动。", DEFAULT_PORT + PORT_TRY_COUNT - 1);
        tracing::error!("{msg}");
        return McpServerInfo {
            running: false,
            port: 0,
            url: String::new(),
            error: Some(msg),
        };
    };

    let url = format!("http://127.0.0.1:{port}/mcp");
    tracing::info!("MCP 服务已启动：{url}");

    let active_conns = Arc::new(AtomicUsize::new(0));
    thread::Builder::new()
        .name("e9-mcp-server".to_string())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                if active_conns.load(Ordering::Acquire) >= MAX_CONCURRENT_CONNECTIONS {
                    let _ = write_http(
                        &mut stream,
                        503,
                        "Service Unavailable",
                        "application/json; charset=utf-8",
                        r#"{"error":"too many concurrent MCP connections"}"#,
                        None,
                        None,
                    );
                    continue;
                }
                active_conns.fetch_add(1, Ordering::AcqRel);
                let active_guard = Arc::clone(&active_conns);
                let reg = registry.clone();
                let url_clone = format!("http://127.0.0.1:{port}/mcp");
                thread::spawn(move || {
                    struct ConnGuard(Arc<AtomicUsize>);
                    impl Drop for ConnGuard {
                        fn drop(&mut self) {
                            self.0.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                    let _guard = ConnGuard(active_guard);
                    let _ = handle_client(stream, &reg, &url_clone, port);
                });
            }
        })
        .ok();

    McpServerInfo {
        running: true,
        port,
        url,
        error: None,
    }
}

/// 校验 HTTP Host 头必须指向本机回环地址，防止 DNS Rebinding 攻击。
pub(crate) fn is_allowed_loopback_host(host: &str, expected_port: u16) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    let with_port = |base: &str| h == base || h == format!("{base}:{expected_port}");
    with_port("127.0.0.1") || with_port("localhost") || with_port("[::1]")
}

/// 校验 HTTP Origin 头仅允许本机回环来源（防浏览器跨站请求本地 MCP 服务）。
pub(crate) fn is_allowed_loopback_origin(origin: &str) -> bool {
    let o = origin.trim().to_ascii_lowercase();
    let Some(rest) = o.strip_prefix("http://") else {
        return false;
    };
    let host_part = rest.split('/').next().unwrap_or("");
    if host_part != rest || host_part.is_empty() {
        return false;
    }
    let check = |base: &str| {
        host_part == base
            || host_part
                .strip_prefix(base)
                .and_then(|s| s.strip_prefix(':'))
                .is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    };
    check("127.0.0.1") || check("localhost") || check("[::1]")
}

fn read_line_limited<R: BufRead>(reader: &mut R, max_bytes: usize) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_bytes + 1) as u64);
    let n = limited.read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "HTTP header line too long",
        ));
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

enum BodyReadError {
    TooLarge,
    BadRequest(&'static str),
    Io(std::io::Error),
}

fn read_chunked_body<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadError> {
    let mut out = Vec::new();
    loop {
        let size_line = match read_line_limited(reader, MAX_HEADER_LINE_BYTES) {
            Ok(Some(l)) => l,
            Ok(None) => return Err(BodyReadError::BadRequest("unexpected EOF in chunked body")),
            Err(e) => return Err(BodyReadError::Io(e)),
        };
        let size_hex = size_line.trim().split(';').next().unwrap_or("").trim();
        let chunk_size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| BodyReadError::BadRequest("invalid chunk size"))?;
        if chunk_size == 0 {
            // 读取末尾可选 trailer 行直到空行
            loop {
                match read_line_limited(reader, MAX_HEADER_LINE_BYTES) {
                    Ok(Some(l)) if l.trim().is_empty() => break,
                    Ok(Some(_)) => continue,
                    Ok(None) => break,
                    Err(e) => return Err(BodyReadError::Io(e)),
                }
            }
            return Ok(out);
        }
        if out.len().saturating_add(chunk_size) > max_bytes {
            return Err(BodyReadError::TooLarge);
        }
        let start = out.len();
        out.resize(start + chunk_size, 0);
        reader
            .read_exact(&mut out[start..])
            .map_err(BodyReadError::Io)?;
        // 消费块尾 CRLF
        let crlf = match read_line_limited(reader, 16) {
            Ok(Some(l)) => l,
            Ok(None) => return Err(BodyReadError::BadRequest("missing CRLF after chunk")),
            Err(e) => return Err(BodyReadError::Io(e)),
        };
        if !crlf.trim().is_empty() {
            return Err(BodyReadError::BadRequest("invalid chunk terminator"));
        }
    }
}

fn read_fixed_body<R: BufRead>(
    reader: &mut R,
    content_length: usize,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadError> {
    if content_length > max_bytes {
        return Err(BodyReadError::TooLarge);
    }
    let mut out = Vec::with_capacity(content_length.min(64 * 1024));
    let n = reader
        .take(content_length as u64)
        .read_to_end(&mut out)
        .map_err(BodyReadError::Io)?;
    if n < content_length {
        return Err(BodyReadError::BadRequest("incomplete request body"));
    }
    Ok(out)
}

fn handle_client(
    mut stream: TcpStream,
    registry: &McpRegistry,
    mcp_url: &str,
    port: u16,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;

    let mut reader = BufReader::new(stream.try_clone()?);
    let Some(request_line) = (match read_line_limited(&mut reader, MAX_HEADER_LINE_BYTES) {
        Ok(v) => v,
        Err(_) => {
            return write_http(
                &mut stream,
                431,
                "Request Header Fields Too Large",
                "application/json; charset=utf-8",
                r#"{"error":"request line too large"}"#,
                None,
                None,
            );
        }
    }) else {
        return Ok(());
    };
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return write_http(
            &mut stream,
            400,
            "Bad Request",
            "application/json; charset=utf-8",
            r#"{"error":"bad request"}"#,
            None,
            None,
        );
    }
    let method = parts[0];
    let path = parts[1].split('?').next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut is_chunked = false;
    let mut host_header: Option<String> = None;
    let mut origin_header: Option<String> = None;
    let mut session_id: Option<String> = None;
    let mut header_count = 0usize;

    loop {
        let line = match read_line_limited(&mut reader, MAX_HEADER_LINE_BYTES) {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(_) => {
                return write_http(
                    &mut stream,
                    431,
                    "Request Header Fields Too Large",
                    "application/json; charset=utf-8",
                    r#"{"error":"header line too large"}"#,
                    None,
                    None,
                );
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_COUNT {
            return write_http(
                &mut stream,
                431,
                "Request Header Fields Too Large",
                "application/json; charset=utf-8",
                r#"{"error":"too many headers"}"#,
                None,
                None,
            );
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let val = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                content_length = val.parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("transfer-encoding") {
                if val.to_ascii_lowercase().contains("chunked") {
                    is_chunked = true;
                }
            } else if k.eq_ignore_ascii_case("host") {
                host_header = Some(val.to_string());
            } else if k.eq_ignore_ascii_case("origin") {
                origin_header = Some(val.to_string());
            } else if k.eq_ignore_ascii_case("mcp-session-id") && !val.is_empty() {
                session_id = Some(val.to_string());
            }
        }
    }

    // 防 DNS Rebinding：Host 存在时必须为本机回环地址
    if let Some(host) = host_header.as_deref() {
        if !is_allowed_loopback_host(host, port) {
            tracing::warn!("MCP 拒绝非法 Host 请求");
            return write_http(
                &mut stream,
                403,
                "Forbidden",
                "application/json; charset=utf-8",
                r#"{"error":"forbidden host"}"#,
                None,
                None,
            );
        }
    }

    // 防跨源 CSRF：禁止浏览器外部网页访问本地 MCP 服务
    let allowed_origin = match origin_header.as_deref() {
        None => None,
        Some(o) if is_allowed_loopback_origin(o) => Some(o),
        Some(_) => {
            tracing::warn!("MCP 拒绝跨源 Origin 请求");
            return write_http(
                &mut stream,
                403,
                "Forbidden",
                "application/json; charset=utf-8",
                r#"{"error":"cross-origin requests are forbidden"}"#,
                None,
                None,
            );
        }
    };

    if method == "OPTIONS" {
        return write_http(
            &mut stream,
            204,
            "No Content",
            "text/plain",
            "",
            allowed_origin,
            session_id.as_deref(),
        );
    }

    if path == "/health" && method == "GET" {
        let body = json!({
            "status": "ok",
            "service": "oa-info-mcp",
            "mcp_url": mcp_url,
            "connections": registry.count(),
            "queries": all_items().len(),
        })
        .to_string();
        return write_http(
            &mut stream,
            200,
            "OK",
            "application/json; charset=utf-8",
            &body,
            allowed_origin,
            None,
        );
    }

    if path == "/mcp" && method == "GET" {
        let body = json!({
            "name": "oa-info-mcp",
            "protocol": "MCP Streamable HTTP (JSON-RPC 2.0 via POST /mcp)",
            "mcp_url": mcp_url,
            "connections": registry.count(),
            "hint": "请使用 POST /mcp 发送 JSON-RPC 2.0 请求（initialize / tools/list / tools/call）。",
        })
        .to_string();
        return write_http(
            &mut stream,
            200,
            "OK",
            "application/json; charset=utf-8",
            &body,
            allowed_origin,
            session_id.as_deref(),
        );
    }

    if path != "/mcp" || method != "POST" {
        return write_http(
            &mut stream,
            404,
            "Not Found",
            "application/json; charset=utf-8",
            r#"{"error":"use POST /mcp or GET /health"}"#,
            allowed_origin,
            None,
        );
    }

    let body_bytes = if is_chunked {
        match read_chunked_body(&mut reader, MAX_BODY_BYTES) {
            Ok(b) => b,
            Err(BodyReadError::TooLarge) => {
                return write_http(
                    &mut stream,
                    413,
                    "Payload Too Large",
                    "application/json; charset=utf-8",
                    r#"{"error":"request body too large"}"#,
                    allowed_origin,
                    session_id.as_deref(),
                );
            }
            Err(BodyReadError::BadRequest(msg)) => {
                let body = json!({ "error": msg }).to_string();
                return write_http(
                    &mut stream,
                    400,
                    "Bad Request",
                    "application/json; charset=utf-8",
                    &body,
                    allowed_origin,
                    session_id.as_deref(),
                );
            }
            Err(BodyReadError::Io(e)) => return Err(e),
        }
    } else {
        match read_fixed_body(&mut reader, content_length, MAX_BODY_BYTES) {
            Ok(b) => b,
            Err(BodyReadError::TooLarge) => {
                return write_http(
                    &mut stream,
                    413,
                    "Payload Too Large",
                    "application/json; charset=utf-8",
                    r#"{"error":"request body too large"}"#,
                    allowed_origin,
                    session_id.as_deref(),
                );
            }
            Err(BodyReadError::BadRequest(msg)) => {
                let body = json!({ "error": msg }).to_string();
                return write_http(
                    &mut stream,
                    400,
                    "Bad Request",
                    "application/json; charset=utf-8",
                    &body,
                    allowed_origin,
                    session_id.as_deref(),
                );
            }
            Err(BodyReadError::Io(e)) => return Err(e),
        }
    };

    let req: Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(e) => {
            let err = jsonrpc_error(Value::Null, -32700, &format!("JSON 解析失败：{e}"));
            return write_http(
                &mut stream,
                400,
                "Bad Request",
                "application/json; charset=utf-8",
                &err.to_string(),
                allowed_origin,
                session_id.as_deref(),
            );
        }
    };

    // initialize 请求自动签发 Mcp-Session-Id
    let is_initialize = req
        .get("method")
        .and_then(Value::as_str)
        .is_some_and(|m| m == "initialize");
    if is_initialize && session_id.is_none() {
        session_id = Some(uuid::Uuid::new_v4().to_string());
    }

    // 支持单条 JSON-RPC 请求或数组批请求
    if let Some(arr) = req.as_array() {
        let mut responses = Vec::new();
        for item in arr {
            if let Some(resp) = handle_jsonrpc(item, registry) {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return write_http(
                &mut stream,
                202,
                "Accepted",
                "text/plain",
                "",
                allowed_origin,
                session_id.as_deref(),
            );
        }
        let body = Value::Array(responses).to_string();
        return write_http(
            &mut stream,
            200,
            "OK",
            "application/json; charset=utf-8",
            &body,
            allowed_origin,
            session_id.as_deref(),
        );
    }

    match handle_jsonrpc(&req, registry) {
        Some(resp) => write_http(
            &mut stream,
            200,
            "OK",
            "application/json; charset=utf-8",
            &resp.to_string(),
            allowed_origin,
            session_id.as_deref(),
        ),
        None => write_http(
            &mut stream,
            202,
            "Accepted",
            "text/plain",
            "",
            allowed_origin,
            session_id.as_deref(),
        ),
    }
}

fn write_http(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &str,
    allowed_origin: Option<&str>,
    session_id: Option<&str>,
) -> std::io::Result<()> {
    let mut header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\n",
        body.len()
    );
    if let Some(origin) = allowed_origin {
        header.push_str(&format!(
            "Access-Control-Allow-Origin: {origin}\r\n\
             Vary: Origin\r\n\
             Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type, Mcp-Session-Id, Authorization\r\n"
        ));
    }
    if let Some(sid) = session_id {
        header.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    header.push_str("Connection: close\r\n\r\n");
    stream.write_all(header.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn handle_jsonrpc(req: &Value, registry: &McpRegistry) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();
    let params = req.get("params").cloned().unwrap_or(Value::Object(Default::default()));

    // 通知（无 id）直接返回 None → HTTP 202
    let is_notification = id.is_none() || id.as_ref() == Some(&Value::Null) && method.starts_with("notifications/");
    if is_notification {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => Some(jsonrpc_result(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "oa-info-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "你是已连接到泛微 OA 信息采集工具（oa-info，支持 E9 / E10 及离线快照）的助手，所有接口均为只读查询。\
                    【减少无效试错的最佳实践】\
                    1. 首次交互先调用 e9_list_connections 确认有效连接；若只有一个已登录环境，其他工具可省略 env_id。\
                    2. 不确定该调哪个接口时，优先调用 e9_api_guide 获取常见场景的标准调用路径与常见踩坑提示，不要盲猜接口。\
                    3. 调用 e9_query 前若不确定某个 query_id 的真实返回形态，可先调用 e9_describe_query(query_id=...)（尤其注意：pipeline_type 为 conditions_metadata 的接口只返回筛选表单元数据，不是实际业务数据列表！）。\
                    4. 查流程表结构/节点/附加操作 Action 时，直接先 wf.path.list 拿 workflowId，再调 e9_workflow_overview(workflow_id=...) 一键获取全量信息。\
                    5. 查表单 JS 用 e9_get_workflow_form_js / e9_get_mode_form_js；查 ecode 代码用 e9_list_ecode / e9_get_ecode。"
            }),
        )),
        "ping" => Some(jsonrpc_result(id, json!({}))),
        "tools/list" => Some(jsonrpc_result(id, json!({ "tools": tool_definitions() }))),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (is_error, text) = call_tool(name, &args, registry);
            Some(jsonrpc_result(
                id,
                json!({
                    "content": [{
                        "type": "text",
                        "text": text,
                    }],
                    "isError": is_error,
                }),
            ))
        }
        _ => Some(jsonrpc_error(id, -32601, &format!("不支持的方法：{method}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn host_validation_blocks_dns_rebinding() {
        assert!(is_allowed_loopback_host("127.0.0.1:18900", 18900));
        assert!(is_allowed_loopback_host("localhost:18900", 18900));
        assert!(is_allowed_loopback_host("[::1]:18900", 18900));
        assert!(is_allowed_loopback_host("127.0.0.1", 18900));
        assert!(is_allowed_loopback_host("LOCALHOST:18900", 18900));

        assert!(!is_allowed_loopback_host("", 18900));
        assert!(!is_allowed_loopback_host("evil.com", 18900));
        assert!(!is_allowed_loopback_host("127.0.0.1.evil.com:18900", 18900));
        assert!(!is_allowed_loopback_host("192.168.1.10:18900", 18900));
        assert!(!is_allowed_loopback_host("127.0.0.1:9999", 18900));
    }

    #[test]
    fn origin_validation_blocks_cross_origin_csrf() {
        assert!(is_allowed_loopback_origin("http://127.0.0.1:18900"));
        assert!(is_allowed_loopback_origin("http://localhost:3000"));
        assert!(is_allowed_loopback_origin("http://[::1]:8080"));
        assert!(is_allowed_loopback_origin("http://localhost"));

        assert!(!is_allowed_loopback_origin("https://evil.com"));
        assert!(!is_allowed_loopback_origin("http://evil.com"));
        assert!(!is_allowed_loopback_origin("http://localhost.evil.com"));
        assert!(!is_allowed_loopback_origin("null"));
        assert!(!is_allowed_loopback_origin("file://"));
        assert!(!is_allowed_loopback_origin("http://127.0.0.1:18900/path"));
    }

    #[test]
    fn chunked_body_decodes_and_enforces_limit() {
        let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let mut cursor = Cursor::new(raw.as_slice());
        let decoded = read_chunked_body(&mut cursor, 64).ok().unwrap_or_default();
        assert_eq!(decoded, b"hello world");

        let mut cursor_small = Cursor::new(raw.as_slice());
        assert!(matches!(
            read_chunked_body(&mut cursor_small, 8),
            Err(BodyReadError::TooLarge)
        ));
    }

    #[test]
    fn fixed_body_enforces_limit_and_truncation() {
        let mut c1 = Cursor::new(b"abcdef".as_slice());
        assert_eq!(read_fixed_body(&mut c1, 6, 16).ok().unwrap(), b"abcdef");

        let mut c2 = Cursor::new(b"abcdef".as_slice());
        assert!(matches!(
            read_fixed_body(&mut c2, 100, 16),
            Err(BodyReadError::TooLarge)
        ));

        let mut c3 = Cursor::new(b"abc".as_slice());
        assert!(matches!(
            read_fixed_body(&mut c3, 6, 16),
            Err(BodyReadError::BadRequest(_))
        ));
    }

    #[test]
    fn http_server_blocks_csrf_and_supports_chunked_jsonrpc() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral port");
        let port = listener.local_addr().expect("local addr").port();
        let registry = McpRegistry::new();
        let mcp_url = format!("http://127.0.0.1:{port}/mcp");

        let send_raw = |req_bytes: &[u8]| -> String {
            let reg = registry.clone();
            let url = mcp_url.clone();
            let listener_ref = &listener;
            let (client_res, _) = thread::scope(|s| {
                let server = s.spawn(move || {
                    if let Ok((stream, _)) = listener_ref.accept() {
                        let _ = handle_client(stream, &reg, &url, port);
                    }
                });
                let mut client = TcpStream::connect(("127.0.0.1", port)).expect("connect");
                client.write_all(req_bytes).expect("write");
                client.flush().expect("flush");
                let mut resp = String::new();
                client.read_to_string(&mut resp).expect("read");
                let _ = server.join();
                (resp, ())
            });
            client_res
        };

        // 1. Cross-origin CSRF rejected with 403 and no wildcard CORS
        let csrf_req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nContent-Length: 2\r\n\r\n{{}}"
        );
        let csrf_resp = send_raw(csrf_req.as_bytes());
        assert!(csrf_resp.starts_with("HTTP/1.1 403 Forbidden"));
        assert!(!csrf_resp.contains("Access-Control-Allow-Origin: *"));

        // 2. DNS rebinding Host rejected with 403
        let rebind_req = "POST /mcp HTTP/1.1\r\nHost: attacker.local:18900\r\nContent-Length: 2\r\n\r\n{}";
        let rebind_resp = send_raw(rebind_req.as_bytes());
        assert!(rebind_resp.starts_with("HTTP/1.1 403 Forbidden"));

        // 3. Chunked JSON-RPC initialize succeeds and returns Mcp-Session-Id
        let init_json = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let chunked_req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{init_json}\r\n0\r\n\r\n",
            init_json.len()
        );
        let init_resp = send_raw(chunked_req.as_bytes());
        assert!(init_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(init_resp.contains("Mcp-Session-Id: "));
        assert!(init_resp.contains("\"oa-info-mcp\""));

        // 4. tools/list returns consolidated tool list (31 tools)
        let list_json = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
        let list_req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{list_json}",
            list_json.len()
        );
        let list_resp = send_raw(list_req.as_bytes());
        assert!(list_resp.starts_with("HTTP/1.1 200 OK"));
        let body = list_resp.split("\r\n\r\n").nth(1).expect("http body");
        let parsed: Value = serde_json::from_str(body).expect("valid json");
        let tools = parsed["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 31);
    }
}
