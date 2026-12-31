//! OS 钥匙串封装 + 内存降级（tech-design §5.3）。
//!
//! - 每环境两条独立条目：service="oa-info"（兼容自动迁移旧版 "e9-info"），user="{env_id}:password" / "{env_id}:cookies"。
//! - 启动时 [`SecretStore::probe`] 写/读/删探针；失败 → MemoryOnly（`is_persistent()=false`，
//!   UI 常驻横幅提示「凭证仅保存在内存，重启后需重新登录」）。
//! - 运行中钥匙串突然失败（如 Linux 锁屏后 secret-service 拒绝）：该次操作降级写内存，
//!   一次性告警，不崩溃。
//! - **日志零凭证**：本模块不打任何 value 相关日志（含错误详情，固定文案）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{RwLock, RwLockWriteGuard};

use crate::error::Result;

/// 钥匙串服务名（所有条目共用）。
const SERVICE: &str = "oa-info";
/// 旧版钥匙串服务名（用于无缝读取迁移旧环境凭证）。
const LEGACY_SERVICE: &str = "e9-info";
/// 探针条目用户名（启动探测后即删除）。
const PROBE_USER: &str = "__probe__";
/// 探针写入的固定哨兵值（非凭证）。
const PROBE_VALUE: &str = "__probe_value__";
/// 分片凭证清单前缀（绕过 Windows 凭据管理器单条 2560 字节 / ~1280 字符上限）。
const CHUNK_MANIFEST_PREFIX: &str = "__oa_chunked__:v1:";
/// 单个钥匙串分片最大字节数（UTF-16LE 下约 1800 字节，远低于 Windows 2560 字节硬上限）。
const KEYRING_CHUNK_MAX_BYTES: usize = 900;
/// 最多允许的分片数量（防止损坏清单造成过多钥匙串读写）。
const KEYRING_MAX_CHUNKS: usize = 64;

/// 凭证种类：每环境两条条目 + 全局 AI 识图 API Key + 客户 SVN 认证凭证。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// 登录密码。
    Password,
    /// 会话 Cookie（JSON 全量）。
    Cookies,
    /// 验证码 AI 识图 OpenAI 兼容 API Key（配合 `"__global__"` 使用）。
    AiApiKey,
    /// 客户代码仓 SVN 认证凭证（JSON `{username, password}`，按 customer_id 存储）。
    SvnAuth,
    /// 客户代码仓 Git HTTP(S) 认证凭证（JSON `{username, password}`，按 customer_id 存储）。
    GitAuth,
}

impl SecretKind {
    /// 条目用户名后缀。
    fn suffix(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Cookies => "cookies",
            Self::AiApiKey => "ai_api_key",
            Self::SvnAuth => "svn_auth",
            Self::GitAuth => "git_auth",
        }
    }
}

/// 凭证存储后端。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    /// OS 钥匙串（Windows 凭据管理器 / Apple 钥匙串 / secret-service）。
    Keyring,
    /// 钥匙串不可用：仅内存，重启即失。
    MemoryOnly,
}

/// 凭证存储：钥匙串优先，失败降级内存。
///
/// 内存表用 `RwLock`  interior mutability，使 get/set/delete 均以 `&self` 提供
/// （设计签名为 `&self`，多线程后台调用共享同一实例）。
pub struct SecretStore {
    backend: Backend,
    memory: RwLock<HashMap<(String, SecretKind), String>>,
    /// 运行中降级只告警一次。
    degraded_warned: AtomicBool,
}

impl std::fmt::Debug for SecretStore {
    /// 只输出后端与内存条目数，绝不输出任何凭证值。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.memory_lock().len();
        f.debug_struct("SecretStore")
            .field("backend", &self.backend)
            .field("memory_entries", &count)
            .finish()
    }
}

impl SecretStore {
    /// 启动探测：写/读/删一条探针条目；任一环节失败 → MemoryOnly。
    pub fn probe() -> Self {
        let ok = (|| -> keyring::Result<bool> {
            let entry = keyring::Entry::new(SERVICE, PROBE_USER)?;
            entry.set_password(PROBE_VALUE)?;
            let read_back = entry.get_password()?;
            // 删除尽力而为：读回校验后无论删除成败都清理一次。
            let deleted = entry.delete_credential();
            if read_back != PROBE_VALUE {
                return Ok(false);
            }
            deleted?;
            Ok(true)
        })();
        let backend = match ok {
            Ok(true) => Backend::Keyring,
            _ => {
                // 探测失败：尽力清理可能残留的探针条目，然后降级。
                if let Ok(entry) = keyring::Entry::new(SERVICE, PROBE_USER) {
                    let _ = entry.delete_credential();
                }
                tracing::warn!("系统钥匙串不可用，凭证将仅保存在内存中，重启后需重新登录");
                Backend::MemoryOnly
            }
        };
        Self {
            backend,
            memory: RwLock::new(HashMap::new()),
            degraded_warned: AtomicBool::new(false),
        }
    }

    /// 凭证是否可持久化（false → UI 常驻降级横幅）。
    pub fn is_persistent(&self) -> bool {
        self.backend == Backend::Keyring
    }

    /// 读取凭证；无条目 → Ok(None)。钥匙串运行中失败 → 降级读内存，不崩溃。
    /// 若新服务名 `oa-info` 下无条目，则回退检查旧服务名 `e9-info` 并透明迁移。
    /// 自动还原经分片存储的超长凭证（如多集群 Cookie）。
    pub fn get(&self, env_id: &str, kind: SecretKind) -> Result<Option<String>> {
        if self.backend == Backend::Keyring {
            let user = entry_user(env_id, kind);
            match keyring_read_value(SERVICE, &user) {
                Ok(Some(value)) => return Ok(Some(value)),
                Ok(None) => {
                    // 新服务名无条目时，回退读取旧服务名 `e9-info` 并透明迁移。
                    if let Ok(Some(legacy_val)) = keyring_read_value(LEGACY_SERVICE, &user) {
                        let _ = keyring_write_value(SERVICE, &user, &legacy_val);
                        return Ok(Some(legacy_val));
                    }
                }
                Err(()) => self.warn_degraded(),
            }
        }
        Ok(self.memory_lock().get(&(env_id.to_string(), kind)).cloned())
    }

    /// 写入凭证（超长值自动透明分片以绕过 Windows 凭据管理器 2560 字节硬上限）。
    /// 钥匙串运行中失败 → 该次降级写内存，不崩溃。
    pub fn set(&self, env_id: &str, kind: SecretKind, value: &str) -> Result<()> {
        if self.backend == Backend::Keyring {
            let user = entry_user(env_id, kind);
            match keyring_write_value(SERVICE, &user, value) {
                Ok(()) => {
                    // 钥匙串写入成功：清掉可能过期的内存降级副本。
                    self.memory_lock().remove(&(env_id.to_string(), kind));
                    return Ok(());
                }
                Err(()) => self.warn_degraded(),
            }
        }
        self.memory_lock()
            .insert((env_id.to_string(), kind), value.to_string());
        Ok(())
    }

    /// 删除凭证（含可能存在的分片条目）；无条目视为成功。钥匙串运行中失败 → 仍清内存副本，不崩溃。
    pub fn delete(&self, env_id: &str, kind: SecretKind) -> Result<()> {
        if self.backend == Backend::Keyring {
            let user = entry_user(env_id, kind);
            if keyring_delete_value(SERVICE, &user).is_err() {
                self.warn_degraded();
            }
            // 同步清理旧服务名 `e9-info` 下的残留条目。
            let _ = keyring_delete_value(LEGACY_SERVICE, &user);
        }
        self.memory_lock().remove(&(env_id.to_string(), kind));
        Ok(())
    }

    /// 内存表写锁；锁中毒时恢复内部数据（凭证表无不变量可破坏，稳定性优先）。
    fn memory_lock(&self) -> RwLockWriteGuard<'_, HashMap<(String, SecretKind), String>> {
        self.memory.write().unwrap_or_else(|e| e.into_inner())
    }

    /// 运行中降级一次性告警（固定文案，不含任何凭证/错误详情）。
    fn warn_degraded(&self) {
        if !self.degraded_warned.swap(true, Ordering::Relaxed) {
            tracing::warn!("系统钥匙串操作失败，本次凭证操作已降级为内存保存");
        }
    }
}

/// 钥匙串条目用户名："{env_id}:password" / "{env_id}:cookies"。
fn entry_user(env_id: &str, kind: SecretKind) -> String {
    format!("{env_id}:{}", kind.suffix())
}

fn chunk_user(base_user: &str, idx: usize) -> String {
    format!("{base_user}#c{idx}")
}

/// 按 UTF-8 字符边界把字符串切分为每片不超过 `max_bytes` 的分片列表。
fn split_utf8_chunks(value: &str, max_bytes: usize) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < value.len() {
        let mut end = (start + max_bytes).min(value.len());
        while end > start && !value.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            // 极端情况下单字符超限，取下一个字符边界
            end = value[start..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| start + i)
                .unwrap_or(value.len());
        }
        chunks.push(&value[start..end]);
        start = end;
    }
    chunks
}

fn cleanup_chunks_from(service: &str, base_user: &str, start_idx: usize) {
    for idx in start_idx..KEYRING_MAX_CHUNKS {
        let Ok(entry) = keyring::Entry::new(service, &chunk_user(base_user, idx)) else {
            break;
        };
        match entry.delete_credential() {
            Ok(()) => {}
            Err(keyring::Error::NoEntry) => break,
            Err(_) => break,
        }
    }
}

fn keyring_read_value(service: &str, user: &str) -> std::result::Result<Option<String>, ()> {
    let entry = keyring::Entry::new(service, user).map_err(|_| ())?;
    match entry.get_password() {
        Ok(raw) => {
            if let Some(count_str) = raw.strip_prefix(CHUNK_MANIFEST_PREFIX) {
                let count = count_str
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0 && n <= KEYRING_MAX_CHUNKS)
                    .ok_or(())?;
                let mut merged = String::with_capacity(count * KEYRING_CHUNK_MAX_BYTES);
                for idx in 0..count {
                    let c_entry =
                        keyring::Entry::new(service, &chunk_user(user, idx)).map_err(|_| ())?;
                    let part = c_entry.get_password().map_err(|_| ())?;
                    merged.push_str(&part);
                }
                Ok(Some(merged))
            } else {
                Ok(Some(raw))
            }
        }
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(()),
    }
}

fn keyring_write_value(service: &str, user: &str, value: &str) -> std::result::Result<(), ()> {
    let entry = keyring::Entry::new(service, user).map_err(|_| ())?;
    if value.len() <= KEYRING_CHUNK_MAX_BYTES {
        entry.set_password(value).map_err(|_| ())?;
        cleanup_chunks_from(service, user, 0);
        return Ok(());
    }
    let chunks = split_utf8_chunks(value, KEYRING_CHUNK_MAX_BYTES);
    if chunks.len() > KEYRING_MAX_CHUNKS {
        return Err(());
    }
    for (idx, chunk) in chunks.iter().enumerate() {
        let c_entry = keyring::Entry::new(service, &chunk_user(user, idx)).map_err(|_| ())?;
        c_entry.set_password(chunk).map_err(|_| ())?;
    }
    let manifest = format!("{CHUNK_MANIFEST_PREFIX}{}", chunks.len());
    entry.set_password(&manifest).map_err(|_| ())?;
    cleanup_chunks_from(service, user, chunks.len());
    Ok(())
}

fn keyring_delete_value(service: &str, user: &str) -> std::result::Result<(), ()> {
    let entry = keyring::Entry::new(service, user).map_err(|_| ())?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(_) => return Err(()),
    }
    cleanup_chunks_from(service, user, 0);
    Ok(())
}
