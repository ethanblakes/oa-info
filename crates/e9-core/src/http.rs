//! OaClient：请求头 / 手动重定向 / 状态码语义（tech-design §5.6）。
//!
//! `request` 逐条镜像参考实现 connection.ts:52-84（oaRequest）：
//! - 循环 ≤6 跳；每跳带 Accept / X-Requested-With / Referer / Origin，POST 加表单 Content-Type；
//! - 301/302/303/307/308 手动跟随：Location 缺失拒绝；跨源（scheme+host+port）拒绝（SSO），
//!   拒绝发生在下一跳请求之前，Cookie 不会带往外部源；
//! - 303 或 301/302+POST → 转 GET 弃 body；307/308 保持方法与 body；
//! - 401 → SessionExpired；403 → NoPermission；其他非 2xx → HttpStatus；
//! - reqwest 错误分类：超时 → Timeout；证书错误按 TrustMode → TlsUntrusted / FingerprintChanged；
//!   其余 → Network。
//!
//! 日志仅 method + path（去 query）+ status + 错误变体名；禁止 body/Cookie/表单值。

use reqwest::header::{ACCEPT, CONTENT_TYPE, ORIGIN, REFERER};
use reqwest::Method;

use crate::config::{validate_base_url, Environment};
use crate::cookies::SessionJar;
use crate::error::{E9Error, Result};
use crate::tls::{self, TrustMode};

/// 最大请求次数（镜像参考 `for (redirect = 0; redirect < 6; ...)`：
/// 6 次请求内必须得到非重定向响应，否则 TooManyRedirects）。
const MAX_HOPS: usize = 6;
/// 表单 Content-Type（镜像参考实现，含 charset）。
const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded; charset=UTF-8";
/// 流程/建模后台查询页面 Referer。
pub const QUERY_REFERER: &str = "/wui/engine.html";
/// 登录阶段 Referer（原硬编码值）。
const LOGIN_REFERER: &str = "/wui/index.html";

/// OA HTTP 客户端：绑定单个环境 base 与会话 Cookie jar（Clone 共享同一会话与连接池）。
#[derive(Clone)]
pub struct OaClient {
    http: reqwest::blocking::Client,
    base: url::Url,
    /// 会话 Cookie jar（clone 共享同一存储）。
    pub jar: SessionJar,
    /// 证书信任模式（用于区分 TlsUntrusted / FingerprintChanged）。
    trust: TrustMode,
}

/// 一次成功的 HTTP 响应（非 2xx 已在 request 中转为错误）。
pub struct OaResponse {
    /// HTTP 状态码。
    pub status: u16,
    /// Content-Type 头原始值（可能含 charset 参数）。
    pub content_type: Option<String>,
    /// 响应 body 字节。
    pub body: Vec<u8>,
}

impl OaClient {
    /// 按环境构建：校验 base_url + 按信任模式建 TLS Client。
    pub fn new(env: &Environment, jar: SessionJar, trust: TrustMode) -> Result<Self> {
        let base = validate_base_url(&env.base_url)?;
        let http = tls::build_client(&jar, trust)?;
        Ok(Self {
            http,
            base,
            jar,
            trust,
        })
    }

    /// 注入既有 reqwest Client（对设计的补充：供 TASK-04 指向本地 mock server 单测）。
    ///
    /// 信任模式按 Strict 记录（mock 通常为 http，证书错误分类不参与）。
    pub fn with_client(http: reqwest::blocking::Client, base: url::Url, jar: SessionJar) -> Self {
        Self {
            http,
            base,
            jar,
            trust: TrustMode::Strict,
        }
    }

    /// 环境 base URL（供上层查询 scheme，判定 HTTP 明文警告等）。
    pub fn base(&self) -> &url::Url {
        &self.base
    }

    /// GET 请求（path 以 `/` 开头，可含 query）。
    pub fn get(&self, path: &str) -> Result<OaResponse> {
        self.request(Method::GET, path, None)
    }

    /// 发送原始同源 HTTP 请求（供 E9 日志探测与 Range 分片流式读取使用）。
    ///
    /// 自动复用环境 CookieJar 与 TLS 信任策略，不自动跟随跨源重定向，可自定义单次超时与 Range 头。
    pub fn send_raw(
        &self,
        method: Method,
        path: &str,
        range: Option<&str>,
        timeout: std::time::Duration,
    ) -> Result<reqwest::blocking::Response> {
        let base_str = self.base.as_str().trim_end_matches('/');
        let url = url::Url::parse(&format!("{base_str}{path}"))
            .map_err(|_| E9Error::Config("接口路径无效".to_string()))?;
        let origin = self.base.origin().ascii_serialization();
        let referer = format!("{base_str}{LOGIN_REFERER}");
        let mut req = self
            .http
            .request(method, url)
            .timeout(timeout)
            .header(ACCEPT, "*/*")
            .header(ORIGIN, &origin)
            .header(REFERER, &referer);
        if let Some(r) = range {
            req = req.header(reqwest::header::RANGE, r);
        }
        req.send()
            .map_err(|e| classify_reqwest_error(&e, self.trust))
    }

    /// POST 表单请求。
    pub fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Result<OaResponse> {
        self.request(Method::POST, path, Some(form))
    }

    /// GET 并解析 JSON（失败 → InvalidJson）。
    pub fn get_json(&self, path: &str) -> Result<serde_json::Value> {
        let resp = self.get(path)?;
        parse_json(path, &resp.body)
    }

    /// POST 表单并解析 JSON（失败 → InvalidJson）。
    pub fn post_json(&self, path: &str, form: &[(&str, &str)]) -> Result<serde_json::Value> {
        let resp = self.post_form(path, form)?;
        parse_json(path, &resp.body)
    }

    /// GET 并解析 JSON，使用指定同源 Referer 路径（非法值回退登录 Referer）。
    pub fn get_json_with_referer(
        &self,
        path: &str,
        referer_path: &str,
    ) -> Result<serde_json::Value> {
        let resp = self.request_with_referer(Method::GET, path, None, referer_path)?;
        parse_json(path, &resp.body)
    }

    /// POST 表单并解析 JSON，使用指定同源 Referer 路径（非法值回退登录 Referer）。
    pub fn post_json_with_referer(
        &self,
        path: &str,
        form: &[(&str, &str)],
        referer_path: &str,
    ) -> Result<serde_json::Value> {
        let resp = self.request_with_referer(Method::POST, path, Some(form), referer_path)?;
        parse_json(path, &resp.body)
    }

    /// POST JSON 请求体并解析 JSON 响应（E10 协议专用，复用同一 CookieJar 与 TLS 策略）。
    pub fn post_json_body(
        &self,
        path: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.post_json_body_with_header(path, payload, None)
    }

    /// POST JSON 请求体并附加可选自定义请求头（如 E10 的 `eteamsid`）。
    pub fn post_json_body_with_header(
        &self,
        path: &str,
        payload: &serde_json::Value,
        extra_header: Option<(&str, &str)>,
    ) -> Result<serde_json::Value> {
        let base_str = self.base.as_str().trim_end_matches('/');
        let url = url::Url::parse(&format!("{base_str}{path}"))
            .map_err(|_| E9Error::Config("接口路径无效".to_string()))?;
        let bytes = self.post_json_body_raw_with_header(&url, payload, extra_header)?;
        parse_json(path, &bytes)
    }

    /// GET 请求并附加单个自定义请求头（如 E10 的 `eteamsid`），解析 JSON 响应。
    pub fn get_json_with_header(
        &self,
        path: &str,
        header_name: &str,
        header_value: &str,
    ) -> Result<serde_json::Value> {
        let base_str = self.base.as_str().trim_end_matches('/');
        let url = url::Url::parse(&format!("{base_str}{path}"))
            .map_err(|_| E9Error::Config("接口路径无效".to_string()))?;
        let origin = self.base.origin().ascii_serialization();
        let referer = format!("{base_str}/");
        let resp = self
            .http
            .request(Method::GET, url)
            .header(ACCEPT, "application/json, */*")
            .header("X-Requested-With", "XMLHttpRequest")
            .header(ORIGIN, &origin)
            .header(REFERER, &referer)
            .header(header_name, header_value)
            .send()
            .map_err(|e| classify_reqwest_error(&e, self.trust))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .bytes()
            .map_err(|e| classify_reqwest_error(&e, self.trust))?
            .to_vec();
        if status == 401 {
            return Err(E9Error::SessionExpired);
        }
        if status == 403 {
            return Err(E9Error::NoPermission);
        }
        if !(200..300).contains(&status) {
            return Err(E9Error::HttpStatus(status));
        }
        parse_json(path, &bytes)
    }

    /// 单跳 GET（不跟随重定向），提取 3xx 响应的 `Location` 头（供 E10 切租户提取 ticket）。
    pub fn get_redirect_location(&self, path: &str) -> Result<String> {
        let base_str = self.base.as_str().trim_end_matches('/');
        let url = url::Url::parse(&format!("{base_str}{path}"))
            .map_err(|_| E9Error::Config("接口路径无效".to_string()))?;
        let origin = self.base.origin().ascii_serialization();
        let referer = format!("{base_str}/");
        let resp = self
            .http
            .request(Method::GET, url)
            .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
            .header(ORIGIN, &origin)
            .header(REFERER, &referer)
            .send()
            .map_err(|e| classify_reqwest_error(&e, self.trust))?;
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(E9Error::SessionExpired);
        }
        if status == 403 {
            return Err(E9Error::NoPermission);
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
                .ok_or(E9Error::RedirectMissingLocation);
        }
        Err(E9Error::UnexpectedResponse)
    }

    /// POST JSON 请求体并返回原始响应字节（供 E10 验证码 Base64 图片接口使用）。
    pub fn post_json_body_raw(
        &self,
        url: &url::Url,
        payload: &serde_json::Value,
    ) -> Result<Vec<u8>> {
        self.post_json_body_raw_with_header(url, payload, None)
    }

    /// POST JSON 请求体并返回原始响应字节（支持附加单个自定义请求头）。
    fn post_json_body_raw_with_header(
        &self,
        url: &url::Url,
        payload: &serde_json::Value,
        extra_header: Option<(&str, &str)>,
    ) -> Result<Vec<u8>> {
        let base_str = self.base.as_str().trim_end_matches('/');
        let origin = self.base.origin().ascii_serialization();
        let referer = format!("{base_str}/");
        let mut req = self
            .http
            .request(Method::POST, url.clone())
            .header(ACCEPT, "application/json, */*")
            .header(CONTENT_TYPE, "application/json; charset=UTF-8")
            .header(ORIGIN, &origin)
            .header(REFERER, &referer);
        if let Some((k, v)) = extra_header {
            req = req.header(k, v);
        }
        let resp = req
            .json(payload)
            .send()
            .map_err(|e| classify_reqwest_error(&e, self.trust))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .bytes()
            .map_err(|e| classify_reqwest_error(&e, self.trust))?
            .to_vec();
        if status == 401 {
            return Err(E9Error::SessionExpired);
        }
        if status == 403 {
            return Err(E9Error::NoPermission);
        }
        if !(200..300).contains(&status) {
            return Err(E9Error::HttpStatus(status));
        }
        Ok(bytes)
    }

    /// 登录阶段核心请求：固定使用 [`LOGIN_REFERER`]（行为与 v1 逐字节等价）。
    fn request(
        &self,
        method: Method,
        path: &str,
        form: Option<&[(&str, &str)]>,
    ) -> Result<OaResponse> {
        self.request_with_referer(method, path, form, LOGIN_REFERER)
    }

    /// 核心请求（可覆盖 Referer 路径）：手动重定向 ≤6 跳，语义逐条镜像参考 oaRequest。
    fn request_with_referer(
        &self,
        method: Method,
        path: &str,
        form: Option<&[(&str, &str)]>,
        referer_path: &str,
    ) -> Result<OaResponse> {
        // 镜像参考 `new URL(base + path)`：字符串拼接（保留 base 可能的路径前缀）。
        let base_str = self.base.as_str().trim_end_matches('/');
        let mut url = url::Url::parse(&format!("{base_str}{path}"))
            .map_err(|_| E9Error::Config("接口路径无效".to_string()))?;
        let mut method = method;
        // 表单编码与参考 URLSearchParams 语义一致（application/x-www-form-urlencoded）。
        let mut body: Option<String> = form.map(|pairs| {
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(pairs.iter().copied())
                .finish()
        });
        let referer = format!("{base_str}{}", normalize_referer(referer_path));
        let origin = self.base.origin().ascii_serialization();
        let base_origin = self.base.origin();

        for _ in 0..MAX_HOPS {
            let mut builder = self
                .http
                .request(method.clone(), url.clone())
                .header(ACCEPT, "application/json, image/*, */*")
                .header("X-Requested-With", "XMLHttpRequest")
                .header(REFERER, &referer)
                .header(ORIGIN, &origin);
            if let Some(b) = body.clone() {
                builder = builder.header(CONTENT_TYPE, FORM_CONTENT_TYPE).body(b);
            }
            let response = builder.send().map_err(|e| {
                let mapped = classify_reqwest_error(&e, self.trust);
                tracing::debug!(
                    method = %method,
                    path = url.path(),
                    error = variant_name(&mapped),
                    "OA 请求失败"
                );
                mapped
            })?;
            // Cookie 由 cookie_provider 在响应上自动入库（含重定向响应）。
            let status = response.status().as_u16();
            tracing::debug!(method = %method, path = url.path(), status, "OA 响应");

            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(E9Error::RedirectMissingLocation)?;
                let next = url
                    .join(location)
                    .map_err(|_| E9Error::RedirectMissingLocation)?;
                if next.origin() != base_origin {
                    // 跨源 = SSO 外部认证：直接拒绝，不再发起请求（Cookie 不外发）。
                    tracing::debug!(
                        method = %method,
                        path = url.path(),
                        error = "SsoRedirect",
                        "OA 跨源重定向被拒绝"
                    );
                    return Err(E9Error::SsoRedirect);
                }
                url = next;
                if status == 303 || (matches!(status, 301 | 302) && method == Method::POST) {
                    method = Method::GET;
                    body = None;
                }
                continue;
            }
            if status == 401 {
                return Err(E9Error::SessionExpired);
            }
            if status == 403 {
                return Err(E9Error::NoPermission);
            }
            if !(200..300).contains(&status) {
                return Err(E9Error::HttpStatus(status));
            }
            let content_type = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let bytes = response.bytes().map_err(|e| {
                let mapped = classify_reqwest_error(&e, self.trust);
                tracing::debug!(
                    method = %method,
                    path = url.path(),
                    error = variant_name(&mapped),
                    "OA 响应读取失败"
                );
                mapped
            })?;
            return Ok(OaResponse {
                status,
                content_type,
                body: bytes.to_vec(),
            });
        }
        Err(E9Error::TooManyRedirects)
    }
}

/// 解析 JSON body；失败 → InvalidJson（不记录 body 内容）。
fn parse_json(path: &str, body: &[u8]) -> Result<serde_json::Value> {
    serde_json::from_slice(body).map_err(|_| {
        tracing::debug!(
            path = path_no_query(path),
            error = "InvalidJson",
            "OA JSON 解析失败"
        );
        E9Error::InvalidJson
    })
}

/// 仅接受以 `'/'` 开头的同源相对路径；否则回退 [`LOGIN_REFERER`]
/// （防绝对 URL、协议相对 `//evil`、含 `://` 的值注入）。
fn normalize_referer(referer_path: &str) -> &str {
    if referer_path.starts_with('/')
        && !referer_path.starts_with("//")
        && !referer_path.contains("://")
    {
        referer_path
    } else {
        LOGIN_REFERER
    }
}

/// 日志用 path：去掉 query（query 可能含 validateCodeKey 等参数值）。
fn path_no_query(path: &str) -> &str {
    path.split('?').next().unwrap_or(path)
}

/// reqwest 错误分类（tech-design §5.6 第 5 条）。
fn classify_reqwest_error(err: &reqwest::Error, trust: TrustMode) -> E9Error {
    if err.is_timeout() {
        return E9Error::Timeout;
    }
    if is_cert_error(err) {
        return match trust {
            TrustMode::Pinned(_) => E9Error::FingerprintChanged,
            TrustMode::Strict => E9Error::TlsUntrusted,
        };
    }
    // is_connect 与其余传输错误统一归 Network。
    E9Error::Network
}

/// 沿错误 source 链查找 rustls 证书校验失败（InvalidCertificate）。
///
/// TLS 错误经 tokio-rustls 包装为 io::Error，需同时检查 `io::Error::get_ref`。
fn is_cert_error(err: &(dyn std::error::Error + 'static)) -> bool {
    fn walk(err: &(dyn std::error::Error + 'static), depth: usize) -> bool {
        const MAX_DEPTH: usize = 16;
        if depth > MAX_DEPTH {
            return false;
        }
        if let Some(rustls_err) = err.downcast_ref::<rustls::Error>() {
            if matches!(rustls_err, rustls::Error::InvalidCertificate(_)) {
                return true;
            }
        }
        if let Some(io_err) = err.downcast_ref::<std::io::Error>() {
            if let Some(inner) = io_err.get_ref() {
                if walk(inner, depth + 1) {
                    return true;
                }
            }
        }
        match err.source() {
            Some(next) => walk(next, depth + 1),
            None => false,
        }
    }
    walk(err, 0)
}

/// 错误变体名（日志脱敏：只记录变体，不记录 Display 文案与字段值）。
fn variant_name(err: &E9Error) -> &'static str {
    match err {
        E9Error::Network => "Network",
        E9Error::Timeout => "Timeout",
        E9Error::TlsUntrusted => "TlsUntrusted",
        E9Error::FingerprintChanged => "FingerprintChanged",
        E9Error::SessionExpired => "SessionExpired",
        E9Error::NoPermission => "NoPermission",
        E9Error::HttpStatus(_) => "HttpStatus",
        E9Error::TooManyRedirects => "TooManyRedirects",
        E9Error::RedirectMissingLocation => "RedirectMissingLocation",
        E9Error::SsoRedirect => "SsoRedirect",
        E9Error::InvalidJson => "InvalidJson",
        _ => "Other",
    }
}
