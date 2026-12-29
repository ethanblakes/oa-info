//! 协议端点单测（fixtures-source §1-§4、§9、§11）：
//! getLoginForm 解析/老版下限、能力判定、checkLogin 13 字段与判定顺序、
//! remindLogin 三条件、getAccountList 真值语义、验证码 MIME/大小/刷新。

mod common;

use common::*;
use e9_core::error::{E9Error, RejectReason};
use e9_core::protocol::{
    check_capabilities, check_login, check_logout, fetch_captcha, get_account_list, get_login_form,
    remind_login, CheckLoginResult, LoginSetting,
};
use e9_core::SessionJar;

fn client(base: &str) -> e9_core::OaClient {
    oa_client(base, &SessionJar::new())
}

// ---------------------------------------------------------------------------
// getLoginForm / LoginSetting
// ---------------------------------------------------------------------------

#[test]
fn login_form_parses_camel_case_base() {
    let server = spawn(|_| MockResponse::json_value(&login_form_body(&login_setting("0", "1"))));
    let s = get_login_form(&client(&server.base), "testuser").unwrap();
    assert_eq!(s.validate_code_key, "00000000-0000-0000-0000-000000000001");
    assert_eq!(s.validate_type, "0");
    assert_eq!(s.open_rsa, "0");
    assert_eq!(s.has_validate_code, "1");
    assert_eq!(s.user_usb_type, "0");
    assert_eq!(s.show_dynamic_pwd, "0");
    assert_eq!(s.num_validate_wrong, "0");
    let req = server.find("/api/hrm/login/getLoginForm").unwrap();
    assert_eq!(req.method, "POST");
    assert_eq!(req.form_value("loginid").as_deref(), Some("testuser"));
    assert_eq!(req.form_value("langid").as_deref(), Some("7"));
}

#[test]
fn login_form_missing_setting_or_404_or_html_is_legacy() {
    // loginSetting 缺失
    let s1 = spawn(|_| MockResponse::json(r#"{"formItems":[]}"#));
    assert!(matches!(
        get_login_form(&client(&s1.base), "testuser").unwrap_err(),
        E9Error::LegacyOrInvalid
    ));
    // HTTP 404
    let s2 = spawn(|_| MockResponse::status(404));
    assert!(matches!(
        get_login_form(&client(&s2.base), "testuser").unwrap_err(),
        E9Error::LegacyOrInvalid
    ));
    // HTML（非 JSON）
    let s3 = spawn(|_| {
        MockResponse::status(200).with_body("text/html", b"<!DOCTYPE html><html></html>".to_vec())
    });
    assert!(matches!(
        get_login_form(&client(&s3.base), "testuser").unwrap_err(),
        E9Error::LegacyOrInvalid
    ));
}

#[test]
fn login_setting_missing_fields_default_empty_and_lenient_scalars() {
    // 缺个别字段 → ""，不 panic；数字/布尔标量统一转字符串。
    let body = serde_json::json!({
        "loginSetting": {"openRSA": 1, "hasValidateCode": true, "validateType": 0}
    });
    let server = spawn(move |_| MockResponse::json_value(&body));
    let s = get_login_form(&client(&server.base), "testuser").unwrap();
    assert_eq!(s.open_rsa, "1");
    assert_eq!(s.has_validate_code, "true");
    assert_eq!(s.validate_type, "0");
    assert_eq!(s.validate_code_key, "");
    assert_eq!(s.num_validate_wrong, "");
    assert_eq!(s.user_usb_type, "");
}

// ---------------------------------------------------------------------------
// 能力边界判定（fixtures-source §1.3 / §9）
// ---------------------------------------------------------------------------

fn setting_with(mutate: impl Fn(&mut serde_json::Value)) -> LoginSetting {
    let mut v = login_setting("0", "1");
    mutate(&mut v);
    serde_json::from_value(v).unwrap()
}

#[test]
fn capabilities_usb_key_reject_and_empty_pass() {
    for usb in ["1", "2"] {
        let s = setting_with(|v| v["userUsbType"] = usb.into());
        assert!(matches!(
            check_capabilities(&s).unwrap_err(),
            E9Error::Reject(RejectReason::UsbKey)
        ));
    }
    // 参考语义：非空且 !="0" 才拒绝；空串放行。
    let s = setting_with(|v| v["userUsbType"] = "".into());
    assert!(check_capabilities(&s).is_ok());
    let s = setting_with(|v| v["userUsbType"] = "0".into());
    assert!(check_capabilities(&s).is_ok());
}

#[test]
fn capabilities_dynamic_password_reject() {
    let s = setting_with(|v| v["showDynamicPwd"] = "1".into());
    assert!(matches!(
        check_capabilities(&s).unwrap_err(),
        E9Error::Reject(RejectReason::DynamicPassword)
    ));
}

#[test]
fn capabilities_non_image_captcha_only_when_captcha_on() {
    let s = setting_with(|v| {
        v["hasValidateCode"] = "1".into();
        v["validateType"] = "1".into();
    });
    assert!(matches!(
        check_capabilities(&s).unwrap_err(),
        E9Error::Reject(RejectReason::NonImageCaptcha)
    ));
    // 验证码关闭时 validateType 不参与判定（参考语义）。
    let s = setting_with(|v| {
        v["hasValidateCode"] = "0".into();
        v["validateType"] = "1".into();
    });
    assert!(check_capabilities(&s).is_ok());
}

#[test]
fn reject_messages_are_actionable_chinese() {
    for reason in [
        RejectReason::UsbKey,
        RejectReason::DynamicPassword,
        RejectReason::NonImageCaptcha,
        RejectReason::Sm2,
        RejectReason::Sso,
        RejectReason::ForceChangePassword,
        RejectReason::ExtraAuth,
        RejectReason::EncryptedTrans,
        RejectReason::Legacy,
    ] {
        let msg = E9Error::Reject(reason).to_string();
        assert!(
            msg.contains("OA 原登录页面") || msg.contains("OA 原页面"),
            "拒绝文案须引导 OA 原页面：{msg}"
        );
        assert!(msg.contains("本工具暂不支持") || msg.contains("请先") || msg.contains("请在"));
    }
}

// ---------------------------------------------------------------------------
// checkLogin（fixtures-source §2）
// ---------------------------------------------------------------------------

#[test]
fn check_login_sends_exactly_13_fields() {
    let server = spawn(|_| MockResponse::json_value(&check_success(1)));
    let s = setting_with(|v| v["validateCodeKey"] = "test-key-001".into());
    check_login(&client(&server.base), &s, "testuser", "testpass", "1234").unwrap();
    let req = server.find("/api/hrm/login/checkLogin").unwrap();
    let pairs = req.form_pairs();
    assert_eq!(pairs.len(), 13, "必须恰为 13 个表单字段：{pairs:?}");
    let expect: &[(&str, &str)] = &[
        ("islanguid", "7"),
        ("loginid", "testuser"),
        ("userpassword", "testpass"),
        ("dynamicPassword", ""),
        ("tokenAuthKey", ""),
        ("validatecode", "1234"),
        ("validateCodeKey", "test-key-001"),
        ("logintype", "1"),
        ("messages", ""),
        ("isie", "false"),
        ("appid", ""),
        ("service", ""),
        ("isRememberPassword", "false"),
    ];
    for (k, v) in expect {
        assert_eq!(req.form_value(k).as_deref(), Some(*v), "字段 {k} 值不符");
    }
    assert_eq!(
        req.header("content-type"),
        Some("application/x-www-form-urlencoded; charset=UTF-8")
    );
}

#[test]
fn check_login_success_userid_numeric_to_string() {
    let server = spawn(|_| MockResponse::json_value(&check_success(1)));
    let r = check_login(
        &client(&server.base),
        &LoginSetting::default(),
        "u",
        "p",
        "",
    )
    .unwrap();
    assert!(matches!(r, CheckLoginResult::Success { userid } if userid == "1"));
}

#[test]
fn check_login_failed_msg_variants() {
    // 常规失败
    let s1 = spawn(|_| MockResponse::json_value(&check_failed("验证码错误，请重新输入", "2")));
    let r = check_login(&client(&s1.base), &LoginSetting::default(), "u", "p", "").unwrap();
    match r {
        CheckLoginResult::Failed { msg, sum_wrong } => {
            assert_eq!(msg, "验证码错误，请重新输入");
            assert_eq!(sum_wrong, "2");
        }
        other => panic!("应判 Failed：{other:?}"),
    }
    // msg 非字符串 → 兜底文案
    let s2 = spawn(|_| {
        MockResponse::json(r#"{"loginstatus":"false","msg":123,"sumpasswordwrong":"1"}"#)
    });
    let r = check_login(&client(&s2.base), &LoginSetting::default(), "u", "p", "").unwrap();
    match r {
        CheckLoginResult::Failed { msg, .. } => {
            assert_eq!(msg, "登录失败，请检查账号、密码和验证码。");
        }
        other => panic!("应判 Failed：{other:?}"),
    }
    // msg 300 字符 → 截断 200（按字符）
    let long = "错".repeat(300);
    let body = serde_json::json!({"loginstatus":"false","msg":long,"sumpasswordwrong":"1"});
    let s3 = spawn(move |_| MockResponse::json_value(&body));
    let r = check_login(&client(&s3.base), &LoginSetting::default(), "u", "p", "").unwrap();
    match r {
        CheckLoginResult::Failed { msg, .. } => {
            assert_eq!(msg.chars().count(), 200);
            assert_eq!(msg, "错".repeat(200));
        }
        other => panic!("应判 Failed：{other:?}"),
    }
    // loginstatus 缺失 → Failed（不 panic）
    let s4 = spawn(|_| MockResponse::json(r#"{"msg":"x"}"#));
    let r = check_login(&client(&s4.base), &LoginSetting::default(), "u", "p", "").unwrap();
    assert!(matches!(r, CheckLoginResult::Failed { .. }));
}

#[test]
fn check_login_extra_auth_variants() {
    let cases = [
        (
            serde_json::json!({"authUrl":"https://oai.zmc.link/sso/auth"}),
            true,
        ),
        (serde_json::json!({"qysflag":-100}), true),
        (serde_json::json!({"qysflag":"-100"}), true),
        (serde_json::json!({"qysflag":"0"}), false),
        (serde_json::json!({"qysflag":0}), false),
    ];
    for (extra, expect_extra_auth) in cases {
        let mut body = check_success(1);
        for (k, v) in extra.as_object().unwrap() {
            body[k.as_str()] = v.clone();
        }
        let server = spawn(move |_| MockResponse::json_value(&body));
        let r = check_login(
            &client(&server.base),
            &LoginSetting::default(),
            "u",
            "p",
            "",
        )
        .unwrap();
        if expect_extra_auth {
            assert!(
                matches!(r, CheckLoginResult::ExtraAuthRequired),
                "变体：{extra}"
            );
        } else {
            assert!(
                matches!(r, CheckLoginResult::Success { .. }),
                "变体：{extra}"
            );
        }
    }
}

#[test]
fn check_login_status_judged_before_auth_url_and_qysflag() {
    // 关键回归：loginstatus=false 同时带 authUrl/qysflag → 必须 Failed 而非 ExtraAuth。
    let body = serde_json::json!({
        "loginstatus":"false","msg":"密码错误","sumpasswordwrong":"1",
        "authUrl":"https://oai.zmc.link/sso/auth","qysflag":-100
    });
    let server = spawn(move |_| MockResponse::json_value(&body));
    let r = check_login(
        &client(&server.base),
        &LoginSetting::default(),
        "u",
        "p",
        "",
    )
    .unwrap();
    match r {
        CheckLoginResult::Failed { msg, sum_wrong } => {
            assert_eq!(msg, "密码错误");
            assert_eq!(sum_wrong, "1");
        }
        other => panic!("判定顺序回归：应 Failed，实际 {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// remindLogin（fixtures-source §3）
// ---------------------------------------------------------------------------

#[test]
fn remind_login_three_conditions_matrix() {
    let cases: &[(&str, bool)] = &[
        (
            r#"{"status":"1","isUpPswd":"false","passwdReminder":"0","canpass":"1"}"#,
            false,
        ),
        (
            r#"{"status":"0","isUpPswd":"false","passwdReminder":"0","canpass":"1"}"#,
            true,
        ),
        (
            r#"{"status":"1","isUpPswd":"true","passwdReminder":"0","canpass":"1"}"#,
            true,
        ),
        (
            r#"{"status":"1","isUpPswd":"false","passwdReminder":"1","canpass":"0"}"#,
            true,
        ),
        (
            r#"{"status":"1","isUpPswd":"false","passwdReminder":"1","canpass":"1"}"#,
            false,
        ),
        (
            r#"{"status":1,"isUpPswd":false,"passwdReminder":0,"canpass":1}"#,
            false,
        ),
        ("{}", true),
    ];
    for (body, expect_force) in cases {
        let body = body.to_string();
        let b = body.clone();
        let server = spawn(move |_| MockResponse::json(b.clone()));
        let r = remind_login(&client(&server.base));
        if *expect_force {
            assert!(
                matches!(r.unwrap_err(), E9Error::ForcePasswordChange),
                "变体应 ForcePasswordChange：{body}"
            );
        } else {
            assert!(r.is_ok(), "变体应放行：{body}");
        }
        let req = server.find("/api/hrm/login/remindLogin").unwrap();
        let pairs = req.form_pairs();
        assert_eq!(pairs.len(), 3);
        assert_eq!(req.form_value("logintype").as_deref(), Some("1"));
        assert_eq!(req.form_value("appid").as_deref(), Some(""));
        assert_eq!(req.form_value("service").as_deref(), Some(""));
    }
}

// ---------------------------------------------------------------------------
// getAccountList（fixtures-source §4）
// ---------------------------------------------------------------------------

#[test]
fn account_list_valid_and_string_coercion() {
    let server = spawn(|_| MockResponse::json_value(&account_body("1")));
    let a = get_account_list(&client(&server.base)).unwrap();
    assert_eq!(a.userid, "1");
    assert_eq!(a.username, "测试用户");
    assert_eq!(a.deptname, "测试部门");
    let req = server.find("/api/hrm/login/getAccountList").unwrap();
    assert_eq!(req.method, "GET");
    assert!(req.path.contains("__random__="));

    // 数字 status + 数字 userid → String 化；名称缺失 → ""。
    let s2 = spawn(|_| MockResponse::json(r#"{"status":1,"data":{"userid":1}}"#));
    let a = get_account_list(&client(&s2.base)).unwrap();
    assert_eq!(a.userid, "1");
    assert_eq!(a.username, "");
    assert_eq!(a.deptname, "");
}

#[test]
fn account_list_invalid_variants_session_expired() {
    for body in [
        r#"{"status":"0","data":{"userid":1}}"#,
        r#"{"status":"1","data":{"username":"测试用户"}}"#,
        r#"{"status":"1"}"#,
        r#"{"status":"1","data":{"userid":0}}"#,
        r#"{"status":"1","data":{"userid":""}}"#,
        r#"{"status":"1","data":{"userid":null}}"#,
    ] {
        let body = body.to_string();
        let b = body.clone();
        let server = spawn(move |_| MockResponse::json(b.clone()));
        assert!(
            matches!(
                get_account_list(&client(&server.base)).unwrap_err(),
                E9Error::SessionExpired
            ),
            "变体应 SessionExpired：{body}"
        );
    }
    // JS 真值语义：字符串 "0" 为真 → 有效。
    let s = spawn(|_| MockResponse::json(r#"{"status":"1","data":{"userid":"0"}}"#));
    assert!(get_account_list(&client(&s.base)).is_ok());
}

// ---------------------------------------------------------------------------
// checkLogout / 验证码
// ---------------------------------------------------------------------------

#[test]
fn check_logout_posts_fields_and_propagates_error() {
    let ok = spawn(|_| MockResponse::json("{}"));
    assert!(check_logout(&client(&ok.base)).is_ok());
    let req = ok.find("/api/hrm/login/checkLogout").unwrap();
    assert_eq!(req.method, "POST");
    assert_eq!(req.form_pairs().len(), 3);
    let bad = spawn(|_| MockResponse::status(500));
    assert!(matches!(
        check_logout(&client(&bad.base)).unwrap_err(),
        E9Error::HttpStatus(500)
    ));
}

#[test]
fn captcha_fetch_real_jpeg_and_mime_whitelist() {
    let server = spawn(|_| captcha_response());
    let c = fetch_captcha(&client(&server.base), "key-001").unwrap();
    assert_eq!(c.bytes, CAPTCHA_JPEG);
    assert_eq!(c.mime, "image/jpeg");
    let req = server.find("/weaver/weaver.file.MakeValidateCode").unwrap();
    assert!(req.path.contains("validateCodeKey=key-001"));
    assert!(req.path.contains("seriesnum_="));

    // 五种图片 MIME 放行（含 charset 参数、大小写）。
    for mime in [
        "image/png",
        "image/gif",
        "image/bmp",
        "image/webp",
        "IMAGE/JPEG; charset=x",
    ] {
        let mime = mime.to_string();
        let m = mime.clone();
        let s = spawn(move |_| MockResponse::status(200).with_body(&m, vec![1, 2, 3]));
        assert!(
            fetch_captcha(&client(&s.base), "k").is_ok(),
            "MIME 应放行：{mime}"
        );
    }
    // 非图片 / 缺失 Content-Type → CaptchaInvalid。
    let html = spawn(|_| MockResponse::status(200).with_body("text/html", b"<html>".to_vec()));
    assert!(matches!(
        fetch_captcha(&client(&html.base), "k").unwrap_err(),
        E9Error::CaptchaInvalid
    ));
    let no_ct = spawn(|_| MockResponse {
        status: 200,
        headers: vec![],
        body: vec![1],
    });
    assert!(matches!(
        fetch_captcha(&client(&no_ct.base), "k").unwrap_err(),
        E9Error::CaptchaInvalid
    ));
}

#[test]
fn captcha_too_large_and_refresh_seriesnum() {
    let big =
        spawn(|_| MockResponse::status(200).with_body("image/jpeg", vec![0u8; 1024 * 1024 + 1]));
    assert!(matches!(
        fetch_captcha(&client(&big.base), "k").unwrap_err(),
        E9Error::CaptchaTooLarge
    ));

    // 刷新 = 再次调用换 seriesnum_（时间戳，间隔 2ms 保证不同）。
    let server = spawn(|_| captcha_response());
    let c = client(&server.base);
    fetch_captcha(&c, "k").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    fetch_captcha(&c, "k").unwrap();
    let reqs: Vec<_> = server
        .recorded()
        .into_iter()
        .filter(|r| r.path_only() == "/weaver/weaver.file.MakeValidateCode")
        .collect();
    assert_eq!(reqs.len(), 2);
    assert_ne!(reqs[0].path, reqs[1].path, "两次取图 seriesnum_ 应不同");
}
