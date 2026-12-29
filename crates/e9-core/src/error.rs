//! 错误类型与简体中文提示映射（tech-design §5.1）。
//!
//! 规则：
//! - `Display` 输出可操作、告知下一步的中文文案；
//! - 服务器返回的 msg 原样展示但截断 200 字符（按字符而非字节，避免截断 UTF-8）；
//! - 任何错误的 Debug/日志输出不得包含密码、Cookie、表单值
//!   （`ServerLoginFailed` 的 msg 为服务器文案，可展示）。

/// 本 crate 统一 Result 别名。
pub type Result<T> = std::result::Result<T, E9Error>;

/// E9 登录链路全部错误。
///
/// 文案与 tech-design §5.1 中文表一一对应；UI 层可直接展示 `to_string()`。
#[derive(Debug, thiserror::Error)]
pub enum E9Error {
    /// 网络连接失败。
    #[error("无法连接 OA，请确认当前网络可访问该服务器地址。")]
    Network,
    /// 连接或读取超时。
    #[error("连接 OA 超时，请检查网络或服务器状态后重试。")]
    Timeout,
    /// 服务器证书不受信任（触发 TOFU 信任流程）。
    #[error("服务器证书不受信任。如确认为自建证书，可在弹窗中选择信任。")]
    TlsUntrusted,
    /// 已固定的证书指纹发生变化。
    #[error("服务器证书指纹已变更，可能存在中间人攻击。请核实后重新确认信任。")]
    FingerprintChanged,
    /// 401 / getAccountList 无效。
    #[error("登录已失效，请重新登录。")]
    SessionExpired,
    /// 403。
    #[error("当前 OA 账号无权访问此接口。")]
    NoPermission,
    /// 其他非 2xx 状态码。
    #[error("OA 接口返回 HTTP {0}，请稍后重试。")]
    HttpStatus(u16),
    /// 手动重定向超过 6 跳。
    #[error("OA 重定向次数过多，请联系管理员检查服务器配置。")]
    TooManyRedirects,
    /// 重定向响应缺少 Location。
    #[error("OA 重定向响应缺少地址，请联系管理员。")]
    RedirectMissingLocation,
    /// 跨源重定向（SSO 外部认证）。
    #[error("OA 要求跳转外部认证页面（SSO），本工具暂不支持，请使用 OA 原登录页面。")]
    SsoRedirect,
    /// 响应不是有效 JSON。
    #[error("OA 未返回有效数据，可能已跳转到登录页面，请重试。")]
    InvalidJson,
    /// 老版 E9 / 非预期登录接口。
    #[error("该服务器未返回现代登录接口数据（可能为老版 E9），本工具暂不支持。")]
    LegacyOrInvalid,
    /// 能力边界拒绝（见 [`RejectReason`]）。
    #[error("{0}")]
    Reject(RejectReason),
    /// 服务器判定登录失败：直接展示服务器 msg（截断 200 字符）+ 已错误次数。
    ///
    /// 建议用 [`E9Error::server_login_failed`] 构造（构造时即截断）；
    /// Display 亦兜底截断，直接构造变体也不会超长。
    #[error("{}（已错误 {sum_wrong} 次）", truncate_200(msg))]
    ServerLoginFailed {
        /// 服务器返回的失败文案（可展示，非凭证）。
        msg: String,
        /// 服务器返回的累计错误次数。
        sum_wrong: String,
    },
    /// authUrl 存在 / qysflag == -100。
    #[error("OA 要求额外身份校验，请在 OA 原登录页面完成认证。")]
    ExtraAuthRequired,
    /// remindLogin 三条件命中。
    #[error("OA 要求修改密码或处理账号状态，请先在 OA 原页面处理。")]
    ForcePasswordChange,
    /// checkLogin 与 getAccountList 的 userid 不一致。
    #[error("OA 返回的登录账号不一致，请重新登录。")]
    AccountMismatch,
    /// 未先 prepare 就提交。
    #[error("请先获取验证码，再提交登录。")]
    NeedPrepare,
    /// 提交账号与 prepare 账号不一致。
    #[error("账号已变更，请重新获取验证码。")]
    UserChanged,
    /// 距上次提交不足 3 秒。
    #[error("操作过于频繁，请 3 秒后再试。")]
    TooFrequent,
    /// 失败达 5 次，冷却 10 分钟（D5）。
    #[error("登录失败次数较多，为防账号锁定已暂停，请 {cooldown_secs} 秒后再试。")]
    TooManyFailures {
        /// 剩余冷却秒数。
        cooldown_secs: u64,
    },
    /// HTTP 明文传输警告未确认。
    #[error("HTTP 明文传输警告未确认，请先确认是否继续。")]
    PlaintextNotAcked,
    /// 账号/密码/验证码有空字段。
    #[error("请填写账号、密码和验证码。")]
    EmptyFields,
    /// GetRsaInfo 缺失或字段异常。
    #[error("无法获取 OA 登录加密配置，请稍后重试。")]
    RsaInfo,
    /// RSA 加密失败（禁止明文降级）。
    #[error("登录加密失败（密钥长度不足或数据异常），请联系管理员。")]
    RsaEncrypt,
    /// 验证码接口未返回图片。
    #[error("OA 验证码接口未返回图片，请刷新重试。")]
    CaptchaInvalid,
    /// 验证码图片超过 1MiB。
    #[error("OA 验证码图片大小异常，请联系管理员。")]
    CaptchaTooLarge,
    /// 钥匙串操作失败（错误描述不得包含凭证值）。
    #[error("系统钥匙串操作失败：{0}。凭证将仅保存在内存中。")]
    Keyring(String),
    /// 配置读写失败。
    #[error("配置读写失败：{0}。")]
    Config(String),
    /// 上一次操作仍在进行（busy 防重入）。
    #[error("正在处理上一次操作，请稍候。")]
    Busy,
    /// 查询接口返回失败状态（服务器 msg 截断 200 字符）。
    #[error("查询失败：{}", truncate_200(msg))]
    QueryFailed {
        /// 服务器返回的失败文案（可展示，非凭证）。
        msg: String,
    },
    /// 查询缺少必填参数。
    #[error("请填写必填参数：{0}。")]
    MissingParam(String),
    /// 查询响应结构无法识别。
    #[error("OA 返回的数据结构无法识别，可能接口已变更或会话已失效，请重新登录后重试。")]
    UnexpectedResponse,
}

impl E9Error {
    /// 构造服务器登录失败错误：msg 在构造处即截断 200 字符。
    ///
    /// 选择「构造辅助函数 + Display 兜底」双重截断：
    /// 构造处截断保证 Debug 输出也有界；Display 兜底保证直接构造变体时展示不超长。
    pub fn server_login_failed(msg: impl Into<String>, sum_wrong: impl Into<String>) -> Self {
        Self::ServerLoginFailed {
            msg: truncate_200(&msg.into()),
            sum_wrong: sum_wrong.into(),
        }
    }

    /// 构造查询失败错误：msg 在构造处即截断 200 字符（Display 亦兜底截断）。
    pub fn query_failed(msg: impl Into<String>) -> Self {
        Self::QueryFailed {
            msg: truncate_200(&msg.into()),
        }
    }
}

/// 能力边界拒绝原因（tech-design §5.8 判定表，FR-4 全覆盖）。
///
/// 文案要点：说明不支持的原因，并引导用户前往 OA 原登录页面。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RejectReason {
    /// userUsbType != "0"：需要 USB Key。
    #[error("该 OA 登录需要 USB Key（硬件密钥），本工具暂不支持，请使用 OA 原登录页面。")]
    UsbKey,
    /// showDynamicPwd == "1"：需要动态密码。
    #[error("该 OA 登录需要动态密码，本工具暂不支持，请使用 OA 原登录页面。")]
    DynamicPassword,
    /// hasValidateCode == "1" 且 validateType != "0"：非图片验证码。
    #[error("该 OA 使用非图片验证码（如滑块），本工具暂不支持，请使用 OA 原登录页面。")]
    NonImageCaptcha,
    /// GetRsaInfo 404 且 openRSA == "1"：国密 SM2。
    #[error("该 OA 使用国密（SM2）加密登录，本工具暂不支持，请使用 OA 原登录页面。")]
    Sm2,
    /// 单点登录外部认证。
    #[error("该 OA 要求单点登录（SSO）外部认证，本工具暂不支持，请使用 OA 原登录页面。")]
    Sso,
    /// 强制修改密码 / 账号状态异常。
    #[error("该 OA 要求先修改密码或处理账号状态，请先在 OA 原页面完成后再登录。")]
    ForceChangePassword,
    /// 额外身份校验。
    #[error("该 OA 要求额外身份校验，请在 OA 原登录页面完成认证。")]
    ExtraAuth,
    /// 传输加密（预留）。
    #[error("该 OA 启用了传输加密，本工具暂不支持，请使用 OA 原登录页面。")]
    EncryptedTrans,
    /// 老版 E9 登录接口。
    #[error("该服务器为老版 E9 登录接口，本工具暂不支持，请使用 OA 原登录页面。")]
    Legacy,
}

/// 按字符截断到 200 字符（不切断 UTF-8 多字节字符）。
fn truncate_200(s: &str) -> String {
    const MAX_CHARS: usize = 200;
    s.chars().take(MAX_CHARS).collect()
}
