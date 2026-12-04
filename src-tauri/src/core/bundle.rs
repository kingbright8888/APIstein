//! One source, many products: turns `ApiOp`s into a reviewable draft (new / merge / unchanged),
//! then writes requests, Mock services/routes and environment into SQLite.
use super::anomaly;
use super::mock;
use super::model::*;
use super::requests;
use super::util::*;
use super::Core;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::sync::Arc;

// ---------------- generation ----------------

fn is_uuid_like(s: &str) -> bool {
    s.len() == 36 && s.chars().filter(|c| *c == '-').count() == 4 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Turns fixed example values into dynamic template tokens so each Mock call looks alive.
pub fn dynamize(v: &Value) -> Value {
    match v {
        Value::String(s) if is_uuid_like(s) => json!("{{$uuid}}"),
        Value::String(s) if s.len() >= 20 && s.ends_with('Z') && s.chars().nth(4) == Some('-') && s.contains('T') => json!("{{$isoDate}}"),
        Value::Array(a) => Value::Array(a.iter().map(dynamize).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), dynamize(x))).collect()),
        other => other.clone(),
    }
}

fn find_token_path(resp: &Value) -> Option<(String, String)> {
    for key in ["accessToken", "access_token", "token", "jwt"] {
        let p = format!("$..{}", key);
        if let Some(v) = super::jsonpath::first(resp, &p) {
            if v.is_string() {
                // concrete path: search common envelopes first
                for cand in [format!("$.data.{}", key), format!("$.{}", key), format!("$.result.{}", key)] {
                    if super::jsonpath::first(resp, &cand).is_some() {
                        return Some((cand, key.to_string()));
                    }
                }
                return Some((p, key.to_string()));
            }
        }
    }
    None
}

fn looks_like_login(op: &ApiOp) -> bool {
    let p = op.path.to_ascii_lowercase();
    op.method == "POST" && (p.contains("login") || p.contains("signin") || p.contains("/auth/token") || p.contains("authenticate"))
}

pub fn login_token_hint(op: &ApiOp) -> Option<Value> {
    if !looks_like_login(op) {
        return None;
    }
    let (path, key) = find_token_path(&op.response_example)?;
    Some(json!({"op_key": op_key(&op.method, &op.path), "name": op.name, "token_path": path, "token_key": key}))
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

pub fn generate_request(op: &ApiOp, auto_token_chain: bool) -> RequestDef {
    let mut url = format!("{{{{baseUrl}}}}{}", op.path);
    let mut params_out: Vec<KV> = vec![];
    let mut headers: Vec<KV> = vec![];
    let mut query_pairs: Vec<String> = vec![];
    for p in &op.params {
        let ex = p.example.clone().or(p.default.clone()).unwrap_or(Value::Null);
        let val = super::template::value_to_string(&ex);
        match p.location.as_str() {
            "path" => params_out.push(KV { key: p.name.clone(), value: val, enabled: true, desc: "path".into() }),
            "query" => {
                let on = p.required || p.default.is_some();
                if on && !val.is_empty() && val != "null" {
                    query_pairs.push(format!("{}={}", p.name, super::http::urlencode(&val)));
                }
                params_out.push(KV { key: p.name.clone(), value: val, enabled: on, desc: String::new() });
            }
            "header" => {
                if p.name.eq_ignore_ascii_case("authorization") {
                    continue;
                }
                let v = if p.name.eq_ignore_ascii_case("idempotency-key") { "{{$uuid}}".to_string() } else { val };
                headers.push(KV { key: p.name.clone(), value: v, enabled: true, desc: String::new() });
            }
            _ => {}
        }
    }
    // path params keep their `{name}` placeholder in the URL; the value lives in the params table
    if !query_pairs.is_empty() {
        url = format!("{}?{}", url, query_pairs.join("&"));
    }
    let mut body = BodyReq::default();
    if let Some(b) = &op.body {
        let ct = b.content_type.to_ascii_lowercase();
        if ct.contains("x-www-form-urlencoded") || ct.contains("form-data") {
            let form: Vec<KV> = b.example.as_object().map(|m| m.iter().map(|(k, v)| KV::new(k, &super::template::value_to_string(v))).collect()).unwrap_or_default();
            body = BodyReq { mode: if ct.contains("form-data") { "form".into() } else { "urlencoded".into() }, form, ..Default::default() };
        } else {
            let (raw, ty) = if ct.contains("xml") {
                (super::openapi::example_to_string(&b.example), "xml")
            } else if ct.contains("json") || b.example.is_object() || b.example.is_array() {
                (pretty(&b.example), "json")
            } else {
                (super::openapi::example_to_string(&b.example), "text")
            };
            body = BodyReq { mode: "raw".into(), raw, raw_type: ty.into(), ..Default::default() };
        }
    }
    let auth = if op.auth_required { AuthDef { kind: "bearer".into(), token: "{{token}}".into(), ..Default::default() } } else { AuthDef::default() };
    let success = if op.success_status == 0 { 200 } else { op.success_status };
    let mut assertions = vec![Assertion { id: "gen-status".into(), name: format!("Status is {}", success), kind: "status".into(), op: "eq".into(), expected: json!(success), enabled: true, ..Default::default() }];
    if let Value::Object(m) = &op.response_example {
        for (k, v) in m.iter().take(3) {
            assertions.push(Assertion { id: format!("gen-type-{}", k), name: format!("$.{} is {}", k, super::jsonpath::type_name(v)), kind: "jsonpath".into(), target: format!("$.{}", k), op: "type_is".into(), expected: json!(super::jsonpath::type_name(v)), enabled: true });
        }
    }
    let mut extract = vec![];
    if auto_token_chain {
        if let Some(h) = login_token_hint(op) {
            extract.push(Extractor { id: "gen-token".into(), kind: "jsonpath".into(), source: h["token_path"].as_str().unwrap_or("").into(), var: "token".into(), enabled: true });
        }
    }
    let mut def = RequestDef {
        name: op.name.clone(),
        method: op.method.clone(),
        url,
        params: params_out,
        headers,
        auth,
        body,
        assertions,
        extract,
        description: op.summary.clone(),
        source_ref: op.source_ref.clone(),
        op_key: op_key(&op.method, &op.path),
        ..Default::default()
    };
    def.anomaly_cases = anomaly::derive_cases(&def);
    def
}

pub fn generate_mock_route(op: &ApiOp) -> Value {
    let success = if op.success_status == 0 { 200 } else { op.success_status };
    let body_value = if op.response_example.is_null() {
        let mut data = Map::new();
        if let Some(Value::Object(m)) = op.body.as_ref().map(|b| b.example.clone()) {
            data.extend(m);
        }
        data.entry("id").or_insert(json!(uuid::Uuid::new_v4().to_string()));
        json!({"code": "OK", "message": "success", "data": Value::Object(data)})
    } else {
        op.response_example.clone()
    };
    let mut rules = vec![];
    if op.auth_required {
        rules.push(json!({"name": "Missing token", "logic": "AND", "conditions": [{"source": "header", "key": "Authorization", "op": "not_exists", "value": ""}],
            "status": 401, "body": "{\"code\":\"UNAUTHORIZED\",\"message\":\"missing bearer token\"}", "headers": []}));
    }
    if let Some(b) = &op.body {
        let required: Vec<String> = b.schema.get("required").and_then(|r| r.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let candidates: Vec<String> = if required.is_empty() { b.example.as_object().map(|m| m.keys().take(1).cloned().collect()).unwrap_or_default() } else { required };
        for f in candidates.into_iter().take(2) {
            rules.push(json!({"name": format!("Missing {}", f), "logic": "AND", "conditions": [{"source": "body", "key": format!("$.{}", f), "op": "not_exists", "value": ""}],
                "status": 400, "body": format!("{{\"code\":\"BAD_REQUEST\",\"message\":\"{} is required\"}}", f), "headers": []}));
        }
    }
    rules.push(json!({"name": "Normal response", "logic": "AND", "conditions": [], "status": success, "body": pretty(&dynamize(&body_value)), "headers": []}));
    json!({"method": op.method, "path": op.path, "name": op.name, "description": op.summary, "source_ref": op.source_ref, "rules": rules})
}

// ---------------- diff ----------------

fn body_keys(raw: &str) -> Option<Vec<String>> {
    serde_json::from_str::<Value>(raw).ok().and_then(|v| v.as_object().map(|m| { let mut k: Vec<String> = m.keys().cloned().collect(); k.sort(); k }))
}

pub fn signature(def: &RequestDef) -> String {
    let mut parts = vec![def.method.clone(), def.url.split('?').next().unwrap_or("").to_string(), def.name.clone(), def.description.clone()];
    let mut ps: Vec<String> = def.params.iter().map(|p| format!("{}:{}", p.key, p.desc)).collect();
    ps.sort();
    parts.push(ps.join(","));
    parts.push(body_keys(&def.body.raw).map(|k| k.join(",")).unwrap_or_default());
    sha256_hex(parts.join("|").as_bytes())[..16].to_string()
}

fn existing_in_folder(c: &Connection, folder_name: &str, key: &str) -> Option<(RequestDef, String)> {
    let r: Option<String> = c
        .query_row(
            "SELECT r.id FROM request_item r JOIN folder f ON f.id=r.folder_id WHERE f.name=?1 AND r.op_key=?2 LIMIT 1",
            params![folder_name, key],
            |x| x.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let id = r?;
    let sig: String = c.query_row("SELECT op_sig FROM request_item WHERE id=?1", [&id], |x| x.get(0)).unwrap_or_default();
    requests::load_request(c, &id).ok().map(|d| (d, sig))
}

pub fn build_draft(core: &Core, p: &Value) -> Res<Value> {
    let ops: Vec<ApiOp> = serde_json::from_value(p.get("operations").cloned().unwrap_or(json!([])))?;
    if ops.is_empty() {
        return Err(AppError::bad("no operations selected"));
    }
    let title = s(p, "title").filter(|t| !t.trim().is_empty()).unwrap_or("Imported APIs").trim().to_string();
    let outputs = p.get("outputs").cloned().unwrap_or(json!({"apis": true, "mock": true}));
    let want_apis = b(&outputs, "apis").unwrap_or(true);
    let want_mock = b(&outputs, "mock").unwrap_or(true);
    if !want_apis && !want_mock {
        return Err(AppError::bad("choose at least one output: request catalog or Mock"));
    }
    let merge_mode = s(p, "merge_mode").unwrap_or("smart").to_string();
    if !["smart", "add_only", "new_folder"].contains(&merge_mode.as_str()) {
        return Err(AppError::bad("merge_mode must be smart, add_only or new_folder"));
    }
    let auto_chain = b(p, "auto_token_chain").unwrap_or(false);
    let db = core.db.lock();
    let mut folder_name = title.clone();
    if merge_mode == "new_folder" {
        let n: i64 = db.query_row("SELECT count(*) FROM folder WHERE name LIKE ?1", [format!("{}%", title)], |r| r.get(0))?;
        if n > 0 {
            folder_name = format!("{} (copy {})", title, n + 1);
        }
    }
    let mut items = vec![];
    let (mut n_new, mut n_merge, mut n_same) = (0, 0, 0);
    let mut login_hint = Value::Null;
    for op in &ops {
        if login_hint.is_null() {
            if let Some(h) = login_token_hint(op) {
                login_hint = h;
            }
        }
        let key = op_key(&op.method, &op.path);
        let req = generate_request(op, auto_chain);
        let sig = signature(&req);
        let existing = if merge_mode == "new_folder" { None } else { existing_in_folder(&db, &folder_name, &key) };
        let (state, changes) = match &existing {
            None => ("new", vec![]),
            Some((old, old_sig)) => {
                let mut ch = vec![];
                if old.name != req.name { ch.push("name".to_string()); }
                if old.description != req.description { ch.push("description".to_string()); }
                if old.url.split('?').next() != req.url.split('?').next() { ch.push("path".to_string()); }
                let (ok, nk) = (body_keys(&old.body.raw), body_keys(&req.body.raw));
                if ok != nk { ch.push("body fields".to_string()); }
                let old_p: Vec<&String> = old.params.iter().map(|p| &p.key).collect();
                let new_p: Vec<&String> = req.params.iter().map(|p| &p.key).collect();
                if old_p != new_p { ch.push("params".to_string()); }
                if *old_sig == sig && ch.is_empty() { ("unchanged", ch) } else if ch.is_empty() { ("unchanged", ch) } else { ("merge", ch) }
            }
        };
        match state { "new" => n_new += 1, "merge" => n_merge += 1, _ => n_same += 1 }
        items.push(json!({
            "op_key": key, "state": state, "changes": changes, "op": op,
            "existing_request_id": existing.as_ref().map(|e| e.0.id.clone()),
            "request": if want_apis { serde_json::to_value(&req)? } else { Value::Null },
            "mock_route": if want_mock { generate_mock_route(op) } else { Value::Null },
            "sig": sig, "selected": true,
        }));
    }
    let id = new_id("bundle");
    let draft = json!({
        "id": id, "title": title, "folder_name": folder_name, "outputs": {"apis": want_apis, "mock": want_mock}, "merge_mode": merge_mode, "auto_token_chain": auto_chain,
        "base_url": s(p, "base_url").unwrap_or(""), "mock_port": i(p, "mock_port"), "origin": s(p, "origin").unwrap_or("openapi"),
        "login_hint": login_hint, "items": items, "summary": {"new": n_new, "merge": n_merge, "unchanged": n_same, "total": ops.len()},
        "zero_token": true, "business_requests_sent": 0
    });
    db.execute("INSERT INTO import_bundle(id,payload_json) VALUES(?1,?2)", params![id, draft.to_string()])?;
    Ok(draft)
}

// ---------------- apply ----------------

fn merge_request(old: &RequestDef, generated: &RequestDef) -> RequestDef {
    let mut m = old.clone();
    m.name = generated.name.clone();
    m.description = generated.description.clone();
    m.source_ref = generated.source_ref.clone();
    m.method = generated.method.clone();
    // URL: keep the user's host/variables when they edited them, but follow path changes
    let old_base = old.url.split('?').next().unwrap_or("");
    let new_base = generated.url.split('?').next().unwrap_or("");
    if old_base != new_base {
        m.url = generated.url.clone();
    }
    // params: refresh keys, keep user's value for params that still exist
    let mut params_out = vec![];
    for g in &generated.params {
        match old.params.iter().find(|o| o.key == g.key) {
            Some(o) => params_out.push(KV { desc: g.desc.clone(), ..o.clone() }),
            None => params_out.push(g.clone()),
        }
    }
    m.params = params_out;
    // headers: keep all user headers, add generated ones that are missing
    for g in &generated.headers {
        if !m.headers.iter().any(|h| h.key.eq_ignore_ascii_case(&g.key)) {
            m.headers.push(g.clone());
        }
    }
    // body: keep the user's body when the field set is unchanged, else adopt new fields and keep common values
    if generated.body.mode == "raw" {
        let (ok, nk) = (body_keys(&old.body.raw), body_keys(&generated.body.raw));
        if ok != nk || old.body.mode != "raw" {
            let mut newv: Value = serde_json::from_str(&generated.body.raw).unwrap_or(Value::Null);
            if let (Some(oldv), Some(nm)) = (serde_json::from_str::<Value>(&old.body.raw).ok(), newv.as_object_mut()) {
                if let Some(om) = oldv.as_object() {
                    for (k, v) in om {
                        if nm.contains_key(k) {
                            nm.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            m.body = BodyReq { raw: if newv.is_null() { generated.body.raw.clone() } else { pretty(&newv) }, ..generated.body.clone() };
        }
    } else if old.body.mode == "none" {
        m.body = generated.body.clone();
    }
    // assertions / extractors: only add generated ones whose ids are missing
    for g in &generated.assertions {
        if !m.assertions.iter().any(|a| a.id == g.id) {
            m.assertions.push(g.clone());
        }
    }
    for g in &generated.extract {
        if !m.extract.iter().any(|e| e.id == g.id || e.var == g.var) {
            m.extract.push(g.clone());
        }
    }
    // auth, anomaly cases and stress config stay exactly as the user left them
    m
}

fn ensure_service(db: &Connection, start: i64, name: &str, want_port: Option<i64>) -> Res<(String, i64)> {
    if let Some((id, port)) = db.query_row("SELECT id,port FROM mock_service WHERE name=?1", [name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).optional()? {
        return Ok((id, port));
    }
    let mut port = want_port.unwrap_or_else(|| { let m: Option<i64> = db.query_row("SELECT MAX(port) FROM mock_service", [], |r| r.get(0)).ok().flatten(); m.map(|x| x + 1).unwrap_or(start) });
    if want_port.is_none() && port == 0 { port = start; }
    let id = new_id("msv");
    db.execute("INSERT INTO mock_service(id,name,port,base_path) VALUES(?1,?2,?3,'')", params![id, name, port])?;
    Ok((id, port))
}

fn upsert_mock_route(db: &Connection, service_id: &str, mr: &Value) -> Res<String> {
    let method = mr["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
    let path = mr["path"].as_str().unwrap_or("/");
    let key = mock::conflict_key(&method, path);
    let mut st = db.prepare("SELECT id,method,path FROM mock_route WHERE service_id=?1")?;
    let existing: Option<String> = st
        .query_map([service_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .filter_map(|x| x.ok())
        .find(|(_, m, p)| mock::conflict_key(m, p) == key)
        .map(|(id, _, _)| id);
    let mut route = json!({"method": method, "path": path, "name": mr["name"], "description": mr["description"], "source_ref": mr["source_ref"]});
    if let Some(id) = &existing {
        let preset: String = db.query_row("SELECT chaos_preset FROM mock_route WHERE id=?1", [id], |r| r.get(0)).unwrap_or("normal".into());
        route["id"] = json!(id);
        route["chaos_preset"] = json!(preset);
    }
    let rid = mock::save_route(db, service_id, &route)?["id"].as_str().unwrap_or("").to_string();
    // generated rules are identified by name prefix `gen:`; user rules are untouched
    db.execute("DELETE FROM mock_rule WHERE route_id=?1 AND name LIKE 'gen:%'", [&rid])?;
    let mut ord: i64 = db.query_row("SELECT COALESCE(MAX(ord),0) FROM mock_rule WHERE route_id=?1", [&rid], |r| r.get(0))?;
    for r in mr["rules"].as_array().cloned().unwrap_or_default() {
        ord += 1;
        let mut rule = r.clone();
        rule["name"] = json!(format!("gen:{}", r["name"].as_str().unwrap_or("rule")));
        rule["ord"] = json!(ord);
        mock_save_rule(db, &rid, &rule)?;
    }
    Ok(rid)
}

fn mock_save_rule(db: &Connection, route_id: &str, r: &Value) -> Res<()> {
    let id = new_id("rule");
    db.execute(
        "INSERT INTO mock_rule(id,route_id,ord,name,logic,conditions_json,status,headers_json,body) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![id, route_id, r["ord"].as_i64().unwrap_or(0), r["name"].as_str().unwrap_or(""), r["logic"].as_str().unwrap_or("AND"), r["conditions"].to_string(), r["status"].as_i64().unwrap_or(200), r["headers"].to_string(), r["body"].as_str().unwrap_or("")],
    )?;
    Ok(())
}

pub async fn apply(core: &Arc<Core>, p: &Value) -> Res<Value> {
    if b(p, "confirmed") != Some(true) {
        return Err(AppError::confirm("collection.applyBundle requires `confirmed: true`"));
    }
    let bundle_id = req_s(p, "bundle_id")?;
    let draft: Value = {
        let db = core.db.lock();
        let t: String = db.query_row("SELECT payload_json FROM import_bundle WHERE id=?1", [bundle_id], |r| r.get(0)).map_err(|_| AppError::not_found("bundle not found"))?;
        serde_json::from_str(&t)?
    };
    let selected: Option<Vec<String>> = p.get("selected").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
    let merge_mode = s(p, "merge_mode").or(draft["merge_mode"].as_str()).unwrap_or("smart").to_string();
    let auto_chain = b(p, "auto_token_chain").unwrap_or(draft["auto_token_chain"].as_bool().unwrap_or(false));
    let want_apis = draft["outputs"]["apis"].as_bool().unwrap_or(true);
    let want_mock = draft["outputs"]["mock"].as_bool().unwrap_or(true);
    let title = draft["title"].as_str().unwrap_or("Imported APIs").to_string();
    let folder_name = draft["folder_name"].as_str().unwrap_or(&title).to_string();
    let start_port = core.setting_i64("net.mock_start_port");
    let mut created = vec![];
    let mut merged = vec![];
    let mut skipped = vec![];
    let mut route_ids = vec![];
    let mut service_id = String::new();
    let mut port = 0i64;
    let mut env_id = String::new();
    let mut base_url = String::new();
    {
        let db = core.db.lock();
        db.execute_batch("BEGIN IMMEDIATE")?;
        let r: Res<()> = (|| {
            let folder_id: Option<String> = if want_apis {
                let existing: Option<String> = db.query_row("SELECT id FROM folder WHERE name=?1 AND parent_id IS NULL", [&folder_name], |r| r.get(0)).optional()?;
                Some(match existing {
                    Some(id) => id,
                    None => requests::save_folder(&db, &json!({"name": folder_name, "description": format!("Generated from {}", draft["origin"].as_str().unwrap_or("import"))}))?["id"].as_str().unwrap_or("").to_string(),
                })
            } else {
                None
            };
            if want_mock {
                let (sid, pt) = ensure_service(&db, start_port, &title, draft["mock_port"].as_i64())?;
                service_id = sid;
                port = pt;
            }
            for item in draft["items"].as_array().cloned().unwrap_or_default() {
                let key = item["op_key"].as_str().unwrap_or("").to_string();
                if let Some(sel) = &selected {
                    if !sel.contains(&key) {
                        skipped.push(key);
                        continue;
                    }
                } else if item["selected"].as_bool() == Some(false) {
                    skipped.push(key);
                    continue;
                }
                let existing = if merge_mode == "new_folder" || !want_apis { None } else { existing_in_folder(&db, &folder_name, &key) };
                if merge_mode == "add_only" && existing.is_some() {
                    skipped.push(key.clone());
                    continue;
                }
                let mut route_id: Option<String> = None;
                if want_mock && !item["mock_route"].is_null() {
                    route_id = Some(upsert_mock_route(&db, &service_id, &item["mock_route"])?);
                    route_ids.push(route_id.clone().unwrap());
                }
                if want_apis && !item["request"].is_null() {
                    let mut generated: RequestDef = serde_json::from_value(item["request"].clone())?;
                    generated.folder_id = folder_id.clone();
                    if !auto_chain {
                        generated.extract.retain(|e| e.id != "gen-token");
                    }
                    match existing {
                        Some((old, _)) => {
                            let mut m = merge_request(&old, &generated);
                            if let Some(r) = &route_id {
                                m.mock_route_id = Some(r.clone());
                            }
                            let saved = requests::save_request(&db, m)?;
                            db.execute("UPDATE request_item SET op_sig=?1 WHERE id=?2", params![item["sig"].as_str().unwrap_or(""), saved.id])?;
                            merged.push(saved.id);
                        }
                        None => {
                            generated.mock_route_id = route_id.clone();
                            generated.id = String::new();
                            let saved = requests::save_request(&db, generated)?;
                            db.execute("UPDATE request_item SET op_sig=?1 WHERE id=?2", params![item["sig"].as_str().unwrap_or(""), saved.id])?;
                            created.push(saved.id);
                        }
                    }
                }
            }
            // environment
            let env_name = if want_mock { format!("{} (Mock)", title) } else { format!("{} (spec)", title) };
            base_url = if want_mock { format!("http://127.0.0.1:{}", port) } else { s(p, "base_url").or(draft["base_url"].as_str()).unwrap_or("").to_string() };
            let existing_env: Option<String> = db.query_row("SELECT id FROM environment WHERE name=?1", [&env_name], |r| r.get(0)).optional()?;
            env_id = match existing_env {
                Some(id) => id,
                None => {
                    let e = requests::save_env(&db, &json!({"name": env_name, "vars": [{"key": "baseUrl", "value": base_url, "secret": false}, {"key": "token", "value": "", "secret": false}]}))?;
                    e["id"].as_str().unwrap_or("").to_string()
                }
            };
            if want_mock {
                // keep baseUrl in sync with the (possibly newly assigned) port
                requests::set_env_var(&db, &env_id, "baseUrl", &base_url)?;
            }
            let active: i64 = db.query_row("SELECT count(*) FROM environment WHERE is_active=1", [], |r| r.get(0))?;
            if active == 0 || b(p, "activate_env").unwrap_or(true) {
                requests::set_active_env(&db, &env_id)?;
            }
            Ok(())
        })();
        match r {
            Ok(()) => db.execute_batch("COMMIT")?,
            Err(e) => {
                let _ = db.execute_batch("ROLLBACK");
                return Err(e);
            }
        }
        db.execute("UPDATE import_bundle SET payload_json=json_set(payload_json,'$.applied',1) WHERE id=?1", [bundle_id])?;
    }
    if want_mock && !service_id.is_empty() {
        mock::reload(core, &service_id);
    }
    let mut started = Value::Null;
    if want_mock && b(p, "start_mock").unwrap_or(false) && !service_id.is_empty() {
        started = mock::start(core, &service_id).await?;
        if let Some(act) = started["port"].as_u64() {
            if act as i64 != port {
                port = act as i64;
                let db = core.db.lock();
                requests::set_env_var(&db, &env_id, "baseUrl", &format!("http://127.0.0.1:{}", act))?;
            }
        }
    }
    Ok(json!({"created": created, "merged": merged, "skipped": skipped, "route_ids": route_ids, "service_id": service_id, "port": port, "env_id": env_id,
        "folder_name": folder_name, "mock": started, "summary": {"created": created.len(), "merged": merged.len(), "skipped": skipped.len()}}))
}
