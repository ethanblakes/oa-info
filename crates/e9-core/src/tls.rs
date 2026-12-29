//! TLS 层：严格证书校验 + 指纹固定 + TOFU 捕获（tech-design §5.5）。
//!
//! - 默认 [`TrustMode::Strict`]：委托 rustls-platform-verifier（OS 信任库）严格校验；
//! - [`TrustMode::Pinned`]：比对叶子证书 SHA-256 指纹，不匹配即在握手期拒绝
//!   （含「CA 有效但指纹已变」的中间人场景）；
//! - [`capture_peer_cert`]：TOFU 一次性探针，握手在证书阶段中止，零应用数据外发。
//!
//! CryptoProvider 显式使用 aws-lc-rs，避免多 provider feature 歧义。
//! 实现镜像 spike/src/main.rs 已验证骨架（rustls 0.23.49 API）。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use crate::cookies::SessionJar;
use crate::error::{E9Error, Result};

/// 请求整体超时（镜像参考实现 AbortSignal.timeout(15000)）。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// 连接超时。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 计算证书 DER 的 SHA-256 指纹。
pub fn sha256_fingerprint(der: &[u8]) -> [u8; 32] {
    Sha256::digest(der).into()
}

/// 指纹展示格式：大写十六进制冒号分组（"AB:CD:…"）。
pub fn format_fingerprint(fp: &[u8; 32]) -> String {
    fp.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// 证书信任模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustMode {
    /// 严格校验：OS 信任库（rustls-platform-verifier）。
    Strict,
    /// 指纹固定：叶子证书 SHA-256 必须等于该值，否则握手期拒绝。
    Pinned([u8; 32]),
}

/// 指纹固定 verifier：有 pin 比对叶子 SHA-256；无 pin 委托 OS 信任库严格校验。
///
/// 签名校验与算法列表始终委托 inner（pin 只替代证书链信任判定，不替代握手签名）。
#[derive(Debug)]
pub struct PinnedVerifier {
    inner: Arc<dyn rustls::client::danger::ServerCertVerifier>,
    pinned: Option<[u8; 32]>,
}

impl PinnedVerifier {
    /// 构造 verifier：`pinned = None` 即纯严格模式。
    pub fn new(
        inner: Arc<dyn rustls::client::danger::ServerCertVerifier>,
        pinned: Option<[u8; 32]>,
    ) -> Self {
        Self { inner, pinned }
    }
}

impl rustls::client::danger::ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        intermediates: &[rustls::pki_types::CertificateDer<'_>],
        server_name: &rustls::pki_types::ServerName<'_>,
        ocsp_response: &[u8],
        now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if let Some(pin) = self.pinned {
            if sha256_fingerprint(end_entity.as_ref()) == pin {
                return Ok(rustls::client::danger::ServerCertVerified::assertion());
            }
            // 指纹不匹配（含 CA 有效但证书已更换）：握手期拒绝。
            // 上层按 TrustMode::Pinned 把证书错误分类为 FingerprintChanged。
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ));
        }
        self.inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }

    fn root_hint_subjects(&self) -> Option<&[rustls::DistinguishedName]> {
        self.inner.root_hint_subjects()
    }
}

/// TOFU 捕获 verifier：记录叶子 DER 后一律拒绝，握手在证书阶段中止，零应用数据外发。
#[derive(Debug)]
pub struct CapturingVerifier {
    captured: Arc<Mutex<Option<Vec<u8>>>>,
    schemes: Vec<rustls::SignatureScheme>,
}

impl CapturingVerifier {
    /// 构造捕获 verifier；`captured` 与调用方共享，握手后取出叶子 DER。
    pub fn new(
        captured: Arc<Mutex<Option<Vec<u8>>>>,
        schemes: Vec<rustls::SignatureScheme>,
    ) -> Self {
        Self { captured, schemes }
    }
}

impl rustls::client::danger::ServerCertVerifier for CapturingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        *self.captured.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(end_entity.as_ref().to_vec());
        Err(rustls::Error::InvalidCertificate(
            rustls::CertificateError::ApplicationVerificationFailure,
        ))
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        unreachable!("capturing verifier always aborts at verify_server_cert")
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        unreachable!("capturing verifier always aborts at verify_server_cert")
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.schemes.clone()
    }
}

/// 显式 aws-lc-rs provider（tech-design §5.5：避免多 provider feature 歧义）。
fn aws_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// 构建带 Cookie jar 的 blocking Client：手动重定向 + 15s/10s 超时 + 指定信任模式。
///
/// TLS 栈初始化失败归为 [`E9Error::Network`]（本地 TLS 环境异常，细节仅记日志）。
pub fn build_client(jar: &SessionJar, trust: TrustMode) -> Result<reqwest::blocking::Client> {
    let provider = aws_provider();
    let inner = rustls_platform_verifier::Verifier::new(provider.clone()).map_err(|e| {
        tracing::error!("platform verifier 初始化失败: {e}");
        E9Error::Network
    })?;
    let pinned = match trust {
        TrustMode::Strict => None,
        TrustMode::Pinned(fp) => Some(fp),
    };
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| {
            tracing::error!("rustls 协议版本配置失败: {e}");
            E9Error::Network
        })?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier::new(Arc::new(inner), pinned)))
        .with_no_client_auth();
    reqwest::blocking::Client::builder()
        .no_proxy()
        .use_preconfigured_tls(config)
        .cookie_provider(Arc::new(jar.clone()))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|e| {
            tracing::error!("HTTP client 构建失败: {e}");
            E9Error::Network
        })
}

/// TOFU 一次性探针：用 [`CapturingVerifier`] 建临时 Client 请求 base，
/// 预期 TLS 握手在证书阶段失败；返回捕获的叶子证书 DER。
///
/// 无捕获（网络不可达 / base 为 http 等）→ [`E9Error::Network`]。
/// 探针不带 Cookie jar，不发送任何应用数据。
pub fn capture_peer_cert(base: &url::Url) -> Result<Vec<u8>> {
    let captured: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let provider = aws_provider();
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| {
            tracing::error!("rustls 协议版本配置失败: {e}");
            E9Error::Network
        })?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(CapturingVerifier::new(
            captured.clone(),
            provider
                .signature_verification_algorithms
                .supported_schemes(),
        )))
        .with_no_client_auth();
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .use_preconfigured_tls(config)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|e| {
            tracing::error!("TOFU client 构建失败: {e}");
            E9Error::Network
        })?;
    // 预期握手失败；请求结果本身不影响判定，以是否捕获到 DER 为准。
    let outcome = client.get(base.as_str()).send();
    let der = captured
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .ok_or_else(|| {
            tracing::debug!(ok = outcome.is_ok(), "TOFU 探针未捕获到证书");
            E9Error::Network
        })?;
    Ok(der)
}
