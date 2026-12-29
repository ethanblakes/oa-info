//! 敏感键掩码（tech-design §5.3）。
//!
//! 约定：本模块不打印任何值；掩码在数据边界（parse / exec）一次完成，
//! 上层（UI / 日志）只接触已掩码数据。

use serde_json::{Map, Value};

/// 掩码占位文本。
pub const MASK: &str = "******";

/// 判断键名是否敏感：键名小写后含
/// `password`/`passwd`/`secret`/`token`/`authorization`/`cookie`/`privatekey`，
/// 或以 `pwd` 结尾。
pub fn is_sensitive_key(key: &str) -> bool {
    const FRAGMENTS: [&str; 7] = [
        "password",
        "passwd",
        "secret",
        "token",
        "authorization",
        "cookie",
        "privatekey",
    ];
    let lower = key.to_lowercase();
    FRAGMENTS.iter().any(|f| lower.contains(f)) || lower.ends_with("pwd")
}

/// 递归掩码：对象中敏感键的非 null 值 → [`MASK`]；数组逐项；其余原样。返回新 Value。
pub fn mask_value(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, val) in map {
                if is_sensitive_key(k) && !val.is_null() {
                    out.insert(k.clone(), Value::String(MASK.to_string()));
                } else {
                    out.insert(k.clone(), mask_value(val));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(mask_value).collect()),
        other => other.clone(),
    }
}

/// 单元格用：敏感键 → [`MASK`]，否则原文本。
pub fn mask_text(key: &str, text: &str) -> String {
    if is_sensitive_key(key) {
        MASK.to_string()
    } else {
        text.to_string()
    }
}
