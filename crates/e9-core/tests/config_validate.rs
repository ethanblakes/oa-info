//! base_url 校验单测（tech-design §5.2 / 偏差 #6：允许子路径，拒 userinfo/query/hash/非 http(s)）。
//!
//! config::load/save 的原子写/损坏重建依赖全局 config_path()（真实用户配置目录，
//! 无路径注入缝）——单测不触碰真实用户配置，归 E2E #6 人工核查（见 test-report）。

mod common;

use e9_core::config::validate_base_url;
use e9_core::error::E9Error;

#[test]
fn valid_urls_accepted() {
    for s in [
        "https://oai.zmc.link",
        "http://47.102.252.167:8080",
        "https://oa.example.com:8443",
        "https://oa.example.com/subpath", // 子路径部署（偏差 #6）
        "  https://oai.zmc.link/  ",      // trim + 去尾斜杠
    ] {
        assert!(validate_base_url(s).is_ok(), "应接受：{s}");
    }
    let u = validate_base_url("https://oai.zmc.link/").unwrap();
    assert_eq!(u.origin().ascii_serialization(), "https://oai.zmc.link");
}

#[test]
fn invalid_urls_rejected_with_chinese_message() {
    for s in [
        "ftp://oa.example.com",
        "oa.example.com",                   // 无 scheme
        "https://user:pass@oa.example.com", // userinfo
        "https://user@oa.example.com",      // 仅用户名
        "https://oa.example.com/?x=1",      // query
        "https://oa.example.com/#frag",     // hash
        "https://oa.example.com/path?q=1",  // 子路径 + query
        "",
        "not a url",
    ] {
        let err = validate_base_url(s).unwrap_err();
        match err {
            E9Error::Config(msg) => {
                assert!(msg.contains("服务器地址无效"), "实际：{msg}");
                assert!(msg.contains("http(s)://"));
            }
            other => panic!("应 Config 错误：{other:?}（输入 {s}）"),
        }
    }
}

#[test]
fn keepalive_config_defaults_and_clamping() {
    use e9_core::config::{
        AppConfig, KeepaliveConfig, DEFAULT_KEEPALIVE_INTERVAL_SECS, MAX_KEEPALIVE_INTERVAL_SECS,
        MIN_KEEPALIVE_INTERVAL_SECS,
    };

    let def = KeepaliveConfig::default();
    assert!(def.enabled);
    assert_eq!(def.interval_secs, DEFAULT_KEEPALIVE_INTERVAL_SECS);
    assert_eq!(def.clamped_interval_secs(), 120);

    // 兼容旧版 config.json（缺省 keepalive 字段时回退默认 2 分钟开启）。
    let cfg: AppConfig = serde_json::from_str(r#"{"version":1,"environments":[]}"#).unwrap();
    assert!(cfg.keepalive.enabled);
    assert_eq!(cfg.keepalive.interval_secs, 120);

    // 边界钳制：过小或过大都被钳制在安全区间。
    let too_small = KeepaliveConfig {
        enabled: true,
        interval_secs: 1,
    };
    assert_eq!(too_small.clamped_interval_secs(), MIN_KEEPALIVE_INTERVAL_SECS);

    let too_large = KeepaliveConfig {
        enabled: true,
        interval_secs: 99_999,
    };
    assert_eq!(too_large.clamped_interval_secs(), MAX_KEEPALIVE_INTERVAL_SECS);
}
