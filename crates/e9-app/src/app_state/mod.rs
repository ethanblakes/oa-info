//! RootView：全局状态 + GPUI↔core 统一桥接 + 登录状态机（tech-design §4.3/§5.11/§5.12）。
//!
//! 桥接模式（spike 钉死）：`cx.spawn` → `background_executor().spawn(同步 core)` →
//! `this.update` 回前台 → `cx.notify()`。每环境 busy 防重入（`busy_envs` 集合）；
//! 后台执行期间把 [`EnvSession`] 从 map 取出随 closure 移动，完成后放回，
//! 保证 core 的可变借用不跨线程共享。
//!
//! 安全：密码仅内存预填（从钥匙串读入 masked 输入框），不落盘、不写日志；
//! 登录成功后的密码/Cookie 持久化只经 [`SecretStore`]（钥匙串唯一通道）。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use e9_core::captcha_ai::{self, AI_KEYRING_ENV_ID};
use e9_core::config::{
    self, AppConfig, CaptchaAiConfig, CustomerCard, Environment, KeepaliveConfig, SystemKind,
    MAX_KEEPALIVE_INTERVAL_SECS, MIN_KEEPALIVE_INTERVAL_SECS,
};
use e9_core::query::{BusinessDataScope, Category, ParamKind, QueryItem, QueryOutcome};
use e9_core::secrets::{SecretKind, SecretStore};
use e9_core::session::{
    self, EnvSession, ReloginCoordinator, SilentReloginOutcome, StartupOutcome,
};
use e9_core::snapshot::{self, ExportOptions, OfflineSnapshot};
use e9_core::updater::{self, UpdateInfo};
use e9_core::{tls, Captcha, E9Error, LoginEngine, OaClient, SessionJar, TrustMode};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, RenderImage, SharedString, Window};

use crate::mcp::{
    short_conn_error, BusinessApprovalKind, ConnectionBackend, LiveConnection, McpRegistry,
    McpServerInfo, RepoAuthKind, SvnAuthSubmission, SvnAuthTicket,
};
use crate::query_state::{QueryBackEntry, QueryView, QueryWorkbenchState};
use crate::ui;
mod approvals;
mod customers_snapshot;
mod login_env;
mod query;

/// 界面模式：环境与登录 / 查询工作台 / 客户与代码仓 / 设置中心。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 环境列表与登录中心。
    Login,
    /// 主骨架（侧边栏 + 账号概览 + 只读查询工作台）。
    Main,
    /// 客户卡片与二开代码仓维护。
    Customers,
    /// 统一设置中心（AI 与 MCP 权限 / 连接与登录辅助 / 系统与更新）。
    Settings,
}

/// 设置中心左侧分类页签。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    /// AI 与 MCP 权限（MCP 地址、写入开关、业务数据权限）。
    McpAndSecurity,
    /// 连接与登录辅助（全局保活、验证码 AI 识图）。
    ConnectionAndLogin,
    /// 系统与更新（版本检测、本地存储安全）。
    AboutAndUpdate,
}

/// TLS 信任确认后要重试的原操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryOp {
    /// 重试启动检查（B+C 分流）。
    Startup,
    /// 重试登录准备（重新 prepare 取新验证码）。
    Prepare,
}

/// 模态对话框状态（自绘遮罩层实现，见 ui/dialogs.rs）。
pub enum DialogState {
    /// 首次信任（TOFU）：展示捕获的证书指纹。
    TlsTrust {
        /// 目标环境 id。
        env_id: String,
        /// 新指纹（小写无冒号 hex，存储格式）。
        hex: String,
        /// 冒号分组展示格式。
        display: String,
        /// 确认后重试的操作。
        retry: RetryOp,
    },
    /// 已固定指纹发生变更：新旧对比 + 红色警告，显式确认才更新。
    FingerprintChanged {
        /// 目标环境 id。
        env_id: String,
        /// 旧指纹展示格式。
        old_display: String,
        /// 新指纹（存储格式）。
        new_hex: String,
        /// 新指纹展示格式。
        new_display: String,
        /// 确认后重试的操作。
        retry: RetryOp,
    },
    /// HTTP 明文传输警告：确认后才 ack + 提交。
    Plaintext,
    /// 能力边界拒绝 / 账号状态类提示：中文原因 + 引导 OA 原页面。
    Reject {
        /// 可展示的中文原因。
        message: String,
    },
    /// 删除环境确认（明示将清除保存的密码与会话）。
    DeleteEnv {
        /// 待删除环境 id。
        env_id: String,
        /// 环境显示名。
        name: String,
    },
}

/// 登录表单状态（输入 Entity + 验证码图 + 错误/提示/护栏计数）。
pub struct LoginFormState {
    /// 账号输入。
    pub account: Entity<InputState>,
    /// 密码输入（掩码）。
    pub password: Entity<InputState>,
    /// 验证码输入。
    pub code: Entity<InputState>,
    /// 验证码图片（BGRA，gpui RenderImage）。
    pub captcha: Option<Arc<RenderImage>>,
    /// 当前 prepare 是否带验证码。
    pub has_captcha: bool,
    /// 已完成 prepare 的账号；None = 未 prepare（setting 已消费或从未获取）。
    pub prepared_for: Option<String>,
    /// HTTP + openRSA=0 明文警告横幅。
    pub plaintext_warning: bool,
    /// 用户已确认明文警告（与引擎 ack_plaintext 同步）。
    pub plaintext_acked: bool,
    /// 错误文案（Alert error）。
    pub error: Option<SharedString>,
    /// 一般提示文案（Alert info）。
    pub notice: Option<SharedString>,
    /// 本地失败计数（5 次触发冷却）。
    pub failures: u32,
    /// 剩余冷却秒数（每秒 tick 刷新）。
    pub cooldown_secs: Option<u64>,
    /// 在途操作状态文案（「正在验证会话…」等）。
    pub status: Option<SharedString>,
    /// 待写入账号输入框的值（render 时消费；set_value 需要 Window）。
    pub pending_account: Option<String>,
    /// 待写入密码输入框的值（仅内存预填，来自钥匙串）。
    pub pending_password: Option<String>,
    /// 待写入验证码输入框的值（来自 AI 自动识图填充，绝不自动提交）。
    pub pending_code: Option<String>,
    /// 待清空验证码输入框（换图/换环境时置位）。
    pub clear_code: bool,
}

impl LoginFormState {
    /// 创建三个输入 Entity（占位文案简体中文）。
    fn new(window: &mut Window, cx: &mut Context<RootView>) -> Self {
        let account = cx.new(|cx| InputState::new(window, cx).placeholder("账号"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("密码"));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("验证码"));
        Self {
            account,
            password,
            code,
            captcha: None,
            has_captcha: false,
            prepared_for: None,
            plaintext_warning: false,
            plaintext_acked: false,
            error: None,
            notice: None,
            failures: 0,
            cooldown_secs: None,
            status: None,
            pending_account: None,
            pending_password: None,
            pending_code: None,
            clear_code: false,
        }
    }

    /// 清空会话相关状态（切换环境/登出/会话失效时调用；输入框内容单独管理）。
    fn reset_session_state(&mut self) {
        self.captcha = None;
        self.has_captcha = false;
        self.prepared_for = None;
        self.plaintext_warning = false;
        self.plaintext_acked = false;
        self.error = None;
        self.notice = None;
        self.failures = 0;
        self.cooldown_secs = None;
        self.status = None;
        self.pending_code = None;
        self.clear_code = true;
    }
}

/// 环境新增/编辑对话框状态。
pub struct EnvEditorState {
    /// Some = 编辑既有环境；None = 新增。
    pub editing_id: Option<String>,
    /// 系统版本类型（E9 / E10）。
    pub system_kind: SystemKind,
    /// 关联的客户卡片 id（可选）。
    pub customer_id: Option<String>,
    /// 名称输入。
    pub name: Entity<InputState>,
    /// 服务器地址输入。
    pub base_url: Entity<InputState>,
    /// 账号输入。
    pub login_id: Entity<InputState>,
    /// 校验错误文案。
    pub error: Option<SharedString>,
}

/// 全局会话保活配置弹窗状态。
pub struct KeepaliveEditorState {
    pub enabled: bool,
    pub minutes: Entity<InputState>,
    pub error: Option<SharedString>,
}

/// 客户卡片编辑对话框状态。
pub struct CustomerEditorState {
    pub editing_id: Option<String>,
    pub name: Entity<InputState>,
    pub system_info: Entity<InputState>,
    pub svn_url: Entity<InputState>,
    pub git_url: Entity<InputState>,
    pub notes: Entity<InputState>,
    pub error: Option<SharedString>,
}

/// 离线快照导出弹窗状态。
pub struct SnapshotExportState {
    pub env_id: String,
    pub env_name: String,
    pub include_base_catalog: bool,
    pub include_ecode: bool,
    pub all_workflows: bool,
    pub include_form_js: bool,
    /// 请求节流间隔（毫秒，默认 300ms）。
    pub throttle_ms: u64,
    pub workflow_ids: Entity<InputState>,
    pub exporting: bool,
    pub cancel: Arc<AtomicBool>,
    pub progress_text: Option<SharedString>,
    pub progress_done: usize,
    pub progress_total: usize,
    pub started_at: Option<std::time::Instant>,
    pub done_notice: Option<SharedString>,
    pub error: Option<SharedString>,
}

/// 应用内检查更新弹窗状态。
pub struct UpdateDialogState {
    pub checking: bool,
    pub downloading: bool,
    pub status: Option<SharedString>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub started_at: Option<std::time::Instant>,
    pub error: Option<SharedString>,
}

/// 验证码 AI 识图配置弹窗状态。
pub struct CaptchaAiEditorState {
    pub enabled: bool,
    pub base_url: Entity<InputState>,
    pub api_key: Entity<InputState>,
    pub model: Entity<InputState>,
    pub error: Option<SharedString>,
}

/// 开启业务数据免询问权限的 5 秒倒计时 + 免责声明确认弹窗状态。
pub struct BusinessDataConsentState {
    pub scope: BusinessDataScope,
    /// 剩余倒计时秒数（5 → 0；仅 0 时允许点击确认开启）。
    pub countdown_secs: u8,
    /// 若来自 AI 通过 MCP 发起的开启申请，保存对应审批票据 ID；手动开启则为 None。
    pub approval_ticket_id: Option<u64>,
    /// AI 申请开启时填写的用途说明（手动开启为 None）。
    pub ai_reason: Option<String>,
}

/// AI 单次业务数据调用审批弹窗状态（未开启免询问时每次调用均弹出）。
pub struct BusinessDataCallPromptState {
    pub ticket_id: u64,
    pub scope: BusinessDataScope,
    pub tool_name: String,
    pub env_name: String,
    pub summary: String,
    pub params_preview: String,
}

/// SVN / Git HTTP(S) 账号密码验证弹窗状态（远程读取客户代码仓认证失败时自动弹出）。
pub struct SvnAuthPromptState {
    pub ticket_id: u64,
    pub kind: RepoAuthKind,
    pub customer_name: String,
    pub svn_url: String,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub save: bool,
    pub error: Option<SharedString>,
}

/// 应用根视图：持有配置/钥匙串/各环境会话与全部 UI 状态。
pub struct RootView {
    /// 非敏感配置（config.json）。
    pub config: AppConfig,
    /// 钥匙串（后台线程共享，方法均 &self）。
    pub secrets: Arc<SecretStore>,
    /// 每环境独立会话（独立引擎/jar，会话隔离）。
    pub sessions: HashMap<String, EnvSession>,
    /// 已登录账号快照（在途请求期间 session 可能暂时移出 sessions，用此快照防止 UI 闪烁或误报「会话不可用」）。
    pub cached_accounts: HashMap<String, e9_core::Account>,
    /// 当前环境 id。
    pub active_env: Option<String>,
    /// 界面模式。
    pub mode: Mode,
    /// 登录表单状态。
    pub login_form: LoginFormState,
    /// 查询工作台状态（tech-design §5.7）。
    pub query: QueryWorkbenchState,
    /// 当前模态对话框。
    pub dialog: Option<DialogState>,
    /// 钥匙串降级横幅（is_persistent()=false 时常驻）。
    pub keyring_banner: bool,
    /// 环境编辑器（Some 时渲染编辑遮罩）。
    pub env_editor: Option<EnvEditorState>,
    /// 在途操作的环境 id 集合（busy 防重入；含 "__config__" 伪环境）。
    pub busy_envs: HashSet<String>,
    /// 冷却 ticker 代数（递增使旧 ticker 失效）。
    cooldown_gen: u64,
    /// 全局保活循环代数（修改配置后递增使旧循环退出）。
    keepalive_gen: u64,
    /// 全局保活设置弹窗（Some 时渲染设置遮罩）。
    pub keepalive_editor: Option<KeepaliveEditorState>,
    /// 配置加载失败提示（损坏重建等）。
    pub config_notice: Option<SharedString>,
    /// MCP 连接注册表（与后台 HTTP 服务共享）。
    pub mcp_registry: McpRegistry,
    /// 跨线程共享的静默重登协调器（与 MCP 服务共享单飞锁与熔断状态）。
    pub relogin: Arc<ReloginCoordinator>,
    /// MCP 服务监听信息。
    pub mcp_info: McpServerInfo,
    /// 顶部 MCP 复制成功提示文案。
    pub mcp_toast: Option<SharedString>,
    /// E10 环境的登录准备上下文（RSA 公钥 / 皮肤 ID / 验证码 token）。
    pub e10_prepared: HashMap<String, e9_core::e10::E10Prepared>,
    /// 客户卡片编辑器（Some 时渲染编辑遮罩）。
    pub customer_editor: Option<CustomerEditorState>,
    /// 客户卡片操作提示文案。
    pub customer_toast: Option<SharedString>,
    /// 已挂载的只读离线快照（env_id = `offline:<snapshot_id>`）。
    pub offline_snapshots: HashMap<String, Arc<OfflineSnapshot>>,
    /// 离线快照导出配置弹窗（Some 时渲染遮罩）。
    pub snapshot_export: Option<SnapshotExportState>,
    /// 已检测到的远程版本信息（启动静默检查或手动检查写入）。
    pub available_update: Option<UpdateInfo>,
    /// 检查更新弹窗状态（Some 时渲染遮罩）。
    pub update_dialog: Option<UpdateDialogState>,
    /// 验证码 AI 识图配置弹窗（Some 时渲染遮罩）。
    pub captcha_ai_editor: Option<CaptchaAiEditorState>,
    /// 验证码 AI 识别代数（防旧图回调覆盖新验证码）。
    captcha_ai_gen: u64,
    /// 本次运行中已尝试过验证码 AI 自动登录且失败的环境 ID（严格只尝试一次，防循环重试锁号）。
    captcha_auto_failed_envs: HashSet<String>,
    /// 业务数据权限管理弹窗是否打开。
    pub business_data_manager_open: bool,
    /// 设置中心当前选中的左侧分类。
    pub settings_tab: SettingsTab,
    /// 开启业务数据免询问权限的 5 秒倒计时与免责声明确认弹窗。
    pub business_data_consent: Option<BusinessDataConsentState>,
    /// 倒计时 ticker 代数（关闭或重新打开时递增以终止旧循环）。
    business_data_consent_gen: u64,
    /// AI 单次业务数据调用审批弹窗（未开启免询问时每次调用弹出）。
    pub business_data_call_prompt: Option<BusinessDataCallPromptState>,
    /// 待在 render 阶段初始化输入框的 SVN 认证票据。
    pub pending_svn_auth_ticket: Option<SvnAuthTicket>,
    /// SVN 账号密码验证弹窗状态。
    pub svn_auth_prompt: Option<SvnAuthPromptState>,
    /// 本地缓存目录占用字节数（Git 裸仓 + 日志缓存）。
    pub cache_usage_bytes: u64,
    /// 缓存清理结果提示文案。
    pub cache_toast: Option<SharedString>,
}

impl RootView {
    /// 构建根视图：加载配置 + 钥匙串探测 + 触发 last_active 的启动检查（B+C）。
    pub fn new(
        window: &mut Window,
        mcp_registry: McpRegistry,
        mcp_info: McpServerInfo,
        cx: &mut Context<Self>,
    ) -> Self {
        let (config, config_notice) = match config::load() {
            Ok(cfg) => (cfg, None),
            Err(e) => (
                AppConfig::default(),
                Some(SharedString::from(e.to_string())),
            ),
        };
        let secrets = Arc::new(SecretStore::probe());
        let keyring_banner = !secrets.is_persistent();
        let active = config
            .last_active
            .clone()
            .filter(|id| config.environments.iter().any(|e| &e.id == id))
            .or_else(|| config.environments.first().map(|e| e.id.clone()));
        let login_form = LoginFormState::new(window, cx);
        let relogin = mcp_registry.relogin_coordinator();
        mcp_registry.set_secrets(Arc::clone(&secrets));
        mcp_registry.set_write_enabled(config.mcp_write_enabled);
        mcp_registry.set_log_read_enabled(config.mcp_log_read_enabled);
        mcp_registry.set_business_data_permissions(config.business_data);
        mcp_registry.set_customers(config.customers.clone());
        mcp_registry.set_environments(config.environments.clone());
        let mut this = Self {
            config,
            secrets,
            sessions: HashMap::new(),
            cached_accounts: HashMap::new(),
            active_env: active,
            mode: Mode::Login,
            login_form,
            query: QueryWorkbenchState::new(),
            dialog: None,
            keyring_banner,
            env_editor: None,
            busy_envs: HashSet::new(),
            cooldown_gen: 0,
            keepalive_gen: 0,
            keepalive_editor: None,
            config_notice,
            mcp_registry,
            relogin,
            mcp_info,
            mcp_toast: None,
            e10_prepared: HashMap::new(),
            customer_editor: None,
            customer_toast: None,
            offline_snapshots: HashMap::new(),
            snapshot_export: None,
            available_update: None,
            update_dialog: None,
            captcha_ai_editor: None,
            captcha_ai_gen: 0,
            captcha_auto_failed_envs: HashSet::new(),
            business_data_manager_open: false,
            settings_tab: SettingsTab::McpAndSecurity,
            business_data_consent: None,
            business_data_consent_gen: 0,
            business_data_call_prompt: None,
            pending_svn_auth_ticket: None,
            svn_auth_prompt: None,
            cache_usage_bytes: 0,
            cache_toast: None,
        };
        this.refresh_cache_usage(cx);
        // 启动时自动重新挂载已保存的离线快照 .zip
        let saved_paths = this.config.offline_snapshots.clone();
        for path_str in saved_paths {
            let p = std::path::PathBuf::from(&path_str);
            if let Ok(snap) = OfflineSnapshot::load(&p) {
                let arc = Arc::new(snap);
                let id = arc.env_id.clone();
                this.mcp_registry
                    .upsert(LiveConnection::from_offline(Arc::clone(&arc)));
                this.offline_snapshots.insert(id, arc);
            }
        }
        if let Some(env) = this
            .active_env
            .clone()
            .and_then(|id| this.env_by_id(&id).cloned())
        {
            this.start_startup(env, cx);
        }
        // 启动时同步在后台静默检测其余所有环境的已保存 Cookie 会话，
        // 仍有效的自动恢复为「已登录」并立即注册到 MCP 服务。
        this.probe_other_saved_sessions(cx);
        // 按全局配置启动后台定时保活循环。
        this.start_keepalive_loop(cx);
        // 若存在有效更新源（构建内置或用户配置），启动时静默检查一次新版本。
        this.check_update_silently(cx);
        // 启动 MCP 业务数据审批队列轮询，确保 AI 访问受保护业务数据时及时弹出桌面端确认框。
        this.start_business_data_approval_poller(cx);
        this
    }

    /// 后台静默探测非当前活动环境的已保存 Cookie 会话（不弹对话框、不抢焦点）。
    fn probe_other_saved_sessions(&mut self, cx: &mut Context<Self>) {
        let active_id = self.active_env.clone();
        let others: Vec<Environment> = self
            .config
            .environments
            .iter()
            .filter(|e| active_id.as_deref() != Some(e.id.as_str()))
            .cloned()
            .collect();
        let captcha_ai_cfg = self.config.captcha_ai.clone();
        for env in others {
            let env_id = env.id.clone();
            let env_name = env.name.clone();
            if self.busy_envs.contains(&env_id) {
                continue;
            }
            self.busy_envs.insert(env_id.clone());
            let secrets = Arc::clone(&self.secrets);
            let ai_cfg = captcha_ai_cfg.clone();
            let allow_captcha_auto = !self.captcha_auto_failed_envs.contains(&env_id);
            cx.spawn(async move |this, cx| {
                let (probed, captcha_fail_reason): (Option<EnvSession>, Option<String>) = cx
                    .background_executor()
                    .spawn(async move {
                        if env.system_kind == SystemKind::E10 {
                            let Some(cookie_json) = secrets
                                .get(&env.id, SecretKind::Cookies)
                                .ok()
                                .flatten()
                            else {
                                return (None, None);
                            };
                            let Ok(jar) = SessionJar::import_json(&cookie_json) else {
                                return (None, None);
                            };
                            let trust = env
                                .trusted_fingerprint
                                .as_deref()
                                .and_then(parse_fingerprint)
                                .map(TrustMode::Pinned)
                                .unwrap_or(TrustMode::Strict);
                            let Ok(client) = OaClient::new(&env, jar, trust) else {
                                return (None, None);
                            };
                            if e9_core::e10::verify_session(&client).is_err() {
                                return (None, None);
                            }
                            (
                                Some(EnvSession {
                                    env_id: env.id.clone(),
                                    engine: LoginEngine::new(client),
                                    account: Some(e9_core::Account {
                                        userid: String::new(),
                                        username: env.login_id.clone(),
                                        deptname: "E10".to_string(),
                                    }),
                                    busy: false,
                                }),
                                None,
                            )
                        } else {
                            let ai_key = if allow_captcha_auto && ai_cfg.enabled {
                                secrets
                                    .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
                                    .ok()
                                    .flatten()
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            };
                            let ai_opt = if allow_captcha_auto
                                && ai_cfg.enabled
                                && !ai_key.trim().is_empty()
                            {
                                Some((&ai_cfg, ai_key.as_str()))
                            } else {
                                None
                            };
                            let (sess, outcome) =
                                session::startup_check_with_captcha_ai(&env, &secrets, ai_opt);
                            match outcome {
                                StartupOutcome::SessionValid(_)
                                | StartupOutcome::AutoLoginOk(_) => (sess, None),
                                StartupOutcome::AutoLoginCaptchaFailed { reason } => {
                                    (None, Some(reason))
                                }
                                _ => (None, None),
                            }
                        }
                    })
                    .await;
                let _ = this.update(cx, |view, cx| {
                    view.busy_envs.remove(&env_id);
                    if let Some(valid_session) = probed {
                        view.captcha_auto_failed_envs.remove(&env_id);
                        // 仅在该环境尚未被用户手动操作登录时写入
                        if !view.is_env_connected(&env_id) {
                            let is_e10 = view
                                .env_by_id(&env_id)
                                .is_some_and(|e| e.system_kind == SystemKind::E10);
                            view.sessions.insert(env_id.clone(), valid_session);
                            view.sync_mcp_env(&env_id);
                            if is_e10 {
                                view.refresh_e10_tenants(env_id.clone(), cx);
                            }
                        }
                    } else if let Some(reason) = captcha_fail_reason {
                        view.captcha_auto_failed_envs.insert(env_id.clone());
                        crate::tray::notify(
                            "OA 自动登录失败",
                            &format!("「{env_name}」{reason}"),
                        );
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// 获取指定环境当前有效的账号（优先读 live session，后台请求在途时回退 cached_accounts；离线快照返回快照摘要）。
    pub fn account_for_env(&self, env_id: &str) -> Option<e9_core::Account> {
        if let Some(snap) = self.offline_snapshots.get(env_id) {
            return Some(e9_core::Account {
                userid: String::new(),
                username: format!("离线快照 · {}", snap.manifest.exported_at_display),
                deptname: snap
                    .manifest
                    .tenant_name
                    .clone()
                    .unwrap_or_else(|| "只读离线包".to_string()),
            });
        }
        self.sessions
            .get(env_id)
            .and_then(|s| s.account.clone())
            .or_else(|| self.cached_accounts.get(env_id).cloned())
    }

    /// 同步单个环境的登录状态到 MCP 注册表与本地账号快照。
    pub fn sync_mcp_env(&mut self, env_id: &str) {
        if let Some(snap) = self.offline_snapshots.get(env_id) {
            self.mcp_registry
                .upsert(LiveConnection::from_offline(Arc::clone(snap)));
            return;
        }
        let Some(env) = self.env_by_id(env_id).cloned() else {
            self.cached_accounts.remove(env_id);
            self.mcp_registry.remove(env_id);
            return;
        };
        if let Some(session) = self.sessions.get(env_id) {
            if let Some(account) = session.account.as_ref() {
                self.relogin.clear_blocked(env_id);
                self.cached_accounts
                    .insert(env_id.to_string(), account.clone());
                self.mcp_registry.upsert(LiveConnection {
                    env_id: env.id.clone(),
                    name: env.name.clone(),
                    system_kind: env.system_kind.as_str().to_string(),
                    base_url: env.base_url.clone(),
                    username: account.username.clone(),
                    deptname: account.deptname.clone(),
                    customer_id: env.customer_id.clone(),
                    backend: ConnectionBackend::Live(session.engine.client.clone()),
                });
                return;
            }
        }
        self.cached_accounts.remove(env_id);
        self.mcp_registry.remove(env_id);
    }

    /// 获取指定环境当前的「连接异常」原因（None 表示正常）。
    pub fn env_degraded_reason(&self, env_id: &str) -> Option<String> {
        if !self.is_env_connected(env_id) {
            return None;
        }
        self.mcp_registry.degraded_reason(env_id)
    }

    /// 指定已登录环境当前是否处于「连接异常」状态（服务器重启超时/断网/5xx）。
    pub fn is_env_degraded(&self, env_id: &str) -> bool {
        self.env_degraded_reason(env_id).is_some()
    }

    /// 读取指定 E10 环境已缓存的可切换租户列表。
    pub fn e10_tenants_for_env(&self, env_id: &str) -> Vec<e9_core::e10::E10Tenant> {
        self.mcp_registry.get_e10_tenants(env_id)
    }

    /// 后台静默拉取指定 E10 环境的可切换租户列表并同步至 UI 与 MCP。
    pub fn refresh_e10_tenants(&mut self, env_id: String, cx: &mut Context<Self>) {
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            return;
        };
        let env_id_for_done = env_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { e9_core::e10::list_tenants(&client) })
                .await;
            if let Ok(tenants) = res {
                let _ = this.update(cx, |view, cx| {
                    view.mcp_registry.set_e10_tenants(&env_id_for_done, tenants);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 切换指定 E10 环境的当前租户（免密换票，自动持久化新 Cookie 并刷新工作台与 MCP）。
    pub fn on_switch_e10_tenant(
        &mut self,
        env_id: String,
        employee_id: String,
        tenant_key: String,
        tenant_name: String,
        cx: &mut Context<Self>,
    ) {
        if self.busy_envs.contains(&env_id) {
            return;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            return;
        };
        self.busy_envs.insert(env_id.clone());
        self.query.status_text = Some(format!("正在切换到租户「{tenant_name}」…").into());
        self.query.error = None;
        self.login_form.error = None;
        cx.notify();

        let secrets = Arc::clone(&self.secrets);
        let relogin = Arc::clone(&self.relogin);
        let env_id_for_done = env_id.clone();
        let tenant_name_done = tenant_name.clone();
        cx.spawn(async move |this, cx| {
            let (res, relogged_account) = cx
                .background_executor()
                .spawn(async move {
                    let (out, acc) = session::execute_with_auto_relogin(
                        &env,
                        &client,
                        &secrets,
                        &relogin,
                        |c| e9_core::e10::switch_tenant(c, &employee_id, &tenant_key),
                    );
                    if out.is_ok() {
                        let json = client.jar.export_json();
                        if let Err(e) = secrets.set(&env.id, SecretKind::Cookies, &json) {
                            tracing::warn!(error = %e, "切租户后持久化 Cookie 失败");
                        }
                    }
                    (out, acc)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.busy_envs.remove(&env_id_for_done);
                if let Some(acc) = relogged_account {
                    if let Some(session) = view.sessions.get_mut(&env_id_for_done) {
                        session.account = Some(acc);
                    }
                    view.sync_mcp_env(&env_id_for_done);
                }
                match res {
                    Ok(tenants) => {
                        view.mcp_registry.clear_degraded(&env_id_for_done);
                        view.mcp_registry
                            .set_e10_tenants(&env_id_for_done, tenants);
                        if view.active_env.as_deref() == Some(env_id_for_done.as_str()) {
                            view.query.reset_result();
                            view.query.status_text = Some(
                                format!("已切换到租户「{tenant_name_done}」✓").into(),
                            );
                        }
                    }
                    Err(E9Error::SessionExpired) => {
                        view.query.status_text = None;
                        view.start_session_expired(env_id_for_done, cx);
                    }
                    Err(e) => {
                        if session::is_transient_error(&e) {
                            view.mcp_registry
                                .mark_degraded(&env_id_for_done, short_conn_error(&e));
                        }
                        view.query.status_text = None;
                        let msg: SharedString = format!("切换租户失败：{e}").into();
                        view.query.error = Some(msg.clone());
                        view.login_form.error = Some(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 指定环境当前是否已登录有效（含已挂载的离线快照，兼容在途异步请求期间）。
    pub fn is_env_connected(&self, env_id: &str) -> bool {
        self.offline_snapshots.contains_key(env_id)
            || self
                .sessions
                .get(env_id)
                .is_some_and(|s| s.account.is_some())
            || self.cached_accounts.contains_key(env_id)
    }

    /// 指定环境是否为只读离线快照。
    pub fn is_offline_snapshot(&self, env_id: &str) -> bool {
        self.offline_snapshots.contains_key(env_id)
    }

    /// 当前已登录的有效环境数量（含已挂载的离线快照）。
    pub fn connected_env_count(&self) -> usize {
        let mut ids: HashSet<&str> = self
            .sessions
            .iter()
            .filter_map(|(id, s)| s.account.as_ref().map(|_| id.as_str()))
            .collect();
        for id in self.cached_accounts.keys() {
            ids.insert(id.as_str());
        }
        for id in self.offline_snapshots.keys() {
            ids.insert(id.as_str());
        }
        ids.len()
    }

    /// 复制 MCP 地址到剪贴板并给出简短提示。
    pub fn on_copy_mcp_url(&mut self, cx: &mut Context<Self>) {
        if self.mcp_info.url.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            self.mcp_info.url.clone(),
        ));
        self.mcp_toast = Some("MCP 地址已复制到剪贴板".into());
        cx.notify();
    }

    /// 切换 MCP 写入权限（允许/禁止 Agent 注册挂载启停 Action 与修改流程布局 JS）。
    pub fn on_toggle_mcp_write(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.mcp_write_enabled;
        self.config.mcp_write_enabled = next;
        self.mcp_registry.set_write_enabled(next);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 切换 MCP 读取 E9 二开/系统日志权限（默认关闭）。
    pub fn on_toggle_mcp_log_read(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.mcp_log_read_enabled;
        self.config.mcp_log_read_enabled = next;
        self.mcp_registry.set_log_read_enabled(next);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 打开「设置中心」一级视图（可指定初始分类）。
    pub fn on_open_settings(&mut self, tab: Option<SettingsTab>, cx: &mut Context<Self>) {
        if let Some(t) = tab {
            self.settings_tab = t;
        }
        self.mode = Mode::Settings;
        cx.notify();
    }

    /// 切换设置中心左侧分类。
    pub fn on_select_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        cx.notify();
    }

}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending_input(window, cx);
        self.query.sync_pending_inputs(window, cx);
        self.sync_pending_svn_auth(window, cx);
        let header = ui::app_shell::render_header(self, cx);
        let footer = ui::app_shell::render_footer(self, cx);
        let base = match self.mode {
            Mode::Login => ui::login_view::render(self, cx),
            Mode::Main => ui::main_view::render(self, cx),
            Mode::Customers => ui::customer_view::render(self, cx),
            Mode::Settings => ui::settings_view::render(self, cx),
        };
        let dialog = ui::dialogs::render(self, cx);
        let editor = ui::env_view::render_editor(self, cx);
        let customer_editor = ui::customer_view::render_editor(self, cx);
        let keepalive_editor = ui::keepalive_dialog::render(self, cx);
        let snapshot_export = ui::snapshot_dialog::render(self, cx);
        let update_dialog = ui::update_dialog::render(self, cx);
        let captcha_ai_editor = ui::captcha_ai_dialog::render(self, cx);
        let business_data_manager = ui::business_data_dialog::render_manager(self, cx);
        let business_data_consent = ui::business_data_dialog::render_consent(self, cx);
        let business_data_call_prompt = ui::business_data_dialog::render_call_prompt(self, cx);
        let svn_auth_dialog = ui::svn_auth_dialog::render(self, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(gpui_kit::rgb(ui::theme::CANVAS_BG))
            .text_color(gpui_kit::rgb(ui::theme::TEXT_PRIMARY))
            .child(header)
            .child(div().flex_1().min_h(gpui_kit::px(0.)).w_full().child(base))
            .child(footer)
            .children(dialog)
            .children(editor)
            .children(customer_editor)
            .children(keepalive_editor)
            .children(snapshot_export)
            .children(update_dialog)
            .children(captcha_ai_editor)
            .children(business_data_manager)
            .children(business_data_consent)
            .children(business_data_call_prompt)
            .children(svn_auth_dialog)
    }
}

/// 验证码字节 → gpui RenderImage（RGBA→BGRA，spike 钉死的像素格式）。
fn decode_captcha(captcha: &Captcha) -> Result<Arc<RenderImage>, String> {
    decode_png_bgra(&captcha.bytes).map_err(|e| format!("验证码{e}"))
}

/// 任意图片字节 → gpui RenderImage（RGBA→BGRA）。
fn decode_png_bgra(bytes: &[u8]) -> Result<Arc<RenderImage>, String> {
    let decoded = image::load_from_memory(bytes).map_err(|e| format!("图片解码失败：{e}"))?;
    let mut buf = decoded.to_rgba8();
    for pixel in buf.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // RGBA -> BGRA（gpui RenderImage 要求）
    }
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

/// 解析全局保活分钟数输入（支持正整数或小数，范围 0.5 ~ 60 分钟 → 30 ~ 3600 秒）。
fn parse_keepalive_minutes(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入保活间隔（分钟）。".to_string());
    }
    let minutes: f64 = trimmed
        .parse()
        .map_err(|_| "保活间隔格式无效，请输入数字（例如 2）。".to_string())?;
    if !minutes.is_finite() || minutes <= 0.0 {
        return Err("保活间隔必须大于 0。".to_string());
    }
    let secs = (minutes * 60.0).round() as u64;
    if !(MIN_KEEPALIVE_INTERVAL_SECS..=MAX_KEEPALIVE_INTERVAL_SECS).contains(&secs) {
        return Err("保活间隔需在 0.5 ~ 60 分钟（30 ~ 3600 秒）之间。".to_string());
    }
    Ok(secs)
}

/// 将保活秒数格式化为输入框默认分钟文本（整数分钟去尾零，非整分钟保留一位小数）。
fn format_keepalive_minutes_input(secs: u64) -> String {
    if secs % 60 == 0 {
        (secs / 60).to_string()
    } else {
        format!("{:.1}", secs as f64 / 60.0)
    }
}

/// 将全局保活配置格式化为紧凑状态标签。
fn format_keepalive_badge(cfg: &KeepaliveConfig) -> String {
    if !cfg.enabled {
        return "保活已关".to_string();
    }
    let secs = cfg.clamped_interval_secs();
    if secs % 60 == 0 {
        format!("保活 {}m", secs / 60)
    } else {
        format!("保活 {secs}s")
    }
}

/// Duration → 向上取整秒数。
fn ceil_secs(duration: Duration) -> u64 {
    duration.as_secs() + u64::from(duration.subsec_nanos() > 0)
}

/// 64 位 hex → 冒号分组展示（无效格式原样返回）。
fn hex_display(hex: &str) -> String {
    match parse_fingerprint(hex) {
        Some(fp) => tls::format_fingerprint(&fp),
        None => hex.to_string(),
    }
}

/// 解析小写无冒号 hex 指纹（宽容大小写；无效 → None）。
fn parse_fingerprint(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut fp = [0u8; 32];
    for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
        let byte = std::str::from_utf8(chunk).ok()?;
        fp[i] = u8::from_str_radix(byte, 16).ok()?;
    }
    Some(fp)
}

/// 按环境配置构建全新会话（prepare 时会话缺失的兜底路径）。
fn build_session(env: &Environment) -> e9_core::Result<EnvSession> {
    let trust = match env
        .trusted_fingerprint
        .as_deref()
        .and_then(parse_fingerprint)
    {
        Some(fp) => TrustMode::Pinned(fp),
        None => TrustMode::Strict,
    };
    let client = OaClient::new(env, SessionJar::new(), trust)?;
    Ok(EnvSession {
        env_id: env.id.clone(),
        engine: LoginEngine::new(client),
        account: None,
        busy: false,
    })
}

// TASK-04 单测（仅测试编译，release 零影响）：纯逻辑 helper 覆盖。
#[cfg(test)]
#[path = "../app_state_tests.rs"]
mod app_state_tests;
