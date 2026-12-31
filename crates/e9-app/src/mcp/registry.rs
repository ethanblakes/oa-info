//! MCP 连接注册表、静默重登、业务数据审批队列与代码仓认证。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

use e9_core::config::{BusinessDataPermissions, CustomerCard, Environment};
use e9_core::e10;
use e9_core::git::{self, GitCreds, GitError};
use e9_core::query::BusinessDataScope;
use e9_core::secrets::{SecretKind, SecretStore};
use e9_core::session::{self, ReloginCoordinator};
use e9_core::snapshot::OfflineSnapshot;
use e9_core::svn::{self, SvnCreds, SvnError};
use e9_core::{E9Error, OaClient};
use serde_json::{json, Value};

/// 单次业务数据审批等待超时时间（秒）。
const APPROVAL_WAIT_TIMEOUT_SECS: u64 = 120;

#[derive(Clone)]
pub enum ConnectionBackend {
    Live(OaClient),
    Offline(Arc<OfflineSnapshot>),
}

/// 共享给 MCP 服务的单个已登录环境（或离线快照）连接。
#[derive(Clone)]
pub struct LiveConnection {
    /// 环境 ID（离线快照为 `offline:<snapshot_id>`）。
    pub env_id: String,
    /// 环境名称（如「生产 OA」或「生产 OA [离线]」）。
    pub name: String,
    /// 系统版本（"E9" 或 "E10"）。
    pub system_kind: String,
    /// 服务器地址（不含凭证）。
    pub base_url: String,
    /// 当前登录用户名（离线快照为导出时间提示）。
    pub username: String,
    /// 部门名称。
    pub deptname: String,
    /// 关联的客户卡片 ID（可选）。
    pub customer_id: Option<String>,
    /// 实时客户端或离线快照后端。
    pub backend: ConnectionBackend,
}

impl LiveConnection {
    /// 从已加载的离线快照构造只读 MCP 连接。
    pub fn from_offline(snap: Arc<OfflineSnapshot>) -> Self {
        Self {
            env_id: snap.env_id.clone(),
            name: snap.display_name(),
            system_kind: snap.manifest.system_kind.as_str().to_string(),
            base_url: snap.manifest.base_url.clone(),
            username: format!("离线快照 · {}", snap.manifest.exported_at_display),
            deptname: snap
                .manifest
                .tenant_name
                .clone()
                .unwrap_or_else(|| "只读离线包".to_string()),
            customer_id: None,
            backend: ConnectionBackend::Offline(snap),
        }
    }
}


/// 待桌面端用户确认的业务数据审批请求类型。
#[derive(Debug, Clone)]
pub enum BusinessApprovalKind {
    /// 单次业务数据查询请求（未开启免询问时每次调用都弹出；同意仅放行当次）。
    SingleCall {
        tool_name: String,
        scope: BusinessDataScope,
        env_name: String,
        summary: String,
        params_preview: String,
    },
    /// AI 请求开启某项业务数据免询问权限（必须经用户 5 秒倒计时 + 免责声明确认）。
    EnableScope {
        scope: BusinessDataScope,
        reason: String,
    },
}

/// UI 侧可见的待审批请求快照。
#[derive(Debug, Clone)]
pub struct BusinessApprovalTicket {
    pub id: u64,
    pub kind: BusinessApprovalKind,
}

/// 代码仓类型（用于统一桌面端认证弹窗文案与钥匙串存储类型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoAuthKind {
    Svn,
    Git,
}

/// UI 侧可见的代码仓（SVN / Git HTTP）账号密码认证请求快照。
#[derive(Debug, Clone)]
pub struct SvnAuthTicket {
    pub id: u64,
    pub kind: RepoAuthKind,
    pub customer_name: String,
    pub svn_url: String,
}

/// 桌面端用户提交的 SVN 认证结果（None 表示取消）。
#[derive(Debug, Clone)]
pub struct SvnAuthSubmission {
    pub creds: SvnCreds,
    pub save: bool,
}

struct PendingSvnAuth {
    id: u64,
    ticket: SvnAuthTicket,
    result: Arc<(Mutex<Option<Option<SvnAuthSubmission>>>, Condvar)>,
}

struct PendingBusinessApproval {
    id: u64,
    kind: BusinessApprovalKind,
    decision: Arc<(Mutex<Option<bool>>, Condvar)>,
}

/// 线程安全的 MCP 连接与客户卡片注册表（由 RootView 实时同步）。
#[derive(Clone)]
pub struct McpRegistry {
    inner: Arc<RwLock<HashMap<String, LiveConnection>>>,
    customers: Arc<RwLock<Vec<CustomerCard>>>,
    environments: Arc<RwLock<Vec<Environment>>>,
    /// 连接异常原因表（env_id -> 简短异常文案；存在即表示该环境处于「连接异常」态）。
    degraded: Arc<RwLock<HashMap<String, String>>>,
    /// E10 环境的可切换租户缓存（env_id -> 租户列表，与桌面端共享）。
    e10_tenants: Arc<RwLock<HashMap<String, Vec<e10::E10Tenant>>>>,
    /// 钥匙串句柄（用于 MCP 侧无验证码静默重登与 SVN 凭证读取）。
    secrets: Arc<RwLock<Option<Arc<SecretStore>>>>,
    /// 跨线程共享的静默重登协调器（单飞锁 + 防锁号熔断）。
    relogin: Arc<ReloginCoordinator>,
    /// 是否允许 MCP 执行写入操作（新增/挂载/启停 Action、保存表单 JS）。
    write_enabled: Arc<AtomicBool>,
    /// 是否允许 MCP 读取 E9 二开/系统日志（`/log/...`、`/weaver/...`；默认关闭）。
    log_read_enabled: Arc<AtomicBool>,
    /// 业务数据免询问权限开关（默认全部关闭；仅可由桌面端用户经 5 秒倒计时与免责声明确认后开启）。
    business_perms: Arc<RwLock<BusinessDataPermissions>>,
    /// 待桌面端用户审批的业务数据请求队列。
    pending_approvals: Arc<Mutex<VecDeque<PendingBusinessApproval>>>,
    /// 待桌面端用户输入账号密码的 SVN 认证队列。
    pending_svn_auths: Arc<Mutex<VecDeque<PendingSvnAuth>>>,
    /// 审批单号递增序列。
    next_approval_id: Arc<AtomicU64>,
    /// 事件驱动唤醒 UI 审批监听任务（替代 200ms 永久轮询）。
    ui_wakeup_tx: async_channel::Sender<()>,
    ui_wakeup_rx: async_channel::Receiver<()>,
}

impl Default for McpRegistry {
    fn default() -> Self {
        let (ui_wakeup_tx, ui_wakeup_rx) = async_channel::bounded(4);
        Self {
            inner: Arc::default(),
            customers: Arc::default(),
            environments: Arc::default(),
            degraded: Arc::default(),
            e10_tenants: Arc::default(),
            secrets: Arc::default(),
            relogin: Arc::default(),
            write_enabled: Arc::default(),
            log_read_enabled: Arc::default(),
            business_perms: Arc::default(),
            pending_approvals: Arc::default(),
            pending_svn_auths: Arc::default(),
            next_approval_id: Arc::default(),
            ui_wakeup_tx,
            ui_wakeup_rx,
        }
    }
}

/// 将临时连接错误转为紧凑的中文状态提示。
pub fn short_conn_error(err: &E9Error) -> String {
    match err {
        E9Error::Timeout => "连接超时".to_string(),
        E9Error::Network => "无法连接服务器".to_string(),
        E9Error::HttpStatus(code) => format!("服务器异常 HTTP {code}"),
        other => other.to_string(),
    }
}

impl McpRegistry {
    /// 创建空注册表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 获取 UI 审批队列的事件唤醒接收端（空闲时零轮询）。
    pub fn ui_wakeup_receiver(&self) -> async_channel::Receiver<()> {
        self.ui_wakeup_rx.clone()
    }

    /// 非阻塞通知 UI 检查审批与代码仓认证队列（队列满时自动合并通知）。
    pub(super) fn notify_ui_wakeup(&self) {
        let _ = self.ui_wakeup_tx.try_send(());
    }

    /// 注入钥匙串句柄（由 RootView 启动时设置）。
    pub fn set_secrets(&self, secrets: Arc<SecretStore>) {
        if let Ok(mut g) = self.secrets.write() {
            *g = Some(secrets);
        }
    }

    /// 设置是否允许 MCP 执行写入操作。
    pub fn set_write_enabled(&self, enabled: bool) {
        self.write_enabled.store(enabled, Ordering::Relaxed);
    }

    /// 当前是否允许 MCP 执行写入操作。
    pub fn is_write_enabled(&self) -> bool {
        self.write_enabled.load(Ordering::Relaxed)
    }

    /// 校验写入权限，未开启时返回明确中文提示。
    pub(super) fn ensure_write_allowed(&self) -> Result<(), String> {
        if !self.is_write_enabled() {
            return Err(
                "当前已关闭 MCP 写入权限（只读模式），请在 oa-info 桌面端开启「允许 MCP 写入」后再操作。"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// 设置是否允许 MCP 读取 E9 二开/系统日志。
    pub fn set_log_read_enabled(&self, enabled: bool) {
        self.log_read_enabled.store(enabled, Ordering::Relaxed);
    }

    /// 当前是否允许 MCP 读取 E9 二开/系统日志。
    pub fn is_log_read_enabled(&self) -> bool {
        self.log_read_enabled.load(Ordering::Relaxed)
    }

    /// 校验 E9 日志读取权限，未开启时返回明确中文提示。
    pub(super) fn ensure_log_read_allowed(&self) -> Result<(), String> {
        if !self.is_log_read_enabled() {
            return Err(
                "当前已关闭「E9 二开与系统日志读取权限」（默认关闭）。请在 oa-info 桌面端「设置 → AI 与 MCP 权限」中手动开启后再调用日志工具。"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// 统一解析代码仓库目标（自动兼容 Git 与 SVN，默认优先 Git，无 Git 自动回退 SVN）。
    pub(super) fn resolve_repo_target(
        &self,
        args: &Value,
    ) -> Result<(RepoAuthKind, String, String, String), String> {
        let backend = args
            .get("backend")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "auto".to_string());
        if let Some(raw_url) = args
            .get("repo_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let kind = match backend.as_str() {
                "git" => RepoAuthKind::Git,
                "svn" => RepoAuthKind::Svn,
                _ => {
                    let lower = raw_url.to_ascii_lowercase();
                    if lower.starts_with("svn://")
                        || lower.starts_with("svn+ssh://")
                        || lower.contains("/svn/")
                    {
                        RepoAuthKind::Svn
                    } else {
                        RepoAuthKind::Git
                    }
                }
            };
            return Ok((kind, raw_url.to_string(), raw_url.to_string(), raw_url.to_string()));
        }
        if args
            .get("git_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some()
        {
            let (ckey, cname, url) = self.resolve_git_target(args)?;
            return Ok((RepoAuthKind::Git, ckey, cname, url));
        }
        if args
            .get("svn_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some()
        {
            let (ckey, cname, url) = self.resolve_svn_target(args)?;
            return Ok((RepoAuthKind::Svn, ckey, cname, url));
        }
        match backend.as_str() {
            "git" => {
                let (ckey, cname, url) = self.resolve_git_target(args)?;
                Ok((RepoAuthKind::Git, ckey, cname, url))
            }
            "svn" => {
                let (ckey, cname, url) = self.resolve_svn_target(args)?;
                Ok((RepoAuthKind::Svn, ckey, cname, url))
            }
            _ => {
                if let Ok((ckey, cname, url)) = self.resolve_git_target(args) {
                    return Ok((RepoAuthKind::Git, ckey, cname, url));
                }
                if let Ok((ckey, cname, url)) = self.resolve_svn_target(args) {
                    return Ok((RepoAuthKind::Svn, ckey, cname, url));
                }
                Err("未找到该客户或环境配置的 Git / SVN 仓库地址，请在「客户与代码仓」中填写，或直接传入 repo_url。".to_string())
            }
        }
    }

    /// 解析用于日志读取的在线 E9 连接（仅支持在线 E9 环境）。
    pub(super) fn resolve_live_e9_for_log(&self, env_id: Option<&str>) -> Result<(String, String, OaClient), String> {
        self.ensure_log_read_allowed()?;
        let conn = self.resolve(env_id)?;
        if !conn.system_kind.eq_ignore_ascii_case("E9") {
            return Err(format!(
                "环境「{}」为 {} 系统，当前日志获取工具仅支持泛微 E9。",
                conn.name, conn.system_kind
            ));
        }
        match conn.backend {
            ConnectionBackend::Live(client) => Ok((conn.env_id, conn.name, client)),
            ConnectionBackend::Offline(_) => Err(format!(
                "环境「{}」为离线快照，无法在线获取服务器日志文件，请指定已登录的在线 E9 环境。",
                conn.name
            )),
        }
    }

    /// 同步业务数据免询问权限配置（由桌面端加载或确认修改后调用）。
    pub fn set_business_data_permissions(&self, perms: BusinessDataPermissions) {
        if let Ok(mut g) = self.business_perms.write() {
            *g = perms;
        }
    }

    /// 读取当前业务数据免询问权限配置。
    pub fn business_data_permissions(&self) -> BusinessDataPermissions {
        self.business_perms
            .read()
            .map(|g| *g)
            .unwrap_or_default()
    }

    /// 桌面端轮询队首待审批请求（不移除，直到用户点击同意/拒绝）。
    pub fn peek_pending_approval(&self) -> Option<BusinessApprovalTicket> {
        self.pending_approvals
            .lock()
            .ok()
            .and_then(|q| {
                q.front().map(|item| BusinessApprovalTicket {
                    id: item.id,
                    kind: item.kind.clone(),
                })
            })
    }

    /// 桌面端完成审批并唤醒等待中的 MCP 线程。
    pub fn resolve_pending_approval(&self, id: u64, approved: bool) {
        let popped = self.pending_approvals.lock().ok().and_then(|mut q| {
            let pos = q.iter().position(|item| item.id == id)?;
            q.remove(pos)
        });
        if let Some(item) = popped {
            let (lock, cvar) = &*item.decision;
            if let Ok(mut g) = lock.lock() {
                *g = Some(approved);
                cvar.notify_all();
            }
            self.notify_ui_wakeup();
        }
    }

    /// 入队审批请求、拉起主窗口并阻塞等待用户决策（最长 120 秒）。
    pub(super) fn wait_for_user_approval(&self, kind: BusinessApprovalKind, notify_body: &str) -> Result<bool, String> {
        let id = self.next_approval_id.fetch_add(1, Ordering::SeqCst) + 1;
        let decision = Arc::new((Mutex::new(None::<bool>), Condvar::new()));
        {
            let mut q = self
                .pending_approvals
                .lock()
                .map_err(|_| "业务数据审批队列不可用".to_string())?;
            q.push_back(PendingBusinessApproval {
                id,
                kind,
                decision: Arc::clone(&decision),
            });
        }
        self.notify_ui_wakeup();

        crate::tray::notify("智能体请求访问 OA 业务数据", notify_body);
        crate::tray::bring_main_window_to_front();

        let (lock, cvar) = &*decision;
        let mut guard = lock
            .lock()
            .map_err(|_| "业务数据审批状态读取失败".to_string())?;
        let timeout = Duration::from_secs(APPROVAL_WAIT_TIMEOUT_SECS);
        while guard.is_none() {
            let (g, wait_res) = cvar
                .wait_timeout(guard, timeout)
                .map_err(|_| "业务数据审批等待中断".to_string())?;
            guard = g;
            if wait_res.timed_out() {
                break;
            }
        }
        let result = *guard;
        drop(guard);

        if result.is_none() {
            // 超时清理队列项
            if let Ok(mut q) = self.pending_approvals.lock() {
                if let Some(pos) = q.iter().position(|item| item.id == id) {
                    q.remove(pos);
                }
            }
            self.notify_ui_wakeup();
            return Err(format!(
                "等待用户在 oa-info 桌面端确认超时（{APPROVAL_WAIT_TIMEOUT_SECS} 秒），本次业务数据访问已取消。"
            ));
        }

        Ok(result.unwrap_or(false))
    }

    /// 校验并审批单次业务数据调用：
    /// - 若该分类已在桌面端手动开启免询问，则直接放行；
    /// - 否则每次调用都在桌面端弹出审批框，仅用户同意后放行当次调用。
    pub(super) fn authorize_business_data_call(
        &self,
        scope: BusinessDataScope,
        tool_name: &str,
        env_name: &str,
        summary: &str,
        params_preview: String,
    ) -> Result<(), String> {
        if self.business_data_permissions().is_enabled(scope) {
            return Ok(());
        }
        let notify_body = format!("环境「{env_name}」· {summary}，请在窗口中确认是否放行本次查询。");
        let approved = self.wait_for_user_approval(
            BusinessApprovalKind::SingleCall {
                tool_name: tool_name.to_string(),
                scope,
                env_name: env_name.to_string(),
                summary: summary.to_string(),
                params_preview,
            },
            &notify_body,
        )?;
        if approved {
            Ok(())
        } else {
            Err(format!(
                "用户已拒绝本次业务数据访问请求（{} · {}）。请勿绕过或重复静默重试。",
                scope.title(),
                summary
            ))
        }
    }

    /// AI 通过 MCP 请求开启某项业务数据免询问权限：
    /// 不会直接开启，而是在桌面端弹出含 5 秒倒计时与免责声明的确认框由用户决定。
    pub(super) fn request_enable_business_data_scope(
        &self,
        scope: BusinessDataScope,
        reason: String,
    ) -> Result<bool, String> {
        if self.business_data_permissions().is_enabled(scope) {
            return Ok(true);
        }
        let notify_body = format!(
            "智能体请求开启「{}」免询问权限，请在桌面端阅读免责声明并确认。",
            scope.title()
        );
        self.wait_for_user_approval(
            BusinessApprovalKind::EnableScope { scope, reason },
            &notify_body,
        )
    }

    /// 桌面端轮询队首待认证的 SVN 凭证请求。
    pub fn peek_pending_svn_auth(&self) -> Option<SvnAuthTicket> {
        self.pending_svn_auths
            .lock()
            .ok()
            .and_then(|q| q.front().map(|item| item.ticket.clone()))
    }

    /// 桌面端提交或取消 SVN 账号密码认证并唤醒等待中的 MCP 线程。
    pub fn resolve_pending_svn_auth(&self, id: u64, submission: Option<SvnAuthSubmission>) {
        let popped = self.pending_svn_auths.lock().ok().and_then(|mut q| {
            let pos = q.iter().position(|item| item.id == id)?;
            q.remove(pos)
        });
        if let Some(item) = popped {
            let (lock, cvar) = &*item.result;
            if let Ok(mut g) = lock.lock() {
                *g = Some(submission);
                cvar.notify_all();
            }
            self.notify_ui_wakeup();
        }
    }

    /// 根据参数解析目标 SVN 仓库信息：支持传 `svn_url`、`customer`（ID 或名称）或 `env_id`（自动反查关联客户卡片）。
    pub(super) fn resolve_svn_target(&self, args: &Value) -> Result<(String, String, String), String> {
        if let Some(raw_url) = args
            .get("svn_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let key = format!("svn_url:{}", raw_url.trim_end_matches('/'));
            return Ok((key, "自定义 SVN 仓库".to_string(), raw_url.to_string()));
        }

        let customers = self.list_customers();
        if let Some(cust_q) = args
            .get("customer")
            .or_else(|| args.get("customer_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let found = customers
                .iter()
                .find(|c| c.id == cust_q || c.name == cust_q)
                .or_else(|| {
                    let q_lower = cust_q.to_lowercase();
                    customers
                        .iter()
                        .find(|c| c.name.to_lowercase().contains(&q_lower))
                })
                .ok_or_else(|| {
                    format!("未找到客户「{cust_q}」。请先调用 e9_list_customers 查看已维护的客户卡片与 SVN 地址。")
                })?;
            let url = found.svn_url.trim();
            if url.is_empty() {
                return Err(format!("客户「{}」的卡片未填写 SVN 地址。", found.name));
            }
            return Ok((found.id.clone(), found.name.clone(), url.to_string()));
        }

        let env_id = args.get("env_id").and_then(Value::as_str);
        if let Ok(conn) = self.resolve(env_id) {
            if let Some(cid) = conn.customer_id.as_deref() {
                if let Some(c) = customers.iter().find(|card| card.id == cid) {
                    let url = c.svn_url.trim();
                    if !url.is_empty() {
                        return Ok((c.id.clone(), c.name.clone(), url.to_string()));
                    }
                    return Err(format!(
                        "环境「{}」关联的客户「{}」未填写 SVN 地址。",
                        conn.name, c.name
                    ));
                }
            }
            return Err(format!(
                "环境「{}」尚未关联客户卡片或未配置 SVN 地址；请传入 customer（客户名/ID）或 svn_url。",
                conn.name
            ));
        }

        // 若未指定任何参数且恰好只有一个配了 SVN 的客户卡片，自动选用它
        let svn_customers: Vec<&CustomerCard> = customers
            .iter()
            .filter(|c| !c.svn_url.trim().is_empty())
            .collect();
        if svn_customers.len() == 1 {
            let c = svn_customers[0];
            return Ok((c.id.clone(), c.name.clone(), c.svn_url.trim().to_string()));
        }

        Err("请传入 customer（客户名称或 ID）、env_id 或 svn_url 指定要查询的 SVN 仓库。可先调用 e9_list_customers 查看。".to_string())
    }

    pub(super) fn load_saved_svn_creds(&self, customer_key: &str) -> Option<SvnCreds> {
        let secrets = self.secrets.read().ok()?.clone()?;
        let raw = secrets.get(customer_key, SecretKind::SvnAuth).ok()??;
        serde_json::from_str::<SvnCreds>(&raw).ok()
    }

    pub(super) fn save_svn_creds(&self, customer_key: &str, creds: &SvnCreds) {
        if let Some(secrets) = self.secrets.read().ok().and_then(|g| g.clone()) {
            if let Ok(json_str) = serde_json::to_string(creds) {
                let _ = secrets.set(customer_key, SecretKind::SvnAuth, &json_str);
            }
        }
    }

    pub(super) fn wait_for_repo_auth(
        &self,
        kind: RepoAuthKind,
        customer_name: &str,
        repo_url: &str,
    ) -> Result<SvnAuthSubmission, String> {
        let id = self.next_approval_id.fetch_add(1, Ordering::SeqCst) + 1;
        let result = Arc::new((Mutex::new(None::<Option<SvnAuthSubmission>>), Condvar::new()));
        let ticket = SvnAuthTicket {
            id,
            kind,
            customer_name: customer_name.to_string(),
            svn_url: repo_url.to_string(),
        };
        {
            let mut q = self
                .pending_svn_auths
                .lock()
                .map_err(|_| "代码仓认证队列不可用".to_string())?;
            q.push_back(PendingSvnAuth {
                id,
                ticket,
                result: Arc::clone(&result),
            });
        }
        self.notify_ui_wakeup();

        let (toast_title, toast_body) = match kind {
            RepoAuthKind::Svn => (
                "SVN 仓库需要账号密码验证",
                format!("智能体正在读取「{customer_name}」的 SVN 代码，请在桌面端输入 SVN 账号密码。"),
            ),
            RepoAuthKind::Git => (
                "Git 仓库需要账号 / Token 验证",
                format!("智能体正在读取「{customer_name}」的 Git 代码，请在桌面端输入 Git 账号与密码/Token。"),
            ),
        };
        crate::tray::notify(toast_title, &toast_body);
        crate::tray::bring_main_window_to_front();

        let (lock, cvar) = &*result;
        let mut guard = lock
            .lock()
            .map_err(|_| "代码仓认证状态读取失败".to_string())?;
        let timeout = Duration::from_secs(APPROVAL_WAIT_TIMEOUT_SECS);
        while guard.is_none() {
            let (g, wait_res) = cvar
                .wait_timeout(guard, timeout)
                .map_err(|_| "代码仓认证等待中断".to_string())?;
            guard = g;
            if wait_res.timed_out() {
                break;
            }
        }
        let outcome = guard.take();
        drop(guard);

        let kind_label = match kind {
            RepoAuthKind::Svn => "SVN",
            RepoAuthKind::Git => "Git",
        };
        match outcome {
            Some(Some(sub)) => Ok(sub),
            Some(None) => Err(format!(
                "用户已取消「{customer_name}」的 {kind_label} 账号密码验证。"
            )),
            None => {
                if let Ok(mut q) = self.pending_svn_auths.lock() {
                    if let Some(pos) = q.iter().position(|item| item.id == id) {
                        q.remove(pos);
                    }
                }
                self.notify_ui_wakeup();
                Err(format!(
                    "等待用户在桌面端输入 {kind_label} 认证凭证超时（{APPROVAL_WAIT_TIMEOUT_SECS} 秒）。"
                ))
            }
        }
    }

    /// 执行只读 SVN 操作：优先复用已保存钥匙串凭证或小乌龟本地缓存；认证失败时自动弹窗请求用户输入并可选保存。
    pub(super) fn run_svn_with_auth<T>(
        &self,
        customer_key: &str,
        customer_name: &str,
        svn_url: &str,
        mut op: impl FnMut(Option<&SvnCreds>) -> svn::SvnResult<T>,
    ) -> Result<T, String> {
        let saved = self.load_saved_svn_creds(customer_key);
        match op(saved.as_ref()) {
            Ok(val) => Ok(val),
            Err(SvnError::AuthRequired(_)) => {
                let sub = self.wait_for_repo_auth(RepoAuthKind::Svn, customer_name, svn_url)?;
                match op(Some(&sub.creds)) {
                    Ok(val) => {
                        if sub.save {
                            self.save_svn_creds(customer_key, &sub.creds);
                        }
                        Ok(val)
                    }
                    Err(SvnError::AuthRequired(e2)) => {
                        Err(format!("SVN 账号或密码验证失败，请核对后重试：{e2}"))
                    }
                    Err(other) => Err(format!("SVN 查询失败：{other}")),
                }
            }
            Err(other) => Err(format!("SVN 查询失败：{other}")),
        }
    }

    /// 根据参数解析目标 Git 仓库信息：支持传 `git_url`、`customer`（ID 或名称）或 `env_id`（自动反查关联客户卡片）。
    pub(super) fn resolve_git_target(&self, args: &Value) -> Result<(String, String, String), String> {
        if let Some(raw_url) = args
            .get("git_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let key = format!("git_url:{}", raw_url.trim_end_matches('/'));
            return Ok((key, "自定义 Git 仓库".to_string(), raw_url.to_string()));
        }

        let customers = self.list_customers();
        if let Some(cust_q) = args
            .get("customer")
            .or_else(|| args.get("customer_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let found = customers
                .iter()
                .find(|c| c.id == cust_q || c.name == cust_q)
                .or_else(|| {
                    let q_lower = cust_q.to_lowercase();
                    customers
                        .iter()
                        .find(|c| c.name.to_lowercase().contains(&q_lower))
                })
                .ok_or_else(|| {
                    format!("未找到客户「{cust_q}」。请先调用 e9_list_customers 查看已维护的客户卡片与 Git 地址。")
                })?;
            let url = found.git_url.trim();
            if url.is_empty() {
                return Err(format!("客户「{}」的卡片未填写 Git 地址。", found.name));
            }
            return Ok((found.id.clone(), found.name.clone(), url.to_string()));
        }

        let env_id = args.get("env_id").and_then(Value::as_str);
        if let Ok(conn) = self.resolve(env_id) {
            if let Some(cid) = conn.customer_id.as_deref() {
                if let Some(c) = customers.iter().find(|card| card.id == cid) {
                    let url = c.git_url.trim();
                    if !url.is_empty() {
                        return Ok((c.id.clone(), c.name.clone(), url.to_string()));
                    }
                    return Err(format!(
                        "环境「{}」关联的客户「{}」未填写 Git 地址。",
                        conn.name, c.name
                    ));
                }
            }
            return Err(format!(
                "环境「{}」尚未关联客户卡片或未配置 Git 地址；请传入 customer（客户名/ID）或 git_url。",
                conn.name
            ));
        }

        let git_customers: Vec<&CustomerCard> = customers
            .iter()
            .filter(|c| !c.git_url.trim().is_empty())
            .collect();
        if git_customers.len() == 1 {
            let c = git_customers[0];
            return Ok((c.id.clone(), c.name.clone(), c.git_url.trim().to_string()));
        }

        Err("请传入 customer（客户名称或 ID）、env_id 或 git_url 指定要查询的 Git 仓库。可先调用 e9_list_customers 查看。".to_string())
    }

    pub(super) fn load_saved_git_creds(&self, customer_key: &str) -> Option<GitCreds> {
        let secrets = self.secrets.read().ok()?.clone()?;
        let raw = secrets.get(customer_key, SecretKind::GitAuth).ok()??;
        serde_json::from_str::<GitCreds>(&raw).ok()
    }

    pub(super) fn save_git_creds(&self, customer_key: &str, creds: &GitCreds) {
        if let Some(secrets) = self.secrets.read().ok().and_then(|g| g.clone()) {
            if let Ok(json_str) = serde_json::to_string(creds) {
                let _ = secrets.set(customer_key, SecretKind::GitAuth, &json_str);
            }
        }
    }

    /// 执行只读 Git 操作：SSH 自动复用本机密钥；HTTP(S) 优先复用钥匙串或 GCM，失败时弹窗请求账号/Token。
    pub(super) fn run_git_with_auth<T>(
        &self,
        customer_key: &str,
        customer_name: &str,
        git_url: &str,
        mut op: impl FnMut(Option<&GitCreds>) -> git::GitResult<T>,
    ) -> Result<T, String> {
        let saved = self.load_saved_git_creds(customer_key);
        match op(saved.as_ref()) {
            Ok(val) => Ok(val),
            Err(GitError::AuthRequired(_)) => {
                let sub = self.wait_for_repo_auth(RepoAuthKind::Git, customer_name, git_url)?;
                let git_creds = GitCreds {
                    username: sub.creds.username,
                    password: sub.creds.password,
                };
                match op(Some(&git_creds)) {
                    Ok(val) => {
                        if sub.save {
                            self.save_git_creds(customer_key, &git_creds);
                        }
                        Ok(val)
                    }
                    Err(GitError::AuthRequired(e2)) => {
                        Err(format!("Git 账号或密码/Token 验证失败，请核对后重试：{e2}"))
                    }
                    Err(other) => Err(format!("Git 查询失败：{other}")),
                }
            }
            Err(other) => Err(format!("Git 查询失败：{other}")),
        }
    }

    /// 获取共享的静默重登协调器（供 RootView 复用）。
    pub fn relogin_coordinator(&self) -> Arc<ReloginCoordinator> {
        Arc::clone(&self.relogin)
    }

    /// 标记环境处于「连接异常」状态（服务器重启超时/断网/5xx）。
    pub fn mark_degraded(&self, env_id: &str, reason: String) {
        if let Ok(mut map) = self.degraded.write() {
            map.insert(env_id.to_string(), reason);
        }
    }

    /// 清除环境的「连接异常」状态。
    pub fn clear_degraded(&self, env_id: &str) {
        if let Ok(mut map) = self.degraded.write() {
            map.remove(env_id);
        }
    }

    /// 查询环境当前的「连接异常」原因（None 表示连接正常）。
    pub fn degraded_reason(&self, env_id: &str) -> Option<String> {
        self.degraded
            .read()
            .ok()
            .and_then(|map| map.get(env_id).cloned())
    }

    /// 缓存指定 E10 环境的租户列表。
    pub fn set_e10_tenants(&self, env_id: &str, tenants: Vec<e10::E10Tenant>) {
        if let Ok(mut map) = self.e10_tenants.write() {
            map.insert(env_id.to_string(), tenants);
        }
    }

    /// 读取指定 E10 环境的租户列表缓存。
    pub fn get_e10_tenants(&self, env_id: &str) -> Vec<e10::E10Tenant> {
        self.e10_tenants
            .read()
            .ok()
            .and_then(|map| map.get(env_id).cloned())
            .unwrap_or_default()
    }

    /// 读取指定 E10 环境当前所在租户。
    pub fn current_e10_tenant(&self, env_id: &str) -> Option<e10::E10Tenant> {
        self.get_e10_tenants(env_id)
            .into_iter()
            .find(|t| t.current)
    }

    /// 持久化指定环境最新的 Cookie jar 到钥匙串（切租户后调用）。
    pub(super) fn persist_cookies(&self, env_id: &str, client: &OaClient) {
        if let Some(secrets) = self.secrets.read().ok().and_then(|g| g.clone()) {
            let json = client.jar.export_json();
            if let Err(e) = secrets.set(env_id, SecretKind::Cookies, &json) {
                tracing::warn!(env_id = %env_id, error = %e, "切租户后持久化 Cookie 失败");
            }
        }
    }

    /// 同步客户卡片列表（非敏感信息）。
    pub fn set_customers(&self, list: Vec<CustomerCard>) {
        if let Ok(mut g) = self.customers.write() {
            *g = list;
        }
    }

    /// 读取客户卡片列表。
    pub fn list_customers(&self) -> Vec<CustomerCard> {
        self.customers
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// 同步全部已配置环境（含未登录环境，用于客户与环境 1:N 关联查询）。
    pub fn set_environments(&self, list: Vec<Environment>) {
        if let Ok(mut g) = self.environments.write() {
            *g = list;
        }
    }

    /// 读取全部已配置环境。
    pub fn list_environments(&self) -> Vec<Environment> {
        self.environments
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// 判断某个环境当前是否在线连接。
    pub fn is_connected(&self, env_id: &str) -> bool {
        self.inner
            .read()
            .map(|m| m.contains_key(env_id))
            .unwrap_or(false)
    }

    /// 登记或更新一个已登录连接。
    pub fn upsert(&self, conn: LiveConnection) {
        self.clear_degraded(&conn.env_id);
        if let Ok(mut map) = self.inner.write() {
            map.insert(conn.env_id.clone(), conn);
        }
    }

    /// 移除指定环境的连接（登出 / 会话失效 / 删除环境）。
    pub fn remove(&self, env_id: &str) {
        self.clear_degraded(env_id);
        if let Ok(mut map) = self.e10_tenants.write() {
            map.remove(env_id);
        }
        if let Ok(mut map) = self.inner.write() {
            map.remove(env_id);
        }
    }

    /// 在 MCP 工具调用中执行 OA 请求：内置「会话失效二次确认 + 无验证码静默重登 + 单次自动重试」
    /// 与「连接异常」状态同步。
    pub(super) fn run_with_relogin<T>(
        &self,
        conn: &LiveConnection,
        mut op: impl FnMut(&OaClient) -> e9_core::Result<T>,
    ) -> e9_core::Result<T> {
        let ConnectionBackend::Live(ref client) = conn.backend else {
            return Err(E9Error::query_failed(
                "当前连接为离线快照，不支持该实时接口调用。",
            ));
        };
        let env = self
            .environments
            .read()
            .ok()
            .and_then(|list| list.iter().find(|e| e.id == conn.env_id).cloned());
        let secrets = self.secrets.read().ok().and_then(|g| g.clone());

        let (result, relogged_account) = match (env, secrets) {
            (Some(env), Some(secrets)) => session::execute_with_auto_relogin(
                &env,
                client,
                &secrets,
                &self.relogin,
                op,
            ),
            _ => (op(client), None),
        };

        if let Some(acc) = relogged_account {
            if let Ok(mut map) = self.inner.write() {
                if let Some(live) = map.get_mut(&conn.env_id) {
                    if !acc.username.is_empty() {
                        live.username = acc.username;
                    }
                    if !acc.deptname.is_empty() {
                        live.deptname = acc.deptname;
                    }
                }
            }
        }

        match &result {
            Ok(_) => {
                self.clear_degraded(&conn.env_id);
            }
            Err(E9Error::SessionExpired) => {
                self.remove(&conn.env_id);
            }
            Err(e) if session::is_transient_error(e) => {
                self.mark_degraded(&conn.env_id, short_conn_error(e));
            }
            Err(_) => {
                self.clear_degraded(&conn.env_id);
            }
        }
        result
    }

    /// 在 MCP 工具调用中执行 E10 请求：若传入 `tenant`（tenant_key/名称/employee_id）则先自动切租户，
    /// 并同步刷新租户缓存与持久化 Cookie，同时内置会话失效静默重登与单次重试。
    pub(super) fn run_e10_with_tenant<T>(
        &self,
        conn: &LiveConnection,
        tenant: Option<&str>,
        mut op: impl FnMut(&OaClient) -> e9_core::Result<T>,
    ) -> e9_core::Result<T> {
        let target_tenant = tenant.map(str::trim).filter(|s| !s.is_empty());
        let env_id = conn.env_id.clone();
        self.run_with_relogin(conn, |client| {
            if let Some(t) = target_tenant {
                let _ = e10::ensure_tenant(client, t)?;
                self.persist_cookies(&env_id, client);
                if let Ok(list) = e10::list_tenants(client) {
                    self.set_e10_tenants(&env_id, list);
                }
            }
            op(client)
        })
    }

    /// 当前有效连接数。
    pub fn count(&self) -> usize {
        self.inner.read().map(|m| m.len()).unwrap_or(0)
    }

    /// 列出全部有效连接元数据（不含 client；若关联客户卡片则附带客户及二开 SVN/Git 信息）。
    pub fn list_meta(&self) -> Vec<Value> {
        let Ok(map) = self.inner.read() else {
            return Vec::new();
        };
        let customers = self.list_customers();
        let mut list: Vec<&LiveConnection> = map.values().collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list.into_iter()
            .map(|c| {
                let customer = c
                    .customer_id
                    .as_deref()
                    .and_then(|cid| customers.iter().find(|card| card.id == cid))
                    .map(|card| {
                        json!({
                            "id": card.id,
                            "name": card.name,
                            "system_info": card.system_info,
                            "svn_url": card.svn_url,
                            "git_url": card.git_url,
                            "notes": card.notes,
                        })
                    });
                let degraded_err = self.degraded_reason(&c.env_id);
                let (mode, status) = match &c.backend {
                    ConnectionBackend::Offline(_) => ("offline_snapshot", "offline_snapshot"),
                    ConnectionBackend::Live(_) => {
                        if degraded_err.is_some() {
                            ("live", "degraded")
                        } else {
                            ("live", "connected")
                        }
                    }
                };
                let mut item = json!({
                    "env_id": c.env_id,
                    "name": c.name,
                    "system_kind": c.system_kind,
                    "base_url": c.base_url,
                    "username": c.username,
                    "deptname": c.deptname,
                    "customer_id": c.customer_id,
                    "customer": customer,
                    "mode": mode,
                    "status": status,
                });
                if let ConnectionBackend::Offline(snap) = &c.backend {
                    item["exported_at"] = Value::String(snap.manifest.exported_at_display.clone());
                    item["cached_queries"] = json!(snap.manifest.cached_queries);
                    item["cached_workflows_count"] = json!(snap.manifest.cached_workflows.len());
                    item["ecode_files_count"] = json!(snap.manifest.ecode_files_count);
                    if let (Some(tk), Some(tn)) = (
                        snap.manifest.tenant_key.as_ref(),
                        snap.manifest.tenant_name.as_ref(),
                    ) {
                        item["current_tenant"] = json!({
                            "tenant_key": tk,
                            "tenant_name": tn,
                        });
                    }
                }
                if let Some(err) = degraded_err {
                    item["error"] = Value::String(err);
                }
                if c.system_kind == "E10" {
                    let tenants = self.get_e10_tenants(&c.env_id);
                    if !tenants.is_empty() {
                        item["tenants_count"] = json!(tenants.len());
                        if let Some(cur) = tenants.into_iter().find(|t| t.current) {
                            item["current_tenant"] = json!({
                                "tenant_key": cur.tenant_key,
                                "tenant_name": cur.tenant_name,
                                "employee_id": cur.employee_id,
                            });
                        }
                    }
                }
                item
            })
            .collect()
    }

    /// 按 env_id 解析连接；若 env_id 为空且当前恰好只有一个有效连接则自动选用它。
    pub(super) fn resolve(&self, env_id: Option<&str>) -> Result<LiveConnection, String> {
        let map = self
            .inner
            .read()
            .map_err(|_| "连接注册表读取失败".to_string())?;
        if map.is_empty() {
            return Err("当前没有任何已登录的 OA 环境连接，请先在 oa-info 桌面端登录至少一个环境或导入离线快照。".to_string());
        }
        if let Some(id) = env_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(conn) = map.get(id) {
                return Ok(conn.clone());
            }
            // 容错：也支持按环境名称匹配
            if let Some(conn) = map.values().find(|c| c.name == id) {
                return Ok(conn.clone());
            }
            let available: Vec<String> = map
                .values()
                .map(|c| format!("{} (env_id={})", c.name, c.env_id))
                .collect();
            return Err(format!(
                "未找到指定的环境连接「{id}」。当前可用连接：{}",
                available.join("，")
            ));
        }
        if map.len() == 1 {
            return Ok(map.values().next().unwrap().clone());
        }
        let available: Vec<String> = map
            .values()
            .map(|c| format!("{} (env_id={})", c.name, c.env_id))
            .collect();
        Err(format!(
            "当前有多个已登录环境，请传入 env_id 指定目标环境。可用连接：{}",
            available.join("，")
        ))
    }
}

