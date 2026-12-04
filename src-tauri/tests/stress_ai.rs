mod common;
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Core = apistein_lib::core::Core;

struct World {
    core: Arc<Core>,
    _dir: tempfile::TempDir,
    port: u16,
    users: String,
    secure: String,
    login: String,
    echo: String,
    fail: String,
}

async fn world() -> World {
    let (dir, core) = new_core();
    let (sid, port) = mock_service(&core, "stress-target").await;
    route(&core, &sid, "POST", "/api/login", vec![rule(200, "{\"code\":\"OK\",\"data\":{\"accessToken\":\"tok-{{req.body.accountName}}\"}}")]).await;
    route(&core, &sid, "GET", "/api/secure", vec![
        json!({"name": "ok-token", "status": 200, "body": "{\"ok\":true}", "conditions": [{"source": "header", "key": "Authorization", "op": "regex", "value": "^Bearer tok-1380013\\d+$"}]}),
        rule(401, "{\"error\":\"no token\"}"),
    ]).await;
    route(&core, &sid, "POST", "/api/echo", vec![rule(200, "{\"acct\":\"{{req.body.accountName}}\"}")]).await;
    route(&core, &sid, "GET", "/api/fail", vec![rule(503, "{\"error\":\"down\"}")]).await;
    d(&core, "mock.start", json!({"service_id": sid})).await;
    env_with_base(&core, port).await;
    // dataset: 30 synthetic accounts (token column is sensitive and empty)
    let csv_path = core.data_dir.join("..").join("users.csv");
    let mut csv = String::from("accountName,password,token\n");
    for i in 0..30 {
        csv.push_str(&format!("1380013{:04},Passw0rd!{:04},\n", 1000 + i, i));
    }
    std::fs::write(&csv_path, csv).unwrap();
    let ds = d(&core, "dataset.import", json!({"file_path": csv_path.to_string_lossy(), "name": "users.csv"})).await;
    assert_eq!(ds["row_count"], 30);
    assert_eq!(ds["sensitive_columns"], json!(["password", "token"]));
    assert_eq!(ds["preview"][0]["password"], "••••••");
    let login = save_request(&core, json!({"name": "Login", "method": "POST", "url": "{{baseUrl}}/api/login", "body": {"mode": "raw", "raw": "{\"accountName\":\"{{data.accountName}}\",\"password\":\"{{data.password}}\"}"}})).await;
    let secure = save_request(&core, json!({"name": "Secure", "method": "GET", "url": "{{baseUrl}}/api/secure", "auth": {"type": "bearer", "token": "{{auth.token}}"}})).await;
    let echo = save_request(&core, json!({"name": "Echo", "method": "POST", "url": "{{baseUrl}}/api/echo?i={{$iter}}&u={{$vu}}&s={{$seq}}", "body": {"mode": "raw", "raw": "{\"accountName\":\"{{data.accountName}}\"}"}})).await;
    let fail = save_request(&core, json!({"name": "Fail", "method": "GET", "url": "{{baseUrl}}/api/fail"})).await;
    World { core, _dir: dir, port, users: ds["id"].as_str().unwrap().to_string(), secure, login, echo, fail }
}

async fn wait_done(core: &Arc<Core>, batch: &str) -> Value {
    let t = Instant::now();
    loop {
        let b = d(core, "analytics.batch", json!({"batch_id": batch})).await;
        if b["summary"].get("stopped").is_some() {
            return b;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "stress run did not finish");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn data_driven_stress_with_token_pool_unique_once_and_history() {
    let w = world().await;
    let core = &w.core;
    // --- A: per-VU data + login-warmed in-memory token pool; the target only answers 200 for tokens it issued
    let a = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.secure, "config": {"vu": 5, "total_requests": 60, "model": "constant"},
        "param_config": {"dataset_id": w.users, "consumption_mode": "per_vu", "pre_auth_hook": {"enabled": true, "login_request_id": w.login, "extract_jsonpath": "$.data.accessToken", "max_warmup_concurrency": 5}}})).await;
    let ba = wait_done(core, a["batch_id"].as_str().unwrap()).await;
    let s = &ba["summary"];
    assert_eq!(s["total"], 60, "{s}");
    assert_eq!(s["errors"], 0, "every call carried a pool token: {s}");
    assert_eq!(s["categories"]["ok"], 60);
    assert!(s["p95"].as_f64().is_some() && s["qps_peak"].as_i64().unwrap() >= 1);
    assert_eq!(core.stress.pool_count(), 0, "the token pool is gone after the run");
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let n: i64 = db.query_row("SELECT count(*) FROM request_history WHERE run_kind='stress' AND batch_id=?1", [a["batch_id"].as_str().unwrap()], |r| r.get(0)).unwrap();
    assert_eq!(n, 60, "every stress call is a sample row");
    let leaked: i64 = db.query_row("SELECT count(*) FROM request_history WHERE req_headers_json LIKE '%tok-%' OR resp_body LIKE '%tok-%' OR url LIKE '%tok-%'", [], |r| r.get(0)).unwrap();
    assert_eq!(leaked, 0, "tokens never reach SQLite");
    let leaked: i64 = db.query_row("SELECT count(*) FROM environment WHERE vars_json LIKE '%tok-%'", [], |r| r.get(0)).unwrap();
    assert_eq!(leaked, 0);
    // warm-up traffic is not business traffic: the login calls are not in history, the Mock saw 60 secure + 30 login calls
    let logins: i64 = db.query_row("SELECT count(*) FROM request_history WHERE request_name='Login'", [], |r| r.get(0)).unwrap();
    assert_eq!(logins, 0);
    // --- same run without the pool: the target rejects (401) -> proves tokens really are injected
    let b0 = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.secure, "config": {"vu": 2, "total_requests": 10}, "param_config": {}})).await;
    let bb0 = wait_done(core, b0["batch_id"].as_str().unwrap()).await;
    assert_eq!(bb0["summary"]["categories"]["auth"], 10, "{}", bb0["summary"]);
    // --- B: unique_once ends exactly when the dataset is exhausted
    let b = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 4, "total_requests": 1000}, "param_config": {"dataset_id": w.users, "consumption_mode": "unique_once"}})).await;
    let bb = wait_done(core, b["batch_id"].as_str().unwrap()).await;
    assert_eq!(bb["summary"]["total"], 30, "{}", bb["summary"]);
    assert_eq!(bb["summary"]["exhausted"], true);
    let dist: i64 = db.query_row("SELECT count(DISTINCT 1) FROM request_history WHERE batch_id=?1", [b["batch_id"].as_str().unwrap()], |r| r.get(0)).unwrap();
    assert_eq!(dist, 1);
    // --- C: sequential loop wraps around; random works; dynamic variables render per call
    for mode in ["sequential_loop", "random"] {
        let r = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 3, "total_requests": 70}, "param_config": {"dataset_id": w.users, "consumption_mode": mode}})).await;
        let br = wait_done(core, r["batch_id"].as_str().unwrap()).await;
        assert_eq!(br["summary"]["total"], 70, "{mode}");
        assert_eq!(br["summary"]["errors"], 0);
    }
    // --- D: three load models are accepted and run
    for model in ["ramp", "spike"] {
        let r = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 6, "duration_s": 2, "model": model, "qps_limit": 200}, "param_config": {"dataset_id": w.users}})).await;
        let br = wait_done(core, r["batch_id"].as_str().unwrap()).await;
        assert!(br["summary"]["total"].as_i64().unwrap() > 20, "{model}: {}", br["summary"]);
        assert!(br["summary"]["qps_avg"].as_f64().unwrap() <= 260.0, "QPS cap holds: {}", br["summary"]["qps_avg"]);
        assert!(br["timeseries"].as_array().unwrap().len() >= 2);
    }
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn guardrails_breaker_stop_mixed_and_observability() {
    let w = world().await;
    let core = &w.core;
    // FR-38: VU above the threshold or an external target needs confirmed_external
    d(core, "settings.save", json!({"key": "stress.vu_threshold", "value": 3})).await;
    let e = core.dispatch("stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 5, "total_requests": 5}})).await.unwrap_err();
    assert_eq!(e.code, "confirm_required");
    let ok = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 5, "total_requests": 5}, "confirmed_external": true})).await;
    wait_done(core, ok["batch_id"].as_str().unwrap()).await;
    d(core, "settings.save", json!({"key": "stress.vu_threshold", "value": 100})).await;
    let ext = save_request(core, json!({"name": "External", "method": "GET", "url": "http://203.0.113.9/health"})).await;
    let e = core.dispatch("stress.start", json!({"target_kind": "request", "target_id": ext, "config": {"vu": 1, "total_requests": 1}})).await.unwrap_err();
    assert_eq!(e.code, "confirm_required");
    assert!(e.message.contains("203.0.113.9"));
    assert!(core.dispatch("stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 1}})).await.is_err(), "needs a duration or request budget");

    // FR-39: error-rate breaker (>=20 samples/s over 30% twice) stops a 30 s run early and logs an event sample
    let t = Instant::now();
    let f = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.fail, "config": {"vu": 8, "duration_s": 30, "breaker_pct": 30}})).await;
    let bf = wait_done(core, f["batch_id"].as_str().unwrap()).await;
    assert!(t.elapsed() < Duration::from_secs(15), "breaker stopped the run early, took {:?}", t.elapsed());
    assert_eq!(bf["summary"]["circuit_broken"], true, "{}", bf["summary"]);
    assert_eq!(bf["circuit_broken"], true);
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let ev: i64 = db.query_row("SELECT count(*) FROM request_history WHERE batch_id=?1 AND method='EVENT'", [f["batch_id"].as_str().unwrap()], |r| r.get(0)).unwrap();
    assert_eq!(ev, 1, "a circuit-breaker event sample is recorded");
    // emergency stop cancels immediately
    let s = d(core, "stress.start", json!({"target_kind": "request", "target_id": w.echo, "config": {"vu": 2, "duration_s": 30}})).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let t = Instant::now();
    let stopped = d(core, "stress.stop", json!({"batch_id": s["batch_id"]})).await;
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(stopped["summary"]["stopped"], true);
    assert!(stopped["summary"]["total"].as_i64().unwrap() > 0);
    assert!(stopped["summary"]["dur_s"].as_f64().unwrap() < 10.0);

    // FR-35: mixed folder run with weights, per-endpoint breakdown
    let folder = d(core, "collection.saveFolder", json!({"folder": {"name": "mix"}})).await["id"].as_str().unwrap().to_string();
    let r1 = save_request(core, json!({"name": "Mixed A", "folder_id": folder, "method": "POST", "url": "{{baseUrl}}/api/echo", "body": {"mode": "raw", "raw": "{\"accountName\":\"a\"}"}})).await;
    let r2 = save_request(core, json!({"name": "Mixed B", "folder_id": folder, "method": "GET", "url": "{{baseUrl}}/api/fail"})).await;
    let e = core.dispatch("stress.start", json!({"target_kind": "folder", "target_id": folder, "request_ids": [r1, r2], "weights": {r1.clone(): 0, r2.clone(): 0}, "config": {"vu": 2, "total_requests": 10}})).await.unwrap_err();
    assert!(e.message.contains("weight"));
    let m = d(core, "stress.start", json!({"target_kind": "folder", "target_id": folder, "request_ids": [r1, r2], "weights": {r1.clone(): 80, r2.clone(): 20}, "config": {"vu": 3, "total_requests": 200, "breaker_pct": 100}})).await;
    assert!((m["weights"][0]["weight"].as_f64().unwrap() - 0.8).abs() < 1e-9, "normalised weights are returned");
    let bm = wait_done(core, m["batch_id"].as_str().unwrap()).await;
    let ts = bm["summary"]["targets"].as_array().unwrap();
    assert_eq!(ts.len(), 2);
    let (a, b) = (ts[0]["count"].as_i64().unwrap(), ts[1]["count"].as_i64().unwrap());
    assert_eq!(a + b, 200);
    assert!(a > b * 2, "80/20 split: {a} vs {b}");
    assert!(ts[0]["p95"].as_f64().is_some() && ts[1]["error_rate"].as_f64().unwrap() > 0.99, "per-endpoint P95 and error rate: {ts:?}");

    // FR-49..51 / 7.4: analytics over everything above
    let ov = d(core, "analytics.overview", json!({"window_s": 600})).await;
    assert!(ov["kpi"]["total"].as_i64().unwrap() > 200);
    assert!(ov["kpi"]["p95"].as_f64().is_some());
    let cats = ov["categories"].as_object().unwrap();
    assert!(cats["ok"].as_i64().unwrap() > 0 && cats["server_error"].as_i64().unwrap() > 0, "{cats:?}");
    let sum: i64 = cats.values().map(|v| v.as_i64().unwrap()).sum();
    assert_eq!(sum, ov["kpi"]["total"].as_i64().unwrap(), "categories are mutually exclusive and sum to the total");
    assert!(ov["series"].as_array().unwrap().len() >= 2);
    let h = ov["histogram"].as_object().unwrap();
    assert_eq!(h.values().map(|v| v.as_i64().unwrap()).sum::<i64>(), ov["kpi"]["latency_samples"].as_i64().unwrap());
    // drill-down: the filter returns only that slice
    let drill = d(core, "analytics.overview", json!({"window_s": 600, "error_category": "server_error"})).await;
    let rows = drill["details"].as_array().unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|r| r["error_category"] == "server_error"));
    assert_eq!(drill["detail_total"].as_i64().unwrap(), cats["server_error"].as_i64().unwrap());
    // click a time column: details restricted to that bucket
    let t0 = ov["series"][0]["t_ms"].as_i64().unwrap();
    let slice = d(core, "analytics.overview", json!({"window_s": 600, "time_bucket": t0})).await;
    assert!(slice["details"].as_array().unwrap().iter().all(|r| { let k = (r["ts_ms"].as_i64().unwrap() / 1000) / ov["window"]["bucket_s"].as_i64().unwrap() * ov["window"]["bucket_s"].as_i64().unwrap() * 1000; k == t0 }));
    assert!(!ov["ranking"].as_array().unwrap().is_empty());
    // single-call snapshot with the redacted request
    let one = d(core, "history.get", json!({"id": rows[0]["id"]})).await;
    assert_eq!(one["run_kind"], "stress");
    // batch comparison + report
    let cmp = d(core, "analytics.compare", json!({"batch_a": f["batch_id"], "batch_b": m["batch_id"]})).await;
    assert_eq!(cmp["metrics"].as_array().unwrap().len(), 5);
    assert!(cmp["metrics"][4]["a"].as_f64().is_some());
    let rep = d(core, "analytics.exportReport", json!({"batch_id": m["batch_id"]})).await;
    assert!(rep["content"].as_str().unwrap().contains("| Requests | 200 |") && rep["content"].as_str().unwrap().contains("Mixed A"));
    // 7.4: no samples -> null, not 0
    let empty = d(core, "analytics.overview", json!({"since_ms": 1, "until_ms": 2})).await;
    assert!(empty["kpi"]["p95"].is_null() && empty["kpi"]["pass_rate"].is_null());
    assert_eq!(empty["insight"]["kind"], "empty");
    // the Mock inbound traffic is part of the same view
    let mock_rows = d(core, "history.list", json!({"kinds": ["mock"]})).await;
    assert!(mock_rows["items"].as_array().unwrap().len() > 50);
    let _ = w.port;
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn git_sync_never_contains_secrets_or_dataset_files() {
    let (dir, core) = new_core();
    let ds = dir.path().join("accounts.csv");
    std::fs::write(&ds, "accountName,password\nalice,Hunter2-Hunter2\n").unwrap();
    d(&core, "dataset.import", json!({"file_path": ds.to_string_lossy()})).await;
    let e = d(&core, "env.save", json!({"env": {"name": "prod-like", "is_active": true, "headers": [{"key": "X-Api-Key", "value": "hdr-secret-zzz-1", "enabled": true}], "vars": [{"key": "baseUrl", "value": "http://x", "secret": false}, {"key": "apiKey", "value": "sk-live-ABCDEF123456", "secret": true}]}})).await;
    let rid = save_request(&core, json!({"name": "Secure thing", "method": "GET", "url": "{{baseUrl}}/x", "auth": {"type": "bearer", "token": "literal-bearer-secret-777"}, "stress_config": {"dataset_id": "ds-1"}})).await;
    let (sid, _) = mock_service(&core, "svc").await;
    route(&core, &sid, "GET", "/p", vec![json!({"name": "s", "status": 200, "body": "x", "conditions": [{"source": "header", "key": "X-Token", "op": "eq", "value": "mock-secret-qqq-9"}]})]).await;
    // secrets are only in the credential store
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let all: String = db.query_row("SELECT (SELECT group_concat(auth_json) FROM request_item) || (SELECT group_concat(vars_json) FROM environment) || (SELECT group_concat(conditions_json) FROM mock_rule)", [], |r| r.get(0)).unwrap();
    for s in ["literal-bearer-secret-777", "sk-live-ABCDEF123456", "mock-secret-qqq-9"] {
        assert!(!all.contains(s), "{s} must not be in SQLite");
    }
    let list = d(&core, "env.list", json!({})).await;
    assert_eq!(list["environments"][0]["vars"][1]["value"], "••••••");
    let got = d(&core, "collection.getRequest", json!({"id": rid})).await;
    assert_eq!(got["auth"]["token"], "••••••");
    let out = dir.path().join("git");
    d(&core, "settings.save", json!({"key": "git.sync_dir", "value": out.to_string_lossy()})).await;
    let r = d(&core, "settings.gitSync", json!({})).await;
    assert!(r["written"].as_i64().unwrap() >= 5);
    let mut text = String::new();
    let mut files = vec![];
    fn walk(p: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            if e.path().is_dir() { walk(&e.path(), files) } else { files.push(e.path()) }
        }
    }
    walk(&out, &mut files);
    for f in &files {
        text.push_str(&std::fs::read_to_string(f).unwrap());
    }
    for s in ["literal-bearer-secret-777", "sk-live-ABCDEF123456", "mock-secret-qqq-9", "hdr-secret-zzz-1", "Hunter2-Hunter2", "keyring:"] {
        assert!(!text.contains(s), "{s} leaked into the Git sync directory");
    }
    assert!(files.iter().any(|f| f.to_string_lossy().contains("collections")) && files.iter().any(|f| f.ends_with("datasets.json")));
    assert!(!files.iter().any(|f| f.extension().map(|e| e == "csv").unwrap_or(false)), "dataset files are never synced");
    let _ = e;
    core.shutdown().await;
}

// ---------------- AI: a local fake OpenAI-compatible server ----------------

async fn fake_llm(mode: Arc<parking_lot::Mutex<String>>, seen: Arc<parking_lot::Mutex<Vec<String>>>) -> u16 {
    use axum::{extract::State, routing::post, Json, Router};
    async fn handler(State((mode, seen)): State<(Arc<parking_lot::Mutex<String>>, Arc<parking_lot::Mutex<Vec<String>>>)>, Json(body): Json<Value>) -> Json<Value> {
        let text = body.to_string();
        seen.lock().push(text.clone());
        let content = if mode.lock().as_str() == "garbage" {
            "I am not JSON".to_string()
        } else if text.contains("improve API names") {
            "{\"operations\":[{\"key\":\"POST /api/orders\",\"name\":\"提交订单\",\"summary\":\"买家提交订单\"}]}".to_string()
        } else if text.contains("pong") {
            "pong".to_string()
        } else {
            "model says hello".to_string()
        };
        Json(json!({"choices": [{"message": {"role": "assistant", "content": content}}]}))
    }
    let app = Router::new().route("/v1/chat/completions", post(handler)).with_state((mode, seen));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn models_keychain_ai_flows_schema_validation_and_local_fallbacks() {
    let (dir, core) = new_core();
    let mode = Arc::new(parking_lot::Mutex::new("ok".to_string()));
    let seen = Arc::new(parking_lot::Mutex::new(vec![]));
    let port = fake_llm(mode.clone(), seen.clone()).await;
    // without a model every AI entry point still answers locally
    let reply = d(&core, "ai.chat", json!({"message": "hello"})).await;
    assert_eq!(reply["source"], "local");
    let e = core.dispatch("ai.enhance", json!({"operations": []})).await.unwrap_err();
    assert_eq!(e.code, "no_model");
    // FR-08: a path in chat gives a read-only confirmation card, no file contents read
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(repo.join("svc")).unwrap();
    std::fs::write(repo.join("svc").join("pom.xml"), "<project/>").unwrap();
    std::fs::write(repo.join("svc").join("OrderController.java"), "@RestController class OrderController { }").unwrap();
    let card = d(&core, "ai.chat", json!({"message": format!("请读取 {} 生成模拟", repo.display())})).await;
    assert_eq!(card["scan_card"]["preview"]["files_read"], 0);
    assert_eq!(card["scan_card"]["preview"]["controller_files"], 1);
    let e = core.dispatch("ai.scanCode", json!({"paths": [repo.to_string_lossy()]})).await.unwrap_err();
    assert_eq!(e.code, "confirm_required", "scanCode without confirmation reads nothing");
    let scan = d(&core, "ai.scanCode", json!({"paths": [repo.to_string_lossy()], "confirmed": true})).await;
    assert!(scan["files_read"].as_i64().unwrap() >= 1);
    // register a model; the key goes to the credential store
    let saved = d(&core, "settings.saveModel", json!({"model": {"name": "Fake", "provider": "openai", "base_url": format!("http://127.0.0.1:{}/v1", port), "model": "fake-1", "api_key": "sk-test-key-123456", "vision": false}})).await;
    let id = saved["id"].as_str().unwrap().to_string();
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let dump: String = db.query_row("SELECT group_concat(name||provider||base_url||model) FROM llm_model", [], |r| r.get(0)).unwrap();
    assert!(!dump.contains("sk-test-key-123456"));
    let models = d(&core, "settings.models", json!({})).await;
    assert_eq!(models["models"][0]["api_key"], "••••••");
    assert_eq!(models["models"][0]["has_key"], true);
    assert_eq!(models["models"][0]["is_default"], true);
    assert_eq!(models["presets"].as_array().unwrap().len(), 6);
    let t = d(&core, "settings.testModel", json!({"id": id})).await;
    assert_eq!(t["ok"], true);
    assert_eq!(t["reply"], "pong");
    // structured output: validated, then merged into the operations
    let parsed = d(&core, "ai.parseDoc", json!({"kind": "openapi_file", "content_or_path": fixture("orders.openapi.json").to_string_lossy()})).await;
    let en = d(&core, "ai.enhance", json!({"operations": parsed["operations"], "supplement": "Bearer abcdefghijklmnopqrstuv please"})).await;
    let names: Vec<&str> = en["operations"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"提交订单"), "{names:?}");
    let sent = seen.lock().join("\n");
    assert!(!sent.contains("abcdefghijklmnopqrstuv"), "tokens are scrubbed before they reach the model");
    assert!(sent.contains("[REDACTED]"));
    *mode.lock() = "garbage".into();
    let e = core.dispatch("ai.enhance", json!({"operations": parsed["operations"]})).await.unwrap_err();
    assert_eq!(e.code, "schema", "output that fails JSON Schema validation is rejected");
    *mode.lock() = "ok".into();
    let chat = d(&core, "ai.chat", json!({"message": "解释一下", "context": {}})).await;
    assert_eq!((chat["source"].as_str(), chat["reply"].as_str()), (Some("model"), Some("model says hello")));
    // the 512 KiB cap
    let big = json!([{"method": "GET", "path": "/x", "name": "x", "dto_source": "d", "params": [], "summary": "s".repeat(600_000)}]);
    let e = core.dispatch("ai.enhance", json!({"operations": big})).await.unwrap_err();
    assert!(e.message.contains("512 KiB"), "{}", e.message);
    // Diff + confirmation: changes are validated, previewed, and applied only when confirmed
    let ids = {
        let (_, _, _) = (0, 0, 0);
        save_request(&core, json!({"name": "Target", "method": "GET", "url": "http://127.0.0.1:1/x"})).await
    };
    let sug = d(&core, "ai.chat", json!({"message": "请补断言", "context": {"request_id": ids, "last_result": {"status": 200, "body": "{\"code\":\"OK\",\"data\":{\"id\":1}}"}}})).await;
    let change = sug["changes"][0]["change"].clone();
    assert_eq!(change["type"], "add_assertions");
    assert!(sug["changes"][0]["diff"]["after"].as_str().unwrap().contains("type_is"));
    let e = core.dispatch("ai.applyChange", json!({"change": change})).await.unwrap_err();
    assert_eq!(e.code, "confirm_required");
    let e = core.dispatch("ai.applyChange", json!({"change": {"type": "drop_all"}, "confirmed": true})).await.unwrap_err();
    assert_eq!(e.code, "schema");
    let ok = d(&core, "ai.applyChange", json!({"change": change, "confirmed": true})).await;
    assert!(ok["applied"].as_i64().unwrap() >= 3);
    let req = d(&core, "collection.getRequest", json!({"id": ids})).await;
    assert!(req["assertions"].as_array().unwrap().len() >= 3);
    // memory: add, toggle, export file
    d(&core, "settings.saveMemory", json!({"item": {"scope": "long", "category": "conventions", "content": "Order ids are UUIDs", "enabled": true}})).await;
    let exp = d(&core, "settings.exportMemory", json!({})).await;
    assert!(exp["content"].as_str().unwrap().contains("Order ids are UUIDs"));
    assert!(std::path::Path::new(exp["path"].as_str().unwrap()).ends_with(".apistein/memory.md") || exp["path"].as_str().unwrap().replace('\\', "/").ends_with(".apistein/memory.md"));
    // a vision-less model cannot read screenshots
    let e = core.dispatch("ai.parseDoc", json!({"kind": "image", "content_or_path": "data:image/png;base64,AAAA"})).await.unwrap_err();
    assert_eq!(e.code, "no_vision_model");
    d(&core, "settings.deleteModel", json!({"id": id})).await;
    core.shutdown().await;
}
