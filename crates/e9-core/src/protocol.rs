//! 六个协议端点与能力边界判定（tech-design §5.8，镜像参考 connection.ts）。
//!
//! 端点：getLoginForm / MakeValidateCode / checkLogin / remindLogin /
//! getAccountList / checkLogout（GetRsaInfo 在 [`crate::rsa`]）。
//!
//! 能力边界判定表（FR-4）：USB Key / 动态密码 / 非图片验证码 → Reject；
//! SM2 映射在 [`crate::rsa::fetch_rsa_info`]；SSO 在 http 层；
//! 强制改密 / 额外校验在本模块；HTTP+openRSA=0 的明文警告归 PT-04 prepare
//! （本模块保证 [`LoginSetting::open_rsa`] 与 [`OaClient::base`] 可查）。

use serde::Deserialize;

use crate::error::{E9Error, RejectReason, Result};
use crate::http::OaClient;

/// 验证码图片大小上限（1MiB）。
const CAPTCHA_MAX_BYTES: usize = 1024 * 1024;
/// 服务器失败文案截断长度（按字符）。
const MSG_MAX_CHARS: usize = 200;
/// msg 非字符串时的兜底文案（镜像参考实现）。
const FALLBACK_FAIL_MSG: &str = "登录失败，请检查账号、密码和验证码。";

/// getLoginForm 返回的登录配置（camelCase 映射；字段缺失按 "" 处理）。
///
/// 自定义 deserializer 兼容服务器返回数字/布尔等非字符串标量（统一转字符串）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginSetting {
    /// 验证码 key（提交 checkLogin 时回传）。
    #[serde(default, deserialize_with = "lenient_string")]
    pub validate_code_key: String,
    /// 验证码类型："0" 为图片验证码，其他为滑块等非图片形式。
    #[serde(default, deserialize_with = "lenient_string")]
    pub validate_type: String,
    /// 是否 RSA 加密登录（"1" 开启；注意 camelCase 特例，显式 rename）。
    #[serde(rename = "openRSA", default, deserialize_with = "lenient_string")]
    pub open_rsa: String,
    /// 是否需要验证码（"1" 需要）。
    #[serde(default, deserialize_with = "lenient_string")]
    pub has_validate_code: String,
    /// USB Key 类型（非空且非 "0" 即需要 USB Key）。
    #[serde(default, deserialize_with = "lenient_string")]
    pub user_usb_type: String,
    /// 是否动态密码（"1" 需要）。
    #[serde(default, deserialize_with = "lenient_string")]
    pub show_dynamic_pwd: String,
    /// 验证码已错误次数。
    #[serde(default, deserialize_with = "lenient_string")]
    pub num_validate_wrong: String,
}

/// 能力边界判定（get_login_form 之后、取验证码之前调用）。
///
/// 判定顺序：USB Key → 动态密码 → 非图片验证码；全部返回 [`E9Error::Reject`]。
pub fn check_capabilities(s: &LoginSetting) -> Result<()> {
    if !s.user_usb_type.is_empty() && s.user_usb_type != "0" {
        return Err(E9Error::Reject(RejectReason::UsbKey));
    }
    if s.show_dynamic_pwd == "1" {
        return Err(E9Error::Reject(RejectReason::DynamicPassword));
    }
    if s.has_validate_code == "1" && s.validate_type != "0" {
        return Err(E9Error::Reject(RejectReason::NonImageCaptcha));
    }
    Ok(())
}

/// POST /api/hrm/login/getLoginForm {loginid, langid:"7"}。
///
/// loginSetting 缺失 / HTTP 404 / 非 JSON → [`E9Error::LegacyOrInvalid`]（老版接口下限）。
/// 首个响应的 Set-Cookie 由 Cookie jar 自动入库，建立会话。
pub fn get_login_form(c: &OaClient, login_id: &str) -> Result<LoginSetting> {
    let data = c
        .post_json(
            "/api/hrm/login/getLoginForm",
            &[("loginid", login_id), ("langid", "7")],
        )
        .map_err(|e| match e {
            E9Error::HttpStatus(404) | E9Error::InvalidJson => E9Error::LegacyOrInvalid,
            other => other,
        })?;
    let setting = data.get("loginSetting").ok_or(E9Error::LegacyOrInvalid)?;
    serde_json::from_value::<LoginSetting>(setting.clone()).map_err(|_| E9Error::LegacyOrInvalid)
}

/// 验证码图片（原始字节 + MIME）。
#[derive(Debug, Clone)]
pub struct Captcha {
    /// 图片字节。
    pub bytes: Vec<u8>,
    /// MIME 类型（image/jpeg 等，已去参数、小写）。
    pub mime: String,
}

/// GET /weaver/weaver.file.MakeValidateCode?seriesnum_={millis}&validateCodeKey={key}。
///
/// Content-Type 必须 ∈ {image/jpeg,png,gif,bmp,webp}，否则 CaptchaInvalid；
/// body >1MiB → CaptchaTooLarge。刷新 = 再次调用（换 seriesnum_）。
pub fn fetch_captcha(c: &OaClient, key: &str) -> Result<Captcha> {
    let encoded_key: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
    let path = format!(
        "/weaver/weaver.file.MakeValidateCode?seriesnum_={}&validateCodeKey={encoded_key}",
        now_millis()
    );
    let resp = c.get(&path)?;
    let mime = resp
        .content_type
        .as_deref()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !matches!(
        mime.as_str(),
        "image/jpeg" | "image/png" | "image/gif" | "image/bmp" | "image/webp"
    ) {
        return Err(E9Error::CaptchaInvalid);
    }
    if resp.body.len() > CAPTCHA_MAX_BYTES {
        return Err(E9Error::CaptchaTooLarge);
    }
    Ok(Captcha {
        bytes: resp.body,
        mime,
    })
}

/// checkLogin 判定结果（判定顺序：loginstatus → authUrl/qysflag）。
#[derive(Debug, Clone)]
pub enum CheckLoginResult {
    /// 登录成功，携带服务器返回的 userid（已转字符串）。
    Success {
        /// 服务器返回的 userid。
        userid: String,
    },
    /// 服务器判定失败：msg 已截断 200 字符，sum_wrong 为累计错误次数原文。
    Failed {
        /// 服务器失败文案（可展示，非凭证）。
        msg: String,
        /// 累计错误次数（sumpasswordwrong 原文；缺失为 ""）。
        sum_wrong: String,
    },
    /// authUrl 存在或 qysflag == -100：需要额外身份校验。
    ExtraAuthRequired,
}

/// POST /api/hrm/login/checkLogin（13 字段，tech-design §5.8 表）。
///
/// `loginid_enc` / `password_enc` 由调用方按 openRSA 决定是否已做 RSA 变换；
/// `code` 为验证码输入（无验证码时 ""）。
pub fn check_login(
    c: &OaClient,
    s: &LoginSetting,
    loginid_enc: &str,
    password_enc: &str,
    code: &str,
) -> Result<CheckLoginResult> {
    let result = c.post_json(
        "/api/hrm/login/checkLogin",
        &[
            ("islanguid", "7"),
            ("loginid", loginid_enc),
            ("userpassword", password_enc),
            ("dynamicPassword", ""),
            ("tokenAuthKey", ""),
            ("validatecode", code),
            ("validateCodeKey", s.validate_code_key.as_str()),
            ("logintype", "1"),
            ("messages", ""),
            ("isie", "false"),
            ("appid", ""),
            ("service", ""),
            ("isRememberPassword", "false"),
        ],
    )?;
    // 判定顺序镜像参考 login：先 loginstatus，再 authUrl/qysflag。
    if value_as_string(result.get("loginstatus")) != "true" {
        let msg = result
            .get("msg")
            .and_then(|v| v.as_str())
            .unwrap_or(FALLBACK_FAIL_MSG);
        return Ok(CheckLoginResult::Failed {
            msg: msg.chars().take(MSG_MAX_CHARS).collect(),
            sum_wrong: value_as_string(result.get("sumpasswordwrong")),
        });
    }
    let qys = result.get("qysflag");
    let qys_neg100 = qys.and_then(|v| v.as_i64()) == Some(-100)
        || qys.and_then(|v| v.as_f64()) == Some(-100.0)
        || qys.and_then(|v| v.as_str()) == Some("-100");
    if is_truthy(result.get("authUrl")) || qys_neg100 {
        return Ok(CheckLoginResult::ExtraAuthRequired);
    }
    Ok(CheckLoginResult::Success {
        userid: value_as_string(result.get("userid")),
    })
}

/// POST /api/hrm/login/remindLogin {logintype:"1", appid:"", service:""}。
///
/// status!="1" || isUpPswd=="true" || (passwdReminder=="1" && canpass!="1")
/// → [`E9Error::ForcePasswordChange`]（字段比较统一字符串化，镜像参考 String(...)）。
pub fn remind_login(c: &OaClient) -> Result<()> {
    let r = c.post_json(
        "/api/hrm/login/remindLogin",
        &[("logintype", "1"), ("appid", ""), ("service", "")],
    )?;
    if value_as_string(r.get("status")) != "1"
        || value_as_string(r.get("isUpPswd")) == "true"
        || (value_as_string(r.get("passwdReminder")) == "1"
            && value_as_string(r.get("canpass")) != "1")
    {
        return Err(E9Error::ForcePasswordChange);
    }
    Ok(())
}

/// 当前登录账号信息（全部字符串）。
#[derive(Debug, Clone)]
pub struct Account {
    /// 用户 id。
    pub userid: String,
    /// 用户名。
    pub username: String,
    /// 部门名。
    pub deptname: String,
}

/// GET /api/hrm/login/getAccountList?__random__={millis}（会话有效性判定）。
///
/// String(status)!="1" 或 data.userid 缺失/假值 → [`E9Error::SessionExpired`]。
pub fn get_account_list(c: &OaClient) -> Result<Account> {
    let data = c.get_json(&format!(
        "/api/hrm/login/getAccountList?__random__={}",
        now_millis()
    ))?;
    if value_as_string(data.get("status")) != "1" {
        return Err(E9Error::SessionExpired);
    }
    let account = data.get("data").ok_or(E9Error::SessionExpired)?;
    if !is_truthy(account.get("userid")) {
        return Err(E9Error::SessionExpired);
    }
    Ok(Account {
        userid: value_as_string(account.get("userid")),
        username: value_as_string(account.get("username")),
        deptname: value_as_string(account.get("deptname")),
    })
}

/// POST /api/hrm/login/checkLogout {logintype:"1", appid:"", service:""}。
///
/// best-effort：错误原样返回，调用方（session.rs 登出）须忽略失败并继续清理本地状态。
pub fn check_logout(c: &OaClient) -> Result<()> {
    c.post_json(
        "/api/hrm/login/checkLogout",
        &[("logintype", "1"), ("appid", ""), ("service", "")],
    )?;
    Ok(())
}

/// 宽松字符串 deserializer：标量统一转字符串，null/复合值按 ""。
fn lenient_string<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(deserializer)?;
    Ok(value_as_string(Some(&v)))
}

/// 字段字符串化（镜像参考 String(...)）：字符串原样；数字/布尔转字符串；
/// 缺失/null/复合值 → ""（与 "undefined" 同样不等于 "1"/"true"，判定语义一致）。
fn value_as_string(v: Option<&serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(serde_json::Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// JS 真值语义（镜像参考 `result.authUrl` / `!data.data?.userid`）：
/// 缺失/null/false/0/空串为假，其余为真。
fn is_truthy(v: Option<&serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// 当前 Unix 毫秒时间戳（缓存穿透参数）。
fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
