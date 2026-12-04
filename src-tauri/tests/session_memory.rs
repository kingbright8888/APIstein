//! FR-54: short-term session memory lives for one app run (or until the user clears it); long-term memory persists.
mod common;
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;

type Core = apistein_lib::core::Core;
type Seen = Arc<parking_lot::Mutex<Vec<String>>>;

async fn fake_llm(seen: Seen) -> u16 {
    use axum::{extract::State, routing::post, Json, Router};
    async fn handler(State(seen): State<Seen>, Json(body): Json<Value>) -> Json<Value> {
        let n = {
            let mut s = seen.lock();
            s.push(body.to_string());
            s.len()
        };
        Json(json!({"choices": [{"message": {"role": "assistant", "content": format!("model-reply-{}", n)}}]}))
    }
    let app = Router::new().route("/v1/chat/completions", post(handler)).with_state(seen);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    port
}

fn count(core: &Core, scope: &str) -> i64 {
    let db = rusqlite::Connection::open(core.db_path()).unwrap();
    db.query_row("SELECT count(*) FROM agent_memory WHERE scope=?1", [scope], |r| r.get(0)).unwrap()
}
async fn chat(core: &Arc<Core>, msg: &str) -> Value {
    d(core, "ai.chat", json!({"message": msg, "context": {}})).await
}
fn last_prompt(seen: &Seen) -> String {
    seen.lock().last().cloned().unwrap_or_default()
}
async fn with_model(core: &Arc<Core>, seen: &Seen) {
    let port = fake_llm(seen.clone()).await;
    d(core, "settings.saveModel", json!({"model": {"name": "Fake", "provider": "openai", "base_url": format!("http://127.0.0.1:{}/v1", port), "model": "fake-1", "api_key": "sk-session-test-123456", "use_keychain": false}})).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn short_memory_works_this_run_buffer_is_capped_and_redacted() {
    let (_dir, core) = new_core();
    let seen: Seen = Default::default();
    with_model(&core, &seen).await;

    // dialogue buffer: only the last 6 rounds are kept and injected
    for i in 1..=8 {
        let msg = if i == 3 { format!("alpha{} my token is Bearer abcdefghijklmnopqrstuvwx", i) } else { format!("alpha{}", i) };
        let r = chat(&core, &msg).await;
        assert_eq!(r["source"], "model");
    }
    assert_eq!(core.chat_rounds(), apistein_lib::core::llm::CHAT_BUFFER_ROUNDS);
    let p8 = last_prompt(&seen);
    assert!(p8.contains("alpha7") && p8.contains("alpha2"), "the previous six rounds are injected: {p8}");
    assert!(!p8.contains("User: alpha1"), "round 1 fell out of the buffer");
    assert!(p8.contains("Recent conversation (this run only)"));
    let all = seen.lock().join("\n");
    assert!(!all.contains("abcdefghijklmnopqrstuvwx"), "secrets never reach the model, not even through the buffer");
    assert!(all.contains("[REDACTED]"));

    // a short-term memory written in chat is used in this run and is not a long-term entry
    let r = chat(&core, "临时记住: 本次联调使用 staging 环境").await;
    assert_eq!(r["source"], "local");
    assert_eq!((count(&core, "short"), count(&core, "long")), (1, 0));
    chat(&core, "beta").await;
    assert!(last_prompt(&seen).contains("staging"), "short memory is part of the model context while memory.short is on");
    let r = chat(&core, "记住: 订单金额单位是分").await;
    assert!(r["reply"].as_str().unwrap().contains("long-term"));
    assert_eq!((count(&core, "short"), count(&core, "long")), (1, 1));

    // memory.md carries long-term memory only
    let md = d(&core, "settings.exportMemory", json!({})).await;
    let content = md["content"].as_str().unwrap();
    assert!(content.contains("订单金额单位是分"));
    assert!(!content.contains("staging") && !content.contains("[short]"), "{content}");
    let on_disk = std::fs::read_to_string(md["path"].as_str().unwrap()).unwrap();
    assert!(!on_disk.contains("staging"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switching_short_memory_off_or_clearing_the_session_empties_it_at_once() {
    let (_dir, core) = new_core();
    let seen: Seen = Default::default();
    with_model(&core, &seen).await;
    d(&core, "settings.saveMemory", json!({"item": {"scope": "long", "category": "rules", "content": "金额用分"}})).await;
    d(&core, "settings.saveMemory", json!({"item": {"scope": "short", "category": "session", "content": "只测 v2 接口"}})).await;
    chat(&core, "one").await;
    chat(&core, "two").await;
    assert_eq!(core.chat_rounds(), 2);

    // explicit clear (the copilot "clear current session" button)
    let r = d(&core, "ai.clearSession", json!({})).await;
    assert_eq!((r["cleared_rounds"].as_u64(), r["cleared_memories"].as_u64()), (Some(2), Some(1)));
    assert_eq!((core.chat_rounds(), count(&core, "short"), count(&core, "long")), (0, 0, 1));
    chat(&core, "three").await;
    let p = last_prompt(&seen);
    assert!(!p.contains("User: one") && !p.contains("只测 v2 接口"), "nothing of the cleared session is sent: {p}");
    assert!(p.contains("金额用分"), "long-term memory is untouched");

    // switching the setting off clears immediately and stops injection and recording
    d(&core, "settings.saveMemory", json!({"item": {"scope": "short", "category": "session", "content": "第二条临时记忆"}})).await;
    assert_eq!((core.chat_rounds(), count(&core, "short")), (1, 1));
    d(&core, "settings.save", json!({"key": "memory.short", "value": false})).await;
    assert_eq!((core.chat_rounds(), count(&core, "short")), (0, 0));
    chat(&core, "four").await;
    let p = last_prompt(&seen);
    assert!(!p.contains("Recent conversation") && !p.contains("第二条临时记忆"));
    assert_eq!(core.chat_rounds(), 0, "nothing is buffered while the switch is off");
    let r = chat(&core, "临时记住: 不应保存").await;
    assert!(r["reply"].as_str().unwrap().contains("switched off"));
    assert_eq!(count(&core, "short"), 0);

    // switching it back on starts from an empty buffer
    d(&core, "settings.save", json!({"key": "memory.short", "value": true})).await;
    assert_eq!(core.chat_rounds(), 0);
    chat(&core, "five").await;
    assert!(!last_prompt(&seen).contains("User: three"));
    assert_eq!(core.chat_rounds(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_restart_short_memory_is_gone_and_long_memory_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let core = Core::open(data.clone(), emitter()).unwrap();
    d(&core, "settings.saveMemory", json!({"item": {"scope": "long", "category": "rules", "content": "长期规则"}})).await;
    d(&core, "settings.saveMemory", json!({"item": {"scope": "short", "category": "session", "content": "临时一"}})).await;
    chat(&core, "hello").await;
    assert_eq!((count(&core, "short"), count(&core, "long")), (1, 1));
    // crash-like restart: the process ends without calling shutdown
    drop(core);
    let core = Core::open(data.clone(), emitter()).unwrap();
    assert_eq!((count(&core, "short"), count(&core, "long"), core.chat_rounds()), (0, 1, 0));
    let items = d(&core, "settings.memory", json!({})).await;
    assert_eq!(items["items"].as_array().unwrap().len(), 1);
    assert_eq!(items["items"][0]["content"], "长期规则");

    // normal exit clears it too
    d(&core, "settings.saveMemory", json!({"item": {"scope": "short", "category": "session", "content": "临时二"}})).await;
    assert_eq!(count(&core, "short"), 1);
    core.shutdown().await;
    assert_eq!((count(&core, "short"), count(&core, "long"), core.chat_rounds()), (0, 1, 0));
    drop(core);
    let core = Core::open(data, emitter()).unwrap();
    let md = d(&core, "settings.exportMemory", json!({})).await;
    assert!(md["content"].as_str().unwrap().contains("长期规则"));
    assert!(!md["content"].as_str().unwrap().contains("临时"));
}
