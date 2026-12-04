//! Git-friendly plain-text export. Secrets, tokens, dataset contents and sensitive-column
//! datasets never leave SQLite / the credential store.
use super::redact::{self, REDACTED};
use super::requests;
use super::secrets;
use super::util::*;
use super::Core;
use serde_json::{json, Value};
use std::path::Path;

fn slug(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let t = t.trim_matches('-').to_string();
    if t.is_empty() { "item".into() } else { t.chars().take(60).collect() }
}

fn scrub_value(v: &mut Value, secret_values: &[String]) {
    match v {
        Value::String(s) => {
            if secrets::is_ref(s) {
                *s = String::new();
            } else if !secret_values.is_empty() {
                *s = redact::redact_values(s, secret_values);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub_value(x, secret_values)),
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if (k == "token" || k == "password" || k == "value") && x.is_string() && !x.as_str().unwrap_or("").contains("{{") && k != "value" {
                    *x = Value::String(String::new());
                } else {
                    scrub_value(x, secret_values);
                }
            }
        }
        _ => {}
    }
}

fn write_json(dir: &Path, rel: &str, v: &Value) -> Res<()> {
    let p = dir.join(rel);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, serde_json::to_string_pretty(v)? + "\n")?;
    Ok(())
}

pub fn sync(core: &Core, dir: &Path) -> Res<Value> {
    if dir.as_os_str().is_empty() {
        return Err(AppError::bad("set a Git sync directory first (Settings > History & Git)"));
    }
    std::fs::create_dir_all(dir)?;
    let mut written = 0;
    // every secret that could leak: resolved env secrets and auth secrets
    let mut leak: Vec<String> = vec![];
    let (reqs, folders, envs) = {
        let db = core.db.lock();
        let reqs = requests::list_requests(&db)?;
        let folders = requests::folders(&db)?;
        let mut envs = vec![];
        let mut st = db.prepare("SELECT id,name,vars_json FROM environment")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
            envs.push(r?);
        }
        (reqs, folders, envs)
    };
    for r in &reqs {
        for v in [&r.auth.token, &r.auth.value, &r.auth.password] {
            if secrets::is_ref(v) {
                let val = secrets::resolve(v);
                if val.len() >= 4 { leak.push(val); }
            }
        }
    }
    let mut env_files = vec![];
    for (_, name, vj) in &envs {
        let mut body: Value = serde_json::from_str(vj).unwrap_or(json!({}));
        if let Some(vars) = body["vars"].as_array_mut() {
            for v in vars.iter_mut() {
                if v["secret"].as_bool().unwrap_or(false) || redact::is_sensitive_key(v["key"].as_str().unwrap_or("")) {
                    let val = secrets::resolve(v["value"].as_str().unwrap_or(""));
                    if val.len() >= 4 { leak.push(val); }
                    v["value"] = json!("");
                    v["secret"] = json!(true);
                }
            }
        }
        if let Some(hs) = body["headers"].as_array_mut() {
            for h in hs.iter_mut() {
                if redact::is_sensitive_header(h["key"].as_str().unwrap_or(""), &[]) {
                    h["value"] = json!(REDACTED);
                }
            }
        }
        env_files.push((name.clone(), body));
    }
    for (name, body) in env_files {
        write_json(dir, &format!("environments/{}.json", slug(&name)), &body)?;
        written += 1;
    }
    for r in &reqs {
        let folder = folders.iter().find(|f| Some(f["id"].as_str().unwrap_or("")) == r.folder_id.as_deref()).and_then(|f| f["name"].as_str()).unwrap_or("ungrouped").to_string();
        let mut v = serde_json::to_value(r)?;
        v["auth"] = json!({"type": r.auth.kind, "token": if r.auth.token.contains("{{") { r.auth.token.clone() } else { String::new() }, "key": r.auth.key, "location": r.auth.location, "username": r.auth.username, "value": if r.auth.value.contains("{{") { r.auth.value.clone() } else { String::new() }, "password": if r.auth.password.contains("{{") { r.auth.password.clone() } else { String::new() }});
        // stress config keeps only the dataset id reference
        if let Some(sc) = v["stress_config"].as_object_mut() {
            sc.remove("pool_id");
        }
        scrub_value(&mut v, &leak);
        write_json(dir, &format!("collections/{}/{}-{}.json", slug(&folder), slug(&r.name), &r.id[r.id.len().saturating_sub(6)..]), &v)?;
        written += 1;
    }
    // Mock services
    let services = super::mock::list_services(core)?;
    for s in services["services"].as_array().cloned().unwrap_or_default() {
        let mut v = s.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("has_lan_key");
            o.remove("running");
            o.remove("active_port");
            o.insert("lan_share".into(), json!(false));
        }
        scrub_value(&mut v, &leak);
        // masked values from the credential store must not appear as text either
        let txt = serde_json::to_string_pretty(&v)?.replace(redact::MASK, "");
        let p = dir.join(format!("mocks/{}.json", slug(s["name"].as_str().unwrap_or("mock"))));
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, txt + "\n")?;
        written += 1;
    }
    // datasets: names only, contents and sensitive-column datasets stay local
    let ds: Vec<Value> = {
        let db = core.db.lock();
        let mut st = db.prepare("SELECT id,name,format,storage_mode,row_count,columns_json,sensitive_columns_json FROM test_dataset")?;
        let v = st.query_map([], |r| {
            let sens: Vec<String> = serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default();
            Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "format": r.get::<_, String>(2)?, "storage_mode": r.get::<_, String>(3)?, "row_count": r.get::<_, i64>(4)?, "has_sensitive_columns": !sens.is_empty(), "contents_synced": false}))
        })?.collect::<Result<_, _>>()?;
        v
    };
    write_json(dir, "datasets.json", &json!({"note": "dataset files are never synced", "datasets": ds}))?;
    written += 1;
    // memory
    if let Ok(m) = super::llm::memory_markdown(core) {
        let p = dir.join(".apistein");
        std::fs::create_dir_all(&p)?;
        std::fs::write(p.join("memory.md"), m)?;
        written += 1;
    }
    Ok(json!({"dir": dir.to_string_lossy(), "written": written, "excluded": ["dataset contents", "credentials", "tokens", "LAN keys"]}))
}
