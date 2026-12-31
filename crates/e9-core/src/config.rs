//! 非敏感配置：AppConfig / Environment 与 config.json 原子读写（tech-design §5.2）。
//!
//! **禁止字段**：密码、Cookie、任何凭证。凭证唯一落盘通道是 [`crate::secrets`]。
//! config.json 损坏不崩溃：备份为 config.json.bak 后重建默认配置。

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{E9Error, Result};
use crate::query::BusinessDataScope;

/// 当前配置格式版本。
pub const CONFIG_VERSION: u32 = 1;

/// 默认会话保活间隔（秒）：2 分钟。
pub const DEFAULT_KEEPALIVE_INTERVAL_SECS: u64 = 120;
/// 允许的最小保活间隔（秒）：30 秒（避免过于频繁请求）。
pub const MIN_KEEPALIVE_INTERVAL_SECS: u64 = 30;
/// 允许的最大保活间隔（秒）：60 分钟。
pub const MAX_KEEPALIVE_INTERVAL_SECS: u64 = 3600;

/// 全局会话保活配置（非敏感配置）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepaliveConfig {
    /// 是否启用后台定时保活（默认开启）。
    #[serde(default = "default_keepalive_enabled")]
    pub enabled: bool,
    /// 保活间隔（秒），默认 120 秒（2 分钟）。
    #[serde(default = "default_keepalive_interval_secs")]
    pub interval_secs: u64,
}

impl Default for KeepaliveConfig {
    fn default() -> Self {
        Self {
            enabled: default_keepalive_enabled(),
            interval_secs: default_keepalive_interval_secs(),
        }
    }
}

impl KeepaliveConfig {
    /// 返回合法范围内的保活间隔秒数（防手工改配置触发高频请求）。
    pub fn clamped_interval_secs(&self) -> u64 {
        self.interval_secs
            .clamp(MIN_KEEPALIVE_INTERVAL_SECS, MAX_KEEPALIVE_INTERVAL_SECS)
    }
}

fn default_keepalive_enabled() -> bool {
    true
}

fn default_keepalive_interval_secs() -> u64 {
    DEFAULT_KEEPALIVE_INTERVAL_SECS
}

/// 验证码 AI 识图配置（OpenAI 兼容接口；API Key 单独存于系统钥匙串，不落盘 config.json）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CaptchaAiConfig {
    /// 是否启用验证码自动识别填充（仅填充输入框，绝不自动提交登录）。
    #[serde(default)]
    pub enabled: bool,
    /// OpenAI 兼容接口 Base URL（如 `https://dashscope.aliyuncs.com/compatible-mode/v1`）。
    #[serde(default)]
    pub base_url: String,
    /// 视觉识图模型名（如 `qwen-vl-max` / `gpt-4o-mini`）。
    #[serde(default)]
    pub model: String,
}

/// 业务数据 AI 访问免询问权限配置（默认全部关闭）。
///
/// 关闭状态下，AI 通过 MCP 调用对应业务数据接口时，桌面端会逐次弹窗请求用户许可；
/// 仅当用户经过 5 秒倒计时与免责声明确认后手动开启某项，AI 才可免询问访问该分类数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BusinessDataPermissions {
    /// 人员信息查询（sys.hrm.*）。
    #[serde(default)]
    pub hrm: bool,
    /// 流程监控与流程实例详情数据（wf.monitor.* + 流程表单详情/审批意见）。
    #[serde(default)]
    pub workflow_data: bool,
    /// 建模查询列表与详情卡片数据（cube.search.* + 建模记录详情）。
    #[serde(default)]
    pub cube_data: bool,
}

impl BusinessDataPermissions {
    /// 判断指定业务数据分类是否已开启免询问访问。
    pub fn is_enabled(&self, scope: BusinessDataScope) -> bool {
        match scope {
            BusinessDataScope::Hrm => self.hrm,
            BusinessDataScope::WorkflowData => self.workflow_data,
            BusinessDataScope::CubeData => self.cube_data,
        }
    }

    /// 设置指定业务数据分类的免询问开关。
    pub fn set(&mut self, scope: BusinessDataScope, enabled: bool) {
        match scope {
            BusinessDataScope::Hrm => self.hrm = enabled,
            BusinessDataScope::WorkflowData => self.workflow_data = enabled,
            BusinessDataScope::CubeData => self.cube_data = enabled,
        }
    }

    /// 已开启免询问访问的分类数量。
    pub fn enabled_count(&self) -> usize {
        usize::from(self.hrm) + usize::from(self.workflow_data) + usize::from(self.cube_data)
    }

    /// 是否至少开启了一项业务数据免询问访问。
    pub fn any_enabled(&self) -> bool {
        self.enabled_count() > 0
    }
}

/// 应用配置（仅非敏感数据）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// 配置格式版本，当前为 1。
    #[serde(default = "default_version")]
    pub version: u32,
    /// 已保存的环境列表。
    #[serde(default)]
    pub environments: Vec<Environment>,
    /// 最近使用的环境 id。
    #[serde(default)]
    pub last_active: Option<String>,
    /// 客户卡片列表（客户名称、系统信息、SVN/Git 地址、备注等非敏感信息）。
    #[serde(default)]
    pub customers: Vec<CustomerCard>,
    /// 全局会话保活配置。
    #[serde(default)]
    pub keepalive: KeepaliveConfig,
    /// 已导入的离线快照 zip 路径列表（非敏感路径，重启后自动重新挂载）。
    #[serde(default)]
    pub offline_snapshots: Vec<String>,
    /// 自定义更新清单地址（`latest.json` 或 GitHub Releases API；留空则使用构建时内置默认地址）。
    #[serde(default)]
    pub update_url: String,
    /// 验证码 AI 自动识别配置（仅非敏感地址与模型名；API Key 存系统钥匙串）。
    #[serde(default)]
    pub captcha_ai: CaptchaAiConfig,
    /// 是否允许 MCP 执行写入操作（新增/挂载/启停 Action、修改流程表单 JS；默认开启，可在界面随时切换为只读）。
    #[serde(default = "default_mcp_write_enabled")]
    pub mcp_write_enabled: bool,
    /// 是否允许 MCP 读取 E9 服务器二开/系统日志（`/log/...`、`/weaver/...`；默认关闭，可在设置中心手动开关）。
    #[serde(default)]
    pub mcp_log_read_enabled: bool,
    /// 业务数据 AI 免询问访问权限（默认全部关闭，需用户经 5 秒倒计时与免责声明确认后开启）。
    #[serde(default)]
    pub business_data: BusinessDataPermissions,
}

fn default_mcp_write_enabled() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            environments: Vec::new(),
            last_active: None,
            customers: Vec::new(),
            keepalive: KeepaliveConfig::default(),
            offline_snapshots: Vec::new(),
            update_url: String::new(),
            captcha_ai: CaptchaAiConfig::default(),
            mcp_write_enabled: default_mcp_write_enabled(),
            mcp_log_read_enabled: false,
            business_data: BusinessDataPermissions::default(),
        }
    }
}

/// 客户卡片（仅非敏感维护信息：客户名、系统说明、代码仓地址、备注）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CustomerCard {
    /// 卡片唯一 id（uuid v4）。
    pub id: String,
    /// 客户名称。
    pub name: String,
    /// 系统信息描述（如 E9/E10 版本、补丁号、数据库、JDK 等）。
    #[serde(default)]
    pub system_info: String,
    /// SVN 地址。
    #[serde(default)]
    pub svn_url: String,
    /// Git 地址（可选）。
    #[serde(default)]
    pub git_url: String,
    /// 备注（服务器说明、负责人、联系方式等）。
    #[serde(default)]
    pub notes: String,
}

/// OA 系统版本类型（兼容 E9 与 E10 双体系）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SystemKind {
    /// 泛微 E9（默认，兼容既有配置）。
    #[default]
    E9,
    /// 泛微 E10（WeApp / eteams 体系）。
    E10,
}

impl SystemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SystemKind::E9 => "E9",
            SystemKind::E10 => "E10",
        }
    }
}

/// 单个 OA 环境（连接信息 + 账号，均为非敏感字段）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Environment {
    /// 环境唯一 id（uuid v4）。
    pub id: String,
    /// 显示名。
    pub name: String,
    /// 系统版本（E9 / E10；缺省 E9）。
    #[serde(default)]
    pub system_kind: SystemKind,
    /// http(s)://host[:port]，无尾斜杠、无 userinfo/query/hash（校验语义同参考 config()）。
    pub base_url: String,
    /// 登录账号（非敏感）。
    pub login_id: String,
    /// 已信任的服务器证书 SHA-256 指纹（小写无冒号 hex 存储，展示时冒号分组）。
    #[serde(default)]
    pub trusted_fingerprint: Option<String>,
    /// 关联的客户卡片 id（可选；多个环境可归属同一客户）。
    #[serde(default)]
    pub customer_id: Option<String>,
}

fn default_version() -> u32 {
    CONFIG_VERSION
}

/// 配置文件路径：`{config_dir}/oa-info/config.json`。
///
/// 极端情况下系统配置目录不可得时回退到当前目录，保证不 panic。
pub fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("oa-info")
        .join("config.json")
}

/// 旧版配置文件路径（`{config_dir}/e9-info/config.json`），用于平滑迁移。
fn legacy_config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("e9-info")
        .join("config.json")
}

/// 读取配置：若新路径不存在但旧路径 `e9-info/config.json` 存在则自动迁移；
/// 均不存在 → 默认空配置；损坏 → 备份为 config.json.bak 并重建。
pub fn load() -> Result<AppConfig> {
    let path = config_path();
    let effective_path = if path.exists() {
        path.clone()
    } else {
        let legacy = legacy_config_path();
        if legacy.exists() {
            tracing::info!("检测到旧版 e9-info 配置文件，自动迁移至 oa-info");
            if let Some(dir) = path.parent() {
                let _ = fs::create_dir_all(dir);
            }
            if fs::copy(&legacy, &path).is_ok() {
                path.clone()
            } else {
                legacy
            }
        } else {
            return Ok(AppConfig::default());
        }
    };
    let text = fs::read_to_string(&effective_path)
        .map_err(|e| E9Error::Config(format!("无法读取配置文件：{e}")))?;
    match serde_json::from_str::<AppConfig>(&text) {
        Ok(cfg) => Ok(cfg),
        Err(_) => {
            // 损坏：尽力备份原文件（不记录文件内容），重建默认配置。
            let bak = path.with_extension("json.bak");
            if let Err(e) = fs::copy(&path, &bak) {
                tracing::warn!("配置文件损坏且备份失败（{e}），将直接重建默认配置");
            } else {
                tracing::warn!("配置文件损坏，已备份为 config.json.bak 并重建默认配置");
            }
            let cfg = AppConfig::default();
            save(&cfg)?;
            Ok(cfg)
        }
    }
}

/// 原子写配置：同目录临时文件 + rename 覆盖，避免写一半损坏。
pub fn save(cfg: &AppConfig) -> Result<()> {
    let path = config_path();
    let dir = path
        .parent()
        .ok_or_else(|| E9Error::Config("配置路径无效".to_string()))?;
    fs::create_dir_all(dir).map_err(|e| E9Error::Config(format!("无法创建配置目录：{e}")))?;
    let text = serde_json::to_string_pretty(cfg)
        .map_err(|e| E9Error::Config(format!("配置序列化失败：{e}")))?;
    let tmp = dir.join("config.json.tmp");
    let mut file = fs::File::create(&tmp)
        .map_err(|e| E9Error::Config(format!("无法创建配置临时文件：{e}")))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| E9Error::Config(format!("写入配置失败：{e}")))?;
    drop(file);
    // std::fs::rename 在 Windows 上以 MOVEFILE_REPLACE_EXISTING 覆盖既有文件，跨平台原子替换。
    fs::rename(&tmp, &path).map_err(|e| E9Error::Config(format!("替换配置文件失败：{e}")))?;
    Ok(())
}

/// 校验服务器地址（语义镜像参考 connection.ts config()）：
/// 仅 http/https；禁止 userinfo（用户名/密码）、query、hash；去尾斜杠。
///
/// 返回解析后的 Url 供 origin 比对等使用；注意 Url 规范化会把空 path 显示为 "/"，
/// 存储 `Environment.base_url` 时应使用去尾斜杠后的字符串。
pub fn validate_base_url(s: &str) -> Result<url::Url> {
    let trimmed = s.trim().trim_end_matches('/');
    let invalid = || {
        E9Error::Config(
            "服务器地址无效：仅支持 http(s)://主机[:端口]，且不能包含账号、查询参数或锚点。"
                .to_string(),
        )
    };
    let url = url::Url::parse(trimmed).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid());
    }
    Ok(url)
}

/// 本地缓存根目录：`{cache_dir}/oa-info/`（含 `git-cache` 与 `log-cache`）。
pub fn cache_root_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("oa-info")
}

/// 递归统计目录占用字节数（忽略不可读条目）。
fn dir_size_bytes(path: &std::path::Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            } else {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// 统计本地缓存目录（Git 裸仓缓存 + E9 日志缓存）总占用字节数。
pub fn compute_cache_usage_bytes() -> u64 {
    let root = cache_root_dir();
    dir_size_bytes(&root.join("git-cache"))
        .saturating_add(dir_size_bytes(&root.join("log-cache")))
}

/// 清理本地缓存目录（`git-cache` 与 `log-cache`），返回释放的字节数。
pub fn clear_local_cache() -> Result<u64> {
    let before = compute_cache_usage_bytes();
    let root = cache_root_dir();
    for sub in ["git-cache", "log-cache"] {
        let dir = root.join(sub);
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .map_err(|e| E9Error::Config(format!("清理缓存目录 {sub} 失败：{e}")))?;
        }
    }
    let after = compute_cache_usage_bytes();
    Ok(before.saturating_sub(after))
}

/// 格式化字节数为人类可读字符串（B / KB / MB / GB）。
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::format_bytes;

    #[test]
    fn format_bytes_covers_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }
}
