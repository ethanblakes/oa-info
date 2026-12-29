//! LoginEngine 守卫链与失败护栏单测（fixtures-source §6/§7，tech-design §5.9）。
//!
//! 时间相关护栏用真实短等待（3s 间隔为生产常量，不注入时钟、不改生产代码）：
//! cooldown 用例约 12s、成功归零用例约 9s，其余毫秒级。
//! 「锁定满 10 分钟自然到期重置」无法在单测等待 → 以 rebuild_client 重建归零
//! 等价覆盖（UI 实际路径），自然到期路径标注 not-run（见 test-report）。

mod common;

use common::*;
use e9_core::error::E9Error;
use e9_core::session::EnvSession;
use e9_core::SessionJar;

const GAP: std::time::Duration = std::time::Duration::from_millis(3100);

/// http mock + openRSA=0 会触发明文守卫（⑥）；非明文主题的护栏用例预先 ack，
/// 使守卫链测试聚焦 ①-⑤/⑦-⑫（明文守卫本身由 plaintext_warning_matrix 专测）。
fn eng_ready(base: &str) -> e9_core::LoginEngine {
    let mut e = engine(base);
    e.ack_plaintext();
    e
}

fn failed_server() -> MockServer {
    login_server(LoginOpts {
        check: check_failed("验证码错误，请重新输入", "1"),
        ..Default::default()
    })
}

#[test]
fn fresh_engine_submit_needs_prepare() {
    let server = login_server(LoginOpts::default());
    let mut eng = engine(&server.base);
    assert!(matches!(
        eng.submit("testuser", "p", "").unwrap_err(),
        E9Error::NeedPrepare
    ));
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
}

#[test]
fn user_changed_rejected() {
    let server = login_server(LoginOpts::default());
    let mut eng = engine(&server.base);
    eng.prepare("testuser").unwrap();
    assert!(matches!(
        eng.submit("otheruser", "p", "").unwrap_err(),
        E9Error::UserChanged
    ));
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
}

#[test]
fn empty_fields_rejected() {
    // 空密码
    let server = login_server(LoginOpts::default());
    let mut eng = engine(&server.base);
    eng.prepare("testuser").unwrap();
    assert!(matches!(
        eng.submit("testuser", "", "").unwrap_err(),
        E9Error::EmptyFields
    ));
    // 空账号（prepare 也用空账号）
    let mut eng2 = engine(&server.base);
    eng2.prepare("").unwrap();
    assert!(matches!(
        eng2.submit("", "p", "").unwrap_err(),
        E9Error::EmptyFields
    ));
    // 需验证码时空 code
    let cap_server = login_server(LoginOpts {
        setting: login_setting("0", "1"),
        ..Default::default()
    });
    let mut eng3 = engine(&cap_server.base);
    eng3.prepare("testuser").unwrap();
    assert!(matches!(
        eng3.submit("testuser", "p", "").unwrap_err(),
        E9Error::EmptyFields
    ));
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
    assert_eq!(cap_server.count("/api/hrm/login/checkLogin"), 0);
}

#[test]
fn second_submit_within_3s_too_frequent() {
    let server = failed_server();
    let mut eng = eng_ready(&server.base);
    eng.prepare("testuser").unwrap();
    let _ = eng.submit("testuser", "p", "").unwrap_err(); // Failed（服务器判定）
    eng.prepare("testuser").unwrap();
    assert!(matches!(
        eng.submit("testuser", "p", "").unwrap_err(),
        E9Error::TooFrequent
    ));
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 1);
}

#[test]
fn setting_consumed_after_failure_and_success() {
    // 失败后再提交（不重新 prepare）→ NeedPrepare。
    let server = failed_server();
    let mut eng = eng_ready(&server.base);
    eng.prepare("testuser").unwrap();
    let err = eng.submit("testuser", "p", "").unwrap_err();
    assert!(
        matches!(err, E9Error::ServerLoginFailed { .. }),
        "实际：{err:?}"
    );
    assert_eq!(eng.failures(), 1);
    assert!(matches!(
        eng.submit("testuser", "p", "").unwrap_err(),
        E9Error::NeedPrepare
    ));
    // 成功后同样一次性消费。
    let ok_server = login_server(LoginOpts::default());
    let mut eng2 = eng_ready(&ok_server.base);
    eng2.prepare("testuser").unwrap();
    eng2.submit("testuser", "p", "").unwrap();
    assert!(matches!(
        eng2.submit("testuser", "p", "").unwrap_err(),
        E9Error::NeedPrepare
    ));
}

#[test]
fn failure_msg_and_count_from_server() {
    let server = login_server(LoginOpts {
        check: check_failed("密码错误，您还可以尝试3次", "2"),
        ..Default::default()
    });
    let mut eng = eng_ready(&server.base);
    eng.prepare("testuser").unwrap();
    let err = eng.submit("testuser", "p", "").unwrap_err();
    match &err {
        E9Error::ServerLoginFailed { msg, sum_wrong } => {
            assert_eq!(msg, "密码错误，您还可以尝试3次");
            assert_eq!(sum_wrong, "2");
        }
        other => panic!("实际：{other:?}"),
    }
    assert!(err.to_string().contains("已错误 2 次"));
    assert_eq!(eng.failures(), 1);
}

#[test]
fn guard_order_too_frequent_before_empty_fields() {
    let server = failed_server();
    let mut eng = eng_ready(&server.base);
    eng.prepare("testuser").unwrap();
    let _ = eng.submit("testuser", "p", "").unwrap_err(); // 记录 last_login
    eng.prepare("testuser").unwrap();
    // 同时触发 3s 与空字段 → ④ 先于 ⑤。
    assert!(matches!(
        eng.submit("testuser", "", "").unwrap_err(),
        E9Error::TooFrequent
    ));
}

#[test]
fn plaintext_warning_matrix_and_ack_flow() {
    // HTTP + openRSA=0 → 警告；未 ack 拒提交；ack 后放行。
    let server = login_server(LoginOpts {
        setting: login_setting("0", "0"),
        ..Default::default()
    });
    let mut eng = engine(&server.base);
    let out = eng.prepare("testuser").unwrap();
    assert!(out.plaintext_warning);
    assert!(out.captcha.is_none());
    assert!(matches!(
        eng.submit("testuser", "p", "").unwrap_err(),
        E9Error::PlaintextNotAcked
    ));
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 0);
    eng.ack_plaintext();
    assert!(eng.submit("testuser", "p", "").is_ok());

    // HTTP + openRSA=1 → 不警告（47 样本形态）。
    let key = test_key_2048();
    let rsa_server = login_server(LoginOpts {
        setting: login_setting("1", "0"),
        rsa_pub: Some(spki_base64(key)),
        ..Default::default()
    });
    let mut eng2 = engine(&rsa_server.base);
    assert!(!eng2.prepare("testuser").unwrap().plaintext_warning);

    // HTTP + openRSA=0 + 验证码 → 警告与验证码叠加。
    let both = login_server(LoginOpts {
        setting: login_setting("0", "1"),
        ..Default::default()
    });
    let mut eng3 = engine(&both.base);
    let out = eng3.prepare("testuser").unwrap();
    assert!(out.plaintext_warning);
    assert!(out.captcha.is_some());
}

#[test]
fn https_open_rsa0_no_warning() {
    // HTTPS + openRSA=0（oai 样本形态）：传输层保护，不警告。
    let server = spawn_tls(|req| {
        login_handler(LoginOpts {
            setting: login_setting("0", "0"),
            ..Default::default()
        })(req)
    });
    let fp = e9_core::tls::sha256_fingerprint(&server.cert_der);
    let env = test_env("tls-warn", &server.base);
    let client =
        e9_core::OaClient::new(&env, SessionJar::new(), e9_core::TrustMode::Pinned(fp)).unwrap();
    let mut eng = e9_core::LoginEngine::new(client);
    let out = eng.prepare("testuser").unwrap();
    assert!(!out.plaintext_warning, "HTTPS 不触发明文警告");
    assert!(eng.submit("testuser", "p", "").is_ok());
}

#[test]
fn five_failures_lock_10min_and_guard_order_and_rebuild_reset() {
    let server = failed_server();
    let mut eng = eng_ready(&server.base);
    for i in 0..5 {
        eng.prepare("testuser").unwrap();
        let err = eng.submit("testuser", "p", "").unwrap_err();
        assert!(matches!(err, E9Error::ServerLoginFailed { .. }));
        assert_eq!(eng.failures(), i + 1);
        if i < 4 {
            std::thread::sleep(GAP);
        }
    }
    assert_eq!(eng.failures(), 5);
    let remaining = eng.cooldown_remaining().expect("应处于锁定");
    assert!(
        remaining.as_secs() >= 595 && remaining.as_secs() <= 600,
        "冷却应约 600s，实际 {remaining:?}"
    );

    // 守卫顺序：① NeedPrepare 先于 ③ 锁定（setting 已消费）。
    assert!(matches!(
        eng.submit("testuser", "p", "").unwrap_err(),
        E9Error::NeedPrepare
    ));
    eng.prepare("testuser").unwrap();
    // ② UserChanged 先于 ③。
    assert!(matches!(
        eng.submit("otheruser", "p", "").unwrap_err(),
        E9Error::UserChanged
    ));
    // ③ 锁定先于 ④ 3s（此刻距上次提交 <3s，若 ④ 先会判 TooFrequent）。
    let err = eng.submit("testuser", "p", "").unwrap_err();
    match err {
        E9Error::TooManyFailures { cooldown_secs } => {
            assert!((590..=600).contains(&cooldown_secs), "实际 {cooldown_secs}");
            assert!(E9Error::TooManyFailures { cooldown_secs }
                .to_string()
                .contains("秒后再试"));
        }
        other => panic!("应 TooManyFailures：{other:?}"),
    }
    assert_eq!(server.count("/api/hrm/login/checkLogin"), 5);

    // 冷却结束重建引擎（UI 实际路径）：rebuild_client → 计数归零、可正常登录。
    let ok_server = login_server(LoginOpts::default());
    let env = test_env("rebuild", &ok_server.base);
    let mut session = EnvSession {
        env_id: env.id.clone(),
        engine: eng,
        account: None,
        busy: false,
    };
    session.rebuild_client(&env).unwrap();
    session.engine.ack_plaintext();
    assert_eq!(session.engine.failures(), 0);
    assert!(session.engine.cooldown_remaining().is_none());
    session.engine.prepare("testuser").unwrap();
    assert!(session.engine.submit("testuser", "p", "").is_ok());
}

#[test]
fn success_resets_failure_count() {
    // 失败 3 次后成功 → failures=0、locked=None。
    let check = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counter = std::sync::Arc::clone(&check);
    let server = spawn(move |req| {
        let opts = if req.path_only() == "/api/hrm/login/checkLogin" {
            let n = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            LoginOpts {
                check: if n < 3 {
                    check_failed("验证码错误", "1")
                } else {
                    check_success(1)
                },
                ..Default::default()
            }
        } else {
            LoginOpts::default()
        };
        login_handler(opts)(req)
    });
    let mut eng = eng_ready(&server.base);
    for _ in 0..3 {
        eng.prepare("testuser").unwrap();
        let _ = eng.submit("testuser", "p", "").unwrap_err();
        std::thread::sleep(GAP);
    }
    assert_eq!(eng.failures(), 3);
    eng.prepare("testuser").unwrap();
    assert!(eng.submit("testuser", "p", "").is_ok());
    assert_eq!(eng.failures(), 0);
    assert!(eng.cooldown_remaining().is_none());
}

#[test]
fn prepare_clears_jar_and_old_setting() {
    // prepare 开头清 jar（新会话语义，镜像参考 prepare 重置）。
    use reqwest::cookie::CookieStore as _;
    let server = login_server(LoginOpts::default());
    let jar = SessionJar::new();
    let u = url::Url::parse(&server.base).unwrap();
    let hv = reqwest::header::HeaderValue::from_static(
        "ecology_JSessionid=TESTOLDSESSION0000000000001; Path=/",
    );
    jar.set_cookies(&mut [&hv].into_iter(), &u);
    assert!(jar.export_json().contains("TESTOLDSESSION0000000000001"));
    let mut eng = e9_core::LoginEngine::new(oa_client(&server.base, &jar));
    eng.prepare("testuser").unwrap();
    // mock 不下发 Set-Cookie：prepare 清空后 jar 应为空（旧会话不残留）。
    assert_eq!(
        jar.export_json().trim(),
        "[]",
        "prepare 必须清旧会话 Cookie"
    );
    eng.prepare("testuser").unwrap();
    assert_eq!(server.count("/api/hrm/login/getLoginForm"), 2);
}
