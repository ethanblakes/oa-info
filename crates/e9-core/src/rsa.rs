//! 登录 RSA 变换（tech-design §5.7，镜像 har-findings §3 + 参考 login）。
//!
//! `openRSA == "1"` 时 loginid 与 password **都**变换：
//! `base64(RSA_PKCS1v15(value + rsa_code)) + rsa_flag`（rsa_flag 通常为 "``RSA``"）。
//! 超长按 chars 每 240 分段、各段加密后 base64 顺序拼接，末尾追加一次 rsa_flag。
//!
//! 任何失败 → [`E9Error::RsaEncrypt`]，**禁止静默降级明文**。

use base64::Engine as _;
use rsa::pkcs8::DecodePublicKey as _;

use crate::error::{E9Error, Result};
use crate::http::OaClient;

/// 分段长度（按字符计；240 字符分段需 ≥2048-bit 密钥，常规凭证单段）。
const SEGMENT_CHARS: usize = 240;

/// GetRsaInfo 返回的登录加密配置。
#[derive(Debug, Clone)]
pub struct RsaInfo {
    /// base64 SPKI 公钥。
    pub rsa_pub: String,
    /// 加密前追加到明文尾部的随机码。
    pub rsa_code: String,
    /// 密文尾部标记（通常 "``RSA``"）。
    pub rsa_flag: String,
}

/// 拉取登录加密配置：GET /rsa/weaver.rsa.GetRsaInfo?ts={millis}。
///
/// - HTTP 404 → [`RejectReason::Sm2`]（openRSA=1 但 RSA 端点不存在 = 国密 SM2-only 部署，
///   判定表见 tech-design §5.8；本函数仅在 openRSA=1 链路上被调用）；
/// - rsa_pub / rsa_flag 非空字符串、rsa_code 为字符串，否则 [`E9Error::RsaInfo`]。
///
/// [`RejectReason::Sm2`]: crate::error::RejectReason::Sm2
pub fn fetch_rsa_info(client: &OaClient) -> Result<RsaInfo> {
    let path = format!("/rsa/weaver.rsa.GetRsaInfo?ts={}", now_millis());
    let data = client.get_json(&path).map_err(|e| match e {
        E9Error::HttpStatus(404) => E9Error::Reject(crate::error::RejectReason::Sm2),
        other => other,
    })?;
    let rsa_pub = data.get("rsa_pub").and_then(|v| v.as_str()).unwrap_or("");
    let rsa_flag = data.get("rsa_flag").and_then(|v| v.as_str()).unwrap_or("");
    let rsa_code = data.get("rsa_code").and_then(|v| v.as_str());
    if rsa_pub.is_empty() || rsa_flag.is_empty() || rsa_code.is_none() {
        return Err(E9Error::RsaInfo);
    }
    Ok(RsaInfo {
        rsa_pub: rsa_pub.to_string(),
        rsa_code: rsa_code.unwrap_or("").to_string(),
        rsa_flag: rsa_flag.to_string(),
    })
}

/// RSA 变换：`base64(PKCS1v15(value + rsa_code))` 分段拼接 + 末尾一次 rsa_flag。
///
/// 失败一律 [`E9Error::RsaEncrypt`]（密钥无效 / 明文超长 / RNG 失败），不降级明文。
pub fn rsa_transform(value: &str, info: &RsaInfo) -> Result<String> {
    let spki = base64::engine::general_purpose::STANDARD
        .decode(info.rsa_pub.as_bytes())
        .map_err(|_| E9Error::RsaEncrypt)?;
    let key = rsa::PublicKey::from_public_key_der(&spki).map_err(|_| E9Error::RsaEncrypt)?;
    let full = format!("{value}{}", info.rsa_code);
    let chars: Vec<char> = full.chars().collect();
    let mut out = String::new();
    if chars.is_empty() {
        // 空明文仍加密一段（镜像参考实现对空 Buffer 的行为；正常凭证不会为空）。
        let cipher = key.pkcs1v15_encrypt(b"").map_err(|_| E9Error::RsaEncrypt)?;
        out.push_str(&base64::engine::general_purpose::STANDARD.encode(cipher));
    } else {
        for segment in chars.chunks(SEGMENT_CHARS) {
            let text: String = segment.iter().collect();
            let cipher = key
                .pkcs1v15_encrypt(text.as_bytes())
                .map_err(|_| E9Error::RsaEncrypt)?;
            out.push_str(&base64::engine::general_purpose::STANDARD.encode(cipher));
        }
    }
    out.push_str(&info.rsa_flag);
    Ok(out)
}

/// 当前 Unix 毫秒时间戳（缓存穿透参数）。
fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
