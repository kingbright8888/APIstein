//! Anomaly test matrix: local derivation of Patch-override cases, CSV/JSON case import,
//! fuzz dictionaries, and execution with verdicts (Tokio Barrier for idempotency races).
use super::history::{self, HistoryNew};
use super::http::{self, Exec, Prepared, Rendered};
use super::jsonpath;
use super::model::*;
use super::mock;
use super::requests;
use super::template::Ctx;
use super::util::*;
use super::Core;
use serde_json::{json, Map, Value};
use std::sync::Arc;

pub const KINDS: [&str; 11] = [
    "remove_header", "replace_header", "remove_body_field", "replace_body_field", "raw_body", "concurrent_idempotency",
    "remove_query", "replace_query", "replace_path", "mock_preset", "none",
];

fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect::<String>().trim_matches('-').to_string()
}

fn case(group: &str, name: &str, kind: &str, target: &str, value: Value, expect: Value) -> Value {
    json!({
        "id": format!("anom-{}-{}-{}-{}", slug(group), kind, slug(target), slug(&template_value_key(&value))),
        "group": group, "name": name, "enabled": true, "custom": false,
        "mutation": {"kind": kind, "target": target, "value": value},
        "expect": expect
    })
}

fn template_value_key(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    s.chars().take(18).collect()
}

fn body_json(def: &RequestDef) -> Option<Value> {
    if def.body.mode == "raw" {
        serde_json::from_str(&def.body.raw).ok()
    } else {
        None
    }
}

fn query_pairs(url: &str) -> Vec<(String, String)> {
    url.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or("")).unwrap_or("").split('&').filter(|s| !s.is_empty()).map(|p| match p.split_once('=') { Some((k, v)) => (k.to_string(), v.to_string()), None => (p.to_string(), String::new()) }).collect()
}

fn has_header(def: &RequestDef, name: &str) -> bool {
    def.headers.iter().any(|h| h.enabled && h.key.eq_ignore_ascii_case(name))
}

/// Derives the matrix locally from the base request. Makes zero network calls.
pub fn derive_cases(def: &RequestDef) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let method = def.method.to_ascii_uppercase();
    let write = matches!(method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    let auth_present = def.auth.kind != "none" || has_header(def, "Authorization");
    let auth_status = json!({"status_in": [401, 403], "forbid_5xx": true});
    if auth_present {
        out.push(case("auth", "Remove Authorization header", "remove_header", "Authorization", Value::Null, auth_status.clone()));
        out.push(case("auth", "Forged invalid token", "replace_header", "Authorization", json!("Bearer invalid.token.value"), auth_status.clone()));
        out.push(case("auth", "Expired JWT", "replace_header", "Authorization", json!("Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1c2VyIiwiZXhwIjoxNTAwMDAwMDAwfQ.c2lnbmF0dXJl"), auth_status.clone()));
        out.push(case("auth", "Privilege escalation role header", "replace_header", "X-User-Role", json!("admin"), json!({"status_in": [401, 403], "forbid_5xx": true, "note": "Only meaningful when the backend trusts a role header; a 2xx here means the header is ignored or trusted."})));
    }
    if let Some(Value::Object(m)) = body_json(def) {
        let mut n = 0;
        for (k, v) in m.iter() {
            if n >= 8 {
                break;
            }
            n += 1;
            let path = format!("$.{}", k);
            let invalid = json!({"status_in": [400, 422], "forbid_5xx": true});
            out.push(case("param", &format!("Missing required field {}", k), "remove_body_field", &path, Value::Null, invalid.clone()));
            let kl = k.to_ascii_lowercase();
            match v {
                Value::Number(_) => {
                    out.push(case("param", &format!("{} sent as a string", k), "replace_body_field", &path, json!("abc"), invalid.clone()));
                    out.push(case("param", &format!("{} negative value", k), "replace_body_field", &path, json!(-1), invalid.clone()));
                }
                Value::String(s) => {
                    if kl.contains("date") || kl.ends_with("at") || kl.contains("time") {
                        out.push(case("param", &format!("{} illegal date format", k), "replace_body_field", &path, json!("not-a-date"), invalid.clone()));
                    } else if kl.ends_with("id") || s.len() == 36 {
                        out.push(case("param", &format!("{} illegal UUID", k), "replace_body_field", &path, json!("not-a-uuid"), invalid.clone()));
                        out.push(case("param", &format!("{} sent as integer", k), "replace_body_field", &path, json!(12345), invalid.clone()));
                    } else {
                        out.push(case("param", &format!("{} sent as integer", k), "replace_body_field", &path, json!(12345), invalid.clone()));
                    }
                    if n <= 2 {
                        out.push(case("param", &format!("{} 2048 characters", k), "replace_body_field", &path, json!("A".repeat(2048)), json!({"status_in": [400, 413, 422], "forbid_5xx": true})));
                    }
                }
                Value::Bool(_) => out.push(case("param", &format!("{} sent as a string", k), "replace_body_field", &path, json!("yes"), invalid.clone())),
                _ => {}
            }
        }
    }
    if def.body.mode == "raw" && write {
        let bad = json!({"status_in": [400, 415, 422], "forbid_5xx": true});
        out.push(case("param", "Malformed JSON syntax", "raw_body", "", json!("{\"broken\":"), bad.clone()));
        out.push(case("param", "Empty body", "raw_body", "", json!("__EMPTY__"), bad.clone()));
        out.push(case("param", "Oversized payload (1 MiB)", "raw_body", "", json!("__OVERSIZE_1MB__"), json!({"status_in": [400, 413, 422], "forbid_5xx": true})));
    }
    for (k, _v) in query_pairs(&def.url).into_iter().take(3) {
        out.push(case("param", &format!("Query {} removed", k), "remove_query", &k, Value::Null, json!({"status_in": [200, 400, 422], "forbid_5xx": true})));
        out.push(case("param", &format!("Query {} illegal value", k), "replace_query", &k, json!("-999999"), json!({"status_in": [400, 422], "forbid_5xx": true})));
    }
    for p in def.params.iter().filter(|p| p.enabled && p.desc == "path").take(2) {
        out.push(case("param", &format!("Path {} illegal value", p.key), "replace_path", &p.key, json!("not-a-valid-id"), json!({"status_in": [400, 404, 422], "forbid_5xx": true})));
    }
    if has_header(def, "Idempotency-Key") || write {
        let with_key = has_header(def, "Idempotency-Key");
        let mut ex = json!({"forbid_5xx": true});
        if with_key {
            ex["max_created_201"] = json!(1);
        }
        let mut c = case("concurrency", "Same Idempotency-Key, 10 concurrent requests", "concurrent_idempotency", "Idempotency-Key", json!("race-fixed-{{$runId}}"), ex);
        c["concurrency"] = json!(10);
        c["barrier_sync"] = json!(true);
        out.push(c);
    }
    if def.mock_route_id.is_some() {
        out.push(case("mock_slow", "Linked Mock slow endpoint (1.5 s)", "mock_preset", "slow", json!("slow"), json!({"max_ms": 1000, "forbid_5xx": true})));
        out.push(case("mock_fault", "Linked Mock one-shot 503, verify retry", "mock_preset", "once503", json!("once503"), json!({"status_in": [200, 201, 204], "retry": 2})));
        out.push(case("mock_timeout", "Linked Mock hang, verify client timeout", "mock_preset", "timeout", json!("timeout"), json!({"expect_timeout": true, "timeout_ms": 2000})));
    }
    out
}

/// Merges freshly derived cases into existing ones, keeping custom cases and edits to existing ids.
pub fn merge_cases(existing: &[Value], derived: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = existing.to_vec();
    for d in derived {
        if !out.iter().any(|e| e["id"] == d["id"]) {
            out.push(d);
        }
    }
    out
}

// ---------------- patch application ----------------

pub fn expand_marker(v: &str) -> String {
    match v {
        "__EMPTY__" => String::new(),
        "__OVERSIZE_1MB__" => format!("{{\"payload\":\"{}\"}}", "A".repeat(1024 * 1024)),
        other => other.to_string(),
    }
}

fn set_query(url: &str, key: &str, value: Option<&str>) -> String {
    let (base, rest) = match url.split_once('?') {
        Some((b, r)) => (b.to_string(), r.to_string()),
        None => (url.to_string(), String::new()),
    };
    let mut pairs: Vec<(String, String)> = rest.split('&').filter(|s| !s.is_empty()).map(|p| match p.split_once('=') { Some((k, v)) => (k.to_string(), v.to_string()), None => (p.to_string(), String::new()) }).collect();
    match value {
        None => pairs.retain(|(k, _)| k != key),
        Some(v) => {
            if let Some(p) = pairs.iter_mut().find(|(k, _)| k == key) {
                p.1 = http::urlencode(v);
            } else {
                pairs.push((key.to_string(), http::urlencode(v)));
            }
        }
    }
    if pairs.is_empty() { base } else { format!("{}?{}", base, pairs.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("&")) }
}

pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    }
}

/// Applies a case's Patch to the base request. Returns the mutated request.
pub fn apply_patch(base: &RequestDef, case: &Value) -> Res<RequestDef> {
    let mut d = base.clone();
    let kind = case["mutation"]["kind"].as_str().unwrap_or("none");
    let target = case["mutation"]["target"].as_str().unwrap_or("");
    let value = &case["mutation"]["value"];
    match kind {
        "none" | "mock_preset" => {}
        "remove_header" => {
            d.headers.retain(|h| !h.key.eq_ignore_ascii_case(target));
            if target.eq_ignore_ascii_case("authorization") && matches!(d.auth.kind.as_str(), "bearer" | "basic") {
                d.auth = AuthDef::default();
            }
            if d.auth.kind == "apikey" && d.auth.location == "header" && d.auth.key.eq_ignore_ascii_case(target) {
                d.auth = AuthDef::default();
            }
        }
        "replace_header" | "concurrent_idempotency" => {
            if kind == "replace_header" && target.eq_ignore_ascii_case("authorization") && matches!(d.auth.kind.as_str(), "bearer" | "basic") {
                d.auth = AuthDef::default();
            }
            let v = value_text(value);
            match d.headers.iter_mut().find(|h| h.key.eq_ignore_ascii_case(target)) {
                Some(h) => {
                    h.value = v;
                    h.enabled = true;
                }
                None => d.headers.push(KV::new(target, &v)),
            }
        }
        "remove_body_field" | "replace_body_field" => {
            if d.body.mode == "raw" {
                let mut j: Value = serde_json::from_str(&d.body.raw).map_err(|e| AppError::bad(format!("base body is not valid JSON, cannot patch `{}`: {}", target, e)))?;
                let ok = if kind == "remove_body_field" { jsonpath::remove(&mut j, target) } else { jsonpath::set(&mut j, target, value.clone()) };
                if !ok {
                    return Err(AppError::bad(format!("path `{}` not found in the base body", target)));
                }
                d.body.raw = serde_json::to_string_pretty(&j)?;
            } else if matches!(d.body.mode.as_str(), "form" | "urlencoded") {
                let key = target.trim_start_matches("$.");
                if kind == "remove_body_field" {
                    d.body.form.retain(|f| f.key != key);
                } else if let Some(f) = d.body.form.iter_mut().find(|f| f.key == key) {
                    f.value = value_text(value);
                } else {
                    d.body.form.push(KV::new(key, &value_text(value)));
                }
            } else {
                return Err(AppError::bad("the base request has no patchable body"));
            }
        }
        "raw_body" => {
            d.body.mode = "raw".into();
            d.body.raw = expand_marker(&value_text(value));
            if d.body.raw_type.is_empty() {
                d.body.raw_type = "json".into();
            }
        }
        "remove_query" => d.url = set_query(&d.url, target, None),
        "replace_query" => d.url = set_query(&d.url, target, Some(&value_text(value))),
        "replace_path" => {
            let Some(p) = d.params.iter_mut().find(|p| p.desc == "path" && p.key == target) else {
                return Err(AppError::bad(format!("path parameter `{}` not found", target)));
            };
            p.value = value_text(value);
        }
        other => return Err(AppError::bad(format!("unsupported mutation kind `{}`", other))),
    }
    Ok(d)
}

pub fn validate_case(c: &Value) -> Result<(), String> {
    let kind = c["mutation"]["kind"].as_str().unwrap_or("");
    if !KINDS.contains(&kind) {
        return Err(format!("unsupported mutation kind `{}`", kind));
    }
    let target = c["mutation"]["target"].as_str().unwrap_or("");
    match kind {
        "remove_header" | "replace_header" | "concurrent_idempotency" => {
            if target.is_empty() || !target.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
                return Err(format!("invalid header name `{}`", target));
            }
        }
        "remove_body_field" | "replace_body_field" => {
            if target.is_empty() {
                return Err("field path is required".into());
            }
            if target.starts_with('$') || target.starts_with('.') || target.starts_with('[') {
                match jsonpath::parse(target) {
                    Some(t) if t.iter().all(|x| matches!(x, jsonpath::Tok::Key(_) | jsonpath::Tok::Index(_))) => {}
                    _ => return Err(format!("invalid field path `{}` (wildcards are not allowed)", target)),
                }
            }
        }
        "remove_query" | "replace_query" | "replace_path" => {
            if target.is_empty() {
                return Err("target is required".into());
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------- import ----------------

fn norm_location(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "header" | "headers" | "请求头" | "头" => "header",
        "body" | "请求体" | "正文" | "报文" => "body",
        "query" | "查询" | "查询参数" => "query",
        "path" | "路径" | "路径参数" => "path",
        "auth" | "鉴权" => "header",
        _ => "",
    }
}

fn norm_mutation(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "remove" | "delete" | "移除" | "删除" | "缺失" => "remove",
        "replace" | "set" | "替换" | "覆盖" | "注入" => "replace",
        "raw" | "malformed" | "原始" | "畸形" | "原始畸形" => "raw",
        "concurrent" | "并发" | "并发幂等" => "concurrent",
        _ => "",
    }
}

fn pick<'a>(row: &'a std::collections::HashMap<String, String>, names: &[&str]) -> &'a str {
    for n in names {
        if let Some(v) = row.get(&n.to_ascii_lowercase()) {
            return v.as_str();
        }
    }
    ""
}

fn row_to_case(row: &std::collections::HashMap<String, String>, idx: usize) -> Result<Value, String> {
    let name = pick(row, &["name", "用例名", "case"]);
    let loc = norm_location(pick(row, &["location", "作用位置", "位置"]));
    let path = pick(row, &["path", "字段路径", "field", "target"]);
    let mutation = norm_mutation(pick(row, &["mutation", "变异方式", "method", "kind"]));
    let value = pick(row, &["value", "注入值", "inject"]);
    let expect = pick(row, &["expect", "预期状态码", "expect_status", "status"]);
    if loc.is_empty() {
        return Err("unknown 作用位置 / location".into());
    }
    if mutation.is_empty() {
        return Err("unknown 变异方式 / mutation".into());
    }
    let kind = match (loc, mutation) {
        ("header", "remove") => "remove_header",
        ("header", "replace") => "replace_header",
        ("header", "concurrent") => "concurrent_idempotency",
        ("body", "remove") => "remove_body_field",
        ("body", "replace") => "replace_body_field",
        ("body", "raw") => "raw_body",
        ("query", "remove") => "remove_query",
        ("query", "replace") => "replace_query",
        ("path", "replace") => "replace_path",
        _ => return Err(format!("combination {} + {} is not supported", loc, mutation)),
    };
    let statuses: Vec<i64> = expect.split(['|', ',', ';', '/', ' ']).filter_map(|s| s.trim().parse().ok()).collect();
    if statuses.is_empty() {
        return Err("预期状态码 is required (e.g. 400 or 400|422)".into());
    }
    let val: Value = if value.is_empty() && kind.starts_with("remove") { Value::Null } else if let Ok(v) = serde_json::from_str::<Value>(value) { v } else { json!(value) };
    let default_name = format!("Imported case {}", idx + 1);
    let mut c = case("imported", if name.is_empty() { &default_name } else { name }, kind, path, val, json!({"status_in": statuses, "forbid_5xx": true}));
    c["id"] = json!(format!("anom-imp-{}", new_id("c")));
    c["custom"] = json!(true);
    if kind == "concurrent_idempotency" {
        c["concurrency"] = json!(10);
        c["barrier_sync"] = json!(true);
    }
    validate_case(&c)?;
    Ok(c)
}

pub fn import_cases(text: &str, format: &str) -> Res<(Vec<Value>, Vec<Value>)> {
    let mut rows: Vec<std::collections::HashMap<String, String>> = vec![];
    match format {
        "json" => {
            let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
            let arr = v.as_array().cloned().or_else(|| v.get("cases").and_then(|c| c.as_array().cloned())).ok_or_else(|| AppError::bad("JSON must be an array of cases or {\"cases\": [...]}"))?;
            for item in arr {
                if item.get("mutation").map(|m| m.is_object()).unwrap_or(false) {
                    // already in Patch form
                    let mut c = item.clone();
                    if c["id"].as_str().unwrap_or("").is_empty() {
                        c["id"] = json!(format!("anom-imp-{}", new_id("c")));
                    }
                    c["custom"] = json!(true);
                    c["enabled"] = json!(true);
                    rows.push([("__patch".to_string(), c.to_string())].into_iter().collect());
                    continue;
                }
                let mut m = std::collections::HashMap::new();
                if let Some(o) = item.as_object() {
                    for (k, v) in o {
                        m.insert(k.to_ascii_lowercase(), match v { Value::String(s) => s.clone(), other => other.to_string() });
                    }
                }
                rows.push(m);
            }
        }
        "csv" => {
            let mut rdr = csv::ReaderBuilder::new().flexible(true).trim(csv::Trim::All).from_reader(text.trim_start_matches('\u{feff}').as_bytes());
            let headers: Vec<String> = rdr.headers().map_err(|e| AppError::bad(e.to_string()))?.iter().map(|h| h.to_ascii_lowercase()).collect();
            for rec in rdr.records() {
                let rec = rec.map_err(|e| AppError::bad(e.to_string()))?;
                rows.push(headers.iter().cloned().zip(rec.iter().map(String::from)).collect());
            }
        }
        _ => return Err(AppError::bad("format must be csv or json")),
    }
    let (mut ok, mut bad) = (vec![], vec![]);
    for (i, r) in rows.iter().enumerate() {
        if let Some(p) = r.get("__patch") {
            let c: Value = serde_json::from_str(p)?;
            match validate_case(&c) {
                Ok(()) => ok.push(c),
                Err(e) => bad.push(json!({"row": i + 1, "error": e})),
            }
            continue;
        }
        match row_to_case(r, i) {
            Ok(c) => ok.push(c),
            Err(e) => bad.push(json!({"row": i + 1, "error": e})),
        }
    }
    Ok((ok, bad))
}

pub fn template_csv() -> String {
    "用例名,作用位置,字段路径,变异方式,注入值,预期状态码\n\
     缺少 Authorization,Header,Authorization,移除,,401|403\n\
     plannedAt 非法日期,Body,$.plannedAt,替换,not-a-date,400|422\n\
     删除 customerId,Body,$.customerId,移除,,400\n\
     page 传负数,Query,page,替换,-1,400\n"
        .to_string()
}

// ---------------- fuzz dictionaries ----------------

pub fn builtin_dicts() -> Vec<(&'static str, &'static str, Vec<String>)> {
    vec![
        ("dict-invalid-dates", "Invalid date formats", ["2026-02-30T99:99:99Z", "not-a-date", "0000-00-00", "2026/12/05", "31-12-2026", "2026-13-01T00:00:00Z", "9999-99-99"].iter().map(|s| s.to_string()).collect()),
        ("dict-injection", "SQL / XSS injection strings", ["' OR '1'='1", "1; DROP TABLE users;--", "<script>alert(1)</script>", "\"><img src=x onerror=alert(1)>", "${jndi:ldap://x/a}", "../../etc/passwd", "admin'--"].iter().map(|s| s.to_string()).collect()),
        ("dict-empty-types", "Empty values and type mismatches", ["", " ", "null", "undefined", "NaN", "true", "[]", "{}", "0", "-1", "1e999"].iter().map(|s| s.to_string()).collect()),
        ("dict-boundary", "Very long / Unicode / Emoji boundaries", vec!["A".repeat(4096), "你好，世界🌏".repeat(40), "😀😃😄😁".repeat(100), "\u{0000}\u{0001}\u{202E}rtl".to_string(), "𠮷野家".to_string(), "\t\r\n".to_string()]),
    ]
}

pub fn parse_txt_dict(text: &str) -> Vec<String> {
    text.lines().map(|l| l.trim_end_matches('\r').to_string()).filter(|l| !l.trim().is_empty() && !l.starts_with('#')).collect()
}

/// Expands dictionary entries into Patch cases targeting one field.
pub fn fuzz_cases(def: &RequestDef, dict_id: &str, entries: &[String], location: &str, field: &str, expect: &[i64]) -> Res<Vec<Value>> {
    let kind = match location {
        "body" => "replace_body_field",
        "query" => "replace_query",
        "header" => "replace_header",
        "path" => "replace_path",
        other => return Err(AppError::bad(format!("unknown location `{}`", other))),
    };
    let mut out = vec![];
    for (i, e) in entries.iter().enumerate() {
        let shown: String = e.chars().take(24).collect();
        let mut c = case("fuzz", &format!("Fuzz {} = {}", field, shown.escape_debug()), kind, field, json!(e), json!({"status_in": expect, "forbid_5xx": true}));
        c["id"] = json!(format!("anom-fuzz-{}-{}-{}", slug(dict_id), slug(field), i));
        c["source_dict_id"] = json!(dict_id);
        validate_case(&c).map_err(AppError::bad)?;
        // dry run to make sure the patch applies to the base request
        apply_patch(def, &c)?;
        out.push(c);
    }
    Ok(out)
}

// ---------------- execution ----------------

#[derive(Clone, Debug, serde::Serialize)]
pub struct CaseResult {
    pub id: String,
    pub group: String,
    pub name: String,
    pub expected: String,
    pub status: u16,
    pub dur_ms: f64,
    /// ok | warn | risk
    pub verdict: String,
    pub message: String,
    pub history_id: String,
    pub statuses: Vec<u16>,
}

fn expect_text(e: &Value) -> String {
    let mut parts = vec![];
    if let Some(a) = e["status_in"].as_array() {
        parts.push(a.iter().filter_map(|x| x.as_i64()).map(|x| x.to_string()).collect::<Vec<_>>().join("|"));
    }
    if let Some(m) = e["max_ms"].as_i64() {
        parts.push(format!("<{}ms", m));
    }
    if e["expect_timeout"].as_bool() == Some(true) {
        parts.push("timeout".into());
    }
    if let Some(m) = e["max_created_201"].as_i64() {
        parts.push(format!("≤{}×201", m));
    }
    parts.join(" ")
}

pub fn judge(expect: &Value, status: u16, dur_ms: f64, timed_out: bool) -> (&'static str, String) {
    let forbid_5xx = expect["forbid_5xx"].as_bool().unwrap_or(false);
    if expect["expect_timeout"].as_bool() == Some(true) {
        return if timed_out { ("ok", "client timeout protection triggered".into()) } else { ("risk", format!("expected the call to time out but got {}", status)) };
    }
    if timed_out || status == 0 {
        return ("risk", "no response (timeout or connection error)".into());
    }
    let allowed: Vec<i64> = expect["status_in"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
    if status >= 500 && (forbid_5xx || !allowed.contains(&(status as i64))) {
        return ("risk", format!("unexpected {} server error", status));
    }
    if !allowed.is_empty() && !allowed.contains(&(status as i64)) {
        let want_reject = allowed.iter().all(|s| *s >= 400);
        if want_reject && (200..300).contains(&status) {
            return ("risk", format!("illegal input was accepted with {}", status));
        }
        return ("warn", format!("status {} differs from expected {:?}", status, allowed));
    }
    if let Some(m) = expect["max_ms"].as_f64() {
        if dur_ms > m {
            return ("warn", format!("slow response {:.0}ms > {:.0}ms", dur_ms, m));
        }
    }
    ("ok", "as expected".into())
}

async fn send_rendered(client: &reqwest::Client, r: &Rendered) -> Exec {
    http::execute(client, r).await
}

pub async fn run(core: &Arc<Core>, def: RequestDef, cases: Vec<Value>, env_id: Option<&str>) -> Res<Value> {
    let batch_id = new_id("batch");
    let started = now_ms();
    {
        let db = core.db.lock();
        db.execute(
            "INSERT INTO test_run_batch(id,target_kind,target_id,run_kind,config_json) VALUES(?1,'request',?2,'anomaly',?3)",
            rusqlite::params![batch_id, if def.id.is_empty() { "adhoc".to_string() } else { def.id.clone() }, json!({"cases": cases.len(), "env_id": env_id}).to_string()],
        )?;
    }
    let net = core.net_settings();
    let mut results: Vec<CaseResult> = vec![];
    let extra = core.sensitive_headers();
    let total = cases.len();
    for (idx, c) in cases.iter().enumerate() {
        let id = c["id"].as_str().unwrap_or("").to_string();
        let group = c["group"].as_str().unwrap_or("").to_string();
        let name = c["name"].as_str().unwrap_or("").to_string();
        let expect = c["expect"].clone();
        let kind = c["mutation"]["kind"].as_str().unwrap_or("none").to_string();
        let mk = |status: u16, dur: f64, verdict: &str, message: String, hid: String, statuses: Vec<u16>| CaseResult { id: id.clone(), group: group.clone(), name: name.clone(), expected: expect_text(&expect), status, dur_ms: dur, verdict: verdict.into(), message, history_id: hid, statuses };
        // Mock preset linkage
        let mut restore: Option<(String, String)> = None;
        if kind == "mock_preset" {
            let Some(route_id) = def.mock_route_id.clone() else {
                results.push(mk(0, 0.0, "warn", "no linked Mock route; link one or convert this request to a Mock route".into(), String::new(), vec![]));
                continue;
            };
            let prev: String = { let db = core.db.lock(); db.query_row("SELECT chaos_preset FROM mock_route WHERE id=?1", [&route_id], |r| r.get(0)).unwrap_or("normal".into()) };
            let preset = c["mutation"]["value"].as_str().unwrap_or("normal").to_string();
            mock::dispatch(core, "mock.setPreset", &json!({"route_id": route_id, "preset": preset})).await?;
            restore = Some((route_id, prev));
        }
        let mutated = match apply_patch(&def, c) {
            Ok(m) => m,
            Err(e) => {
                results.push(mk(0, 0.0, "warn", format!("patch could not be applied: {}", e.message), String::new(), vec![]));
                if let Some((rid, prev)) = restore {
                    let _ = mock::dispatch(core, "mock.setPreset", &json!({"route_id": rid, "preset": prev})).await;
                }
                continue;
            }
        };
        let prepared = Prepared::new(core, mutated, env_id);
        let rendered = match prepared.render(&Ctx::default()) {
            Ok(r) => r,
            Err(e) => {
                results.push(mk(0, 0.0, "warn", e.message, String::new(), vec![]));
                continue;
            }
        };
        let rendered = {
            // `{{$runId}}` must be identical for every concurrent caller: render once, reuse.
            rendered
        };
        let timeout_override = expect["timeout_ms"].as_u64();
        let client = http::build_client(&net, timeout_override)?;
        let conc = c["concurrency"].as_u64().unwrap_or(1).clamp(1, 200) as usize;
        let result = if kind == "concurrent_idempotency" && conc > 1 {
            let barrier = Arc::new(tokio::sync::Barrier::new(conc));
            let mut handles = vec![];
            for _ in 0..conc {
                let (cl, r, b) = (client.clone(), rendered.clone(), barrier.clone());
                handles.push(tokio::spawn(async move {
                    b.wait().await;
                    send_rendered(&cl, &r).await
                }));
            }
            let mut execs = vec![];
            for h in handles {
                if let Ok(e) = h.await {
                    execs.push(e);
                }
            }
            let statuses: Vec<u16> = execs.iter().map(|e| e.status).collect();
            let created = statuses.iter().filter(|s| **s == 201).count() as i64;
            let has5 = statuses.iter().any(|s| *s >= 500);
            let max_c = expect["max_created_201"].as_i64();
            let (verdict, msg) = if has5 || statuses.iter().any(|s| *s == 0) {
                ("risk", format!("{} concurrent calls returned a 5xx / no response: {:?}", conc, statuses))
            } else if max_c.map(|m| created > m).unwrap_or(false) {
                ("risk", format!("idempotency not enforced: {} × 201 (max {})", created, max_c.unwrap_or(1)))
            } else {
                ("ok", format!("{} concurrent calls released together; statuses {:?}", conc, statuses))
            };
            let first = execs.first().cloned().unwrap_or_default();
            let mut hid = String::new();
            for (i, e) in execs.iter().enumerate() {
                let cat = http::categorize(e.status, &e.error_kind, false);
                let hn = HistoryNew { request_id: def.id.clone(), request_name: format!("{} [{}/{}]", def.name, i + 1, conc), run_kind: "anomaly".into(), batch_id: Some(batch_id.clone()), replay_of: String::new(), method: rendered.method.clone(), url: rendered.url.clone(), req_headers: rendered.headers.clone(), req_body: rendered.body_text(), status: e.status, resp_headers: e.headers.clone(), resp_body: e.body.clone(), dur_ms: e.dur_ms, resp_size: e.size, assertions: json!([]), error: e.error.clone(), error_category: cat.into(), note: format!("case {}", id), ts_ms: now_ms(), secrets: rendered.secrets.clone() };
                let db = core.db.lock();
                if let Ok(h) = history::insert(&db, &hn, &extra) {
                    if i == 0 {
                        hid = h;
                    }
                }
            }
            mk(first.status, execs.iter().map(|e| e.dur_ms).fold(0.0, f64::max), verdict, msg, hid, statuses)
        } else {
            let retries = expect["retry"].as_u64().unwrap_or(0);
            let mut ex = send_rendered(&client, &rendered).await;
            let mut attempts = 1;
            while ex.status >= 500 && attempts <= retries {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                ex = send_rendered(&client, &rendered).await;
                attempts += 1;
            }
            let timed_out = ex.error_kind == "timeout";
            let (verdict, msg) = judge(&expect, ex.status, ex.dur_ms, timed_out || (ex.status == 0 && !ex.error.is_empty()));
            let cat = http::categorize(ex.status, &ex.error_kind, false);
            let hn = HistoryNew { request_id: def.id.clone(), request_name: def.name.clone(), run_kind: "anomaly".into(), batch_id: Some(batch_id.clone()), replay_of: String::new(), method: rendered.method.clone(), url: rendered.url.clone(), req_headers: rendered.headers.clone(), req_body: truncate_chars(&rendered.body_text(), 4096), status: ex.status, resp_headers: ex.headers.clone(), resp_body: ex.body.clone(), dur_ms: ex.dur_ms, resp_size: ex.size, assertions: json!([]), error: ex.error.clone(), error_category: cat.into(), note: format!("case {}: {}", id, name), ts_ms: now_ms(), secrets: rendered.secrets.clone() };
            let hid = { let db = core.db.lock(); history::insert(&db, &hn, &extra).unwrap_or_default() };
            let note = if attempts > 1 { format!("{} (after {} attempts)", msg, attempts) } else { msg };
            mk(ex.status, ex.dur_ms, verdict, note, hid, vec![ex.status])
        };
        if let Some((rid, prev)) = restore {
            let _ = mock::dispatch(core, "mock.setPreset", &json!({"route_id": rid, "preset": prev})).await;
        }
        (core.emit)("anomaly:progress", json!({"batch_id": batch_id, "index": idx + 1, "total": total, "result": &result}));
        results.push(result);
    }
    let ok = results.iter().filter(|r| r.verdict == "ok").count();
    let warn = results.iter().filter(|r| r.verdict == "warn").count();
    let risk = results.iter().filter(|r| r.verdict == "risk").count();
    let summary = json!({"total": results.len(), "ok": ok, "warn": warn, "risk": risk, "dur_ms": now_ms() - started});
    {
        let db = core.db.lock();
        db.execute("UPDATE test_run_batch SET summary_json=?1, status_breakdown_json=?2 WHERE id=?3", rusqlite::params![summary.to_string(), json!({"results": results}).to_string(), batch_id])?;
    }
    Ok(json!({"batch_id": batch_id, "results": results, "risk_count": risk, "summary": summary}))
}

fn load_def(core: &Core, p: &Value) -> Res<RequestDef> {
    if let Some(r) = p.get("request").filter(|v| !v.is_null()) {
        let mut d: RequestDef = serde_json::from_value(r.clone())?;
        if !d.id.is_empty() {
            if let Ok(saved) = { let db = core.db.lock(); requests::load_request(&db, &d.id) } {
                let mask = super::redact::MASK;
                if d.auth.token == mask { d.auth.token = saved.auth.token; }
                if d.auth.value == mask { d.auth.value = saved.auth.value; }
                if d.auth.password == mask { d.auth.password = saved.auth.password; }
            }
        }
        return Ok(d);
    }
    let db = core.db.lock();
    requests::load_request(&db, req_s(p, "request_id")?)
}

pub async fn dispatch(core: &Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "anomaly.derive" => {
            let def = load_def(core, p)?;
            let derived = derive_cases(&def);
            let merged = merge_cases(&def.anomaly_cases, derived);
            if b(p, "save").unwrap_or(true) && !def.id.is_empty() {
                let db = core.db.lock();
                db.execute("UPDATE request_item SET anomaly_cases_json=?1 WHERE id=?2", rusqlite::params![serde_json::to_string(&merged)?, def.id])?;
            }
            Ok(json!({"cases": merged, "network_calls": 0}))
        }
        "anomaly.saveCases" => {
            let id = req_s(p, "request_id")?;
            let cases = p.get("cases").cloned().unwrap_or(json!([]));
            for c in cases.as_array().cloned().unwrap_or_default() {
                validate_case(&c).map_err(AppError::bad)?;
            }
            let db = core.db.lock();
            db.execute("UPDATE request_item SET anomaly_cases_json=?1 WHERE id=?2", rusqlite::params![cases.to_string(), id])?;
            Ok(json!({"saved": cases.as_array().map(|a| a.len()).unwrap_or(0)}))
        }
        "anomaly.preview" => {
            let def = load_def(core, p)?;
            let c = p.get("case").cloned().ok_or_else(|| AppError::bad("missing case"))?;
            validate_case(&c).map_err(AppError::bad)?;
            let mutated = apply_patch(&def, &c)?;
            let describe = |d: &RequestDef| -> Value {
                let mut m = Map::new();
                m.insert("url".into(), json!(d.url));
                m.insert("headers".into(), json!(d.headers.iter().filter(|h| h.enabled).map(|h| format!("{}: {}", h.key, if super::redact::is_sensitive_header(&h.key, &[]) { super::redact::REDACTED.to_string() } else { h.value.clone() })).collect::<Vec<_>>()));
                m.insert("auth".into(), json!(d.auth.kind));
                m.insert("body".into(), json!(if d.body.mode == "raw" { truncate_chars(&d.body.raw, 8000) } else { format!("[{}]", d.body.mode) }));
                Value::Object(m)
            };
            Ok(json!({"before": describe(&def), "after": describe(&mutated)}))
        }
        "anomaly.importCases" => {
            let id = req_s(p, "request_id")?;
            let fmt = req_s(p, "format")?;
            let text = match s(p, "content") {
                Some(t) => t.to_string(),
                None => std::fs::read_to_string(req_s(p, "file_path")?)?,
            };
            let (cases, rejected) = import_cases(&text, fmt)?;
            if b(p, "preview").unwrap_or(false) {
                return Ok(json!({"imported_count": cases.len(), "cases": cases, "rejected": rejected, "applied": false}));
            }
            let db = core.db.lock();
            let def = requests::load_request(&db, id)?;
            let mut merged = def.anomaly_cases.clone();
            merged.extend(cases.iter().cloned());
            db.execute("UPDATE request_item SET anomaly_cases_json=?1 WHERE id=?2", rusqlite::params![serde_json::to_string(&merged)?, id])?;
            Ok(json!({"imported_count": cases.len(), "cases": cases, "rejected": rejected, "applied": true}))
        }
        "anomaly.applyFuzzDict" => {
            let id = req_s(p, "request_id")?;
            let def = { let db = core.db.lock(); requests::load_request(&db, id)? };
            let (dict_id, entries) = if let Some(path) = s(p, "txt_path").filter(|x| !x.is_empty()) {
                ("dict-custom-txt".to_string(), parse_txt_dict(&std::fs::read_to_string(path)?))
            } else if let Some(text) = s(p, "txt_content") {
                ("dict-custom-txt".to_string(), parse_txt_dict(text))
            } else {
                let did = req_s(p, "dict_id")?;
                let e = builtin_dicts().into_iter().find(|d| d.0 == did).map(|d| d.2);
                match e {
                    Some(e) => (did.to_string(), e),
                    None => {
                        let db = core.db.lock();
                        let j: String = db.query_row("SELECT entries_json FROM test_fuzz_dict WHERE id=?1", [did], |r| r.get(0)).map_err(|_| AppError::not_found("dictionary not found"))?;
                        (did.to_string(), serde_json::from_str(&j).unwrap_or_default())
                    }
                }
            };
            if entries.is_empty() {
                return Err(AppError::bad("the dictionary has no entries"));
            }
            let expect: Vec<i64> = match p.get("expect_status") {
                Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_i64()).collect(),
                Some(Value::Number(n)) => n.as_i64().into_iter().collect(),
                Some(Value::String(s)) => s.split(['|', ',']).filter_map(|x| x.trim().parse().ok()).collect(),
                _ => vec![400],
            };
            let cases = fuzz_cases(&def, &dict_id, &entries, s_or(p, "target_location", "body"), req_s(p, "field_path")?, &expect)?;
            if b(p, "preview").unwrap_or(false) {
                return Ok(json!({"added_count": cases.len(), "cases": cases, "applied": false}));
            }
            let mut merged: Vec<Value> = def.anomaly_cases.iter().filter(|c| !cases.iter().any(|n| n["id"] == c["id"])).cloned().collect();
            merged.extend(cases.iter().cloned());
            let db = core.db.lock();
            db.execute("UPDATE request_item SET anomaly_cases_json=?1 WHERE id=?2", rusqlite::params![serde_json::to_string(&merged)?, id])?;
            Ok(json!({"added_count": cases.len(), "cases": cases, "applied": true}))
        }
        "anomaly.dicts" => {
            let mut out: Vec<Value> = builtin_dicts().into_iter().map(|(id, name, e)| json!({"id": id, "name": name, "builtin": true, "count": e.len()})).collect();
            let db = core.db.lock();
            let mut st = db.prepare("SELECT id,name,entries_json FROM test_fuzz_dict ORDER BY created_at")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for r in rows {
                let (id, name, e) = r?;
                out.push(json!({"id": id, "name": name, "builtin": false, "count": serde_json::from_str::<Vec<String>>(&e).map(|v| v.len()).unwrap_or(0)}));
            }
            Ok(json!({"dicts": out}))
        }
        "anomaly.saveDict" => {
            let name = req_s(p, "name")?;
            let entries = parse_txt_dict(req_s(p, "content")?);
            let id = new_id("dict");
            let db = core.db.lock();
            db.execute("INSERT INTO test_fuzz_dict(id,name,category,entries_json) VALUES(?1,?2,'custom',?3)", rusqlite::params![id, name, serde_json::to_string(&entries)?])?;
            Ok(json!({"id": id, "count": entries.len()}))
        }
        "anomaly.run" => {
            let def = load_def(core, p)?;
            let mut cases: Vec<Value> = p.get("cases").and_then(|c| c.as_array().cloned()).unwrap_or_else(|| def.anomaly_cases.clone());
            cases.retain(|c| c["enabled"].as_bool().unwrap_or(true));
            if cases.is_empty() {
                return Err(AppError::bad("no enabled anomaly cases; derive the matrix first"));
            }
            for c in &cases {
                validate_case(c).map_err(AppError::bad)?;
            }
            if let Some(preset) = s(p, "mock_preset").filter(|x| !x.is_empty()) {
                if let Some(rid) = &def.mock_route_id {
                    mock::dispatch(core, "mock.setPreset", &json!({"route_id": rid, "preset": preset})).await?;
                }
            }
            run(core, def, cases, s(p, "env_id").filter(|x| !x.is_empty())).await
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> RequestDef {
        RequestDef {
            id: "r1".into(),
            name: "Create order".into(),
            method: "POST".into(),
            url: "{{baseUrl}}/api/orders?page=1".into(),
            auth: AuthDef { kind: "bearer".into(), token: "{{token}}".into(), ..Default::default() },
            headers: vec![KV::new("Idempotency-Key", "{{$uuid}}")],
            body: BodyReq { mode: "raw".into(), raw: r#"{"customerId":"6f1a0f0e-1d2c-4c33-9a38-2f6b6a8a3c01","quantity":2,"plannedAt":"2026-12-05T09:30:00Z","note":"hello","vip":true}"#.into(), ..Default::default() },
            mock_route_id: Some("mrt-1".into()),
            ..Default::default()
        }
    }

    #[test]
    fn derives_all_groups_without_network() {
        let cases = derive_cases(&base());
        let names: Vec<String> = cases.iter().map(|c| c["name"].as_str().unwrap().to_string()).collect();
        let has = |s: &str| names.iter().any(|n| n.contains(s));
        assert!(has("Remove Authorization"), "{names:?}");
        assert!(has("Forged invalid token") && has("Expired JWT") && has("role header"));
        assert!(has("Missing required field customerId"));
        assert!(has("quantity sent as a string") && has("quantity negative"));
        assert!(has("plannedAt illegal date"));
        assert!(has("customerId illegal UUID"));
        assert!(has("2048 characters"));
        assert!(has("Malformed JSON") && has("Empty body") && has("Oversized"));
        assert!(has("10 concurrent"));
        assert!(has("slow endpoint") && has("one-shot 503") && has("hang"));
        let conc = cases.iter().find(|c| c["group"] == "concurrency").unwrap();
        assert_eq!(conc["concurrency"], 10);
        assert_eq!(conc["expect"]["max_created_201"], 1);
        // ids are unique and deterministic
        let mut ids: Vec<&str> = cases.iter().map(|c| c["id"].as_str().unwrap()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert_eq!(derive_cases(&base()).len(), cases.len());
    }

    #[test]
    fn patches_apply_relative_to_the_base() {
        let b0 = base();
        let rm = apply_patch(&b0, &json!({"mutation":{"kind":"remove_header","target":"Authorization"}})).unwrap();
        assert_eq!(rm.auth.kind, "none");
        let rb = apply_patch(&b0, &json!({"mutation":{"kind":"replace_body_field","target":"$.plannedAt","value":"not-a-date"}})).unwrap();
        assert!(rb.body.raw.contains("not-a-date"));
        assert!(b0.body.raw.contains("2026-12-05"), "base must stay untouched");
        let del = apply_patch(&b0, &json!({"mutation":{"kind":"remove_body_field","target":"$.quantity"}})).unwrap();
        assert!(!del.body.raw.contains("quantity"));
        let q = apply_patch(&b0, &json!({"mutation":{"kind":"replace_query","target":"page","value":"-1"}})).unwrap();
        assert!(q.url.ends_with("page=-1"));
        let raw = apply_patch(&b0, &json!({"mutation":{"kind":"raw_body","target":"","value":"__EMPTY__"}})).unwrap();
        assert_eq!(raw.body.raw, "");
        assert!(apply_patch(&b0, &json!({"mutation":{"kind":"remove_body_field","target":"$.nope"}})).is_err());
        // a base change flows through to the patched case
        let mut changed = b0.clone();
        changed.url = "{{baseUrl}}/v2/orders".into();
        let again = apply_patch(&changed, &json!({"mutation":{"kind":"remove_header","target":"Authorization"}})).unwrap();
        assert_eq!(again.url, "{{baseUrl}}/v2/orders");
    }

    #[test]
    fn verdict_rules_follow_the_spec() {
        let e400 = json!({"status_in":[400,422],"forbid_5xx":true});
        assert_eq!(judge(&e400, 400, 10.0, false).0, "ok");
        assert_eq!(judge(&e400, 500, 10.0, false).0, "risk");
        assert_eq!(judge(&e400, 200, 10.0, false).0, "risk");
        assert_eq!(judge(&e400, 404, 10.0, false).0, "warn");
        assert_eq!(judge(&e400, 0, 0.0, true).0, "risk");
        assert_eq!(judge(&json!({"status_in":[201],"max_ms":1000}), 201, 1520.0, false).0, "warn");
        assert_eq!(judge(&json!({"expect_timeout":true}), 0, 2000.0, true).0, "ok");
    }

    #[test]
    fn imports_csv_with_chinese_headers_and_rejects_bad_rows() {
        let (ok, bad) = import_cases(&template_csv(), "csv").unwrap();
        assert_eq!(ok.len(), 4, "{bad:?}");
        assert!(ok.iter().all(|c| c["custom"] == true));
        assert_eq!(ok[0]["mutation"]["kind"], "remove_header");
        assert_eq!(ok[1]["mutation"]["kind"], "replace_body_field");
        assert_eq!(ok[1]["expect"]["status_in"], json!([400, 422]));
        let (ok2, bad2) = import_cases("name,location,path,mutation,value,expect_status\nx,Cookie,a,replace,1,400\ny,Body,$.a[*],replace,1,400\nz,Body,$.a,replace,1,\n", "csv").unwrap();
        assert!(ok2.is_empty());
        assert_eq!(bad2.len(), 3);
        let (j, _) = import_cases(r#"[{"name":"j","location":"Body","path":"$.a","mutation":"replace","value":"1","expect_status":"400"}]"#, "json").unwrap();
        assert_eq!(j.len(), 1);
    }

    #[test]
    fn fuzz_dictionaries_expand_per_entry() {
        let dicts = builtin_dicts();
        assert_eq!(dicts.len(), 4);
        let d = &dicts[0];
        let cases = fuzz_cases(&base(), d.0, &d.2, "body", "$.plannedAt", &[400]).unwrap();
        assert_eq!(cases.len(), d.2.len());
        assert!(cases.iter().all(|c| c["source_dict_id"] == d.0 && c["expect"]["status_in"] == json!([400])));
        assert_eq!(parse_txt_dict("a\n\n# c\nb\r\n"), vec!["a".to_string(), "b".to_string()]);
        assert!(fuzz_cases(&base(), "x", &["1".into()], "path", "id", &[400]).is_err(), "unknown path param is rejected");
        assert_eq!(fuzz_cases(&base(), "x", &["-5".into()], "query", "page", &[400]).unwrap().len(), 1);
    }
}
