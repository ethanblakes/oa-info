//! EnvSession / B+C 启动编排 / 登出 / 401 单测（fixtures-source §12，tech-design §5.10）。
//!
//! SecretStore 用真实后端（Windows 钥匙串；无桌面会话环境自动降级内存——断言对
//! 两种后端均成立）。每用例独立唯一 env id，结束清理两条条目（数据隔离）。

mod common;

use common::*;
use e9_core::error::{E9Error, RejectReason};
use e9_core::secrets::{SecretKind, SecretStore};
use e9_core::session::{self, startup_check, StartupOutcome};
use e9_core::SessionJar;

/// 用例结束清理两条钥匙串/内存条目。
struct Cleanup<'a> {
    secrets: &'a SecretStore,
    env_id: String,
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let _ = self.secrets.delete(&self.env_id, SecretKind::Cookies);
        let _ = self.secrets.delete(&self.env_id, SecretKind::Password);
    }
}

fn setup(tag: &str, base: &str) -> (e9_core::config::Environment, &'static SecretStore, String) {
    let id = unique_env_id(tag);
    let secrets = test_secrets();
    // 防御性预清理（重跑残留）。
    let _ = secrets.delete(&id, SecretKind::Cookies);
    let _ = secrets.delete(&id, SecretKind::Password);
    (test_env(&id, base), secrets, id)
}

/// 为环境预置会话 Cookie（模拟上次登录持久化）。
fn seed_cookies(secrets: &SecretStore, env_id: &str, base: &str) {
    use reqwest::cookie::CookieStore as _;
    let jar = SessionJar::new();
    let u = url::Url::parse(base).unwrap();
    let hv = reqwest::header::HeaderValue::from_static(
        "ecology_JSessionid=TESTSESSION0000000000000001; Path=/; HttpOnly",
    );
    jar.set_cookies(&mut [&hv].into_iter(), &u);
    secrets
        .set(env_id, SecretKind::Cookies, &jar.export_json())
        .unwrap();
}

#[test]
fn startup_session_valid_direct_entry() {
    let _k = keyring_guard();
    let server = login_server(LoginOpts::default());
    let (env, secrets, id) = setup("valid", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    seed_cookies(secrets, &id, &server.base);

    let (session, outcome) = startup_check(&env, secrets);
    match outcome {
        StartupOutcome::SessionValid(a) => {
            assert_eq!(a.userid, "1");
            assert_eq!(a.username, "测试用户");
        }
        other => panic!("应 SessionValid：{other:?}"),
    }
    let session = session.expect("SessionValid 必须返回会话");
    assert!(session.account.is_some());
    assert_eq!(server.count("/api/hrm/login/getAccountList"), 1);
    assert_eq!(
        server.count("/api/hrm/login/checkLogin"),
        0,
        "会话有效不得重新登录"
    );
    // Cookie 刷新持久化。
    let saved = secrets.get(&id, SecretKind::Cookies).unwrap();
    assert!(saved.is_some_and(|j| j.contains("ecology_JSessionid")));
    // 验证请求携带了恢复的 Cookie。
    let req = server.find("/api/hrm/login/getAccountList").unwrap();
    assert!(req
        .header("cookie")
        .is_some_and(|v| v.contains("TESTSESSION0000000000000001")));
}

#[test]
fn startup_silent_auto_login_and_persist() {
    let _k = keyring_guard();
    // RSA1 + 无验证码（47 样本形态）：http 下无明文警告 → 静默自动登录。
    let key = test_key_2048();
    let server = login_server(LoginOpts {
        setting: login_setting("1", "0"),
        rsa_pub: Some(spki_base64(key)),
        ..Default::default()
    });
    let (env, secrets, id) = setup("auto", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();

    let (session, outcome) = startup_check(&env, secrets);
    match outcome {
        StartupOutcome::AutoLoginOk(a) => assert_eq!(a.userid, "1"),
        other => panic!("应 AutoLoginOk：{other:?}"),
    }
    assert!(session.unwrap().account.is_some());
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 1);
    // 登录成功后 Cookie 持久化；密码条目原样保留。
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_some());
    assert_eq!(
        secrets.get(&id, SecretKind::Password).unwrap().as_deref(),
        Some("testpass")
    );
}

#[test]
fn startup_need_captcha_then_submit_completes() {
    let _k = keyring_guard();
    // RSA1 + 验证码（47 样本形态）：NeedCaptcha 等待输入，无明文警告。
    let key = test_key_2048();
    let server = login_server(LoginOpts {
        setting: login_setting("1", "1"),
        rsa_pub: Some(spki_base64(key)),
        ..Default::default()
    });
    let (env, secrets, id) = setup("captcha", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();

    let (session, outcome) = startup_check(&env, secrets);
    match outcome {
        StartupOutcome::NeedCaptcha {
            captcha,
            plaintext_warning,
        } => {
            assert_eq!(captcha.bytes, CAPTCHA_JPEG);
            assert!(!plaintext_warning);
        }
        other => panic!("应 NeedCaptcha：{other:?}"),
    }
    assert_eq!(
        server.count("/api/hrm/login/checkLogin"),
        0,
        "等待验证码期间不得提交"
    );
    // 交回的会话持有 pending setting：用户输入验证码后直接 submit 成功。
    let mut session = session.expect("NeedCaptcha 必须交回会话");
    let account = session
        .engine
        .submit("testuser", "testpass", "1234")
        .unwrap();
    assert_eq!(account.userid, "1");
    let req = server.find("/api/hrm/login/checkLogin").unwrap();
    assert_eq!(req.form_value("validatecode").as_deref(), Some("1234"));
}

#[test]
fn startup_no_password_returns_manual_login() {
    let _k = keyring_guard();
    let server = login_server(LoginOpts::default());
    let (env, secrets, id) = setup("nopwd", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    let (session, outcome) = startup_check(&env, secrets);
    match outcome {
        StartupOutcome::NeedManualLogin { reason } => {
            assert!(reason.contains("未保存密码"), "实际：{reason}");
        }
        other => panic!("应 NeedManualLogin：{other:?}"),
    }
    assert!(session.is_some());
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
}

#[test]
fn startup_wrong_password_no_retry_loop() {
    let _k = keyring_guard();
    let key = test_key_2048();
    let server = login_server(LoginOpts {
        setting: login_setting("1", "0"),
        rsa_pub: Some(spki_base64(key)),
        check: check_failed("密码错误", "1"),
        ..Default::default()
    });
    let (env, secrets, id) = setup("wrongpwd", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets
        .set(&id, SecretKind::Password, "stale-pass")
        .unwrap();
    let (_, outcome) = startup_check(&env, secrets);
    match outcome {
        StartupOutcome::NeedManualLogin { reason } => {
            assert!(reason.contains("密码错误"), "应展示服务器文案：{reason}");
        }
        other => panic!("应 NeedManualLogin：{other:?}"),
    }
    assert_eq!(
        server.count("/api/hrm/login/checkLogin"),
        1,
        "密码错误只提交一次，不循环重试"
    );
}

#[test]
fn startup_capability_reject_and_legacy() {
    let _k = keyring_guard();
    // USB Key → Rejected。
    let mut setting = login_setting("0", "0");
    setting["userUsbType"] = "1".into();
    let server = login_server(LoginOpts {
        setting,
        ..Default::default()
    });
    let (env, secrets, id) = setup("usb", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();
    let (_, outcome) = startup_check(&env, secrets);
    assert!(
        matches!(
            outcome,
            StartupOutcome::Rejected(E9Error::Reject(RejectReason::UsbKey))
        ),
        "实际：{outcome:?}"
    );

    // getLoginForm 404 → Rejected(LegacyOrInvalid)。
    let legacy = spawn(|_| MockResponse::status(404));
    let (env2, secrets2, id2) = setup("legacy", &legacy.base);
    let _cleanup2 = Cleanup {
        secrets: secrets2,
        env_id: id2.clone(),
    };
    secrets2
        .set(&id2, SecretKind::Password, "testpass")
        .unwrap();
    let (_, outcome2) = startup_check(&env2, secrets2);
    assert!(
        matches!(outcome2, StartupOutcome::Rejected(E9Error::LegacyOrInvalid)),
        "实际：{outcome2:?}"
    );
}

#[test]
fn startup_network_error_failed() {
    let _k = keyring_guard();
    // 确定性传输失败：accept 后立即断开（避免释放端口被并行 mock 抢占）。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let acceptor = std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            drop(stream);
        }
    });
    let (env, secrets, id) = setup("neterr", &format!("http://127.0.0.1:{port}"));
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();
    let (session, outcome) = startup_check(&env, secrets);
    assert!(
        matches!(outcome, StartupOutcome::Failed(E9Error::Network)),
        "实际：{outcome:?}"
    );
    assert!(session.is_some());
    acceptor.join().unwrap();
}

#[test]
fn startup_http_plaintext_no_captcha_needs_manual_confirm() {
    let _k = keyring_guard();
    // 偏差 #12：HTTP+openRSA=0 无验证码 → 不替用户确认警告，回登录表单。
    let server = login_server(LoginOpts {
        setting: login_setting("0", "0"),
        ..Default::default()
    });
    let (env, secrets, id) = setup("plain", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();
    let (_, outcome) = startup_check(&env, secrets);
    match outcome {
        StartupOutcome::NeedManualLogin { reason } => {
            assert!(reason.contains("明文"), "实际：{reason}");
        }
        other => panic!("应 NeedManualLogin（明文确认）：{other:?}"),
    }
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
}

/// RSA1 无验证码 opts（http 下可静默自动登录，供登出/401 用例构造已登录态）。
fn logged_in_opts() -> LoginOpts {
    LoginOpts {
        setting: login_setting("1", "0"),
        rsa_pub: Some(spki_base64(test_key_2048())),
        ..Default::default()
    }
}

#[test]
fn logout_clears_both_entries_and_jar() {
    let _k = keyring_guard();
    let server = login_server(logged_in_opts());
    let (env, secrets, id) = setup("logout", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();
    let (session, _) = startup_check(&env, secrets);
    let mut session = session.unwrap();
    assert!(session.account.is_some(), "前置：已自动登录");
    session::logout(&env, secrets, &mut session).unwrap();
    assert!(session.account.is_none());
    assert_eq!(session.engine.client.jar.export_json().trim(), "[]");
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_none());
    assert!(
        secrets.get(&id, SecretKind::Password).unwrap().is_none(),
        "D4：密码条目同删"
    );
    assert_eq!(server.count("/api/hrm/login/checkLogout"), 1);
}

#[test]
fn logout_checklogout_failure_still_clears_local() {
    let _k = keyring_guard();
    let server = login_server(LoginOpts {
        logout_status: 500,
        ..logged_in_opts()
    });
    let (env, secrets, id) = setup("logout500", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();
    let (session, _) = startup_check(&env, secrets);
    let mut session = session.unwrap();
    session::logout(&env, secrets, &mut session).unwrap();
    assert!(session.account.is_none());
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_none());
    assert!(secrets.get(&id, SecretKind::Password).unwrap().is_none());
}

#[test]
fn logout_busy_rejected() {
    let _k = keyring_guard();
    let server = login_server(LoginOpts::default());
    let (env, secrets, id) = setup("busy", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    let (session, _) = startup_check(&env, secrets);
    let mut session = session.unwrap();
    session.busy = true;
    assert!(matches!(
        session::logout(&env, secrets, &mut session).unwrap_err(),
        E9Error::Busy
    ));
}

#[test]
fn session_expired_keeps_password_clears_cookies() {
    let _k = keyring_guard();
    let server = login_server(logged_in_opts());
    let (env, secrets, id) = setup("401", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();
    let (session, _) = startup_check(&env, secrets);
    let mut session = session.unwrap();
    assert!(session.account.is_some());
    session::on_session_expired(secrets, &mut session);
    assert!(session.account.is_none());
    assert_eq!(session.engine.client.jar.export_json().trim(), "[]");
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_none());
    assert_eq!(
        secrets.get(&id, SecretKind::Password).unwrap().as_deref(),
        Some("testpass"),
        "401 保留密码供预填，不自动重登"
    );
}

#[test]
fn submit_userid_mismatch_clears_jar() {
    let _k = keyring_guard();
    let server = login_server(LoginOpts {
        check: check_success(1),
        account: account_body("2"),
        ..Default::default()
    });
    let mut eng = engine(&server.base);
    eng.ack_plaintext(); // http+RSA0 mock：聚焦交叉核对，非明文主题
    eng.prepare("testuser").unwrap();
    let err = eng.submit("testuser", "p", "").unwrap_err();
    assert!(matches!(err, E9Error::AccountMismatch), "实际：{err:?}");
    assert_eq!(eng.client.jar.export_json().trim(), "[]");
}

#[test]
fn userid_numeric_vs_string_crosscheck_matches() {
    let _k = keyring_guard();
    // checkLogin userid:1（数字）vs getAccountList "1"（字符串）→ 一致。
    let server = login_server(LoginOpts {
        check: check_success(1),
        account: account_body("1"),
        ..Default::default()
    });
    let mut eng = engine(&server.base);
    eng.ack_plaintext();
    eng.prepare("testuser").unwrap();
    assert!(eng.submit("testuser", "p", "").is_ok());
}

#[test]
fn environments_have_isolated_sessions() {
    let _k = keyring_guard();
    // A 有持久化 Cookie，B 无：B 的请求不得携带 A 的 Cookie（独立 jar）。
    let server_a = login_server(LoginOpts::default());
    let server_b = login_server(LoginOpts::default());
    let (env_a, secrets, id_a) = setup("isoA", &server_a.base);
    let (env_b, _, id_b) = setup("isoB", &server_b.base);
    let _ca = Cleanup {
        secrets,
        env_id: id_a.clone(),
    };
    let _cb = Cleanup {
        secrets,
        env_id: id_b.clone(),
    };
    seed_cookies(secrets, &id_a, &server_a.base);

    let (sa, oa) = startup_check(&env_a, secrets);
    assert!(matches!(oa, StartupOutcome::SessionValid(_)));
    let (sb, ob) = startup_check(&env_b, secrets);
    // B 无 Cookie 无密码 → NeedManualLogin；其请求不带 A 的 Cookie。
    assert!(matches!(ob, StartupOutcome::NeedManualLogin { .. }));
    assert!(sa.unwrap().account.is_some());
    assert!(sb.unwrap().account.is_none());
    for req in server_b.recorded() {
        assert!(
            req.header("cookie")
                .is_none_or(|v| !v.contains("TESTSESSION0000000000000001")),
            "B 环境请求泄漏 A 的会话 Cookie"
        );
    }
}

#[test]
fn confirm_session_expired_upgrades_timeout_message_only_when_session_invalid() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let calls_cl = calls.clone();
    let server = spawn(move |_| {
        let n = calls_cl.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            MockResponse::json(r#"{"status":"0","msg":"未登录"}"#)
        } else {
            MockResponse::json_value(&account_body("1"))
        }
    });
    let client = engine(&server.base).client;

    // 1. 业务文案含「登录信息超时」且 getAccountList 失效 → 升级为 SessionExpired。
    let upgraded = session::confirm_session_expired(
        &client,
        e9_core::config::SystemKind::E9,
        E9Error::query_failed("登录信息超时"),
    );
    assert!(matches!(upgraded, E9Error::SessionExpired));

    // 2. 普通业务报错（不含登录失效特征）→ 不发探测，原样保留 QueryFailed。
    let kept = session::confirm_session_expired(
        &client,
        e9_core::config::SystemKind::E9,
        E9Error::query_failed("参数 id 不能为空"),
    );
    assert!(matches!(kept, E9Error::QueryFailed { .. }));
    assert_eq!(server.count("/api/hrm/login/getAccountList"), 1);

    // 3. 疑似文案但 getAccountList 仍有效 → 原样保留 QueryFailed，不误杀。
    let still_valid = session::confirm_session_expired(
        &client,
        e9_core::config::SystemKind::E9,
        E9Error::query_failed("登录信息超时"),
    );
    assert!(matches!(still_valid, E9Error::QueryFailed { .. }));
    assert_eq!(server.count("/api/hrm/login/getAccountList"), 2);
}

#[test]
fn auto_relogin_recovers_no_captcha_env_and_retries_once() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let _k = keyring_guard();
    let key = test_key_2048();
    let rsa_pub = spki_base64(key);
    let logged_in = std::sync::Arc::new(AtomicBool::new(false));
    let logged_in_cl = logged_in.clone();

    let server = spawn(move |req| match req.path_only() {
        "/api/hrm/login/getAccountList" => {
            if logged_in_cl.load(Ordering::SeqCst) {
                MockResponse::json_value(&account_body("1"))
            } else {
                MockResponse::json(r#"{"status":"0","msg":"登录信息超时"}"#)
            }
        }
        "/api/hrm/login/getLoginForm" => {
            MockResponse::json_value(&login_form_body(&login_setting("1", "0")))
                .with_header("Set-Cookie", "ecology_JSessionid=NEW_SESSION_OK; Path=/; HttpOnly")
        }
        "/rsa/weaver.rsa.GetRsaInfo" => {
            MockResponse::json_value(&serde_json::json!({
                "rsa_flag": "1",
                "rsa_pub": rsa_pub,
                "rsa_code": "1",
            }))
        }
        "/api/hrm/login/checkLogin" => {
            logged_in_cl.store(true, Ordering::SeqCst);
            MockResponse::json_value(&check_success(1))
        }
        "/api/hrm/login/remindLogin" => MockResponse::json_value(&remind_ok()),
        _ => MockResponse::status(404),
    });

    let (env, secrets, id) = setup("relogin_ok", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();

    let client = engine(&server.base).client;
    let coord = session::ReloginCoordinator::new();
    let mut attempts = 0usize;
    let (res, relogged) =
        session::execute_with_auto_relogin(&env, &client, secrets, &coord, |_c| {
            attempts += 1;
            if attempts == 1 {
                Err(E9Error::query_failed("登录信息超时"))
            } else {
                Ok("ok-after-relogin")
            }
        });

    assert_eq!(res.unwrap(), "ok-after-relogin");
    assert_eq!(attempts, 2, "静默重登成功后应自动重试一次原请求");
    assert_eq!(relogged.unwrap().userid, "1");
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 1);
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_some());
}

#[test]
fn auto_relogin_stops_and_circuits_when_captcha_required() {
    let _k = keyring_guard();
    let key = test_key_2048();
    let server = login_server(LoginOpts {
        setting: login_setting("1", "1"),
        rsa_pub: Some(spki_base64(key)),
        account: serde_json::json!({"status":"0","msg":"未登录"}),
        ..Default::default()
    });
    let (env, secrets, id) = setup("relogin_captcha", &server.base);
    let _cleanup = Cleanup {
        secrets,
        env_id: id.clone(),
    };
    secrets.set(&id, SecretKind::Password, "testpass").unwrap();

    let client = engine(&server.base).client;
    let coord = session::ReloginCoordinator::new();
    let (res, relogged) =
        session::execute_with_auto_relogin::<()>(&env, &client, secrets, &coord, |_c| {
            Err(E9Error::SessionExpired)
        });
    assert!(matches!(res, Err(E9Error::SessionExpired)));
    assert!(relogged.is_none());
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
    assert_eq!(server.count("/api/hrm/login/getLoginForm"), 1);

    // 熔断生效：第二次直接返回 SessionExpired，不再打服务器。
    let (res2, _) =
        session::execute_with_auto_relogin::<()>(&env, &client, secrets, &coord, |_c| {
            Err(E9Error::SessionExpired)
        });
    assert!(matches!(res2, Err(E9Error::SessionExpired)));
    assert_eq!(server.count("/api/hrm/login/getLoginForm"), 1);
}

#[test]
fn e10_list_and_switch_tenant_follows_ticket_flow() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let switched = std::sync::Arc::new(AtomicBool::new(false));
    let switched_cl = switched.clone();

    let server = spawn(move |req| {
        let is_switched = switched_cl.load(Ordering::SeqCst);
        let cur_eid = if is_switched {
            "PCACCOUNT_TENANT_B"
        } else {
            "PCACCOUNT_TENANT_A"
        };
        match req.path_only() {
            "/papi/app/baseserver/info/getInfo" => MockResponse::json_value(&serde_json::json!({
                "status": true,
                "data": {
                    "isInvalidEteamsid": false,
                    "ETEAMSID": cur_eid,
                    "ACCESS_ETEAMSID": cur_eid,
                }
            })),
            "/api/app/basicserver/siblingstenant/list" => {
                assert_eq!(req.header("eteamsid"), Some(cur_eid));
                MockResponse::json_value(&serde_json::json!({
                    "status": true,
                    "data": [
                        {
                            "employeeId": "1313503936736485377",
                            "tenantKey": "t4fjm6xv3n",
                            "tenantName": "控股集团",
                            "cid": "1313503928029110273",
                            "current": !is_switched
                        },
                        {
                            "employeeId": "1317156840863547453",
                            "tenantKey": "tvair0405c",
                            "tenantName": "三花智控",
                            "cid": "1317156840863547392",
                            "current": is_switched
                        }
                    ]
                }))
            }
            "/papi/passport/changeTenantNew/1317156840863547453" => MockResponse::redirect(
                302,
                "/?ticket=ST-31-MOCK-TICKET&changeTenant=1",
            ),
            "/papi/app/baseserver/clearCookieByName" => {
                MockResponse::json(r#"{"status":true}"#)
            }
            "/papi/baseserver/layout/checkTicket" => {
                switched_cl.store(true, Ordering::SeqCst);
                MockResponse::json(r#"{"status":true,"data":{"isSameEmp":false}}"#)
                    .with_header("Set-Cookie", "ETEAMSID=PCACCOUNT_TENANT_B; Path=/; HttpOnly")
            }
            _ => MockResponse::json(r#"{"status":true,"data":{}}"#),
        }
    });

    let client = engine(&server.base).client;
    let initial = e9_core::e10::list_tenants(&client).unwrap();
    assert_eq!(initial.len(), 2);
    assert_eq!(
        initial.iter().find(|t| t.current).unwrap().tenant_key,
        "t4fjm6xv3n"
    );

    // 按名称自动切换至「三花智控」。
    let active = e9_core::e10::ensure_tenant(&client, "三花智控").unwrap();
    assert_eq!(active.tenant_key, "tvair0405c");
    assert!(active.current);
    assert_eq!(
        server.count("/papi/passport/changeTenantNew/1317156840863547453"),
        1
    );
    assert_eq!(server.count("/papi/baseserver/layout/checkTicket"), 1);

    // 已在目标租户时再次 ensure_tenant 不再重复换票。
    let active_again = e9_core::e10::ensure_tenant(&client, "tvair0405c").unwrap();
    assert_eq!(active_again.tenant_key, "tvair0405c");
    assert_eq!(
        server.count("/papi/passport/changeTenantNew/1317156840863547453"),
        1
    );
}

#[test]
fn snapshot_export_and_offline_load_roundtrip() {
    use std::sync::atomic::AtomicBool;
    let server = spawn(|req| match req.path_only() {
        "/api/ecode/project/searchAll" => MockResponse::json_value(&serde_json::json!({
            "status": true,
            "data": { "list": [{ "id": "proj1", "projectName": "合同二开" }] }
        })),
        "/api/ecode/tree/list" => MockResponse::json_value(&serde_json::json!({
            "status": true,
            "data": {
                "folders": [],
                "codes": [{ "id": "code1", "name": "index.js" }]
            }
        })),
        "/api/ecode/code/getById/code1" => MockResponse::json_value(&serde_json::json!({
            "status": true,
            "data": { "id": "code1", "name": "index.js", "content": "console.log('hello e10');" }
        })),
        "/api/security/license/getVersion" => MockResponse::json_value(&serde_json::json!({
            "status": true,
            "data": { "version": "10.0.2026" }
        })),
        _ => MockResponse::json_value(&serde_json::json!({
            "status": true,
            "data": { "isInvalidEteamsid": false, "ETEAMSID": "MOCK_EID" }
        })),
    });

    let mut env = test_env("snap_e10", &server.base);
    env.name = "三花CLM测试".to_string();
    env.system_kind = e9_core::config::SystemKind::E10;
    let client = engine(&server.base).client;

    let tmp_zip = std::env::temp_dir().join(format!(
        "oa_info_snap_test_{}.zip",
        std::process::id()
    ));
    let cancel = AtomicBool::new(false);
    let opts = e9_core::snapshot::ExportOptions {
        include_base_catalog: true,
        include_ecode: true,
        workflow_ids: Vec::new(),
        all_workflows: false,
        include_form_js: false,
        max_workflows: 5,
        throttle_ms: 0,
        resume_from: None,
        tenant_key: Some("tvair0405c".to_string()),
        tenant_name: Some("三花智控".to_string()),
    };

    let report = e9_core::snapshot::export_snapshot(&env, &client, &tmp_zip, &opts, &cancel, |_| {})
        .expect("export_snapshot should succeed");
    assert!(!report.cancelled);
    assert_eq!(report.manifest.ecode_files_count, 1);
    assert!(report.manifest.cached_queries.contains(&"e10.version".to_string()));

    let loaded = e9_core::snapshot::OfflineSnapshot::load(&tmp_zip)
        .expect("OfflineSnapshot::load should succeed");
    assert_eq!(loaded.manifest.env_name, "三花CLM测试");
    assert_eq!(loaded.manifest.tenant_key.as_deref(), Some("tvair0405c"));
    let ver = loaded.query_e10("e10.version").unwrap();
    assert_eq!(ver.pointer("/data/version").and_then(|v| v.as_str()), Some("10.0.2026"));
    let ecode_list = loaded.list_ecode("index");
    assert_eq!(ecode_list.get("count").and_then(|v| v.as_u64()), Some(1));
    let ecode_file = loaded.get_ecode_file("code1").unwrap();
    assert_eq!(
        ecode_file.get("content").and_then(|v| v.as_str()),
        Some("console.log('hello e10');")
    );

    let _ = std::fs::remove_file(&tmp_zip);
}

#[test]
fn updater_parses_latest_json_and_github_release_formats() {
    use e9_core::updater::{is_newer_version, parse_update_response};

    assert!(is_newer_version("0.2.0", "0.1.0"));
    assert!(is_newer_version("v1.0.0", "0.9.9"));
    assert!(!is_newer_version("0.1.0", "0.1.0"));
    assert!(!is_newer_version("0.0.9", "0.1.0"));

    // 1. 标准 latest.json
    let manifest_json = serde_json::json!({
        "version": "0.2.0",
        "pub_date": "2026-12-29T13:30:00Z",
        "notes": "新增离线快照与自动更新",
        "platforms": {
            "windows-x86_64": {
                "url": "https://example.com/oa-info-windows-x86_64.zip",
                "sha256": "deadbeef"
            }
        }
    });
    let info = parse_update_response(&manifest_json, "windows-x86_64", "0.1.0").unwrap();
    assert!(info.has_update);
    assert_eq!(info.latest_version, "0.2.0");
    assert_eq!(info.sha256.as_deref(), Some("deadbeef"));

    // 2. GitHub Releases API
    let gh_json = serde_json::json!({
        "tag_name": "v0.3.0",
        "published_at": "2026-12-30T00:00:00Z",
        "body": "release notes",
        "assets": [
            {
                "name": "oa-info-macos-aarch64.zip",
                "browser_download_url": "https://github.com/org/repo/releases/download/v0.3.0/oa-info-macos-aarch64.zip"
            }
        ]
    });
    let info2 = parse_update_response(&gh_json, "macos-aarch64", "0.2.0").unwrap();
    assert!(info2.has_update);
    assert_eq!(info2.latest_version, "0.3.0");
    assert!(info2.download_url.ends_with("oa-info-macos-aarch64.zip"));
}

#[test]
fn captcha_ai_url_and_response_parsing() {
    use e9_core::captcha_ai::{build_completions_url, parse_captcha_response};

    assert_eq!(
        build_completions_url("https://dashscope.aliyuncs.com/compatible-mode/v1/").unwrap(),
        "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
    );
    assert_eq!(
        build_completions_url("https://api.openai.com/v1/chat/completions").unwrap(),
        "https://api.openai.com/v1/chat/completions"
    );
    assert!(build_completions_url("ftp://invalid").is_err());

    let resp1 = serde_json::json!({
        "choices": [{ "message": { "content": " `A7b9` \n" } }]
    });
    assert_eq!(parse_captcha_response(&resp1).unwrap(), "A7b9");

    let resp2 = serde_json::json!({
        "choices": [{ "message": { "content": [{ "type": "text", "text": " 48 29 " }] } }]
    });
    assert_eq!(parse_captcha_response(&resp2).unwrap(), "4829");
}

#[test]
fn e9_write_ops_action_and_save_form_js_flow() {
    use e9_core::write_ops::{
        attach_node_action, create_custom_action, save_workflow_form_js, toggle_node_action,
        weaver_aes_encrypt, CustomActionParam,
    };

    // 验证 Weaver AES 传输加密格式（hex + 0a + _ec_）
    let enc = weaver_aes_encrypt("<script>alert(1);</script>", "0123456789abcdef").unwrap();
    assert!(enc.ends_with("0a_ec_"));

    let key = test_key_2048();
    let rsa_pub = spki_base64(key);
    let server = spawn(move |req| match req.path_only() {
        "/api/integration/common1/checkTableFieldValueUnique" => {
            MockResponse::json(r#"{"isNotUnique":false,"status":"1"}"#)
        }
        "/api/integration/workflowflow/getInterfaceRegisterCustomOperation" => {
            MockResponse::json(r#"{"ret":true,"relatedId":336,"status":"1"}"#)
        }
        "/api/workflow/nodeSetting/addInOperate/doAddAction" => MockResponse::json(r#"{}"#),
        "/api/workflow/nodeSetting/addInOperate/getPreAddInOperateCondition" => {
            MockResponse::json_value(&serde_json::json!({
                "datas": [
                    { "id": "1_19878", "isUse": "1", "operateName": "字段赋值" },
                    { "id": "2_5422", "isUse": "1", "actionId": "336", "operateName": "DgfkRedFlushCheckAction" }
                ]
            }))
        }
        "/api/workflow/nodeSetting/addInOperate/editOperate" => {
            assert!(req.body.contains("id_0=1_19878"));
            assert!(req.body.contains("isUsed_0=1"));
            assert!(req.body.contains("id_1=2_5422"));
            assert!(req.body.contains("isUsed_1=0"));
            assert!(req.body.contains("rowSum=2"));
            MockResponse::json(r#"{"success":true,"hasCheck":"true"}"#)
        }
        "/api/workflow/wfexceldesign/doLoadDesigner" => {
            MockResponse::json_value(&serde_json::json!({
                "layoutInfo": {
                    "layoutname": "01.申请显示模板",
                    "isfixed": "1",
                    "scripts": "OLD_ENC",
                    "initscripts": "INIT_ENC",
                    "datajson": "{\"eformdesign\":{}}",
                    "pluginjson": "{\"main_sheet\":{}}"
                },
                "commonParam": { "nodetype": 0, "isactive": 1 },
                "formulaInfo": {}
            }))
        }
        "/api/workflow/wfexceldesign/doLoadFormInfo" => {
            MockResponse::json_value(&serde_json::json!({
                "formInfo": {
                    "main": {
                        "fields": [{ "fieldid": 46589, "viewattr": 2, "isonlyshow": 0, "attrcontent": "" }]
                    },
                    "detail_1": {
                        "detailattr": { "groupid": 1, "isadd": 1 },
                        "fields": []
                    }
                }
            }))
        }
        "/rsa/weaver.rsa.GetRsaInfo" => MockResponse::json_value(&serde_json::json!({
            "rsa_flag": "1",
            "rsa_pub": rsa_pub,
            "rsa_code": "1"
        })),
        "/api/workflow/wfexceldesign/AESencode" => {
            MockResponse::json(r#"{"result":"NEW_ENCODED_HEX","status":"success"}"#)
        }
        "/api/workflow/wfexceldesign/doSaveDesigner" => {
            assert!(req.body.contains("scripts=NEW_ENCODED_HEX"));
            assert!(req.body.contains("detailnum=1"));
            assert!(req.body.contains("viewattr_46589="));
            MockResponse::json(r#"{"formid":-1183,"wfid":2821,"nodeid":25979,"layoutid":78002}"#)
        }
        _ => MockResponse::status(404),
    });

    let client = engine(&server.base).client;

    let r1 = create_custom_action(
        &client,
        "DgfkRedFlushCheckAction",
        "DgfkRedFlushCheckAction",
        "com.sxebu.bip.action.DgfkRedFlushCheckAction",
        &[CustomActionParam {
            fieldname: "testArg".to_string(),
            fieldvalue: "111".to_string(),
            isdatasource: false,
        }],
        Some("2821"),
        Some("25979"),
        false,
    )
    .unwrap();
    assert_eq!(r1.get("related_id").and_then(|v| v.as_i64()), Some(336));

    let r2 = attach_node_action(
        &client,
        "2821",
        "25979",
        "DgfkRedFlushCheckAction",
        None,
        false,
        true,
        None,
    )
    .unwrap();
    assert_eq!(r2.get("success").and_then(|v| v.as_bool()), Some(true));

    let r3 = toggle_node_action(&client, "2821", "25979", true, "2_5422", false).unwrap();
    assert_eq!(r3.get("enabled").and_then(|v| v.as_bool()), Some(false));

    let r4 = save_workflow_form_js(
        &client,
        "2821",
        "25979",
        "<script>console.log('ok');</script>",
        Some("-1183"),
        Some("78002"),
        "0",
        "1",
    )
    .unwrap();
    assert_eq!(r4.get("success").and_then(|v| v.as_bool()), Some(true));
}
