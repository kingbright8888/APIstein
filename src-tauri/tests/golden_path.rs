//! First-batch flow with a real SQLite file, a real Axum Mock listener and real Reqwest calls:
//! import OpenAPI -> bundle -> start Mock -> send -> redacted history -> restart -> replay.
use apistein_lib::core::{Core, Emitter};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

fn emitter() -> Emitter {
    Arc::new(|_e: &str, _p: Value| {})
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join(name)
}

async fn d(core: &Arc<Core>, action: &str, payload: Value) -> Value {
    match core.dispatch(action, payload).await {
        Ok(v) => v,
        Err(e) => panic!("{} failed: {} {}", action, e.code, e.message),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn import_mock_send_history_restart_replay() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let port = free_port();
    let bundle_id;
    let create_id;
    let history_id;
    {
        let core = Core::open(data.clone(), emitter()).unwrap();
        // 1. import the local OpenAPI file (0 business requests)
        let parsed = d(&core, "ai.parseDoc", json!({"kind": "openapi_file", "content_or_path": fixture("orders.openapi.json").to_string_lossy()})).await;
        assert_eq!(parsed["business_requests_sent"], 0);
        let ops = parsed["operations"].as_array().unwrap().clone();
        assert_eq!(ops.len(), 5);
        // 2. choose interfaces, build the review draft (offline, zero token)
        let chosen: Vec<Value> = ops.iter().filter(|o| o["path"] != "/api/orders/{orderId}/cancel").cloned().collect();
        let draft = d(&core, "ai.importApiBundle", json!({"operations": chosen, "title": "Demo Orders API", "outputs": {"apis": true, "mock": true}, "merge_mode": "smart", "auto_token_chain": true, "mock_port": port})).await;
        assert_eq!(draft["summary"]["new"], 4);
        assert_eq!(draft["zero_token"], true);
        assert_eq!(draft["login_hint"]["token_path"], "$.data.accessToken");
        bundle_id = draft["id"].as_str().unwrap().to_string();
        // writing without confirmation is rejected
        let err = core.dispatch("collection.applyBundle", json!({"bundle_id": bundle_id})).await.unwrap_err();
        assert_eq!(err.code, "confirm_required");
        // 3. apply and start the Mock
        let applied = d(&core, "collection.applyBundle", json!({"bundle_id": bundle_id, "confirmed": true, "start_mock": true})).await;
        assert_eq!(applied["summary"]["created"], 4);
        assert_eq!(applied["mock"]["running"], true);
        assert_eq!(applied["port"].as_u64().unwrap() as u16, port);
        let coll = d(&core, "collection.list", json!({})).await;
        let reqs = coll["requests"].as_array().unwrap();
        assert_eq!(reqs.len(), 4);
        let create = reqs.iter().find(|r| r["name"] == "Create order").unwrap();
        create_id = create["id"].as_str().unwrap().to_string();
        assert!(create["url"].as_str().unwrap().starts_with("{{baseUrl}}/api/orders"));
        assert!(create["mock_route_id"].is_string(), "request is linked to its Mock route");
        assert!(create["anomaly_cases"].as_array().unwrap().len() > 5, "initial anomaly cases are generated");
        // 4. login (token chain) then create order with a bearer token
        let login = reqs.iter().find(|r| r["name"] == "Buyer login").unwrap();
        let r = d(&core, "http.send", json!({"request_id": login["id"]})).await;
        assert_eq!(r["status"], 200, "{r}");
        assert_eq!(r["extracted"][0]["var"], "token");
        let r = d(&core, "http.send", json!({"request_id": create_id})).await;
        assert_eq!(r["status"], 201, "{r}");
        assert_eq!(r["passed"], true, "{}", r["assertions"]);
        assert!(r["raw_request"].as_str().unwrap().contains("Authorization: [REDACTED]"));
        assert!(!r["raw_request"].as_str().unwrap().contains("demo-access-token-0001"));
        history_id = r["history_id"].as_str().unwrap().to_string();
        // 5. snapshot in SQLite is redacted
        let snap = d(&core, "history.get", json!({"id": history_id})).await;
        let hdrs = snap["req_headers"].as_array().unwrap();
        let auth = hdrs.iter().find(|h| h[0].as_str().unwrap().eq_ignore_ascii_case("authorization")).unwrap();
        assert_eq!(auth[1], "[REDACTED]");
        assert_eq!(snap["status"], 201);
        assert_eq!(snap["run_kind"], "debug");
        // the raw SQLite file never contains the token
        core.shutdown().await;
    }
    {
        let c = rusqlite::Connection::open(data.join("apistein.sqlite3")).unwrap();
        for (table, cols) in [("request_history", "req_headers_json||req_body||resp_headers_json||resp_body||url"), ("mock_log", "req_headers_json||req_body||path||query")] {
            let n: i64 = c.query_row(&format!("SELECT count(*) FROM {} WHERE ({}) LIKE '%demo-access-token-0001%'", table, cols), [], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "token must not appear in {}", table);
        }
        let n: i64 = c.query_row("SELECT count(*) FROM environment WHERE vars_json LIKE '%demo-access-token-0001%'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "secret env values live in the credential store, not SQLite");
    }
    // 6. application restart: the same data directory, a new Core
    {
        let core = Core::open(data.clone(), emitter()).unwrap();
        let snap = d(&core, "history.get", json!({"id": history_id})).await;
        assert_eq!(snap["status"], 201, "history survives restart");
        assert_eq!(snap["request_name"], "Create order");
        let list = d(&core, "history.list", json!({"kinds": ["debug"]})).await;
        assert!(list["items"].as_array().unwrap().iter().any(|i| i["id"] == history_id));
        // the Mock is not running after a restart; start it again and replay the stored snapshot
        let svc = d(&core, "mock.listServices", json!({})).await;
        assert_eq!(svc["services"][0]["running"], false);
        let sid = svc["services"][0]["id"].as_str().unwrap();
        d(&core, "mock.start", json!({"service_id": sid})).await;
        let replay = d(&core, "history.replay", json!({"id": history_id})).await;
        assert_eq!(replay["status"], 201, "{replay}");
        assert_eq!(replay["replay_of"], history_id);
        // the original snapshot is immutable
        let again = d(&core, "history.get", json!({"id": history_id})).await;
        assert_eq!(again["resp_body"], snap["resp_body"]);
        let n = d(&core, "history.list", json!({"request_id": create_id})).await;
        assert!(n["items"].as_array().unwrap().len() >= 2);
        // the Mock logged the inbound call (read from SQLite)
        let logs = d(&core, "mock.logs", json!({"service_id": sid})).await;
        assert!(logs["logs"].as_array().unwrap().iter().any(|l| l["path"] == "/api/orders" && l["status"] == 201));
        core.shutdown().await;
    }
}
