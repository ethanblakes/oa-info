//! 验证码 AI 自动识别（OpenAI 兼容 Chat Completions 多模态接口）。
//!
//! 安全约定：
//! - 仅负责识别图片验证码并返回清洗后的字符供 UI 填充输入框，绝不触发自动提交登录；
//! - API Key 由调用方从系统钥匙串读取，本模块不落盘、不记录日志。

use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::config::CaptchaAiConfig;
use crate::error::{E9Error, Result};

/// 全局钥匙串环境键（存放 AI 识图 API Key）。
pub const AI_KEYRING_ENV_ID: &str = "__global__";

/// 拼接 OpenAI 兼容 `/chat/completions` 接口完整地址。
pub fn build_completions_url(base_url: &str) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(E9Error::Config(
            "AI 接口地址必须以 http:// 或 https:// 开头。".to_string(),
        ));
    }
    if trimmed.ends_with("/chat/completions") {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("{trimmed}/chat/completions"))
    }
}

/// 调用 OpenAI 兼容多模态接口识别图形验证码，返回清洗后的验证码字符。
pub fn recognize_captcha(
    cfg: &CaptchaAiConfig,
    api_key: &str,
    image_bytes: &[u8],
    mime: &str,
) -> Result<String> {
    let url = build_completions_url(&cfg.base_url)?;
    let model = cfg.model.trim();
    if model.is_empty() {
        return Err(E9Error::Config("请先配置识图模型名称。".to_string()));
    }
    let key = api_key.trim();
    if key.is_empty() {
        return Err(E9Error::Config("请先配置 AI 接口 API Key。".to_string()));
    }
    if image_bytes.is_empty() {
        return Err(E9Error::CaptchaInvalid);
    }

    let safe_mime = if mime.trim().is_empty() {
        detect_image_mime(image_bytes)
    } else {
        mime.trim()
    };
    let data_uri = format!("data:{safe_mime};base64,{}", BASE64.encode(image_bytes));

    let payload = json!({
        "model": model,
        "temperature": 0,
        "max_tokens": 32,
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "请识别这张图形验证码里的字符。只输出验证码本身（纯数字或英文字母），不要输出任何标点、空格、引号或解释说明。"
                    },
                    {
                        "type": "image_url",
                        "image_url": { "url": data_uri }
                    }
                ]
            }
        ]
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| E9Error::Network)?;

    let resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .json(&payload)
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                E9Error::Timeout
            } else {
                E9Error::Network
            }
        })?;
    let status = resp.status().as_u16();
    let body_text = resp.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        let err_msg = serde_json::from_str::<Value>(&body_text)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .or_else(|| v.get("message"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| format!("AI 接口返回 HTTP {status}"));
        return Err(E9Error::query_failed(err_msg));
    }

    let body: Value = serde_json::from_str(&body_text)
        .map_err(|_| E9Error::Config("AI 接口未返回有效 JSON。".to_string()))?;
    parse_captcha_response(&body)
}

/// 从 OpenAI Chat Completions 响应中提取并清洗验证码字符（纯函数，便于单测）。
pub fn parse_captcha_response(body: &Value) -> Result<String> {
    let content = body
        .pointer("/choices/0/message/content")
        .ok_or_else(|| E9Error::Config("AI 响应中缺少 choices[0].message.content。".to_string()))?;

    let raw = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };

    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    if cleaned.is_empty() {
        return Err(E9Error::Config("AI 未识别出有效验证码字符。".to_string()));
    }
    Ok(cleaned)
}

fn detect_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.starts_with(b"BM") {
        "image/bmp"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}
