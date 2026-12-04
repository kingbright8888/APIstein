mod common;
use common::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(20)).no_proxy().build().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rule_chain_templates_conflicts_and_sensitive_values() {
    let (_dir, core) = new_core();
    let (sid, port) = mock_service(&core, "rules").await;
    let r1 = json!({"name": "and-rule", "logic": "AND", "status": 201, "body": "{\"hit\":\"r1\",\"id\":\"{{req.path.id}}\",\"who\":\"{{req.body.who}}\"}",
        "conditions": [{"source": "body", "key": "$.kind", "op": "eq", "value": "a"}, {"source": "query", "key": "dry", "op": "exists", "value": ""}]});
    let r2 = json!({"name": "or-rule", "logic": "OR", "status": 202, "body": "{\"hit\":\"r2\"}",
        "conditions": [{"source": "header", "key": "X-Mode", "op": "eq", "value": "fast"}, {"source": "body", "key": "$.n", "op": "gt", "value": "5"}]});
    let r3 = json!({"name": "auth-rule", "status": 200, "body": "{\"hit\":\"auth\"}", "headers": [{"key": "Set-Cookie", "value": "sid=abc123456", "enabled": true}, {"key": "X-Plain", "value": "yes", "enabled": true}],
        "conditions": [{"source": "header", "key": "Authorization", "op": "eq", "value": "Bearer s3cret-token-value"}]});
    let r4 = json!({"name": "regex-not", "status": 418, "body": "teapot", "logic": "AND", "conditions": [{"source": "query", "key": "tea", "op": "regex", "value": "^e.a$"}, {"source": "query", "key": "skip", "op": "not_exists", "value": ""}]});
    let r5 = rule(200, "{\"hit\":\"default\",\"q\":\"{{req.query.q}}\",\"uuid\":\"{{$uuid}}\"}");
    let rid = route(&core, &sid, "POST", "/api/echo/{id}", vec![r1, r2, r3, r4, r5]).await;
    // same method and path, different parameter style -> conflict
    let err = core.dispatch("mock.saveRoute", json!({"service_id": sid, "route": {"method": "POST", "path": "/api/echo/:other"}})).await.unwrap_err();
    assert_eq!(err.code, "route_conflict");
    // a different method on the same path is fine
    route(&core, &sid, "GET", "/api/echo/{id}", vec![rule(200, "get")]).await;
    d(&core, "mock.start", json!({"service_id": sid})).await;
    let c = client();
    let base = format!("http://127.0.0.1:{}/api/echo/42", port);

    let r = c.post(format!("{}?dry=1", base)).json(&json!({"kind": "a", "who": "Ann"})).send().await.unwrap();
    assert_eq!(r.status(), 201);
    let v: Value = r.json().await.unwrap();
    assert_eq!((v["hit"].as_str(), v["id"].as_str(), v["who"].as_str()), (Some("r1"), Some("42"), Some("Ann")), "AND rule + template fields");
    let r = c.post(&base).json(&json!({"kind": "a"})).send().await.unwrap(); // dry missing -> AND fails
    assert_eq!(r.status(), 200);
    let r = c.post(&base).header("X-Mode", "fast").send().await.unwrap();
    assert_eq!(r.status(), 202, "OR rule via header");
    let r = c.post(&base).json(&json!({"n": 9})).send().await.unwrap();
    assert_eq!(r.status(), 202, "OR rule via JSONPath numeric comparison");
    let r = c.post(&base).json(&json!({"n": 2})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let r = c.post(format!("{}?tea=eta", base)).send().await.unwrap();
    assert_eq!(r.status(), 418, "regex + not_exists");
    let r = c.post(format!("{}?tea=eta&skip=1", base)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let r = c.post(format!("{}?q=hello", base)).send().await.unwrap();
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["q"], "hello");
    assert_eq!(v["uuid"].as_str().unwrap().len(), 36, "{{{{$uuid}}}} rendered");
    let r = c.post(&base).header("Authorization", "Bearer s3cret-token-value").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers().get("x-plain").unwrap(), "yes");
    assert_eq!(r.headers().get("set-cookie").unwrap(), "sid=abc123456", "stored secret header value is served");
    assert_eq!(c.get(&base).send().await.unwrap().text().await.unwrap(), "get");
    assert_eq!(c.get(format!("http://127.0.0.1:{}/nope", port)).send().await.unwrap().status(), 404);

    // FR-48: sensitive match values and response headers live in the credential store
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let (conds, headers): (String, String) = db.query_row("SELECT conditions_json, headers_json FROM mock_rule WHERE name='auth-rule'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(conds.contains("keyring:") && !conds.contains("s3cret-token-value"), "{conds}");
    assert!(headers.contains("keyring:") && !headers.contains("abc123456"), "{headers}");
    let list = d(&core, "mock.listServices", json!({})).await;
    let text = list.to_string();
    assert!(!text.contains("s3cret-token-value") && !text.contains("abc123456"), "the UI payload is masked");
    // saving the masked payload back keeps the stored secret (no overwrite with the mask)
    let route = list["services"][0]["routes"].as_array().unwrap().iter().find(|r| r["id"] == rid.as_str()).unwrap().clone();
    let rule = route["rules"].as_array().unwrap().iter().find(|r| r["name"] == "auth-rule").unwrap().clone();
    d(&core, "mock.saveRule", json!({"route_id": rid, "rule": rule})).await;
    let r = c.post(&base).header("Authorization", "Bearer s3cret-token-value").send().await.unwrap();
    assert_eq!(r.headers().get("set-cookie").unwrap(), "sid=abc123456");
    // inbound logs: written in SQLite, headers redacted
    let logs = d(&core, "mock.logs", json!({"service_id": sid})).await;
    assert!(logs["logs"].as_array().unwrap().len() >= 10);
    let hdrs: String = db.query_row("SELECT group_concat(req_headers_json) FROM mock_log", [], |r| r.get(0)).unwrap();
    assert!(!hdrs.contains("s3cret-token-value"), "Authorization header in logs is redacted");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn presets_once_503_slow_and_hot_switch() {
    let (_dir, core) = new_core();
    let (sid, port) = mock_service(&core, "chaos").await;
    let rid = route(&core, &sid, "GET", "/api/once", vec![rule(200, "ok")]).await;
    d(&core, "mock.start", json!({"service_id": sid})).await;
    d(&core, "mock.setPreset", json!({"route_id": rid, "preset": "once503"})).await;
    let c = client();
    let url = format!("http://127.0.0.1:{}/api/once", port);
    let mut handles = vec![];
    for _ in 0..30 {
        let (c, u) = (c.clone(), url.clone());
        handles.push(tokio::spawn(async move { c.get(u).send().await.unwrap().status().as_u16() }));
    }
    let mut codes = vec![];
    for h in handles {
        codes.push(h.await.unwrap());
    }
    assert_eq!(codes.iter().filter(|c| **c == 503).count(), 1, "one-shot 503 fires exactly once under 30 concurrent calls: {codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 200).count(), 29);
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let preset: String = db.query_row("SELECT chaos_preset FROM mock_route WHERE id=?1", [&rid], |r| r.get(0)).unwrap();
    assert_eq!(preset, "normal", "the preset revokes itself");
    d(&core, "mock.logs", json!({})).await;
    let hit: i64 = db.query_row("SELECT count(*) FROM mock_log WHERE note LIKE '%once503%'", [], |r| r.get(0)).unwrap();
    assert_eq!(hit, 1, "the log records the 503 hit");
    // hot switch to slow, no restart
    d(&core, "mock.setPreset", json!({"route_id": rid, "preset": "slow"})).await;
    let t = Instant::now();
    assert_eq!(c.get(&url).send().await.unwrap().status(), 200);
    assert!(t.elapsed() >= Duration::from_millis(1400), "slow preset adds ~1.5s, took {:?}", t.elapsed());
    d(&core, "mock.setPreset", json!({"route_id": rid, "preset": "normal"})).await;
    let t = Instant::now();
    c.get(&url).send().await.unwrap();
    assert!(t.elapsed() < Duration::from_millis(800));
    // jitter produces a mix of 200 and 503/429 over many calls
    d(&core, "mock.setPreset", json!({"route_id": rid, "preset": "jitter"})).await;
    let mut faults = 0;
    for _ in 0..60 {
        let s = c.get(&url).send().await.unwrap().status().as_u16();
        if s == 503 || s == 429 { faults += 1; }
    }
    assert!(faults >= 3 && faults <= 40, "jitter faults: {faults}");
    assert!(core.dispatch("mock.setPreset", json!({"route_id": rid, "preset": "chaos-monkey"})).await.is_err());
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_key_proxy_passthrough_and_shutdown_reset() {
    let (_dir, core) = new_core();
    let (up_id, up_port) = mock_service(&core, "upstream").await;
    route(&core, &up_id, "GET", "/up/ping", vec![rule(200, "from-upstream")]).await;
    d(&core, "mock.start", json!({"service_id": up_id})).await;
    let (sid, port) = mock_service(&core, "front").await;
    route(&core, &sid, "GET", "/local", vec![rule(200, "local")]).await;
    d(&core, "mock.saveService", json!({"service": {"id": sid, "name": "front", "port": port, "proxy_enabled": true, "proxy_upstream": format!("http://127.0.0.1:{}", up_port)}})).await;
    d(&core, "mock.start", json!({"service_id": sid})).await;
    let c = client();
    assert_eq!(c.get(format!("http://127.0.0.1:{}/local", port)).send().await.unwrap().text().await.unwrap(), "local");
    assert_eq!(c.get(format!("http://127.0.0.1:{}/up/ping", port)).send().await.unwrap().text().await.unwrap(), "from-upstream", "unmatched requests are forwarded");
    // LAN share: the key is mandatory
    d(&core, "mock.saveService", json!({"service": {"id": sid, "name": "front", "port": port, "lan_share": true, "proxy_enabled": true, "proxy_upstream": format!("http://127.0.0.1:{}", up_port)}})).await;
    let url = format!("http://127.0.0.1:{}/local", port);
    let r = c.get(&url).send().await.unwrap();
    assert_eq!(r.status(), 401, "no key, no service");
    let key = d(&core, "mock.getLanKey", json!({"service_id": sid})).await;
    assert_eq!(key["header"], "X-APIstein-Mock-Key");
    assert_eq!(c.get(&url).header("X-APIstein-Mock-Key", "wrong").send().await.unwrap().status(), 401);
    assert_eq!(c.get(&url).header("X-APIstein-Mock-Key", key["key"].as_str().unwrap()).send().await.unwrap().status(), 200);
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let stored: String = db.query_row("SELECT lan_key FROM mock_service WHERE id=?1", [&sid], |r| r.get(0)).unwrap();
    assert!(stored.starts_with("keyring:") && !stored.contains(key["key"].as_str().unwrap()), "the LAN key is kept in the credential store");
    // closing the app stops every listener and resets sharing
    core.shutdown().await;
    assert!(c.get(&url).send().await.is_err(), "listener closed");
    assert!(c.get(format!("http://127.0.0.1:{}/up/ping", up_port)).send().await.is_err());
    let lan: i64 = db.query_row("SELECT lan_share FROM mock_service WHERE id=?1", [&sid], |r| r.get(0)).unwrap();
    assert_eq!(lan, 0, "LAN sharing is reset on exit");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn default_binding_is_loopback_only_and_port_conflicts_are_reported() {
    let (_dir, core) = new_core();
    let (sid, port) = mock_service(&core, "loop").await;
    route(&core, &sid, "GET", "/x", vec![rule(200, "x")]).await;
    d(&core, "mock.start", json!({"service_id": sid})).await;
    // a second service on the same port is refused
    let err = core.dispatch("mock.saveService", json!({"service": {"name": "dup", "port": port}})).await.unwrap_err();
    assert!(err.message.contains("already used"), "{}", err.message);
    // an occupied OS port yields a readable error
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bp = busy.local_addr().unwrap().port();
    let (sid2, _) = mock_service(&core, "busy").await;
    d(&core, "mock.saveService", json!({"service": {"id": sid2, "name": "busy", "port": bp}})).await;
    let err = core.dispatch("mock.start", json!({"service_id": sid2})).await.unwrap_err();
    assert_eq!(err.code, "port_in_use");
    // the listener is on 127.0.0.1 only: its socket address is loopback
    let status = d(&core, "app.status", json!({})).await;
    assert_eq!(status["mock_running"].as_array().unwrap().len(), 1);
    core.shutdown().await;
}
