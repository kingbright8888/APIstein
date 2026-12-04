mod common;
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;

/// Imports the fictional order spec, applies the bundle, starts the Mock. Returns (core, request ids by name, service id, port).
async fn orders_app(core: &Arc<apistein_lib::core::Core>) -> (std::collections::HashMap<String, String>, String, u16) {
    let port = free_port();
    let parsed = d(core, "ai.parseDoc", json!({"kind": "openapi_file", "content_or_path": fixture("orders.openapi.json").to_string_lossy()})).await;
    let draft = d(core, "ai.importApiBundle", json!({"operations": parsed["operations"], "title": "Demo Orders API", "outputs": {"apis": true, "mock": true}, "merge_mode": "smart", "auto_token_chain": true, "mock_port": port})).await;
    let applied = d(core, "collection.applyBundle", json!({"bundle_id": draft["id"], "confirmed": true, "start_mock": true})).await;
    let coll = d(core, "collection.list", json!({})).await;
    let ids = coll["requests"].as_array().unwrap().iter().map(|r| (r["name"].as_str().unwrap().to_string(), r["id"].as_str().unwrap().to_string())).collect();
    (ids, applied["service_id"].as_str().unwrap().to_string(), port)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn anomaly_matrix_runs_against_the_mock_with_verdicts() {
    let (_dir, core) = new_core();
    let (ids, _sid, _port) = orders_app(&core).await;
    let login = d(&core, "http.send", json!({"request_id": ids["Buyer login"]})).await;
    assert_eq!(login["status"], 200);
    let create = ids["Create order"].clone();
    let mock_logs_before = { d(&core, "mock.logs", json!({})).await["logs"].as_array().unwrap().len() };
    let derived = d(&core, "anomaly.derive", json!({"request_id": create})).await;
    assert_eq!(derived["network_calls"], 0);
    let after = d(&core, "mock.logs", json!({})).await["logs"].as_array().unwrap().len();
    assert_eq!(mock_logs_before, after, "deriving the matrix sends nothing");
    let cases = derived["cases"].as_array().unwrap();
    assert!(cases.iter().any(|c| c["group"] == "mock_slow") && cases.iter().any(|c| c["group"] == "concurrency"), "linked-Mock and concurrency cases exist");
    let route_id: String = d(&core, "collection.getRequest", json!({"id": create})).await["mock_route_id"].as_str().unwrap().to_string();
    let run = d(&core, "anomaly.run", json!({"request_id": create})).await;
    let results = run["results"].as_array().unwrap();
    assert_eq!(results.len(), cases.len());
    let by = |needle: &str| results.iter().find(|r| r["name"].as_str().unwrap().contains(needle)).unwrap_or_else(|| panic!("no case {needle}")).clone();
    assert_eq!(by("Remove Authorization")["verdict"], "ok", "{}", by("Remove Authorization"));
    assert_eq!(by("Remove Authorization")["status"], 401);
    assert_eq!(by("Missing required field customerId")["verdict"], "ok");
    assert_eq!(by("plannedAt illegal date")["verdict"], "risk", "the Mock happily accepts an illegal date -> illegal input accepted");
    let conc = by("10 concurrent");
    assert_eq!(conc["verdict"], "risk", "10 x 201 breaks 'at most one 201'");
    assert_eq!(conc["statuses"].as_array().unwrap().len(), 10);
    assert_eq!(by("slow endpoint")["verdict"], "warn");
    assert_eq!(by("one-shot 503")["verdict"], "ok", "{}", by("one-shot 503"));
    assert_eq!(by("hang")["verdict"], "ok", "client timeout protection works");
    assert!(run["risk_count"].as_i64().unwrap() >= 2);
    // persisted as batch + samples
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    let (kind, summary): (String, String) = db.query_row("SELECT run_kind, summary_json FROM test_run_batch WHERE id=?1", [run["batch_id"].as_str().unwrap()], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(kind, "anomaly");
    assert!(summary.contains("\"risk\""));
    let n: i64 = db.query_row("SELECT count(*) FROM request_history WHERE run_kind='anomaly' AND batch_id=?1", [run["batch_id"].as_str().unwrap()], |r| r.get(0)).unwrap();
    assert!(n >= cases.len() as i64 + 9, "every call (incl. the 10 concurrent ones) is a sample, got {n}");
    let preset: String = db.query_row("SELECT chaos_preset FROM mock_route WHERE id=?1", [&route_id], |r| r.get(0)).unwrap();
    assert_eq!(preset, "normal", "linked Mock presets are restored after the run");
    // custom + imported cases and fuzz dictionaries
    let imp = d(&core, "anomaly.importCases", json!({"request_id": create, "format": "csv", "content": "用例名,作用位置,字段路径,变异方式,注入值,预期状态码\n缺少令牌,Header,Authorization,移除,,401|403\n坏数量,Body,$.quantity,替换,abc,400\n"})).await;
    assert_eq!(imp["imported_count"], 2);
    let fz = d(&core, "anomaly.applyFuzzDict", json!({"request_id": create, "dict_id": "dict-invalid-dates", "target_location": "body", "field_path": "$.plannedAt", "expect_status": 400})).await;
    assert!(fz["added_count"].as_i64().unwrap() >= 5);
    let all = d(&core, "collection.getRequest", json!({"id": create})).await;
    assert!(all["anomaly_cases"].as_array().unwrap().len() >= cases.len() + 2 + 5);
    assert!(core.dispatch("anomaly.importCases", json!({"request_id": create, "format": "json", "content": "[{\"name\":\"x\",\"location\":\"Cookie\",\"path\":\"a\",\"mutation\":\"replace\",\"expect_status\":\"400\"}]", "preview": true})).await.unwrap()["rejected"].as_array().unwrap().len() == 1);
    // the patch preview shows the diff against the base
    let pv = d(&core, "anomaly.preview", json!({"request_id": create, "case": {"id": "x", "mutation": {"kind": "replace_body_field", "target": "$.plannedAt", "value": "not-a-date"}, "expect": {}}})).await;
    assert!(pv["after"]["body"].as_str().unwrap().contains("not-a-date") && !pv["before"]["body"].as_str().unwrap().contains("not-a-date"));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn suite_runner_curl_import_and_second_import_merges_without_losing_user_work() {
    let (_dir, core) = new_core();
    let (ids, _sid, _port) = orders_app(&core).await;
    let order = ["Buyer login", "List orders", "Create order", "Get order detail"];
    let run = d(&core, "http.runSuite", json!({"folder_id": "", "request_ids": order.iter().map(|n| ids[*n].clone()).collect::<Vec<_>>()})).await;
    assert_eq!(run["summary"]["total"], 4);
    assert_eq!(run["summary"]["pass"], 4, "{}", run["results"]);
    let first = &run["results"][2];
    assert_eq!(first["status"], 201);
    assert!(first["raw_request"].as_str().unwrap().contains("Authorization: [REDACTED]"));
    // cURL import is local only
    let before = d(&core, "mock.logs", json!({})).await["logs"].as_array().unwrap().len();
    let c = d(&core, "collection.importCurl", json!({"curl_text": "curl -X POST 'http://127.0.0.1:1/api/x' -H 'Authorization: Bearer top-secret-abc-123' -d '{\"a\":1}'"})).await;
    assert_eq!(c["request"]["method"], "POST");
    assert_eq!(c["request"]["auth"]["type"], "bearer");
    assert!(!c.to_string().contains("top-secret-abc-123"));
    assert_eq!(c["business_requests_sent"], 0);
    assert_eq!(d(&core, "mock.logs", json!({})).await["logs"].as_array().unwrap().len(), before);
    // user tunes a request: custom assertion, custom auth header and an extra anomaly case
    let mut req = d(&core, "collection.getRequest", json!({"id": ids["Create order"]})).await;
    req["assertions"].as_array_mut().unwrap().push(json!({"id": "mine", "name": "my assertion", "kind": "jsonpath", "target": "$.code", "op": "eq", "expected": "OK", "enabled": true}));
    req["anomaly_cases"].as_array_mut().unwrap().push(json!({"id": "custom-1", "group": "imported", "name": "mine", "enabled": true, "custom": true, "mutation": {"kind": "remove_header", "target": "X-Foo", "value": null}, "expect": {"status_in": [400]}}));
    req["stress_config"] = json!({"dataset_id": "ds-keep"});
    req["auth"]["token"] = json!("{{myToken}}");
    d(&core, "collection.saveRequest", json!({"request": req})).await;
    // re-import: spec changed (renamed summary + a new query param) -> smart merge keeps the user's work
    let spec = std::fs::read_to_string(fixture("orders.openapi.json")).unwrap().replace("Creates an order for a buyer. Supports Idempotency-Key and answers 201 on success.", "Creates an order (v2 wording).").replace("\"name\": \"status\", \"in\": \"query\"", "\"name\": \"status\", \"in\": \"query\"");
    let mut parsed = d(&core, "ai.parseDoc", json!({"kind": "openapi_text", "content_or_path": spec})).await;
    let mut extra = parsed["operations"].as_array().unwrap().iter().find(|o| o["name"] == "Cancel order").unwrap().clone();
    extra["path"] = json!("/api/orders/{orderId}/ship");
    extra["name"] = json!("Ship order");
    parsed["operations"].as_array_mut().unwrap().push(extra);
    let draft = d(&core, "ai.importApiBundle", json!({"operations": parsed["operations"], "title": "Demo Orders API", "outputs": {"apis": true, "mock": true}, "merge_mode": "smart"})).await;
    let states: Vec<(String, String)> = draft["items"].as_array().unwrap().iter().map(|i| (i["op"]["name"].as_str().unwrap().to_string(), i["state"].as_str().unwrap().to_string())).collect();
    let st = |n: &str| states.iter().find(|s| s.0 == n).unwrap().1.clone();
    assert_eq!(st("Create order"), "merge", "{states:?}");
    assert_eq!(st("Ship order"), "new", "an operation that was never imported is new");
    assert_eq!(st("Buyer login"), "unchanged");
    let applied = d(&core, "collection.applyBundle", json!({"bundle_id": draft["id"], "confirmed": true})).await;
    assert_eq!(applied["summary"]["created"], 1);
    assert_eq!(applied["summary"]["merged"], 5, "existing requests are merged in place: {applied}");
    let merged = d(&core, "collection.getRequest", json!({"id": ids["Create order"]})).await;
    assert_eq!(merged["description"], "Creates an order (v2 wording).", "description refreshed");
    assert!(merged["assertions"].as_array().unwrap().iter().any(|a| a["id"] == "mine"), "custom assertion preserved");
    assert!(merged["anomaly_cases"].as_array().unwrap().iter().any(|a| a["id"] == "custom-1"), "anomaly matrix preserved");
    assert_eq!(merged["stress_config"]["dataset_id"], "ds-keep", "stress config preserved");
    assert_eq!(merged["auth"]["token"], "{{myToken}}", "auth preserved");
    // add_only never touches existing requests
    let draft2 = d(&core, "ai.importApiBundle", json!({"operations": parsed["operations"], "title": "Demo Orders API", "outputs": {"apis": true, "mock": false}, "merge_mode": "add_only"})).await;
    let applied2 = d(&core, "collection.applyBundle", json!({"bundle_id": draft2["id"], "confirmed": true})).await;
    assert_eq!(applied2["summary"]["created"], 0);
    // new_folder creates a copy
    let draft3 = d(&core, "ai.importApiBundle", json!({"operations": parsed["operations"], "title": "Demo Orders API", "outputs": {"apis": true, "mock": false}, "merge_mode": "new_folder"})).await;
    assert!(draft3["items"].as_array().unwrap().iter().all(|i| i["state"] == "new"));
    assert_eq!(draft3["folder_name"], "Demo Orders API (copy 2)");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn spec_export_import_and_failed_url_sends_nothing() {
    let (_dir, core) = new_core();
    let parsed = d(&core, "ai.parseDoc", json!({"kind": "openapi_file", "content_or_path": fixture("orders.openapi.json").to_string_lossy()})).await;
    let exp = d(&core, "ai.exportSpec", json!({"format": "openapi_json", "operations": parsed["operations"], "title": "Demo Orders API"})).await;
    assert!(exp["filename"].as_str().unwrap().ends_with(".openapi.json"));
    let again = d(&core, "ai.parseDoc", json!({"kind": "openapi_text", "content_or_path": exp["content"]})).await;
    assert_eq!(again["operations"].as_array().unwrap().len(), 5);
    let md = d(&core, "ai.exportSpec", json!({"format": "markdown", "operations": parsed["operations"], "title": "Demo Orders API"})).await;
    assert!(md["content"].as_str().unwrap().contains("### Create order"));
    // an OpenAPI URL that cannot be fetched is an error, not a business request
    let err = core.dispatch("ai.parseDoc", json!({"kind": "openapi_url", "content_or_path": format!("http://127.0.0.1:{}/spec.json", free_port())})).await.unwrap_err();
    assert!(err.code == "network" || err.code == "bad_request");
    let s = d(&core, "app.status", json!({})).await;
    assert_eq!(s["history"], 0);
    // the Postman importer drops credentials
    let pm = d(&core, "ai.parseDoc", json!({"kind": "postman", "content_or_path": "{\"info\":{\"name\":\"C\"},\"item\":[{\"name\":\"A\",\"request\":{\"method\":\"GET\",\"header\":[{\"key\":\"X-Token\",\"value\":\"zzzz-secret-9999\"}],\"url\":\"http://h/x\"}}]}"})).await;
    assert!(!pm.to_string().contains("zzzz-secret-9999"));
    // documents: markdown + screenshot without a model
    let doc = d(&core, "ai.parseDoc", json!({"kind": "markdown", "content_or_path": "# Svc\n\n## Create\n\nPOST /api/orders - create order, token required\n"})).await;
    assert_eq!(doc["operations"][0]["path"], "/api/orders");
    let e = core.dispatch("ai.parseDoc", json!({"kind": "image", "content_or_path": "data:image/png;base64,AAAA"})).await.unwrap_err();
    assert_eq!(e.code, "no_vision_model");
    core.shutdown().await;
}

#[allow(dead_code)]
fn _silence(_: Value) {}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn history_actions_and_log_to_rule() {
    let (_dir, core) = new_core();
    let (ids, sid, _port) = orders_app(&core).await;
    d(&core, "http.send", json!({"request_id": ids["Buyer login"]})).await;
    let sent = d(&core, "http.send", json!({"request_id": ids["Create order"]})).await;
    let hid = sent["history_id"].as_str().unwrap().to_string();
    // star / archive / filter
    d(&core, "history.star", json!({"id": hid, "starred": true})).await;
    d(&core, "history.archive", json!({"id": hid, "folder": "Release checks"})).await;
    let starred = d(&core, "history.list", json!({"starred": true})).await;
    assert_eq!(starred["items"].as_array().unwrap().len(), 1);
    let arch = d(&core, "history.list", json!({"archived": "Release checks"})).await;
    assert_eq!(arch["items"][0]["id"], hid.as_str());
    let by_band = d(&core, "history.list", json!({"status_band": "2xx", "kinds": ["debug"]})).await;
    assert!(by_band["items"].as_array().unwrap().len() >= 2);
    // load into an editable canvas copy: never overwrites the source request
    let draft = d(&core, "history.toDef", json!({"id": hid})).await;
    assert_eq!(draft["id"], "");
    assert!(draft["headers"].as_array().unwrap().iter().all(|h| h["value"] != "demo-access-token-0001"));
    // convert the response to a Mock rule; sensitive response headers are dropped
    let route_count = |core: &std::sync::Arc<apistein_lib::core::Core>| { let db = rusqlite::Connection::open(core.db_path()).unwrap(); db.query_row("SELECT count(*) FROM mock_rule", [], |r| r.get::<_, i64>(0)).unwrap() };
    let before = route_count(&core);
    let r = d(&core, "mock.fromHistory", json!({"history_id": hid, "service_id": sid})).await;
    assert!(r["rule_id"].is_string());
    assert_eq!(route_count(&core), before + 1);
    // AI-to-rule from an inbound log (deterministic local conversion)
    let logs = d(&core, "mock.logs", json!({"service_id": sid})).await;
    let post = logs["logs"].as_array().unwrap().iter().find(|l| l["method"] == "POST" && l["path"] == "/api/orders" && l["status"] == 201).unwrap().clone();
    let rule = d(&core, "mock.logToRule", json!({"log_id": post["id"]})).await;
    assert!(rule["conditions"].as_i64().unwrap() >= 1, "{rule}");
    // retention keeps starred and archived rows
    d(&core, "settings.save", json!({"key": "history.max_rows", "value": 1})).await;
    d(&core, "history.prune", json!({})).await;
    assert!(d(&core, "history.get", json!({"id": hid})).await["starred"] == true);
    core.shutdown().await;
}
