//! RSA 变换单测（fixtures-source §5；review-report 复审建议：解密等价 + 结构等价，
//! 非逐字节等价——PKCS1v15 加密填充随机，密文不可能与参考逐字节相同）。
//!
//! 测试密钥对运行时生成（2048/1024-bit），fixture 不存私钥；rsa_code/rsa_flag 为
//! HAR 公开样本值。断言：私钥解密 == 值+rsa_code、分段顺序、末尾 rsa_flag 仅一次。

mod common;

use base64::Engine as _;
use common::*;
use e9_core::error::{E9Error, RejectReason};
use e9_core::rsa::{fetch_rsa_info, rsa_transform, RsaInfo};

const B64: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::STANDARD;

fn info_for(key: &rsa::PrivateKey) -> RsaInfo {
    RsaInfo {
        rsa_pub: spki_base64(key),
        rsa_code: "716b1486".into(),
        rsa_flag: "``RSA``".into(),
    }
}

/// 去掉末尾一次 rsa_flag 后 base64 解码。
fn strip_flag(out: &str) -> Vec<u8> {
    let body = out
        .strip_suffix("``RSA``")
        .expect("输出必须以 rsa_flag 结尾");
    assert!(!body.contains("``RSA``"), "rsa_flag 只允许末尾出现一次");
    B64.decode(body).expect("base64 解码")
}

#[test]
fn single_segment_decrypt_equivalence() {
    let key = test_key_2048();
    let info = info_for(key);
    for value in ["testuser", "testpass123", "中文账号"] {
        let out = rsa_transform(value, &info).unwrap();
        let cipher = strip_flag(&out);
        let plain = key.pkcs1v15_decrypt(&cipher).unwrap();
        assert_eq!(
            String::from_utf8(plain).unwrap(),
            format!("{value}716b1486"),
            "解密必须等于 值+rsa_code（value={value}）"
        );
    }
}

#[test]
fn transform_is_randomized_but_decrypts_equal() {
    let key = test_key_2048();
    let info = info_for(key);
    let a = rsa_transform("testuser", &info).unwrap();
    let b = rsa_transform("testuser", &info).unwrap();
    assert_ne!(a, b, "PKCS1v15 加密填充随机，两次密文应不同");
    let pa = key.pkcs1v15_decrypt(&strip_flag(&a)).unwrap();
    let pb = key.pkcs1v15_decrypt(&strip_flag(&b)).unwrap();
    assert_eq!(pa, pb);
    assert_eq!(String::from_utf8(pa).unwrap(), "testuser716b1486");
}

#[test]
fn segment_240_order_and_single_flag() {
    let key = test_key_2048();
    let info = info_for(key);
    // 300 字符 value + 8 字符 rsa_code = 308 → 240 + 68 两段。
    let value: String = (0..300)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let out = rsa_transform(&value, &info).unwrap();
    let body = out.strip_suffix("``RSA``").unwrap();
    assert!(!body.contains("``RSA``"), "rsa_flag 仅末尾一次");
    // 2048-bit 密文 256 字节 → base64 344 字符（含 padding），顺序拼接。
    assert_eq!(body.len(), 344 * 2, "应为两段 base64 顺序拼接");
    let c1 = B64.decode(&body[..344]).unwrap();
    let c2 = B64.decode(&body[344..]).unwrap();
    let p1 = String::from_utf8(key.pkcs1v15_decrypt(&c1).unwrap()).unwrap();
    let p2 = String::from_utf8(key.pkcs1v15_decrypt(&c2).unwrap()).unwrap();
    let full = format!("{value}716b1486");
    assert_eq!(p1, full[..240], "第一段 = full[0..240]");
    assert_eq!(p2, full[240..], "第二段 = full[240..]");
    assert_eq!(format!("{p1}{p2}"), full, "分段顺序拼接还原完整明文");
}

#[test]
fn segment_with_1024_key_rejects_not_panics() {
    let key = test_key(1024);
    let info = info_for(&key);
    // 1024-bit 单段上限 117 字节 < 240 字符段 → RsaEncrypt。
    let value = "a".repeat(300);
    let err = rsa_transform(&value, &info).unwrap_err();
    assert!(matches!(err, E9Error::RsaEncrypt), "实际：{err:?}");
    // 短值单段仍可加密（117 字节内）。
    let out = rsa_transform("testuser", &info).unwrap();
    let plain = key.pkcs1v15_decrypt(&strip_flag(&out)).unwrap();
    assert_eq!(String::from_utf8(plain).unwrap(), "testuser716b1486");
}

#[test]
fn multibyte_240_chars_exceeds_block_rejects() {
    let key = test_key_2048();
    let info = info_for(key);
    // 规格按 chars 分段：240 个中文 = 720 字节 > 245 上限 → RsaEncrypt（记录行为）。
    let value = "测".repeat(240);
    let err = rsa_transform(&value, &info).unwrap_err();
    assert!(matches!(err, E9Error::RsaEncrypt), "实际：{err:?}");
}

#[test]
fn bad_public_key_rejects_no_plaintext() {
    let mut info = info_for(test_key_2048());
    info.rsa_pub = "!!!not-base64!!!".into();
    assert!(matches!(
        rsa_transform("testuser", &info).unwrap_err(),
        E9Error::RsaEncrypt
    ));
    info.rsa_pub = B64.encode(b"not a DER public key");
    assert!(matches!(
        rsa_transform("testuser", &info).unwrap_err(),
        E9Error::RsaEncrypt
    ));
}

#[test]
fn empty_value_encrypts_code_only() {
    let key = test_key_2048();
    let info = info_for(key);
    let out = rsa_transform("", &info).unwrap();
    let plain = key.pkcs1v15_decrypt(&strip_flag(&out)).unwrap();
    assert_eq!(String::from_utf8(plain).unwrap(), "716b1486");
}

#[test]
fn submit_open_rsa_transforms_both_values() {
    let key = test_key_2048();
    let server = login_server(LoginOpts {
        setting: login_setting("1", "0"),
        rsa_pub: Some(spki_base64(key)),
        ..Default::default()
    });
    let mut eng = engine(&server.base);
    eng.prepare("testuser").unwrap();
    let account = eng.submit("testuser", "testpass", "").unwrap();
    assert_eq!(account.userid, "1");
    let req = server.find("/api/hrm/login/checkLogin").unwrap();
    let loginid = req.form_value("loginid").unwrap();
    let password = req.form_value("userpassword").unwrap();
    // 双值都变换：均以 rsa_flag 结尾，解密 == 值+rsa_code。
    let pl = key.pkcs1v15_decrypt(&strip_flag(&loginid)).unwrap();
    let pp = key.pkcs1v15_decrypt(&strip_flag(&password)).unwrap();
    assert_eq!(String::from_utf8(pl).unwrap(), "testuser716b1486");
    assert_eq!(String::from_utf8(pp).unwrap(), "testpass716b1486");
}

#[test]
fn submit_rsa_failure_never_submits_plaintext() {
    let server = login_server(LoginOpts {
        setting: login_setting("1", "0"),
        rsa_pub: Some("!!!invalid-base64!!!".into()),
        ..Default::default()
    });
    let mut eng = engine(&server.base);
    eng.prepare("testuser").unwrap();
    let err = eng.submit("testuser", "testpass", "").unwrap_err();
    assert!(matches!(err, E9Error::RsaEncrypt), "实际：{err:?}");
    assert_eq!(
        server.count("/api/hrm/login/checkLogin"),
        0,
        "RSA 失败禁止降级明文提交"
    );
}

#[test]
fn fetch_rsa_info_valid_and_invalid_variants() {
    let key = test_key_2048();
    let pk = spki_base64(key);
    let server = login_server(LoginOpts {
        rsa_pub: Some(pk.clone()),
        ..Default::default()
    });
    let client = oa_client(&server.base, &e9_core::SessionJar::new());
    let info = fetch_rsa_info(&client).unwrap();
    assert_eq!(info.rsa_pub, pk);
    assert_eq!(info.rsa_code, "716b1486");
    assert_eq!(info.rsa_flag, "``RSA``");
    assert!(server
        .find("/rsa/weaver.rsa.GetRsaInfo")
        .unwrap()
        .path
        .contains("ts="));

    // 无效变体：rsa_pub 空 / rsa_flag 空 / rsa_code 非字符串 / 字段缺失 → RsaInfo。
    for body in [
        serde_json::json!({"rsa_flag":"``RSA``","rsa_pub":"","rsa_code":"716b1486"}),
        serde_json::json!({"rsa_flag":"","rsa_pub":pk,"rsa_code":"716b1486"}),
        serde_json::json!({"rsa_flag":"``RSA``","rsa_pub":pk,"rsa_code":123}),
        serde_json::json!({"rsa_flag":"``RSA``"}),
    ] {
        let b = body.clone();
        let bad = spawn(move |_| MockResponse::json_value(&b));
        let c = oa_client(&bad.base, &e9_core::SessionJar::new());
        assert!(
            matches!(fetch_rsa_info(&c).unwrap_err(), E9Error::RsaInfo),
            "变体应判 RsaInfo：{body}"
        );
    }
}

#[test]
fn fetch_rsa_info_404_maps_sm2_reject() {
    let server = spawn(|_| MockResponse::status(404));
    let client = oa_client(&server.base, &e9_core::SessionJar::new());
    let err = fetch_rsa_info(&client).unwrap_err();
    assert!(
        matches!(err, E9Error::Reject(RejectReason::Sm2)),
        "实际：{err:?}"
    );
    assert!(err.to_string().contains("OA 原登录页面"));
}
