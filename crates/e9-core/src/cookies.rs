//! 会话 Cookie jar（tech-design §5.4）。
//!
//! - 每环境一个独立 [`SessionJar`]（会话隔离）；reqwest `cookie_provider(jar.clone())`
//!   随每个手动重定向跳自动附带 Cookie。
//! - 持久化时机：登录成功 / 启动验证成功后 → [`SessionJar::export_json`] →
//!   `secrets.set(env, Cookies, json)`。**唯一落盘通道是钥匙串**。
//! - 序列化用 cookie_store 0.22 推荐的 `serde::json` 模块（旧 save_json/load_json 已弃用），
//!   导出含会话级（非持久）与 HttpOnly Cookie 全量，导入跳过已过期条目。

use std::io::{Read, Write};
use std::sync::{Arc, RwLock};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use cookie_store::{CookieStore, RawCookie};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use reqwest::header::HeaderValue;

use crate::error::Result;

/// 压缩 Cookie 载荷前缀（避免长 Cookie JSON 触发 Windows 凭据管理器 2560 字节上限）。
const GZ_PREFIX: &str = "gz:";

/// 线程安全的会话 Cookie 容器；Clone 共享同一存储。
#[derive(Clone)]
pub struct SessionJar(Arc<RwLock<CookieStore>>);

impl Default for SessionJar {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SessionJar {
    /// 脱敏输出：绝不打印 Cookie 名值。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionJar(<redacted>)")
    }
}

impl SessionJar {
    /// 新建空 jar（CookieStore::default()，已关 public_suffix）。
    pub fn new() -> Self {
        Self(Arc::new(RwLock::new(CookieStore::default())))
    }

    /// 导出全量 Cookie（含 HttpOnly 与会话级/非持久 Cookie），并以 gzip+base64 紧凑编码。
    ///
    /// 序列化失败按空会话处理（返回 "[]"），不 panic。
    pub fn export_json(&self) -> String {
        let store = self.0.read().unwrap_or_else(|e| e.into_inner());
        let mut buf: Vec<u8> = Vec::new();
        match cookie_store::serde::json::save_incl_expired_and_nonpersistent(&store, &mut buf) {
            Ok(()) => {
                // 超过 1024 字节时启用 gzip + base64 紧凑编码（常见 3~4KB 集群 Cookie 可压至 ~600 字节）
                if buf.len() > 1024 {
                    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
                    if enc.write_all(&buf).is_ok() {
                        if let Ok(compressed) = enc.finish() {
                            return format!("{GZ_PREFIX}{}", BASE64.encode(compressed));
                        }
                    }
                }
                String::from_utf8(buf).unwrap_or_else(|_| "[]".to_string())
            }
            Err(_) => "[]".to_string(),
        }
    }

    /// 从 JSON（或 `gz:<base64>` 压缩载荷）导入 Cookie；跳过已过期条目。
    ///
    /// 失败语义 = 空 jar（视为会话失效，走重新登录），不 panic。
    pub fn import_json(s: &str) -> Result<Self> {
        let decoded_buf: Vec<u8>;
        let json_bytes: &[u8] = if let Some(b64) = s.strip_prefix(GZ_PREFIX) {
            let Ok(compressed) = BASE64.decode(b64.trim()) else {
                tracing::debug!("压缩 Cookie Base64 解码失败，按空会话处理");
                return Ok(Self::new());
            };
            let mut gz = GzDecoder::new(compressed.as_slice());
            let mut raw = Vec::new();
            if gz.read_to_end(&mut raw).is_err() {
                tracing::debug!("压缩 Cookie gzip 解压失败，按空会话处理");
                return Ok(Self::new());
            }
            decoded_buf = raw;
            &decoded_buf
        } else {
            s.as_bytes()
        };
        match cookie_store::serde::json::load(json_bytes) {
            Ok(store) => Ok(Self(Arc::new(RwLock::new(store)))),
            Err(_) => {
                // 固定文案：serde 错误详情可能含输入片段（Cookie 值），不记录。
                tracing::debug!("Cookie 数据导入失败，按空会话处理");
                Ok(Self::new())
            }
        }
    }

    /// 清空全部 Cookie（登出 / 401 / prepare 重置）。
    pub fn clear(&self) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl reqwest::cookie::CookieStore for SessionJar {
    fn set_cookies(&self, cookie_headers: &mut dyn Iterator<Item = &HeaderValue>, url: &url::Url) {
        let cookies = cookie_headers.filter_map(|val| {
            std::str::from_utf8(val.as_bytes())
                .ok()
                .and_then(|s| RawCookie::parse(s).ok())
                .map(|c| c.into_owned())
        });
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .store_response_cookies(cookies, url);
    }

    fn cookies(&self, url: &url::Url) -> Option<HeaderValue> {
        let header = self
            .0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get_request_values(url)
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        if header.is_empty() {
            return None;
        }
        HeaderValue::from_str(&header).ok()
    }
}
