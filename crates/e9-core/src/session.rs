//! EnvSession + B+C 启动编排 + 登出/401（tech-design §5.10）。
//!
//! 每环境一个独立 [`EnvSession`]（独立引擎与 Cookie jar，会话隔离由 UI 的
//! `HashMap<env_id, EnvSession>` 持有）；`busy` 由 UI 在后台调用前后置位，logout 检查防重入。
//!
//! B+C 启动（FR-3）：先验证钥匙串 Cookie（B），无效再尝试保存的密码自动登录（C），
//! 有验证码则停在 NeedCaptcha 等待用户输入；密码错误不循环重试。
//!
//! 安全：本层不返回、不落盘密码明文（NeedCaptcha/NeedManualLogin 的预填由 UI 从钥匙串读取）；
//! Cookie 唯一落盘通道是钥匙串；日志只含事件名与脱敏错误文案。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

use crate::captcha_ai;
use crate::config::{CaptchaAiConfig, Environment, SystemKind};
use crate::cookies::SessionJar;
use crate::e10;
use crate::error::{E9Error, Result};
use crate::http::OaClient;
use crate::login::LoginEngine;
use crate::protocol::{check_logout, get_account_list, Account, Captcha};
use crate::secrets::{SecretKind, SecretStore};
use crate::tls::TrustMode;

/// 单环境会话：引擎 + 当前账号 + 防重入标志。
pub struct EnvSession {
    /// 所属环境 id。
    pub env_id: String,
    /// 登录引擎（独立 OaClient/jar，与其他环境互不共享）。
    pub engine: LoginEngine,
    /// 已登录账号；None = 未登录/会话失效。
    pub account: Option<Account>,
    /// 上一次后台操作进行中（UI 置位；logout 据此拒绝重入）。
    pub busy: bool,
}

impl std::fmt::Debug for EnvSession {
    /// 脱敏输出：不输出账号明细。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvSession")
            .field("env_id", &self.env_id)
            .field("logged_in", &self.account.is_some())
            .field("busy", &self.busy)
            .finish()
    }
}

impl EnvSession {
    /// 按环境配置重建客户端与引擎（TLS 信任确认后 UI 调用；补充 API，见 notes）。
    ///
    /// 使用全新空 jar 与 TrustMode（按 `env.trusted_fingerprint`）；新引擎护栏计数归零，
    /// 与「冷却结束重建引擎」语义一致。调用方随后重跑 startup_check 或 prepare。
    pub fn rebuild_client(&mut self, env: &Environment) -> Result<()> {
        let client = OaClient::new(env, SessionJar::new(), trust_mode(env))?;
        self.engine = LoginEngine::new(client);
        Ok(())
    }
}

/// startup_check 的分流结果（§5.11 状态机的 core 侧输入）。
pub enum StartupOutcome {
    /// 钥匙串 Cookie 仍有效，直接进入主界面。
    SessionValid(Account),
    /// 保存的密码静默自动登录成功。
    AutoLoginOk(Account),
    /// 需要验证码：引擎已持有 pending 配置，等待用户输入后 submit。
    NeedCaptcha {
        /// 验证码图片。
        captcha: Captcha,
        /// HTTP 明文警告（与验证码可叠加）。
        plaintext_warning: bool,
    },
    /// 回登录表单并展示原因（无密码/密码错误/需确认明文警告）。
    NeedManualLogin {
        /// 可展示的原因文案（服务器 msg 或固定提示）。
        reason: String,
    },
    /// 验证码 AI 单次自动登录失败（已严格只尝试一次，绝不循环重试防锁号；UI 应弹通知并切回手动登录）。
    AutoLoginCaptchaFailed {
        /// 失败原因（识别失败或验证码/账号校验未通过）。
        reason: String,
    },
    /// 能力边界拒绝（USB Key/动态密码/非图片验证码/SM2/SSO/老版等）。
    Rejected(E9Error),
    /// 证书不受信任或指纹变更 → 走 TOFU/指纹对话框后重试。
    TlsPrompt,
    /// 网络等其他错误（UI 显示重试按钮）。
    Failed(E9Error),
}

impl std::fmt::Debug for StartupOutcome {
    /// 脱敏输出：不输出账号明细与验证码字节；reason 为可展示文案。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SessionValid(_) => f.write_str("SessionValid(<account>)"),
            Self::AutoLoginOk(_) => f.write_str("AutoLoginOk(<account>)"),
            Self::NeedCaptcha {
                plaintext_warning, ..
            } => f
                .debug_struct("NeedCaptcha")
                .field("plaintext_warning", plaintext_warning)
                .finish_non_exhaustive(),
            Self::NeedManualLogin { reason } => f
                .debug_struct("NeedManualLogin")
                .field("reason", reason)
                .finish(),
            Self::AutoLoginCaptchaFailed { reason } => f
                .debug_struct("AutoLoginCaptchaFailed")
                .field("reason", reason)
                .finish(),
            Self::Rejected(e) => f.debug_tuple("Rejected").field(e).finish(),
            Self::TlsPrompt => f.write_str("TlsPrompt"),
            Self::Failed(e) => f.debug_tuple("Failed").field(e).finish(),
        }
    }
}

/// 仅探测钥匙串中保存的 Cookie 会话是否仍有效（不做自动登录、不触发验证码/密码重试）。
///
/// 供应用启动时在后台并发检测非当前活动环境的登录状态：
/// - 有效 → 返回 `Some(EnvSession)`（已填入 `account` 并刷新持久化 Cookie）；
/// - 无 Cookie / 已失效 / 失败 → 返回 `None`（由用户在界面点击该环境重新登录）。
pub fn check_saved_session(env: &Environment, secrets: &SecretStore) -> Option<EnvSession> {
    let cookie_json = secrets.get(&env.id, SecretKind::Cookies).ok().flatten()?;
    let jar = SessionJar::import_json(&cookie_json).ok()?;
    let client = OaClient::new(env, jar, trust_mode(env)).ok()?;
    let mut session = EnvSession {
        env_id: env.id.clone(),
        engine: LoginEngine::new(client),
        account: None,
        busy: false,
    };
    match session.engine.verify_session() {
        Ok(account) => {
            persist_cookies(secrets, &session);
            session.account = Some(account);
            Some(session)
        }
        Err(_) => None,
    }
}

/// B+C 启动检查（顺序固定，tech-design §5.10）。
///
/// **签名偏差（记录）**：设计只返回 StartupOutcome，无法把持有 pending 配置的引擎交回 UI
/// （NeedCaptcha 后提交验证码找不到引擎），故返回构建好的会话。进一步地，OaClient 构建
/// 本身可能失败（地址/TLS 初始化异常），此时无法构造 EnvSession，返回 None——
/// **None 仅出现在 Failed（客户端构建失败）分支**；包括 NeedCaptcha/NeedManualLogin/
/// TlsPrompt 在内的其余分支一律 Some，UI 须保存该会话以便后续 submit/rebuild_client。
pub fn startup_check(
    env: &Environment,
    secrets: &SecretStore,
) -> (Option<EnvSession>, StartupOutcome) {
    startup_check_with_captcha_ai(env, secrets, None)
}

/// B+C 启动检查（支持可选的验证码 AI 识图单次自动登录）。
///
/// 若遇图片验证码且传入了已启用的 `captcha_ai` 配置（非明文 HTTP 警告场景）：
/// - 调用 AI 识别验证码并**严格只提交一次**登录（绝不循环重试，防锁号）；
/// - 成功返回 [`StartupOutcome::AutoLoginOk`]；
/// - 失败返回 [`StartupOutcome::AutoLoginCaptchaFailed`]，由桌面端发通知并回退手动登录。
pub fn startup_check_with_captcha_ai(
    env: &Environment,
    secrets: &SecretStore,
    captcha_ai_opt: Option<(&CaptchaAiConfig, &str)>,
) -> (Option<EnvSession>, StartupOutcome) {
    // 1. 钥匙串 Cookie → jar（无条目/读取失败按空会话处理；secrets 层内部已降级并告警）。
    let cookie_json = secrets.get(&env.id, SecretKind::Cookies).unwrap_or(None);
    let has_cookies = cookie_json.is_some();
    let jar = match cookie_json {
        Some(json) => SessionJar::import_json(&json).unwrap_or_else(|_| SessionJar::new()),
        None => SessionJar::new(),
    };

    let client = match OaClient::new(env, jar, trust_mode(env)) {
        Ok(client) => client,
        Err(e) => return (None, StartupOutcome::Failed(e)),
    };
    let mut session = EnvSession {
        env_id: env.id.clone(),
        engine: LoginEngine::new(client),
        account: None,
        busy: false,
    };

    // 2. B：已有 Cookie 先验证会话；有效则刷新持久化并直接进入。
    if has_cookies {
        match session.engine.verify_session() {
            Ok(account) => {
                persist_cookies(secrets, &session);
                session.account = Some(account.clone());
                return (Some(session), StartupOutcome::SessionValid(account));
            }
            Err(E9Error::TlsUntrusted | E9Error::FingerprintChanged) => {
                return (Some(session), StartupOutcome::TlsPrompt);
            }
            // 会话失效：继续 C（保存的密码自动登录）。
            Err(E9Error::SessionExpired) => {}
            Err(e) => return (Some(session), StartupOutcome::Failed(e)),
        }
    }

    // 3. C：取保存的密码；无密码回登录表单（密码明文不经本层返回）。
    let password = match secrets.get(&env.id, SecretKind::Password) {
        Ok(Some(p)) if !p.is_empty() => p,
        _ => {
            return (
                Some(session),
                StartupOutcome::NeedManualLogin {
                    reason: "未保存密码，请输入".to_string(),
                },
            );
        }
    };

    // 4. prepare：能力拒绝 / TLS / 其他错误分流。
    let prepared = match session.engine.prepare(&env.login_id) {
        Ok(prepared) => prepared,
        Err(e) => {
            let outcome = match e {
                E9Error::Reject(_) | E9Error::SsoRedirect | E9Error::LegacyOrInvalid => {
                    StartupOutcome::Rejected(e)
                }
                E9Error::TlsUntrusted | E9Error::FingerprintChanged => StartupOutcome::TlsPrompt,
                other => StartupOutcome::Failed(other),
            };
            return (Some(session), outcome);
        }
    };

    // 5. 有验证码：若已开启验证码 AI 识图且非 HTTP 明文警告，则严格只尝试自动登录一次；
    // 否则停在等待态，密码不落盘、不返回，UI 从钥匙串读取做内存预填。
    if let Some(captcha) = prepared.captcha {
        if !prepared.plaintext_warning {
            if let Some((ai_cfg, api_key)) = captcha_ai_opt {
                if ai_cfg.enabled
                    && !ai_cfg.base_url.trim().is_empty()
                    && !ai_cfg.model.trim().is_empty()
                    && !api_key.trim().is_empty()
                {
                    match captcha_ai::recognize_captcha(
                        ai_cfg,
                        api_key,
                        &captcha.bytes,
                        &captcha.mime,
                    ) {
                        Ok(code) if !code.trim().is_empty() => {
                            match session.engine.submit(&env.login_id, &password, code.trim()) {
                                Ok(account) => {
                                    persist_cookies(secrets, &session);
                                    session.account = Some(account.clone());
                                    return (Some(session), StartupOutcome::AutoLoginOk(account));
                                }
                                Err(E9Error::TlsUntrusted | E9Error::FingerprintChanged) => {
                                    return (Some(session), StartupOutcome::TlsPrompt);
                                }
                                Err(E9Error::Reject(r)) => {
                                    return (
                                        Some(session),
                                        StartupOutcome::Rejected(E9Error::Reject(r)),
                                    );
                                }
                                Err(e) => {
                                    return (
                                        Some(session),
                                        StartupOutcome::AutoLoginCaptchaFailed {
                                            reason: format!(
                                                "验证码自动登录失败（{e}），请手动输入验证码登录"
                                            ),
                                        },
                                    );
                                }
                            }
                        }
                        Ok(_) => {
                            return (
                                Some(session),
                                StartupOutcome::AutoLoginCaptchaFailed {
                                    reason: "验证码 AI 识别结果为空，请手动输入验证码登录"
                                        .to_string(),
                                },
                            );
                        }
                        Err(e) => {
                            return (
                                Some(session),
                                StartupOutcome::AutoLoginCaptchaFailed {
                                    reason: format!(
                                        "验证码 AI 识别失败（{e}），请手动输入验证码登录"
                                    ),
                                },
                            );
                        }
                    }
                }
            }
        }
        return (
            Some(session),
            StartupOutcome::NeedCaptcha {
                captcha,
                plaintext_warning: prepared.plaintext_warning,
            },
        );
    }

    // 6. 无验证码但 HTTP 明文：不能替用户确认警告，回登录表单由用户确认后提交。
    if prepared.plaintext_warning {
        return (
            Some(session),
            StartupOutcome::NeedManualLogin {
                reason:
                    "该服务器使用 HTTP 且未启用登录加密，密码将明文传输，请在登录表单确认后继续。"
                        .to_string(),
            },
        );
    }

    // 7. 无验证码：静默自动登录（不循环重试）。
    match session.engine.submit(&env.login_id, &password, "") {
        Ok(account) => {
            // 持久化 Cookie；密码条目原样保留（本就在钥匙串）。
            persist_cookies(secrets, &session);
            session.account = Some(account.clone());
            (Some(session), StartupOutcome::AutoLoginOk(account))
        }
        Err(e) => {
            let outcome = match e {
                E9Error::TlsUntrusted | E9Error::FingerprintChanged => StartupOutcome::TlsPrompt,
                E9Error::Reject(_) => StartupOutcome::Rejected(e),
                // 服务器判定失败/账号状态类：回登录表单展示原因，不自动重试。
                E9Error::ServerLoginFailed { .. }
                | E9Error::ForcePasswordChange
                | E9Error::ExtraAuthRequired
                | E9Error::AccountMismatch => StartupOutcome::NeedManualLogin {
                    reason: e.to_string(),
                },
                other => StartupOutcome::Failed(other),
            };
            (Some(session), outcome)
        }
    }
}

/// 退出登录（FR-5 + D4）：checkLogout best-effort，失败仍清本地；删除两条钥匙串条目。
///
/// busy 时拒绝重入（Busy）。删除密码条目是 D4 决策：否则无验证码环境重启即静默自动登录，
/// 无法满足「退出后再启动回到登录态」的验收。
pub fn logout(env: &Environment, secrets: &SecretStore, session: &mut EnvSession) -> Result<()> {
    if session.busy {
        return Err(E9Error::Busy);
    }
    // 通知服务器登出：best-effort，任何失败都忽略，本地清理照常执行。
    if let Err(e) = check_logout(&session.engine.client) {
        tracing::debug!(error = %e, "checkLogout 失败（忽略，仍清理本地会话）");
    }
    session.engine.client.jar.clear();
    // 两条条目都尽力删除（即使第一条出错也继续第二条），账号状态无条件清空。
    let cookies_deleted = secrets.delete(&env.id, SecretKind::Cookies);
    let password_deleted = secrets.delete(&env.id, SecretKind::Password);
    session.account = None;
    cookies_deleted.and(password_deleted)
}

/// 任意请求 401 后调用：清账号/jar/Cookie 条目；保留密码条目供预填，不自动重登。
pub fn on_session_expired(secrets: &SecretStore, session: &mut EnvSession) {
    session.account = None;
    session.engine.client.jar.clear();
    if let Err(e) = secrets.delete(&session.env_id, SecretKind::Cookies) {
        // secrets 层内部已降级；此处仅记录脱敏文案，不阻断回登录态。
        tracing::warn!(error = %e, "删除会话 Cookie 条目失败");
    }
}

/// 后台定时保活探测：向已登录环境发起轻量只读校验，成功时刷新持久化 Cookie。
///
/// - `Ok(())`：会话仍有效（已同步刷新后的 Cookie 到钥匙串）；
/// - `Err(E9Error::SessionExpired)`：服务端明确判定会话已退出/失效（含 2xx 返回登录 HTML）；
/// - 其他 `Err`：网络波动、超时或 5xx（服务器重启中），调用方应标为连接异常而非清理登录态。
pub fn keepalive_client(
    client: &OaClient,
    system_kind: SystemKind,
    env_id: &str,
    secrets: &SecretStore,
) -> Result<()> {
    let verify_res = match system_kind {
        SystemKind::E9 => get_account_list(client).map(|_| ()),
        SystemKind::E10 => e10::verify_session(client).map(|_| ()),
    };
    match verify_res {
        Ok(()) => {}
        // HTTP 2xx 返回非 JSON（通常是被重定向到登录页 HTML），按会话失效处理。
        Err(E9Error::InvalidJson) => return Err(E9Error::SessionExpired),
        Err(e) => return Err(e),
    }
    let json = client.jar.export_json();
    if let Err(e) = secrets.set(env_id, SecretKind::Cookies, &json) {
        tracing::warn!(error = %e, "保活刷新 Cookie 持久化失败");
    }
    Ok(())
}

/// 判断错误是否属于临时连接/服务端未就绪异常（超时、断网、5xx 重启窗口等）。
///
/// 这类错误不应视为密码错误或触发防锁号熔断，可标记为「连接异常」并在恢复后继续探测。
pub fn is_transient_error(err: &E9Error) -> bool {
    matches!(
        err,
        E9Error::Network | E9Error::Timeout | E9Error::HttpStatus(500..=599)
    )
}

/// 判断业务错误文案是否疑似登录失效/会话超时（用于触发轻量会话二次确认）。
pub fn looks_like_session_expired_msg(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "登录信息超时",
        "登录超时",
        "登录失效",
        "登录已失效",
        "未登录",
        "重新登录",
        "会话超时",
        "会话失效",
        "会话已过期",
        "session",
        "not login",
        "nologin",
        "unauthorized",
        "token",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// 当业务接口返回疑似会话失效的错误（如 HTTP 200 + `"登录信息超时"` 或 HTML 登录页 `InvalidJson`）时，
/// 发起一次轻量会话探测进行交叉确认；若确认已失效则升级为 `E9Error::SessionExpired`。
pub fn confirm_session_expired(
    client: &OaClient,
    system_kind: SystemKind,
    err: E9Error,
) -> E9Error {
    if matches!(err, E9Error::SessionExpired) {
        return err;
    }
    let suspect = match &err {
        E9Error::QueryFailed { msg } => looks_like_session_expired_msg(msg),
        E9Error::InvalidJson | E9Error::UnexpectedResponse => true,
        _ => false,
    };
    if !suspect {
        return err;
    }
    let verify_res = match system_kind {
        SystemKind::E9 => get_account_list(client).map(|_| ()),
        SystemKind::E10 => e10::verify_session(client).map(|_| ()),
    };
    match verify_res {
        Err(E9Error::SessionExpired | E9Error::InvalidJson) => E9Error::SessionExpired,
        _ => err,
    }
}

/// 无验证码静默重登的结果。
#[derive(Debug)]
pub enum SilentReloginOutcome {
    /// 静默重登成功（新 Cookie 已写入共享 SessionJar 并持久化到钥匙串）。
    Ok(Account),
    /// 服务器要求图形验证码（按约定不自动处理，交由用户手动登录）。
    NeedCaptcha,
    /// 无法静默重登（无保存密码 / 密码错误 / 明文未确认 / 账号状态异常 / 能力拒绝等）。
    NeedManualLogin(String),
    /// 临时网络/超时/5xx 异常（如服务器仍在重启），不触发防锁号熔断。
    TransientError(E9Error),
}

/// 对已登录过的环境尝试无验证码静默重登（直接复用共享 `OaClient` / `SessionJar`）。
///
/// 安全约定：
/// - 若存在图形验证码 → 返回 `NeedCaptcha`，不尝试自动识别或绕过；
/// - 若 HTTP 明文传输未开启 RSA → 返回 `NeedManualLogin`，不代用户确认；
/// - 若无保存密码或密码错误 → 返回 `NeedManualLogin`，绝不循环重试导致账号锁定。
pub fn try_silent_relogin(
    env: &Environment,
    client: &OaClient,
    secrets: &SecretStore,
) -> SilentReloginOutcome {
    if env.login_id.trim().is_empty() {
        return SilentReloginOutcome::NeedManualLogin("未配置登录账号，请重新登录。".to_string());
    }
    let password = match secrets.get(&env.id, SecretKind::Password) {
        Ok(Some(p)) if !p.is_empty() => p,
        _ => {
            return SilentReloginOutcome::NeedManualLogin(
                "未保存密码，无法自动重登，请手动重新登录。".to_string(),
            );
        }
    };

    match env.system_kind {
        SystemKind::E9 => {
            let mut engine = LoginEngine::new(client.clone());
            let prepared = match engine.prepare(&env.login_id) {
                Ok(p) => p,
                Err(e) if is_transient_error(&e) => {
                    return SilentReloginOutcome::TransientError(e);
                }
                Err(e) => return SilentReloginOutcome::NeedManualLogin(e.to_string()),
            };
            if prepared.captcha.is_some() {
                return SilentReloginOutcome::NeedCaptcha;
            }
            if prepared.plaintext_warning {
                return SilentReloginOutcome::NeedManualLogin(
                    "该服务器使用 HTTP 明文登录，请手动确认后重新登录。".to_string(),
                );
            }
            match engine.submit(&env.login_id, &password, "") {
                Ok(account) => {
                    let json = client.jar.export_json();
                    if let Err(e) = secrets.set(&env.id, SecretKind::Cookies, &json) {
                        tracing::warn!(error = %e, "静默重登后 Cookie 持久化失败");
                    }
                    SilentReloginOutcome::Ok(account)
                }
                Err(e) if is_transient_error(&e) => SilentReloginOutcome::TransientError(e),
                Err(e) => SilentReloginOutcome::NeedManualLogin(e.to_string()),
            }
        }
        SystemKind::E10 => {
            client.jar.clear();
            let prepared = match e10::prepare_login(client) {
                Ok(p) => p,
                Err(e) if is_transient_error(&e) => {
                    return SilentReloginOutcome::TransientError(e);
                }
                Err(e) => return SilentReloginOutcome::NeedManualLogin(e.to_string()),
            };
            if prepared.image_token.is_some() {
                return SilentReloginOutcome::NeedCaptcha;
            }
            match e10::submit_login(client, &prepared, &env.login_id, &password, "") {
                Ok(account) => {
                    let json = client.jar.export_json();
                    if let Err(e) = secrets.set(&env.id, SecretKind::Cookies, &json) {
                        tracing::warn!(error = %e, "E10 静默重登后 Cookie 持久化失败");
                    }
                    SilentReloginOutcome::Ok(account)
                }
                Err(e) if is_transient_error(&e) => SilentReloginOutcome::TransientError(e),
                Err(e) => SilentReloginOutcome::NeedManualLogin(e.to_string()),
            }
        }
    }
}

/// 跨线程共享的静默重登协调器（UI 保活 / 工作台查询 / MCP 服务共用）。
///
/// 职责：
/// 1. 单飞锁（Per-Env Mutex）：同一环境并发触发过期时只重登一次，避免并发登录互踢 Cookie；
/// 2. 二次校验（Double-Check）：拿到锁后先验证会话是否已被前一个线程恢复，已恢复则直接复用；
/// 3. 防锁号熔断：一旦某环境命中 `NeedCaptcha` 或 `NeedManualLogin`（如密码错误），
///    立即暂停该环境的自动重登，直到用户手动成功登录并调用 [`Self::clear_blocked`]。
#[derive(Default)]
pub struct ReloginCoordinator {
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    blocked: RwLock<HashSet<String>>,
}

impl ReloginCoordinator {
    /// 创建协调器实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 清除指定环境的自动重登熔断标记（用户手动登录成功后调用）。
    pub fn clear_blocked(&self, env_id: &str) {
        if let Ok(mut set) = self.blocked.write() {
            set.remove(env_id);
        }
    }

    /// 串行执行指定环境的静默重登（含单飞锁 + 二次校验 + 熔断）。
    pub fn try_relogin_once(
        &self,
        env: &Environment,
        client: &OaClient,
        secrets: &SecretStore,
    ) -> SilentReloginOutcome {
        if self
            .blocked
            .read()
            .map(|s| s.contains(&env.id))
            .unwrap_or(false)
        {
            return SilentReloginOutcome::NeedManualLogin(
                "已暂停自动重登，请手动重新登录。".to_string(),
            );
        }

        let env_lock = {
            let mut map = self.locks.lock().unwrap_or_else(|e| e.into_inner());
            map.entry(env.id.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = env_lock.lock().unwrap_or_else(|e| e.into_inner());

        // 拿锁后二次检查熔断状态。
        if self
            .blocked
            .read()
            .map(|s| s.contains(&env.id))
            .unwrap_or(false)
        {
            return SilentReloginOutcome::NeedManualLogin(
                "已暂停自动重登，请手动重新登录。".to_string(),
            );
        }

        // 双重校验：若前一个拿到锁的线程刚恢复会话，直接复用，不再重复登录。
        let already_valid = match env.system_kind {
            SystemKind::E9 => get_account_list(client).ok(),
            SystemKind::E10 => e10::verify_session(client).ok().map(|_| Account {
                userid: String::new(),
                username: env.login_id.clone(),
                deptname: "E10".to_string(),
            }),
        };
        if let Some(account) = already_valid {
            return SilentReloginOutcome::Ok(account);
        }

        let outcome = try_silent_relogin(env, client, secrets);
        if matches!(
            outcome,
            SilentReloginOutcome::NeedCaptcha | SilentReloginOutcome::NeedManualLogin(_)
        ) {
            if let Ok(mut set) = self.blocked.write() {
                set.insert(env.id.clone());
            }
        }
        outcome
    }
}

/// 统一带「会话失效二次确认 + 无验证码静默重登 + 单次自动重试」的执行包装器。
///
/// 供桌面端工作台查询与 MCP 服务共用：
/// 1. 执行 `op(client)`；
/// 2. 失败时经 [`confirm_session_expired`] 确认是否真正会话失效（捕获 E9 HTTP 200 `"登录信息超时"` 等）；
/// 3. 若确认 `E9Error::SessionExpired`，经 `relogin.try_relogin_once` 尝试无验证码静默重登；
///    - 静默重登成功 → 自动重试 `op(client)` 一次，并返回 `Some(account)`；
///    - 需验证码 / 密码失效 → 返回 `Err(E9Error::SessionExpired)`；
///    - 服务器仍在重启（超时/网络/5xx）→ 返回 `Err(transient_err)`。
pub fn execute_with_auto_relogin<T>(
    env: &Environment,
    client: &OaClient,
    secrets: &SecretStore,
    relogin: &ReloginCoordinator,
    mut op: impl FnMut(&OaClient) -> Result<T>,
) -> (Result<T>, Option<Account>) {
    match op(client) {
        Ok(val) => (Ok(val), None),
        Err(err) => {
            let err = confirm_session_expired(client, env.system_kind, err);
            if !matches!(err, E9Error::SessionExpired) {
                return (Err(err), None);
            }
            match relogin.try_relogin_once(env, client, secrets) {
                SilentReloginOutcome::Ok(account) => {
                    tracing::info!(env_id = %env.id, "会话失效后已无验证码静默重登，自动重试本次请求");
                    let retry_res = op(client)
                        .map_err(|e| confirm_session_expired(client, env.system_kind, e));
                    (retry_res, Some(account))
                }
                SilentReloginOutcome::TransientError(te) => (Err(te), None),
                SilentReloginOutcome::NeedCaptcha | SilentReloginOutcome::NeedManualLogin(_) => {
                    (Err(E9Error::SessionExpired), None)
                }
            }
        }
    }
}

/// 登录成功/会话验证成功后刷新持久化 Cookie（唯一落盘通道是钥匙串）。
fn persist_cookies(secrets: &SecretStore, session: &EnvSession) {
    let json = session.engine.client.jar.export_json();
    if let Err(e) = secrets.set(&session.env_id, SecretKind::Cookies, &json) {
        // 写入失败不阻断登录（secrets 层已降级内存）；Display 文案不含凭证。
        tracing::warn!(error = %e, "会话 Cookie 持久化失败");
    }
}

/// 按环境已保存的指纹决定 TLS 信任模式；hex 无效时回退严格校验（安全默认）。
fn trust_mode(env: &Environment) -> TrustMode {
    match &env.trusted_fingerprint {
        Some(hex) => match parse_fingerprint(hex) {
            Some(fp) => TrustMode::Pinned(fp),
            None => {
                tracing::warn!("已保存的证书指纹格式无效，回退严格校验");
                TrustMode::Strict
            }
        },
        None => TrustMode::Strict,
    }
}

/// 解析 64 位 hex SHA-256 指纹（存储格式：小写无冒号；解析宽容大小写）。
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
