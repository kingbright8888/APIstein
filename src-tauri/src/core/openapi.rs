//! OpenAPI 3.x / Swagger 2.0 parsing into `ApiOp`, realistic example generation,
//! and export back to OpenAPI 3.0.3 (with `x-apistein-*`) and Markdown.
use super::model::*;
use super::template::{random_phone, value_to_string};
use super::util::{now_iso, rand_range, AppError, Res};
use serde_json::{json, Map, Value};

pub struct Spec {
    pub title: String,
    pub version: String,
    pub servers: Vec<String>,
    pub ops: Vec<ApiOp>,
}

pub fn parse_text(text: &str) -> Res<Value> {
    let t = text.trim_start_matches('\u{feff}').trim();
    if t.starts_with('{') {
        return serde_json::from_str(t).map_err(|e| AppError::bad(format!("invalid JSON spec: {}", e)));
    }
    serde_yaml_ng::from_str::<Value>(t).map_err(|e| AppError::bad(format!("invalid YAML spec: {}", e)))
}

pub fn parse(text: &str) -> Res<Spec> {
    let root = parse_text(text)?;
    let is3 = root.get("openapi").and_then(|v| v.as_str()).map(|s| s.starts_with('3')).unwrap_or(false);
    let is2 = root.get("swagger").and_then(|v| v.as_str()).map(|s| s.starts_with('2')).unwrap_or(false);
    if !is3 && !is2 {
        return Err(AppError::bad("not an OpenAPI 3.x or Swagger 2.0 document (missing `openapi` / `swagger`)"));
    }
    let title = root.pointer("/info/title").and_then(|v| v.as_str()).unwrap_or("Imported API").to_string();
    let version = root.pointer("/info/version").and_then(|v| v.as_str()).unwrap_or("1.0.0").to_string();
    let mut servers: Vec<String> = Vec::new();
    if is3 {
        if let Some(a) = root.get("servers").and_then(|v| v.as_array()) {
            for s in a {
                if let Some(u) = s.get("url").and_then(|u| u.as_str()) {
                    servers.push(u.to_string());
                }
            }
        }
    } else if let Some(host) = root.get("host").and_then(|v| v.as_str()) {
        let scheme = root.pointer("/schemes/0").and_then(|v| v.as_str()).unwrap_or("http");
        let base = root.get("basePath").and_then(|v| v.as_str()).unwrap_or("");
        servers.push(format!("{}://{}{}", scheme, host, base));
    }
    let mut ops = Vec::new();
    let global_security = root.get("security").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false);
    let paths = root.get("paths").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    for (path, item) in paths.iter() {
        let item = deref(&root, item);
        let common_params: Vec<Value> = item.get("parameters").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for m in ["get", "post", "put", "patch", "delete", "head", "options"] {
            let Some(opv) = item.get(m) else { continue };
            let opv = deref(&root, opv);
            ops.push(build_op(&root, is3, m, path, &opv, &common_params, global_security));
        }
    }
    Ok(Spec { title, version, servers, ops })
}

fn deref(root: &Value, v: &Value) -> Value {
    let mut cur = v.clone();
    for _ in 0..8 {
        let Some(r) = cur.get("$ref").and_then(|r| r.as_str()).map(|s| s.to_string()) else { break };
        let Some(ptr) = r.strip_prefix('#') else { break };
        match root.pointer(ptr) {
            Some(t) => cur = t.clone(),
            None => break,
        }
    }
    cur
}

fn build_op(root: &Value, is3: bool, method: &str, path: &str, op: &Value, common: &[Value], global_security: bool) -> ApiOp {
    let m = method.to_ascii_uppercase();
    let tags: Vec<String> = op.get("tags").and_then(|t| t.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let ext = |k: &str| op.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let summary = op.get("summary").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let description = op.get("description").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let op_id = op.get("operationId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name = if !summary.is_empty() {
        summary.clone()
    } else if !description.is_empty() {
        description.lines().next().unwrap_or("").chars().take(40).collect()
    } else if !op_id.is_empty() {
        op_id.clone()
    } else {
        format!("{} {}", m, path)
    };
    let mut params: Vec<ApiParam> = Vec::new();
    let mut body: Option<ApiBody> = None;
    let mut plist: Vec<Value> = common.to_vec();
    if let Some(a) = op.get("parameters").and_then(|v| v.as_array()) {
        plist.extend(a.iter().cloned());
    }
    for pv in plist {
        let p = deref(root, &pv);
        let loc = p.get("in").and_then(|v| v.as_str()).unwrap_or("query");
        if loc == "body" {
            let schema = deref(root, p.get("schema").unwrap_or(&Value::Null));
            let ex = example_from_schema(&schema, root, 0, "");
            body = Some(ApiBody { content_type: "application/json".into(), schema, example: ex });
            continue;
        }
        if loc == "formData" {
            continue;
        }
        let schema = if is3 { deref(root, p.get("schema").unwrap_or(&Value::Null)) } else { p.clone() };
        let ty = schema.get("type").and_then(|v| v.as_str()).unwrap_or("string").to_string();
        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let example = p.get("example").cloned().or_else(|| schema.get("example").cloned()).or_else(|| schema.get("default").cloned()).or_else(|| Some(example_from_schema(&schema, root, 0, &name)));
        params.push(ApiParam {
            name,
            location: loc.to_string(),
            required: p.get("required").and_then(|v| v.as_bool()).unwrap_or(loc == "path"),
            ty,
            default: schema.get("default").cloned(),
            example,
            description: p.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        });
    }
    if body.is_none() {
        if let Some(rb) = op.get("requestBody") {
            let rb = deref(root, rb);
            if let Some(content) = rb.get("content").and_then(|c| c.as_object()) {
                let (ct, media) = content
                    .iter()
                    .find(|(k, _)| k.contains("json"))
                    .or_else(|| content.iter().next())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .unwrap_or_default();
                let schema = deref(root, media.get("schema").unwrap_or(&Value::Null));
                let ex = media
                    .get("example")
                    .cloned()
                    .or_else(|| media.get("examples").and_then(|e| e.as_object()).and_then(|e| e.values().next()).and_then(|e| e.get("value").cloned()))
                    .unwrap_or_else(|| example_from_schema(&schema, root, 0, ""));
                body = Some(ApiBody { content_type: ct, schema, example: ex });
            }
        }
    }
    if body.is_none() && !is3 && matches!(m.as_str(), "POST" | "PUT" | "PATCH") {
        // Swagger 2 without explicit body: leave None.
    }
    // responses
    let mut success_status = 200u16;
    let mut response_example = Value::Null;
    if let Some(rs) = op.get("responses").and_then(|v| v.as_object()) {
        let mut codes: Vec<&String> = rs.keys().filter(|k| k.starts_with('2')).collect();
        codes.sort();
        if let Some(c) = codes.first() {
            success_status = c.parse().unwrap_or(200);
            let r = deref(root, &rs[*c]);
            let media = if is3 {
                r.get("content").and_then(|c| c.as_object()).and_then(|c| c.iter().find(|(k, _)| k.contains("json")).or_else(|| c.iter().next())).map(|(_, v)| v.clone())
            } else {
                Some(r.clone())
            };
            if let Some(media) = media {
                let schema = deref(root, media.get("schema").unwrap_or(&Value::Null));
                response_example = media
                    .get("example")
                    .cloned()
                    .or_else(|| media.get("examples").and_then(|e| e.as_object()).and_then(|e| e.values().next()).and_then(|e| e.get("value").cloned()))
                    .or_else(|| if !schema.is_null() { Some(example_from_schema(&schema, root, 0, "")) } else { None })
                    .unwrap_or(Value::Null);
            }
        } else if rs.contains_key("default") {
            success_status = 200;
        }
    }
    let sec = op.get("security").and_then(|v| v.as_array());
    let auth_required = match sec {
        Some(a) => !a.is_empty() && !a.iter().all(|x| x.as_object().map(|o| o.is_empty()).unwrap_or(false)),
        None => global_security,
    };
    let idempotent = params.iter().any(|p| p.location == "header" && p.name.eq_ignore_ascii_case("Idempotency-Key"));
    let origin_module = ext("x-apistein-module");
    let module = if !origin_module.is_empty() { origin_module } else { tags.first().cloned().unwrap_or_else(|| "default".into()) };
    let doc_source = ext("x-apistein-doc-source");
    let inferred: Vec<String> = body
        .as_ref()
        .and_then(|b| b.schema.get("properties").and_then(|p| p.as_object()).map(|p| p.iter().map(|(k, v)| format!("{}:{}", k, v.get("type").and_then(|t| t.as_str()).unwrap_or("any"))).collect()))
        .unwrap_or_default();
    ApiOp {
        id: format!("op-{}", super::model::op_key(&m, path).replace([' ', '/', '{', '}'], "-").trim_matches('-')),
        module,
        controller: ext("x-apistein-controller"),
        method: m.clone(),
        path: path.to_string(),
        name,
        summary: description,
        doc_source: if doc_source.is_empty() { "OpenAPI".into() } else { doc_source },
        source_ref: {
            let s = ext("x-apistein-source");
            if s.is_empty() { format!("openapi:{} {}", m, path) } else { s }
        },
        tags,
        params,
        body,
        auth_required,
        auth_scheme: if auth_required { "bearer".into() } else { String::new() },
        success_status,
        response_example,
        envelope: ext("x-apistein-envelope"),
        idempotent,
        snippet: String::new(),
        dto_source: String::new(),
        inferred_req_fields: inferred,
        confidence: 1.0,
        origin: "openapi".into(),
    }
}

// ---------------- examples ----------------

pub fn example_from_schema(schema: &Value, root: &Value, depth: usize, hint: &str) -> Value {
    if depth > 6 || schema.is_null() {
        return Value::Null;
    }
    let schema = deref(root, schema);
    if let Some(e) = schema.get("example") {
        return e.clone();
    }
    if let Some(d) = schema.get("default") {
        return d.clone();
    }
    if let Some(en) = schema.get("enum").and_then(|e| e.as_array()) {
        if let Some(f) = en.first() {
            return f.clone();
        }
    }
    for k in ["allOf"] {
        if let Some(parts) = schema.get(k).and_then(|v| v.as_array()) {
            let mut merged = Map::new();
            for p in parts {
                if let Value::Object(m) = example_from_schema(p, root, depth + 1, hint) {
                    merged.extend(m);
                }
            }
            return Value::Object(merged);
        }
    }
    for k in ["oneOf", "anyOf"] {
        if let Some(first) = schema.get(k).and_then(|v| v.as_array()).and_then(|a| a.first()) {
            return example_from_schema(first, root, depth + 1, hint);
        }
    }
    let ty = schema.get("type").and_then(|t| t.as_str()).unwrap_or_else(|| if schema.get("properties").is_some() { "object" } else { "" });
    match ty {
        "object" => {
            let mut m = Map::new();
            if let Some(props) = schema.get("properties").and_then(|p| p.as_object()) {
                for (k, v) in props {
                    m.insert(k.clone(), example_from_schema(v, root, depth + 1, k));
                }
            }
            Value::Object(m)
        }
        "array" => {
            let item = schema.get("items").cloned().unwrap_or(Value::Null);
            Value::Array(vec![example_from_schema(&item, root, depth + 1, hint)])
        }
        "integer" => {
            let lo = schema.get("minimum").and_then(|v| v.as_i64()).unwrap_or(1);
            let hi = schema.get("maximum").and_then(|v| v.as_i64()).unwrap_or(lo.max(1) + 9);
            let h = hint.to_ascii_lowercase();
            if h.contains("quantity") || h.contains("qty") || h.contains("count") {
                json!(lo.max(1).min(hi))
            } else {
                json!(rand_range(lo, hi.min(lo + 1000)))
            }
        }
        "number" => {
            let h = hint.to_ascii_lowercase();
            if h.contains("amount") || h.contains("price") || h.contains("total") {
                json!(((rand_range(1000, 99900) as f64) / 100.0 * 100.0).round() / 100.0)
            } else {
                json!(rand_range(1, 1000) as f64 / 10.0)
            }
        }
        "boolean" => json!(true),
        "string" => string_example(&schema, hint),
        _ => {
            if hint.is_empty() {
                Value::Null
            } else {
                string_example(&schema, hint)
            }
        }
    }
}

pub fn string_example(schema: &Value, hint: &str) -> Value {
    let fmt = schema.get("format").and_then(|f| f.as_str()).unwrap_or("");
    let h = hint.to_ascii_lowercase();
    let s = match fmt {
        "uuid" => uuid::Uuid::new_v4().to_string(),
        "date-time" => now_iso().replace(".000", "").to_string(),
        "date" => chrono::Utc::now().format("%Y-%m-%d").to_string(),
        "email" => "buyer@example.com".to_string(),
        "uri" | "url" => "https://example.com/resource".to_string(),
        "password" => "Passw0rd!2026".to_string(),
        _ => {
            if h.ends_with("id") && (h.contains("party") || h.contains("order") || h.contains("user") || h.contains("customer") || h == "id" || h.contains("uuid")) {
                uuid::Uuid::new_v4().to_string()
            } else if h.contains("phone") || h.contains("mobile") {
                random_phone()
            } else if h.contains("email") {
                "buyer@example.com".to_string()
            } else if h.contains("date") || hint.ends_with("At") || h.ends_with("_at") || h.contains("time") {
                now_iso().replace(".000", "")
            } else if h.contains("name") {
                "Alice Chen".to_string()
            } else if h.contains("url") || h.contains("link") {
                "https://example.com/resource".to_string()
            } else if h.contains("remark") || h.contains("note") || h.contains("comment") || h.contains("desc") {
                "Please deliver before noon".to_string()
            } else if h.contains("address") {
                "88 Nanjing Road, Shanghai".to_string()
            } else if h.contains("password") {
                "Passw0rd!2026".to_string()
            } else if h.contains("status") {
                "CREATED".to_string()
            } else if h.contains("sku") || h.contains("code") || h.contains("no") {
                format!("SKU-{:05}", rand_range(1, 99999))
            } else if hint.is_empty() {
                "sample".to_string()
            } else {
                format!("{}-{}", hint, rand_range(100, 999))
            }
        }
    };
    Value::String(s)
}

// ---------------- export ----------------

pub fn export_openapi(title: &str, ops: &[ApiOp]) -> Value {
    let mut paths = Map::new();
    for op in ops {
        let item = paths.entry(op.path.clone()).or_insert_with(|| json!({}));
        let mut o = Map::new();
        if !op.tags.is_empty() {
            o.insert("tags".into(), json!(op.tags));
        } else if !op.module.is_empty() {
            o.insert("tags".into(), json!([op.module]));
        }
        o.insert("summary".into(), json!(op.name));
        o.insert("description".into(), json!(op.summary));
        o.insert("x-apistein-module".into(), json!(op.module));
        o.insert("x-apistein-controller".into(), json!(op.controller));
        o.insert("x-apistein-source".into(), json!(op.source_ref));
        o.insert("x-apistein-doc-source".into(), json!(op.doc_source));
        if !op.envelope.is_empty() {
            o.insert("x-apistein-envelope".into(), json!(op.envelope));
        }
        let params: Vec<Value> = op
            .params
            .iter()
            .map(|p| {
                let mut schema = json!({"type": if p.ty.is_empty() {"string"} else {p.ty.as_str()}});
                if let Some(d) = &p.default {
                    schema["default"] = d.clone();
                }
                let mut pv = json!({"name": p.name, "in": p.location, "required": p.required || p.location == "path", "schema": schema, "description": p.description});
                if let Some(e) = &p.example {
                    pv["example"] = e.clone();
                }
                pv
            })
            .collect();
        if !params.is_empty() {
            o.insert("parameters".into(), Value::Array(params));
        }
        if let Some(b) = &op.body {
            let mut media = json!({});
            if !b.schema.is_null() {
                media["schema"] = b.schema.clone();
            }
            if !b.example.is_null() {
                media["example"] = b.example.clone();
            }
            let ct = if b.content_type.is_empty() { "application/json" } else { b.content_type.as_str() };
            o.insert("requestBody".into(), json!({"required": true, "content": { ct: media }}));
        }
        if op.auth_required {
            o.insert("security".into(), json!([{"bearerAuth": []}]));
        }
        let code = if op.success_status == 0 { 200 } else { op.success_status };
        let mut resp = json!({"description": "OK"});
        if !op.response_example.is_null() {
            resp["content"] = json!({"application/json": {"example": op.response_example}});
        }
        o.insert("responses".into(), json!({ code.to_string(): resp }));
        item[op.method.to_ascii_lowercase()] = Value::Object(o);
    }
    json!({
        "openapi": "3.0.3",
        "info": {"title": title, "version": "1.0.0-apistein"},
        "paths": Value::Object(paths),
        "components": {"securitySchemes": {"bearerAuth": {"type": "http", "scheme": "bearer"}}}
    })
}

pub fn export_markdown(title: &str, ops: &[ApiOp]) -> String {
    let mut s = format!("# {}\n\n> Exported by APIstein v2.0. {} operations.\n\n", title, ops.len());
    let mut modules: Vec<String> = ops.iter().map(|o| o.module.clone()).collect();
    modules.sort();
    modules.dedup();
    for m in modules {
        s.push_str(&format!("## {}\n\n", if m.is_empty() { "default" } else { &m }));
        for o in ops.iter().filter(|o| o.module == m) {
            s.push_str(&format!("### {}\n\n`{} {}`\n\n", o.name, o.method, o.path));
            if !o.summary.is_empty() {
                s.push_str(&format!("{}\n\n", o.summary));
            }
            s.push_str(&format!("- Source: {} ({})\n- Auth: {}\n- Success status: {}\n", o.source_ref, o.doc_source, if o.auth_required { "required" } else { "none" }, if o.success_status == 0 { 200 } else { o.success_status }));
            if !o.params.is_empty() {
                s.push_str("\n| Name | In | Required | Type | Description |\n| --- | --- | --- | --- | --- |\n");
                for p in &o.params {
                    s.push_str(&format!("| {} | {} | {} | {} | {} |\n", p.name, p.location, p.required, p.ty, p.description.replace('|', "/")));
                }
            }
            if let Some(b) = &o.body {
                if !b.example.is_null() {
                    s.push_str(&format!("\nRequest body (`{}`):\n\n```json\n{}\n```\n", b.content_type, serde_json::to_string_pretty(&b.example).unwrap_or_default()));
                }
            }
            if !o.response_example.is_null() {
                s.push_str(&format!("\nResponse example:\n\n```json\n{}\n```\n", serde_json::to_string_pretty(&o.response_example).unwrap_or_default()));
            }
            s.push('\n');
        }
    }
    s
}

pub fn example_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(_) => value_to_string(v),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const ORDERS: &str = r##"{
      "openapi":"3.0.3","info":{"title":"Orders Demo","version":"1.0.0"},
      "servers":[{"url":"http://localhost:9090"}],
      "paths":{
        "/api/orders":{
          "post":{"tags":["orders"],"summary":"Create order","description":"Creates an order and returns 201.",
            "security":[{"bearerAuth":[]}],
            "parameters":[{"name":"Idempotency-Key","in":"header","schema":{"type":"string"}}],
            "requestBody":{"content":{"application/json":{"schema":{"$ref":"#/components/schemas/OrderInput"}}}},
            "responses":{"201":{"description":"created","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Order"}}}}}},
          "get":{"tags":["orders"],"summary":"List orders","parameters":[{"name":"page","in":"query","schema":{"type":"integer","default":1}}],
            "responses":{"200":{"description":"ok"}}}
        },
        "/api/orders/{orderId}":{"get":{"tags":["orders"],"summary":"Get order","parameters":[{"name":"orderId","in":"path","required":true,"schema":{"type":"string","format":"uuid"}}],"responses":{"200":{"description":"ok"}}}}
      },
      "components":{"schemas":{
        "OrderInput":{"type":"object","required":["customerId"],"properties":{"customerId":{"type":"string","format":"uuid"},"phone":{"type":"string"},"quantity":{"type":"integer","minimum":1},"plannedAt":{"type":"string","format":"date-time"},"note":{"type":"string"}}},
        "Order":{"type":"object","properties":{"orderId":{"type":"string","format":"uuid"},"status":{"type":"string","enum":["CREATED","PAID"]}}}}}
    }"##;

    #[test]
    fn parses_openapi3_with_refs_and_realistic_examples() {
        let spec = parse(ORDERS).unwrap();
        assert_eq!(spec.title, "Orders Demo");
        assert_eq!(spec.servers, vec!["http://localhost:9090".to_string()]);
        assert_eq!(spec.ops.len(), 3);
        let post = spec.ops.iter().find(|o| o.method == "POST").unwrap();
        assert_eq!(post.name, "Create order");
        assert_eq!(post.success_status, 201);
        assert!(post.auth_required);
        assert!(post.idempotent);
        let body = post.body.as_ref().unwrap();
        let cid = body.example["customerId"].as_str().unwrap();
        assert_eq!(cid.len(), 36, "uuid example, got {cid}");
        let phone = body.example["phone"].as_str().unwrap();
        assert_eq!(phone.len(), 11);
        assert_eq!(body.example["quantity"], 1);
        assert!(body.example["plannedAt"].as_str().unwrap().ends_with('Z'));
        assert_ne!(body.example["note"], "string");
        assert_eq!(post.response_example["status"], "CREATED");
    }

    #[test]
    fn parses_swagger2_and_yaml() {
        let sw = r##"{"swagger":"2.0","info":{"title":"Legacy","version":"1"},"host":"api.local:8080","basePath":"/v1","schemes":["https"],
          "paths":{"/pets":{"post":{"summary":"Add pet","parameters":[{"in":"body","name":"body","schema":{"$ref":"#/definitions/Pet"}}],"responses":{"201":{"description":"ok"}}}}},
          "definitions":{"Pet":{"type":"object","properties":{"name":{"type":"string"},"age":{"type":"integer"}}}}}"##;
        let spec = parse(sw).unwrap();
        assert_eq!(spec.servers, vec!["https://api.local:8080/v1".to_string()]);
        assert_eq!(spec.ops[0].body.as_ref().unwrap().example["name"], "Alice Chen");
        let yaml = "openapi: 3.0.3\ninfo:\n  title: Y\n  version: '1'\npaths:\n  /ping:\n    get:\n      summary: Ping\n      responses:\n        '200':\n          description: ok\n";
        let s = parse(yaml).unwrap();
        assert_eq!(s.ops[0].name, "Ping");
        assert!(parse("{\"foo\":1}").is_err());
    }

    #[test]
    fn export_then_import_is_lossless_for_key_fields() {
        let spec = parse(ORDERS).unwrap();
        let exported = export_openapi("Orders Demo", &spec.ops);
        assert_eq!(exported["openapi"], "3.0.3");
        let again = parse(&serde_json::to_string(&exported).unwrap()).unwrap();
        assert_eq!(again.ops.len(), spec.ops.len());
        for a in &spec.ops {
            let b = again.ops.iter().find(|o| o.method == a.method && o.path == a.path).expect("op survives");
            assert_eq!(a.name, b.name);
            assert_eq!(a.summary, b.summary);
            assert_eq!(a.auth_required, b.auth_required);
            assert_eq!(a.success_status, b.success_status);
            assert_eq!(a.params.len(), b.params.len());
            assert_eq!(a.body.as_ref().map(|x| x.example.clone()), b.body.as_ref().map(|x| x.example.clone()));
        }
        let md = export_markdown("Orders Demo", &spec.ops);
        assert!(md.contains("### Create order") && md.contains("`POST /api/orders`"));
    }
}
