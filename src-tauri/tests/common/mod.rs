#![allow(dead_code)]
use apistein_lib::core::{Core, Emitter};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

pub fn emitter() -> Emitter {
    Arc::new(|_e: &str, _p: Value| {})
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join(name)
}

pub async fn d(core: &Arc<Core>, action: &str, payload: Value) -> Value {
    match core.dispatch(action, payload).await {
        Ok(v) => v,
        Err(e) => panic!("{} failed: {} {}", action, e.code, e.message),
    }
}

pub fn new_core() -> (tempfile::TempDir, Arc<Core>) {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(dir.path().join("data"), emitter()).unwrap();
    (dir, core)
}

/// Creates a Mock service on a free port and returns (service_id, port).
pub async fn mock_service(core: &Arc<Core>, name: &str) -> (String, u16) {
    let port = free_port();
    let r = d(core, "mock.saveService", json!({"service": {"name": name, "port": port}})).await;
    (r["id"].as_str().unwrap().to_string(), port)
}

pub async fn route(core: &Arc<Core>, sid: &str, method: &str, path: &str, rules: Vec<Value>) -> String {
    let r = d(core, "mock.saveRoute", json!({"service_id": sid, "route": {"method": method, "path": path, "name": format!("{} {}", method, path)}})).await;
    let rid = r["id"].as_str().unwrap().to_string();
    for (i, rule) in rules.into_iter().enumerate() {
        let mut rule = rule;
        rule["ord"] = json!(i + 1);
        d(core, "mock.saveRule", json!({"route_id": rid, "rule": rule})).await;
    }
    rid
}

pub fn rule(status: i64, body: &str) -> Value {
    json!({"name": format!("rule-{}", status), "status": status, "body": body, "conditions": []})
}

pub async fn env_with_base(core: &Arc<Core>, port: u16) -> String {
    let e = d(core, "env.save", json!({"env": {"name": "Test env", "is_active": true, "vars": [{"key": "baseUrl", "value": format!("http://127.0.0.1:{}", port), "secret": false}]}})).await;
    e["id"].as_str().unwrap().to_string()
}

pub async fn save_request(core: &Arc<Core>, req: Value) -> String {
    let r = d(core, "collection.saveRequest", json!({"request": req})).await;
    r["id"].as_str().unwrap().to_string()
}
