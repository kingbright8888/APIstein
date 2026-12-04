//! Model configuration (keys live in the OS credential store), optional LLM calls and the
//! local rule-based fallbacks that keep every AI entry point useful offline (FR-53, FR-59).
//! Structured output is validated with JSON Schema and applied only after an explicit confirmation.
use super::model::*;
use super::redact;
use super::requests;
use super::secrets;
use super::util::*;
use super::{docimport, jsonpath, mock, openapi, scanner, Core};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::Arc;

pub const MAX_PROMPT_BYTES: usize = 512 * 1024;

pub fn presets() -> Value {
    json!([
        {"key": "deepseek", "name": "DeepSeek V3", "provider": "openai", "base_url": "https://api.deepseek.com/v1", "model": "deepseek-chat", "vision": false},
        {"key": "openai", "name": "OpenAI", "provider": "openai", "base_url": "https://api.openai.com/v1", "model": "gpt-4o-mini", "vision": true},
        {"key": "claude", "name": "Claude", "provider": "anthropic", "base_url": "https://api.anthropic.com/v1", "model": "claude-3-5-sonnet-latest", "vision": true},
        {"key": "gemini", "name": "Gemini", "provider": "openai", "base_url": "https://generativelanguage.googleapis.com/v1beta/openai", "model": "gemini-1.5-flash", "vision": true},
        {"key": "ollama", "name": "Ollama", "provider": "openai", "base_url": "http://127.0.0.1:11434/v1", "model": "llama3.1", "vision": false},
        {"key": "lmstudio", "name": "LM Studio", "provider": "openai", "base_url": "http://127.0.0.1:1234/v1", "model": "local-model", "vision": false}
    ])
}

#[derive(Clone, Debug)]
pub struct ModelCfg {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub temperature: f64,
    pub max_tokens: i64,
    pub vision: bool,
    pub use_keychain: bool,
}

fn model_json(m: &ModelCfg, is_default: bool, has_key: bool) -> Value {
    json!({"id": m.id, "name": m.name, "provider": m.provider, "base_url": m.base_url, "model": m.model, "temperature": m.temperature, "max_tokens": m.max_tokens, "vision": m.vision, "use_keychain": m.use_keychain, "is_default": is_default, "has_key": has_key, "api_key": if has_key { redact::MASK } else { "" }})
}

fn api_key(core: &Core, m: &ModelCfg) -> Option<String> {
    if m.use_keychain {
        secrets::get(&format!("llm/{}/api_key", m.id))
    } else {
        core.session_keys.lock().get(&m.id).cloned()
    }
}

pub fn list_models(core: &Core) -> Res<Vec<(ModelCfg, bool)>> {
    let db = core.db.lock();
    let mut st = db.prepare("SELECT id,name,provider,base_url,model,temperature,max_tokens,vision,use_keychain,is_default FROM llm_model ORDER BY rowid")?;
    let rows = st.query_map([], |r| Ok((ModelCfg { id: r.get(0)?, name: r.get(1)?, provider: r.get(2)?, base_url: r.get(3)?, model: r.get(4)?, temperature: r.get(5)?, max_tokens: r.get(6)?, vision: r.get::<_, i64>(7)? == 1, use_keychain: r.get::<_, i64>(8)? == 1 }, r.get::<_, i64>(9)? == 1)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn default_model(core: &Core) -> Option<ModelCfg> {
    let all = list_models(core).ok()?;
    all.iter().find(|(_, d)| *d).or_else(|| all.first()).map(|(m, _)| m.clone())
}

pub async fn chat(core: &Core, m: &ModelCfg, system: &str, user: &str, images: &[String], json_mode: bool) -> Res<String> {
    let key = api_key(core, m);
    let is_local = m.base_url.contains("127.0.0.1") || m.base_url.contains("localhost");
    if key.is_none() && !is_local {
        return Err(AppError::new("no_key", format!("model `{}` has no API key in the credential store", m.name)));
    }
    if system.len() + user.len() > MAX_PROMPT_BYTES {
        return Err(AppError::bad("the prompt exceeds the 512 KiB limit; select fewer endpoints"));
    }
    let client = super::http::build_client(&core.net_settings(), Some(60_000))?;
    let base = m.base_url.trim_end_matches('/');
    if m.provider == "anthropic" {
        let mut content: Vec<Value> = images
            .iter()
            .filter_map(|d| d.strip_prefix("data:").and_then(|r| r.split_once(";base64,")).map(|(mt, data)| json!({"type": "image", "source": {"type": "base64", "media_type": mt, "data": data}})))
            .collect();
        content.push(json!({"type": "text", "text": user}));
        let body = json!({"model": m.model, "max_tokens": m.max_tokens, "temperature": m.temperature, "system": system, "messages": [{"role": "user", "content": content}]});
        let resp = client.post(format!("{}/messages", base)).header("x-api-key", key.unwrap_or_default()).header("anthropic-version", "2023-06-01").json(&body).send().await?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(AppError::new("llm", format!("HTTP {}: {}", status.as_u16(), v["error"]["message"].as_str().unwrap_or("request failed"))));
        }
        return Ok(v["content"][0]["text"].as_str().unwrap_or("").to_string());
    }
    let user_content: Value = if images.is_empty() { json!(user) } else {
        let mut parts: Vec<Value> = images.iter().map(|d| json!({"type": "image_url", "image_url": {"url": d}})).collect();
        parts.push(json!({"type": "text", "text": user}));
        json!(parts)
    };
    let mut body = json!({"model": m.model, "temperature": m.temperature, "max_tokens": m.max_tokens, "messages": [{"role": "system", "content": system}, {"role": "user", "content": user_content}]});
    if json_mode {
        body["response_format"] = json!({"type": "json_object"});
    }
    let mut rb = client.post(format!("{}/chat/completions", base)).json(&body);
    if let Some(k) = key {
        rb = rb.bearer_auth(k);
    }
    let resp = rb.send().await?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(AppError::new("llm", format!("HTTP {}: {}", status.as_u16(), v["error"]["message"].as_str().unwrap_or("request failed"))));
    }
    Ok(v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string())
}

fn extract_json(text: &str) -> Option<Value> {
    let t = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        return Some(v);
    }
    let fence = Regex::new(r"(?s)```(?:json)?\s*(.*?)```").unwrap();
    if let Some(c) = fence.captures(t) {
        if let Ok(v) = serde_json::from_str::<Value>(c[1].trim()) {
            return Some(v);
        }
    }
    let (a, b) = (t.find('{')?, t.rfind('}')?);
    serde_json::from_str(&t[a..=b]).ok()
}

/// Validates `instance` against `schema`; returns the list of problems.
pub fn validate_schema(schema: &Value, instance: &Value) -> Result<(), Vec<String>> {
    let validator = jsonschema::validator_for(schema).map_err(|e| vec![format!("invalid schema: {}", e)])?;
    let errors: Vec<String> = validator.iter_errors(instance).map(|e| format!("{} at {}", e, e.instance_path())).collect();
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

async fn ask_json(core: &Core, m: &ModelCfg, system: &str, user: &str, schema: &Value, images: &[String]) -> Res<Value> {
    let clean = redact::redact_for_llm(user, &[]);
    let mut last_err = String::new();
    for attempt in 0..2 {
        let prompt = if attempt == 0 { clean.clone() } else { format!("{}\n\nYour previous answer was invalid: {}. Return ONLY valid JSON.", clean, last_err) };
        let text = chat(core, m, system, &prompt, images, true).await?;
        match extract_json(&text) {
            Some(v) => match validate_schema(schema, &v) {
                Ok(()) => return Ok(v),
                Err(e) => last_err = e.join("; "),
            },
            None => last_err = "not JSON".into(),
        }
    }
    Err(AppError::new("schema", format!("the model output failed JSON Schema validation: {}", last_err)))
}

fn memory_text(core: &Core) -> String {
    let (long, short) = (core.setting_bool("memory.long"), core.setting_bool("memory.short"));
    if !long && !short {
        return String::new();
    }
    let db = core.db.lock();
    let Ok(mut st) = db.prepare("SELECT scope,category,content FROM agent_memory WHERE enabled=1 ORDER BY created_at") else { return String::new() };
    let rows: Vec<(String, String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|i| i.filter_map(|x| x.ok()).collect()).unwrap_or_default();
    drop(st);
    rows.into_iter().filter(|(s, _, _)| (s == "long" && long) || (s == "short" && short)).map(|(_, c, t)| format!("- [{}] {}", c, redact::redact_for_llm(&t, &[]))).collect::<Vec<_>>().join("\n")
}

// ---------------- local fallbacks ----------------

pub fn fake_body(raw: &str) -> Option<String> {
    fn regen(v: &Value, hint: &str) -> Value {
        match v {
            Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), regen(x, k))).collect()),
            Value::Array(a) => Value::Array(a.iter().map(|x| regen(x, hint)).collect()),
            Value::String(s) => {
                let fmt = if s.len() == 36 && s.matches('-').count() == 4 { "uuid" } else if s.ends_with('Z') && s.contains('T') { "date-time" } else { "" };
                openapi::string_example(&json!({"format": fmt}), hint)
            }
            Value::Number(n) => {
                if n.is_i64() { json!(rand_range(1, 20)) } else { json!(rand_range(100, 99900) as f64 / 100.0) }
            }
            other => other.clone(),
        }
    }
    let v: Value = serde_json::from_str(raw).ok()?;
    serde_json::to_string_pretty(&regen(&v, "")).ok()
}

pub fn suggest_assertions(def: &RequestDef, result: Option<&Value>) -> Vec<Assertion> {
    let mut out = vec![];
    let status = result.and_then(|r| r["status"].as_i64()).filter(|s| *s > 0).unwrap_or(200);
    out.push(Assertion { id: "ai-status".into(), name: format!("Status is {}", status), kind: "status".into(), op: "eq".into(), expected: json!(status), enabled: true, ..Default::default() });
    if let Some(body) = result.and_then(|r| r["body"].as_str()).and_then(|b| serde_json::from_str::<Value>(b).ok()) {
        if let Some(m) = body.as_object() {
            for (k, v) in m.iter().take(4) {
                out.push(Assertion { id: format!("ai-type-{}", k), name: format!("$.{} is {}", k, jsonpath::type_name(v)), kind: "jsonpath".into(), target: format!("$.{}", k), op: "type_is".into(), expected: json!(jsonpath::type_name(v)), enabled: true });
                if let Some(inner) = v.as_object().filter(|_| k == "data") {
                    for (ik, iv) in inner.iter().take(3) {
                        out.push(Assertion { id: format!("ai-type-data-{}", ik), name: format!("$.data.{} is {}", ik, jsonpath::type_name(iv)), kind: "jsonpath".into(), target: format!("$.data.{}", ik), op: "type_is".into(), expected: json!(jsonpath::type_name(iv)), enabled: true });
                    }
                }
            }
        }
    } else {
        for f in def.body.raw.lines().take(0) {
            let _ = f;
        }
    }
    out.push(Assertion { id: "ai-time".into(), name: "Responds within 1s".into(), kind: "time_lt".into(), op: "lt".into(), expected: json!(1000), enabled: true, ..Default::default() });
    out
}

pub fn explain_assertion(a: &Value, result: &Value) -> String {
    let msg = a["message"].as_str().unwrap_or("");
    let status = result["status"].as_i64().unwrap_or(0);
    if status == 0 {
        return format!("The request got no response ({}). Check that the target is running, the baseUrl variable points at it, and the timeout is long enough.", result["error"].as_str().unwrap_or("network error"));
    }
    if msg.contains("integer") && msg.contains("string") {
        return format!("Type mismatch: {}. The values look equal as text, but the assertion compares typed JSON values, so the number 2 and the string \"2\" differ. Change the expected value type or fix the API.", msg);
    }
    if msg.contains("not found") {
        return format!("{}. The response (status {}) does not contain that JSON path. Compare the path with the Body tab; envelopes such as $.data.* are a common cause.", msg, status);
    }
    if msg.contains("expected") {
        return format!("{}. Actual status was {}. If this is an expected negative case (401/404), set the status assertion to that code instead.", msg, status);
    }
    format!("Assertion failed: {} (status {}).", msg, status)
}

pub fn diagnose_stress(summary: &Value) -> String {
    let g = |k: &str| summary[k].as_f64();
    let (p95, p99, err) = (g("p95"), g("p99"), g("error_rate").unwrap_or(0.0));
    let mut parts = vec![format!("{} requests, avg {:.0} req/s, peak {} req/s, P95 {} ms, P99 {} ms, error rate {:.1}%.", summary["total"], g("qps_avg").unwrap_or(0.0), summary["qps_peak"], p95.map(|v| format!("{:.0}", v)).unwrap_or("—".into()), p99.map(|v| format!("{:.0}", v)).unwrap_or("—".into()), err * 100.0)];
    if summary["circuit_broken"].as_bool().unwrap_or(false) {
        parts.push(format!("The circuit breaker tripped at second {} (error rate {:.0}%). Look at the 5xx / timeout slices in the observability drill-down.", summary["circuit_at_s"], summary["circuit_rate"].as_f64().unwrap_or(0.0)));
    }
    if let Some(c) = summary["categories"].as_object() {
        let s5 = c.get("server_error").and_then(|v| v.as_i64()).unwrap_or(0);
        let to = c.get("timeout").and_then(|v| v.as_i64()).unwrap_or(0);
        let rl = c.get("rate_limit").and_then(|v| v.as_i64()).unwrap_or(0);
        if s5 > 0 { parts.push(format!("{} responses were 5xx: check server logs and Mock chaos presets (503 jitter / high-risk faults).", s5)); }
        if to > 0 { parts.push(format!("{} requests timed out or lost the connection: raise the timeout or reduce concurrency to find the knee.", to)); }
        if rl > 0 { parts.push(format!("{} responses were 429: the target rate limit is lower than the offered load.", rl)); }
    }
    if p95.map(|v| v >= 500.0).unwrap_or(false) { parts.push("P95 above 500 ms suggests queueing: compare with a lower VU count to see where latency starts to rise.".into()); }
    if err < 0.01 && !p95.map(|v| v >= 500.0).unwrap_or(false) { parts.push("The target held this load without visible degradation; try a higher VU count or the spike model.".into()); }
    parts.join(" ")
}

pub fn mock_rule_from_prompt(prompt: &str) -> Value {
    let status = Regex::new(r"\b([1-5]\d\d)\b").unwrap().captures(prompt).and_then(|c| c[1].parse::<i64>().ok()).unwrap_or(200);
    let delay = Regex::new(r"(\d{2,5})\s*(?:ms|毫秒)").unwrap().captures(prompt).and_then(|c| c[1].parse::<i64>().ok()).or_else(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:s|秒)").unwrap().captures(prompt).and_then(|c| c[1].parse::<f64>().ok().map(|f| (f * 1000.0) as i64))).unwrap_or(0);
    let prob = Regex::new(r"(\d{1,3})\s*%").unwrap().captures(prompt).and_then(|c| c[1].parse::<f64>().ok()).map(|p| (p / 100.0).clamp(0.0, 1.0)).unwrap_or(0.0);
    let mut conds = vec![];
    if let Some(c) = Regex::new(r"(?:缺少|缺失|没有|missing)\s*([A-Za-z_][\w]*)").unwrap().captures(prompt) {
        conds.push(json!({"source": "body", "key": format!("$.{}", &c[1]), "op": "not_exists", "value": ""}));
    }
    if let Some(c) = Regex::new(r"(?i)header\s+([A-Za-z-]+)").unwrap().captures(prompt) {
        conds.push(json!({"source": "header", "key": &c[1], "op": "exists", "value": ""}));
    }
    let body = if status >= 400 { format!("{{\"code\":\"ERROR\",\"message\":\"{}\"}}", prompt.chars().take(40).collect::<String>().replace('"', "'")) } else { "{\"code\":\"OK\",\"data\":{}}".to_string() };
    json!({"name": prompt.chars().take(24).collect::<String>(), "logic": "AND", "conditions": conds, "status": status, "body": body, "headers": [], "delay_min": delay, "delay_max": delay, "fault_rate": if status >= 500 { prob } else { 0.0 }, "fault_status": 503})
}

// ---------------- change objects (Diff + confirm) ----------------

pub fn change_schema() -> Value {
    json!({
        "type": "object", "required": ["type"],
        "oneOf": [
            {"properties": {"type": {"const": "add_assertions"}, "request_id": {"type": "string", "minLength": 1},
                "assertions": {"type": "array", "minItems": 1, "items": {"type": "object", "required": ["kind", "op"], "properties": {"kind": {"enum": ["status", "jsonpath", "header", "body_contains", "time_lt"]}, "op": {"type": "string"}, "target": {"type": "string"}, "id": {"type": "string"}, "name": {"type": "string"}}}}}, "required": ["request_id", "assertions"]},
            {"properties": {"type": {"const": "mock_rule"}, "route_id": {"type": "string", "minLength": 1},
                "rule": {"type": "object", "required": ["status"], "properties": {"status": {"type": "integer", "minimum": 100, "maximum": 599}, "body": {"type": "string"}, "name": {"type": "string"}, "conditions": {"type": "array"}, "delay_min": {"type": "integer", "minimum": 0}, "delay_max": {"type": "integer", "minimum": 0}, "fault_rate": {"type": "number", "minimum": 0, "maximum": 1}}}}, "required": ["route_id", "rule"]},
            {"properties": {"type": {"const": "set_body"}, "request_id": {"type": "string", "minLength": 1}, "raw": {"type": "string"}}, "required": ["request_id", "raw"]}
        ]
    })
}

fn describe_change(core: &Core, ch: &Value) -> Res<Value> {
    match ch["type"].as_str().unwrap_or("") {
        "add_assertions" => {
            let def = { let db = core.db.lock(); requests::load_request(&db, ch["request_id"].as_str().unwrap_or(""))? };
            let before: Vec<String> = def.assertions.iter().map(|a| format!("{} {} {} {}", a.kind, a.target, a.op, a.expected)).collect();
            let mut after = before.clone();
            for a in ch["assertions"].as_array().cloned().unwrap_or_default() {
                after.push(format!("+ {} {} {} {}", a["kind"].as_str().unwrap_or(""), a["target"].as_str().unwrap_or(""), a["op"].as_str().unwrap_or(""), a["expected"]));
            }
            Ok(json!({"title": format!("Add {} assertion(s) to `{}`", ch["assertions"].as_array().map(|a| a.len()).unwrap_or(0), def.name), "before": before.join("\n"), "after": after.join("\n")}))
        }
        "mock_rule" => {
            let r = &ch["rule"];
            Ok(json!({"title": "Add Mock rule", "before": "", "after": format!("{} -> {}\n{}", r["name"].as_str().unwrap_or(""), r["status"], r["body"].as_str().unwrap_or(""))}))
        }
        "set_body" => {
            let def = { let db = core.db.lock(); requests::load_request(&db, ch["request_id"].as_str().unwrap_or(""))? };
            Ok(json!({"title": format!("Replace the body of `{}`", def.name), "before": def.body.raw, "after": ch["raw"]}))
        }
        other => Err(AppError::bad(format!("unknown change type `{}`", other))),
    }
}

async fn apply_change(core: &Arc<Core>, ch: &Value) -> Res<Value> {
    match ch["type"].as_str().unwrap_or("") {
        "add_assertions" => {
            let id = ch["request_id"].as_str().unwrap_or("");
            let mut def = { let db = core.db.lock(); requests::load_request(&db, id)? };
            let mut n = 0;
            for a in ch["assertions"].as_array().cloned().unwrap_or_default() {
                let mut asr: Assertion = serde_json::from_value(a)?;
                if asr.id.is_empty() { asr.id = new_id("a"); }
                asr.enabled = true;
                if !def.assertions.iter().any(|x| x.id == asr.id) { def.assertions.push(asr); n += 1; }
            }
            let db = core.db.lock();
            requests::save_request(&db, def)?;
            Ok(json!({"applied": n}))
        }
        "mock_rule" => {
            let r = mock::dispatch(core, "mock.saveRule", &json!({"route_id": ch["route_id"], "rule": ch["rule"]})).await?;
            Ok(json!({"applied": 1, "rule_id": r["id"]}))
        }
        "set_body" => {
            let id = ch["request_id"].as_str().unwrap_or("");
            let mut def = { let db = core.db.lock(); requests::load_request(&db, id)? };
            def.body.mode = "raw".into();
            def.body.raw = ch["raw"].as_str().unwrap_or("").to_string();
            let db = core.db.lock();
            requests::save_request(&db, def)?;
            Ok(json!({"applied": 1}))
        }
        other => Err(AppError::bad(format!("unknown change type `{}`", other))),
    }
}

// ---------------- copilot ----------------

fn find_local_path(text: &str) -> Option<String> {
    let re = Regex::new(r#"([A-Za-z]:\\[^\s"'<>|*?]+)"#).unwrap();
    re.captures(text).map(|c| c[1].trim_end_matches(['，', '。', ',', ';']).to_string())
}

/// Short-term session memory (FR-54). A session is the lifetime of the app process, or until the user
/// clears it. The dialogue buffer lives only in RAM and keeps the last `CHAT_BUFFER_ROUNDS` rounds.
pub const CHAT_BUFFER_ROUNDS: usize = 6;
fn record_round(core: &Core, user: &str, reply: &str) {
    let mut buf = core.chat_buffer.lock();
    buf.push((redact::redact_for_llm(user, &[]), redact::redact_for_llm(reply, &[])));
    while buf.len() > CHAT_BUFFER_ROUNDS {
        buf.remove(0);
    }
}
/// The buffered dialogue as prompt text. Empty unless `memory.short` is on.
fn short_context(core: &Core) -> String {
    if !core.setting_bool("memory.short") {
        return String::new();
    }
    let buf = core.chat_buffer.lock();
    buf.iter().map(|(u, r)| format!("User: {}\nAssistant: {}", redact::redact_for_llm(u, &[]), redact::redact_for_llm(&truncate_chars(r, 800), &[]))).collect::<Vec<_>>().join("\n")
}
/// Empties the dialogue buffer and every `scope='short'` memory. Returns (rounds, memories) removed.
pub fn clear_session(core: &Core) -> (usize, usize) {
    let rounds = {
        let mut buf = core.chat_buffer.lock();
        let n = buf.len();
        buf.clear();
        n
    };
    let rows = core.db.lock().execute("DELETE FROM agent_memory WHERE scope='short'", []).unwrap_or(0);
    (rounds, rows)
}
async fn copilot(core: &Arc<Core>, p: &Value) -> Res<Value> {
    let has_images = !arr(p, "images").is_empty();
    let user = req_s(p, "message")?.to_string();
    let out = copilot_turn(core, p).await?;
    if !has_images && core.setting_bool("memory.short") {
        if let Some(reply) = out["reply"].as_str() {
            record_round(core, &user, reply);
        }
    }
    Ok(out)
}
async fn copilot_turn(core: &Arc<Core>, p: &Value) -> Res<Value> {
    let user = req_s(p, "message")?.to_string();
    let ctx = p.get("context").cloned().unwrap_or(json!({}));
    let images: Vec<String> = arr(p, "images").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    if !images.is_empty() {
        // screenshots go only to a vision model, and only after the user masked secrets in the annotator
        let m = match default_model(core).filter(|m| m.vision) {
            Some(m) => m,
            None => return Ok(json!({"reply": "Sending a screenshot needs a vision-capable model. Configure one in Settings > AI models and tick Vision; nothing was sent.", "source": "local"})),
        };
        let sys = format!("You analyse API debugging screenshots. Answer in {}. Point out the faulty field or status and a concrete fix.", if core.setting("ui.locale") == "en-US" { "English" } else { "Simplified Chinese" });
        let text = chat(core, &m, &sys, &redact::redact_for_llm(&user, &[]), &images, false).await?;
        return Ok(json!({"reply": text, "source": "model", "model": m.name}));
    }
    // "remember for this session: ..." writes a short-term memory that is cleared at the next start
    if let Some(c) = Regex::new(r"(?i)^(?:临时记住|本次记住|remember for this session)[:：\s]+(.+)$").unwrap().captures(user.trim()) {
        if !core.setting_bool("memory.short") {
            return Ok(json!({"reply": "Short-term memory is switched off in Settings > Memory, so nothing was saved.", "source": "local"}));
        }
        let text = redact::redact_for_llm(c[1].trim(), &[]);
        let db = core.db.lock();
        db.execute("INSERT INTO agent_memory(id,scope,category,content) VALUES(?1,'short','session',?2)", rusqlite::params![new_id("mem"), text])?;
        return Ok(json!({"reply": format!("Remembered for this run only: {}", text), "source": "local"}));
    }
    // memory: "remember: ..."
    if core.setting_bool("memory.auto") {
        if let Some(c) = Regex::new(r"(?i)^(?:记住|remember)[:：\s]+(.+)$").unwrap().captures(user.trim()) {
            let text = redact::redact_for_llm(c[1].trim(), &[]);
            let db = core.db.lock();
            db.execute("INSERT INTO agent_memory(id,scope,category,content) VALUES(?1,'long','learned',?2)", rusqlite::params![new_id("mem"), text])?;
            return Ok(json!({"reply": format!("Saved to long-term memory: {}", text), "source": "local"}));
        }
    }
    // a local path in chat first shows the read-only confirmation card (FR-08); no file is read here
    if let Some(path) = find_local_path(&user) {
        let pv = tokio::task::spawn_blocking({ let pp = path.clone(); move || scanner::dispatch(&json!({"paths": [pp]}), "ai.scanPreview") }).await.map_err(|e| AppError::internal(e.to_string()))?;
        return match pv {
            Ok(preview) => Ok(json!({"reply": format!("I found a local directory: {}. Confirm the read-only scan below; nothing has been read yet.", path), "source": "local", "scan_card": {"paths": [path], "preview": preview}})),
            Err(e) => Ok(json!({"reply": format!("I cannot use that path: {}", e.message), "source": "local"})),
        };
    }
    let lower = user.to_lowercase();
    let req_id = ctx["request_id"].as_str().unwrap_or("");
    let mut changes: Vec<Value> = vec![];
    let mut local_reply = String::new();
    if !req_id.is_empty() && (lower.contains("断言") || lower.contains("assert")) {
        let def = { let db = core.db.lock(); requests::load_request(&db, req_id).ok() };
        if let Some(def) = def {
            let sug = suggest_assertions(&def, ctx.get("last_result"));
            changes.push(json!({"type": "add_assertions", "request_id": req_id, "assertions": sug}));
            local_reply = format!("I drafted {} assertions from the last response. Review the diff and confirm to apply.", sug.len());
        }
    } else if !req_id.is_empty() && (lower.contains("造数") || lower.contains("报文") || lower.contains("body")) {
        let def = { let db = core.db.lock(); requests::load_request(&db, req_id).ok() };
        if let Some(raw) = def.and_then(|d| fake_body(&d.body.raw)) {
            changes.push(json!({"type": "set_body", "request_id": req_id, "raw": raw}));
            local_reply = "I regenerated realistic values for the current body. Review the diff and confirm.".into();
        }
    } else if let Some(route) = ctx["route_id"].as_str().filter(|r| !r.is_empty() && (lower.contains("mock") || lower.contains("规则") || lower.contains("返回"))) {
        changes.push(json!({"type": "mock_rule", "route_id": route, "rule": mock_rule_from_prompt(&user)}));
        local_reply = "I turned your sentence into a Mock rule. Review the diff and confirm.".into();
    } else if lower.contains("压测") || lower.contains("瓶颈") || lower.contains("stress") || lower.contains("诊断") {
        let batch = { let db = core.db.lock(); db.query_row("SELECT summary_json FROM test_run_batch WHERE run_kind='stress' ORDER BY created_at DESC LIMIT 1", [], |r| r.get::<_, String>(0)).ok() };
        local_reply = match batch.and_then(|s| serde_json::from_str::<Value>(&s).ok()) { Some(s) => diagnose_stress(&s), None => "There is no stress run yet. Start one from an API's stress tab.".into() };
    }
    for c in &changes {
        validate_schema(&change_schema(), c).map_err(|e| AppError::new("schema", e.join("; ")))?;
    }
    let diffs: Vec<Value> = changes.iter().filter_map(|c| describe_change(core, c).ok().map(|d| json!({"change": c, "diff": d}))).collect();
    if let Some(m) = default_model(core) {
        let sys = format!("You are APIstein's API testing copilot. Answer in {}. Be concise and concrete.\nWorkspace memory:\n{}", if core.setting("ui.locale") == "en-US" { "English" } else { "Simplified Chinese" }, memory_text(core));
        let recent = short_context(core);
        let recent = if recent.is_empty() { String::new() } else { format!("Recent conversation (this run only):\n{}\n", recent) };
        let prompt = format!("Context: {}\n{}User: {}", redact::redact_for_llm(&ctx.to_string(), &[]), recent, redact::redact_for_llm(&user, &[]));
        match chat(core, &m, &sys, &prompt, &[], false).await {
            Ok(text) => return Ok(json!({"reply": text, "source": "model", "model": m.name, "changes": diffs})),
            Err(e) => {
                let note = format!("(model `{}` unavailable: {}; answering with local rules)", m.name, e.message);
                let reply = if local_reply.is_empty() { format!("{} {}", note, "I can draft assertions, regenerate bodies, turn a sentence into a Mock rule, or diagnose the last stress run.") } else { format!("{} {}", local_reply, note) };
                return Ok(json!({"reply": reply, "source": "local", "changes": diffs}));
            }
        }
    }
    let reply = if local_reply.is_empty() { "No model is configured, so I answer with local rules. I can draft assertions (\"补断言\"), regenerate a body (\"造数\"), turn a sentence into a Mock rule (\"mock 返回 404\"), diagnose the last stress run (\"压测诊断\"), or preview a local directory when you paste its path.".to_string() } else { local_reply };
    Ok(json!({"reply": reply, "source": "local", "changes": diffs}))
}

pub fn memory_markdown(core: &Core) -> Res<String> {
    let rows: Vec<(String, String, String, bool)> = {
        let db = core.db.lock();
        // memory.md is the shareable long-term file; short-term session memory never leaves the process
        let mut st = db.prepare("SELECT scope,category,content,enabled FROM agent_memory WHERE scope='long' ORDER BY category, created_at")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? == 1)))?.collect::<Result<_, _>>()?;
        v
    };
    let mut md = String::from("# APIstein workspace memory\n\n");
    let mut cats: Vec<&String> = rows.iter().map(|r| &r.1).collect();
    cats.sort();
    cats.dedup();
    for c in cats {
        md.push_str(&format!("## {}\n\n", c));
        for (scope, cat, content, en) in &rows {
            if cat == c {
                md.push_str(&format!("- [{}]{} {}\n", scope, if *en { "" } else { " (disabled)" }, redact::redact_for_llm(content, &[])));
            }
        }
        md.push('\n');
    }
    Ok(md)
}

// ---------------- dispatch ----------------

pub async fn parse_image_doc(core: &Arc<Core>, p: &Value) -> Res<Value> {
    let m = default_model(core).filter(|m| m.vision).ok_or_else(|| AppError::new("no_vision_model", "Screenshot recognition needs a vision-capable model. Configure one in Settings > AI models and tick Vision."))?;
    let data = s(p, "content_or_path").or(s(p, "content")).unwrap_or("").to_string();
    if !data.starts_with("data:image/") {
        return Err(AppError::bad("expected an image data URL"));
    }
    let schema = json!({"type": "object", "required": ["operations"], "properties": {"operations": {"type": "array", "items": {"type": "object", "required": ["method", "path"], "properties": {"method": {"enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]}, "path": {"type": "string"}, "name": {"type": "string"}, "summary": {"type": "string"}}}}}});
    let out = ask_json(core, &m, "You read API documentation screenshots and return the endpoints as JSON {\"operations\":[{method,path,name,summary}]}. Never include credentials.", "List the endpoints in this image.", &schema, &[data]).await?;
    let ops: Vec<ApiOp> = out["operations"].as_array().cloned().unwrap_or_default().into_iter().map(|o| ApiOp { method: o["method"].as_str().unwrap_or("GET").into(), path: o["path"].as_str().unwrap_or("/").into(), name: o["name"].as_str().unwrap_or("").into(), summary: o["summary"].as_str().unwrap_or("").into(), doc_source: "Screenshot".into(), confidence: 0.7, origin: "image".into(), module: "default".into(), success_status: 200, ..Default::default() }).map(|mut o| { if o.name.is_empty() { o.name = format!("{} {}", o.method, o.path); } o.id = format!("op-{}", op_key(&o.method, &o.path).replace([' ', '/', '{', '}'], "-").trim_matches('-')); o }).collect();
    Ok(docimport::parsed_json(&docimport::Parsed { title: "Screenshot import".into(), base_url: String::new(), ops, notes: vec![format!("recognised by {}", m.name)], redactions: 0 }, "image"))
}

pub async fn dispatch(core: &Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "settings.models" => {
            let list = list_models(core)?;
            let models: Vec<Value> = list.iter().map(|(m, d)| model_json(m, *d, api_key(core, m).is_some())).collect();
            Ok(json!({"models": models, "presets": presets()}))
        }
        "settings.saveModel" => {
            let m = p.get("model").unwrap_or(p);
            let id = s(m, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("llm"));
            let use_kc = b(m, "use_keychain").unwrap_or(true);
            {
                let db = core.db.lock();
                let first: i64 = db.query_row("SELECT count(*) FROM llm_model", [], |r| r.get(0))?;
                db.execute(
                    "INSERT INTO llm_model(id,name,provider,base_url,model,temperature,max_tokens,vision,use_keychain,is_default) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                     ON CONFLICT(id) DO UPDATE SET name=excluded.name,provider=excluded.provider,base_url=excluded.base_url,model=excluded.model,temperature=excluded.temperature,max_tokens=excluded.max_tokens,vision=excluded.vision,use_keychain=excluded.use_keychain",
                    rusqlite::params![id, s_or(m, "name", "Model"), s_or(m, "provider", "openai"), s_or(m, "base_url", ""), s_or(m, "model", ""), m.get("temperature").and_then(|x| x.as_f64()).unwrap_or(0.2), i(m, "max_tokens").unwrap_or(4096), b(m, "vision").unwrap_or(false) as i64, use_kc as i64, (first == 0) as i64],
                )?;
            }
            if let Some(k) = s(m, "api_key") {
                if k != redact::MASK {
                    if use_kc {
                        if k.is_empty() { secrets::delete(&format!("llm/{}/api_key", id)); } else { secrets::put(&format!("llm/{}/api_key", id), k)?; }
                        core.session_keys.lock().remove(&id);
                    } else {
                        secrets::delete(&format!("llm/{}/api_key", id));
                        core.session_keys.lock().insert(id.clone(), k.to_string());
                    }
                }
            }
            Ok(json!({"id": id}))
        }
        "settings.deleteModel" => {
            let id = req_s(p, "id")?;
            secrets::delete(&format!("llm/{}/api_key", id));
            core.session_keys.lock().remove(id);
            let db = core.db.lock();
            db.execute("DELETE FROM llm_model WHERE id=?1", [id])?;
            Ok(json!({"deleted": id}))
        }
        "settings.setDefaultModel" => {
            let id = req_s(p, "id")?;
            let db = core.db.lock();
            db.execute("UPDATE llm_model SET is_default=0", [])?;
            db.execute("UPDATE llm_model SET is_default=1 WHERE id=?1", [id])?;
            Ok(json!({"default": id}))
        }
        "settings.testModel" => {
            let id = req_s(p, "id")?;
            let m = list_models(core)?.into_iter().find(|(m, _)| m.id == id).map(|(m, _)| m).ok_or_else(|| AppError::not_found("model not found"))?;
            let t0 = std::time::Instant::now();
            let reply = chat(core, &m, "Reply with the single word: pong", "ping", &[], false).await?;
            Ok(json!({"ok": true, "latency_ms": t0.elapsed().as_millis() as u64, "reply": truncate_chars(&reply, 80)}))
        }
        "settings.memory" => {
            let db = core.db.lock();
            let mut st = db.prepare("SELECT id,scope,category,content,enabled FROM agent_memory ORDER BY created_at, rowid")?;
            let items: Vec<Value> = st.query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "scope": r.get::<_, String>(1)?, "category": r.get::<_, String>(2)?, "content": r.get::<_, String>(3)?, "enabled": r.get::<_, i64>(4)? == 1}))).map(|i| i.filter_map(|x| x.ok()).collect()).unwrap_or_default();
            Ok(json!({"items": items}))
        }
        "settings.saveMemory" => {
            let it = p.get("item").unwrap_or(p);
            let id = s(it, "id").filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| new_id("mem"));
            let db = core.db.lock();
            db.execute(
                "INSERT INTO agent_memory(id,scope,category,content,enabled) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET scope=excluded.scope,category=excluded.category,content=excluded.content,enabled=excluded.enabled",
                rusqlite::params![id, s_or(it, "scope", "long"), s_or(it, "category", "general"), redact::redact_for_llm(req_s(it, "content")?, &[]), b(it, "enabled").unwrap_or(true) as i64],
            )?;
            Ok(json!({"id": id}))
        }
        "settings.deleteMemory" => {
            let db = core.db.lock();
            db.execute("DELETE FROM agent_memory WHERE id=?1", [req_s(p, "id")?])?;
            Ok(json!({"ok": true}))
        }
        "ai.clearSession" => {
            let (rounds, memories) = clear_session(core);
            Ok(json!({"cleared_rounds": rounds, "cleared_memories": memories}))
        }
        "settings.exportMemory" => {
            let md = memory_markdown(core)?;
            let dir = core.data_dir.join(".apistein");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("memory.md");
            std::fs::write(&path, &md)?;
            Ok(json!({"path": path.to_string_lossy(), "content": md, "filename": "memory.md"}))
        }
        "ai.enhance" => {
            let m = default_model(core).ok_or_else(|| AppError::new("no_model", "no AI model is configured"))?;
            let ops: Vec<ApiOp> = serde_json::from_value(p.get("operations").cloned().unwrap_or(json!([])))?;
            // only the selected endpoints and their DTO fragments leave the app, never more than 512 KiB
            let compact: Vec<Value> = ops.iter().map(|o| json!({"key": format!("{} {}", o.method, o.path), "name": o.name, "summary": o.summary, "params": o.params.iter().map(|x| format!("{} {}", x.location, x.name)).collect::<Vec<_>>(), "body": o.body.as_ref().map(|b| b.schema.clone()), "dto": truncate_chars(&o.dto_source, 2000)})).collect();
            let text = redact::redact_for_llm(&serde_json::to_string(&compact)?, &[]);
            if text.len() > MAX_PROMPT_BYTES {
                return Err(AppError::bad("the selected endpoints exceed the 512 KiB AI input limit; select fewer"));
            }
            let schema = json!({"type": "object", "required": ["operations"], "properties": {"operations": {"type": "array", "items": {"type": "object", "required": ["key", "name"], "properties": {"key": {"type": "string"}, "name": {"type": "string", "minLength": 1, "maxLength": 80}, "summary": {"type": "string"}}}}}});
            let out = ask_json(core, &m, &format!("You improve API names for a Chinese-speaking team. Return JSON {{\"operations\":[{{key,name,summary}}]}} with concise Chinese business names. Memory:\n{}", memory_text(core)), &format!("Endpoints: {}\nExtra request: {}", text, s_or(p, "supplement", "")), &schema, &[]).await?;
            let mut ops = ops;
            for o in ops.iter_mut() {
                let key = format!("{} {}", o.method, o.path);
                if let Some(n) = out["operations"].as_array().and_then(|a| a.iter().find(|x| x["key"] == key.as_str())) {
                    if let Some(name) = n["name"].as_str() { o.name = name.to_string(); o.doc_source = format!("AI ({})", m.name); }
                    if let Some(sm) = n["summary"].as_str().filter(|x| !x.is_empty()) { o.summary = sm.to_string(); }
                }
            }
            Ok(json!({"operations": ops, "model": m.name}))
        }
        "ai.generateBody" => {
            let def: RequestDef = serde_json::from_value(p.get("request").cloned().unwrap_or(Value::Null))?;
            if let Some(m) = default_model(core) {
                let schema = json!({"type": "object"});
                if let Ok(v) = ask_json(core, &m, "Generate one realistic JSON request body (real-looking UUIDs, ISO dates, phone numbers). Return only the JSON object.", &format!("Endpoint: {} {}\nCurrent body: {}", def.method, def.url, def.body.raw), &schema, &[]).await {
                    return Ok(json!({"body": serde_json::to_string_pretty(&v)?, "source": "model"}));
                }
            }
            let body = fake_body(&def.body.raw).ok_or_else(|| AppError::bad("the current body is not a JSON object; write one first"))?;
            Ok(json!({"body": body, "source": "local"}))
        }
        "ai.suggestAssertions" => {
            let def: RequestDef = serde_json::from_value(p.get("request").cloned().unwrap_or(Value::Null))?;
            Ok(json!({"assertions": suggest_assertions(&def, p.get("result").filter(|v| !v.is_null())), "source": "local"}))
        }
        "ai.explainAssertion" => Ok(json!({"text": explain_assertion(p.get("assertion").unwrap_or(&Value::Null), p.get("result").unwrap_or(&Value::Null)), "source": "local"})),
        "ai.diagnoseStress" => {
            let id = req_s(p, "batch_id")?;
            let summary: Value = {
                let db = core.db.lock();
                let t: String = db.query_row("SELECT summary_json FROM test_run_batch WHERE id=?1", [id], |r| r.get(0)).map_err(|_| AppError::not_found("batch not found"))?;
                serde_json::from_str(&t)?
            };
            Ok(json!({"text": diagnose_stress(&summary), "source": "local"}))
        }
        "ai.generateMock" => {
            let route = req_s(p, "route_id")?;
            let change = json!({"type": "mock_rule", "route_id": route, "rule": mock_rule_from_prompt(req_s(p, "prompt")?)});
            validate_schema(&change_schema(), &change).map_err(|e| AppError::new("schema", e.join("; ")))?;
            Ok(json!({"change": change, "diff": describe_change(core, &change)?, "source": "local"}))
        }
        "ai.previewChange" => {
            let ch = p.get("change").cloned().unwrap_or(Value::Null);
            validate_schema(&change_schema(), &ch).map_err(|e| AppError::new("schema", e.join("; ")))?;
            describe_change(core, &ch)
        }
        "ai.applyChange" => {
            if b(p, "confirmed") != Some(true) {
                return Err(AppError::confirm("ai.applyChange requires `confirmed: true` after the user reviewed the diff"));
            }
            let ch = p.get("change").cloned().unwrap_or(Value::Null);
            validate_schema(&change_schema(), &ch).map_err(|e| AppError::new("schema", e.join("; ")))?;
            apply_change(core, &ch).await
        }
        "ai.suggestAnomalyCases" => {
            let def: RequestDef = serde_json::from_value(p.get("request").cloned().unwrap_or(Value::Null))?;
            let mut cases: Vec<Value> = vec![];
            if let Some(Value::Object(m)) = serde_json::from_str::<Value>(&def.body.raw).ok() {
                let strings: Vec<&String> = m.iter().filter(|(_, v)| v.is_string()).map(|(k, _)| k).collect();
                let dicts = super::anomaly::builtin_dicts();
                if let Some(k) = strings.first() {
                    let d = dicts.iter().find(|d| d.0 == "dict-injection").unwrap();
                    cases.extend(super::anomaly::fuzz_cases(&def, d.0, &d.2[..3], "body", &format!("$.{}", k), &[400, 422])?);
                }
                if let Some(k) = strings.get(1).or(strings.first()) {
                    let d = dicts.iter().find(|d| d.0 == "dict-boundary").unwrap();
                    cases.extend(super::anomaly::fuzz_cases(&def, d.0, &d.2[..2], "body", &format!("$.{}", k), &[400, 413, 422])?);
                }
            }
            let mut ct = json!({"id": "ai-ct-text", "group": "param", "name": "Content-Type text/plain with a JSON body", "enabled": true, "custom": false, "mutation": {"kind": "replace_header", "target": "Content-Type", "value": "text/plain"}, "expect": {"status_in": [400, 415, 422], "forbid_5xx": true}});
            if def.body.mode == "raw" { ct["group"] = json!("param"); cases.push(ct); }
            for c in &cases { super::anomaly::validate_case(c).map_err(AppError::bad)?; }
            Ok(json!({"cases": cases, "source": "local"}))
        }
        "ai.chat" => copilot(core, p).await,
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_objects_must_match_the_json_schema() {
        let good = json!({"type": "mock_rule", "route_id": "r1", "rule": {"status": 404, "body": "{}"}});
        assert!(validate_schema(&change_schema(), &good).is_ok());
        let bad = json!({"type": "mock_rule", "route_id": "r1", "rule": {"status": 999}});
        assert!(validate_schema(&change_schema(), &bad).is_err());
        let bad2 = json!({"type": "add_assertions", "request_id": "x", "assertions": []});
        assert!(validate_schema(&change_schema(), &bad2).is_err());
        let bad3 = json!({"type": "drop_database"});
        assert!(validate_schema(&change_schema(), &bad3).is_err());
    }

    #[test]
    fn local_helpers_work_without_a_model() {
        let body = fake_body(r#"{"customerId":"6f1a0f0e-1d2c-4c33-9a38-2f6b6a8a3c01","phone":"x","quantity":3}"#).unwrap();
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_ne!(v["customerId"], "6f1a0f0e-1d2c-4c33-9a38-2f6b6a8a3c01");
        assert_eq!(v["customerId"].as_str().unwrap().len(), 36);
        assert!(v["quantity"].is_i64());
        let r = mock_rule_from_prompt("缺少 customerId 时返回 400");
        assert_eq!(r["status"], 400);
        assert_eq!(r["conditions"][0]["key"], "$.customerId");
        let r = mock_rule_from_prompt("慢接口 返回 200 延迟 1500ms");
        assert_eq!(r["delay_min"], 1500);
        assert!(extract_json("```json\n{\"a\":1}\n```").is_some());
        assert_eq!(find_local_path("读取 E:\\workspace\\order-server 生成模拟，谢谢").as_deref(), Some("E:\\workspace\\order-server"));
        let e = explain_assertion(&json!({"message": "expected 2 == \"2\" (integer vs string)"}), &json!({"status": 200}));
        assert!(e.contains("Type mismatch"));
        let d = diagnose_stress(&json!({"total": 100, "qps_avg": 10.0, "qps_peak": 12, "p95": 800.0, "p99": 900.0, "error_rate": 0.3, "circuit_broken": true, "circuit_at_s": 4, "categories": {"server_error": 30}}));
        assert!(d.contains("circuit breaker") && d.contains("5xx"));
    }
}
