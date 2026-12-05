pub mod client;
pub mod config;
pub mod mapping;
pub mod schema;
pub mod sync;
pub mod worker;

use std::sync::OnceLock;

use regex::Regex;

pub use client::{ApiError, ErrorKind, FeishuApi, SdkApi};
pub use config::{FeishuAuth, FeishuConfig};
pub use mapping::{Fields, RemoteRecord};
pub use sync::{Actions, Plan};
pub use worker::{Command, Event, ExecReport};

fn secret_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(access_token|refresh_token|app_secret)\b(\s*["']?\s*[:=]\s*["']?)([^\s"',}]+)"#,
        )
        .expect("secret redaction regex is valid")
    })
}

fn bearer_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]+").expect("bearer redaction regex is valid")
    })
}

/// 把可能出现在错误信息里的凭证替换为 `***`。只用于展示与日志，不做存储。
pub fn redact(text: &str) -> String {
    let first = secret_pattern().replace_all(text, "${1}${2}***");
    bearer_pattern()
        .replace_all(&first, "Bearer ***")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secret_assignments() {
        let raw = "access_token=abc123 refresh_token: xyz app_secret = \"s3cr3t\"";
        let out = redact(raw);
        assert!(!out.contains("abc123"));
        assert!(!out.contains("xyz"));
        assert!(!out.contains("s3cr3t"));
        assert_eq!(out.matches("***").count(), 3);
    }

    #[test]
    fn redacts_json_and_bearer() {
        let raw = r#"{"refresh_token":"r-1","token_type":"Bearer"}; Authorization: Bearer a.b-c_d"#;
        let out = redact(raw);
        assert!(!out.contains("r-1"));
        assert!(!out.contains("a.b-c_d"));
        assert!(out.contains("Bearer ***"));
    }

    #[test]
    fn keeps_ordinary_text() {
        let raw = "飞书同步失败：网络不可达，稍后重试";
        assert_eq!(redact(raw), raw);
    }
}
