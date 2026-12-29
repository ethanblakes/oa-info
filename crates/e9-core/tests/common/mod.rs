//! TASK-04 测试支持：本地一次性 HTTP/HTTPS mock server + OaClient 注入 + 脱敏 fixture。
//!
//! 来源：`03-code/fixtures-source.md`（12 节素材）；协议权威 `analysis/har-findings.md`。
//! 全部数据为构造值/公开协议事实，不含任何真实凭证。
//! 每个集成测试二进制只用到部分 helper，允许 dead_code。
#![allow(dead_code)]

use std::io::{BufRead as _, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use e9_core::cookies::SessionJar;
use e9_core::http::OaClient;
use e9_core::login::LoginEngine;
use e9_core::secrets::SecretStore;

// ---------------------------------------------------------------------------
// 记录与响应
// ---------------------------------------------------------------------------

/// mock server 收到的一次请求（method/path/headers/body）。
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub method: String,
    /// 原始 request-target（含 query）。
    pub path: String,
    /// header 名统一小写。
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl RecordedRequest {
    /// 去掉 query 的 path。
    pub fn path_only(&self) -> &str {
        self.path.split('?').next().unwrap_or(&self.path)
    }

    /// 取 header（大小写不敏感）。
    pub fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == lower)
            .map(|(_, v)| v.as_str())
    }

    /// 解析 form-urlencoded body 为键值对。
    pub fn form_pairs(&self) -> Vec<(String, String)> {
        url::form_urlencoded::parse(self.body.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    /// 取 form 字段值。
    pub fn form_value(&self, key: &str) -> Option<String> {
        self.form_pairs()
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
}

/// mock 响应。
#[derive(Debug, Clone)]
pub struct MockResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl MockResponse {
    /// 200 + application/json。
    pub fn json(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.into().into_bytes(),
        }
    }

    /// 200 + JSON value。
    pub fn json_value(v: &serde_json::Value) -> Self {
        Self::json(v.to_string())
    }

    /// 空 body 指定状态码。
    pub fn status(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// 重定向（Location 头）。
    pub fn redirect(status: u16, location: &str) -> Self {
        Self {
            status,
            headers: vec![("Location".into(), location.into())],
            body: Vec::new(),
        }
    }

    /// 追加 header。
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// 替换 body 与 Content-Type。
    pub fn with_body(mut self, content_type: &str, body: Vec<u8>) -> Self {
        self.headers.retain(|(k, _)| k != "Content-Type");
        self.headers
            .push(("Content-Type".into(), content_type.into()));
        self.body = body;
        self
    }
}

// ---------------------------------------------------------------------------
// HTTP mock server
// ---------------------------------------------------------------------------

/// 本地一次性 HTTP mock server（127.0.0.1 随机端口）。
///
/// 每个请求按 handler 闭包应答；响应带 `Connection: close`，reqwest 每请求新建连接。
/// Drop 时停线程。请求记录可跨线程读取。
pub struct MockServer {
    pub base: String,
    pub requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl MockServer {
    /// 已记录请求快照。
    pub fn recorded(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// 按 path（去 query）找请求。
    pub fn find(&self, path: &str) -> Option<RecordedRequest> {
        self.recorded().into_iter().find(|r| r.path_only() == path)
    }

    /// 某 path 的请求次数。
    pub fn count(&self, path: &str) -> usize {
        self.recorded()
            .iter()
            .filter(|r| r.path_only() == path)
            .count()
    }
}

/// 起 HTTP mock server；handler 决定每个请求的响应。
pub fn spawn(handler: impl Fn(&RecordedRequest) -> MockResponse + Send + 'static) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let requests: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let reqs = Arc::clone(&requests);
    let stop_thread = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !stop_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = handle_http_conn(stream, &handler, &reqs);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
    });
    MockServer {
        base: format!("http://127.0.0.1:{port}"),
        requests,
        stop,
        handle: Some(handle),
    }
}

/// 读一次 HTTP 请求（headers + Content-Length body），应答后关闭连接。
fn handle_http_conn(
    stream: TcpStream,
    handler: &impl Fn(&RecordedRequest) -> MockResponse,
    requests: &Mutex<Vec<RecordedRequest>>,
) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = std::io::BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let mut parts = line.trim_end().splitn(3, ' ');
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let content_length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }
    let req = RecordedRequest {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    requests.lock().unwrap().push(req.clone());
    let resp = handler(&req);
    let mut out = format!("HTTP/1.1 {} X\r\n", resp.status);
    for (k, v) in &resp.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n", resp.body.len()));
    out.push_str("Connection: close\r\n\r\n");
    let mut stream = stream;
    stream.write_all(out.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

// ---------------------------------------------------------------------------
// OaClient / LoginEngine 注入
// ---------------------------------------------------------------------------

/// 构建指向 mock base 的 OaClient（with_client 注入点，手动重定向 + cookie jar）。
pub fn oa_client(base: &str, jar: &SessionJar) -> OaClient {
    oa_client_timeout(base, jar, Duration::from_secs(5))
}

/// 同上，可配请求超时（Timeout 分类测试用）。
pub fn oa_client_timeout(base: &str, jar: &SessionJar, timeout: Duration) -> OaClient {
    let http = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_provider(Arc::new(jar.clone()))
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(2))
        .build()
        .expect("build mock client");
    OaClient::with_client(http, url::Url::parse(base).unwrap(), jar.clone())
}

/// 指向 mock base 的登录引擎。
pub fn engine(base: &str) -> LoginEngine {
    LoginEngine::new(oa_client(base, &SessionJar::new()))
}

// ---------------------------------------------------------------------------
// 脱敏 fixture（fixtures-source §1-§4）
// ---------------------------------------------------------------------------

/// 真实验证码 JPEG 字节（analysis/probe/captcha.jpg 副本，无凭证）。
pub const CAPTCHA_JPEG: &[u8] = include_bytes!("../fixtures/captcha.jpg");

/// 验证码响应（image/jpeg）。
pub fn captcha_response() -> MockResponse {
    MockResponse::status(200).with_body("image/jpeg", CAPTCHA_JPEG.to_vec())
}

/// loginSetting 基底（fixtures-source §1.1 脱敏；openRSA/hasValidateCode 可变）。
pub fn login_setting(open_rsa: &str, has_captcha: &str) -> serde_json::Value {
    serde_json::json!({
        "validateCodeKey": "00000000-0000-0000-0000-000000000001",
        "validateType": "0",
        "openRSA": open_rsa,
        "hasMultiLang": false,
        "hasValidateCode": has_captcha,
        "needforgotpassword": "0",
        "userUsbType": "0",
        "numValidateWrong": "0",
        "showDynamicPwd": "0"
    })
}

/// getLoginForm 响应体（含 formItems + loginSetting）。
pub fn login_form_body(setting: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "formItems": [
            {"atype":"account","name":"loginid","label":"登录名","id":"loginid","type":"text"},
            {"atype":"password","name":"userpassword","label":"登录密码","id":"userpassword","type":"password"}
        ],
        "loginSetting": setting,
        "qrcode": {
            "loginkey": "00000000-0000-0000-0000-000000000002",
            "text": "ecologylogin:00000000-0000-0000-0000-000000000002,actionName:QR_LOGIN"
        }
    })
}

/// checkLogin 成功响应（fixtures-source §2.1）。
pub fn check_success(userid: u64) -> serde_json::Value {
    serde_json::json!({
        "msgcode": "0", "msg": "登录成功", "loginstatus": "true",
        "userid": userid, "sumpasswordwrong": "0"
    })
}

/// checkLogin 失败响应（fixtures-source §2.2）。
pub fn check_failed(msg: &str, sum_wrong: &str) -> serde_json::Value {
    serde_json::json!({
        "loginstatus": "false", "msg": msg, "sumpasswordwrong": sum_wrong
    })
}

/// remindLogin 放行响应（fixtures-source §3）。
pub fn remind_ok() -> serde_json::Value {
    serde_json::json!({"status":"1","isUpPswd":"false","passwdReminder":"0","canpass":"1"})
}

/// getAccountList 有效响应（fixtures-source §4.1）。
pub fn account_body(userid: &str) -> serde_json::Value {
    serde_json::json!({
        "status": "1",
        "data": {"userid": userid, "username": "测试用户", "deptname": "测试部门"}
    })
}

/// 标准登录流程 mock 的可选项。
pub struct LoginOpts {
    pub setting: serde_json::Value,
    pub check: serde_json::Value,
    pub account: serde_json::Value,
    pub remind: serde_json::Value,
    /// Some 时 GetRsaInfo 返回该公钥（base64 SPKI）；None → 404。
    pub rsa_pub: Option<String>,
    pub rsa_code: String,
    pub rsa_flag: String,
    pub captcha: MockResponse,
    pub logout_status: u16,
}

impl Default for LoginOpts {
    fn default() -> Self {
        Self {
            setting: login_setting("0", "0"),
            check: check_success(1),
            account: account_body("1"),
            remind: remind_ok(),
            rsa_pub: None,
            rsa_code: "716b1486".into(),
            rsa_flag: "``RSA``".into(),
            captcha: captcha_response(),
            logout_status: 200,
        }
    }
}

/// 标准登录流程 handler：按 path 路由六个端点 + GetRsaInfo。
pub fn login_handler(opts: LoginOpts) -> impl Fn(&RecordedRequest) -> MockResponse {
    move |req| match req.path_only() {
        "/api/hrm/login/getLoginForm" => MockResponse::json_value(&login_form_body(&opts.setting)),
        "/weaver/weaver.file.MakeValidateCode" => opts.captcha.clone(),
        "/rsa/weaver.rsa.GetRsaInfo" => match &opts.rsa_pub {
            Some(pk) => MockResponse::json_value(&serde_json::json!({
                "rsa_flag": opts.rsa_flag, "rsa_pub": pk, "rsa_code": opts.rsa_code
            })),
            None => MockResponse::status(404),
        },
        "/api/hrm/login/checkLogin" => MockResponse::json_value(&opts.check),
        "/api/hrm/login/remindLogin" => MockResponse::json_value(&opts.remind),
        "/api/hrm/login/getAccountList" => MockResponse::json_value(&opts.account),
        "/api/hrm/login/checkLogout" => {
            if opts.logout_status == 200 {
                MockResponse::json("{}")
            } else {
                MockResponse::status(opts.logout_status)
            }
        }
        _ => MockResponse::status(404),
    }
}

/// 起标准登录流程 mock server。
pub fn login_server(opts: LoginOpts) -> MockServer {
    spawn(login_handler(opts))
}

// ---------------------------------------------------------------------------
// 测试专用 RSA 密钥（运行时生成，fixture 不存私钥）
// ---------------------------------------------------------------------------

/// 共享 2048-bit 测试密钥对（同一测试二进制内只生成一次）。
pub fn test_key_2048() -> &'static rsa::PrivateKey {
    static KEY: OnceLock<rsa::PrivateKey> = OnceLock::new();
    KEY.get_or_init(|| {
        rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).expect("generate 2048 test key")
    })
}

/// 生成指定 bit 数的测试密钥（1024 分段下限测试用）。
pub fn test_key(bits: usize) -> rsa::PrivateKey {
    rsa::PrivateKey::new(&mut getrandom::SysRng, bits).expect("generate test key")
}

/// 公钥 → base64 SPKI DER（GetRsaInfo.rsa_pub 格式）。
pub fn spki_base64(key: &rsa::PrivateKey) -> String {
    use base64::Engine as _;
    use rsa::pkcs8::spki::EncodePublicKey as _;
    let der = key
        .to_public_key()
        .to_public_key_der()
        .expect("encode SPKI");
    base64::engine::general_purpose::STANDARD.encode(der.as_bytes())
}

// ---------------------------------------------------------------------------
// 测试专用 SecretStore / 环境 id
// ---------------------------------------------------------------------------

/// 共享 SecretStore（同一测试二进制内只 probe 一次；Windows 为钥匙串，
/// 无桌面会话环境自动降级 MemoryOnly——两种后端下行为断言均成立）。
pub fn test_secrets() -> &'static SecretStore {
    static STORE: OnceLock<SecretStore> = OnceLock::new();
    STORE.get_or_init(SecretStore::probe)
}

/// 唯一测试环境 id（进程 id + 进程内递增 + 纳秒时间戳，避免并行/重跑碰撞）。
pub fn unique_env_id(tag: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("test-e9core-{tag}-{}-{n}-{nanos}", std::process::id())
}

/// 构造测试 Environment（base 指向 mock server）。
pub fn test_env(id: &str, base: &str) -> e9_core::config::Environment {
    e9_core::config::Environment {
        id: id.to_string(),
        name: "测试环境".into(),
        system_kind: e9_core::config::SystemKind::E9,
        base_url: base.to_string(),
        login_id: "testuser".into(),
        trusted_fingerprint: None,
        customer_id: None,
    }
}

// ---------------------------------------------------------------------------
// 本地 HTTPS mock server（自签证书运行时生成；TLS 握手期行为测试）
// ---------------------------------------------------------------------------

/// DER TLV 编码（tag + 长度 + 内容）。
fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = content.len();
    if len < 0x80 {
        out.push(len as u8);
    } else if len < 0x100 {
        out.push(0x81);
        out.push(len as u8);
    } else {
        out.push(0x82);
        out.push((len >> 8) as u8);
        out.push(len as u8);
    }
    out.extend_from_slice(content);
    out
}

fn der_seq(content: &[u8]) -> Vec<u8> {
    der_tlv(0x30, content)
}

/// 运行时生成自签 TLS 测试证书（sha256WithRSAEncryption，CN=localhost，无 SAN）。
///
/// 仅供本地握手测试：Strict 模式必然拒绝（自签）；Pinned 匹配路径不依赖 SAN。
/// 返回 (证书 DER, PKCS8 私钥 DER)。私钥只在内存，不落盘。
fn self_signed_cert() -> (Vec<u8>, Vec<u8>) {
    use rsa::pkcs8::spki::EncodePublicKey as _;
    use rsa::pkcs8::EncodePrivateKey as _;
    use rsa::signature::{SignatureEncoding as _, Signer as _};

    let key = test_key_2048();
    let spki = key.to_public_key().to_public_key_der().unwrap();

    // AlgorithmIdentifier: sha256WithRSAEncryption (1.2.840.113549.1.1.11) + NULL
    let alg = der_seq(&[
        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b, 0x05, 0x00,
    ]);
    // Name: CN=localhost
    let cn = der_seq(&der_tlv(
        0x31,
        &der_seq(&[
            0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x09, b'l', b'o', b'c', b'a', b'l', b'h', b'o',
            b's', b't',
        ]),
    ));
    let validity = der_seq(
        &[
            der_tlv(0x17, b"250101000000Z"),
            der_tlv(0x17, b"350101000000Z"),
        ]
        .concat(),
    );
    let mut tbs_content = Vec::new();
    tbs_content.extend(der_tlv(0xa0, &der_tlv(0x02, &[2]))); // version v3
    tbs_content.extend(der_tlv(0x02, &[1])); // serial
    tbs_content.extend(&alg);
    tbs_content.extend(&cn); // issuer
    tbs_content.extend(&validity);
    tbs_content.extend(&cn); // subject
    tbs_content.extend(spki.as_bytes());
    let tbs = der_seq(&tbs_content);

    let signing = rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(key.clone());
    let sig = signing.sign(&tbs);
    let mut cert_content = Vec::new();
    cert_content.extend(&tbs);
    cert_content.extend(&alg);
    let mut bit_string = vec![0x00];
    bit_string.extend(sig.to_bytes().as_ref());
    cert_content.extend(der_tlv(0x03, &bit_string));
    let cert = der_seq(&cert_content);

    let pkcs8 = key.to_pkcs8_der().unwrap();
    (cert, pkcs8.as_bytes().to_vec())
}

/// 共享 rustls ServerConfig（自签证书只生成一次）。
fn tls_server_config() -> (Arc<rustls::ServerConfig>, Vec<u8>) {
    static CFG: OnceLock<(Arc<rustls::ServerConfig>, Vec<u8>)> = OnceLock::new();
    CFG.get_or_init(|| {
        let (cert, key) = self_signed_cert();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(cert.clone())],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(key),
                ),
            )
            .expect("tls server config");
        (Arc::new(config), cert)
    })
    .clone()
}

/// 本地 HTTPS mock server：base 为 `https://localhost:{port}`。
///
/// `app_bytes` 记录握手成功后收到的应用数据字节数（TOFU 零外发断言用）。
pub struct TlsMockServer {
    pub base: String,
    /// 服务器叶子证书 DER（指纹计算用）。
    pub cert_der: Vec<u8>,
    pub requests: Arc<Mutex<Vec<RecordedRequest>>>,
    /// 所有连接累计收到的解密后应用字节数。
    pub app_bytes: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for TlsMockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// 起 HTTPS mock server（自签证书）。
pub fn spawn_tls(
    handler: impl Fn(&RecordedRequest) -> MockResponse + Send + Sync + 'static,
) -> TlsMockServer {
    let (config, cert_der) = tls_server_config();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls mock");
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let requests: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let app_bytes = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let reqs = Arc::clone(&requests);
    let bytes = Arc::clone(&app_bytes);
    let stop_thread = Arc::clone(&stop);
    let handler = Arc::new(handler);
    let handle = std::thread::spawn(move || {
        while !stop_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = handle_tls_conn(stream, &config, &*handler, &reqs, &bytes);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
    });
    TlsMockServer {
        base: format!("https://localhost:{port}"),
        cert_der,
        requests,
        app_bytes,
        stop,
        handle: Some(handle),
    }
}

/// 处理一条 TLS 连接：握手 → 读一次 HTTP 请求 → 应答 → close_notify。
///
/// 客户端在证书校验阶段中止（Strict 拒自签 / pin 不匹配 / TOFU 捕获）时，
/// 握手或读阶段出错即关闭，应用字节计数保持 0。
fn handle_tls_conn(
    mut stream: TcpStream,
    config: &Arc<rustls::ServerConfig>,
    handler: &impl Fn(&RecordedRequest) -> MockResponse,
    requests: &Mutex<Vec<RecordedRequest>>,
    app_bytes: &AtomicU64,
) -> Result<(), Box<dyn std::error::Error>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut conn = rustls::ServerConnection::new(Arc::clone(config))?;
    while conn.is_handshaking() {
        conn.complete_io(&mut stream)?;
    }
    // 读解密后的请求头（GET/POST 均先读 headers；body 按 Content-Length 补齐）。
    let mut data: Vec<u8> = Vec::new();
    let header_end = loop {
        if let Some(pos) = find_subslice(&data, b"\r\n\r\n") {
            break pos + 4;
        }
        let mut buf = [0u8; 4096];
        match conn.reader().read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                conn.complete_io(&mut stream)?;
            }
            Err(_) => return Ok(()),
        }
    };
    let head = String::from_utf8_lossy(&data[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").splitn(3, ' ');
    let method = first.next().unwrap_or("").to_string();
    let path = first.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    for h in lines {
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let content_length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    while data.len() < header_end + content_length {
        let mut buf = [0u8; 4096];
        match conn.reader().read(&mut buf) {
            Ok(0) => break,
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                conn.complete_io(&mut stream)?;
            }
            Err(_) => break,
        }
    }
    app_bytes.fetch_add(data.len() as u64, Ordering::SeqCst);
    let body =
        String::from_utf8_lossy(&data[header_end..(header_end + content_length).min(data.len())])
            .into_owned();
    let req = RecordedRequest {
        method,
        path,
        headers,
        body,
    };
    requests.lock().unwrap().push(req.clone());
    let resp = handler(&req);
    let mut out = format!("HTTP/1.1 {} X\r\n", resp.status);
    for (k, v) in &resp.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n", resp.body.len()));
    out.push_str("Connection: close\r\n\r\n");
    conn.writer().write_all(out.as_bytes())?;
    conn.writer().write_all(&resp.body)?;
    conn.send_close_notify();
    while conn.wants_write() {
        conn.write_tls(&mut stream)?;
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
/// OaResponse 无 Debug（生产类型，不可改）：取错误用此 helper 替代 unwrap_err。
pub fn expect_err(r: e9_core::error::Result<e9_core::http::OaResponse>) -> e9_core::error::E9Error {
    match r {
        Err(e) => e,
        Ok(_) => panic!("期望错误，实际成功"),
    }
}

/// 钥匙串串行化守卫（测试支持）：Windows 凭据管理器在并发写读删下出现短暂
/// 可见性缺失（直压探针证实 get/del NoEntry，无 API 错误；见 keyring_stress_probe）。
/// 生产 GUI 为顺序用户操作，不受影响；测试用此锁串行化涉钥匙串用例。
static KEYRING_LOCK: Mutex<()> = Mutex::new(());

pub fn keyring_guard() -> std::sync::MutexGuard<'static, ()> {
    KEYRING_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
