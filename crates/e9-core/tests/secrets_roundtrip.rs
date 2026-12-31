//! SecretStore 运行时往返单测（tech-design §5.3）。
//!
//! 使用真实后端（Windows 凭据管理器；无桌面会话环境自动降级 MemoryOnly），
//! 唯一测试 env id 隔离 + 结束删除清理；探针条目由 probe() 自行清理。
//! 断言对 Keyring / MemoryOnly 两种后端均成立（降级语义本身是验收项）。

mod common;

use common::*;
use e9_core::secrets::{SecretKind, SecretStore};

#[test]
fn set_get_delete_roundtrip_two_entries_per_env() {
    let _k = keyring_guard();
    let secrets = test_secrets();
    let id = unique_env_id("secrets");
    // 两条独立条目互不串扰。
    secrets
        .set(&id, SecretKind::Password, "test-pass-value")
        .unwrap();
    secrets
        .set(&id, SecretKind::Cookies, "[{\"test\":\"cookie-json\"}]")
        .unwrap();
    assert_eq!(
        secrets.get(&id, SecretKind::Password).unwrap().as_deref(),
        Some("test-pass-value")
    );
    assert_eq!(
        secrets.get(&id, SecretKind::Cookies).unwrap().as_deref(),
        Some("[{\"test\":\"cookie-json\"}]")
    );
    // 覆盖写。
    secrets
        .set(&id, SecretKind::Password, "rotated-value")
        .unwrap();
    assert_eq!(
        secrets.get(&id, SecretKind::Password).unwrap().as_deref(),
        Some("rotated-value")
    );
    // 删除一条不影响另一条。
    secrets.delete(&id, SecretKind::Cookies).unwrap();
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_none());
    assert!(secrets.get(&id, SecretKind::Password).unwrap().is_some());
    // 清理。
    secrets.delete(&id, SecretKind::Password).unwrap();
    assert!(secrets.get(&id, SecretKind::Password).unwrap().is_none());
}

#[test]
fn delete_missing_entry_is_ok_and_get_missing_is_none() {
    let _k = keyring_guard();
    let secrets = test_secrets();
    let id = unique_env_id("missing");
    assert!(secrets.get(&id, SecretKind::Password).unwrap().is_none());
    assert!(
        secrets.delete(&id, SecretKind::Password).is_ok(),
        "无条目删除视为成功"
    );
    assert!(secrets.delete(&id, SecretKind::Cookies).is_ok());
}

#[test]
fn debug_output_contains_no_values() {
    let _k = keyring_guard();
    let secrets = test_secrets();
    let id = unique_env_id("debug");
    secrets
        .set(&id, SecretKind::Password, "super-secret-test-value")
        .unwrap();
    let dbg = format!("{secrets:?}");
    assert!(
        !dbg.contains("super-secret-test-value"),
        "Debug 不得泄漏凭证值"
    );
    let jar = e9_core::SessionJar::new();
    assert!(
        !format!("{jar:?}").contains("ecology"),
        "SessionJar Debug 脱敏"
    );
    secrets.delete(&id, SecretKind::Password).unwrap();
}

#[test]
fn probe_reports_persistence_flag() {
    let _k = keyring_guard();
    // is_persistent 与后端一致：Windows 桌面会话应为 true；降级环境 false 也合法。
    let store = SecretStore::probe();
    let persistent = store.is_persistent();
    // 无论后端如何，基本读写必须可用（降级不阻断功能）。
    let id = unique_env_id("probe");
    store.set(&id, SecretKind::Password, "x").unwrap();
    assert_eq!(
        store.get(&id, SecretKind::Password).unwrap().as_deref(),
        Some("x")
    );
    store.delete(&id, SecretKind::Password).unwrap();
    println!("keyring backend persistent = {persistent}");
}

#[test]
fn large_secret_chunked_roundtrip_survives_windows_limit() {
    let _k = keyring_guard();
    let secrets = test_secrets();
    let id = unique_env_id("large_chunked");
    // 构造 4096 字节（远超 Windows 凭据管理器 2560 字节上限）
    let big: String = (0..128)
        .map(|i| format!("cookie_{i:03}=ABCDEFGHIJKLMNOPQRSTUVWXYZ0123;"))
        .collect();
    assert!(big.len() > 3500);

    secrets.set(&id, SecretKind::Cookies, &big).unwrap();
    assert_eq!(
        secrets.get(&id, SecretKind::Cookies).unwrap().as_deref(),
        Some(big.as_str())
    );
    // 覆盖为短值应自动清理多余分片并正确读回
    secrets.set(&id, SecretKind::Cookies, "short").unwrap();
    assert_eq!(
        secrets.get(&id, SecretKind::Cookies).unwrap().as_deref(),
        Some("short")
    );
    // 删除后读回 None
    secrets.delete(&id, SecretKind::Cookies).unwrap();
    assert!(secrets.get(&id, SecretKind::Cookies).unwrap().is_none());
}
