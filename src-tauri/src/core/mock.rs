//! Multi-port Axum Mock engine: rule chains, templates, chaos presets, proxy pass-through,
//! LAN sharing guarded by `X-APIstein-Mock-Key`, and inbound logs.
use super::jsonpath;
use super::model::KV;
use super::redact::{self, MASK, REDACTED};
use super::requests;
use super::secrets;
use super::template::{self, Ctx, ReqView};
use super::util::*;
use super::Core;
use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};
use parking_lot::{Mutex, RwLock};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub const PRESETS: [&str; 6] = ["normal", "slow", "jitter", "once503", "danger35", "timeout"];
const SENSITIVE_RESP_HEADERS: [&str; 5] = ["authorization", "cookie", "set-cookie", "x-api-key", "x-token"];

// ---------------- runtime model ----------------

#[derive(Clone, Debug)]
struct Cond {
    source: String,
    key: String,
    op: String,
    value: String,
}

#[derive(Clone, Debug)]
struct RuleRt {
    name: String,
    logic: String,
    conds: Vec<Cond>,
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    delay_min: u64,
    delay_max: u64,
    fault_rate: f64,
    fault_status: u16,
}

struct RouteRt {
    id: String,
    #[allow(dead_code)]
    name: String,
    method: String,
    segs: Vec<String>,
    enabled: bool,
    preset: RwLock<String>,
    once_fired: AtomicBool,
    rules: Vec<RuleRt>,
}

struct ServiceRt {
    id: String,
    base_path: String,
    lan_key: Option<String>,
    proxy: Option<String>,
    routes: RwLock<Vec<Arc<RouteRt>>>,
    core: Weak<Core>,
    shutdown: CancellationToken,
}

struct Running {
    port: u16,
    #[allow(dead_code)]
    lan: bool,
    rt: Arc<ServiceRt>,
    handle: tokio::task::JoinHandle<()>,
}

pub struct MockManager {
    running: Mutex<HashMap<String, Running>>,
    log_tx: Mutex<Option<tokio::sync::mpsc::UnboundedSender<LogMsg>>>,
}

enum LogMsg {
    Row(Box<LogRow>),
    Flush(tokio::sync::oneshot::Sender<()>),
}

struct LogRow {
    id: String,
    service_id: String,
    route_id: String,
    rule_name: String,
    ip: String,
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: String,
    status: u16,
    resp_body: String,
    dur_ms: f64,
    note: String,
    category: String,
    ts_ms: i64,
}

impl Default for MockManager {
    fn default() -> Self {
        MockManager { running: Mutex::new(HashMap::new()), log_tx: Mutex::new(None) }
    }
}

fn split_segs(path: &str) -> Vec<String> {
    path.split('/').filter(|s| !s.is_empty()).map(String::from).collect()
}

fn is_param_seg(s: &str) -> Option<String> {
    if s.starts_with('{') && s.ends_with('}') && s.len() > 2 {
        return Some(s[1..s.len() - 1].to_string());
    }
    if let Some(n) = s.strip_prefix(':') {
        if !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Some(n.to_string());
        }
    }
    None
}

/// Normalised path used for route conflict detection.
pub fn conflict_key(method: &str, path: &str) -> String {
    super::model::op_key(method, path)
}

fn match_route(route: &RouteRt, method: &str, segs: &[&str]) -> Option<HashMap<String, String>> {
    if route.method != "ANY" && !route.method.eq_ignore_ascii_case(method) {
        return None;
    }
    if route.segs.len() != segs.len() {
        return None;
    }
    let mut params = HashMap::new();
    for (pat, actual) in route.segs.iter().zip(segs.iter()) {
        if let Some(name) = is_param_seg(pat) {
            params.insert(name, actual.to_string());
        } else if pat != actual {
            return None;
        }
    }
    Some(params)
}

// ---------------- loading from SQLite ----------------

fn load_cond(v: &Value) -> Cond {
    let key_or = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let value = match v.get("value") {
        Some(Value::String(s)) => secrets::resolve(s),
        Some(other) if !other.is_null() => other.to_string(),
        _ => String::new(),
    };
    Cond { source: key_or("source"), key: key_or("key"), op: key_or("op"), value }
}

fn load_rules(c: &Connection, route_id: &str) -> Vec<RuleRt> {
    let mut st = match c.prepare("SELECT name,logic,conditions_json,status,headers_json,body,delay_min,delay_max,fault_rate,fault_status FROM mock_rule WHERE route_id=?1 ORDER BY ord, rowid") {
        Ok(s) => s,
        Err(_) => return vec![],
    };
    let rows = st
        .query_map([route_id], |r| {
            let conds: Vec<Value> = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
            let hs: Vec<KV> = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
            Ok(RuleRt {
                name: r.get(0)?,
                logic: r.get(1)?,
                conds: conds.iter().map(load_cond).collect(),
                status: r.get::<_, i64>(3)? as u16,
                headers: hs.into_iter().filter(|h| h.enabled).map(|h| (h.key, secrets::resolve(&h.value))).collect(),
                body: r.get(5)?,
                delay_min: r.get::<_, i64>(6)?.max(0) as u64,
                delay_max: r.get::<_, i64>(7)?.max(0) as u64,
                fault_rate: r.get(8)?,
                fault_status: r.get::<_, i64>(9)? as u16,
            })
        })
        .map(|it| it.filter_map(|x| x.ok()).collect::<Vec<_>>());
    rows.unwrap_or_default()
}

fn load_routes(c: &Connection, service_id: &str) -> Vec<Arc<RouteRt>> {
    let mut st = match c.prepare("SELECT id,name,method,path,enabled,chaos_preset FROM mock_route WHERE service_id=?1 ORDER BY sort, rowid") {
        Ok(s) => s,
        Err(_) => return vec![],
    };
    let rows: Vec<(String, String, String, String, i64, String)> = st
        .query_map([service_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .map(|it| it.filter_map(|x| x.ok()).collect())
        .unwrap_or_default();
    let mut routes: Vec<Arc<RouteRt>> = rows
        .into_iter()
        .map(|(id, name, method, path, enabled, preset)| {
            let rules = load_rules(c, &id);
            Arc::new(RouteRt { id, name, method: method.to_ascii_uppercase(), segs: split_segs(&path), enabled: enabled == 1, preset: RwLock::new(preset), once_fired: AtomicBool::new(false), rules })
        })
        .collect();
    // literal-heavy routes win over parameterised ones
    routes.sort_by_key(|r| std::cmp::Reverse(r.segs.iter().filter(|s| is_param_seg(s).is_none()).count()));
    routes
}

// ---------------- request handling ----------------

fn cond_actual(c: &Cond, req: &ReqView) -> Option<String> {
    match c.source.as_str() {
        "method" => Some(req.method.clone()),
        "path" => {
            if c.key.is_empty() || c.key == "*" {
                Some(req.path.clone())
            } else {
                req.path_params.get(&c.key).cloned()
            }
        }
        "query" => req.query.get(&c.key).cloned(),
        "header" => req.headers.get(&c.key.to_ascii_lowercase()).cloned(),
        "body" => {
            if c.key.is_empty() {
                return Some(req.body_text.clone());
            }
            req.body_json.as_ref().and_then(|j| jsonpath::first(j, &c.key)).filter(|v| !v.is_null()).map(template::value_to_string)
        }
        _ => None,
    }
}

fn eval_cond(c: &Cond, req: &ReqView) -> bool {
    let actual = cond_actual(c, req);
    match c.op.as_str() {
        "exists" => actual.is_some(),
        "not_exists" => actual.is_none(),
        "eq" => actual.map(|a| a == c.value || matches!((a.parse::<f64>(), c.value.parse::<f64>()), (Ok(x), Ok(y)) if x == y)).unwrap_or(false),
        "ne" => actual.map(|a| a != c.value).unwrap_or(true),
        "contains" => actual.map(|a| a.contains(&c.value)).unwrap_or(false),
        "regex" => actual.map(|a| regex::Regex::new(&c.value).map(|re| re.is_match(&a)).unwrap_or(false)).unwrap_or(false),
        op @ ("gt" | "lt" | "gte" | "lte") => match (actual.and_then(|a| a.parse::<f64>().ok()), c.value.parse::<f64>().ok()) {
            (Some(a), Some(b)) => match op {
                "gt" => a > b,
                "lt" => a < b,
                "gte" => a >= b,
                _ => a <= b,
            },
            _ => false,
        },
        _ => false,
    }
}

fn rule_matches(rule: &RuleRt, req: &ReqView) -> bool {
    if rule.conds.is_empty() {
        return true;
    }
    if rule.logic.eq_ignore_ascii_case("OR") {
        rule.conds.iter().any(|c| eval_cond(c, req))
    } else {
        rule.conds.iter().all(|c| eval_cond(c, req))
    }
}

struct Outcome {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    rule_name: String,
    note: String,
    hang: bool,
}

fn json_headers() -> Vec<(String, String)> {
    vec![("Content-Type".into(), "application/json; charset=utf-8".into())]
}

fn err_body(status: u16, msg: &str) -> String {
    json!({"error": msg, "status": status, "mock": "APIstein"}).to_string()
}

/// Applies the route-level chaos preset. Returns an early outcome, or the extra delay to apply.
async fn apply_preset(core: &Option<Arc<Core>>, route: &RouteRt, shutdown: &CancellationToken) -> (Option<Outcome>, String) {
    let preset = route.preset.read().clone();
    match preset.as_str() {
        "once503" => {
            if route.once_fired.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                *route.preset.write() = "normal".into();
                if let Some(c) = core {
                    let db = c.db.lock();
                    let _ = db.execute("UPDATE mock_route SET chaos_preset='normal' WHERE id=?1", [&route.id]);
                    drop(db);
                    (c.emit)("mock:preset", json!({"route_id": route.id, "preset": "normal", "reason": "once503 consumed"}));
                }
                return (
                    Some(Outcome { status: 503, headers: json_headers(), body: err_body(503, "one-shot fault injected"), rule_name: String::new(), note: "preset:once503 hit (503)".into(), hang: false }),
                    preset,
                );
            }
            (None, "normal".into())
        }
        "slow" => {
            tokio::select! { _ = tokio::time::sleep(Duration::from_millis(1500)) => {}, _ = shutdown.cancelled() => {} }
            (None, preset)
        }
        "jitter" => {
            let d = rand_range(50, 300) as u64;
            tokio::time::sleep(Duration::from_millis(d)).await;
            if rand_f64() < 0.30 {
                let st = if rand_range(0, 1) == 0 { 503 } else { 429 };
                return (Some(Outcome { status: st, headers: json_headers(), body: err_body(st, "jitter fault injected"), rule_name: String::new(), note: format!("preset:jitter fault {}", st), hang: false }), preset);
            }
            (None, preset)
        }
        "danger35" => {
            if rand_f64() < 0.35 {
                return (Some(Outcome { status: 503, headers: json_headers(), body: err_body(503, "high-risk fault injected"), rule_name: String::new(), note: "preset:danger35 fault 503".into(), hang: false }), preset);
            }
            (None, preset)
        }
        "timeout" => (Some(Outcome { status: 0, headers: vec![], body: String::new(), rule_name: String::new(), note: "preset:timeout (hang)".into(), hang: true }), preset),
        _ => (None, preset),
    }
}

async fn decide(rt: &ServiceRt, route: &RouteRt, req: &ReqView) -> Outcome {
    let core = rt.core.upgrade();
    let (early, _) = apply_preset(&core, route, &rt.shutdown).await;
    if let Some(o) = early {
        return o;
    }
    for rule in &route.rules {
        if !rule_matches(rule, req) {
            continue;
        }
        if rule.delay_max > 0 {
            let d = rand_range(rule.delay_min as i64, rule.delay_max.max(rule.delay_min) as i64) as u64;
            tokio::select! { _ = tokio::time::sleep(Duration::from_millis(d)) => {}, _ = rt.shutdown.cancelled() => {} }
        }
        if rule.fault_rate > 0.0 && rand_f64() < rule.fault_rate {
            let st = if rule.fault_status == 0 { 503 } else { rule.fault_status };
            return Outcome { status: st, headers: json_headers(), body: err_body(st, "rule fault injected"), rule_name: rule.name.trim_start_matches("gen:").to_string(), note: format!("rule `{}` fault {}", rule.name, st), hang: false };
        }
        let ctx = Ctx { req: Some(req), ..Default::default() };
        let body = template::render(&rule.body, &ctx);
        let mut headers: Vec<(String, String)> = rule.headers.iter().map(|(k, v)| (k.clone(), template::render(v, &ctx))).collect();
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            let t = body.trim_start();
            let ct = if t.starts_with('{') || t.starts_with('[') || t.is_empty() { "application/json; charset=utf-8" } else if t.starts_with('<') { "application/xml; charset=utf-8" } else { "text/plain; charset=utf-8" };
            headers.push(("Content-Type".into(), ct.into()));
        }
        return Outcome { status: rule.status, headers, body, rule_name: rule.name.trim_start_matches("gen:").to_string(), note: String::new(), hang: false };
    }
    Outcome { status: 404, headers: json_headers(), body: err_body(404, "no mock rule matched this request"), rule_name: String::new(), note: "route matched but no rule matched".into(), hang: false }
}

fn parse_query(q: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(q.as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

async fn handle(State(rt): State<Arc<ServiceRt>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, req: Request<Body>) -> Response<Body> {
    let started = Instant::now();
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 16 * 1024 * 1024).await.unwrap_or_default();
    let body_text = String::from_utf8_lossy(&bytes).to_string();
    let method = parts.method.as_str().to_ascii_uppercase();
    let full_path = parts.uri.path().to_string();
    let query = parts.uri.query().map(|q| format!("?{}", q)).unwrap_or_default();
    let mut headers_map: HashMap<String, String> = HashMap::new();
    let mut headers_vec: Vec<(String, String)> = vec![];
    for (k, v) in parts.headers.iter() {
        let val = v.to_str().unwrap_or("").to_string();
        headers_map.insert(k.as_str().to_ascii_lowercase(), val.clone());
        headers_vec.push((k.as_str().to_string(), val));
    }
    let mut log = LogRow {
        id: new_id("mlog"),
        service_id: rt.id.clone(),
        route_id: String::new(),
        rule_name: String::new(),
        ip: addr.ip().to_string(),
        method: method.clone(),
        path: full_path.clone(),
        query: query.clone(),
        headers: headers_vec,
        body: body_text.clone(),
        status: 0,
        resp_body: String::new(),
        dur_ms: 0.0,
        note: String::new(),
        category: String::new(),
        ts_ms: now_ms(),
    };
    // LAN guard
    if let Some(key) = &rt.lan_key {
        let ok = headers_map.get("x-apistein-mock-key").map(|k| k == key).unwrap_or(false);
        if !ok {
            let body = err_body(401, "missing or invalid X-APIstein-Mock-Key");
            log.note = "LAN key rejected".into();
            return finish(&rt, log, Outcome { status: 401, headers: json_headers(), body, rule_name: String::new(), note: String::new(), hang: false }, started);
        }
    }
    // base path
    let rel_path = if rt.base_path.is_empty() || rt.base_path == "/" {
        Some(full_path.clone())
    } else {
        let bp = rt.base_path.trim_end_matches('/');
        full_path.strip_prefix(bp).filter(|r| r.is_empty() || r.starts_with('/')).map(|r| if r.is_empty() { "/".to_string() } else { r.to_string() })
    };
    let Some(rel_path) = rel_path else {
        log.note = "outside base_path".into();
        return finish(&rt, log, Outcome { status: 404, headers: json_headers(), body: err_body(404, "path is outside the Mock base_path"), rule_name: String::new(), note: String::new(), hang: false }, started);
    };
    let segs_owned = split_segs(&rel_path);
    let segs: Vec<&str> = segs_owned.iter().map(|s| s.as_str()).collect();
    let mut found: Option<(Arc<RouteRt>, HashMap<String, String>)> = None;
    {
        let routes = rt.routes.read();
        for r in routes.iter() {
            if !r.enabled {
                continue;
            }
            if let Some(p) = match_route(r, &method, &segs) {
                found = Some((r.clone(), p));
                break;
            }
        }
    }
    let rv = ReqView {
        method: method.clone(),
        path: rel_path.clone(),
        url: format!("{}{}", full_path, query),
        query: parse_query(parts.uri.query().unwrap_or("")),
        headers: headers_map.clone(),
        path_params: found.as_ref().map(|f| f.1.clone()).unwrap_or_default(),
        body_json: serde_json::from_str(&body_text).ok(),
        body_text: body_text.clone(),
    };
    match found {
        Some((route, _)) => {
            log.route_id = route.id.clone();
            let out = decide(&rt, &route, &rv).await;
            finish(&rt, log, out, started)
        }
        None => {
            if let Some(up) = &rt.proxy {
                let out = proxy(&rt, up, &method, &rel_path, &query, &headers_map, &bytes).await;
                return finish(&rt, log, out, started);
            }
            log.note = "no route matched".into();
            finish(&rt, log, Outcome { status: 404, headers: json_headers(), body: err_body(404, "no mock route matched"), rule_name: String::new(), note: String::new(), hang: false }, started)
        }
    }
}

async fn proxy(rt: &ServiceRt, upstream: &str, method: &str, path: &str, query: &str, headers: &HashMap<String, String>, body: &[u8]) -> Outcome {
    let core = rt.core.upgrade();
    let net = core.as_ref().map(|c| c.net_settings());
    let client = match net.as_ref().map(|n| super::http::build_client(n, Some(15_000))) {
        Some(Ok(c)) => c,
        _ => reqwest::Client::new(),
    };
    let url = format!("{}{}{}", upstream.trim_end_matches('/'), path, query);
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut rb = client.request(m, &url);
    for (k, v) in headers {
        if ["host", "content-length", "connection", "x-apistein-mock-key", "transfer-encoding"].contains(&k.as_str()) {
            continue;
        }
        rb = rb.header(k.as_str(), v.as_str());
    }
    if !body.is_empty() {
        rb = rb.body(body.to_vec());
    }
    match rb.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let hs: Vec<(String, String)> = resp.headers().iter().filter(|(k, _)| !["transfer-encoding", "connection", "content-length"].contains(&k.as_str())).map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
            let text = resp.text().await.unwrap_or_default();
            Outcome { status, headers: hs, body: text, rule_name: "proxy".into(), note: format!("proxied to {}", upstream), hang: false }
        }
        Err(e) => Outcome { status: 502, headers: json_headers(), body: err_body(502, &format!("upstream error: {}", e)), rule_name: "proxy".into(), note: "proxy failed".into(), hang: false },
    }
}

fn finish(rt: &ServiceRt, mut log: LogRow, out: Outcome, started: Instant) -> Response<Body> {
    if out.hang {
        // Hold the connection until shutdown; the client sees a timeout.
        log.status = 0;
        log.note = out.note.clone();
        log.dur_ms = 0.0;
        log.category = "timeout".into();
        enqueue_log(rt, log);
        let token = rt.shutdown.clone();
        let stream = futures::stream::once(async move {
            tokio::select! { _ = tokio::time::sleep(Duration::from_secs(120)) => {}, _ = token.cancelled() => {} }
            Ok::<_, std::io::Error>(axum::body::Bytes::new())
        });
        return Response::builder().status(200).body(Body::from_stream(stream)).unwrap();
    }
    log.status = out.status;
    log.resp_body = out.body.clone();
    log.rule_name = out.rule_name.clone();
    if !out.note.is_empty() {
        log.note = out.note.clone();
    }
    log.dur_ms = started.elapsed().as_secs_f64() * 1000.0;
    log.category = super::http::categorize(out.status, "", false).to_string();
    enqueue_log(rt, log);
    let mut b = Response::builder().status(StatusCode::from_u16(out.status).unwrap_or(StatusCode::OK));
    for (k, v) in &out.headers {
        if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            b = b.header(name, val);
        }
    }
    b.body(Body::from(out.body)).unwrap_or_else(|_| Response::new(Body::empty()))
}

fn enqueue_log(rt: &ServiceRt, mut row: LogRow) {
    if let Some(core) = rt.core.upgrade() {
        let extra = core.sensitive_headers();
        row.headers = redact::redact_headers(&row.headers, &extra);
        row.body = truncate_chars(&redact::redact_body(&row.body, &[]), 64 * 1024);
        row.resp_body = truncate_chars(&row.resp_body, 64 * 1024);
        (core.emit)(
            "mock:log",
            json!({"id": row.id, "service_id": row.service_id, "route_id": row.route_id, "rule_name": row.rule_name, "ip": row.ip, "method": row.method,
                   "path": row.path, "query": row.query, "status": row.status, "dur_ms": row.dur_ms, "note": row.note, "ts_ms": row.ts_ms,
                   "error_category": row.category, "summary": truncate_chars(&row.body, 120)}),
        );
        core.mocks.send_log(LogMsg::Row(Box::new(row)));
    }
}

impl MockManager {
    fn send_log(&self, m: LogMsg) {
        if let Some(tx) = self.log_tx.lock().as_ref() {
            let _ = tx.send(m);
        }
    }

    /// Starts the background log writer (once). Must be called inside a Tokio runtime.
    pub fn start_log_writer(&self, core: Weak<Core>) {
        let mut guard = self.log_tx.lock();
        if guard.is_some() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<LogMsg>();
        *guard = Some(tx);
        tokio::spawn(async move {
            let mut buf: Vec<Box<LogRow>> = vec![];
            let mut acks: Vec<tokio::sync::oneshot::Sender<()>> = vec![];
            loop {
                let msg = tokio::time::timeout(Duration::from_millis(150), rx.recv()).await;
                let mut closed = false;
                match msg {
                    Ok(Some(LogMsg::Row(r))) => buf.push(r),
                    Ok(Some(LogMsg::Flush(a))) => acks.push(a),
                    Ok(None) => closed = true,
                    Err(_) => {}
                }
                while let Ok(m) = rx.try_recv() {
                    match m {
                        LogMsg::Row(r) => buf.push(r),
                        LogMsg::Flush(a) => acks.push(a),
                    }
                    if buf.len() > 2000 {
                        break;
                    }
                }
                if !buf.is_empty() || !acks.is_empty() {
                    if let Some(core) = core.upgrade() {
                        if !buf.is_empty() {
                            let rows = std::mem::take(&mut buf);
                            let c2 = core.clone();
                            let _ = tokio::task::spawn_blocking(move || write_logs(&c2, rows)).await;
                        }
                    }
                    for a in acks.drain(..) {
                        let _ = a.send(());
                    }
                }
                if closed {
                    break;
                }
            }
        });
    }

    pub async fn flush(&self) {
        let tx = self.log_tx.lock().clone();
        if let Some(tx) = tx {
            let (a, b) = tokio::sync::oneshot::channel();
            if tx.send(LogMsg::Flush(a)).is_ok() {
                let _ = tokio::time::timeout(Duration::from_secs(3), b).await;
            }
        }
    }

    pub fn is_running(&self, id: &str) -> Option<u16> {
        self.running.lock().get(id).map(|r| r.port)
    }

    pub async fn stop_all(&self) {
        let ids: Vec<String> = self.running.lock().keys().cloned().collect();
        for id in ids {
            self.stop(&id).await;
        }
    }

    async fn stop(&self, id: &str) -> bool {
        let r = self.running.lock().remove(id);
        if let Some(r) = r {
            r.rt.shutdown.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(3), r.handle).await;
            true
        } else {
            false
        }
    }
}

fn write_logs(core: &Core, rows: Vec<Box<LogRow>>) {
    let mut db = core.db.lock();
    let Ok(tx) = db.transaction() else { return };
    for r in rows {
        let _ = tx.execute(
            "INSERT OR IGNORE INTO mock_log(id,service_id,route_id,rule_name,ip,method,path,query,req_headers_json,req_body,status,resp_body,dur_ms,note,error_category,ts_ms,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![r.id, r.service_id, r.route_id, r.rule_name, r.ip, r.method, r.path, r.query, serde_json::to_string(&r.headers).unwrap_or("[]".into()), r.body, r.status as i64, r.resp_body, r.dur_ms, r.note, r.category, r.ts_ms, iso_from_ms(r.ts_ms)],
        );
    }
    let _ = tx.commit();
}

// ---------------- service lifecycle ----------------

pub fn service_row(c: &Connection, id: &str) -> Res<(String, i64, String, bool, String, bool, String)> {
    c.query_row("SELECT name,port,base_path,lan_share,lan_key,proxy_enabled,proxy_upstream FROM mock_service WHERE id=?1", [id], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? == 1, r.get(4)?, r.get::<_, i64>(5)? == 1, r.get(6)?))
    })
    .optional()?
    .ok_or_else(|| AppError::not_found("mock service not found"))
}

pub async fn start(core: &Arc<Core>, id: &str) -> Res<Value> {
    if core.mocks.is_running(id).is_some() {
        return Ok(json!({"running": true, "port": core.mocks.is_running(id)}));
    }
    core.mocks.start_log_writer(Arc::downgrade(core));
    let (name, port, base_path, lan, lan_key_ref, proxy_on, proxy_up) = { let db = core.db.lock(); service_row(&db, id)? };
    let lan_key = if lan { let k = secrets::resolve(&lan_key_ref); if k.is_empty() { None } else { Some(k) } } else { None };
    if lan && lan_key.is_none() {
        return Err(AppError::bad("LAN sharing is enabled but no Mock key could be loaded from the credential store"));
    }
    let routes = { let db = core.db.lock(); load_routes(&db, id) };
    let ip = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let listener = tokio::net::TcpListener::bind((ip, port as u16)).await.map_err(|e| AppError::new("port_in_use", format!("cannot listen on {}:{} ({}). Pick another port.", ip, port, e)))?;
    let actual = listener.local_addr().map(|a| a.port()).unwrap_or(port as u16);
    let token = CancellationToken::new();
    let rt = Arc::new(ServiceRt {
        id: id.to_string(),
        base_path: base_path.clone(),
        lan_key,
        proxy: if proxy_on && !proxy_up.trim().is_empty() { Some(proxy_up.trim().to_string()) } else { None },
        routes: RwLock::new(routes),
        core: Arc::downgrade(core),
        shutdown: token.clone(),
    });
    let app = axum::Router::new().fallback(handle).with_state(rt.clone());
    let t2 = token.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async move { t2.cancelled().await }).await;
    });
    if port == 0 {
        let db = core.db.lock();
        db.execute("UPDATE mock_service SET port=?1 WHERE id=?2", params![actual as i64, id])?;
    }
    core.mocks.running.lock().insert(id.to_string(), Running { port: actual, lan, rt, handle });
    (core.emit)("mock:status", json!({"service_id": id, "running": true, "port": actual}));
    Ok(json!({"running": true, "port": actual, "name": name, "lan": lan}))
}

pub async fn stop(core: &Arc<Core>, id: &str) -> Res<Value> {
    let was = core.mocks.stop(id).await;
    (core.emit)("mock:status", json!({"service_id": id, "running": false}));
    Ok(json!({"running": false, "was_running": was}))
}

/// Re-reads routes/rules of a running service so edits take effect immediately.
pub fn reload(core: &Core, service_id: &str) {
    let rt = core.mocks.running.lock().get(service_id).map(|r| r.rt.clone());
    if let Some(rt) = rt {
        let db = core.db.lock();
        let fresh = load_routes(&db, service_id);
        // carry over once-fired flags for routes that still exist
        let old = rt.routes.read().clone();
        for r in &fresh {
            if let Some(o) = old.iter().find(|o| o.id == r.id) {
                r.once_fired.store(o.once_fired.load(Ordering::SeqCst), Ordering::SeqCst);
            }
        }
        *rt.routes.write() = fresh;
    }
}

pub fn service_of_route(c: &Connection, route_id: &str) -> Option<String> {
    c.query_row("SELECT service_id FROM mock_route WHERE id=?1", [route_id], |r| r.get(0)).ok()
}

// ---------------- CRUD & actions ----------------

fn is_sensitive_resp_header(n: &str) -> bool {
    SENSITIVE_RESP_HEADERS.contains(&n.to_ascii_lowercase().as_str())
}

fn rule_json(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let conds: Value = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or(json!([]));
    let mut conds = conds;
    if let Some(a) = conds.as_array_mut() {
        for c in a {
            if c["value"].as_str().map(secrets::is_ref).unwrap_or(false) {
                c["value"] = json!(MASK);
                c["secret"] = json!(true);
            }
        }
    }
    let mut headers: Value = serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(json!([]));
    if let Some(a) = headers.as_array_mut() {
        for h in a {
            if h["value"].as_str().map(secrets::is_ref).unwrap_or(false) {
                h["value"] = json!(MASK);
            }
        }
    }
    Ok(json!({"id": r.get::<_, String>(0)?, "route_id": r.get::<_, String>(1)?, "ord": r.get::<_, i64>(2)?, "name": r.get::<_, String>(3)?,
        "conditions": conds, "logic": r.get::<_, String>(5)?, "headers": headers, "status": r.get::<_, i64>(7)?, "body": r.get::<_, String>(8)?,
        "delay_min": r.get::<_, i64>(9)?, "delay_max": r.get::<_, i64>(10)?, "fault_rate": r.get::<_, f64>(11)?, "fault_status": r.get::<_, i64>(12)?}))
}

pub fn list_services(core: &Core) -> Res<Value> {
    let db = core.db.lock();
    let mut out = vec![];
    let mut st = db.prepare("SELECT id,name,port,base_path,lan_share,lan_key,proxy_enabled,proxy_upstream FROM mock_service ORDER BY rowid")?;
    let svcs: Vec<(String, String, i64, String, i64, String, i64, String)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?.collect::<Result<_, _>>()?;
    for (id, name, port, base_path, lan, lan_key, proxy_on, proxy_up) in svcs {
        let running = core.mocks.is_running(&id);
        let mut rs = db.prepare("SELECT id,name,description,source_ref,method,path,enabled,chaos_preset FROM mock_route WHERE service_id=?1 ORDER BY sort, rowid")?;
        let routes: Vec<Value> = rs
            .query_map([&id], |r| {
                Ok(json!({"id": r.get::<_, String>(0)?, "service_id": id, "name": r.get::<_, String>(1)?, "description": r.get::<_, String>(2)?, "source_ref": r.get::<_, String>(3)?,
                    "method": r.get::<_, String>(4)?, "path": r.get::<_, String>(5)?, "enabled": r.get::<_, i64>(6)? == 1, "chaos_preset": r.get::<_, String>(7)?}))
            })?
            .collect::<Result<_, _>>()?;
        let mut routes_full = vec![];
        for mut route in routes {
            let rid = route["id"].as_str().unwrap_or("").to_string();
            let mut rst = db.prepare("SELECT id,route_id,ord,name,conditions_json,logic,headers_json,status,body,delay_min,delay_max,fault_rate,fault_status FROM mock_rule WHERE route_id=?1 ORDER BY ord, rowid")?;
            let rules: Vec<Value> = rst.query_map([&rid], rule_json)?.collect::<Result<_, _>>()?;
            route["rules"] = json!(rules);
            routes_full.push(route);
        }
        out.push(json!({"id": id, "name": name, "port": port, "base_path": base_path, "lan_share": lan == 1, "has_lan_key": !lan_key.is_empty(),
            "proxy_enabled": proxy_on == 1, "proxy_upstream": proxy_up, "running": running.is_some(), "active_port": running, "routes": routes_full}));
    }
    Ok(json!({"services": out}))
}

fn save_service(core: &Core, s_: &Value) -> Res<Value> {
    let default_port = core.setting_i64("net.mock_start_port");
    let db = core.db.lock();
    let id = s(s_, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("msv"));
    let name = s(s_, "name").unwrap_or("Mock service").to_string();
    let max_port: Option<i64> = db.query_row("SELECT MAX(port) FROM mock_service", [], |r| r.get(0)).ok().flatten();
    let port = i(s_, "port").unwrap_or_else(|| max_port.map(|m| m + 1).unwrap_or(default_port));
    if !(0..=65535).contains(&port) {
        return Err(AppError::bad("port out of range"));
    }
    let clash: i64 = db.query_row("SELECT count(*) FROM mock_service WHERE port=?1 AND id<>?2 AND ?1<>0", params![port, id], |r| r.get(0))?;
    if clash > 0 {
        return Err(AppError::bad(format!("port {} is already used by another Mock service", port)));
    }
    let mut base = s(s_, "base_path").unwrap_or("").trim().to_string();
    if !base.is_empty() && !base.starts_with('/') {
        base = format!("/{}", base);
    }
    let lan = b(s_, "lan_share").unwrap_or(false);
    let existing_key: String = db.query_row("SELECT lan_key FROM mock_service WHERE id=?1", [&id], |r| r.get(0)).unwrap_or_default();
    let mut key_ref = existing_key;
    if lan && key_ref.is_empty() {
        let key = format!("mk-{}", uuid::Uuid::new_v4().simple());
        key_ref = secrets::store_if_literal(&format!("mock/{}/lan_key", id), &key)?;
    }
    if !lan && !key_ref.is_empty() {
        secrets::delete(&format!("mock/{}/lan_key", id));
        key_ref = String::new();
    }
    db.execute(
        "INSERT INTO mock_service(id,name,port,base_path,lan_share,lan_key,proxy_enabled,proxy_upstream) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,port=excluded.port,base_path=excluded.base_path,lan_share=excluded.lan_share,lan_key=excluded.lan_key,proxy_enabled=excluded.proxy_enabled,proxy_upstream=excluded.proxy_upstream",
        params![id, name, port, base, lan as i64, key_ref, b(s_, "proxy_enabled").unwrap_or(false) as i64, s(s_, "proxy_upstream").unwrap_or("")],
    )?;
    Ok(json!({"id": id}))
}

fn norm_conds(core_id: &str, rule_id: &str, old: &Value, conds: &Value) -> Res<Value> {
    let mut out = vec![];
    for (idx, c) in conds.as_array().cloned().unwrap_or_default().into_iter().enumerate() {
        let mut c = c;
        let src = c["source"].as_str().unwrap_or("").to_string();
        let key = c["key"].as_str().unwrap_or("").to_string();
        let sensitive = src == "header" && redact::is_sensitive_header(&key, &[]);
        if sensitive {
            let val = c["value"].as_str().unwrap_or("").to_string();
            if val == MASK {
                let prev = old.as_array().and_then(|a| a.get(idx)).and_then(|x| x["value"].as_str()).unwrap_or("").to_string();
                c["value"] = json!(prev);
            } else if !val.is_empty() && !secrets::is_ref(&val) {
                c["value"] = json!(secrets::store_if_literal(&format!("mock/{}/{}/cond{}", core_id, rule_id, idx), &val)?);
            }
        }
        if let Some(o) = c.as_object_mut() {
            o.remove("secret");
        }
        out.push(c);
    }
    Ok(Value::Array(out))
}

fn norm_headers(route_id: &str, rule_id: &str, old: &Value, headers: &Value) -> Res<Value> {
    let mut out = vec![];
    for h in headers.as_array().cloned().unwrap_or_default() {
        let mut h = h;
        let key = h["key"].as_str().unwrap_or("").to_string();
        if key.is_empty() {
            continue;
        }
        if is_sensitive_resp_header(&key) {
            let val = h["value"].as_str().unwrap_or("").to_string();
            if val == MASK {
                let prev = old.as_array().and_then(|a| a.iter().find(|x| x["key"].as_str().map(|k| k.eq_ignore_ascii_case(&key)).unwrap_or(false))).and_then(|x| x["value"].as_str()).unwrap_or("").to_string();
                h["value"] = json!(prev);
            } else if !val.is_empty() && !secrets::is_ref(&val) && !val.contains("{{") {
                h["value"] = json!(secrets::store_if_literal(&format!("mock/{}/{}/hdr/{}", route_id, rule_id, key.to_ascii_lowercase()), &val)?);
            }
        }
        out.push(h);
    }
    Ok(Value::Array(out))
}

fn save_rule(db: &Connection, route_id: &str, r: &Value) -> Res<Value> {
    let id = s(r, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("rule"));
    let (old_c, old_h): (Value, Value) = db
        .query_row("SELECT conditions_json,headers_json FROM mock_rule WHERE id=?1", [&id], |x| Ok((serde_json::from_str(&x.get::<_, String>(0)?).unwrap_or(json!([])), serde_json::from_str(&x.get::<_, String>(1)?).unwrap_or(json!([])))))
        .unwrap_or((json!([]), json!([])));
    let conds = norm_conds(route_id, &id, &old_c, r.get("conditions").unwrap_or(&json!([])))?;
    let headers = norm_headers(route_id, &id, &old_h, r.get("headers").unwrap_or(&json!([])))?;
    let ord: i64 = match i(r, "ord") {
        Some(o) => o,
        None => db.query_row("SELECT COALESCE(MAX(ord),0)+1 FROM mock_rule WHERE route_id=?1", [route_id], |x| x.get(0))?,
    };
    let status = i(r, "status").unwrap_or(200);
    if !(100..=599).contains(&status) {
        return Err(AppError::bad("status must be 100..599"));
    }
    db.execute(
        "INSERT INTO mock_rule(id,route_id,ord,name,logic,conditions_json,status,headers_json,body,delay_min,delay_max,fault_rate,fault_status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT(id) DO UPDATE SET ord=excluded.ord,name=excluded.name,logic=excluded.logic,conditions_json=excluded.conditions_json,status=excluded.status,headers_json=excluded.headers_json,body=excluded.body,delay_min=excluded.delay_min,delay_max=excluded.delay_max,fault_rate=excluded.fault_rate,fault_status=excluded.fault_status",
        params![id, route_id, ord, s(r, "name").unwrap_or(""), if s(r, "logic") == Some("OR") { "OR" } else { "AND" }, conds.to_string(), status, headers.to_string(), s(r, "body").unwrap_or(""),
            i(r, "delay_min").unwrap_or(0).max(0), i(r, "delay_max").unwrap_or(0).max(0), r.get("fault_rate").and_then(|x| x.as_f64()).unwrap_or(0.0).clamp(0.0, 1.0), i(r, "fault_status").unwrap_or(503)],
    )?;
    Ok(json!({"id": id}))
}

/// Inserts or updates a route, rejecting same-method same-path conflicts inside one service.
pub fn save_route(db: &Connection, service_id: &str, r: &Value) -> Res<Value> {
    let id = s(r, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("mrt"));
    let method = s_or(r, "method", "GET").to_ascii_uppercase();
    let mut path = s_or(r, "path", "/").trim().to_string();
    if !path.starts_with('/') {
        path = format!("/{}", path);
    }
    let key = conflict_key(&method, &path);
    let mut st = db.prepare("SELECT id,method,path FROM mock_route WHERE service_id=?1 AND id<>?2")?;
    let others: Vec<(String, String, String)> = st.query_map(params![service_id, id], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?.collect::<Result<_, _>>()?;
    for (oid, om, op) in others {
        if conflict_key(&om, &op) == key {
            return Err(AppError::new("route_conflict", format!("route {} {} already exists in this service ({})", method, path, oid)));
        }
    }
    let preset = s_or(r, "chaos_preset", "normal");
    if !PRESETS.contains(&preset) {
        return Err(AppError::bad(format!("unknown preset `{}`", preset)));
    }
    let sort: i64 = db.query_row("SELECT COALESCE(MAX(sort),0)+1 FROM mock_route", [], |x| x.get(0))?;
    db.execute(
        "INSERT INTO mock_route(id,service_id,method,path,enabled,sort,name,description,source_ref,chaos_preset) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
         ON CONFLICT(id) DO UPDATE SET method=excluded.method,path=excluded.path,enabled=excluded.enabled,name=excluded.name,description=excluded.description,source_ref=excluded.source_ref,chaos_preset=excluded.chaos_preset",
        params![id, service_id, method, path, b(r, "enabled").unwrap_or(true) as i64, sort, s_or(r, "name", ""), s_or(r, "description", ""), s_or(r, "source_ref", ""), preset],
    )?;
    Ok(json!({"id": id}))
}

fn logs(core: &Core, p: &Value) -> Res<Value> {
    let db = core.db.lock();
    let limit = i(p, "limit").unwrap_or(200).clamp(1, 2000);
    let mut wh = vec!["1=1".to_string()];
    let mut args: Vec<rusqlite::types::Value> = vec![];
    if let Some(sid) = s(p, "service_id").filter(|x| !x.is_empty()) {
        wh.push("service_id=?".into());
        args.push(sid.to_string().into());
    }
    if let Some(rid) = s(p, "route_id").filter(|x| !x.is_empty()) {
        wh.push("route_id=?".into());
        args.push(rid.to_string().into());
    }
    let sql = format!("SELECT id,service_id,route_id,rule_name,ip,method,path,query,status,dur_ms,note,error_category,ts_ms,req_body FROM mock_log WHERE {} ORDER BY ts_ms DESC, rowid DESC LIMIT {}", wh.join(" AND "), limit);
    let mut st = db.prepare(&sql)?;
    let rows: Vec<Value> = st
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(json!({"id": r.get::<_, String>(0)?, "service_id": r.get::<_, String>(1)?, "route_id": r.get::<_, String>(2)?, "rule_name": r.get::<_, String>(3)?, "ip": r.get::<_, String>(4)?,
                "method": r.get::<_, String>(5)?, "path": r.get::<_, String>(6)?, "query": r.get::<_, String>(7)?, "status": r.get::<_, i64>(8)?, "dur_ms": r.get::<_, f64>(9)?,
                "note": r.get::<_, String>(10)?, "error_category": r.get::<_, String>(11)?, "ts_ms": r.get::<_, i64>(12)?, "summary": truncate_chars(&r.get::<_, String>(13)?, 120)}))
        })?
        .collect::<Result<_, _>>()?;
    Ok(json!({"logs": rows}))
}

fn route_from_history(core: &Core, p: &Value) -> Res<Value> {
    let db = core.db.lock();
    let hid = req_s(p, "history_id")?;
    let h = super::history::get_full(&db, hid)?;
    let service_id = match s(p, "service_id").filter(|x| !x.is_empty()) {
        Some(x) => x.to_string(),
        None => db.query_row("SELECT id FROM mock_service ORDER BY rowid LIMIT 1", [], |r| r.get(0)).map_err(|_| AppError::bad("create a Mock service first"))?,
    };
    let method = h["method"].as_str().unwrap_or("GET").to_string();
    let mut path = h["path"].as_str().unwrap_or("/").to_string();
    let (_n, _p, base, ..) = service_row(&db, &service_id)?;
    if !base.is_empty() {
        if let Some(rest) = path.strip_prefix(base.trim_end_matches('/')) {
            path = rest.to_string();
        }
    }
    let name = h["request_name"].as_str().filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| format!("{} {}", method, path));
    let route_id = match save_route(&db, &service_id, &json!({"method": method, "path": path, "name": name, "description": format!("Created from history {}", hid), "source_ref": format!("history:{}", hid)})) {
        Ok(v) => v["id"].as_str().unwrap_or("").to_string(),
        Err(e) if e.code == "route_conflict" => {
            let existing: String = db.query_row("SELECT id FROM mock_route WHERE service_id=?1 AND method=?2 AND path=?3", params![service_id, method, path], |r| r.get(0)).map_err(|_| e.clone())?;
            existing
        }
        Err(e) => return Err(e),
    };
    let headers: Vec<KV> = serde_json::from_value::<Vec<(String, String)>>(h["resp_headers"].clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| !["content-length", "date", "server", "connection", "transfer-encoding"].contains(&k.to_ascii_lowercase().as_str()) && !is_sensitive_resp_header(k))
        .map(|(k, v)| KV::new(&k, &v))
        .collect();
    let body = h["resp_body"].as_str().unwrap_or("").to_string();
    if body.contains(REDACTED) {
        // keep the placeholder visible so the user knows to fill in real data
    }
    let rule = save_rule(&db, &route_id, &json!({"name": "From history", "status": h["status"].as_i64().unwrap_or(200).max(100), "headers": headers, "body": body}))?;
    drop(db);
    reload(core, &service_id);
    Ok(json!({"route_id": route_id, "rule_id": rule["id"], "service_id": service_id}))
}

fn rule_from_log(core: &Core, p: &Value) -> Res<Value> {
    let db = core.db.lock();
    let lid = req_s(p, "log_id")?;
    let (route_id, method, query, req_body, status, resp_body, ip): (String, String, String, String, i64, String, String) = db
        .query_row("SELECT route_id,method,query,req_body,status,resp_body,ip FROM mock_log WHERE id=?1", [lid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
        .map_err(|_| AppError::not_found("log not found"))?;
    if route_id.is_empty() {
        return Err(AppError::bad("this log did not hit a route; add a route first"));
    }
    let mut conds = vec![];
    for (k, v) in parse_query(query.trim_start_matches('?')) {
        conds.push(json!({"source": "query", "key": k, "op": "eq", "value": v}));
    }
    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&req_body) {
        for (k, v) in m.iter().filter(|(_, v)| v.is_string() || v.is_number() || v.is_boolean()) {
            if redact::is_sensitive_key(k) || v.as_str() == Some(REDACTED) {
                continue;
            }
            conds.push(json!({"source": "body", "key": format!("$.{}", k), "op": "eq", "value": template::value_to_string(v)}));
        }
    }
    let ord_first: i64 = db.query_row("SELECT COALESCE(MIN(ord),1)-1 FROM mock_rule WHERE route_id=?1", [&route_id], |r| r.get(0))?;
    let rule = save_rule(&db, &route_id, &json!({"name": format!("Derived from {} {}", method, ip), "ord": ord_first, "logic": "AND", "conditions": conds, "status": status.max(100), "body": resp_body}))?;
    let sid = service_of_route(&db, &route_id).unwrap_or_default();
    drop(db);
    reload(core, &sid);
    Ok(json!({"rule_id": rule["id"], "route_id": route_id, "conditions": conds.len()}))
}

pub async fn dispatch(core: &Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "mock.listServices" => list_services(core),
        "mock.saveService" => {
            let r = save_service(core, p.get("service").unwrap_or(p))?;
            let id = r["id"].as_str().unwrap_or("").to_string();
            // keep the generated "<service> (Mock)" environment pointing at the (possibly new) port
            {
                let db = core.db.lock();
                if let Ok((name, port, ..)) = service_row(&db, &id) {
                    let env: Option<String> = db.query_row("SELECT id FROM environment WHERE name=?1", [format!("{} (Mock)", name)], |r| r.get(0)).ok();
                    if let (Some(env), true) = (env, port > 0) {
                        let _ = requests::set_env_var(&db, &env, "baseUrl", &format!("http://127.0.0.1:{}", port));
                    }
                }
            }
            // LAN / port / base path changes need a fresh listener.
            if core.mocks.is_running(&id).is_some() {
                stop(core, &id).await?;
                start(core, &id).await?;
            }
            Ok(r)
        }
        "mock.deleteService" => {
            let id = req_s(p, "id")?;
            stop(core, id).await?;
            let db = core.db.lock();
            secrets::delete(&format!("mock/{}/lan_key", id));
            db.execute("DELETE FROM mock_service WHERE id=?1", [id])?;
            Ok(json!({"deleted": id}))
        }
        "mock.start" => start(core, req_s(p, "service_id")?).await,
        "mock.stop" => stop(core, req_s(p, "service_id")?).await,
        "mock.getLanKey" => {
            let db = core.db.lock();
            let (_, _, _, lan, key_ref, ..) = service_row(&db, req_s(p, "service_id")?)?;
            if !lan {
                return Err(AppError::bad("LAN sharing is off for this service"));
            }
            Ok(json!({"key": secrets::resolve(&key_ref), "header": "X-APIstein-Mock-Key"}))
        }
        "mock.saveRoute" => {
            let r = { let db = core.db.lock(); save_route(&db, req_s(p, "service_id")?, p.get("route").unwrap_or(p))? };
            reload(core, req_s(p, "service_id")?);
            Ok(r)
        }
        "mock.deleteRoute" => {
            let id = req_s(p, "id")?;
            let sid = { let db = core.db.lock(); let s_ = service_of_route(&db, id); db.execute("DELETE FROM mock_route WHERE id=?1", [id])?; s_ };
            if let Some(sid) = sid {
                reload(core, &sid);
            }
            Ok(json!({"deleted": id}))
        }
        "mock.saveRule" => {
            let route_id = req_s(p, "route_id")?;
            let (r, sid) = { let db = core.db.lock(); (save_rule(&db, route_id, p.get("rule").unwrap_or(p))?, service_of_route(&db, route_id)) };
            if let Some(sid) = sid {
                reload(core, &sid);
            }
            Ok(r)
        }
        "mock.deleteRule" => {
            let id = req_s(p, "id")?;
            let sid = { let db = core.db.lock(); let rid: Option<String> = db.query_row("SELECT route_id FROM mock_rule WHERE id=?1", [id], |r| r.get(0)).ok(); db.execute("DELETE FROM mock_rule WHERE id=?1", [id])?; rid.and_then(|r| service_of_route(&db, &r)) };
            if let Some(sid) = sid {
                reload(core, &sid);
            }
            Ok(json!({"deleted": id}))
        }
        "mock.setPreset" => {
            let rid = req_s(p, "route_id")?;
            let preset = req_s(p, "preset")?;
            if !PRESETS.contains(&preset) {
                return Err(AppError::bad(format!("unknown preset `{}`", preset)));
            }
            let sid = {
                let db = core.db.lock();
                let n = db.execute("UPDATE mock_route SET chaos_preset=?1 WHERE id=?2", params![preset, rid])?;
                if n == 0 {
                    return Err(AppError::not_found("route not found"));
                }
                service_of_route(&db, rid)
            };
            if let Some(sid) = &sid {
                let rt = core.mocks.running.lock().get(sid).map(|r| r.rt.clone());
                if let Some(rt) = rt {
                    for r in rt.routes.read().iter().filter(|r| r.id == rid) {
                        *r.preset.write() = preset.to_string();
                        r.once_fired.store(false, Ordering::SeqCst);
                    }
                }
            }
            (core.emit)("mock:preset", json!({"route_id": rid, "preset": preset}));
            Ok(json!({"route_id": rid, "preset": preset}))
        }
        "mock.logs" => {
            core.mocks.flush().await;
            logs(core, p)
        }
        "mock.clearLogs" => {
            core.mocks.flush().await;
            let db = core.db.lock();
            let n = match s(p, "service_id").filter(|x| !x.is_empty()) {
                Some(sid) => db.execute("DELETE FROM mock_log WHERE service_id=?1", [sid])?,
                None => db.execute("DELETE FROM mock_log", [])?,
            };
            Ok(json!({"deleted": n}))
        }
        "mock.fromHistory" => {
            let r = route_from_history(core, p)?;
            Ok(r)
        }
        "mock.logToRule" => rule_from_log(core, p),
        "mock.testCall" => {
            // Sends one request to a route through the real listener (used by the "test call" button).
            let rid = req_s(p, "route_id")?;
            let (method, path, port, base, lan_key_ref, lan, sid) = {
                let db = core.db.lock();
                let (sid, method, path): (String, String, String) = db.query_row("SELECT service_id,method,path FROM mock_route WHERE id=?1", [rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                let (_, port, base, lan, key, ..) = service_row(&db, &sid)?;
                (method, path, port, base, key, lan, sid)
            };
            let active = core.mocks.is_running(&sid).ok_or_else(|| AppError::bad("start the Mock service first"))?;
            let _ = port;
            let url = format!("http://127.0.0.1:{}{}{}", active, base.trim_end_matches('/'), path);
            let client = reqwest::Client::new();
            let mut rb = client.request(reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET), &url).timeout(Duration::from_secs(10));
            if lan {
                rb = rb.header("X-APIstein-Mock-Key", secrets::resolve(&lan_key_ref));
            }
            let t = Instant::now();
            let resp = rb.send().await.map_err(|e| AppError::new("network", e.to_string()))?;
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Ok(json!({"url": url, "status": status, "body": body, "dur_ms": t.elapsed().as_millis() as u64}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

/// Stops every listener and clears LAN sharing so a restart is always local-only.
pub async fn shutdown(core: &Arc<Core>) {
    core.mocks.flush().await;
    core.mocks.stop_all().await;
    let db = core.db.lock();
    let _ = db.execute("UPDATE mock_service SET lan_share=0", []);
}
