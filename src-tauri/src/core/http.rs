//! Request rendering and sending, assertions, variable extraction, suite runs.
use super::history::{self, HistoryNew};
use super::jsonpath;
use super::model::*;
use super::redact;
use super::requests::{self, ResolvedEnv};
use super::secrets;
use super::template::{self, Ctx};
use super::util::*;
use super::Core;
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum RBody {
    None,
    Text(String),
    Bytes(Vec<u8>),
    Urlencoded(Vec<(String, String)>),
    Multipart(Vec<KV>),
}

#[derive(Clone, Debug)]
pub struct Rendered {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: RBody,
    /// Secret values that must never be persisted (auth tokens, passwords, secret env values).
    pub secrets: Vec<String>,
}

impl Rendered {
    pub fn body_text(&self) -> String {
        match &self.body {
            RBody::None => String::new(),
            RBody::Text(t) => t.clone(),
            RBody::Bytes(b) => format!("[binary {} bytes]", b.len()),
            RBody::Urlencoded(p) => p.iter().map(|(k, v)| format!("{}={}", k, urlencode(v))).collect::<Vec<_>>().join("&"),
            RBody::Multipart(f) => f.iter().filter(|x| x.enabled).map(|x| format!("{}={}", x.key, if x.desc == "file" { format!("@{}", x.value) } else { x.value.clone() })).collect::<Vec<_>>().join("&"),
        }
    }
}

pub fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// A request whose templates are ready; rendering per call is cheap.
pub struct Prepared {
    pub def: RequestDef,
    pub inherited: Vec<KV>,
    pub env_vars: HashMap<String, String>,
    pub env_headers: Vec<KV>,
    pub secret_values: Vec<String>,
}

impl Prepared {
    pub fn new(core: &Core, def: RequestDef, env_id: Option<&str>) -> Prepared {
        let db = core.db.lock();
        let env: ResolvedEnv = requests::resolve_env(&db, env_id);
        let inherited = requests::inherited_folder_headers(&db, def.folder_id.as_deref());
        Prepared { def, inherited, env_vars: env.vars, env_headers: env.headers, secret_values: env.secret_values }
    }

    pub fn render(&self, ctx_extra: &Ctx) -> Res<Rendered> {
        let ctx = Ctx {
            vars: Some(&self.env_vars),
            data: ctx_extra.data,
            auth_token: ctx_extra.auth_token,
            vu: ctx_extra.vu,
            iter: ctx_extra.iter,
            seq: ctx_extra.seq,
            req: None,
        };
        let d = &self.def;
        let mut url = template::render(&d.url, &ctx);
        // path params
        for p in d.params.iter().filter(|p| p.enabled && p.desc == "path") {
            let v = template::render(&p.value, &ctx);
            url = url.replace(&format!("{{{}}}", p.key), &v).replace(&format!(":{}", p.key), &v);
        }
        let mut secrets_out: Vec<String> = self.secret_values.clone();
        let mut headers: Vec<(String, String)> = vec![];
        let put = |headers: &mut Vec<(String, String)>, k: String, v: String| {
            if let Some(h) = headers.iter_mut().find(|(hk, _)| hk.eq_ignore_ascii_case(&k)) {
                h.1 = v;
            } else {
                headers.push((k, v));
            }
        };
        for h in self.env_headers.iter().chain(self.inherited.iter()).chain(d.headers.iter()).filter(|h| h.enabled && !h.key.trim().is_empty()) {
            put(&mut headers, template::render(h.key.trim(), &ctx), template::render(&secrets::resolve(&h.value), &ctx));
        }
        let a = &d.auth;
        let mut remember = |v: &str| {
            if !v.is_empty() {
                secrets_out.push(v.to_string());
            }
        };
        match a.kind.as_str() {
            "bearer" => {
                let t = template::render(&secrets::resolve(&a.token), &ctx);
                remember(&t);
                if !t.is_empty() {
                    put(&mut headers, "Authorization".into(), format!("Bearer {}", t));
                }
            }
            "apikey" => {
                let v = template::render(&secrets::resolve(&a.value), &ctx);
                remember(&v);
                let k = if a.key.is_empty() { "X-Api-Key".to_string() } else { a.key.clone() };
                if a.location == "query" {
                    let sep = if url.contains('?') { '&' } else { '?' };
                    url = format!("{}{}{}={}", url, sep, k, urlencode(&v));
                } else if !v.is_empty() {
                    put(&mut headers, k, v);
                }
            }
            "basic" => {
                let u = template::render(&a.username, &ctx);
                let p = template::render(&secrets::resolve(&a.password), &ctx);
                remember(&p);
                let tok = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", u, p));
                remember(&tok);
                put(&mut headers, "Authorization".into(), format!("Basic {}", tok));
            }
            _ => {}
        }
        let body = match d.body.mode.as_str() {
            "raw" => {
                let text = template::render(&d.body.raw, &ctx);
                if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
                    let ct = match d.body.raw_type.as_str() {
                        "xml" => "application/xml",
                        "text" => "text/plain",
                        _ => "application/json",
                    };
                    headers.push(("Content-Type".into(), ct.into()));
                }
                RBody::Text(text)
            }
            "urlencoded" => RBody::Urlencoded(
                d.body.form.iter().filter(|f| f.enabled && !f.key.is_empty()).map(|f| (template::render(&f.key, &ctx), template::render(&f.value, &ctx))).collect(),
            ),
            "form" => RBody::Multipart(
                d.body.form.iter().filter(|f| f.enabled && !f.key.is_empty()).map(|f| KV { key: template::render(&f.key, &ctx), value: template::render(&f.value, &ctx), enabled: true, desc: f.desc.clone() }).collect(),
            ),
            "binary" => {
                if d.body.binary_path.is_empty() {
                    RBody::None
                } else {
                    RBody::Bytes(std::fs::read(&d.body.binary_path).map_err(|e| AppError::bad(format!("cannot read binary body file: {}", e)))?)
                }
            }
            _ => RBody::None,
        };
        Ok(Rendered { method: d.method.to_ascii_uppercase(), url, headers, body, secrets: secrets_out })
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Exec {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub size: usize,
    pub dur_ms: f64,
    pub error: String,
    /// "" | "timeout" | "network"
    pub error_kind: String,
}

pub struct NetSettings {
    pub insecure_tls: bool,
    pub proxy_url: Option<String>,
    pub timeout_ms: u64,
}

pub fn build_client(net: &NetSettings, timeout_override: Option<u64>) -> Res<reqwest::Client> {
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(Duration::from_millis(timeout_override.unwrap_or(net.timeout_ms).max(100)))
        .danger_accept_invalid_certs(net.insecure_tls)
        .pool_max_idle_per_host(256)
        .user_agent("APIstein/2.0");
    if let Some(p) = &net.proxy_url {
        let proxy = reqwest::Proxy::all(p.as_str()).map_err(|e| AppError::bad(format!("invalid proxy `{}`: {}", p, e)))?.no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,::1"));
        b = b.proxy(proxy);
    } else {
        b = b.no_proxy();
    }
    b.build().map_err(|e| AppError::internal(e.to_string()))
}

pub async fn execute(client: &reqwest::Client, r: &Rendered) -> Exec {
    let method = reqwest::Method::from_bytes(r.method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut rb = client.request(method, &r.url);
    for (k, v) in &r.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    match &r.body {
        RBody::None => {}
        RBody::Text(t) => rb = rb.body(t.clone()),
        RBody::Bytes(b) => rb = rb.body(b.clone()),
        RBody::Urlencoded(p) => {
            let s = p.iter().map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v))).collect::<Vec<_>>().join("&");
            if !r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
                rb = rb.header("Content-Type", "application/x-www-form-urlencoded");
            }
            rb = rb.body(s);
        }
        RBody::Multipart(fields) => {
            let mut form = reqwest::multipart::Form::new();
            for f in fields {
                if f.desc == "file" {
                    match std::fs::read(&f.value) {
                        Ok(bytes) => {
                            let name = std::path::Path::new(&f.value).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
                            form = form.part(f.key.clone(), reqwest::multipart::Part::bytes(bytes).file_name(name));
                        }
                        Err(e) => return Exec { error: format!("cannot read upload file `{}`: {}", f.value, e), error_kind: "network".into(), ..Default::default() },
                    }
                } else {
                    form = form.text(f.key.clone(), f.value.clone());
                }
            }
            rb = rb.multipart(form);
        }
    }
    let started = Instant::now();
    match rb.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let headers: Vec<(String, String)> = resp.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("<binary>").to_string())).collect();
            let ct = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
            match resp.bytes().await {
                Ok(bytes) => {
                    let dur = started.elapsed().as_secs_f64() * 1000.0;
                    let textual = ct.is_empty() || ct.contains("json") || ct.contains("text") || ct.contains("xml") || ct.contains("javascript") || ct.contains("html") || ct.contains("x-www-form");
                    let body = if textual {
                        let cap = bytes.len().min(5 * 1024 * 1024);
                        String::from_utf8_lossy(&bytes[..cap]).to_string()
                    } else {
                        format!("[binary {} bytes, content-type {}]", bytes.len(), ct)
                    };
                    Exec { status, headers, body, size: bytes.len(), dur_ms: dur, ..Default::default() }
                }
                Err(e) => {
                    let kind = if e.is_timeout() { "timeout" } else { "network" };
                    Exec { status: 0, headers, dur_ms: started.elapsed().as_secs_f64() * 1000.0, error: e.to_string(), error_kind: kind.into(), ..Default::default() }
                }
            }
        }
        Err(e) => {
            let kind = if e.is_timeout() { "timeout" } else { "network" };
            let msg = if e.is_timeout() { "request timed out".to_string() } else { error_chain(&e) };
            Exec { dur_ms: started.elapsed().as_secs_f64() * 1000.0, error: msg, error_kind: kind.into(), ..Default::default() }
        }
    }
}

fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        s.push_str(&format!(": {}", c));
        cur = c.source();
    }
    s
}

/// Mutually exclusive classification from method 7.4.
pub fn categorize(status: u16, error_kind: &str, assert_failed: bool) -> &'static str {
    if !error_kind.is_empty() || status == 0 {
        return "timeout";
    }
    match status {
        500..=599 => "server_error",
        429 => "rate_limit",
        401 | 403 => "auth",
        400 => "bad_request",
        400..=499 => "client_other",
        _ => {
            if assert_failed {
                "assert"
            } else {
                "ok"
            }
        }
    }
}

// ---------------- assertions ----------------

#[derive(Clone, Debug, Serialize, Default)]
pub struct AssertResult {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub message: String,
    pub actual: Value,
    pub expected: Value,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn cmp_op(op: &str, actual: &Value, expected: &Value) -> (bool, String) {
    match op {
        "eq" => {
            let ok = match (actual, expected) {
                (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
                (a, b) => a == b,
            };
            (ok, format!("expected {} == {} ({} vs {})", actual, expected, jsonpath::type_name(actual), jsonpath::type_name(expected)))
        }
        "ne" => (actual != expected, format!("expected {} != {}", actual, expected)),
        "gt" | "lt" | "gte" | "lte" => match (num(actual), num(expected)) {
            (Some(a), Some(e)) => {
                let ok = match op {
                    "gt" => a > e,
                    "lt" => a < e,
                    "gte" => a >= e,
                    _ => a <= e,
                };
                (ok, format!("expected {} {} {}", a, op, e))
            }
            _ => (false, format!("non-numeric comparison: {} {} {}", actual, op, expected)),
        },
        "contains" => {
            let ok = match actual {
                Value::String(s) => s.contains(&template::value_to_string(expected)),
                Value::Array(a) => a.contains(expected),
                _ => false,
            };
            (ok, format!("expected {} to contain {}", actual, expected))
        }
        "matches" => {
            let pat = template::value_to_string(expected);
            match regex::Regex::new(&pat) {
                Ok(re) => (re.is_match(&template::value_to_string(actual)), format!("expected {} to match /{}/", actual, pat)),
                Err(e) => (false, format!("bad regex: {}", e)),
            }
        }
        "type_is" => {
            let want = template::value_to_string(expected);
            let got = jsonpath::type_name(actual);
            let ok = got == want || (want == "number" && got == "integer");
            (ok, format!("expected type {}, got {} ({})", want, got, actual))
        }
        _ => (false, format!("unknown operator `{}`", op)),
    }
}

pub fn eval_assertions(list: &[Assertion], ex: &Exec) -> Vec<AssertResult> {
    let json_body: Option<Value> = serde_json::from_str(&ex.body).ok();
    list.iter()
        .filter(|a| a.enabled)
        .map(|a| {
            let name = if a.name.is_empty() { format!("{} {} {}", a.kind, a.target, a.op) } else { a.name.clone() };
            let mut res = AssertResult { id: a.id.clone(), name, expected: a.expected.clone(), ..Default::default() };
            let op = if a.op.is_empty() { "eq" } else { a.op.as_str() };
            match a.kind.as_str() {
                "status" => {
                    let exp = match &a.expected {
                        Value::String(s) => s.trim().parse::<i64>().map(|n| json!(n)).unwrap_or(a.expected.clone()),
                        other => other.clone(),
                    };
                    res.actual = json!(ex.status);
                    let (ok, m) = cmp_op(op, &res.actual, &exp);
                    res.ok = ok && ex.status != 0;
                    res.message = if res.ok { "status ok".into() } else if ex.status == 0 { format!("no response: {}", ex.error) } else { m };
                }
                "time_lt" => {
                    res.actual = json!(ex.dur_ms.round());
                    let lim = a.expected.as_f64().or_else(|| a.expected.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0);
                    res.ok = ex.dur_ms < lim;
                    res.message = format!("{:.0}ms {} {:.0}ms", ex.dur_ms, if res.ok { "<" } else { ">=" }, lim);
                }
                "header" => {
                    let got = ex.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(&a.target)).map(|(_, v)| json!(v));
                    match (op, got) {
                        ("exists", g) => {
                            res.ok = g.is_some();
                            res.message = if res.ok { "header exists".into() } else { format!("header `{}` missing", a.target) };
                        }
                        ("not_exists", g) => {
                            res.ok = g.is_none();
                            res.message = if res.ok { "header absent".into() } else { format!("header `{}` present", a.target) };
                        }
                        (_, Some(g)) => {
                            res.actual = g.clone();
                            let (ok, m) = cmp_op(op, &g, &a.expected);
                            res.ok = ok;
                            res.message = if ok { "header ok".into() } else { m };
                        }
                        (_, None) => {
                            res.message = format!("header `{}` missing", a.target);
                        }
                    }
                }
                "body_contains" => {
                    let needle = template::value_to_string(&a.expected);
                    res.ok = ex.body.contains(&needle);
                    res.message = if res.ok { "body contains text".into() } else { format!("body does not contain `{}`", needle) };
                }
                "jsonpath" => {
                    let found = json_body.as_ref().and_then(|j| jsonpath::first(j, &a.target));
                    match (op, found) {
                        ("exists", f) => {
                            res.ok = f.is_some();
                            res.message = if res.ok { "path exists".into() } else { format!("path `{}` not found", a.target) };
                            res.actual = f.cloned().unwrap_or(Value::Null);
                        }
                        ("not_exists", f) => {
                            res.ok = f.is_none();
                            res.message = if res.ok { "path absent".into() } else { format!("path `{}` exists", a.target) };
                        }
                        (_, Some(f)) => {
                            res.actual = f.clone();
                            let (ok, m) = cmp_op(op, f, &a.expected);
                            res.ok = ok;
                            res.message = if ok { "ok".into() } else { m };
                        }
                        (_, None) => {
                            res.message = if json_body.is_none() { "response body is not JSON".into() } else { format!("path `{}` not found", a.target) };
                        }
                    }
                }
                other => res.message = format!("unknown assertion kind `{}`", other),
            }
            res
        })
        .collect()
}

pub fn passed(list: &[AssertResult], ex: &Exec) -> bool {
    if ex.status == 0 {
        return false;
    }
    if list.is_empty() {
        return (200..400).contains(&ex.status);
    }
    list.iter().all(|a| a.ok)
}

// ---------------- extraction ----------------

pub fn run_extractors(core: &Core, env_id: &str, list: &[Extractor], ex: &Exec) -> Vec<Value> {
    let mut out = vec![];
    if env_id.is_empty() {
        return out;
    }
    let json_body: Option<Value> = serde_json::from_str(&ex.body).ok();
    for e in list.iter().filter(|e| e.enabled && !e.var.is_empty()) {
        let val: Option<String> = match e.kind.as_str() {
            "header" => ex.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(&e.source)).map(|(_, v)| v.clone()),
            _ => json_body.as_ref().and_then(|j| jsonpath::first(j, &e.source)).map(template::value_to_string),
        };
        match val {
            Some(v) => {
                let r = { let db = core.db.lock(); requests::set_env_var(&db, env_id, &e.var, &v) };
                let masked = redact::is_sensitive_key(&e.var);
                out.push(json!({"var": e.var, "ok": r.is_ok(), "value": if masked { redact::MASK.to_string() } else { v }}));
            }
            None => out.push(json!({"var": e.var, "ok": false, "value": null, "message": format!("`{}` not found in response", e.source)})),
        }
    }
    out
}

pub fn raw_request_text(r: &Rendered, extra_sensitive: &[String]) -> String {
    let red_headers = redact::redact_headers(&r.headers, extra_sensitive);
    let url = redact::redact_url(&r.url, &r.secrets);
    let path = url.split_once("://").and_then(|(_, rest)| rest.find('/').map(|i| rest[i..].to_string())).unwrap_or_else(|| url.clone());
    let host = url.split_once("://").map(|(_, rest)| rest.split('/').next().unwrap_or("")).unwrap_or("");
    let mut s = format!("{} {} HTTP/1.1\nHost: {}\n", r.method, path, host);
    for (k, v) in red_headers {
        s.push_str(&format!("{}: {}\n", k, v));
    }
    let body = redact::redact_body(&r.body_text(), &r.secrets);
    if !body.is_empty() {
        s.push_str(&format!("\n{}", body));
    }
    s
}

pub fn parse_host_path(url: &str) -> (String, String) {
    match url::Url::parse(url) {
        Ok(u) => {
            let host = match (u.host_str(), u.port()) {
                (Some(h), Some(p)) => format!("{}:{}", h, p),
                (Some(h), None) => h.to_string(),
                _ => String::new(),
            };
            (host, u.path().to_string())
        }
        Err(_) => (String::new(), url.to_string()),
    }
}

pub fn is_local_host(host: &str) -> bool {
    let h = host.split(':').next().unwrap_or("").trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    h == "localhost" || h == "127.0.0.1" || h == "::1" || h.ends_with(".localhost")
}

/// Sends one request end to end: render, execute, assert, extract, store a redacted snapshot.
pub struct SendOutcome {
    pub history_id: String,
    pub exec: Exec,
    pub asserts: Vec<AssertResult>,
    pub rendered: Rendered,
    pub extracted: Vec<Value>,
    pub category: &'static str,
    pub env_id: String,
}

pub async fn send_def(core: &Core, def: RequestDef, env_id: Option<&str>, run_kind: &str, batch_id: Option<&str>, replay_of: &str) -> Res<SendOutcome> {
    let prepared = Prepared::new(core, def, env_id);
    let rendered = prepared.render(&Ctx::default())?;
    let unresolved: Vec<String> = template::unresolved(&prepared.def.url, &Ctx { vars: Some(&prepared.env_vars), ..Default::default() });
    if !rendered.url.starts_with("http://") && !rendered.url.starts_with("https://") {
        let hint = if unresolved.is_empty() { String::new() } else { format!(" Unresolved variables: {}.", unresolved.join(", ")) };
        return Err(AppError::bad(format!("URL `{}` is not an absolute http(s) URL.{}", rendered.url, hint)));
    }
    let net = core.net_settings();
    let client = build_client(&net, None)?;
    let ex = execute(&client, &rendered).await;
    let asserts = eval_assertions(&prepared.def.assertions, &ex);
    let assert_failed = asserts.iter().any(|a| !a.ok);
    let category = categorize(ex.status, &ex.error_kind, assert_failed);
    let env_resolved = if prepared.env_vars.is_empty() && env_id.is_none() { String::new() } else { env_id.map(String::from).unwrap_or_else(|| { let db = core.db.lock(); requests::resolve_env(&db, None).id }) };
    let extracted = if ex.status != 0 { run_extractors(core, &env_resolved, &prepared.def.extract, &ex) } else { vec![] };
    let extra = core.sensitive_headers();
    let hn = HistoryNew {
        request_id: prepared.def.id.clone(),
        request_name: prepared.def.name.clone(),
        run_kind: run_kind.to_string(),
        batch_id: batch_id.map(String::from),
        replay_of: replay_of.to_string(),
        method: rendered.method.clone(),
        url: rendered.url.clone(),
        req_headers: rendered.headers.clone(),
        req_body: rendered.body_text(),
        status: ex.status,
        resp_headers: ex.headers.clone(),
        resp_body: ex.body.clone(),
        dur_ms: ex.dur_ms,
        resp_size: ex.size,
        assertions: serde_json::to_value(&asserts)?,
        error: ex.error.clone(),
        error_category: category.to_string(),
        note: String::new(),
        ts_ms: now_ms(),
        secrets: rendered.secrets.clone(),
    };
    let history_id = {
        let db = core.db.lock();
        history::insert(&db, &hn, &extra)?
    };
    Ok(SendOutcome { history_id, exec: ex, asserts, rendered, extracted, category, env_id: env_resolved })
}

pub fn outcome_json(o: &SendOutcome, extra: &[String]) -> Value {
    let (pretty, is_json) = match serde_json::from_str::<Value>(&o.exec.body) {
        Ok(v) => (serde_json::to_string_pretty(&v).unwrap_or_default(), true),
        Err(_) => (o.exec.body.clone(), false),
    };
    json!({
        "history_id": o.history_id,
        "status": o.exec.status,
        "headers": o.exec.headers,
        "body": o.exec.body,
        "body_pretty": pretty,
        "is_json": is_json,
        "size": o.exec.size,
        "dur_ms": (o.exec.dur_ms * 100.0).round() / 100.0,
        "error": o.exec.error,
        "error_kind": o.exec.error_kind,
        "category": o.category,
        "assertions": o.asserts,
        "passed": passed(&o.asserts, &o.exec),
        "extracted": o.extracted,
        "raw_request": raw_request_text(&o.rendered, extra),
        "final_url": redact::redact_url(&o.rendered.url, &o.rendered.secrets),
    })
}

pub async fn dispatch(core: &std::sync::Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "http.send" => {
            let def: RequestDef = if let Some(r) = p.get("request").filter(|v| !v.is_null()) {
                let mut d: RequestDef = serde_json::from_value(r.clone())?;
                // The UI masks stored secrets; restore them from the saved request.
                if !d.id.is_empty() {
                    if let Ok(saved) = { let db = core.db.lock(); requests::load_request(&db, &d.id) } {
                        if d.auth.token == redact::MASK { d.auth.token = saved.auth.token; }
                        if d.auth.value == redact::MASK { d.auth.value = saved.auth.value; }
                        if d.auth.password == redact::MASK { d.auth.password = saved.auth.password; }
                    }
                }
                d
            } else {
                let id = req_s(p, "request_id")?;
                let db = core.db.lock();
                requests::load_request(&db, id)?
            };
            let env_id = s(p, "env_id").filter(|x| !x.is_empty());
            let o = send_def(core, def, env_id, s_or(p, "source", "debug"), None, "").await?;
            Ok(outcome_json(&o, &core.sensitive_headers()))
        }
        "http.runSuite" => run_suite(core, p).await,
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

async fn run_suite(core: &std::sync::Arc<Core>, p: &Value) -> Res<Value> {
    let folder_id = s(p, "folder_id").unwrap_or("").to_string();
    let ids: Vec<String> = arr(p, "request_ids").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    if ids.is_empty() {
        return Err(AppError::bad("no requests selected"));
    }
    let env_id = s(p, "env_id").filter(|x| !x.is_empty()).map(String::from);
    let batch_id = new_id("batch");
    let started = now_ms();
    {
        let db = core.db.lock();
        db.execute(
            "INSERT INTO test_run_batch(id,target_kind,target_id,run_kind,config_json) VALUES(?1,'folder',?2,'suite',?3)",
            rusqlite::params![batch_id, if folder_id.is_empty() { ids[0].clone() } else { folder_id.clone() }, json!({"request_ids": ids, "env_id": env_id}).to_string()],
        )?;
    }
    let mut results = vec![];
    let (mut pass, mut fail) = (0, 0);
    for (i, id) in ids.iter().enumerate() {
        let def = { let db = core.db.lock(); requests::load_request(&db, id)? };
        let name = def.name.clone();
        let expected_status: Option<i64> = def.assertions.iter().find(|a| a.kind == "status" && a.enabled).and_then(|a| a.expected.as_i64().or_else(|| a.expected.as_str().and_then(|s| s.parse().ok())));
        let r = send_def(core, def, env_id.as_deref(), "debug", Some(&batch_id), "").await;
        let item = match r {
            Ok(o) => {
                let ok = passed(&o.asserts, &o.exec);
                if ok { pass += 1 } else { fail += 1 }
                json!({"request_id": id, "name": name, "ok": ok, "status": o.exec.status, "dur_ms": o.exec.dur_ms.round(), "history_id": o.history_id,
                       "assertions": o.asserts, "error": o.exec.error, "expected_status": expected_status, "category": o.category,
                       "raw_request": raw_request_text(&o.rendered, &core.sensitive_headers()), "body": o.exec.body})
            }
            Err(e) => {
                fail += 1;
                json!({"request_id": id, "name": name, "ok": false, "status": 0, "dur_ms": 0, "assertions": [], "error": e.message, "expected_status": expected_status})
            }
        };
        (core.emit)("suite:progress", json!({"batch_id": batch_id, "index": i + 1, "total": ids.len(), "pass": pass, "fail": fail, "item": item}));
        results.push(item);
    }
    let summary = json!({"total": ids.len(), "pass": pass, "fail": fail, "pass_rate": if ids.is_empty() {0.0} else { pass as f64 / ids.len() as f64 }, "dur_ms": now_ms() - started});
    {
        let db = core.db.lock();
        db.execute("UPDATE test_run_batch SET summary_json=?1 WHERE id=?2", rusqlite::params![summary.to_string(), batch_id])?;
    }
    Ok(json!({"batch_id": batch_id, "summary": summary, "results": results}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(status: u16, body: &str) -> Exec {
        Exec { status, body: body.to_string(), dur_ms: 12.0, headers: vec![("Content-Type".into(), "application/json".into())], ..Default::default() }
    }

    fn a(kind: &str, target: &str, op: &str, expected: Value) -> Assertion {
        Assertion { id: "a".into(), kind: kind.into(), target: target.into(), op: op.into(), expected, enabled: true, name: String::new() }
    }

    #[test]
    fn assertions_distinguish_integer_two_from_string_two() {
        let e = ex(200, r#"{"data":{"count":2,"label":"2"}}"#);
        let r = eval_assertions(
            &[
                a("jsonpath", "$.data.count", "eq", json!(2)),
                a("jsonpath", "$.data.count", "eq", json!("2")),
                a("jsonpath", "$.data.label", "eq", json!("2")),
                a("jsonpath", "$.data.label", "type_is", json!("integer")),
                a("jsonpath", "$.data.count", "type_is", json!("integer")),
                a("status", "", "eq", json!(200)),
                a("header", "content-type", "contains", json!("json")),
                a("jsonpath", "$.data.missing", "exists", Value::Null),
                a("time_lt", "", "lt", json!(500)),
            ],
            &e,
        );
        let oks: Vec<bool> = r.iter().map(|x| x.ok).collect();
        assert_eq!(oks, vec![true, false, true, false, true, true, true, false, true]);
        assert!(r[1].message.contains("integer") && r[1].message.contains("string"));
    }

    #[test]
    fn categories_are_mutually_exclusive() {
        assert_eq!(categorize(200, "", false), "ok");
        assert_eq!(categorize(200, "", true), "assert");
        assert_eq!(categorize(400, "", false), "bad_request");
        assert_eq!(categorize(401, "", false), "auth");
        assert_eq!(categorize(403, "", false), "auth");
        assert_eq!(categorize(404, "", false), "client_other");
        assert_eq!(categorize(429, "", false), "rate_limit");
        assert_eq!(categorize(503, "", false), "server_error");
        assert_eq!(categorize(0, "timeout", false), "timeout");
        assert_eq!(categorize(0, "network", false), "timeout");
    }

    #[test]
    fn expected_404_counts_as_pass_when_asserted() {
        let e = ex(404, "{}");
        let r = eval_assertions(&[a("status", "", "eq", json!(404))], &e);
        assert!(passed(&r, &e));
        assert!(!passed(&[], &e));
    }

    #[test]
    fn host_helpers() {
        assert!(is_local_host("127.0.0.1:4321"));
        assert!(is_local_host("localhost"));
        assert!(!is_local_host("api.example.com"));
        assert_eq!(parse_host_path("http://127.0.0.1:4321/api/orders?x=1"), ("127.0.0.1:4321".into(), "/api/orders".into()));
    }
}
