//! LoginEngine：登录编排 + 失败护栏（tech-design §5.9，镜像参考 connection.ts login/prepare）。
//!
//! 生命周期：`prepare`（取登录配置/能力判定/验证码）→ `submit`（守卫链 → RSA → checkLogin
//! → remindLogin → getAccountList 交叉核对）。setting 一次性消费：无论成败，再次提交必须重新
//! prepare（防止验证码复用与配置过期）。
//!
//! 护栏（D5 桌面化适配）：
//! - 距上次提交不足 3 秒 → TooFrequent；
//! - 服务器判定失败累计 5 次 → 锁定 10 分钟；冷却结束后在 prepare/submit 时重置计数；
//! - 成功登录立即归零。
//!
//! 安全：密码仅作为参数在内存中短暂存在，不存储、不记录日志；日志只含事件名与计数。

use std::time::{Duration, Instant};

use crate::error::{E9Error, Result};
use crate::http::OaClient;
use crate::protocol::{
    check_capabilities, check_login, fetch_captcha, get_account_list, get_login_form, remind_login,
    Account, Captcha, CheckLoginResult, LoginSetting,
};
use crate::rsa::{fetch_rsa_info, rsa_transform};

/// 两次提交的最小间隔（镜像参考 login 的 3000ms）。
const MIN_SUBMIT_INTERVAL: Duration = Duration::from_secs(3);
/// 服务器判定失败的累计上限，达到即锁定（D5）。
const MAX_FAILURES: u32 = 5;
/// 失败达上限后的锁定时长（镜像参考 pending 10min 语义）。
const LOCK_DURATION: Duration = Duration::from_secs(10 * 60);

/// prepare 的结果：验证码与明文警告可叠加（§5.9 末注，struct 而非 enum）。
pub struct PrepareOutcome {
    /// 需要验证码时为图片数据；无验证码环境为 None。
    pub captcha: Option<Captcha>,
    /// HTTP + openRSA=="0"：密码将明文传输，UI 须让用户确认后才可提交。
    pub plaintext_warning: bool,
}

impl std::fmt::Debug for PrepareOutcome {
    /// 只输出形态标志，不输出图片字节。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrepareOutcome")
            .field("has_captcha", &self.captcha.is_some())
            .field("plaintext_warning", &self.plaintext_warning)
            .finish()
    }
}

/// 单环境登录引擎：持有 OaClient 与一次性登录配置，执行守卫链与登录编排。
///
/// 每环境独立实例（会话隔离）；由 [`crate::session::EnvSession`] 持有。
pub struct LoginEngine {
    /// 协议客户端（jar 为 pub 字段，登出/401 时由 session 层清理）。
    pub client: OaClient,
    /// prepare 取得的一次性登录配置；submit 时消费（置 None）。
    setting: Option<LoginSetting>,
    /// prepare 时的账号，submit 账号不一致 → UserChanged。
    pending_user: Option<String>,
    /// 上次进入提交流程的时刻（3 秒节流）。
    last_login: Option<Instant>,
    /// 服务器判定失败的累计次数。
    failures: u32,
    /// 失败达上限后的锁定截止时刻（D5）。
    locked_until: Option<Instant>,
    /// 用户已确认 HTTP 明文传输警告。
    plaintext_ack: bool,
}

impl std::fmt::Debug for LoginEngine {
    /// 脱敏输出：不输出登录配置与账号。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginEngine")
            .field("has_setting", &self.setting.is_some())
            .field("failures", &self.failures)
            .field("locked", &self.locked_until.is_some())
            .field("plaintext_ack", &self.plaintext_ack)
            .finish_non_exhaustive()
    }
}

impl LoginEngine {
    /// 用已构建的客户端创建引擎（护栏计数全部归零）。
    pub fn new(client: OaClient) -> Self {
        Self {
            client,
            setting: None,
            pending_user: None,
            last_login: None,
            failures: 0,
            locked_until: None,
            plaintext_ack: false,
        }
    }

    /// 登录准备（镜像参考 prepare）：清 jar → 取登录配置 → 能力判定 → 按需取验证码。
    ///
    /// Reject 直接抛出（能力边界，UI 引导去 OA 原页面）；任何一步失败 setting 均为 None，
    /// 后续 submit 得到 NeedPrepare。冷却已结束时顺带重置失败计数（D5）。
    pub fn prepare(&mut self, login_id: &str) -> Result<PrepareOutcome> {
        self.reset_expired_lock();
        // 新会话：清 Cookie 与旧的一次性配置（镜像参考 prepare 开头的重置）。
        self.client.jar.clear();
        self.setting = None;
        self.pending_user = None;

        let setting = get_login_form(&self.client, login_id)?;
        check_capabilities(&setting)?;

        let captcha = if setting.has_validate_code == "1" {
            Some(fetch_captcha(&self.client, &setting.validate_code_key)?)
        } else {
            None
        };
        let plaintext_warning = self.is_plaintext(&setting);

        self.setting = Some(setting);
        self.pending_user = Some(login_id.to_owned());
        tracing::debug!(
            has_captcha = captcha.is_some(),
            plaintext_warning,
            "prepare 完成"
        );
        Ok(PrepareOutcome {
            captcha,
            plaintext_warning,
        })
    }

    /// 用户在明文警告对话框点「继续」后调用；确认前 submit 返回 PlaintextNotAcked。
    pub fn ack_plaintext(&mut self) {
        self.plaintext_ack = true;
    }

    /// 提交登录（守卫顺序按 tech-design §5.9 / execution-plan PT-04）。
    ///
    /// 守卫链：NeedPrepare → UserChanged → TooManyFailures → TooFrequent → EmptyFields
    /// → PlaintextNotAcked；随后消费 setting，RSA（openRSA=1 时双值变换，失败不降级明文）
    /// → checkLogin → remindLogin → getAccountList 交叉核对。
    pub fn submit(&mut self, login_id: &str, password: &str, code: &str) -> Result<Account> {
        // ① 未 prepare（或上次已消费）。
        let setting = self.setting.as_ref().ok_or(E9Error::NeedPrepare)?;
        // ② 账号与 prepare 时不一致。
        if self.pending_user.as_deref() != Some(login_id) {
            return Err(E9Error::UserChanged);
        }
        // ③ 失败锁定：未到期拒绝（剩余秒向上取整）；已到期重置计数后放行（D5）。
        if let Some(until) = self.locked_until {
            let now = Instant::now();
            if now < until {
                let remaining = until - now;
                let cooldown_secs = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
                return Err(E9Error::TooManyFailures { cooldown_secs });
            }
            self.failures = 0;
            self.locked_until = None;
        }
        // ④ 3 秒节流。
        if let Some(last) = self.last_login {
            if last.elapsed() < MIN_SUBMIT_INTERVAL {
                return Err(E9Error::TooFrequent);
            }
        }
        // ⑤ 空字段（需要验证码时 code 也必填）。
        if login_id.is_empty()
            || password.is_empty()
            || (setting.has_validate_code == "1" && code.is_empty())
        {
            return Err(E9Error::EmptyFields);
        }
        // ⑥ HTTP 明文传输且用户未确认。
        if self.is_plaintext(setting) && !self.plaintext_ack {
            return Err(E9Error::PlaintextNotAcked);
        }

        // ⑦ 记录提交时刻并消费 setting：失败后必须重新 prepare。
        self.last_login = Some(Instant::now());
        let setting = self.setting.take().ok_or(E9Error::NeedPrepare)?;

        // ⑧ openRSA=1：loginid/password 双值 RSA 变换；失败直接抛（禁明文降级）。
        let (loginid_enc, password_enc) = if setting.open_rsa == "1" {
            let info = fetch_rsa_info(&self.client)?;
            (
                rsa_transform(login_id, &info)?,
                rsa_transform(password, &info)?,
            )
        } else {
            (login_id.to_owned(), password.to_owned())
        };

        // ⑨ checkLogin 判定。
        let userid = match check_login(&self.client, &setting, &loginid_enc, &password_enc, code)? {
            CheckLoginResult::Success { userid } => userid,
            CheckLoginResult::Failed { msg, sum_wrong } => {
                self.failures += 1;
                if self.failures >= MAX_FAILURES {
                    self.locked_until = Some(Instant::now() + LOCK_DURATION);
                    tracing::warn!(failures = self.failures, "失败达上限，锁定 10 分钟");
                }
                // 只记计数，不记服务器文案之外的任何数据；msg 由 UI 展示。
                tracing::warn!(failures = self.failures, "checkLogin 判定登录失败");
                return Err(E9Error::server_login_failed(msg, sum_wrong));
            }
            CheckLoginResult::ExtraAuthRequired => {
                return Err(E9Error::ExtraAuthRequired);
            }
        };

        // ⑩ 账号状态提醒：强制改密等 → ForcePasswordChange。
        remind_login(&self.client)?;

        // ⑪ 交叉核对：checkLogin 与 getAccountList 的 userid 必须一致。
        let account = get_account_list(&self.client)?;
        if userid != account.userid {
            self.client.jar.clear();
            return Err(E9Error::AccountMismatch);
        }

        // ⑫ 成功：护栏计数立即归零。
        self.failures = 0;
        self.locked_until = None;
        tracing::info!("登录成功");
        Ok(account)
    }

    /// 校验当前会话是否有效（getAccountList）；无效 → SessionExpired。
    pub fn verify_session(&self) -> Result<Account> {
        get_account_list(&self.client)
    }

    /// 服务器判定失败的累计次数（UI 展示「已错误 N 次」）。
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// 剩余冷却时间；未锁定或已到期 → None（UI 倒计时用）。
    pub fn cooldown_remaining(&self) -> Option<Duration> {
        self.locked_until
            .and_then(|until| until.checked_duration_since(Instant::now()))
    }

    /// HTTP 且未启用登录 RSA → 密码将明文传输。
    ///
    /// 契约假定：OaClient 提供 `pub fn base(&self) -> &url::Url` 访问器（PT-03 对齐）。
    fn is_plaintext(&self, setting: &LoginSetting) -> bool {
        self.client.base().scheme() == "http" && setting.open_rsa == "0"
    }

    /// 冷却已到期 → 重置失败计数与锁定（D5：冷却结束重建计数）。
    fn reset_expired_lock(&mut self) {
        if self
            .locked_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.failures = 0;
            self.locked_until = None;
        }
    }
}
