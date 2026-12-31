//! Cookie jar 单测（fixtures-source §8）：export→import 运行时往返（含 HttpOnly/
//! 会话级）、损坏导入空 jar 不 panic、clear、URL 匹配、与 reqwest 的运行时集成。
//! Cookie 值全部构造；Cookie 名为协议事实（har-findings 探测确认）。

mod common;

use common::*;
use e9_core::SessionJar;
use reqwest::cookie::CookieStore as _;
use reqwest::header::HeaderValue;

fn set_cookie(jar: &SessionJar, url: &str, raw: &str) {
    let u = url::Url::parse(url).unwrap();
    let hv = HeaderValue::from_str(raw).unwrap();
    jar.set_cookies(&mut [&hv].into_iter(), &u);
}

/// fixtures-source §8 四条构造 Cookie（HttpOnly/会话级/path/domain）。
fn populated_jar() -> SessionJar {
    let jar = SessionJar::new();
    set_cookie(
        &jar,
        "https://oai.zmc.link/",
        "ecology_JSessionid=TESTSESSION0000000000000001; Path=/; HttpOnly",
    );
    set_cookie(
        &jar,
        "https://oai.zmc.link/",
        "__randcode__=00000000-0000-0000-0000-000000000003; Path=/; HttpOnly",
    );
    set_cookie(
        &jar,
        "http://47.102.252.167:8080/",
        "__clusterSessionCookieName=TESTCLUSTER0000000000000001; Path=/",
    );
    set_cookie(
        &jar,
        "http://47.102.252.167:8080/",
        "__clusterSessionIDCookieName=00000000-0000-0000-0000-000000000004; Path=/",
    );
    jar
}

#[test]
fn export_import_roundtrip_preserves_all_four_cookies() {
    let jar = populated_jar();
    let json = jar.export_json();
    // 会话级（无 Expires/Max-Age）与 HttpOnly 必须全量导出。
    assert!(json.contains("ecology_JSessionid"));
    assert!(json.contains("TESTSESSION0000000000000001"));
    assert!(json.contains("__randcode__"));
    assert!(json.contains("__clusterSessionCookieName"));
    assert!(json.contains("__clusterSessionIDCookieName"));
    // cookie_store 0.22 serde 格式：HttpOnly 保留在 raw_cookie 串内。
    assert!(json.contains("HttpOnly"), "HttpOnly 属性须保留：{json}");

    let restored = SessionJar::import_json(&json).unwrap();
    let u1 = url::Url::parse("https://oai.zmc.link/wui/index.html").unwrap();
    let h1 = restored.cookies(&u1).expect("oai 域应有 Cookie");
    let s1 = h1.to_str().unwrap();
    assert!(s1.contains("ecology_JSessionid=TESTSESSION0000000000000001"));
    assert!(s1.contains("__randcode__=00000000-0000-0000-0000-000000000003"));
    let u2 = url::Url::parse("http://47.102.252.167:8080/api/x").unwrap();
    let h2 = restored.cookies(&u2).expect("47 域应有 Cookie");
    let s2 = h2.to_str().unwrap();
    assert!(s2.contains("__clusterSessionCookieName=TESTCLUSTER0000000000000001"));
    assert!(s2.contains("__clusterSessionIDCookieName=00000000-0000-0000-0000-000000000004"));
    // 往返后再次导出仍含全量四条（会话级未丢；导出顺序不保证，按名断言）。
    let again = restored.export_json();
    for name in [
        "ecology_JSessionid",
        "__randcode__",
        "__clusterSessionCookieName",
        "__clusterSessionIDCookieName",
    ] {
        assert!(again.contains(name), "二次导出丢失 {name}");
    }
}

#[test]
fn corrupt_import_yields_empty_jar_without_panic() {
    for bad in ["{not json", "[]", "", "null", "{\"x\":1}"] {
        let jar = SessionJar::import_json(bad).unwrap();
        let u = url::Url::parse("https://oai.zmc.link/").unwrap();
        assert!(jar.cookies(&u).is_none(), "损坏导入应为空 jar：{bad:?}");
        assert_eq!(jar.export_json().trim(), "[]");
    }
}

#[test]
fn clear_empties_jar_and_url_matching() {
    let jar = populated_jar();
    // 不匹配域 → None。
    let other = url::Url::parse("https://unrelated.example.com/").unwrap();
    assert!(jar.cookies(&other).is_none());
    jar.clear();
    assert_eq!(jar.export_json().trim(), "[]");
    let u = url::Url::parse("https://oai.zmc.link/").unwrap();
    assert!(jar.cookies(&u).is_none());
}

#[test]
fn expired_cookie_skipped_on_import() {
    let jar = SessionJar::new();
    set_cookie(
        &jar,
        "https://oai.zmc.link/",
        "old_session=TESTEXPIRED000000000000001; Path=/; Max-Age=0",
    );
    let json = jar.export_json();
    let restored = SessionJar::import_json(&json).unwrap();
    let u = url::Url::parse("https://oai.zmc.link/").unwrap();
    assert!(restored.cookies(&u).is_none(), "导入须跳过已过期条目");
}

#[test]
fn runtime_set_cookie_flows_through_reqwest_and_roundtrips() {
    // 运行时集成：mock server Set-Cookie → jar 自动入库 → export → import →
    // 新客户端请求携带 Cookie（B+C 启动验证的完整链路）。
    let server = spawn(|req| match req.path_only() {
        "/login" => MockResponse::json("{}").with_header(
            "Set-Cookie",
            "ecology_JSessionid=TESTSESSION0000000000000002; Path=/; HttpOnly",
        ),
        "/api/hrm/login/getAccountList" => MockResponse::json_value(&account_body("1")),
        _ => MockResponse::status(404),
    });
    let jar = SessionJar::new();
    let c = oa_client(&server.base, &jar);
    c.post_form("/login", &[("loginid", "testuser")]).unwrap();
    let json = jar.export_json();
    assert!(json.contains("TESTSESSION0000000000000002"));

    // 模拟重启：新 jar 从 JSON 恢复，新客户端验证会话。
    let restored = SessionJar::import_json(&json).unwrap();
    let c2 = oa_client(&server.base, &restored);
    let account = e9_core::protocol::get_account_list(&c2).unwrap();
    assert_eq!(account.userid, "1");
    let req = server.find("/api/hrm/login/getAccountList").unwrap();
    assert!(
        req.header("cookie")
            .is_some_and(|v| v.contains("ecology_JSessionid=TESTSESSION0000000000000002")),
        "恢复的会话 Cookie 必须随请求发送"
    );
}

#[test]
fn large_cluster_cookie_jar_compresses_and_roundtrips() {
    let jar = SessionJar::new();
    for i in 0..15 {
        set_cookie(
            &jar,
            "https://cluster.example.com/",
            &format!("cluster_cookie_{i}=VAL_{i:04}_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789; Path=/; HttpOnly"),
        );
    }
    let exported = jar.export_json();
    assert!(
        exported.starts_with("gz:"),
        "大体积 Cookie 集合应自动启用 gzip 压缩"
    );
    assert!(
        exported.len() < 1200,
        "压缩后应显著小于 Windows 凭据上限，实际 {} 字节",
        exported.len()
    );
    let restored = SessionJar::import_json(&exported).unwrap();
    let u = url::Url::parse("https://cluster.example.com/api/test").unwrap();
    let header = restored.cookies(&u).expect("恢复后应包含全部集群 Cookie");
    let s = header.to_str().unwrap();
    assert!(s.contains("cluster_cookie_0=VAL_0000_"));
    assert!(s.contains("cluster_cookie_14=VAL_0014_"));
}
