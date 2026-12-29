//! HTTP 传输层单测（fixtures-source §10 + §5.6 请求头）：
//! 手动重定向语义、跨源拒绝不带 Cookie、状态码语义、错误分类、日志脱敏前提。

mod common;

use common::*;
use e9_core::error::E9Error;
use e9_core::SessionJar;

/// 重定向链 handler：/r{n} → 302 /r{n+1}，/end → 200 JSON。
fn chain_handler(status: u16) -> impl Fn(&RecordedRequest) -> MockResponse {
    move |req| {
        let p = req.path_only();
        if p == "/end" {
            MockResponse::json(r#"{"ok":true}"#)
        } else if let Some(n) = p.strip_prefix("/r").and_then(|s| s.parse::<u32>().ok()) {
            MockResponse::redirect(status, &format!("/r{}", n + 1))
        } else {
            MockResponse::status(404)
        }
    }
}

#[test]
fn post_303_becomes_get_without_body() {
    let server = spawn(|req| match req.path_only() {
        "/start" => MockResponse::redirect(303, "/end"),
        "/end" => MockResponse::json("{}"),
        _ => MockResponse::status(404),
    });
    let c = oa_client(&server.base, &SessionJar::new());
    c.post_form("/start", &[("a", "1")]).unwrap();
    let end = server.find("/end").unwrap();
    assert_eq!(end.method, "GET");
    assert!(end.body.is_empty(), "303 转 GET 必须弃 body");
    assert!(end.header("content-type").is_none());
}

#[test]
fn post_301_and_302_become_get() {
    for status in [301u16, 302] {
        let server = spawn(move |req| match req.path_only() {
            "/start" => MockResponse::redirect(status, "/end"),
            "/end" => MockResponse::json("{}"),
            _ => MockResponse::status(404),
        });
        let c = oa_client(&server.base, &SessionJar::new());
        c.post_form("/start", &[("a", "1")]).unwrap();
        let end = server.find("/end").unwrap();
        assert_eq!(end.method, "GET", "status={status}");
        assert!(end.body.is_empty(), "status={status}");
    }
}

#[test]
fn post_307_and_308_preserve_method_and_body() {
    for status in [307u16, 308] {
        let server = spawn(move |req| match req.path_only() {
            "/start" => MockResponse::redirect(status, "/end"),
            "/end" => MockResponse::json("{}"),
            _ => MockResponse::status(404),
        });
        let c = oa_client(&server.base, &SessionJar::new());
        c.post_form("/start", &[("a", "1"), ("b", "x y")]).unwrap();
        let end = server.find("/end").unwrap();
        assert_eq!(end.method, "POST", "status={status}");
        assert_eq!(end.form_value("a").as_deref(), Some("1"));
        assert_eq!(end.form_value("b").as_deref(), Some("x y"));
        assert_eq!(
            end.header("content-type"),
            Some("application/x-www-form-urlencoded; charset=UTF-8")
        );
    }
}

#[test]
fn get_302_stays_get() {
    let server = spawn(|req| match req.path_only() {
        "/start" => MockResponse::redirect(302, "/end"),
        "/end" => MockResponse::json("{}"),
        _ => MockResponse::status(404),
    });
    let c = oa_client(&server.base, &SessionJar::new());
    c.get("/start").unwrap();
    assert_eq!(server.find("/end").unwrap().method, "GET");
}

#[test]
fn relative_location_joins_base() {
    let server = spawn(|req| match req.path_only() {
        "/start" => MockResponse::redirect(302, "/wui/index.html"),
        "/wui/index.html" => MockResponse::json("{}"),
        _ => MockResponse::status(404),
    });
    let c = oa_client(&server.base, &SessionJar::new());
    c.get("/start").unwrap();
    assert!(server.find("/wui/index.html").is_some());
}

#[test]
fn missing_location_rejected() {
    let server = spawn(|_| MockResponse::status(302));
    let c = oa_client(&server.base, &SessionJar::new());
    assert!(matches!(
        expect_err(c.get("/x")),
        E9Error::RedirectMissingLocation
    ));
}

#[test]
fn cross_origin_redirect_rejected_without_cookie_leak() {
    // 外部源（另一本地端口 = 不同 origin）不得收到任何请求/Cookie。
    let external = spawn(|_| MockResponse::json("{}"));
    let external_base = external.base.clone();
    let server = spawn(move |req| match req.path_only() {
        "/start" => MockResponse::redirect(302, &format!("{external_base}/sso")).with_header(
            "Set-Cookie",
            "ecology_JSessionid=TESTSESSION0000000000000001; Path=/; HttpOnly",
        ),
        _ => MockResponse::status(404),
    });
    let c = oa_client(&server.base, &SessionJar::new());
    assert!(matches!(expect_err(c.get("/start")), E9Error::SsoRedirect));
    assert_eq!(
        external.recorded().len(),
        0,
        "跨源拒绝必须发生在下一跳请求之前（Cookie 不外发）"
    );
    assert!(E9Error::SsoRedirect.to_string().contains("OA 原登录页面"));
}

#[test]
fn same_origin_redirect_carries_session_cookie() {
    let server = spawn(|req| match req.path_only() {
        "/start" => MockResponse::redirect(302, "/end").with_header(
            "Set-Cookie",
            "ecology_JSessionid=TESTSESSION0000000000000001; Path=/; HttpOnly",
        ),
        "/end" => MockResponse::json("{}"),
        _ => MockResponse::status(404),
    });
    let jar = SessionJar::new();
    let c = oa_client(&server.base, &jar);
    c.get("/start").unwrap();
    let end = server.find("/end").unwrap();
    assert!(
        end.header("cookie")
            .is_some_and(|v| v.contains("ecology_JSessionid=TESTSESSION0000000000000001")),
        "同源重定向跳必须携带会话 Cookie"
    );
    // Cookie 已入 jar（登录成功持久化的前提）。
    assert!(jar.export_json().contains("ecology_JSessionid"));
}

#[test]
fn seven_redirects_exceeds_six_hop_limit() {
    let server = spawn(chain_handler(302));
    let c = oa_client(&server.base, &SessionJar::new());
    assert!(matches!(
        expect_err(c.get("/r1")),
        E9Error::TooManyRedirects
    ));
    assert_eq!(server.recorded().len(), 6, "最多发起 6 次请求");
}

#[test]
fn six_hops_within_limit_succeeds() {
    // r1..r5 五跳重定向 + /end 200 = 6 次请求，恰在限内。
    let server = spawn(|req| {
        let p = req.path_only();
        if p == "/r5" {
            MockResponse::redirect(302, "/end")
        } else if p == "/end" {
            MockResponse::json("{}")
        } else if let Some(n) = p.strip_prefix("/r").and_then(|s| s.parse::<u32>().ok()) {
            MockResponse::redirect(302, &format!("/r{}", n + 1))
        } else {
            MockResponse::status(404)
        }
    });
    let c = oa_client(&server.base, &SessionJar::new());
    assert!(c.get("/r1").is_ok());
    assert_eq!(server.recorded().len(), 6);
}

#[test]
fn status_semantics_401_403_500() {
    for (status, check) in [(401u16, 0), (403, 1), (500, 2)] {
        let server = spawn(move |_| MockResponse::status(status));
        let c = oa_client(&server.base, &SessionJar::new());
        let err = expect_err(c.get("/x"));
        match check {
            0 => assert!(matches!(err, E9Error::SessionExpired), "实际：{err:?}"),
            1 => assert!(matches!(err, E9Error::NoPermission), "实际：{err:?}"),
            _ => assert!(matches!(err, E9Error::HttpStatus(500)), "实际：{err:?}"),
        }
    }
}

#[test]
fn non_json_body_invalid_json() {
    let server =
        spawn(|_| MockResponse::status(200).with_body("text/html", b"<!DOCTYPE html>".to_vec()));
    let c = oa_client(&server.base, &SessionJar::new());
    assert!(matches!(
        c.get_json("/x").unwrap_err(),
        E9Error::InvalidJson
    ));
}

#[test]
fn request_headers_mirror_reference() {
    let server = spawn(|_| MockResponse::json("{}"));
    let c = oa_client(&server.base, &SessionJar::new());
    c.post_form("/api/x", &[("k", "v")]).unwrap();
    let req = server.find("/api/x").unwrap();
    assert_eq!(req.header("x-requested-with"), Some("XMLHttpRequest"));
    assert_eq!(
        req.header("referer"),
        Some(format!("{}/wui/index.html", server.base).as_str())
    );
    assert_eq!(req.header("origin"), Some(server.base.as_str()));
    assert_eq!(
        req.header("content-type"),
        Some("application/x-www-form-urlencoded; charset=UTF-8")
    );
    assert!(req
        .header("accept")
        .is_some_and(|v| v.contains("application/json")));

    c.get("/api/y").unwrap();
    let get = server.find("/api/y").unwrap();
    assert_eq!(get.header("x-requested-with"), Some("XMLHttpRequest"));
    assert!(
        get.header("content-type").is_none(),
        "GET 不带表单 Content-Type"
    );
}

#[test]
fn base_path_prefix_preserved() {
    // 子路径部署：base 含 /sub，请求 path 字符串拼接（镜像参考 new URL(base+path)）。
    let server = spawn(|_| MockResponse::json("{}"));
    let base = format!("{}/sub", server.base);
    let c = oa_client(&base, &SessionJar::new());
    c.get("/api/hrm/login/getAccountList").unwrap();
    assert!(server.find("/sub/api/hrm/login/getAccountList").is_some());
}

#[test]
fn timeout_error_classified() {
    let server = spawn(|_| {
        std::thread::sleep(std::time::Duration::from_millis(400));
        MockResponse::json("{}")
    });
    let c = oa_client_timeout(
        &server.base,
        &SessionJar::new(),
        std::time::Duration::from_millis(100),
    );
    assert!(matches!(expect_err(c.get("/x")), E9Error::Timeout));
}

#[test]
fn connection_failure_classified_network() {
    // 确定性传输失败：本地端口 accept 后立即断开（无 HTTP 响应）→ Network。
    // （释放端口再连接的方式在并行测试下会被其他 mock 抢占端口，弃用。）
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            drop(stream);
        }
    });
    let c = oa_client(&format!("http://127.0.0.1:{port}"), &SessionJar::new());
    let err = expect_err(c.get("/x"));
    assert!(matches!(err, E9Error::Network), "实际：{err:?}");
    handle.join().unwrap();
}
