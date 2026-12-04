//! `{{...}}` rendering for requests, stress runs and Mock responses.
use super::jsonpath;
use super::util::{now_ms, rand_range};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

static GLOBAL_SEQ: AtomicU64 = AtomicU64::new(0);

/// A view of an inbound Mock request used by `{{req.*}}`.
#[derive(Default, Clone)]
pub struct ReqView {
    pub method: String,
    pub path: String,
    pub url: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>, // lower-case names
    pub path_params: HashMap<String, String>,
    pub body_text: String,
    pub body_json: Option<Value>,
}

#[derive(Default)]
pub struct Ctx<'a> {
    pub vars: Option<&'a HashMap<String, String>>,
    pub data: Option<&'a HashMap<String, String>>,
    pub auth_token: Option<&'a str>,
    pub vu: u64,
    pub iter: u64,
    pub seq: Option<&'a AtomicU64>,
    pub req: Option<&'a ReqView>,
}

pub fn render(tpl: &str, ctx: &Ctx) -> String {
    if !tpl.contains("{{") {
        return tpl.to_string();
    }
    let re = regex::Regex::new(r"\{\{\s*([^{}]+?)\s*\}\}").unwrap();
    re.replace_all(tpl, |caps: &regex::Captures| {
        let expr = caps.get(1).unwrap().as_str();
        resolve(expr, ctx).unwrap_or_else(|| caps.get(0).unwrap().as_str().to_string())
    })
    .into_owned()
}

/// Returns the list of unresolved `{{names}}` in a template.
pub fn unresolved(tpl: &str, ctx: &Ctx) -> Vec<String> {
    let re = regex::Regex::new(r"\{\{\s*([^{}]+?)\s*\}\}").unwrap();
    re.captures_iter(tpl)
        .filter_map(|c| {
            let e = c.get(1).unwrap().as_str();
            if resolve(e, ctx).is_none() {
                Some(e.to_string())
            } else {
                None
            }
        })
        .collect()
}

fn resolve(expr: &str, ctx: &Ctx) -> Option<String> {
    if let Some(rest) = expr.strip_prefix('$') {
        return dynamic(rest, ctx);
    }
    if let Some(col) = expr.strip_prefix("data.") {
        return ctx.data.and_then(|d| d.get(col).cloned());
    }
    if expr == "auth.token" {
        return ctx.auth_token.map(|s| s.to_string());
    }
    if let Some(r) = expr.strip_prefix("req.") {
        return ctx.req.and_then(|req| req_value(r, req));
    }
    ctx.vars.and_then(|v| v.get(expr).cloned())
}

fn req_value(path: &str, req: &ReqView) -> Option<String> {
    let (head, tail) = match path.split_once('.') {
        Some((h, t)) => (h, Some(t)),
        None => (path, None),
    };
    match head {
        "method" => Some(req.method.clone()),
        "path" => match tail {
            Some(name) => req.path_params.get(name).cloned(),
            None => Some(req.path.clone()),
        },
        "url" => Some(req.url.clone()),
        "query" => tail.and_then(|k| req.query.get(k).cloned()),
        "header" | "headers" => tail.and_then(|k| req.headers.get(&k.to_ascii_lowercase()).cloned()),
        "body" => match tail {
            None => Some(req.body_text.clone()),
            Some(t) => req.body_json.as_ref().and_then(|j| jsonpath::first(j, t)).map(value_to_string),
        },
        _ => None,
    }
}

pub fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

fn dynamic(name: &str, ctx: &Ctx) -> Option<String> {
    match name {
        "uuid" => Some(uuid::Uuid::new_v4().to_string()),
        "timestamp" => Some((now_ms() / 1000).to_string()),
        "timestampMs" => Some(now_ms().to_string()),
        "isoDate" => Some(super::util::now_iso()),
        "seq" => Some(ctx.seq.unwrap_or(&GLOBAL_SEQ).fetch_add(1, Ordering::Relaxed).saturating_add(1).to_string()),
        "vu" => Some(ctx.vu.to_string()),
        "iter" => Some(ctx.iter.to_string()),
        "runId" => Some(uuid::Uuid::new_v4().simple().to_string()[..8].to_string()),
        "randomPhone" => Some(random_phone()),
        _ => {
            if let Some(args) = name.strip_prefix("randomInt(").and_then(|r| r.strip_suffix(')')) {
                let (a, b) = args.split_once(',')?;
                let lo: i64 = a.trim().parse().ok()?;
                let hi: i64 = b.trim().parse().ok()?;
                return Some(rand_range(lo.min(hi), lo.max(hi)).to_string());
            }
            if let Some(kind) = name.strip_prefix("faker.") {
                return faker(kind);
            }
            None
        }
    }
}

pub fn random_phone() -> String {
    let prefixes = ["138", "139", "150", "158", "186", "177"];
    let p = prefixes[rand_range(0, prefixes.len() as i64 - 1) as usize];
    format!("{}{:08}", p, rand_range(0, 99_999_999))
}

fn faker(kind: &str) -> Option<String> {
    const NAMES: [&str; 8] = ["Alice Chen", "Bob Li", "Carol Wang", "David Zhao", "Eva Liu", "Frank Sun", "Grace Zhou", "Henry Wu"];
    const CITIES: [&str; 6] = ["Shanghai", "Beijing", "Shenzhen", "Hangzhou", "Chengdu", "Wuhan"];
    const COMPANIES: [&str; 5] = ["Northwind Trading", "Contoso Supply", "Fabrikam Retail", "Tailspin Logistics", "Adventure Works"];
    const WORDS: [&str; 8] = ["order", "parcel", "invoice", "catalog", "ledger", "route", "batch", "stock"];
    let pick = |a: &[&str]| a[rand_range(0, a.len() as i64 - 1) as usize].to_string();
    Some(match kind {
        "name" => pick(&NAMES),
        "firstName" => pick(&NAMES).split(' ').next().unwrap_or("Alice").to_string(),
        "email" => format!("{}{}@example.com", pick(&WORDS), rand_range(10, 999)),
        "phone" => random_phone(),
        "city" => pick(&CITIES),
        "company" => pick(&COMPANIES),
        "word" => pick(&WORDS),
        "sentence" => format!("{} {} {}", pick(&WORDS), pick(&WORDS), pick(&WORDS)),
        "int" => rand_range(1, 10_000).to_string(),
        "bool" => (rand_range(0, 1) == 1).to_string(),
        "uuid" => uuid::Uuid::new_v4().to_string(),
        "address" => format!("{} Nanjing Road, {}", rand_range(1, 999), pick(&CITIES)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> HashMap<String, String> {
        let mut m = HashMap::new();
        m.insert("baseUrl".to_string(), "http://127.0.0.1:4321".to_string());
        m
    }

    #[test]
    fn renders_env_data_auth_and_leaves_unknown() {
        let v = vars();
        let mut d = HashMap::new();
        d.insert("accountName".to_string(), "13800138001".to_string());
        let ctx = Ctx { vars: Some(&v), data: Some(&d), auth_token: Some("tok"), vu: 3, iter: 7, ..Default::default() };
        assert_eq!(render("{{baseUrl}}/u/{{data.accountName}}?vu={{$vu}}&i={{$iter}}", &ctx), "http://127.0.0.1:4321/u/13800138001?vu=3&i=7");
        assert_eq!(render("Bearer {{auth.token}}", &ctx), "Bearer tok");
        assert_eq!(render("{{missing}}", &ctx), "{{missing}}");
        assert_eq!(unresolved("{{missing}} {{baseUrl}}", &ctx), vec!["missing".to_string()]);
    }

    #[test]
    fn dynamic_variables_have_expected_shape() {
        let seq = AtomicU64::new(0);
        let ctx = Ctx { seq: Some(&seq), ..Default::default() };
        assert_eq!(render("{{$seq}}-{{$seq}}", &ctx), "1-2");
        let u = render("{{$uuid}}", &ctx);
        assert_eq!(u.len(), 36);
        let p = render("{{$randomPhone}}", &ctx);
        assert_eq!(p.len(), 11);
        assert!(p.chars().all(|c| c.is_ascii_digit()));
        for _ in 0..50 {
            let n: i64 = render("{{$randomInt(5,9)}}", &ctx).parse().unwrap();
            assert!((5..=9).contains(&n));
        }
        assert!(render("{{$timestamp}}", &ctx).parse::<i64>().unwrap() > 1_600_000_000);
        assert!(render("{{$isoDate}}", &ctx).ends_with('Z'));
        assert!(!render("{{$faker.email}}", &ctx).is_empty());
    }

    #[test]
    fn request_fields_render_for_mock_templates() {
        let mut req = ReqView { method: "POST".into(), path: "/api/orders".into(), ..Default::default() };
        req.query.insert("page".into(), "2".into());
        req.headers.insert("x-trace".into(), "tr-1".into());
        req.path_params.insert("orderId".into(), "42".into());
        req.body_text = r#"{"customer":{"name":"Ann"}}"#.into();
        req.body_json = serde_json::from_str(&req.body_text).ok();
        let ctx = Ctx { req: Some(&req), ..Default::default() };
        assert_eq!(
            render("{{req.method}} {{req.query.page}} {{req.header.X-Trace}} {{req.path.orderId}} {{req.body.customer.name}}", &ctx),
            "POST 2 tr-1 42 Ann"
        );
    }
}
