//! Folders, requests and environments (CRUD with keyring-backed secrets).
use super::model::*;
use super::redact::MASK;
use super::secrets;
use super::util::*;
use super::Core;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const REQ_COLS: &str = "id,folder_id,name,method,url,params_json,headers_json,auth_json,body_json,assertions_json,extract_json,mock_route_id,op_key,description,source_ref,anomaly_cases_json,stress_config_json";

fn j<T: serde::de::DeserializeOwned + Default>(s: String) -> T {
    serde_json::from_str(&s).unwrap_or_default()
}

pub fn row_to_request(r: &rusqlite::Row) -> rusqlite::Result<RequestDef> {
    let auth_s: String = r.get(7)?;
    let body_s: String = r.get(8)?;
    Ok(RequestDef {
        id: r.get(0)?,
        folder_id: r.get(1)?,
        name: r.get(2)?,
        method: r.get(3)?,
        url: r.get(4)?,
        params: j(r.get(5)?),
        headers: j(r.get(6)?),
        auth: serde_json::from_str(&auth_s).unwrap_or_default(),
        body: serde_json::from_str(&body_s).unwrap_or_default(),
        assertions: j(r.get(9)?),
        extract: j(r.get(10)?),
        mock_route_id: r.get(11)?,
        op_key: r.get(12)?,
        description: r.get(13)?,
        source_ref: r.get(14)?,
        anomaly_cases: j(r.get(15)?),
        stress_config: serde_json::from_str::<Value>(&r.get::<_, String>(16)?).ok().filter(|v| v.is_object()).unwrap_or(json!({})),
    })
}

pub fn load_request(c: &Connection, id: &str) -> Res<RequestDef> {
    c.query_row(&format!("SELECT {} FROM request_item WHERE id=?1", REQ_COLS), [id], row_to_request)
        .optional()?
        .ok_or_else(|| AppError::not_found(format!("request `{}` not found", id)))
}

pub fn list_requests(c: &Connection) -> Res<Vec<RequestDef>> {
    let mut st = c.prepare(&format!("SELECT {} FROM request_item ORDER BY sort, created_at, rowid", REQ_COLS))?;
    let rows = st.query_map([], row_to_request)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Replaces secret-looking auth values with a mask for transport to the UI.
pub fn mask_auth(a: &AuthDef) -> AuthDef {
    let m = |v: &str| if secrets::is_ref(v) { MASK.to_string() } else { v.to_string() };
    AuthDef { token: m(&a.token), value: m(&a.value), password: m(&a.password), ..a.clone() }
}

pub fn to_ui(r: &RequestDef) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(json!({}));
    v["auth"] = serde_json::to_value(mask_auth(&r.auth)).unwrap_or(json!({}));
    v
}

fn keep_or_store(account: &str, incoming: &str, existing: &str) -> Res<String> {
    if incoming == MASK {
        return Ok(existing.to_string());
    }
    if incoming.is_empty() && secrets::is_ref(existing) {
        secrets::delete(existing.trim_start_matches(secrets::REF_PREFIX));
        return Ok(String::new());
    }
    secrets::store_if_literal(account, incoming)
}

pub fn save_request(c: &Connection, mut r: RequestDef) -> Res<RequestDef> {
    if r.id.is_empty() {
        r.id = new_id("req");
    }
    if r.method.is_empty() {
        r.method = "GET".into();
    }
    r.method = r.method.to_ascii_uppercase();
    if !r.stress_config.is_object() {
        r.stress_config = json!({});
    }
    if r.name.trim().is_empty() {
        r.name = format!("{} {}", r.method, r.url);
    }
    let existing = load_request(c, &r.id).ok();
    let old_auth = existing.as_ref().map(|e| e.auth.clone()).unwrap_or_default();
    r.auth.token = keep_or_store(&format!("req/{}/auth.token", r.id), &r.auth.token, &old_auth.token)?;
    r.auth.value = keep_or_store(&format!("req/{}/auth.value", r.id), &r.auth.value, &old_auth.value)?;
    r.auth.password = keep_or_store(&format!("req/{}/auth.password", r.id), &r.auth.password, &old_auth.password)?;
    if r.op_key.is_empty() {
        r.op_key = super::model::op_key(&r.method, &path_of(&r.url));
    }
    let sort: i64 = c.query_row("SELECT COALESCE(MAX(sort),0)+1 FROM request_item", [], |x| x.get(0))?;
    c.execute(
        "INSERT INTO request_item(id,folder_id,name,method,url,params_json,headers_json,auth_json,body_json,assertions_json,extract_json,mock_route_id,op_key,description,source_ref,anomaly_cases_json,stress_config_json,sort)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
         ON CONFLICT(id) DO UPDATE SET folder_id=excluded.folder_id,name=excluded.name,method=excluded.method,url=excluded.url,
           params_json=excluded.params_json,headers_json=excluded.headers_json,auth_json=excluded.auth_json,body_json=excluded.body_json,
           assertions_json=excluded.assertions_json,extract_json=excluded.extract_json,mock_route_id=excluded.mock_route_id,op_key=excluded.op_key,
           description=excluded.description,source_ref=excluded.source_ref,anomaly_cases_json=excluded.anomaly_cases_json,
           stress_config_json=excluded.stress_config_json,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        params![
            r.id, r.folder_id, r.name, r.method, r.url,
            serde_json::to_string(&r.params)?, serde_json::to_string(&r.headers)?,
            serde_json::to_string(&r.auth)?, serde_json::to_string(&r.body)?,
            serde_json::to_string(&r.assertions)?, serde_json::to_string(&r.extract)?,
            r.mock_route_id, r.op_key, r.description, r.source_ref,
            serde_json::to_string(&r.anomaly_cases)?, serde_json::to_string(&r.stress_config)?, sort
        ],
    )?;
    load_request(c, &r.id)
}

/// Path portion of a URL template, keeping `{{var}}` placeholders out of the way.
pub fn path_of(url: &str) -> String {
    let mut u = url.trim().to_string();
    if let Some(rest) = u.strip_prefix("{{baseUrl}}") {
        u = rest.to_string();
    } else if let Some(i) = u.find("://") {
        let after = &u[i + 3..];
        u = match after.find('/') {
            Some(p) => after[p..].to_string(),
            None => "/".to_string(),
        };
    }
    if let Some((a, _)) = u.split_once('?') {
        u = a.to_string();
    }
    if u.is_empty() {
        "/".into()
    } else {
        u
    }
}

pub fn folders(c: &Connection) -> Res<Vec<Value>> {
    let mut st = c.prepare("SELECT id,parent_id,name,description,headers_json,sort FROM folder ORDER BY sort,created_at,rowid")?;
    let rows = st.query_map([], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?, "parent_id": r.get::<_, Option<String>>(1)?, "name": r.get::<_, String>(2)?,
            "description": r.get::<_, String>(3)?,
            "headers": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or(json!([])),
            "sort": r.get::<_, i64>(5)?
        }))
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn save_folder(c: &Connection, f: &Value) -> Res<Value> {
    let id = s(f, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("fld"));
    let name = s(f, "name").unwrap_or("New folder").to_string();
    let sort: i64 = c.query_row("SELECT COALESCE(MAX(sort),0)+1 FROM folder", [], |x| x.get(0))?;
    c.execute(
        "INSERT INTO folder(id,parent_id,name,description,headers_json,sort) VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(id) DO UPDATE SET parent_id=excluded.parent_id,name=excluded.name,description=excluded.description,headers_json=excluded.headers_json",
        params![id, s(f, "parent_id").filter(|x| !x.is_empty()), name, s(f, "description").unwrap_or(""), f.get("headers").map(|h| h.to_string()).unwrap_or("[]".into()), sort],
    )?;
    Ok(json!({"id": id, "name": name}))
}

/// Inherited headers for a request: ancestors' folder headers (outermost first).
pub fn inherited_folder_headers(c: &Connection, folder_id: Option<&str>) -> Vec<KV> {
    let mut chain: Vec<Vec<KV>> = vec![];
    let mut cur = folder_id.map(String::from);
    let mut guard = 0;
    while let Some(id) = cur {
        guard += 1;
        if guard > 20 {
            break;
        }
        let row: Option<(Option<String>, String)> =
            c.query_row("SELECT parent_id,headers_json FROM folder WHERE id=?1", [&id], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten();
        match row {
            Some((p, h)) => {
                chain.push(serde_json::from_str(&h).unwrap_or_default());
                cur = p;
            }
            None => break,
        }
    }
    chain.into_iter().rev().flatten().collect()
}

// ---------------- environments ----------------

pub fn list_envs(c: &Connection) -> Res<Vec<Value>> {
    let mut st = c.prepare("SELECT id,name,vars_json,is_active FROM environment ORDER BY rowid")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))?;
    let mut out = vec![];
    for r in rows {
        let (id, name, vj, act) = r?;
        let mut body: Value = serde_json::from_str(&vj).unwrap_or(json!({"vars":[],"headers":[]}));
        if let Some(vars) = body.get_mut("vars").and_then(|v| v.as_array_mut()) {
            for v in vars {
                if v.get("secret").and_then(|x| x.as_bool()).unwrap_or(false) {
                    v["value"] = json!(MASK);
                }
            }
        }
        out.push(json!({"id": id, "name": name, "vars": body["vars"], "headers": body["headers"], "is_active": act == 1}));
    }
    Ok(out)
}

pub fn save_env(c: &Connection, e: &Value) -> Res<Value> {
    let id = s(e, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("env"));
    let name = s(e, "name").unwrap_or("Environment").to_string();
    let old: Value = c
        .query_row("SELECT vars_json FROM environment WHERE id=?1", [&id], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({"vars":[],"headers":[]}));
    let mut vars_out = vec![];
    for v in arr(e, "vars") {
        let key = s(v, "key").unwrap_or("").trim().to_string();
        if key.is_empty() {
            continue;
        }
        let secret = b(v, "secret").unwrap_or(false);
        let mut value = s(v, "value").unwrap_or("").to_string();
        if secret {
            let old_stored = old["vars"].as_array().and_then(|a| a.iter().find(|x| x["key"] == key.as_str())).and_then(|x| x["value"].as_str()).unwrap_or("").to_string();
            value = keep_or_store(&format!("env/{}/{}", id, key), &value, &old_stored)?;
            if value.is_empty() {
                value = String::new();
            } else if !secrets::is_ref(&value) {
                // value was a `{{var}}` reference; keep as is
            }
        }
        vars_out.push(json!({"key": key, "value": value, "secret": secret}));
    }
    let headers = e.get("headers").cloned().unwrap_or(json!([]));
    let blob = json!({"vars": vars_out, "headers": headers});
    let active = b(e, "is_active").unwrap_or(false);
    let n: i64 = c.query_row("SELECT count(*) FROM environment", [], |r| r.get(0))?;
    c.execute(
        "INSERT INTO environment(id,name,vars_json,is_active) VALUES(?1,?2,?3,?4)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, vars_json=excluded.vars_json",
        params![id, name, blob.to_string(), if n == 0 { 1 } else { 0 }],
    )?;
    if active {
        set_active_env(c, &id)?;
    }
    Ok(json!({"id": id}))
}

pub fn set_active_env(c: &Connection, id: &str) -> Res<()> {
    c.execute("UPDATE environment SET is_active=0", [])?;
    let n = c.execute("UPDATE environment SET is_active=1 WHERE id=?1", [id])?;
    if n == 0 {
        return Err(AppError::not_found("environment not found"));
    }
    Ok(())
}

pub fn delete_env(c: &Connection, id: &str) -> Res<()> {
    let vars: Value = c
        .query_row("SELECT vars_json FROM environment WHERE id=?1", [id], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({}));
    if let Some(a) = vars["vars"].as_array() {
        for v in a {
            if let Some(val) = v["value"].as_str() {
                if let Some(acc) = val.strip_prefix(secrets::REF_PREFIX) {
                    secrets::delete(acc);
                }
            }
        }
    }
    c.execute("DELETE FROM environment WHERE id=?1", [id])?;
    Ok(())
}

pub struct ResolvedEnv {
    pub id: String,
    pub vars: std::collections::HashMap<String, String>,
    pub headers: Vec<KV>,
    pub secret_values: Vec<String>,
}

pub fn resolve_env(c: &Connection, env_id: Option<&str>) -> ResolvedEnv {
    let row: Option<(String, String)> = match env_id {
        Some(id) if !id.is_empty() => c.query_row("SELECT id,vars_json FROM environment WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten(),
        _ => c.query_row("SELECT id,vars_json FROM environment WHERE is_active=1 LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional().ok().flatten(),
    };
    let mut out = ResolvedEnv { id: String::new(), vars: Default::default(), headers: vec![], secret_values: vec![] };
    if let Some((id, vj)) = row {
        out.id = id;
        let body: Value = serde_json::from_str(&vj).unwrap_or(json!({}));
        if let Some(a) = body["vars"].as_array() {
            for v in a {
                let key = v["key"].as_str().unwrap_or("").to_string();
                let stored = v["value"].as_str().unwrap_or("");
                let val = secrets::resolve(stored);
                if v["secret"].as_bool().unwrap_or(false) && !val.is_empty() {
                    out.secret_values.push(val.clone());
                }
                out.vars.insert(key, val);
            }
        }
        out.headers = serde_json::from_value(body["headers"].clone()).unwrap_or_default();
    }
    out
}

/// Writes (or overwrites) one variable in an environment, secret-looking names go to keyring.
pub fn set_env_var(c: &Connection, env_id: &str, key: &str, value: &str) -> Res<()> {
    let vj: String = c.query_row("SELECT vars_json FROM environment WHERE id=?1", [env_id], |r| r.get(0))?;
    let mut body: Value = serde_json::from_str(&vj).unwrap_or(json!({"vars":[],"headers":[]}));
    let secret = super::redact::is_sensitive_key(key);
    let stored = if secret { secrets::store_if_literal(&format!("env/{}/{}", env_id, key), value)? } else { value.to_string() };
    let vars = body["vars"].as_array_mut().ok_or_else(|| AppError::internal("bad env json"))?;
    if let Some(v) = vars.iter_mut().find(|v| v["key"] == key) {
        v["value"] = json!(stored);
        v["secret"] = json!(secret);
    } else {
        vars.push(json!({"key": key, "value": stored, "secret": secret}));
    }
    c.execute("UPDATE environment SET vars_json=?1 WHERE id=?2", params![body.to_string(), env_id])?;
    Ok(())
}

pub fn dispatch(core: &Core, action: &str, p: &Value) -> Res<Value> {
    let db = core.db.lock();
    match action {
        "collection.list" => {
            let reqs: Vec<Value> = list_requests(&db)?.iter().map(to_ui).collect();
            Ok(json!({"folders": folders(&db)?, "requests": reqs}))
        }
        "collection.getRequest" => Ok(to_ui(&load_request(&db, req_s(p, "id")?)?)),
        "collection.saveRequest" => {
            let r: RequestDef = serde_json::from_value(p.get("request").cloned().unwrap_or(Value::Null))?;
            Ok(to_ui(&save_request(&db, r)?))
        }
        "collection.deleteRequest" => {
            let id = req_s(p, "id")?;
            db.execute("DELETE FROM request_item WHERE id=?1", [id])?;
            Ok(json!({"deleted": id}))
        }
        "collection.saveFolder" => save_folder(&db, p.get("folder").unwrap_or(p)),
        "collection.deleteFolder" => {
            let id = req_s(p, "id")?;
            db.execute("DELETE FROM request_item WHERE folder_id=?1", [id])?;
            db.execute("DELETE FROM folder WHERE id=?1", [id])?;
            Ok(json!({"deleted": id}))
        }
        "env.list" => Ok(json!({"environments": list_envs(&db)?})),
        "env.save" => save_env(&db, p.get("env").unwrap_or(p)),
        "env.setActive" => {
            set_active_env(&db, req_s(p, "id")?)?;
            Ok(json!({"ok": true}))
        }
        "env.delete" => {
            delete_env(&db, req_s(p, "id")?)?;
            Ok(json!({"ok": true}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}
