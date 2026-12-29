//! TLS 单测（fixtures-source §7 / tech-design §5.5）：
//! PinnedVerifier 指纹比对（含 CA 有效但指纹变）、CapturingVerifier 一律拒绝、
//! 本地自签 HTTPS 握手期拒绝/放行/分类、TOFU 零应用数据外发。
//!
//! 自签证书运行时生成（内存私钥，不落盘）；完整公网 TLS 环境交互归 E2E #7。

mod common;

use common::*;
use e9_core::error::E9Error;
use e9_core::tls::{
    capture_peer_cert, format_fingerprint, sha256_fingerprint, CapturingVerifier, PinnedVerifier,
    TrustMode,
};
use e9_core::{OaClient, SessionJar};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// 直接 verifier 判定（不依赖网络）
// ---------------------------------------------------------------------------

/// 恒通过/恒拒绝的 inner verifier（模拟「CA 校验有效」的 OS 信任库）。
#[derive(Debug)]
struct FixedInner {
    ok: bool,
}

impl rustls::client::danger::ServerCertVerifier for FixedInner {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if self.ok {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ))
        }
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![rustls::SignatureScheme::RSA_PKCS1_SHA256]
    }
}

fn cert(der: &[u8]) -> rustls::pki_types::CertificateDer<'_> {
    rustls::pki_types::CertificateDer::from(der.to_vec())
}

fn verify(
    v: &PinnedVerifier,
    der: &[u8],
) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
    use rustls::client::danger::ServerCertVerifier as _;
    v.verify_server_cert(
        &cert(der),
        &[],
        &rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        &[],
        rustls::pki_types::UnixTime::now(),
    )
}

#[test]
fn pinned_match_accepts_mismatch_rejects_even_if_ca_valid() {
    let der_a = b"test-certificate-der-A".to_vec();
    let der_b = b"test-certificate-der-B".to_vec();
    let pin = sha256_fingerprint(&der_a);
    // inner 恒通过 = 「CA 有效」场景：pin 匹配放行，pin 不匹配仍拒绝。
    let v = PinnedVerifier::new(Arc::new(FixedInner { ok: true }), Some(pin));
    assert!(verify(&v, &der_a).is_ok(), "指纹匹配应放行");
    let err = verify(&v, &der_b).unwrap_err();
    assert!(
        matches!(
            err,
            rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure
            )
        ),
        "CA 有效但指纹变更必须握手期拒绝：{err:?}"
    );
}

#[test]
fn no_pin_delegates_to_inner_strict() {
    let der = b"test-certificate-der".to_vec();
    let ok = PinnedVerifier::new(Arc::new(FixedInner { ok: true }), None);
    assert!(verify(&ok, &der).is_ok());
    let bad = PinnedVerifier::new(Arc::new(FixedInner { ok: false }), None);
    assert!(verify(&bad, &der).is_err(), "无 pin 委托 OS 信任库严格校验");
}

#[test]
fn capturing_verifier_records_and_always_aborts() {
    use rustls::client::danger::ServerCertVerifier as _;
    let captured: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let v = CapturingVerifier::new(
        Arc::clone(&captured),
        vec![rustls::SignatureScheme::RSA_PKCS1_SHA256],
    );
    let der = b"captured-leaf-der".to_vec();
    let r = v.verify_server_cert(
        &cert(&der),
        &[],
        &rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        &[],
        rustls::pki_types::UnixTime::now(),
    );
    assert!(r.is_err(), "TOFU 捕获必须一律中止握手");
    assert_eq!(captured.lock().unwrap().take(), Some(der));
}

#[test]
fn fingerprint_hash_and_display_format() {
    // SHA-256("abc") 已知向量。
    let fp = sha256_fingerprint(b"abc");
    let hex: String = fp.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let display = format_fingerprint(&fp);
    assert!(display.starts_with("BA:78:16:BF"));
    assert_eq!(display.len(), 32 * 3 - 1);
}

// ---------------------------------------------------------------------------
// 本地自签 HTTPS 握手期行为（运行时证据）
// ---------------------------------------------------------------------------

fn tls_login_handler(req: &RecordedRequest) -> MockResponse {
    login_handler(LoginOpts::default())(req)
}

#[test]
fn strict_mode_rejects_self_signed_at_handshake() {
    let server = spawn_tls(tls_login_handler);
    let env = test_env("tls-strict", &server.base);
    let client = OaClient::new(&env, SessionJar::new(), TrustMode::Strict).unwrap();
    let err = expect_err(client.get("/api/hrm/login/getAccountList"));
    assert!(matches!(err, E9Error::TlsUntrusted), "实际：{err:?}");
    assert_eq!(
        server.app_bytes.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "握手期拒绝：零应用数据外发"
    );
}

#[test]
fn pinned_match_handshake_succeeds() {
    let server = spawn_tls(tls_login_handler);
    let fp = sha256_fingerprint(&server.cert_der);
    let env = test_env("tls-pin-ok", &server.base);
    let client = OaClient::new(&env, SessionJar::new(), TrustMode::Pinned(fp)).unwrap();
    let resp = client.get("/api/hrm/login/getAccountList").unwrap();
    assert_eq!(resp.status, 200);
    assert!(server.app_bytes.load(std::sync::atomic::Ordering::SeqCst) > 0);
}

#[test]
fn pinned_mismatch_handshake_rejected_as_fingerprint_changed() {
    let server = spawn_tls(tls_login_handler);
    let wrong_pin = sha256_fingerprint(b"a-different-certificate");
    let env = test_env("tls-pin-bad", &server.base);
    let client = OaClient::new(&env, SessionJar::new(), TrustMode::Pinned(wrong_pin)).unwrap();
    let err = expect_err(client.get("/api/hrm/login/getAccountList"));
    assert!(
        matches!(err, E9Error::FingerprintChanged),
        "Pinned 模式证书错误必须分类为 FingerprintChanged（与 TlsUntrusted 可区分）：{err:?}"
    );
    assert_eq!(
        server.app_bytes.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "pin 不匹配握手期拒绝：零应用数据外发"
    );
    assert!(err.to_string().contains("指纹已变更"));
}

#[test]
fn tofu_capture_returns_leaf_der_with_zero_app_data() {
    let server = spawn_tls(tls_login_handler);
    let base = url::Url::parse(&server.base).unwrap();
    let der = capture_peer_cert(&base).unwrap();
    assert_eq!(der, server.cert_der, "捕获的必须是服务器叶子证书 DER");
    assert_eq!(
        server.app_bytes.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "TOFU 探针零应用数据外发（握手在证书阶段中止）"
    );
    // 捕获指纹与直接计算一致 → 信任后可用 Pinned 放行。
    let fp = sha256_fingerprint(&der);
    let env = test_env("tls-tofu", &server.base);
    let client = OaClient::new(&env, SessionJar::new(), TrustMode::Pinned(fp)).unwrap();
    assert!(client.get("/api/hrm/login/getAccountList").is_ok());
}

#[test]
fn tofu_probe_http_base_returns_network() {
    // http base 无证书可捕获 → Network（不 panic）。
    let server = spawn(|_| MockResponse::json("{}"));
    let base = url::Url::parse(&server.base).unwrap();
    assert!(matches!(
        capture_peer_cert(&base).unwrap_err(),
        E9Error::Network
    ));
}

#[test]
fn startup_tls_untrusted_routes_to_tls_prompt() {
    let _k = keyring_guard();
    let server = spawn_tls(tls_login_handler);
    let id = unique_env_id("tlsprompt");
    let secrets = test_secrets();
    let env = test_env(&id, &server.base);
    secrets
        .set(&id, e9_core::secrets::SecretKind::Password, "testpass")
        .unwrap();
    let (session, outcome) = e9_core::session::startup_check(&env, secrets);
    assert!(
        matches!(outcome, e9_core::session::StartupOutcome::TlsPrompt),
        "实际：{outcome:?}"
    );
    assert!(session.is_some());
    let _ = secrets.delete(&id, e9_core::secrets::SecretKind::Password);
    let _ = secrets.delete(&id, e9_core::secrets::SecretKind::Cookies);
}
