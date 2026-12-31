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
        };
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

    /// 打开「业务数据 AI 访问权限」设置（直接进入设置中心 → AI 与 MCP 权限）。
    pub fn open_business_data_manager(&mut self, cx: &mut Context<Self>) {
        self.settings_tab = SettingsTab::McpAndSecurity;
        self.mode = Mode::Settings;
        cx.notify();
    }

    /// 关闭「业务数据 AI 访问权限」管理弹窗。
    pub fn close_business_data_manager(&mut self, cx: &mut Context<Self>) {
        self.business_data_manager_open = false;
        cx.notify();
    }

    /// 立即关闭某项业务数据免询问权限（关闭无需倒计时，立即生效）。
    pub fn on_disable_business_data_scope(
        &mut self,
        scope: BusinessDataScope,
        cx: &mut Context<Self>,
    ) {
        self.config.business_data.set(scope, false);
        self.mcp_registry
            .set_business_data_permissions(self.config.business_data);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 一键关闭全部业务数据免询问权限。
    pub fn on_disable_all_business_data(&mut self, cx: &mut Context<Self>) {
        self.config.business_data = Default::default();
        self.mcp_registry
            .set_business_data_permissions(self.config.business_data);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 打开「开启业务数据免询问权限」醒目警告 + 5 秒倒计时 + 免责声明确认弹窗。
    pub fn open_business_data_consent(
        &mut self,
        scope: BusinessDataScope,
        approval_ticket_id: Option<u64>,
        ai_reason: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.business_data_consent_gen += 1;
        let gen = self.business_data_consent_gen;
        self.business_data_consent = Some(BusinessDataConsentState {
            scope,
            countdown_secs: 5,
            approval_ticket_id,
            ai_reason,
        });
        cx.notify();

        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = this
                .update(cx, |view, cx| {
                    if view.business_data_consent_gen != gen {
                        return false;
                    }
                    let Some(state) = view.business_data_consent.as_mut() else {
                        return false;
                    };
                    if state.countdown_secs > 0 {
                        state.countdown_secs -= 1;
                        cx.notify();
                    }
                    state.countdown_secs > 0
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    /// 取消开启业务数据免询问权限。
    pub fn on_business_data_consent_cancel(&mut self, cx: &mut Context<Self>) {
        self.business_data_consent_gen += 1;
        if let Some(state) = self.business_data_consent.take() {
            if let Some(ticket_id) = state.approval_ticket_id {
                self.mcp_registry.resolve_pending_approval(ticket_id, false);
            }
        }
        cx.notify();
    }

    /// 5 秒倒计时结束后确认开启业务数据免询问权限并落盘配置。
    pub fn on_business_data_consent_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.business_data_consent.as_ref() else {
            return;
        };
        if state.countdown_secs > 0 {
            return;
        }
        let scope = state.scope;
        let ticket_id = state.approval_ticket_id;
        self.business_data_consent_gen += 1;
        self.business_data_consent = None;

        self.config.business_data.set(scope, true);
        self.mcp_registry
            .set_business_data_permissions(self.config.business_data);
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        if let Some(tid) = ticket_id {
            self.mcp_registry.resolve_pending_approval(tid, true);
        }
        cx.notify();
    }

    /// 处理 AI 单次业务数据访问审批（true = 仅放行本次调用，false = 拒绝）。
    pub fn on_business_data_call_decision(&mut self, approved: bool, cx: &mut Context<Self>) {
        if let Some(prompt) = self.business_data_call_prompt.take() {
            self.mcp_registry
                .resolve_pending_approval(prompt.ticket_id, approved);
        }
        cx.notify();
    }

    /// 取消 SVN 账号密码验证弹窗。
    pub fn on_svn_auth_cancel(&mut self, cx: &mut Context<Self>) {
        self.pending_svn_auth_ticket = None;
        if let Some(p) = self.svn_auth_prompt.take() {
            self.mcp_registry.resolve_pending_svn_auth(p.ticket_id, None);
        }
        cx.notify();
    }

    /// 提交 SVN 账号密码验证弹窗（唤醒等待中的 MCP 线程重试）。
    pub fn on_svn_auth_submit(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.svn_auth_prompt.as_ref() else {
            return;
        };
        let username = p.username.read(cx).value().trim().to_string();
        let password = p.password.read(cx).value().to_string();
        if username.is_empty() || password.is_empty() {
            if let Some(p_mut) = self.svn_auth_prompt.as_mut() {
                p_mut.error = Some("请输入完整的 SVN 账号和密码。".into());
            }
            cx.notify();
            return;
        }
        let ticket_id = p.ticket_id;
        let save = p.save;
        self.svn_auth_prompt = None;
        self.pending_svn_auth_ticket = None;
        self.mcp_registry.resolve_pending_svn_auth(
            ticket_id,
            Some(SvnAuthSubmission {
                creds: e9_core::svn::SvnCreds { username, password },
                save,
            }),
        );
        cx.notify();
    }

    /// 在 render 阶段（拥有 Window 句柄时）消费待初始化的 SVN 认证票据，构建输入框。
    fn sync_pending_svn_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.svn_auth_prompt.is_some() {
            return;
        }
        let Some(ticket) = self.pending_svn_auth_ticket.take() else {
            return;
        };
        let (user_ph, pass_ph) = match ticket.kind {
            RepoAuthKind::Git => ("Git 账号", "密码或 Personal Access Token"),
            RepoAuthKind::Svn => ("SVN 账号", "SVN 密码"),
        };
        let username = cx.new(|cx| InputState::new(window, cx).placeholder(user_ph));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(pass_ph)
        });
        self.svn_auth_prompt = Some(SvnAuthPromptState {
            ticket_id: ticket.id,
            kind: ticket.kind,
            customer_name: ticket.customer_name,
            svn_url: ticket.svn_url,
            username,
            password,
            save: true,
            error: None,
        });
    }

    /// 后台轮询 MCP 业务数据审批队列与 SVN 认证队列（每 200ms 检查一次）。
    fn start_business_data_approval_poller(&mut self, cx: &mut Context<Self>) {
        let registry = self.mcp_registry.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let ticket = registry.peek_pending_approval();
            let svn_ticket = registry.peek_pending_svn_auth();
            let alive = this
                .update(cx, |view, cx| {
                    // 清理已超时的 SVN 认证弹窗
                    if let Some(p) = &view.svn_auth_prompt {
                        let still_waiting = svn_ticket
                            .as_ref()
                            .map(|t| t.id == p.ticket_id)
                            .unwrap_or(false);
                        if !still_waiting {
                            view.svn_auth_prompt = None;
                            cx.notify();
                        }
                    }
                    if view.svn_auth_prompt.is_none() && view.pending_svn_auth_ticket.is_none() {
                        if let Some(st) = svn_ticket {
                            view.pending_svn_auth_ticket = Some(st);
                            cx.notify();
                        }
                    }

                    // 若当前弹窗对应的票据已超时被 MCP 侧清理，自动关闭失效弹窗
                    if let Some(prompt) = &view.business_data_call_prompt {
                        let still_waiting = ticket
                            .as_ref()
                            .map(|t| t.id == prompt.ticket_id)
                            .unwrap_or(false);
                        if !still_waiting {
                            view.business_data_call_prompt = None;
                            cx.notify();
                        }
                    }
                    if let Some(consent) = &view.business_data_consent {
                        if let Some(tid) = consent.approval_ticket_id {
                            let still_waiting = ticket
                                .as_ref()
                                .map(|t| t.id == tid)
                                .unwrap_or(false);
                            if !still_waiting {
                                view.business_data_consent_gen += 1;
                                view.business_data_consent = None;
                                cx.notify();
                            }
                        }
                    }

                    // 若当前没有展示中的审批弹窗且队列有新请求，立即弹出
                    if view.business_data_call_prompt.is_none()
                        && view.business_data_consent.is_none()
                    {
                        if let Some(t) = ticket {
                            match t.kind {
                                BusinessApprovalKind::SingleCall {
                                    tool_name,
                                    scope,
                                    env_name,
                                    summary,
                                    params_preview,
                                } => {
                                    view.business_data_call_prompt =
                                        Some(BusinessDataCallPromptState {
                                            ticket_id: t.id,
                                            scope,
                                            tool_name,
                                            env_name,
                                            summary,
                                            params_preview,
                                        });
                                    cx.notify();
                                }
                                BusinessApprovalKind::EnableScope { scope, reason } => {
                                    view.open_business_data_consent(
                                        scope,
                                        Some(t.id),
                                        Some(reason),
                                        cx,
                                    );
                                }
                            }
                        }
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
    }

    /// 查找环境关联的客户卡片。
    pub fn customer_for_env(&self, env: &Environment) -> Option<&CustomerCard> {
        let cid = env.customer_id.as_deref()?;
        self.config.customers.iter().find(|c| c.id == cid)
    }

    /// 查找某个客户卡片关联的全部环境。
    pub fn envs_for_customer(&self, customer_id: &str) -> Vec<&Environment> {
        self.config
            .environments
            .iter()
            .filter(|e| e.customer_id.as_deref() == Some(customer_id))
            .collect()
    }

    /// 顶部「查询工作台」Tab 点击：优先进入当前在线环境，否则自动挑选第一个在线环境。
    pub fn on_open_workbench_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = self.active_env.clone() {
            if self.is_env_connected(&active) {
                self.mode = Mode::Main;
                cx.notify();
                return;
            }
        }
        if let Some(first_online) = self
            .config
            .environments
            .iter()
            .find(|e| self.is_env_connected(&e.id))
            .map(|e| e.id.clone())
            .or_else(|| self.offline_snapshots.keys().next().cloned())
        {
            self.on_enter_workbench(first_online, cx);
            return;
        }
        self.mode = Mode::Login;
        self.login_form.notice = Some("请先登录至少一个 OA 环境后再进入查询工作台。".into());
        cx.notify();
    }

    /// 从客户卡片点击关联环境胶囊：已在线直进工作台，未在线定位该环境并打开登录页。
    pub fn on_open_env_from_customer(&mut self, env_id: String, cx: &mut Context<Self>) {
        if self.is_env_connected(&env_id) {
            self.on_enter_workbench(env_id, cx);
        } else {
            self.on_select_login_env(env_id, cx);
            self.mode = Mode::Login;
            cx.notify();
        }
    }

    /// 返回多环境登录页（保留所有已登录会话不断开）。
    pub fn on_open_login_hub(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Login;
        self.mcp_toast = None;
        cx.notify();
    }

    /// 打开「客户与代码仓」视图。
    pub fn on_open_customers(&mut self, cx: &mut Context<Self>) {
        self.customer_toast = None;
        self.mode = Mode::Customers;
        cx.notify();
    }

    /// 打开新增/编辑客户卡片弹窗。
    pub fn open_customer_editor(
        &mut self,
        editing: Option<CustomerCard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (editing_id, name, system_info, svn_url, git_url, notes) = match editing {
            Some(c) => (Some(c.id), c.name, c.system_info, c.svn_url, c.git_url, c.notes),
            None => (
                None,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：浙江医药")
                .default_value(name)
        });
        let system_info = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：E9 9.00.2409 / SQL Server / JDK 1.8")
                .default_value(system_info)
        });
        let svn_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://svn.example.com/repo")
                .default_value(svn_url)
        });
        let git_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://git.example.com/org/project（可选）")
                .default_value(git_url)
        });
        let notes = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("负责人、部署说明、注意事项等")
                .default_value(notes)
        });
        self.customer_editor = Some(CustomerEditorState {
            editing_id,
            name,
            system_info,
            svn_url,
            git_url,
            notes,
            error: None,
        });
        cx.notify();
    }

    /// 取消客户卡片编辑。
    pub fn on_customer_editor_cancel(&mut self, cx: &mut Context<Self>) {
        self.customer_editor = None;
        cx.notify();
    }

    /// 保存客户卡片（原子写 config.json 并同步 MCP）。
    pub fn on_customer_editor_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.customer_editor else {
            return;
        };
        let name = editor.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(editor) = &mut self.customer_editor {
                editor.error = Some("请填写客户名称。".into());
            }
            cx.notify();
            return;
        }
        let card = CustomerCard {
            id: editor
                .editing_id
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            name,
            system_info: editor.system_info.read(cx).value().trim().to_string(),
            svn_url: editor.svn_url.read(cx).value().trim().to_string(),
            git_url: editor.git_url.read(cx).value().trim().to_string(),
            notes: editor.notes.read(cx).value().trim().to_string(),
        };
        let is_edit = editor.editing_id.is_some();
        if is_edit {
            if let Some(target) = self.config.customers.iter_mut().find(|c| c.id == card.id) {
                *target = card;
            }
        } else {
            self.config.customers.push(card);
        }
        self.mcp_registry.set_customers(self.config.customers.clone());
        let cfg = self.config.clone();
        self.customer_editor = None;
        self.customer_toast = Some("客户卡片已保存".into());
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 删除指定客户卡片并解绑关联环境，同步 MCP。
    pub fn on_delete_customer(&mut self, id: String, cx: &mut Context<Self>) {
        self.config.customers.retain(|c| c.id != id);
        let mut affected_envs = Vec::new();
        for env in &mut self.config.environments {
            if env.customer_id.as_deref() == Some(id.as_str()) {
                env.customer_id = None;
                affected_envs.push(env.id.clone());
            }
        }
        self.mcp_registry.set_customers(self.config.customers.clone());
        self.mcp_registry
            .set_environments(self.config.environments.clone());
        for env_id in affected_envs {
            self.sync_mcp_env(&env_id);
        }
        let cfg = self.config.clone();
        self.customer_toast = Some("客户卡片已删除（已解绑关联环境）".into());
        self.persist_config(cfg, cx);
        cx.notify();
    }

    /// 复制客户卡片中的 SVN / Git 等文本到剪贴板。
    pub fn on_copy_customer_text(
        &mut self,
        text: String,
        label: &'static str,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.customer_toast = Some(SharedString::from(format!("{label}已复制到剪贴板")));
        cx.notify();
    }

    /// 直接进入某个已登录环境的工作台。
    pub fn on_enter_workbench(&mut self, env_id: String, cx: &mut Context<Self>) {
        if !self.is_env_connected(&env_id) {
            self.on_env_switch(env_id, cx);
            return;
        }
        if self.active_env.as_deref() != Some(env_id.as_str()) {
            self.query.reset_all();
            self.active_env = Some(env_id.clone());
            self.config.last_active = Some(env_id);
            let cfg = self.config.clone();
            self.persist_config(cfg, cx);
        }
        self.mode = Mode::Main;
        cx.notify();
    }

    /// 退出指定环境的登录（不影响其他已登录环境）。
    pub fn on_logout_env(&mut self, env_id: String, cx: &mut Context<Self>) {
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id_for_done = env_id.clone();
        self.run_env_core_always(
            &env_id,
            cx,
            move |session| match session {
                Some(mut session) => {
                    let result = session::logout(&env_for_work, &secrets, &mut session);
                    (Some(session), result)
                }
                None => (None, Ok(())),
            },
            move |view, result, cx| {
                view.cached_accounts.remove(&env_id_for_done);
                view.mcp_registry.remove(&env_id_for_done);
                if let Err(e) = result {
                    view.login_form.error = Some(e.to_string().into());
                } else {
                    if view.active_env.as_deref() == Some(env_id_for_done.as_str()) {
                        view.query.reset_all();
                        view.mode = Mode::Login;
                        view.login_form.reset_session_state();
                        view.login_form.pending_account = Some(env.login_id.clone());
                        view.login_form.pending_password = Some(String::new());
                    }
                    view.login_form.notice = Some(format!("环境「{}」已退出登录。", env.name).into());
                }
                cx.notify();
            },
        );
    }

    /// 按 id 查环境配置。
    pub fn env_by_id(&self, id: &str) -> Option<&Environment> {
        self.config.environments.iter().find(|e| e.id == id)
    }

    /// 当前活动环境（克隆，供后台 closure 移动；若选中离线快照则返回其虚拟只读环境元数据）。
    pub fn active_env_clone(&self) -> Option<Environment> {
        let id = self.active_env.as_deref()?;
        if let Some(env) = self.env_by_id(id) {
            return Some(env.clone());
        }
        let snap = self.offline_snapshots.get(id)?;
        Some(Environment {
            id: snap.env_id.clone(),
            name: snap.display_name(),
            system_kind: snap.manifest.system_kind,
            base_url: snap.manifest.base_url.clone(),
            login_id: String::new(),
            trusted_fingerprint: None,
            customer_id: None,
        })
    }

    // ───────────────────────── 离线快照导出与导入 ─────────────────────────

    /// 打开离线快照导出弹窗。
    pub fn open_snapshot_export(
        &mut self,
        env_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        if !self.is_env_connected(&env_id) || self.is_offline_snapshot(&env_id) {
            return;
        }
        let workflow_ids = cx.new(|cx| {
            InputState::new(window, cx).placeholder("例如：12, 45, 88（留空则不定向深采）")
        });
        self.snapshot_export = Some(SnapshotExportState {
            env_id,
            env_name: env.name,
            include_base_catalog: true,
            include_ecode: true,
            all_workflows: false,
            include_form_js: true,
            throttle_ms: 300,
            workflow_ids,
            exporting: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress_text: None,
            progress_done: 0,
            progress_total: 0,
            started_at: None,
            done_notice: None,
            error: None,
        });
        cx.notify();
    }

    /// 关闭离线快照导出弹窗。
    pub fn on_snapshot_export_close(&mut self, cx: &mut Context<Self>) {
        if self
            .snapshot_export
            .as_ref()
            .is_some_and(|s| s.exporting)
        {
            return;
        }
        self.snapshot_export = None;
        cx.notify();
    }

    /// 取消进行中的离线快照导出。
    pub fn on_snapshot_export_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.snapshot_export.as_mut() {
            state.cancel.store(true, Ordering::Relaxed);
            state.progress_text = Some("正在取消并打包已完成部分…".into());
            cx.notify();
        }
    }

    /// 选择保存位置并开始全新导出离线快照 `.zip`。
    pub fn on_snapshot_export_start(&mut self, cx: &mut Context<Self>) {
        self.run_snapshot_export(false, cx);
    }

    /// 从已有离线快照 `.zip` 断点续传（自动跳过已采集的基础目录、e-code 与流程）。
    pub fn on_snapshot_export_resume(&mut self, cx: &mut Context<Self>) {
        self.run_snapshot_export(true, cx);
    }

    fn run_snapshot_export(&mut self, is_resume: bool, cx: &mut Context<Self>) {
        let (env_id, include_base, include_ecode, all_workflows, include_form_js, throttle_ms, raw_wf_ids) = {
            let Some(state) = self.snapshot_export.as_ref() else {
                return;
            };
            if state.exporting {
                return;
            }
            (
                state.env_id.clone(),
                state.include_base_catalog,
                state.include_ecode,
                state.all_workflows,
                state.include_form_js,
                state.throttle_ms,
                state.workflow_ids.read(cx).value().to_string(),
            )
        };
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            if let Some(state) = self.snapshot_export.as_mut() {
                state.error = Some("当前环境会话不可用，请重新登录后再导出。".into());
            }
            cx.notify();
            return;
        };

        let workflow_ids: Vec<String> = raw_wf_ids
            .split([',', '，', ';', '；', '\n', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        let cur_tenant = self.mcp_registry.current_e10_tenant(&env_id);
        let mut opts = ExportOptions {
            include_base_catalog: include_base,
            include_ecode,
            workflow_ids,
            all_workflows,
            include_form_js,
            max_workflows: 0,
            throttle_ms,
            resume_from: None,
            tenant_key: cur_tenant.as_ref().map(|t| t.tenant_key.clone()),
            tenant_name: cur_tenant.as_ref().map(|t| t.tenant_name.clone()),
        };

        let default_name = format!(
            "{}-{}-snapshot.zip",
            env.name
                .chars()
                .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    c
                })
                .collect::<String>(),
            env.system_kind.as_str()
        );
        // 异步在后台线程弹出原生文件对话框，绝不在 GPUI UI 线程同步阻塞（防 Win32 消息重入崩溃）。
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move {
                    if is_resume {
                        crate::file_dialog::pick_open_zip_path()
                    } else {
                        crate::file_dialog::pick_save_zip_path(&default_name)
                    }
                })
                .await;
            let Some(output_path) = picked else {
                return;
            };
            if is_resume {
                opts.resume_from = Some(output_path.clone());
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_for_ui = Arc::clone(&cancel);
            let started = this
                .update(cx, |view, cx| {
                    let Some(state) = view.snapshot_export.as_mut() else {
                        return false;
                    };
                    if state.exporting {
                        return false;
                    }
                    state.cancel = cancel_for_ui;
                    state.exporting = true;
                    state.error = None;
                    state.done_notice = None;
                    state.progress_text = Some("正在初始化离线采集…".into());
                    state.progress_done = 0;
                    state.progress_total = 0;
                    state.started_at = Some(std::time::Instant::now());
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !started {
                return;
            }

            let shared_progress: Arc<Mutex<Option<(String, usize, usize)>>> =
                Arc::new(Mutex::new(None));
            let prog_writer = Arc::clone(&shared_progress);
            let prog_reader = Arc::clone(&shared_progress);
            let done_flag = Arc::new(AtomicBool::new(false));
            let done_reader = Arc::clone(&done_flag);

            // 轮询进度文本与进度条回 UI（200ms 刷新，同时驱动已用时间/ETA 实时更新）
            let this_poll = this.clone();
            cx.spawn(async move |cx| {
                while !done_reader.load(Ordering::Relaxed) {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    let latest = prog_reader.lock().ok().and_then(|mut g| g.take());
                    let ok = this_poll
                        .update(cx, |view, cx| {
                            if let Some(s) = view.snapshot_export.as_mut() {
                                if s.exporting {
                                    if let Some((stage, done, total)) = latest {
                                        s.progress_text = Some(stage.into());
                                        s.progress_done = done;
                                        s.progress_total = total;
                                    }
                                    cx.notify();
                                }
                            }
                        })
                        .is_ok();
                    if !ok {
                        break;
                    }
                }
            })
            .detach();

            let res = cx
                .background_executor()
                .spawn(async move {
                    snapshot::export_snapshot(&env, &client, &output_path, &opts, &cancel, |p| {
                        if let Ok(mut g) = prog_writer.lock() {
                            *g = Some((p.stage, p.done, p.total));
                        }
                    })
                })
                .await;
            done_flag.store(true, Ordering::Relaxed);
            let _ = this.update(cx, |view, cx| {
                if let Some(s) = view.snapshot_export.as_mut() {
                    s.exporting = false;
                    s.progress_text = None;
                    s.progress_done = 0;
                    s.progress_total = 0;
                    s.started_at = None;
                    match res {
                        Ok(report) => {
                            let status_word = if report.cancelled {
                                "已取消，已保存已完成部分"
                            } else {
                                "离线快照导出成功 ✓"
                            };
                            s.done_notice = Some(
                                format!(
                                    "{status_word}：{}（目录 {} 项 · e-code {} 个 · 深度流程 {} 条）",
                                    report.output_path.display(),
                                    report.manifest.cached_queries.len(),
                                    report.manifest.ecode_files_count,
                                    report.manifest.cached_workflows.len(),
                                )
                                .into(),
                            );
                        }
                        Err(e) => {
                            s.error = Some(format!("导出失败：{e}").into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 导入离线快照 `.zip` 并立即挂载到环境列表与 MCP 服务。
    pub fn on_import_offline_snapshot(&mut self, cx: &mut Context<Self>) {
        // 异步在后台线程弹出原生文件选择对话框，绝不在 GPUI UI 线程同步阻塞。
        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move { crate::file_dialog::pick_open_zip_path() })
                .await;
            let Some(path) = picked else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.login_form.error = None;
                view.login_form.notice = Some("正在加载离线快照…".into());
                cx.notify();
            });

            let path_str = path.to_string_lossy().to_string();
            let loaded = cx
                .background_executor()
                .spawn(async move { OfflineSnapshot::load(&path) })
                .await;
            let _ = this.update(cx, |view, cx| {
                match loaded {
                    Ok(snap) => {
                        let arc = Arc::new(snap);
                        let env_id = arc.env_id.clone();
                        let display = arc.display_name();
                        view.mcp_registry
                            .upsert(LiveConnection::from_offline(Arc::clone(&arc)));
                        view.offline_snapshots.insert(env_id.clone(), arc);
                        view.active_env = Some(env_id);
                        if !view.config.offline_snapshots.contains(&path_str) {
                            view.config.offline_snapshots.push(path_str);
                            let cfg = view.config.clone();
                            view.persist_config(cfg, cx);
                        }
                        view.login_form.error = None;
                        view.login_form.notice = Some(
                            format!("已挂载离线快照「{display}」，可直接进入工作台或通过 MCP 查询。").into(),
                        );
                    }
                    Err(e) => {
                        view.login_form.notice = None;
                        view.login_form.error = Some(format!("导入离线快照失败：{e}").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 移除已挂载的离线快照（仅卸载内存与配置引用，不删除磁盘上的 `.zip` 文件）。
    pub fn on_remove_offline_snapshot(&mut self, env_id: String, cx: &mut Context<Self>) {
        let removed = self.offline_snapshots.remove(&env_id);
        self.mcp_registry.remove(&env_id);
        if let Some(snap) = removed {
            let p_str = snap.file_path.to_string_lossy().to_string();
            self.config.offline_snapshots.retain(|s| s != &p_str);
            let cfg = self.config.clone();
            self.persist_config(cfg, cx);
            if self.active_env.as_deref() == Some(env_id.as_str()) {
                self.query.reset_all();
                self.active_env = self.config.environments.first().map(|e| e.id.clone());
                self.mode = Mode::Login;
            }
            self.login_form.notice = Some(format!("已移除离线快照「{}」。", snap.display_name()).into());
        }
        cx.notify();
    }

    // ───────────────────────── 应用内自动检测更新 ─────────────────────────

    /// 启动时后台静默检测新版本（失败完全忽略，不打扰用户）。
    fn check_update_silently(&mut self, cx: &mut Context<Self>) {
        let url = updater::DEFAULT_UPDATE_URL.to_string();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { updater::check_for_update(&url) })
                .await;
            if let Ok(info) = res {
                let _ = this.update(cx, |view, cx| {
                    if info.has_update {
                        tracing::info!(latest = %info.latest_version, "检测到新版本可用");
                    }
                    view.available_update = Some(info);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ───────────────────────── 验证码 AI 识图（仅自动填充，绝不自动提交） ─────────────────────────

    /// 打开验证码 AI 识图设置弹窗（API Key 从系统钥匙串读取预填）。
    pub fn open_captcha_ai_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = &self.config.captcha_ai;
        let saved_key = self
            .secrets
            .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
            .ok()
            .flatten()
            .unwrap_or_default();
        let base_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://dashscope.aliyuncs.com/compatible-mode/v1")
                .default_value(cfg.base_url.clone())
        });
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("sk-...")
                .default_value(saved_key)
        });
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：qwen-vl-max / gpt-4o-mini")
                .default_value(cfg.model.clone())
        });
        self.captcha_ai_editor = Some(CaptchaAiEditorState {
            enabled: cfg.enabled,
            base_url,
            api_key,
            model,
            error: None,
        });
        cx.notify();
    }

    /// 取消验证码 AI 识图设置。
    pub fn on_captcha_ai_cancel(&mut self, cx: &mut Context<Self>) {
        self.captcha_ai_editor = None;
        cx.notify();
    }

    /// 校验并保存验证码 AI 识图配置（非敏感配置写 config.json，API Key 写系统钥匙串）。
    pub fn on_captcha_ai_save(&mut self, cx: &mut Context<Self>) {
        let (enabled, base_url, api_key, model) = {
            let Some(ed) = self.captcha_ai_editor.as_ref() else {
                return;
            };
            (
                ed.enabled,
                ed.base_url.read(cx).value().trim().to_string(),
                ed.api_key.read(cx).value().trim().to_string(),
                ed.model.read(cx).value().trim().to_string(),
            )
        };

        if enabled {
            if let Err(e) = captcha_ai::build_completions_url(&base_url) {
                if let Some(ed) = self.captcha_ai_editor.as_mut() {
                    ed.error = Some(e.to_string().into());
                }
                cx.notify();
                return;
            }
            if model.is_empty() {
                if let Some(ed) = self.captcha_ai_editor.as_mut() {
                    ed.error = Some("开启自动识图时必须填写识图模型名称。".into());
                }
                cx.notify();
                return;
            }
            if api_key.is_empty() {
                if let Some(ed) = self.captcha_ai_editor.as_mut() {
                    ed.error = Some("开启自动识图时必须填写 API Key。".into());
                }
                cx.notify();
                return;
            }
        }

        self.config.captcha_ai = CaptchaAiConfig {
            enabled,
            base_url,
            model,
        };
        self.captcha_ai_editor = None;
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);

        let secrets = Arc::clone(&self.secrets);
        cx.background_executor()
            .spawn(async move {
                if api_key.is_empty() {
                    let _ = secrets.delete(AI_KEYRING_ENV_ID, SecretKind::AiApiKey);
                } else if let Err(e) = secrets.set(AI_KEYRING_ENV_ID, SecretKind::AiApiKey, &api_key)
                {
                    tracing::warn!(error = %e, "保存 AI 识图 API Key 失败");
                }
            })
            .detach();
        cx.notify();
    }

    /// 验证码加载完成后按配置在后台调用 AI 识别并自动填充验证码输入框（绝不自动提交登录）。
    fn trigger_captcha_ai_fill(
        &mut self,
        env_id: String,
        image_bytes: Vec<u8>,
        mime: String,
        cx: &mut Context<Self>,
    ) {
        self.captcha_ai_gen += 1;
        let gen = self.captcha_ai_gen;
        let cfg = self.config.captcha_ai.clone();
        if !cfg.enabled
            || cfg.base_url.trim().is_empty()
            || cfg.model.trim().is_empty()
            || image_bytes.is_empty()
        {
            return;
        }
        self.login_form.notice = Some("正在调用 AI 自动识别验证码…".into());
        cx.notify();

        let secrets = Arc::clone(&self.secrets);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let key = secrets
                        .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    captcha_ai::recognize_captcha(&cfg, &key, &image_bytes, &mime)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.captcha_ai_gen != gen
                    || view.active_env.as_deref() != Some(env_id.as_str())
                    || view.mode != Mode::Login
                    || !view.login_form.has_captcha
                {
                    return;
                }
                match res {
                    Ok(code) => {
                        view.login_form.pending_code = Some(code);
                        view.login_form.notice =
                            Some("AI 已自动识别并填充验证码，请核对后手动点击登录。".into());
                    }
                    Err(e) => {
                        view.login_form.notice =
                            Some(format!("AI 识图未成功（{e}），请手动输入验证码。").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 检查更新弹窗打开（固定向官方 GitHub Releases 检查）。
    pub fn open_update_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.update_dialog = Some(UpdateDialogState {
            checking: false,
            downloading: false,
            status: None,
            downloaded_bytes: 0,
            total_bytes: None,
            started_at: None,
            error: None,
        });
        cx.notify();
        if self.available_update.is_none() {
            self.on_check_update_manual(cx);
        }
    }

    /// 关闭「检查更新」弹窗。
    pub fn on_update_dialog_close(&mut self, cx: &mut Context<Self>) {
        if self.update_dialog.as_ref().is_some_and(|s| s.downloading) {
            return;
        }
        self.update_dialog = None;
        cx.notify();
    }

    /// 立即向官方 GitHub Releases 检查新版本。
    pub fn on_check_update_manual(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.update_dialog.as_ref() {
            if state.checking || state.downloading {
                return;
            }
        } else {
            return;
        }

        let url = updater::DEFAULT_UPDATE_URL.to_string();
        if let Some(state) = self.update_dialog.as_mut() {
            state.checking = true;
            state.error = None;
            state.status = Some("正在检查远程版本…".into());
        }
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { updater::check_for_update(&url) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(state) = view.update_dialog.as_mut() {
                    state.checking = false;
                    match res {
                        Ok(info) => {
                            let has_upd = info.has_update;
                            let ver = info.latest_version.clone();
                            view.available_update = Some(info);
                            state.error = None;
                            state.status = Some(if has_upd {
                                format!("发现新版本 v{ver}，点击下方按钮即可自动下载并更新。").into()
                            } else {
                                format!("当前已是最新版本（v{ver}）。").into()
                            });
                        }
                        Err(e) => {
                            state.status = None;
                            state.error = Some(format!("检查更新失败：{e}").into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 一键下载新版本、校验 SHA-256 并自动替换重启。
    pub fn on_download_and_apply_update(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.available_update.clone().filter(|u| u.has_update) else {
            return;
        };
        if let Some(state) = self.update_dialog.as_mut() {
            if state.downloading {
                return;
            }
            state.downloading = true;
            state.error = None;
            state.downloaded_bytes = 0;
            state.total_bytes = None;
            state.started_at = Some(std::time::Instant::now());
            state.status = Some(
                format!(
                    "正在连接下载 v{} 更新包…",
                    info.latest_version
                )
                .into(),
            );
        }
        cx.notify();

        let shared_prog: Arc<Mutex<Option<updater::DownloadProgress>>> =
            Arc::new(Mutex::new(None));
        let prog_writer = Arc::clone(&shared_prog);
        let prog_reader = Arc::clone(&shared_prog);
        let done_flag = Arc::new(AtomicBool::new(false));
        let done_reader = Arc::clone(&done_flag);

        cx.spawn(async move |this, cx| {
            while !done_reader.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let latest = prog_reader.lock().ok().and_then(|mut g| g.take());
                let ok = this
                    .update(cx, |view, cx| {
                        if let Some(s) = view.update_dialog.as_mut() {
                            if s.downloading {
                                if let Some(p) = latest {
                                    s.status = Some(p.stage.into());
                                    s.downloaded_bytes = p.downloaded;
                                    s.total_bytes = p.total;
                                }
                                cx.notify();
                            }
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    updater::download_and_apply_update_with_progress(&info, |p| {
                        if let Ok(mut g) = prog_writer.lock() {
                            *g = Some(p);
                        }
                    })
                })
                .await;
            done_flag.store(true, Ordering::Relaxed);
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(()) => {
                        tracing::info!("更新包已就绪，正在退出当前进程以完成替换重启");
                        std::process::exit(0);
                    }
                    Err(e) => {
                        if let Some(state) = view.update_dialog.as_mut() {
                            state.downloading = false;
                            state.status = None;
                            state.downloaded_bytes = 0;
                            state.total_bytes = None;
                            state.started_at = None;
                            state.error = Some(format!("下载或应用更新失败：{e}").into());
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// 指定环境是否有在途操作。
    pub fn is_busy(&self, env_id: &str) -> bool {
        self.busy_envs.contains(env_id)
    }

    /// 当前活动环境是否忙。
    pub fn active_busy(&self) -> bool {
        self.active_env
            .as_deref()
            .is_some_and(|id| self.is_busy(id))
    }

    /// 把待写入的输入值刷进输入 Entity（set_value 需要 Window，只能在 render 期执行）。
    fn apply_pending_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(account) = self.login_form.pending_account.take() {
            self.login_form
                .account
                .update(cx, |state, cx| state.set_value(account, window, cx));
        }
        if let Some(password) = self.login_form.pending_password.take() {
            self.login_form
                .password
                .update(cx, |state, cx| state.set_value(password, window, cx));
        }
        if self.login_form.clear_code {
            self.login_form.clear_code = false;
            self.login_form
                .code
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(code) = self.login_form.pending_code.take() {
            self.login_form
                .code
                .update(cx, |state, cx| state.set_value(code, window, cx));
        }
    }

    /// 统一桥接（§4.3）：同步 core 放后台线程，结果回前台。
    ///
    /// `work` 收到从 map 取出的会话（可能为 None），返回（会话, 结果）；
    /// 完成后会话放回 map 再调用 `on_done`。busy 期间拒绝同环境新操作。
    ///
    /// 陈旧性守卫（CR-001）：在途操作期间用户可能已切换环境，此时跳过 `on_done`，
    /// 避免旧环境结果覆盖共享 login_form/mode（与冷却 ticker 的 active_env 守卫一致）。
    /// 会话在守卫前已归位 map，跳过仅丢弃 UI 应用；`"__config__"` 伪环境豁免。
    /// 配置管理流（环境编辑保存/删除确认）须始终应用 config 变更，
    /// 改用 [`Self::run_env_core_always`]。
    pub fn run_env_core<T: Send + 'static>(
        &mut self,
        env_id: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(Option<EnvSession>) -> (Option<EnvSession>, T) + Send + 'static,
        on_done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.run_env_core_inner(env_id, cx, work, on_done, true);
    }

    /// 同 [`Self::run_env_core`]，但环境已非活动时 `on_done` 仍执行（豁免陈旧性守卫）。
    ///
    /// 仅供配置管理流（环境编辑保存/删除确认）：其 on_done 须无条件应用 config
    /// 变更并关闭编辑器；对共享 login_form/mode 的改写已在回调内部按 active_env 守卫。
    fn run_env_core_always<T: Send + 'static>(
        &mut self,
        env_id: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(Option<EnvSession>) -> (Option<EnvSession>, T) + Send + 'static,
        on_done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.run_env_core_inner(env_id, cx, work, on_done, false);
    }

    /// 统一桥接实现：`guard_stale` 控制是否启用陈旧性守卫（见 [`Self::run_env_core`]）。
    fn run_env_core_inner<T: Send + 'static>(
        &mut self,
        env_id: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(Option<EnvSession>) -> (Option<EnvSession>, T) + Send + 'static,
        on_done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        guard_stale: bool,
    ) {
        if self.busy_envs.contains(env_id) {
            self.login_form.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        self.busy_envs.insert(env_id.to_string());
        let env_id = env_id.to_string();
        let session = self.sessions.remove(&env_id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (session, result) = cx
                .background_executor()
                .spawn(async move { work(session) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.busy_envs.remove(&env_id);
                if let Some(session) = session {
                    view.sessions.insert(env_id.clone(), session);
                }
                // 陈旧结果只归位会话，不应用到 UI（跨环境密码预填/验证码/mode 污染）。
                let stale = guard_stale
                    && env_id != "__config__"
                    && view.active_env.as_deref() != Some(env_id.as_str());
                if !stale {
                    on_done(view, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 后台保存配置（config.json 原子写也走统一桥接）。
    fn persist_config(&mut self, cfg: AppConfig, cx: &mut Context<Self>) {
        self.run_env_core(
            "__config__",
            cx,
            move |_| (None, config::save(&cfg)),
            |view, result, cx| {
                if let Err(e) = result {
                    view.login_form.notice = Some(format!("配置保存失败：{e}").into());
                    cx.notify();
                }
            },
        );
    }

    /// 启动检查（B+C 分流）：钥匙串 Cookie 验证 → 自动登录 → 验证码等待。
    /// E10 环境单独走 E10 会话校验，避免误调 E9 登录接口返回 401 提示「登录已失效」。
    pub fn start_startup(&mut self, env: Environment, cx: &mut Context<Self>) {
        self.query.reset_all();
        self.active_env = Some(env.id.clone());
        self.mode = Mode::Login;
        self.login_form.reset_session_state();
        if env.system_kind == SystemKind::E10 {
            self.start_e10_startup(env, cx);
            return;
        }
        self.login_form.status = Some("正在验证会话…".into());
        self.login_form.pending_account = Some(env.login_id.clone());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        let ai_cfg = self.config.captcha_ai.clone();
        let allow_captcha_auto = !self.captcha_auto_failed_envs.contains(&env_id);
        self.run_env_core(
            &env_id,
            cx,
            move |old_session| {
                // 旧会话作废：startup_check 按最新配置重建引擎与 jar。
                drop(old_session);
                let ai_key = if allow_captcha_auto && ai_cfg.enabled {
                    secrets
                        .get(AI_KEYRING_ENV_ID, SecretKind::AiApiKey)
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let ai_opt = if allow_captcha_auto && ai_cfg.enabled && !ai_key.trim().is_empty() {
                    Some((&ai_cfg, ai_key.as_str()))
                } else {
                    None
                };
                let (session, outcome) =
                    session::startup_check_with_captcha_ai(&env_for_work, &secrets, ai_opt);
                // 密码预填只在内存流转（读自钥匙串，不回显不落盘）。
                let password = secrets
                    .get(&env_for_work.id, SecretKind::Password)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let captcha_img = match &outcome {
                    StartupOutcome::NeedCaptcha { captcha, .. } => decode_captcha(captcha).ok(),
                    _ => None,
                };
                (session, (outcome, password, captcha_img))
            },
            move |view, (outcome, password, captcha_img), cx| {
                view.apply_startup(&env, outcome, password, captcha_img, cx);
            },
        );
    }

    /// 应用启动检查结果（§5.11 Boot/Checking/AutoLogin 分支）。
    fn apply_startup(
        &mut self,
        env: &Environment,
        outcome: StartupOutcome,
        password: String,
        captcha_img: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.login_form.status = None;
        self.login_form.pending_account = Some(env.login_id.clone());
        self.login_form.pending_password = Some(password);
        // 恢复护栏展示（会话可能仍处于冷却期）。
        if let Some(session) = self.sessions.get(&env.id) {
            self.login_form.failures = session.engine.failures();
            if let Some(remaining) = session.engine.cooldown_remaining() {
                self.login_form.cooldown_secs = Some(ceil_secs(remaining));
                self.start_cooldown_ticker(env.id.clone(), cx);
            }
        }
        match outcome {
            StartupOutcome::SessionValid(_) | StartupOutcome::AutoLoginOk(_) => {
                // core 已把 account 写入会话并持久化 Cookie，同步到 MCP 连接注册表。
                self.captcha_auto_failed_envs.remove(&env.id);
                self.sync_mcp_env(&env.id);
                self.mode = Mode::Main;
            }
            StartupOutcome::AutoLoginCaptchaFailed { reason } => {
                // 严格只尝试过一次自动登录：登记熔断、发系统通知并留给用户手动登录。
                self.captcha_auto_failed_envs.insert(env.id.clone());
                self.login_form.error = Some(reason.clone().into());
                crate::tray::notify("OA 自动登录失败", &format!("「{}」{reason}", env.name));
            }
            StartupOutcome::NeedCaptcha {
                captcha,
                plaintext_warning,
            } => {
                self.login_form.has_captcha = true;
                self.login_form.captcha = captcha_img;
                self.login_form.prepared_for = Some(env.login_id.clone());
                self.login_form.plaintext_warning = plaintext_warning;
                self.login_form.clear_code = true;
                if self.login_form.captcha.is_none() {
                    self.login_form.error =
                        Some("验证码图片解码失败，请点击图片位置刷新重试。".into());
                } else {
                    self.trigger_captcha_ai_fill(env.id.clone(), captcha.bytes, captcha.mime, cx);
                }
            }
            StartupOutcome::NeedManualLogin { reason } => {
                self.login_form.notice = Some(reason.into());
            }
            StartupOutcome::Rejected(e) => {
                self.dialog = Some(DialogState::Reject {
                    message: e.to_string(),
                });
            }
            StartupOutcome::TlsPrompt => {
                self.start_tls_capture(env.id.clone(), RetryOp::Startup, cx);
            }
            StartupOutcome::Failed(e) => {
                self.apply_error(env.id.clone(), e, RetryOp::Startup, cx);
            }
        }
    }

    /// TLS 证书捕获（TOFU 探针，零应用数据外发）→ 弹信任/指纹变更对话框。
    fn start_tls_capture(&mut self, env_id: String, retry: RetryOp, cx: &mut Context<Self>) {
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let id_for_done = env_id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let result = (|| -> e9_core::Result<(String, String)> {
                    let base = config::validate_base_url(&env.base_url)?;
                    let der = tls::capture_peer_cert(&base)?;
                    let fp = tls::sha256_fingerprint(&der);
                    let hex: String = fp.iter().map(|b| format!("{b:02x}")).collect();
                    let display = tls::format_fingerprint(&fp);
                    Ok((hex, display))
                })();
                (session, result)
            },
            move |view, result, cx| match result {
                Ok((hex, display)) => {
                    let old = view
                        .env_by_id(&id_for_done)
                        .and_then(|e| e.trusted_fingerprint.clone());
                    view.dialog = Some(match old {
                        Some(old_hex) if old_hex != hex => DialogState::FingerprintChanged {
                            env_id: id_for_done,
                            old_display: hex_display(&old_hex),
                            new_hex: hex,
                            new_display: display,
                            retry,
                        },
                        _ => DialogState::TlsTrust {
                            env_id: id_for_done,
                            hex,
                            display,
                            retry,
                        },
                    });
                    cx.notify();
                }
                Err(e) => {
                    view.login_form.error = Some(format!("无法获取服务器证书：{e}").into());
                    cx.notify();
                }
            },
        );
    }

    /// 用户确认信任证书：存指纹（小写无冒号 hex）→ 重建 Client → 重试原操作。
    pub fn on_trust_confirm(
        &mut self,
        env_id: String,
        hex: String,
        retry: RetryOp,
        cx: &mut Context<Self>,
    ) {
        self.dialog = None;
        let Some(mut env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        env.trusted_fingerprint = Some(hex);
        let mut cfg = self.config.clone();
        if let Some(target) = cfg.environments.iter_mut().find(|e| e.id == env_id) {
            target.trusted_fingerprint = env.trusted_fingerprint.clone();
        }
        // 引擎重建后明文确认状态归零，须重新确认。
        self.login_form.plaintext_acked = false;
        let cfg_for_done = cfg.clone();
        let env_for_done = env.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let save = config::save(&cfg);
                let (session, rebuild) = match session {
                    Some(mut session) => {
                        let result = session.rebuild_client(&env);
                        (Some(session), result)
                    }
                    None => (None, Ok(())),
                };
                (session, (save, rebuild))
            },
            move |view, (save, rebuild), cx| {
                view.config = cfg_for_done;
                if let Err(e) = save {
                    view.login_form.notice =
                        Some(format!("指纹已确认，但写入配置失败：{e}").into());
                }
                if let Err(e) = rebuild {
                    view.login_form.error = Some(e.to_string().into());
                    return;
                }
                match retry {
                    RetryOp::Startup => view.start_startup(env_for_done, cx),
                    RetryOp::Prepare => {
                        let account = view.login_form.account.read(cx).value().trim().to_string();
                        let account = if account.is_empty() {
                            env_for_done.login_id.clone()
                        } else {
                            account
                        };
                        view.start_prepare(env_for_done, account, cx);
                    }
                }
            },
        );
    }

    /// 取消信任：保持拒绝，回到登录表单提示。
    pub fn on_trust_cancel(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.login_form.notice =
            Some("已取消信任该服务器证书，未建立连接。可核实证书后重试。".into());
        cx.notify();
    }

    /// 登录准备：prepare（清 jar → 取配置 → 能力判定 → 验证码），后台解码图片。
    pub fn start_prepare(&mut self, env: Environment, account: String, cx: &mut Context<Self>) {
        self.login_form.status = Some("正在获取登录配置…".into());
        let env_for_work = env.clone();
        let account_for_work = account.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let mut session = match session {
                    Some(session) => session,
                    None => match build_session(&env_for_work) {
                        Ok(session) => session,
                        Err(e) => return (None, Err(e)),
                    },
                };
                let result = match session.engine.prepare(&account_for_work) {
                    Ok(prepared) => Ok((
                        prepared
                            .captcha
                            .as_ref()
                            .and_then(|c| decode_captcha(c).ok()),
                        prepared.captcha,
                        prepared.plaintext_warning,
                    )),
                    Err(e) => Err(e),
                };
                (Some(session), result)
            },
            move |view, result, cx| view.apply_prepare(env, account, result, cx),
        );
    }

    /// 应用 prepare 结果：展示验证码 / 无验证码直接提交 / 明文警告弹对话框。
    fn apply_prepare(
        &mut self,
        env: Environment,
        account: String,
        result: e9_core::Result<(Option<Arc<RenderImage>>, Option<Captcha>, bool)>,
        cx: &mut Context<Self>,
    ) {
        self.login_form.status = None;
        match result {
            Ok((captcha_img, captcha_raw, plaintext_warning)) => {
                let has_captcha = captcha_raw.is_some();
                self.login_form.prepared_for = Some(account.clone());
                self.login_form.has_captcha = has_captcha;
                self.login_form.captcha = captcha_img;
                self.login_form.plaintext_warning = plaintext_warning;
                self.login_form.clear_code = true;
                if has_captcha && self.login_form.captcha.is_none() {
                    self.login_form.error =
                        Some("验证码图片解码失败，请点击图片位置刷新重试。".into());
                    return;
                }
                if let Some(cap) = captcha_raw {
                    self.trigger_captcha_ai_fill(env.id.clone(), cap.bytes, cap.mime, cx);
                } else if plaintext_warning && !self.login_form.plaintext_acked {
                    // HTTP 明文：必须用户确认后才提交。
                    self.dialog = Some(DialogState::Plaintext);
                } else {
                    let password = self.login_form.password.read(cx).value().to_string();
                    self.start_submit(env, account, password, String::new(), cx);
                }
                // 有验证码：AI 仅自动填充，等待用户核对后点「登录」提交。
            }
            Err(e) => {
                self.login_form.prepared_for = None;
                self.apply_error(env.id.clone(), e, RetryOp::Prepare, cx);
            }
        }
    }

    /// 「登录」按钮：无 pending → prepare；已有 pending → 提交（含明文确认分支）。
    pub fn on_login_clicked(&mut self, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        let Some(env) = self.active_env_clone() else {
            self.login_form.error = Some("请先创建并选择一个环境。".into());
            cx.notify();
            return;
        };
        if env.system_kind == SystemKind::E10 {
            self.on_e10_login_clicked(env, cx);
            return;
        }
        if self.is_busy(&env.id) {
            self.login_form.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let password = self.login_form.password.read(cx).value().to_string();
        let code = self.login_form.code.read(cx).value().trim().to_string();
        self.login_form.error = None;
        self.login_form.notice = None;
        if account.is_empty() || password.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        if let Some(secs) = self.login_form.cooldown_secs {
            self.login_form.error = Some(
                E9Error::TooManyFailures {
                    cooldown_secs: secs,
                }
                .to_string()
                .into(),
            );
            cx.notify();
            return;
        }
        let prepared = self.login_form.prepared_for.as_deref() == Some(account.as_str())
            && self.sessions.contains_key(&env.id);
        if !prepared {
            self.start_prepare(env, account, cx);
            return;
        }
        if self.login_form.has_captcha && code.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        if self.login_form.plaintext_warning && !self.login_form.plaintext_acked {
            self.dialog = Some(DialogState::Plaintext);
            cx.notify();
            return;
        }
        self.start_submit(env, account, password, code, cx);
    }

    /// 提交登录：成功后钥匙串持久化（密码 + Cookie）并进入主骨架；
    /// 失败展示服务器文案并自动刷新验证码（setting 已消费，须重新 prepare）。
    pub fn start_submit(
        &mut self,
        env: Environment,
        account: String,
        password: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        self.login_form.status = Some("正在登录…".into());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let account_for_work = account.clone();
        let account_for_done = account.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let Some(mut session) = session else {
                    return (None, (Err(E9Error::NeedPrepare), 0, None));
                };
                let result = session.engine.submit(&account_for_work, &password, &code);
                if let Ok(account) = &result {
                    // 登录成功：Cookie + 密码只经钥匙串持久化（唯一落盘通道）。
                    let json = session.engine.client.jar.export_json();
                    let _ = secrets.set(&env_for_work.id, SecretKind::Cookies, &json);
                    let _ = secrets.set(&env_for_work.id, SecretKind::Password, &password);
                    session.account = Some(account.clone());
                }
                let failures = session.engine.failures();
                let cooldown = session.engine.cooldown_remaining().map(ceil_secs);
                (Some(session), (result, failures, cooldown))
            },
            move |view, (result, failures, cooldown), cx| {
                view.login_form.status = None;
                view.login_form.failures = failures;
                match result {
                    Ok(_) => {
                        view.query.reset_all();
                        view.login_form.error = None;
                        view.login_form.notice = None;
                        view.login_form.cooldown_secs = None;
                        view.login_form.prepared_for = None;
                        view.login_form.captcha = None;
                        view.login_form.has_captcha = false;
                        // 账号与配置不一致时回写 login_id（非敏感）。
                        if view
                            .env_by_id(&env.id)
                            .is_some_and(|e| e.login_id != account_for_done)
                        {
                            if let Some(target) =
                                view.config.environments.iter_mut().find(|e| e.id == env.id)
                            {
                                target.login_id = account_for_done.clone();
                            }
                            let cfg = view.config.clone();
                            view.persist_config(cfg, cx);
                        }
                        view.sync_mcp_env(&env.id);
                        view.mode = Mode::Main;
                    }
                    Err(e) => {
                        // setting 已消费（守卫类错误除外，但统一重新 prepare 最稳妥）。
                        view.login_form.prepared_for = None;
                        if let Some(secs) = cooldown {
                            view.login_form.cooldown_secs = Some(secs);
                            view.start_cooldown_ticker(env.id.clone(), cx);
                        }
                        match e {
                            E9Error::TooFrequent
                            | E9Error::EmptyFields
                            | E9Error::PlaintextNotAcked
                            | E9Error::UserChanged
                            | E9Error::NeedPrepare
                            | E9Error::TooManyFailures { .. } => {
                                view.login_form.error = Some(e.to_string().into());
                            }
                            other => {
                                // 401/TLS/拒绝类由 apply_error 发起后续操作或对话框，
                                // 不再叠加自动刷新（避免 busy 冲突覆盖错误文案）。
                                let refreshable = !matches!(
                                    other,
                                    E9Error::SessionExpired
                                        | E9Error::TlsUntrusted
                                        | E9Error::FingerprintChanged
                                        | E9Error::Reject(_)
                                        | E9Error::SsoRedirect
                                        | E9Error::LegacyOrInvalid
                                        | E9Error::ExtraAuthRequired
                                        | E9Error::ForcePasswordChange
                                );
                                view.apply_error(env.id.clone(), other, RetryOp::Prepare, cx);
                                // 密码/验证码错误等：自动刷新验证码（冷却期与对话框期间不刷新）。
                                let blocked = view.dialog.is_some() || cooldown.is_some();
                                if refreshable && !blocked {
                                    view.start_prepare(env.clone(), account_for_done.clone(), cx);
                                }
                            }
                        }
                    }
                }
            },
        );
    }

    /// 明文警告「仍要继续」：ack_plaintext（后台）后按当前输入提交。
    pub fn on_plaintext_confirm(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        let Some(env) = self.active_env_clone() else {
            return;
        };
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let password = self.login_form.password.read(cx).value().to_string();
        let code = self.login_form.code.read(cx).value().trim().to_string();
        if self.login_form.has_captcha && code.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        self.login_form.plaintext_acked = true;
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |mut session| {
                if let Some(session) = &mut session {
                    session.engine.ack_plaintext();
                }
                (session, ())
            },
            move |view, _, cx| view.start_submit(env, account, password, code, cx),
        );
    }

    /// 明文警告「取消」：不提交。
    pub fn on_plaintext_cancel(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.login_form.notice = Some("已取消：未确认明文传输警告，登录未提交。".into());
        cx.notify();
    }

    /// 点击验证码图片刷新：重新 prepare（core 内部换 seriesnum_ 取新图）。
    pub fn on_refresh_captcha(&mut self, cx: &mut Context<Self>) {
        let Some(env) = self.active_env_clone() else {
            return;
        };
        if self.is_busy(&env.id) {
            return;
        }
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let account = if account.is_empty() {
            env.login_id.clone()
        } else {
            account
        };
        if env.system_kind == SystemKind::E10 {
            self.start_e10_prepare(env, cx);
            return;
        }
        self.start_prepare(env, account, cx);
    }

    /// E10 启动检查：先验证钥匙串 Cookie 是否有效；无效则自动准备 E10 RSA 公钥与图形验证码。
    fn start_e10_startup(&mut self, env: Environment, cx: &mut Context<Self>) {
        self.login_form.status = Some("正在验证 E10 会话…".into());
        self.login_form.pending_account = Some(env.login_id.clone());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |_| {
                let password = secrets
                    .get(&env_for_work.id, SecretKind::Password)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let cookie_json = secrets
                    .get(&env_for_work.id, SecretKind::Cookies)
                    .ok()
                    .flatten();
                let jar = cookie_json
                    .as_deref()
                    .and_then(|s| SessionJar::import_json(s).ok())
                    .unwrap_or_default();
                let trust = env_for_work
                    .trusted_fingerprint
                    .as_deref()
                    .and_then(parse_fingerprint)
                    .map(TrustMode::Pinned)
                    .unwrap_or(TrustMode::Strict);
                let client = match OaClient::new(&env_for_work, jar, trust) {
                    Ok(c) => c,
                    Err(e) => return (None, (Err(e), password, None, None)),
                };
                if cookie_json.is_some() && e9_core::e10::verify_session(&client).is_ok() {
                    let acc = e9_core::Account {
                        userid: String::new(),
                        username: env_for_work.login_id.clone(),
                        deptname: "E10".to_string(),
                    };
                    let session = EnvSession {
                        env_id: env_for_work.id.clone(),
                        engine: LoginEngine::new(client),
                        account: Some(acc),
                        busy: false,
                    };
                    return (Some(session), (Ok(true), password, None, None));
                }
                let prep = e9_core::e10::prepare_login(&client);
                let captcha_img = prep
                    .as_ref()
                    .ok()
                    .and_then(|p| p.captcha_bytes.as_deref())
                    .and_then(|b| decode_png_bgra(b).ok());
                let session = EnvSession {
                    env_id: env_for_work.id.clone(),
                    engine: LoginEngine::new(client),
                    account: None,
                    busy: false,
                };
                match prep {
                    Ok(p) => (Some(session), (Ok(false), password, Some(p), captcha_img)),
                    Err(e) => (Some(session), (Err(e), password, None, None)),
                }
            },
            move |view, (result, password, prepared, captcha_img), cx| {
                view.login_form.status = None;
                view.login_form.pending_account = Some(env.login_id.clone());
                view.login_form.pending_password = Some(password);
                match result {
                    Ok(true) => {
                        view.sync_mcp_env(&env.id);
                        view.refresh_e10_tenants(env.id.clone(), cx);
                        view.mode = Mode::Main;
                    }
                    Ok(false) => {
                        if let Some(p) = prepared {
                            let cap_bytes = p.captcha_bytes.clone();
                            view.login_form.has_captcha = p.image_token.is_some();
                            view.login_form.captcha = captcha_img;
                            view.login_form.prepared_for = Some(env.login_id.clone());
                            view.login_form.clear_code = true;
                            view.e10_prepared.insert(env.id.clone(), p);
                            if let Some(bytes) = cap_bytes {
                                view.trigger_captcha_ai_fill(
                                    env.id.clone(),
                                    bytes,
                                    String::new(),
                                    cx,
                                );
                            }
                        }
                    }
                    Err(e) => {
                        view.login_form.error = Some(format!("E10 登录初始化失败：{e}").into());
                    }
                }
            },
        );
    }

    /// E10 刷新验证码 / 重新拉取公钥。
    fn start_e10_prepare(&mut self, env: Environment, cx: &mut Context<Self>) {
        self.login_form.status = Some("正在获取 E10 验证码…".into());
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let session = match session {
                    Some(s) => s,
                    None => match build_session(&env_for_work) {
                        Ok(s) => s,
                        Err(e) => return (None, Err(e)),
                    },
                };
                let prep = e9_core::e10::prepare_login(&session.engine.client);
                let out = prep.map(|p| {
                    let img = p
                        .captcha_bytes
                        .as_deref()
                        .and_then(|b| decode_png_bgra(b).ok());
                    (p, img)
                });
                (Some(session), out)
            },
            move |view, result, cx| {
                view.login_form.status = None;
                match result {
                    Ok((p, img)) => {
                        let cap_bytes = p.captcha_bytes.clone();
                        view.login_form.has_captcha = p.image_token.is_some();
                        view.login_form.captcha = img;
                        view.login_form.clear_code = true;
                        view.e10_prepared.insert(env.id.clone(), p);
                        if let Some(bytes) = cap_bytes {
                            view.trigger_captcha_ai_fill(env.id.clone(), bytes, String::new(), cx);
                        }
                    }
                    Err(e) => {
                        view.login_form.error = Some(format!("刷新 E10 验证码失败：{e}").into());
                    }
                }
            },
        );
    }

    /// E10 点击「登录」提交：`pclogin` → `checkTicket` → 保存钥匙串。
    fn on_e10_login_clicked(&mut self, env: Environment, cx: &mut Context<Self>) {
        let account = self.login_form.account.read(cx).value().trim().to_string();
        let password = self.login_form.password.read(cx).value().to_string();
        let code = self.login_form.code.read(cx).value().trim().to_string();
        self.login_form.error = None;
        self.login_form.notice = None;
        if account.is_empty() || password.is_empty() {
            self.login_form.error = Some(E9Error::EmptyFields.to_string().into());
            cx.notify();
            return;
        }
        let Some(prepared) = self.e10_prepared.get(&env.id).cloned() else {
            self.start_e10_prepare(env, cx);
            return;
        };
        if prepared.image_token.is_some() && code.is_empty() {
            self.login_form.error = Some("请输入验证码。".into());
            cx.notify();
            return;
        }
        self.login_form.status = Some("正在登录 E10…".into());
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        let account_for_done = account.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let Some(mut session) = session else {
                    return (None, Err(E9Error::NeedPrepare));
                };
                let res = e9_core::e10::submit_login(
                    &session.engine.client,
                    &prepared,
                    &account,
                    &password,
                    &code,
                );
                if let Ok(ref acc) = res {
                    let json = session.engine.client.jar.export_json();
                    let _ = secrets.set(&env_for_work.id, SecretKind::Cookies, &json);
                    let _ = secrets.set(&env_for_work.id, SecretKind::Password, &password);
                    session.account = Some(acc.clone());
                }
                (Some(session), res)
            },
            move |view, result, cx| {
                view.login_form.status = None;
                match result {
                    Ok(_) => {
                        view.login_form.error = None;
                        view.login_form.notice = None;
                        view.login_form.captcha = None;
                        view.login_form.has_captcha = false;
                        view.e10_prepared.remove(&env.id);
                        if view
                            .env_by_id(&env.id)
                            .is_some_and(|e| e.login_id != account_for_done)
                        {
                            if let Some(target) =
                                view.config.environments.iter_mut().find(|e| e.id == env.id)
                            {
                                target.login_id = account_for_done.clone();
                            }
                            let cfg = view.config.clone();
                            view.persist_config(cfg, cx);
                        }
                        view.sync_mcp_env(&env.id);
                        view.refresh_e10_tenants(env.id.clone(), cx);
                        view.mode = Mode::Main;
                    }
                    Err(e) => {
                        view.login_form.error = Some(e.to_string().into());
                        // 登录失败后刷新验证码（token 已消费）
                        view.start_e10_prepare(env.clone(), cx);
                    }
                }
            },
        );
    }

    /// 退出登录：checkLogout best-effort + 清两条钥匙串条目 → 回登录表单。
    pub fn on_logout(&mut self, cx: &mut Context<Self>) {
        let Some(env) = self.active_env_clone() else {
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let env_for_work = env.clone();
        let env_id = env.id.clone();
        self.run_env_core(
            &env_id,
            cx,
            move |session| match session {
                Some(mut session) => {
                    let result = session::logout(&env_for_work, &secrets, &mut session);
                    (Some(session), result)
                }
                None => (None, Ok(())),
            },
            move |view, result, cx| match result {
                Ok(()) => {
                    view.cached_accounts.remove(&env.id);
                    view.mcp_registry.remove(&env.id);
                    view.query.reset_all();
                    view.mode = Mode::Login;
                    view.login_form.reset_session_state();
                    // 密码条目已删除（D4）：清空密码输入，仅保留账号预填。
                    view.login_form.pending_account = Some(env.login_id.clone());
                    view.login_form.pending_password = Some(String::new());
                    view.login_form.notice = Some("已退出登录。".into());
                    cx.notify();
                }
                Err(e) => {
                    view.login_form.error = Some(e.to_string().into());
                    cx.notify();
                }
            },
        );
    }

    /// 统一错误分流：401 → 回登录态；TLS → 捕获+对话框；拒绝类 → 提示对话框；其余 → 文案。
    fn apply_error(&mut self, env_id: String, e: E9Error, retry: RetryOp, cx: &mut Context<Self>) {
        match e {
            E9Error::SessionExpired => {
                self.start_session_expired(env_id, cx);
            }
            E9Error::TlsUntrusted | E9Error::FingerprintChanged => {
                self.start_tls_capture(env_id, retry, cx);
            }
            E9Error::Reject(_)
            | E9Error::SsoRedirect
            | E9Error::LegacyOrInvalid
            | E9Error::ExtraAuthRequired
            | E9Error::ForcePasswordChange => {
                self.dialog = Some(DialogState::Reject {
                    message: e.to_string(),
                });
                cx.notify();
            }
            other => {
                self.login_form.error = Some(other.to_string().into());
                cx.notify();
            }
        }
    }

    /// 供界面展示的全局保活状态短文案（如「保活 2m」/「保活已关」）。
    pub fn keepalive_badge_label(&self) -> String {
        format_keepalive_badge(&self.config.keepalive)
    }

    /// 按当前全局配置启动（或重启）后台定时保活循环。
    fn start_keepalive_loop(&mut self, cx: &mut Context<Self>) {
        self.keepalive_gen += 1;
        if !self.config.keepalive.enabled {
            return;
        }
        let gen = self.keepalive_gen;
        let interval_secs = self.config.keepalive.clamped_interval_secs();

        enum KeepaliveEvent {
            Healthy(String),
            ReloggedIn(String, String, e9_core::Account),
            Degraded(String, String),
            Expired(String, String, bool),
        }

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(interval_secs))
                .await;

            let snapshot = this
                .update(cx, |view, _| {
                    if view.keepalive_gen != gen || !view.config.keepalive.enabled {
                        return None;
                    }
                    let targets: Vec<(Environment, OaClient)> = view
                        .config
                        .environments
                        .iter()
                        .filter_map(|env| {
                            if view.busy_envs.contains(&env.id) {
                                return None;
                            }
                            let session = view.sessions.get(&env.id)?;
                            session.account.as_ref()?;
                            Some((env.clone(), session.engine.client.clone()))
                        })
                        .collect();
                    Some((
                        Arc::clone(&view.secrets),
                        Arc::clone(&view.relogin),
                        targets,
                    ))
                })
                .ok()
                .flatten();

            let Some((secrets, relogin, targets)) = snapshot else {
                break;
            };
            if targets.is_empty() {
                continue;
            }

            let events = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::new();
                    for (env, client) in targets {
                        match session::keepalive_client(&client, env.system_kind, &env.id, &secrets)
                        {
                            Ok(()) => {
                                tracing::debug!(env_id = %env.id, "会话保活成功");
                                out.push(KeepaliveEvent::Healthy(env.id));
                            }
                            Err(E9Error::SessionExpired) => {
                                // 会话已失效：若无验证码则尝试自动静默重登；有验证码则直接交由用户手动处理。
                                match relogin.try_relogin_once(&env, &client, &secrets) {
                                    SilentReloginOutcome::Ok(account) => {
                                        tracing::info!(
                                            env_id = %env.id,
                                            "保活检测到会话失效，已无验证码自动静默重登成功"
                                        );
                                        out.push(KeepaliveEvent::ReloggedIn(
                                            env.id, env.name, account,
                                        ));
                                    }
                                    SilentReloginOutcome::TransientError(te) => {
                                        tracing::debug!(
                                            env_id = %env.id,
                                            error = %te,
                                            "自动静默重登遇到临时连接异常，标记为连接异常等待下轮重试"
                                        );
                                        out.push(KeepaliveEvent::Degraded(
                                            env.id,
                                            short_conn_error(&te),
                                        ));
                                    }
                                    SilentReloginOutcome::NeedCaptcha => {
                                        out.push(KeepaliveEvent::Expired(env.id, env.name, true));
                                    }
                                    SilentReloginOutcome::NeedManualLogin(_) => {
                                        out.push(KeepaliveEvent::Expired(env.id, env.name, false));
                                    }
                                }
                            }
                            Err(e) if session::is_transient_error(&e) => {
                                // 服务器重启/超时/断网/5xx：标记为「连接异常」，不清理登录态。
                                tracing::debug!(
                                    env_id = %env.id,
                                    error = %e,
                                    "会话保活连接异常，标记为连接异常等待恢复"
                                );
                                out.push(KeepaliveEvent::Degraded(env.id, short_conn_error(&e)));
                            }
                            Err(e) => {
                                tracing::debug!(
                                    env_id = %env.id,
                                    error = %e,
                                    "会话保活请求失败（忽略）"
                                );
                            }
                        }
                    }
                    out
                })
                .await;

            if events.is_empty() {
                continue;
            }
            let updated = this
                .update(cx, |view, cx| {
                    if view.keepalive_gen != gen {
                        return;
                    }
                    for ev in events {
                        match ev {
                            KeepaliveEvent::Healthy(env_id) => {
                                view.mcp_registry.clear_degraded(&env_id);
                            }
                            KeepaliveEvent::ReloggedIn(env_id, env_name, account) => {
                                if let Some(session) = view.sessions.get_mut(&env_id) {
                                    session.account = Some(account);
                                }
                                view.sync_mcp_env(&env_id);
                                tracing::info!(env_id = %env_id, env_name = %env_name, "环境已自动恢复连接");
                            }
                            KeepaliveEvent::Degraded(env_id, reason) => {
                                if view.is_env_connected(&env_id) {
                                    view.mcp_registry.mark_degraded(&env_id, reason);
                                }
                            }
                            KeepaliveEvent::Expired(env_id, env_name, need_captcha) => {
                                view.handle_keepalive_expired(env_id, env_name, need_captcha, cx);
                            }
                        }
                    }
                    cx.notify();
                })
                .is_ok();
            if !updated {
                break;
            }
        })
        .detach();
    }

    /// 保活检测到某个环境已退出登录且无法自动重登：发送 Windows 系统通知并清理该环境会话。
    fn handle_keepalive_expired(
        &mut self,
        env_id: String,
        env_name: String,
        need_captcha: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.is_env_connected(&env_id) {
            return;
        }
        tracing::warn!(env_id = %env_id, need_captcha, "保活检测到会话已退出登录");
        let notify_body = if need_captcha {
            format!("环境「{env_name}」登录状态已失效且需要验证码，请手动重新登录。")
        } else {
            format!("环境「{env_name}」登录状态已失效，请重新登录。")
        };
        crate::tray::notify("OA 会话已退出登录", &notify_body);

        let is_active = self.active_env.as_deref() == Some(env_id.as_str());
        if is_active && self.mode == Mode::Main {
            self.start_session_expired(env_id, cx);
            return;
        }

        self.cached_accounts.remove(&env_id);
        self.mcp_registry.remove(&env_id);
        if let Some(session) = self.sessions.get_mut(&env_id) {
            session.account = None;
            session.engine.client.jar.clear();
        }
        let secrets = Arc::clone(&self.secrets);
        let id_for_del = env_id.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = secrets.delete(&id_for_del, SecretKind::Cookies) {
                    tracing::warn!(error = %e, "清理失效会话 Cookie 失败");
                }
            })
            .detach();
        if is_active {
            self.login_form.error = Some(notify_body.into());
        }
        cx.notify();
    }

    /// 打开全局会话保活设置弹窗。
    pub fn open_keepalive_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = &self.config.keepalive;
        let minutes_text = format_keepalive_minutes_input(cfg.clamped_interval_secs());
        let minutes = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如：2")
                .default_value(minutes_text)
        });
        self.keepalive_editor = Some(KeepaliveEditorState {
            enabled: cfg.enabled,
            minutes,
            error: None,
        });
        cx.notify();
    }

    /// 切换全局保活开关。
    pub fn on_keepalive_toggle(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(editor) = self.keepalive_editor.as_mut() {
            editor.enabled = enabled;
            editor.error = None;
            cx.notify();
        }
    }

    /// 点击保活间隔快捷按钮（填入对应分钟数）。
    pub fn on_keepalive_preset(
        &mut self,
        minutes: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.keepalive_editor.as_mut() {
            editor.enabled = true;
            editor.error = None;
            let val = minutes.to_string();
            editor
                .minutes
                .update(cx, |state, cx| state.set_value(val, window, cx));
            cx.notify();
        }
    }

    /// 取消全局保活设置。
    pub fn on_keepalive_cancel(&mut self, cx: &mut Context<Self>) {
        self.keepalive_editor = None;
        cx.notify();
    }

    /// 校验并保存全局保活设置，立即重启保活定时器。
    pub fn on_keepalive_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.keepalive_editor.as_ref() else {
            return;
        };
        let enabled = editor.enabled;
        let raw_minutes = editor.minutes.read(cx).value().to_string();
        let interval_secs = match parse_keepalive_minutes(&raw_minutes) {
            Ok(secs) => secs,
            Err(msg) => {
                if let Some(editor) = self.keepalive_editor.as_mut() {
                    editor.error = Some(msg.into());
                }
                cx.notify();
                return;
            }
        };

        self.config.keepalive = KeepaliveConfig {
            enabled,
            interval_secs,
        };
        self.keepalive_editor = None;
        self.start_keepalive_loop(cx);

        let cfg = self.config.clone();
        self.run_env_core(
            "__config__",
            cx,
            move |_| (None, config::save(&cfg)),
            |view, result, cx| {
                if let Err(e) = result {
                    view.login_form.notice = Some(format!("保活配置保存失败：{e}").into());
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// 任意 401：清账号/jar/Cookie 条目（保留密码预填），回登录表单，不自动重登。
    fn start_session_expired(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.cached_accounts.remove(&env_id);
        self.mcp_registry.remove(&env_id);
        let secrets = Arc::clone(&self.secrets);
        self.run_env_core(
            &env_id,
            cx,
            move |session| {
                let session = session.map(|mut session| {
                    session::on_session_expired(&secrets, &mut session);
                    session
                });
                (session, ())
            },
            |view, _, cx| {
                view.query.reset_all();
                view.mode = Mode::Login;
                view.login_form.reset_session_state();
                view.login_form.error = Some(E9Error::SessionExpired.to_string().into());
                cx.notify();
            },
        );
    }

    /// 冷却倒计时：每秒后台 timer → 前台刷新剩余秒数；到期/换环境/环境删除即停。
    fn start_cooldown_ticker(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.cooldown_gen += 1;
        let gen = self.cooldown_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = this
                .update(cx, |view, cx| {
                    if view.cooldown_gen != gen
                        || view.active_env.as_deref() != Some(env_id.as_str())
                    {
                        return false;
                    }
                    // 在途操作期间会话被取出：跳过本 tick，不视为冷却结束。
                    if view.is_busy(&env_id) {
                        return true;
                    }
                    let Some(session) = view.sessions.get(&env_id) else {
                        return false;
                    };
                    match session.engine.cooldown_remaining() {
                        Some(remaining) => {
                            view.login_form.cooldown_secs = Some(ceil_secs(remaining));
                            cx.notify();
                            true
                        }
                        None => {
                            view.login_form.cooldown_secs = None;
                            view.login_form.failures = 0;
                            view.login_form.notice = Some("冷却已结束，可以重新登录。".into());
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    /// 在多环境登录页选中某个环境卡片（不自动退出其他已登录环境）。
    pub fn on_select_login_env(&mut self, env_id: String, cx: &mut Context<Self>) {
        if self.active_env.as_deref() == Some(env_id.as_str()) {
            return;
        }
        if self.offline_snapshots.contains_key(&env_id) {
            self.active_env = Some(env_id);
            self.login_form.reset_session_state();
            cx.notify();
            return;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        self.active_env = Some(env_id.clone());
        self.config.last_active = Some(env_id.clone());
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        self.login_form.reset_session_state();
        self.login_form.pending_account = Some(env.login_id.clone());
        self.login_form.pending_password = Some(String::new());
        if !self.is_env_connected(&env_id) && !self.is_busy(&env_id) {
            self.start_startup(env, cx);
        } else {
            cx.notify();
        }
    }

    /// 切换环境：已有登录会话直接展示；否则对该环境跑启动检查。
    pub fn on_env_switch(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.query.reset_all();
        if self.is_busy(&env_id) {
            self.login_form.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        self.active_env = Some(env_id.clone());
        self.config.last_active = Some(env_id.clone());
        let cfg = self.config.clone();
        self.persist_config(cfg, cx);
        self.login_form.reset_session_state();
        self.login_form.pending_account = Some(env.login_id.clone());
        self.login_form.pending_password = Some(String::new());
        if self
            .sessions
            .get(&env_id)
            .is_some_and(|session| session.account.is_some())
        {
            self.mode = Mode::Main;
            cx.notify();
            return;
        }
        self.start_startup(env, cx);
    }

    /// 打开新增环境弹窗并预选归属客户。
    pub fn open_env_editor_for_customer(
        &mut self,
        customer_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_env_editor_inner(None, Some(customer_id), window, cx);
    }

    /// 打开环境编辑器（None = 新增；Some = 编辑）。
    pub fn open_env_editor(
        &mut self,
        editing: Option<Environment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preset_customer = editing.as_ref().and_then(|e| e.customer_id.clone());
        self.open_env_editor_inner(editing, preset_customer, window, cx);
    }

    fn open_env_editor_inner(
        &mut self,
        editing: Option<Environment>,
        customer_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (editing_id, system_kind, name, base_url, login_id) = match &editing {
            Some(env) => (
                Some(env.id.clone()),
                env.system_kind,
                env.name.clone(),
                env.base_url.clone(),
                env.login_id.clone(),
            ),
            None => (
                None,
                SystemKind::E9,
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("环境名称（如：生产 OA）")
                .default_value(name)
        });
        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://oa.example.com:8080")
                .default_value(base_url)
        });
        let login_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("登录账号")
                .default_value(login_id)
        });
        self.env_editor = Some(EnvEditorState {
            editing_id,
            system_kind,
            customer_id,
            name: name_input,
            base_url: url_input,
            login_id: login_input,
            error: None,
        });
        cx.notify();
    }

    /// 切换环境编辑器中的系统版本（E9 / E10）。
    pub fn on_env_editor_set_kind(&mut self, kind: SystemKind, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.env_editor {
            editor.system_kind = kind;
            cx.notify();
        }
    }

    /// 切换环境编辑器中的归属客户卡片。
    pub fn on_env_editor_set_customer(
        &mut self,
        customer_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.env_editor {
            editor.customer_id = customer_id;
            cx.notify();
        }
    }

    /// 保存环境（新增/编辑）：validate_base_url 校验 → 后台原子写 config。
    pub fn on_env_editor_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.env_editor else {
            return;
        };
        let name = editor.name.read(cx).value().trim().to_string();
        let base_raw = editor.base_url.read(cx).value().trim().to_string();
        let login_id = editor.login_id.read(cx).value().trim().to_string();
        let system_kind = editor.system_kind;
        let customer_id = editor.customer_id.clone();
        let editing_id = editor.editing_id.clone();
        if name.is_empty() {
            if let Some(editor) = &mut self.env_editor {
                editor.error = Some("请填写环境名称。".into());
            }
            cx.notify();
            return;
        }
        if let Err(e) = config::validate_base_url(&base_raw) {
            if let Some(editor) = &mut self.env_editor {
                editor.error = Some(e.to_string().into());
            }
            cx.notify();
            return;
        }
        let base_url = base_raw.trim_end_matches('/').to_string();
        let (env, is_new, base_changed) = match &editing_id {
            Some(id) => {
                let Some(mut env) = self.env_by_id(id).cloned() else {
                    return;
                };
                let base_changed = env.base_url != base_url;
                env.name = name;
                env.system_kind = system_kind;
                env.base_url = base_url;
                env.login_id = login_id;
                env.customer_id = customer_id;
                if base_changed {
                    // 地址变更：旧指纹不再适用（安全默认回到严格校验）。
                    env.trusted_fingerprint = None;
                }
                (env, false, base_changed)
            }
            None => (
                Environment {
                    id: uuid::Uuid::new_v4().to_string(),
                    name,
                    system_kind,
                    base_url,
                    login_id,
                    trusted_fingerprint: None,
                    customer_id,
                },
                true,
                true,
            ),
        };
        let mut cfg = self.config.clone();
        if is_new {
            cfg.environments.push(env.clone());
        } else if let Some(target) = cfg.environments.iter_mut().find(|e| e.id == env.id) {
            *target = env.clone();
        }
        let cfg_for_done = cfg.clone();
        let env_for_done = env.clone();
        let env_id = env.id.clone();
        // 配置管理流：on_done 须始终应用 config 并关闭编辑器（豁免陈旧性守卫）。
        self.run_env_core_always(
            &env_id,
            cx,
            move |session| {
                let result = config::save(&cfg);
                // 新建或地址变更：丢弃旧会话（客户端指向旧配置）。
                let keep = if base_changed { None } else { session };
                (keep, result)
            },
            move |view, result, cx| match result {
                Ok(()) => {
                    view.config = cfg_for_done;
                    view.mcp_registry
                        .set_environments(view.config.environments.clone());
                    view.env_editor = None;
                    let becomes_active = view.active_env.is_none() && is_new;
                    if becomes_active {
                        view.active_env = Some(env_for_done.id.clone());
                        view.config.last_active = Some(env_for_done.id.clone());
                        let cfg = view.config.clone();
                        view.persist_config(cfg, cx);
                    }
                    let is_active = view.active_env.as_deref() == Some(env_for_done.id.as_str());
                    if base_changed || is_new {
                        view.sessions.remove(&env_for_done.id);
                        view.cached_accounts.remove(&env_for_done.id);
                        view.mcp_registry.remove(&env_for_done.id);
                        if is_active {
                            view.start_startup(env_for_done, cx);
                        }
                    } else {
                        view.sync_mcp_env(&env_for_done.id);
                        if is_active {
                            view.login_form.pending_account = Some(env_for_done.login_id.clone());
                        }
                    }
                    cx.notify();
                }
                Err(e) => {
                    if let Some(editor) = &mut view.env_editor {
                        editor.error = Some(e.to_string().into());
                    }
                    cx.notify();
                }
            },
        );
    }

    /// 取消环境编辑。
    pub fn on_env_editor_cancel(&mut self, cx: &mut Context<Self>) {
        self.env_editor = None;
        cx.notify();
    }

    /// 请求删除环境：弹确认对话框（明示清凭证）。
    pub fn on_delete_request(&mut self, env_id: String, cx: &mut Context<Self>) {
        let Some(env) = self.env_by_id(&env_id) else {
            return;
        };
        self.dialog = Some(DialogState::DeleteEnv {
            env_id,
            name: env.name.clone(),
        });
        cx.notify();
    }

    /// 确认删除：config 移除 + 两条钥匙串条目删除 + 会话移除。
    pub fn on_delete_confirm(&mut self, env_id: String, cx: &mut Context<Self>) {
        self.dialog = None;
        let mut cfg = self.config.clone();
        cfg.environments.retain(|e| e.id != env_id);
        if cfg.last_active.as_deref() == Some(env_id.as_str()) {
            cfg.last_active = cfg.environments.first().map(|e| e.id.clone());
        }
        let cfg_for_done = cfg.clone();
        let secrets = Arc::clone(&self.secrets);
        let id_for_work = env_id.clone();
        let id_for_call = env_id.clone();
        // 配置管理流：on_done 须始终应用 config 移除（豁免陈旧性守卫）。
        self.run_env_core_always(
            &id_for_call,
            cx,
            move |_session| {
                // 会话直接丢弃（closure 不返回即从 map 移除）。
                let saved = config::save(&cfg);
                let deleted_password = secrets.delete(&id_for_work, SecretKind::Password);
                let deleted_cookies = secrets.delete(&id_for_work, SecretKind::Cookies);
                (None, saved.and(deleted_password).and(deleted_cookies))
            },
            move |view, result, cx| {
                view.config = cfg_for_done;
                view.mcp_registry
                    .set_environments(view.config.environments.clone());
                view.sessions.remove(&env_id);
                view.cached_accounts.remove(&env_id);
                view.mcp_registry.remove(&env_id);
                if let Err(e) = result {
                    view.login_form.notice =
                        Some(format!("环境已删除，但清理时出现问题：{e}").into());
                }
                if view.active_env.as_deref() == Some(env_id.as_str()) {
                    view.query.reset_all();
                    view.active_env = view.config.last_active.clone();
                    view.login_form.reset_session_state();
                    if let Some(env) = view.active_env_clone() {
                        view.start_startup(env, cx);
                    } else {
                        view.mode = Mode::Login;
                        view.login_form.pending_account = Some(String::new());
                        view.login_form.pending_password = Some(String::new());
                    }
                }
                cx.notify();
            },
        );
    }

    /// 关闭一般对话框（拒绝提示「知道了」/删除取消等）。
    pub fn on_dialog_close(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    /// 复制服务器地址到剪贴板（拒绝提示里引导用户去 OA 原页面）。
    pub fn on_copy_address(&mut self, address: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(address));
        self.login_form.notice = Some("服务器地址已复制到剪贴板。".into());
        cx.notify();
    }

    // ───────────────────────── 查询工作台（tech-design §5.8） ─────────────────────────

    /// 复制源码查看器中的完整代码到剪贴板。
    pub fn on_copy_code_preview(&mut self, code: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(code));
        self.query.status_text = Some("完整源码已复制到剪贴板 ✓".into());
        cx.notify();
    }

    /// 打开「账号信息」视图。
    pub fn on_query_open_account(&mut self, cx: &mut Context<Self>) {
        self.query.active_view = QueryView::Account;
        cx.notify();
    }

    /// 展开/收起侧边栏分类。
    pub fn on_query_select_category(&mut self, cat: Category, cx: &mut Context<Self>) {
        self.query.toggle_category(cat);
        cx.notify();
    }

    /// 选择查询条目：打开条目并执行首次查询（清除钻取返回栈）。
    pub fn on_query_item_select(
        &mut self,
        item_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        self.query.back_stack.clear();
        self.query.breadcrumb = vec![item.category.title().to_string(), item.title.to_string()];
        self.open_query_item(item, Vec::new(), None, window, cx);
    }

    /// 选择 Select 筛选值（同步选项选中标记）。
    pub fn on_query_select_value(
        &mut self,
        param_index: usize,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let Some(param) = self.query.params.get_mut(param_index) else {
            return;
        };
        let selected = value.clone();
        param.value = value;
        for opt in &mut param.options {
            opt.selected = opt.key == selected;
        }
        cx.notify();
    }

    /// 选择 E10 查询条目：构建参数输入框并按需自动查询（清除钻取返回栈）。
    pub fn on_e10_item_select(
        &mut self,
        ep_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ep) = e9_core::e10::find_endpoint(&ep_id) else {
            return;
        };
        self.query.back_stack.clear();
        self.query.breadcrumb = vec!["E10 查询".to_string(), ep.title.to_string()];
        self.open_e10_item(ep, Vec::new(), None, window, cx);
    }

    /// 打开 E10 查询条目（公共路径：支持侧边栏直选、钻取与返回上级）。
    fn open_e10_item(
        &mut self,
        ep: &'static e9_core::e10::E10Endpoint,
        filters: Vec<(String, String)>,
        push_back: Option<QueryBackEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query.reset_result();
        self.query.active_view = QueryView::Query;
        self.query.active_item = Some(ep.id.to_string());
        if let Some(entry) = push_back {
            self.query.back_stack.push(entry);
        }
        self.query
            .set_param_inputs(ep.params, &filters, window, cx);
        self.query.last_filters = filters.clone();
        // 若存在必填参数且尚未填值，则先展示输入框等待用户填写后再点「查询」
        let missing_required = ep.params.iter().any(|p| {
            p.required
                && filters
                    .iter()
                    .find(|(k, _)| k == p.key)
                    .map(|(_, v)| v.trim().is_empty())
                    .unwrap_or(p.default.is_empty())
        });
        if missing_required {
            self.query.status_text = Some("请先填写上方必填参数后点击「查询」。".into());
            cx.notify();
            return;
        }
        self.run_e10_query(ep, filters, cx);
    }

    /// 异步执行 E10 参数化查询（兼容离线快照回放）。
    fn run_e10_query(
        &mut self,
        ep: &'static e9_core::e10::E10Endpoint,
        filters: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(env_id) = self.active_env.clone() else {
            return;
        };
        if let Some(snap) = self.offline_snapshots.get(&env_id).cloned() {
            self.query.last_filters = filters;
            self.query.loading = false;
            self.query.status_text = None;
            match snap.query_e10(ep.id) {
                Ok(val) => {
                    self.query.error = None;
                    self.query.raw_json = Some(e9_core::e10::clean_for_ai(&val));
                    if let Some((cols, rows)) = e9_core::e10::extract_table(&val) {
                        let is_empty = rows.is_empty();
                        self.query.total = Some(rows.len() as u64);
                        self.query.columns = cols;
                        self.query.rows = rows;
                        self.query.show_json = is_empty;
                        self.query.json_is_row = false;
                    } else {
                        self.query.show_json = true;
                        self.query.json_is_row = false;
                    }
                }
                Err(e) => {
                    self.query.error = Some(e.to_string().into());
                }
            }
            cx.notify();
            return;
        }
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            self.query.error = Some("当前 E10 环境尚未登录，请先登录。".into());
            cx.notify();
            return;
        };
        self.query.last_filters = filters.clone();
        self.query.loading = true;
        self.query.status_text = Some("正在异步查询 E10 接口…".into());
        self.query.error = None;
        cx.notify();

        let Some(env) = self.env_by_id(&env_id).cloned() else {
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let relogin = Arc::clone(&self.relogin);
        let env_id_for_done = env_id.clone();
        let ep_id_str = ep.id;
        cx.spawn(async move |this, cx| {
            let (result, relogged_account) = cx
                .background_executor()
                .spawn(async move {
                    session::execute_with_auto_relogin(&env, &client, &secrets, &relogin, |c| {
                        e9_core::e10::execute_with_params(c, ep, &filters)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(acc) = relogged_account {
                    if let Some(session) = view.sessions.get_mut(&env_id_for_done) {
                        session.account = Some(acc);
                    }
                    view.sync_mcp_env(&env_id_for_done);
                }
                match &result {
                    Ok(_) => view.mcp_registry.clear_degraded(&env_id_for_done),
                    Err(e) if session::is_transient_error(e) => {
                        view.mcp_registry
                            .mark_degraded(&env_id_for_done, short_conn_error(e));
                    }
                    Err(_) => {}
                }
                if view.active_env.as_deref() != Some(env_id_for_done.as_str())
                    || view.query.active_item.as_deref() != Some(ep_id_str)
                {
                    cx.notify();
                    return;
                }
                view.query.loading = false;
                view.query.status_text = None;
                match result {
                    Ok(val) => {
                        view.query.error = None;
                        view.query.raw_json = Some(e9_core::e10::clean_for_ai(&val));
                        if let Some((cols, rows)) = e9_core::e10::extract_table(&val) {
                            let is_empty = rows.is_empty();
                            view.query.total = Some(rows.len() as u64);
                            view.query.columns = cols;
                            view.query.rows = rows;
                            view.query.show_json = is_empty;
                            view.query.json_is_row = false;
                        } else {
                            let is_code_view = matches!(ep_id_str, "e10.ecode.code" | "e10.form.js");
                            view.query.show_json = !is_code_view;
                            view.query.json_is_row = false;
                        }
                    }
                    Err(E9Error::SessionExpired) => {
                        view.start_session_expired(env_id_for_done, cx);
                    }
                    Err(e) => {
                        view.query.error = Some(e.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 提交查询：收集全部筛选输入，重新首查（page=1、data_key=None）。
    pub fn on_query_submit(&mut self, cx: &mut Context<Self>) {
        let Some(item_id) = self.query.active_item.clone() else {
            return;
        };
        if self
            .active_env_clone()
            .is_some_and(|e| e.system_kind == SystemKind::E10)
        {
            if let Some(ep) = e9_core::e10::find_endpoint(&item_id) {
                let filters = self.query.collect_filters(cx);
                self.run_e10_query(ep, filters, cx);
            }
            return;
        }
        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        let filters = self.query.collect_filters(cx);
        let page_size = self.query.page_size;
        self.run_query(item.id, filters, 1, page_size, None, true, cx);
    }

    /// 重置筛选输入为默认值后重新提交。
    pub fn on_query_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for param in &mut self.query.params {
            match param.kind {
                ParamKind::Select => {
                    let value = if !param.default.is_empty()
                        && param.options.iter().any(|o| o.key == param.default)
                    {
                        param.default.clone()
                    } else {
                        String::new()
                    };
                    for opt in &mut param.options {
                        opt.selected = opt.key == value;
                    }
                    param.value = value;
                }
                ParamKind::Text | ParamKind::Number => {
                    let default = param.default.clone();
                    if let Some(input) = param.input.as_ref() {
                        input.update(cx, |state, cx| {
                            state.set_value(default.clone(), window, cx);
                        });
                    }
                    param.value = default;
                }
            }
        }
        self.on_query_submit(cx);
    }

    /// 翻页（仅 WeaTable：复用 data_key 与 last_filters）。
    pub fn on_query_page(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.query.data_key.is_none() {
            return;
        }
        let Some(item_id) = self.query.active_item.clone() else {
            return;
        };
        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        let filters = self.query.last_filters.clone();
        let page_size = self.query.page_size;
        let data_key = self.query.data_key.clone();
        self.run_query(
            item.id,
            filters,
            page.max(1),
            page_size,
            data_key,
            false,
            cx,
        );
    }

    /// 切换每页条数（夹取到 10/20/50/100）并按新条数重新首查。
    pub fn on_query_page_size(&mut self, size: u32, cx: &mut Context<Self>) {
        const ALLOWED: [u32; 4] = [10, 20, 50, 100];
        let size = ALLOWED
            .iter()
            .copied()
            .min_by_key(|allowed| allowed.abs_diff(size))
            .unwrap_or(20);
        self.query.page_size = size;
        let Some(item_id) = self.query.active_item.clone() else {
            cx.notify();
            return;
        };
        let Some(item) = e9_core::query::find(&item_id) else {
            cx.notify();
            return;
        };
        let filters = self.query.last_filters.clone();
        self.run_query(item.id, filters, 1, size, None, false, cx);
    }

    /// 选中结果行：显示选中行详情 JSON。
    pub fn on_query_select_row(&mut self, row_index: usize, cx: &mut Context<Self>) {
        if row_index >= self.query.rows.len() {
            return;
        }
        self.query.selected_row = Some(row_index);
        self.query.show_json = true;
        self.query.json_is_row = true;
        cx.notify();
    }

    /// 切换「原始 JSON」面板（展示整包响应）；再次点击关闭。
    pub fn on_query_toggle_raw_json(&mut self, cx: &mut Context<Self>) {
        // 等价于 !(show_json && !json_is_row)：当前显示整包时点击关闭，否则切到整包。
        let show = !self.query.show_json || self.query.json_is_row;
        if show {
            self.query.json_is_row = false;
        }
        self.query.show_json = show;
        cx.notify();
    }

    /// 关闭右侧 JSON 面板。
    pub fn on_query_close_json(&mut self, cx: &mut Context<Self>) {
        self.query.show_json = false;
        cx.notify();
    }

    /// 钻取到目标条目：按当前条目声明解析参数并压入返回栈（同时支持 E9 与 E10）。
    pub fn on_query_drill(
        &mut self,
        target_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item_id) = self.query.active_item.clone() else {
            return;
        };
        let Some(row_index) = self.query.selected_row else {
            return;
        };
        let Some(row) = self.query.rows.get(row_index) else {
            return;
        };

        // E10 钻取路径
        if let Some(ep) = e9_core::e10::find_endpoint(&item_id) {
            let Some(drill) = ep.drills.iter().find(|d| d.target == target_id.as_str()) else {
                return;
            };
            let filters =
                e9_core::query::resolve_drill_params(drill, &row.raw, &self.query.last_filters);
            let Some(target_ep) = e9_core::e10::find_endpoint(&target_id) else {
                return;
            };
            let back = QueryBackEntry {
                item_id: ep.id.to_string(),
                title: ep.title.to_string(),
                filters: self.query.last_filters.clone(),
            };
            self.open_e10_item(target_ep, filters, Some(back), window, cx);
            self.query.breadcrumb.push(target_ep.title.to_string());
            return;
        }

        let Some(item) = e9_core::query::find(&item_id) else {
            return;
        };
        let Some(drill) = item.drills.iter().find(|d| d.target == target_id.as_str()) else {
            return;
        };
        let filters =
            e9_core::query::resolve_drill_params(drill, &row.raw, &self.query.last_filters);
        let Some(target) = e9_core::query::find(&target_id) else {
            return;
        };
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let back = QueryBackEntry {
            item_id: item.id.to_string(),
            title: item.title.to_string(),
            filters: self.query.last_filters.clone(),
        };
        self.open_query_item(target, filters, Some(back), window, cx);
        self.query.breadcrumb.push(target.title.to_string());
    }

    /// 返回钻取上一级：恢复其筛选并重新执行（同时支持 E9 与 E10）。
    pub fn on_query_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let Some(entry) = self.query.back_stack.pop() else {
            return;
        };
        if let Some(ep) = e9_core::e10::find_endpoint(&entry.item_id) {
            self.open_e10_item(ep, entry.filters, None, window, cx);
            self.query.breadcrumb.pop();
            if self.query.breadcrumb.is_empty() {
                self.query.breadcrumb.push(entry.title);
            }
            return;
        }
        let Some(item) = e9_core::query::find(&entry.item_id) else {
            return;
        };
        self.open_query_item(item, entry.filters, None, window, cx);
        self.query.breadcrumb.pop();
        // 面包屑为空时以返回条目的标题兜底，保证头部路径始终可读。
        if self.query.breadcrumb.is_empty() {
            self.query.breadcrumb.push(entry.title);
        }
    }

    /// 打开查询条目（公共路径）：busy 检查 → 清结果 → 建筛选输入 → 首查。
    fn open_query_item(
        &mut self,
        item: &'static QueryItem,
        filters: Vec<(String, String)>,
        push_back: Option<QueryBackEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_busy() {
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        self.query.reset_result();
        self.query.active_view = QueryView::Query;
        self.query.active_item = Some(item.id.to_string());
        if let Some(entry) = push_back {
            self.query.back_stack.push(entry);
        }
        self.query
            .set_param_inputs(item.params, &filters, window, cx);
        self.run_query(item.id, filters, 1, 20, None, true, cx);
        cx.notify();
    }

    /// 统一执行查询：经 `run_env_core` 后台调用 `e9_core::query::execute`。
    // 参数列表由 tech-design §5.8 固定（item/filters/page/page_size/data_key/reset_last）。
    #[allow(clippy::too_many_arguments)]
    fn run_query(
        &mut self,
        item_id: &'static str,
        filters: Vec<(String, String)>,
        page: u32,
        page_size: u32,
        data_key: Option<String>,
        reset_last: bool,
        cx: &mut Context<Self>,
    ) {
        self.query.loading = true;
        self.query.status_text = Some("正在查询…".into());
        self.query.error = None;
        let Some(env_id) = self.active_env.clone() else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("当前没有可用的 OA 环境，请先选择环境并登录。".into());
            cx.notify();
            return;
        };
        if self.is_busy(&env_id) {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some(E9Error::Busy.to_string().into());
            cx.notify();
            return;
        }
        let Some(item) = e9_core::query::find(item_id) else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("查询条目不存在，请重新选择。".into());
            cx.notify();
            return;
        };
        if let Some(snap) = self.offline_snapshots.get(&env_id).cloned() {
            if reset_last {
                self.query.last_filters = filters;
                self.query.page_size = page_size;
            }
            let res = snap.query_e9(item_id);
            self.apply_query_outcome(item_id, page.max(1), res, cx);
            cx.notify();
            return;
        }
        let Some(client) = self
            .sessions
            .get(&env_id)
            .filter(|s| s.account.is_some())
            .map(|s| s.engine.client.clone())
        else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("当前环境尚未登录，请先登录。".into());
            cx.notify();
            return;
        };
        if reset_last {
            self.query.last_filters = filters.clone();
            self.query.page_size = page_size;
        }
        let Some(env) = self.env_by_id(&env_id).cloned() else {
            self.query.loading = false;
            self.query.status_text = None;
            self.query.error = Some("当前没有可用的 OA 环境，请先选择环境并登录。".into());
            cx.notify();
            return;
        };
        let secrets = Arc::clone(&self.secrets);
        let relogin = Arc::clone(&self.relogin);
        let page = page.max(1);
        let env_id_for_done = env_id.clone();
        cx.notify();
        // 只读查询直接复用 OaClient::clone() 在后台线程异步执行，不移出 sessions、
        // 不阻塞 UI、不影响其他环境或顶部环境切换标签；内置无验证码静默重登与单次重试。
        cx.spawn(async move |this, cx| {
            let (result, relogged_account) = cx
                .background_executor()
                .spawn(async move {
                    session::execute_with_auto_relogin(&env, &client, &secrets, &relogin, |c| {
                        let request = e9_core::query::ExecuteRequest {
                            item,
                            filters: &filters,
                            page,
                            page_size: Some(page_size),
                            data_key: data_key.as_deref(),
                        };
                        e9_core::query::execute(c, &request)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(acc) = relogged_account {
                    if let Some(session) = view.sessions.get_mut(&env_id_for_done) {
                        session.account = Some(acc);
                    }
                    view.sync_mcp_env(&env_id_for_done);
                }
                match &result {
                    Ok(_) => view.mcp_registry.clear_degraded(&env_id_for_done),
                    Err(e) if session::is_transient_error(e) => {
                        view.mcp_registry
                            .mark_degraded(&env_id_for_done, short_conn_error(e));
                    }
                    Err(_) => {}
                }
                if view.active_env.as_deref() == Some(env_id_for_done.as_str()) {
                    view.apply_query_outcome(item_id, page, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 应用查询结果：校验 active_item 防旧响应覆盖；401 → 回登录态；其他错写 error。
    fn apply_query_outcome(
        &mut self,
        item_id: &'static str,
        page: u32,
        result: e9_core::Result<QueryOutcome>,
        cx: &mut Context<Self>,
    ) {
        if self.query.active_item.as_deref() != Some(item_id) {
            return;
        }
        self.query.loading = false;
        self.query.status_text = None;
        match result {
            Ok(outcome) => {
                self.query.error = None;
                self.query.columns = outcome.columns;
                self.query.rows = outcome.rows;
                self.query.total = outcome.total;
                self.query.page = if outcome.page == 0 {
                    page
                } else {
                    outcome.page
                };
                self.query.page_size = outcome.page_size;
                self.query.data_key = outcome.data_key;
                self.query.raw_json = Some(outcome.raw);
                self.query.selected_row = None;
                self.query.show_json = false;
                self.query.json_is_row = false;
                if !outcome.conditions.is_empty() {
                    // 条件元数据按组返回；工作台 pending_conditions 只保存字段清单（§5.7/§5.8）。
                    let fields: Vec<e9_core::query::ConditionField> = outcome
                        .conditions
                        .into_iter()
                        .flat_map(|group| group.fields)
                        .collect();
                    self.query.apply_conditions(fields);
                }
            }
            Err(E9Error::SessionExpired) => {
                if let Some(env_id) = self.active_env.clone() {
                    self.start_session_expired(env_id, cx);
                } else {
                    self.query.error = Some(E9Error::SessionExpired.to_string().into());
                }
            }
            Err(other) => {
                self.query.error = Some(other.to_string().into());
            }
        }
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
#[path = "app_state_tests.rs"]
mod app_state_tests;
