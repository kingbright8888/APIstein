//! Immutable redacted history snapshots, queries and replay.
use super::http;
use super::model::*;
use super::redact::{self, REDACTED};
use super::requests;
use super::util::*;
use super::Core;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub struct HistoryNew {
    pub request_id: String,
    pub request_name: String,
    pub run_kind: String,
    pub batch_id: Option<String>,
    pub replay_of: String,
    pub method: String,
    pub url: String,
    pub req_headers: Vec<(String, String)>,
    pub req_body: String,
    pub status: u16,
    pub resp_headers: Vec<(String, String)>,
    pub resp_body: String,
    pub dur_ms: f64,
    pub resp_size: usize,
    pub assertions: Value,
    pub error: String,
    pub error_category: String,
    pub note: String,
    pub ts_ms: i64,
    pub secrets: Vec<String>,
}

const MAX_BODY: usize = 256 * 1024;

/// Redacts and stores one snapshot. Returns the history id.
pub fn insert(c: &Connection, h: &HistoryNew, extra_sensitive: &[String]) -> Res<String> {
    let id = new_id("his");
    insert_with_id(c, &id, h, extra_sensitive)?;
    Ok(id)
}

pub fn insert_with_id(c: &Connection, id: &str, h: &HistoryNew, extra_sensitive: &[String]) -> Res<()> {
    let url = redact::redact_url(&h.url, &h.secrets);
    let (host, path) = http::parse_host_path(&url);
    let req_headers = redact::redact_headers(&h.req_headers, extra_sensitive);
    let resp_headers = redact::redact_headers(&h.resp_headers, extra_sensitive);
    let req_body = truncate_chars(&redact::redact_body(&h.req_body, &h.secrets), MAX_BODY);
    let resp_body = truncate_chars(&redact::redact_body(&h.resp_body, &h.secrets), MAX_BODY);
    c.execute(
        "INSERT INTO request_history(id,request_id,request_name,method,url,host,path,req_headers_json,req_body,status,resp_headers_json,resp_body,dur_ms,resp_size,assertions_json,error,run_kind,batch_id,error_category,replay_of,note,ts_ms,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
        params![
            id,
            if h.request_id.is_empty() { None } else { Some(h.request_id.clone()) },
            h.request_name, h.method, url, host, path,
            serde_json::to_string(&req_headers)?, req_body, h.status as i64,
            serde_json::to_string(&resp_headers)?, resp_body, h.dur_ms, h.resp_size as i64,
            redact_assertions(&h.assertions, &h.secrets).to_string(), redact::redact_values(&h.error, &h.secrets),
            h.run_kind, h.batch_id, h.error_category, h.replay_of, h.note, h.ts_ms, iso_from_ms(h.ts_ms)
        ],
    )?;
    Ok(())
}

fn redact_assertions(v: &Value, secrets: &[String]) -> Value {
    let s = redact::redact_values(&v.to_string(), secrets);
    serde_json::from_str(&s).unwrap_or_else(|_| v.clone())
}

fn row_json(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "request_id": r.get::<_, Option<String>>("request_id")?,
        "request_name": r.get::<_, String>("request_name")?,
        "method": r.get::<_, String>("method")?,
        "url": r.get::<_, String>("url")?,
        "host": r.get::<_, String>("host")?,
        "path": r.get::<_, String>("path")?,
        "status": r.get::<_, i64>("status")?,
        "dur_ms": r.get::<_, f64>("dur_ms")?,
        "resp_size": r.get::<_, i64>("resp_size")?,
        "run_kind": r.get::<_, String>("run_kind")?,
        "batch_id": r.get::<_, Option<String>>("batch_id")?,
        "error_category": r.get::<_, String>("error_category")?,
        "starred": r.get::<_, i64>("starred")? == 1,
        "archived_folder": r.get::<_, String>("archived_folder")?,
        "replay_of": r.get::<_, String>("replay_of")?,
        "error": r.get::<_, String>("error")?,
        "note": r.get::<_, String>("note")?,
        "ts_ms": r.get::<_, i64>("ts_ms")?,
        "created_at": r.get::<_, String>("created_at")?,
    }))
}

pub fn get_full(c: &Connection, id: &str) -> Res<Value> {
    c.query_row("SELECT * FROM request_history WHERE id=?1", [id], |r| {
        let mut v = row_json(r)?;
        let pj = |col: &str| -> rusqlite::Result<Value> { Ok(serde_json::from_str(&r.get::<_, String>(col)?).unwrap_or(json!([]))) };
        v["req_headers"] = pj("req_headers_json")?;
        v["resp_headers"] = pj("resp_headers_json")?;
        v["assertions"] = pj("assertions_json")?;
        v["req_body"] = json!(r.get::<_, String>("req_body")?);
        v["resp_body"] = json!(r.get::<_, String>("resp_body")?);
        v["source"] = json!("history");
        Ok(v)
    })
    .optional()?
    .map(Ok)
    .unwrap_or_else(|| get_mock_log(c, id))
}

fn get_mock_log(c: &Connection, id: &str) -> Res<Value> {
    c.query_row("SELECT id,service_id,route_id,rule_name,ip,method,path,query,req_headers_json,req_body,status,resp_body,dur_ms,note,error_category,ts_ms,created_at FROM mock_log WHERE id=?1", [id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?, "service_id": r.get::<_, String>(1)?, "route_id": r.get::<_, String>(2)?, "rule_name": r.get::<_, String>(3)?,
            "ip": r.get::<_, String>(4)?, "method": r.get::<_, String>(5)?, "path": r.get::<_, String>(6)?, "query": r.get::<_, String>(7)?,
            "req_headers": serde_json::from_str::<Value>(&r.get::<_, String>(8)?).unwrap_or(json!([])),
            "req_body": r.get::<_, String>(9)?, "status": r.get::<_, i64>(10)?, "resp_body": r.get::<_, String>(11)?,
            "dur_ms": r.get::<_, f64>(12)?, "note": r.get::<_, String>(13)?, "error_category": r.get::<_, String>(14)?,
            "ts_ms": r.get::<_, i64>(15)?, "created_at": r.get::<_, String>(16)?, "run_kind": "mock", "source": "mock_log",
            "request_name": r.get::<_, String>(3)?, "url": format!("{}{}", r.get::<_, String>(6)?, r.get::<_, String>(7)?),
            "resp_headers": [], "assertions": []
        }))
    })
    .optional()?
    .ok_or_else(|| AppError::not_found(format!("history `{}` not found", id)))
}

pub fn list(c: &Connection, p: &Value) -> Res<Value> {
    let mut wh: Vec<String> = vec!["1=1".into()];
    let mut args: Vec<rusqlite::types::Value> = vec![];
    let kinds: Vec<String> = arr(p, "kinds").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let include_mock = kinds.is_empty() || kinds.iter().any(|k| k == "mock");
    let hist_kinds: Vec<String> = kinds.iter().filter(|k| *k != "mock").cloned().collect();
    if !hist_kinds.is_empty() {
        let ph = vec!["?"; hist_kinds.len()].join(",");
        wh.push(format!("run_kind IN ({})", ph));
        for k in &hist_kinds {
            args.push(k.clone().into());
        }
    }
    if let Some(band) = s(p, "status_band") {
        match band {
            "2xx" => wh.push("status BETWEEN 200 AND 299".into()),
            "3xx" => wh.push("status BETWEEN 300 AND 399".into()),
            "4xx" => wh.push("status BETWEEN 400 AND 499".into()),
            "5xx" => wh.push("status BETWEEN 500 AND 599".into()),
            "none" => wh.push("status = 0".into()),
            _ => {}
        }
    }
    if b(p, "starred").unwrap_or(false) {
        wh.push("starred = 1".into());
    }
    if let Some(a) = s(p, "archived").filter(|x| !x.is_empty()) {
        wh.push("archived_folder = ?".into());
        args.push(a.to_string().into());
    }
    if let Some(since) = i(p, "since_ms") {
        wh.push("ts_ms >= ?".into());
        args.push(since.into());
    }
    if let Some(q) = s(p, "q").filter(|x| !x.is_empty()) {
        wh.push("(request_name LIKE ? OR path LIKE ? OR url LIKE ?)".into());
        let like = format!("%{}%", q);
        for _ in 0..3 {
            args.push(like.clone().into());
        }
    }
    if let Some(rid) = s(p, "request_id").filter(|x| !x.is_empty()) {
        wh.push("request_id = ?".into());
        args.push(rid.to_string().into());
    }
    let limit = i(p, "limit").unwrap_or(200).clamp(1, 2000);
    let mut items: Vec<Value> = vec![];
    if !(kinds.len() == 1 && kinds[0] == "mock") {
        let sql = format!("SELECT * FROM request_history WHERE {} ORDER BY ts_ms DESC LIMIT {}", wh.join(" AND "), limit);
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), row_json)?;
        for r in rows {
            let mut v = r?;
            v["source"] = json!("history");
            items.push(v);
        }
    }
    if include_mock && s(p, "archived").map(|a| a.is_empty()).unwrap_or(true) && !b(p, "starred").unwrap_or(false) && s(p, "request_id").is_none() {
        let mut w2: Vec<String> = vec!["1=1".into()];
        let mut a2: Vec<rusqlite::types::Value> = vec![];
        if let Some(band) = s(p, "status_band") {
            match band {
                "2xx" => w2.push("status BETWEEN 200 AND 299".into()),
                "3xx" => w2.push("status BETWEEN 300 AND 399".into()),
                "4xx" => w2.push("status BETWEEN 400 AND 499".into()),
                "5xx" => w2.push("status BETWEEN 500 AND 599".into()),
                "none" => w2.push("status = 0".into()),
                _ => {}
            }
        }
        if let Some(since) = i(p, "since_ms") {
            w2.push("ts_ms >= ?".into());
            a2.push(since.into());
        }
        if let Some(q) = s(p, "q").filter(|x| !x.is_empty()) {
            w2.push("(rule_name LIKE ? OR path LIKE ?)".into());
            a2.push(format!("%{}%", q).into());
            a2.push(format!("%{}%", q).into());
        }
        let sql = format!("SELECT id,rule_name,method,path,query,status,dur_ms,error_category,ts_ms,created_at,route_id,note,ip FROM mock_log WHERE {} ORDER BY ts_ms DESC LIMIT {}", w2.join(" AND "), limit);
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(a2.iter()), |r| {
            Ok(json!({"id": r.get::<_, String>(0)?, "request_id": null, "request_name": r.get::<_, String>(1)?, "method": r.get::<_, String>(2)?,
                "url": format!("{}{}", r.get::<_, String>(3)?, r.get::<_, String>(4)?), "host": "", "path": r.get::<_, String>(3)?,
                "status": r.get::<_, i64>(5)?, "dur_ms": r.get::<_, f64>(6)?, "resp_size": 0, "run_kind": "mock", "batch_id": null,
                "error_category": r.get::<_, String>(7)?, "starred": false, "archived_folder": "", "replay_of": "", "error": "", "note": r.get::<_, String>(11)?,
                "ts_ms": r.get::<_, i64>(8)?, "created_at": r.get::<_, String>(9)?, "route_id": r.get::<_, String>(10)?, "source": "mock_log"}))
        })?;
        for r in rows {
            items.push(r?);
        }
    }
    items.sort_by(|a, b| b["ts_ms"].as_i64().cmp(&a["ts_ms"].as_i64()));
    items.truncate(limit as usize);
    Ok(json!({"items": items}))
}

/// Builds a replayable request from a stored snapshot. Redacted header values are restored from
/// the source request's current auth/headers when it still exists; otherwise they stay `[REDACTED]`.
pub fn snapshot_to_request(c: &Connection, snap: &Value) -> RequestDef {
    let headers: Vec<(String, String)> = serde_json::from_value::<Vec<(String, String)>>(snap["req_headers"].clone()).unwrap_or_default();
    let source = snap["request_id"].as_str().and_then(|id| requests::load_request(c, id).ok());
    let mut def = RequestDef {
        name: snap["request_name"].as_str().unwrap_or("").to_string(),
        method: snap["method"].as_str().unwrap_or("GET").to_string(),
        url: snap["url"].as_str().unwrap_or("").to_string(),
        ..Default::default()
    };
    let body = snap["req_body"].as_str().unwrap_or("").to_string();
    if !body.is_empty() {
        def.body = BodyReq { mode: "raw".into(), raw: body.clone(), raw_type: if body.trim_start().starts_with('<') { "xml".into() } else if body.trim_start().starts_with('{') || body.trim_start().starts_with('[') { "json".into() } else { "text".into() }, ..Default::default() };
    }
    let mut had_auth_redaction = false;
    for (k, v) in headers {
        if v == REDACTED {
            if k.eq_ignore_ascii_case("authorization") {
                had_auth_redaction = true;
            } else if let Some(src) = &source {
                if let Some(h) = src.headers.iter().find(|h| h.key.eq_ignore_ascii_case(&k)) {
                    def.headers.push(h.clone());
                    continue;
                }
            }
            def.headers.push(KV { key: k, value: v, enabled: false, desc: "redacted in snapshot".into() });
        } else if !k.eq_ignore_ascii_case("host") && !k.eq_ignore_ascii_case("content-length") {
            def.headers.push(KV::new(&k, &v));
        }
    }
    if let Some(src) = &source {
        if had_auth_redaction {
            def.auth = src.auth.clone();
        }
        def.id = src.id.clone();
        def.assertions = src.assertions.clone();
        def.folder_id = src.folder_id.clone();
    }
    def
}

pub async fn dispatch(core: &std::sync::Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "history.list" => {
            let db = core.db.lock();
            list(&db, p)
        }
        "history.get" => {
            let db = core.db.lock();
            get_full(&db, req_s(p, "id")?)
        }
        "history.star" => {
            let db = core.db.lock();
            let on = b(p, "starred").unwrap_or(true);
            db.execute("UPDATE request_history SET starred=?1 WHERE id=?2", params![on as i64, req_s(p, "id")?])?;
            Ok(json!({"starred": on}))
        }
        "history.archive" => {
            let db = core.db.lock();
            db.execute("UPDATE request_history SET archived_folder=?1 WHERE id=?2", params![s(p, "folder").unwrap_or(""), req_s(p, "id")?])?;
            Ok(json!({"ok": true}))
        }
        "history.delete" => {
            let db = core.db.lock();
            db.execute("DELETE FROM request_history WHERE id=?1", [req_s(p, "id")?])?;
            Ok(json!({"ok": true}))
        }
        "history.replay" => {
            let id = req_s(p, "id")?;
            let (def, snap_kind) = {
                let db = core.db.lock();
                let snap = get_full(&db, id)?;
                if snap["source"] == "mock_log" {
                    let base = s(p, "base_url").unwrap_or("");
                    let mut d = RequestDef { name: snap["request_name"].as_str().unwrap_or("").into(), method: snap["method"].as_str().unwrap_or("GET").into(), url: format!("{}{}{}", base, snap["path"].as_str().unwrap_or(""), snap["query"].as_str().unwrap_or("")), ..Default::default() };
                    let body = snap["req_body"].as_str().unwrap_or("");
                    if !body.is_empty() {
                        d.body = BodyReq { mode: "raw".into(), raw: body.into(), ..Default::default() };
                    }
                    (d, "mock")
                } else {
                    (snapshot_to_request(&db, &snap), "history")
                }
            };
            let env_id = s(p, "env_id").filter(|x| !x.is_empty());
            let o = http::send_def(core, def, env_id, "debug", None, id).await?;
            let mut out = http::outcome_json(&o, &core.sensitive_headers());
            out["replay_of"] = json!(id);
            out["snapshot_kind"] = json!(snap_kind);
            Ok(out)
        }
        "history.toDef" => {
            // Load a snapshot into an editable (unsaved) request draft.
            let db = core.db.lock();
            let snap = get_full(&db, req_s(p, "id")?)?;
            let mut d = if snap["source"] == "mock_log" {
                let base = s(p, "base_url").unwrap_or("");
                let mut d = RequestDef { name: snap["request_name"].as_str().unwrap_or("").into(), method: snap["method"].as_str().unwrap_or("GET").into(), url: format!("{}{}{}", base, snap["path"].as_str().unwrap_or(""), snap["query"].as_str().unwrap_or("")), ..Default::default() };
                let body = snap["req_body"].as_str().unwrap_or("");
                if !body.is_empty() {
                    d.body = BodyReq { mode: "raw".into(), raw: body.into(), ..Default::default() };
                }
                d
            } else {
                snapshot_to_request(&db, &snap)
            };
            d.id = String::new(); // an editable copy, never overwrites the source request
            if d.name.is_empty() {
                d.name = format!("{} {}", d.method, snap["path"].as_str().unwrap_or(""));
            }
            Ok(requests::to_ui(&d))
        }
        "history.prune" => {
            let policy = core.retention();
            let db = core.db.lock();
            Ok(json!({"deleted": prune(&db, policy)?}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

/// Applies the retention policy (days, max rows). Starred and archived rows are kept.
pub fn prune(c: &Connection, (days, max_rows): (i64, i64)) -> Res<usize> {
    let mut n = 0;
    if days > 0 {
        let cutoff = now_ms() - days * 86_400_000;
        n += c.execute("DELETE FROM request_history WHERE ts_ms < ?1 AND starred=0 AND archived_folder=''", [cutoff])?;
        n += c.execute("DELETE FROM mock_log WHERE ts_ms < ?1", [cutoff])?;
    }
    if max_rows > 0 {
        n += c.execute(
            "DELETE FROM request_history WHERE id IN (SELECT id FROM request_history WHERE starred=0 AND archived_folder='' ORDER BY ts_ms DESC LIMIT -1 OFFSET ?1)",
            [max_rows],
        )?;
    }
    Ok(n)
}
