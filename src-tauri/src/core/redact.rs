//! Redaction applied before anything is persisted as history, shown to an LLM,
//! or exported to Git. Values never leave the process un-redacted.
use serde_json::Value;

pub const REDACTED: &str = "[REDACTED]";
pub const MASK: &str = "••••••";

const BUILTIN_HEADERS: [&str; 7] =
    ["authorization", "proxy-authorization", "cookie", "set-cookie", "x-api-key", "x-token", "x-apistein-mock-key"];

pub fn is_sensitive_header(name: &str, extra: &[String]) -> bool {
    let n = name.trim().to_ascii_lowercase();
    BUILTIN_HEADERS.contains(&n.as_str()) || extra.iter().any(|e| e.trim().eq_ignore_ascii_case(&n))
}

/// Column / JSON key names that are treated as secrets.
pub fn is_sensitive_key(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["password", "passwd", "token", "secret", "apikey", "api_key", "api-key", "cookie", "authorization"]
        .iter()
        .any(|k| n.contains(k))
        || n == "key"
        || n.ends_with("_key")
        || n.ends_with("-key")
        || (name.ends_with("Key") && name.len() > 3)
}

pub fn is_sensitive_column(name: &str) -> bool {
    is_sensitive_key(name)
}

pub fn redact_headers(headers: &[(String, String)], extra: &[String]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| {
            if is_sensitive_header(k, extra) {
                (k.clone(), REDACTED.to_string())
            } else {
                (k.clone(), v.clone())
            }
        })
        .collect()
}

pub fn redact_json(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, val) in m.iter_mut() {
                if is_sensitive_key(k) && !val.is_object() && !val.is_array() {
                    *val = Value::String(REDACTED.to_string());
                } else {
                    redact_json(val);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact_json),
        _ => {}
    }
}

/// Redacts a body. JSON bodies are redacted structurally; other text has known
/// secret values and `Bearer xxx` patterns replaced.
pub fn redact_body(text: &str, secrets: &[String]) -> String {
    let t = text.trim_start();
    if t.starts_with('{') || t.starts_with('[') {
        if let Ok(mut v) = serde_json::from_str::<Value>(text) {
            redact_json(&mut v);
            return redact_values(&serde_json::to_string(&v).unwrap_or_else(|_| text.to_string()), secrets);
        }
    }
    redact_values(&redact_form_pairs(text), secrets)
}

fn redact_form_pairs(text: &str) -> String {
    if !text.contains('=') || text.contains('\n') || text.contains('{') {
        return redact_bearer(text);
    }
    let out: Vec<String> = text
        .split('&')
        .map(|p| match p.split_once('=') {
            Some((k, _)) if is_sensitive_key(k) => format!("{}={}", k, REDACTED),
            _ => p.to_string(),
        })
        .collect();
    out.join("&")
}

fn redact_bearer(text: &str) -> String {
    let re = regex::Regex::new(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{8,}").unwrap();
    re.replace_all(text, format!("$1 {}", REDACTED).as_str()).into_owned()
}

pub fn redact_values(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for s in secrets {
        if s.len() >= 4 {
            out = out.replace(s.as_str(), REDACTED);
        }
    }
    out
}

/// Redacts sensitive query parameters in a URL.
pub fn redact_url(url: &str, secrets: &[String]) -> String {
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, q),
        None => return redact_values(url, secrets),
    };
    let (query, frag) = match query.split_once('#') {
        Some((q, f)) => (q, Some(f)),
        None => (query, None),
    };
    let parts: Vec<String> = query
        .split('&')
        .map(|p| match p.split_once('=') {
            Some((k, _)) if is_sensitive_key(k) => format!("{}={}", k, REDACTED),
            _ => p.to_string(),
        })
        .collect();
    let mut out = format!("{}?{}", base, parts.join("&"));
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    redact_values(&out, secrets)
}

/// Redacts text before it is placed into an LLM prompt.
pub fn redact_for_llm(text: &str, secrets: &[String]) -> String {
    redact_bearer(&redact_values(text, secrets))
        .lines()
        .map(|l| {
            let lower = l.to_ascii_lowercase();
            for h in BUILTIN_HEADERS {
                if lower.trim_start().starts_with(&format!("{}:", h)) {
                    return format!("{}: {}", h, REDACTED);
                }
            }
            l.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sensitive_headers_are_masked_case_insensitively() {
        let h = vec![
            ("Authorization".to_string(), "Bearer abc.def.ghi".to_string()),
            ("cookie".to_string(), "sid=1".to_string()),
            ("X-Api-Key".to_string(), "k".to_string()),
            ("X-Token".to_string(), "t".to_string()),
            ("X-Custom-Secret".to_string(), "zzz".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
        ];
        let r = redact_headers(&h, &["x-custom-secret".to_string()]);
        for (k, v) in &r {
            if k == "Accept" {
                assert_eq!(v, "application/json");
            } else {
                assert_eq!(v, REDACTED, "{k}");
            }
        }
    }

    #[test]
    fn json_body_secrets_are_masked_but_business_fields_stay() {
        let out = redact_body(r#"{"orderNo":"SO-1","password":"p@ss","nested":{"accessToken":"abc"},"list":[{"apiKey":"k"}]}"#, &[]);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["orderNo"], "SO-1");
        assert_eq!(v["password"], REDACTED);
        assert_eq!(v["nested"]["accessToken"], REDACTED);
        assert_eq!(v["list"][0]["apiKey"], REDACTED);
    }

    #[test]
    fn urls_and_secret_values_are_masked() {
        let u = redact_url("http://h/x?access_token=abc&page=2", &[]);
        assert_eq!(u, format!("http://h/x?access_token={}&page=2", REDACTED));
        assert_eq!(redact_values("hello s3cr3tvalue", &["s3cr3tvalue".to_string()]), format!("hello {}", REDACTED));
    }

    #[test]
    fn form_and_bearer_text_is_masked() {
        assert_eq!(redact_body("user=a&password=b", &[]), format!("user=a&password={}", REDACTED));
        assert!(!redact_body("curl -H 'Authorization: Bearer abcdefghijkl'", &[]).contains("abcdefghijkl"));
    }

    #[test]
    fn sensitive_columns() {
        for c in ["password", "token", "secret", "apikey", "key", "cookie", "accessToken"] {
            assert!(is_sensitive_column(c), "{c}");
        }
        for c in ["partyId", "accountName", "plannedAt", "orderNo"] {
            assert!(!is_sensitive_column(c), "{c}");
        }
        let _ = json!(null);
    }
}
