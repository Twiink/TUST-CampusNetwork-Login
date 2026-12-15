//! 无正则依赖的轻量敏感文本脱敏器。
//!
//! 对自由文本同时执行门户 URL 脱敏和键值密钥脱敏：
//! - 门户 URL 规则故意较宽：完整的 eportal URL 查询串包含用户名、密码和客户端地址，
//!   对日志排查没有价值，直接整体替换。
//! - 键值规则覆盖 JSON、查询字符串和 shell 风格的 `key=value` 输出，避免密码换个
//!   格式就漏掉，同时避免引入携带全量 Unicode 字符表的 `regex` 依赖树。

/// 需要脱敏的 ASCII 敏感键名，按长度降序排列以确保长前缀优先匹配。
const SECRET_KEYS: &[&[u8]] = &[
    b"user_password",
    b"authorization",
    b"keymaterial",
    b"password",
    b"api_key",
    b"passwd",
    b"secret",
    b"cookie",
    b"token",
    b"pwd",
    b"psk",
];

fn match_secret_key(bytes: &[u8], pos: usize) -> Option<usize> {
    let rest = &bytes[pos..];
    for key in SECRET_KEYS {
        if rest.len() >= key.len() && rest[..key.len()].eq_ignore_ascii_case(key) {
            return Some(key.len());
        }
    }
    None
}

fn skip_whitespace(text: &str, pos: usize) -> usize {
    for (offset, ch) in text[pos..].char_indices() {
        if !ch.is_whitespace() {
            return pos + offset;
        }
    }
    text.len()
}

/// 扫描引号包裹的值（`"(?:\\.|[^"\n])*"` 或 `'(?:\\.|[^'\n])*'`）。
/// 若在换行或文本结束前未闭合，返回 `None` 以退回普通值扫描。
fn scan_quoted_value(text: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            return None;
        }
        if b == b'\\' {
            if i + 1 >= bytes.len() || bytes[i + 1] == b'\n' {
                return None;
            }
            // 跳过反斜杠后的一个完整 UTF-8 字符（与正则 `.` 等价）。
            let next_ch = text[i + 1..].chars().next()?;
            i += 1 + next_ch.len_utf8();
            continue;
        }
        if b == quote {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// 扫描未加引号的值（`[^\s&\n]+`），返回结束字节偏移；若为空值则返回 `None`。
fn scan_unquoted_value(text: &str, start: usize) -> Option<usize> {
    let mut end = start;
    for (offset, ch) in text[start..].char_indices() {
        if ch.is_whitespace() || ch == '&' || ch == '\n' {
            end = start + offset;
            break;
        }
        end = start + offset + ch.len_utf8();
    }
    (end > start).then_some(end)
}

/// 对自由文本同时执行门户 URL 脱敏和键值密钥脱敏。
pub fn redact(text: &str) -> String {
    if text.to_ascii_lowercase().contains("/eportal/portal/") {
        return "[门户请求地址已脱敏]".into();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic()
            && let Some(key_len) = match_secret_key(bytes, i)
        {
            let mut cursor = skip_whitespace(text, i + key_len);
            if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
                cursor += 1;
            }
            cursor = skip_whitespace(text, cursor);
            if cursor < bytes.len() && matches!(bytes[cursor], b'=' | b':') {
                cursor = skip_whitespace(text, cursor + 1);
                let val_end = if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
                    scan_quoted_value(text, cursor, bytes[cursor])
                        .or_else(|| scan_unquoted_value(text, cursor))
                } else {
                    scan_unquoted_value(text, cursor)
                };
                if let Some(end) = val_end {
                    out.push_str(&text[last_copied..cursor]);
                    out.push_str("[REDACTED]");
                    last_copied = end;
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }

    if last_copied == 0 {
        return text.to_owned();
    }
    out.push_str(&text[last_copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn redacts_eportal_urls_completely() {
        assert_eq!(
            redact("GET http://10.10.102.50:801/eportal/portal/login?user_password=123"),
            "[门户请求地址已脱敏]"
        );
        assert_eq!(
            redact("HTTP /EPORTAL/PORTAL/logout"),
            "[门户请求地址已脱敏]"
        );
    }

    #[test]
    fn redacts_json_query_and_shell_secrets() {
        assert_eq!(
            redact(r#"{"password":"s\"ecret","user":"alice"}"#),
            r#"{"password":[REDACTED],"user":"alice"}"#
        );
        assert_eq!(
            redact("a=1&user_password=myPass123&b=2"),
            "a=1&user_password=[REDACTED]&b=2"
        );
        assert_eq!(
            redact("Authorization: 'Bearer abc\\'def' ok"),
            "Authorization: [REDACTED] ok"
        );
        assert_eq!(
            redact("wifi_password=中文密码 next=1"),
            "wifi_password=[REDACTED] next=1"
        );
        assert_eq!(
            redact("KeyMaterial: topsecret\nAPI_KEY = k_12345"),
            "KeyMaterial: [REDACTED]\nAPI_KEY = [REDACTED]"
        );
    }

    #[test]
    fn preserves_plain_text_and_empty_values() {
        assert_eq!(redact("normal log line"), "normal log line");
        assert_eq!(redact("password=&ok=1"), "password=&ok=1");
        assert_eq!(redact("token="), "token=");
    }
}
