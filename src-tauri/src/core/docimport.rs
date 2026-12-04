//! Importers that only parse input: OpenAPI (file / URL / text), Postman, cURL and
//! Markdown / plain text documents. None of them sends a business request.
use super::model::*;
use super::openapi;
use super::redact;
use super::requests;
use super::util::*;
use super::Core;
use regex::Regex;
use serde_json::{json, Value};

pub struct Parsed {
    pub title: String,
    pub base_url: String,
    pub ops: Vec<ApiOp>,
    pub notes: Vec<String>,
    pub redactions: usize,
}

fn finish_op(mut op: ApiOp, origin: &str) -> ApiOp {
    op.origin = origin.into();
    op.id = format!("op-{}", op_key(&op.method, &op.path).replace([' ', '/', '{', '}'], "-").trim_matches('-'));
    if op.module.is_empty() {
        op.module = "default".into();
    }
    if op.success_status == 0 {
        op.success_status = 200;
    }
    op
}

// ---------------- OpenAPI ----------------

pub fn parse_openapi_text(text: &str) -> Res<Parsed> {
    let spec = openapi::parse(text)?;
    Ok(Parsed { title: spec.title, base_url: spec.servers.first().cloned().unwrap_or_default(), ops: spec.ops, notes: vec![], redactions: 0 })
}

pub async fn parse_openapi_url(core: &Core, url: &str) -> Res<Parsed> {
    let u = url::Url::parse(url).map_err(|e| AppError::bad(format!("invalid URL: {}", e)))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err(AppError::bad("only http(s) spec URLs are supported"));
    }
    let client = super::http::build_client(&core.net_settings(), Some(20_000))?;
    let resp = client.get(u.as_str()).header("Accept", "application/json, application/yaml, text/yaml, */*").send().await?;
    if !resp.status().is_success() {
        return Err(AppError::bad(format!("spec URL returned HTTP {}", resp.status().as_u16())));
    }
    let bytes = resp.bytes().await?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err(AppError::bad("spec is larger than 20 MiB"));
    }
    parse_openapi_text(&String::from_utf8_lossy(&bytes))
}

// ---------------- cURL ----------------

fn shell_split(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = s.chars().peekable();
    let mut has = false;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(n) = chars.peek().copied() {
                        if n == '"' || n == '\\' || n == '$' || n == '`' {
                            cur.push(n);
                            chars.next();
                            continue;
                        }
                    }
                    cur.push(c);
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    has = true;
                } else if c == '\\' && matches!(chars.peek(), Some('\n') | Some('\r')) {
                    while matches!(chars.peek(), Some('\n') | Some('\r')) {
                        chars.next();
                    }
                } else if c == '^' && matches!(chars.peek(), Some('\n') | Some('\r')) {
                    while matches!(chars.peek(), Some('\n') | Some('\r')) {
                        chars.next();
                    }
                } else if c.is_whitespace() {
                    if has || !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                        has = false;
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct CurlParsed {
    pub def: RequestDef,
    pub auth_headers: Vec<String>,
}

pub fn parse_curl(text: &str) -> Res<CurlParsed> {
    let toks = shell_split(text.trim());
    if toks.is_empty() || !toks[0].eq_ignore_ascii_case("curl") && !toks[0].eq_ignore_ascii_case("curl.exe") {
        return Err(AppError::bad("not a cURL command (must start with `curl`)"));
    }
    let mut method: Option<String> = None;
    let mut url = String::new();
    let mut headers: Vec<KV> = vec![];
    let mut data: Vec<String> = vec![];
    let mut form: Vec<KV> = vec![];
    let mut user: Option<String> = None;
    let mut get_flag = false;
    let mut i = 1;
    while i < toks.len() {
        let t = toks[i].as_str();
        let next = |i: usize| toks.get(i + 1).cloned().unwrap_or_default();
        match t {
            "-X" | "--request" => { method = Some(next(i).to_ascii_uppercase()); i += 1; }
            "-H" | "--header" => {
                if let Some((k, v)) = next(i).split_once(':') {
                    headers.push(KV::new(k.trim(), v.trim()));
                }
                i += 1;
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" | "--data-urlencode" => { data.push(next(i)); i += 1; }
            "-F" | "--form" => {
                if let Some((k, v)) = next(i).split_once('=') {
                    if let Some(path) = v.strip_prefix('@') {
                        form.push(KV { key: k.into(), value: path.into(), enabled: true, desc: "file".into() });
                    } else {
                        form.push(KV::new(k, v));
                    }
                }
                i += 1;
            }
            "-u" | "--user" => { user = Some(next(i)); i += 1; }
            "-G" | "--get" => get_flag = true,
            "-A" | "--user-agent" => { headers.push(KV::new("User-Agent", &next(i))); i += 1; }
            "-e" | "--referer" => { headers.push(KV::new("Referer", &next(i))); i += 1; }
            "-b" | "--cookie" => { headers.push(KV::new("Cookie", &next(i))); i += 1; }
            "--url" => { url = next(i); i += 1; }
            "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout" | "-w" | "--write-out" | "--proxy" | "-x" | "--cacert" | "--cert" | "--key" => { i += 1; }
            s if s.starts_with('-') => {}
            s => {
                if url.is_empty() {
                    url = s.to_string();
                }
            }
        }
        i += 1;
    }
    if url.is_empty() {
        return Err(AppError::bad("cURL command has no URL"));
    }
    let mut def = RequestDef { method: method.clone().unwrap_or_else(|| if !data.is_empty() || !form.is_empty() { "POST".into() } else { "GET".into() }), url: url.clone(), ..Default::default() };
    if get_flag && !data.is_empty() {
        let sep = if def.url.contains('?') { '&' } else { '?' };
        def.url = format!("{}{}{}", def.url, sep, data.join("&"));
        data.clear();
        if method.is_none() {
            def.method = "GET".into();
        }
    }
    let mut auth_headers = vec![];
    for h in headers {
        if h.key.eq_ignore_ascii_case("authorization") {
            auth_headers.push(h.key.clone());
            let v = h.value.trim().to_string();
            if let Some(tok) = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")) {
                def.auth = AuthDef { kind: "bearer".into(), token: if tok.trim().starts_with("{{") { tok.trim().into() } else { "{{token}}".into() }, ..Default::default() };
            } else if v.to_ascii_lowercase().starts_with("basic ") {
                def.auth = AuthDef { kind: "basic".into(), username: "{{username}}".into(), password: "{{password}}".into(), ..Default::default() };
            } else {
                def.headers.push(KV::new("Authorization", "{{authorization}}"));
            }
            continue;
        }
        if redact::is_sensitive_header(&h.key, &[]) && !h.value.contains("{{") {
            auth_headers.push(h.key.clone());
            def.headers.push(KV::new(&h.key, &format!("{{{{{}}}}}", h.key.to_ascii_lowercase().replace('-', "_"))));
        } else {
            def.headers.push(h);
        }
    }
    if let Some(u) = user {
        let (name, _) = u.split_once(':').unwrap_or((&u, ""));
        auth_headers.push("Authorization".into());
        def.auth = AuthDef { kind: "basic".into(), username: name.to_string(), password: "{{password}}".into(), ..Default::default() };
    }
    if !form.is_empty() {
        def.body = BodyReq { mode: "form".into(), form, ..Default::default() };
    } else if !data.is_empty() {
        let joined = data.join("&");
        let ct = def.headers.iter().find(|h| h.key.eq_ignore_ascii_case("content-type")).map(|h| h.value.to_ascii_lowercase()).unwrap_or_default();
        if ct.contains("x-www-form-urlencoded") || (ct.is_empty() && !joined.trim_start().starts_with('{') && !joined.trim_start().starts_with('[') && joined.contains('=')) {
            let pairs: Vec<KV> = joined.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| KV::new(k, &url::form_urlencoded::parse(format!("x={}", v).as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default())).collect();
            def.body = BodyReq { mode: "urlencoded".into(), form: pairs, ..Default::default() };
        } else {
            let pretty = serde_json::from_str::<Value>(&joined).ok().and_then(|v| serde_json::to_string_pretty(&v).ok());
            let (raw, ty) = match pretty {
                Some(p) => (p, "json"),
                None => (joined.clone(), if joined.trim_start().starts_with('<') { "xml" } else { "text" }),
            };
            def.body = BodyReq { mode: "raw".into(), raw, raw_type: ty.into(), ..Default::default() };
        }
        // JSON content type is implied by the raw body
        def.headers.retain(|h| !(h.key.eq_ignore_ascii_case("content-type") && h.value.to_ascii_lowercase().contains("json") && def.body.raw_type == "json"));
    }
    // params from query string
    if let Some((base, q)) = def.url.split_once('?') {
        let pairs: Vec<KV> = url::form_urlencoded::parse(q.as_bytes()).map(|(k, v)| KV::new(&k, &v)).collect();
        def.params = pairs;
        let _ = base;
    }
    let path = requests::path_of(&def.url);
    def.name = format!("{} {}", def.method, path);
    def.op_key = op_key(&def.method, &path);
    def.source_ref = "curl".into();
    Ok(CurlParsed { def, auth_headers })
}

pub fn curl_to_op(c: &CurlParsed) -> ApiOp {
    let d = &c.def;
    let path = requests::path_of(&d.url);
    let mut params: Vec<ApiParam> = d.params.iter().map(|p| ApiParam { name: p.key.clone(), location: "query".into(), required: false, ty: "string".into(), example: Some(json!(p.value)), ..Default::default() }).collect();
    for h in d.headers.iter().filter(|h| !h.key.eq_ignore_ascii_case("content-type")) {
        params.push(ApiParam { name: h.key.clone(), location: "header".into(), required: false, ty: "string".into(), example: Some(json!(h.value)), ..Default::default() });
    }
    let body = if d.body.mode == "raw" {
        Some(ApiBody { content_type: if d.body.raw_type == "json" { "application/json".into() } else { "text/plain".into() }, schema: Value::Null, example: serde_json::from_str(&d.body.raw).unwrap_or(json!(d.body.raw)) })
    } else {
        None
    };
    finish_op(
        ApiOp { method: d.method.clone(), path, name: d.name.clone(), summary: "Imported from cURL".into(), doc_source: "cURL".into(), source_ref: "curl".into(), params, body, auth_required: d.auth.kind != "none", confidence: 1.0, ..Default::default() },
        "curl",
    )
}

// ---------------- Postman ----------------

fn pm_url(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(_) => v.get("raw").and_then(|r| r.as_str()).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

fn walk_postman(items: &[Value], folder: &str, out: &mut Vec<ApiOp>, redactions: &mut usize) {
    for it in items {
        if let Some(sub) = it.get("item").and_then(|x| x.as_array()) {
            let f = it.get("name").and_then(|x| x.as_str()).unwrap_or(folder);
            walk_postman(sub, if folder.is_empty() { f } else { folder }, out, redactions);
            continue;
        }
        let Some(req) = it.get("request") else { continue };
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("GET").to_ascii_uppercase();
        let raw_url = pm_url(req.get("url").unwrap_or(&Value::Null));
        let cleaned = raw_url.replace("{{baseUrl}}", "").replace("{{base_url}}", "").replace("{{host}}", "");
        let path = if let Some(i) = cleaned.find("://") { let rest = &cleaned[i + 3..]; rest.find('/').map(|p| rest[p..].to_string()).unwrap_or("/".into()) } else { cleaned };
        let path = path.split('?').next().unwrap_or("/").to_string();
        let path = if path.starts_with('/') { path } else { format!("/{}", path) };
        let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let mut params: Vec<ApiParam> = vec![];
        if let Some(q) = req.get("url").and_then(|u| u.get("query")).and_then(|q| q.as_array()) {
            for p in q {
                params.push(ApiParam { name: p["key"].as_str().unwrap_or("").into(), location: "query".into(), ty: "string".into(), example: Some(json!(p["value"].as_str().unwrap_or(""))), ..Default::default() });
            }
        }
        let mut auth_required = req.get("auth").map(|a| !a.is_null()).unwrap_or(false);
        if let Some(hs) = req.get("header").and_then(|h| h.as_array()) {
            for h in hs {
                let k = h["key"].as_str().unwrap_or("");
                if redact::is_sensitive_header(k, &[]) {
                    auth_required = true;
                    *redactions += 1;
                    continue;
                }
                if k.eq_ignore_ascii_case("content-type") {
                    continue;
                }
                params.push(ApiParam { name: k.into(), location: "header".into(), ty: "string".into(), example: Some(json!(h["value"].as_str().unwrap_or(""))), ..Default::default() });
            }
        }
        let body = req.get("body").and_then(|b| {
            let mode = b.get("mode").and_then(|m| m.as_str()).unwrap_or("");
            match mode {
                "raw" => {
                    let raw = b.get("raw").and_then(|r| r.as_str()).unwrap_or("");
                    let ex: Value = serde_json::from_str(raw).unwrap_or(json!(raw));
                    Some(ApiBody { content_type: "application/json".into(), schema: Value::Null, example: ex })
                }
                "urlencoded" | "formdata" => {
                    let arr = b.get(mode).and_then(|x| x.as_array())?;
                    let mut m = serde_json::Map::new();
                    for f in arr {
                        m.insert(f["key"].as_str().unwrap_or("").into(), json!(f["value"].as_str().unwrap_or("")));
                    }
                    Some(ApiBody { content_type: if mode == "urlencoded" { "application/x-www-form-urlencoded".into() } else { "multipart/form-data".into() }, schema: Value::Null, example: Value::Object(m) })
                }
                _ => None,
            }
        });
        let mut example = body.clone();
        if let Some(b) = &mut example {
            let before = b.example.to_string();
            let mut v = b.example.clone();
            redact::redact_json(&mut v);
            if v.to_string() != before {
                *redactions += 1;
            }
            b.example = v;
        }
        let desc = req.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string();
        out.push(finish_op(
            ApiOp { method, path: path.clone(), name: if name.is_empty() { path } else { name }, summary: desc, doc_source: "Postman".into(), source_ref: format!("postman:{}", folder), module: folder.to_string(), params, body: example, auth_required, confidence: 0.95, ..Default::default() },
            "postman",
        ));
    }
}

pub fn parse_postman(text: &str) -> Res<Parsed> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| AppError::bad(format!("invalid Postman JSON: {}", e)))?;
    let items = v.get("item").and_then(|i| i.as_array()).ok_or_else(|| AppError::bad("not a Postman collection (missing `item`)"))?;
    let mut ops = vec![];
    let mut redactions = 0;
    walk_postman(items, "", &mut ops, &mut redactions);
    Ok(Parsed { title: v.pointer("/info/name").and_then(|n| n.as_str()).unwrap_or("Postman collection").to_string(), base_url: String::new(), ops, notes: vec![format!("{} credential value(s) were stripped before import", redactions)], redactions })
}

// ---------------- Markdown / text ----------------

/// Splits a long document into chapters so no endpoint is lost to a context limit.
pub fn chunk_document(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks: Vec<String> = vec![];
    let mut cur = String::new();
    for line in text.lines() {
        let is_heading = line.starts_with('#');
        if is_heading && cur.chars().count() > max_chars / 3 || cur.chars().count() + line.chars().count() > max_chars {
            if !cur.trim().is_empty() {
                chunks.push(std::mem::take(&mut cur));
            }
        }
        cur.push_str(line);
        cur.push('\n');
    }
    if !cur.trim().is_empty() {
        chunks.push(cur);
    }
    chunks
}

pub fn scrub_tokens(text: &str) -> (String, usize) {
    let re = Regex::new(r#"(?i)(bearer\s+)[A-Za-z0-9._~+/=-]{12,}|("?(?:access_?token|token|secret|password|api_?key)"?\s*[:=]\s*"?)[A-Za-z0-9._~+/=-]{8,}"#).unwrap();
    let mut n = 0;
    let out = re.replace_all(text, |c: &regex::Captures| {
        n += 1;
        format!("{}{}", c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or(""), redact::REDACTED)
    });
    (out.into_owned(), n)
}

pub fn parse_markdown(text: &str) -> Res<Parsed> {
    let (clean, redactions) = scrub_tokens(text);
    let chunks = chunk_document(&clean, 6000);
    let re_ep = Regex::new(r"(?i)\b(GET|POST|PUT|PATCH|DELETE)\b\s*[`|:：\s]*\s*(/[A-Za-z0-9_\-./{}:?=&%]*)").unwrap();
    let mut ops: Vec<ApiOp> = vec![];
    let mut title = String::new();
    for chunk in &chunks {
        let lines: Vec<&str> = chunk.lines().collect();
        let mut current_heading = String::new();
        for (idx, line) in lines.iter().enumerate() {
            if line.starts_with('#') {
                let h = line.trim_start_matches('#').trim().to_string();
                if title.is_empty() && line.starts_with("# ") {
                    title = h.clone();
                }
                current_heading = h;
            }
            let Some(c) = re_ep.captures(line) else { continue };
            let method = c[1].to_ascii_uppercase();
            let path = c[2].trim_end_matches(['.', ',', ';', '`', '|']).to_string();
            if path.len() < 2 {
                continue;
            }
            // description: the rest of the line or the next prose line
            let mut desc = line.replace(&c[0], " ").replace(['|', '`', '#', '*'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
            if desc.chars().count() < 4 {
                desc = lines.iter().skip(idx + 1).take(4).map(|l| l.trim()).find(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with('|') && !l.starts_with('#')).unwrap_or("").to_string();
            }
            let name = if !current_heading.is_empty() && re_ep.is_match(&current_heading) {
                current_heading.split_whitespace().skip_while(|w| !w.starts_with('/')).skip(1).collect::<Vec<_>>().join(" ")
            } else if !current_heading.is_empty() {
                current_heading.clone()
            } else {
                String::new()
            };
            let name = if name.is_empty() { if desc.is_empty() { format!("{} {}", method, path) } else { desc.chars().take(30).collect() } } else { name };
            // look for a JSON fence shortly after
            let mut body_example = None;
            let mut j = idx + 1;
            while j < lines.len().min(idx + 25) {
                if lines[j].trim_start().starts_with("```") {
                    let mut buf = String::new();
                    let mut k = j + 1;
                    while k < lines.len() && !lines[k].trim_start().starts_with("```") {
                        buf.push_str(lines[k]);
                        buf.push('\n');
                        k += 1;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(buf.trim()) {
                        body_example = Some(v);
                    }
                    break;
                }
                if re_ep.is_match(lines[j]) {
                    break;
                }
                j += 1;
            }
            let body = if matches!(method.as_str(), "POST" | "PUT" | "PATCH") { body_example.map(|e| ApiBody { content_type: "application/json".into(), schema: Value::Null, example: e }) } else { None };
            let mut params = vec![];
            for cap in Regex::new(r"\{(\w+)\}").unwrap().captures_iter(&path) {
                params.push(ApiParam { name: cap[1].to_string(), location: "path".into(), required: true, ty: "string".into(), example: Some(json!("1")), ..Default::default() });
            }
            if let Some((_, q)) = path.split_once('?') {
                for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
                    params.push(ApiParam { name: k.into_owned(), location: "query".into(), ty: "string".into(), example: Some(json!(v.into_owned())), ..Default::default() });
                }
            }
            let clean_path = path.split('?').next().unwrap_or("/").to_string();
            if ops.iter().any(|o| o.method == method && o.path == clean_path) {
                continue;
            }
            let auth = desc.to_lowercase().contains("token") || desc.contains("鉴权") || desc.contains("登录后");
            ops.push(finish_op(ApiOp { method, path: clean_path, name, summary: desc, doc_source: "Document".into(), source_ref: format!("document:line {}", idx + 1), module: current_heading.clone(), params, body, auth_required: auth, confidence: 0.6, ..Default::default() }, "markdown"));
        }
    }
    if ops.is_empty() {
        return Err(AppError::bad("no endpoints were found. Use lines such as `POST /api/orders - create order`, or configure an AI model for free-form documents."));
    }
    Ok(Parsed { title: if title.is_empty() { "Document import".into() } else { title }, base_url: String::new(), ops, notes: vec![format!("{} chunk(s) scanned, {} credential-like value(s) scrubbed", chunks.len(), redactions)], redactions })
}

pub fn parsed_json(p: &Parsed, kind: &str) -> Value {
    json!({"kind": kind, "title": p.title, "base_url": p.base_url, "operations": p.ops, "notes": p.notes, "redactions": p.redactions, "business_requests_sent": 0})
}

pub async fn dispatch(core: &std::sync::Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "ai.parseDoc" => {
            let kind = req_s(p, "kind")?;
            let content = s(p, "content_or_path").or(s(p, "content")).unwrap_or("");
            let read = |c: &str| -> Res<String> { Ok(std::fs::read_to_string(c).map_err(|e| AppError::bad(format!("cannot read `{}`: {}", c, e)))?) };
            let parsed = match kind {
                "openapi_file" => parse_openapi_text(&read(content)?)?,
                "openapi_url" => parse_openapi_url(core, content).await?,
                "openapi_text" => parse_openapi_text(content)?,
                "postman" => parse_postman(&if std::path::Path::new(content).is_file() { read(content)? } else { content.to_string() })?,
                "curl" => {
                    let c = parse_curl(content)?;
                    Parsed { title: "cURL import".into(), base_url: String::new(), ops: vec![curl_to_op(&c)], notes: if c.auth_headers.is_empty() { vec![] } else { vec![format!("credential header(s) replaced by variables: {}", c.auth_headers.join(", "))] }, redactions: c.auth_headers.len() }
                }
                "markdown" | "text" => parse_markdown(&if std::path::Path::new(content).is_file() { read(content)? } else { content.to_string() })?,
                "image" => return super::llm::parse_image_doc(core, p).await,
                other => return Err(AppError::bad(format!("unsupported kind `{}`", other))),
            };
            Ok(parsed_json(&parsed, kind))
        }
        "collection.importOpenApiFile" => {
            let path = req_s(p, "file_path")?;
            let parsed = parse_openapi_text(&std::fs::read_to_string(path).map_err(|e| AppError::bad(format!("cannot read `{}`: {}", path, e)))?)?;
            Ok(parsed_json(&parsed, "openapi_file"))
        }
        "collection.importCurl" => {
            let c = parse_curl(req_s(p, "curl_text")?)?;
            let mut def = c.def.clone();
            def.folder_id = s(p, "folder_id").filter(|x| !x.is_empty()).map(String::from);
            // absolute host stays as typed so the request is runnable; variables are only used for credentials
            let save = b(p, "save").unwrap_or(false);
            let out = if save {
                let db = core.db.lock();
                requests::to_ui(&requests::save_request(&db, def)?)
            } else {
                requests::to_ui(&def)
            };
            Ok(json!({"request": out, "auth_headers": c.auth_headers, "redaction_hint": if c.auth_headers.is_empty() { Value::Null } else { json!(format!("Credential headers ({}) were replaced by variables; set their values in the environment.", c.auth_headers.join(", "))) }, "business_requests_sent": 0}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_parses_method_headers_body_and_masks_credentials() {
        let c = parse_curl(r#"curl -X POST 'http://127.0.0.1:4321/api/orders?page=2' -H 'Content-Type: application/json' -H 'Authorization: Bearer abc.def.ghi' -H 'X-Api-Key: k-123456' -d '{"customerId":"c1","quantity":2}'"#).unwrap();
        let d = &c.def;
        assert_eq!(d.method, "POST");
        assert_eq!(d.url, "http://127.0.0.1:4321/api/orders?page=2");
        assert_eq!(d.auth.kind, "bearer");
        assert_eq!(d.auth.token, "{{token}}");
        assert_eq!(d.body.mode, "raw");
        assert!(d.body.raw.contains("customerId"));
        assert_eq!(d.params[0].key, "page");
        assert!(!serde_json::to_string(d).unwrap().contains("abc.def.ghi"));
        assert!(!serde_json::to_string(d).unwrap().contains("k-123456"));
        assert!(c.auth_headers.iter().any(|h| h.eq_ignore_ascii_case("authorization")));
        assert!(parse_curl("wget http://x").is_err());
        let multi = parse_curl("curl http://h/x \\\n  -H 'A: b' \\\n  -d 'a=1&b=2'").unwrap();
        assert_eq!(multi.def.method, "POST");
        assert_eq!(multi.def.body.mode, "urlencoded");
    }

    #[test]
    fn postman_collection_is_parsed_and_credentials_dropped() {
        let pm = r#"{"info":{"name":"Orders"},"item":[{"name":"Sales","item":[{"name":"Create order","request":{"method":"POST","header":[{"key":"Authorization","value":"Bearer secret-token-value"},{"key":"X-Trace","value":"t1"}],"url":{"raw":"{{baseUrl}}/api/orders?dryRun=true","query":[{"key":"dryRun","value":"true"}]},"body":{"mode":"raw","raw":"{\"customerId\":\"c1\",\"password\":\"hunter2hunter2\"}"}}}]}]}"#;
        let p = parse_postman(pm).unwrap();
        assert_eq!(p.ops.len(), 1);
        let o = &p.ops[0];
        assert_eq!((o.method.as_str(), o.path.as_str(), o.name.as_str()), ("POST", "/api/orders", "Create order"));
        assert!(o.auth_required);
        assert_eq!(o.module, "Sales");
        let dump = serde_json::to_string(o).unwrap();
        assert!(!dump.contains("secret-token-value") && !dump.contains("hunter2hunter2"));
        assert!(p.redactions >= 2);
    }

    #[test]
    fn markdown_endpoints_with_chunking_and_token_scrub() {
        let mut doc = String::from("# Order service\n\n## Create order\n\nPOST /api/orders - creates an order, requires token\n\n```json\n{\"customerId\":\"c1\",\"quantity\":1}\n```\n\n");
        for i in 0..400 {
            doc.push_str(&format!("## Filler {}\n\nSome prose that is irrelevant {}.\n\n", i, "x".repeat(40)));
        }
        doc.push_str("## Query order\n\n| GET | /api/orders/{orderId} | fetch one order |\n\nAuthorization: Bearer abcdefghijklmnopqrstuv\n");
        let p = parse_markdown(&doc).unwrap();
        assert_eq!(p.ops.len(), 2, "{:?}", p.ops.iter().map(|o| &o.path).collect::<Vec<_>>());
        let post = p.ops.iter().find(|o| o.method == "POST").unwrap();
        assert_eq!(post.body.as_ref().unwrap().example["customerId"], "c1");
        assert!(post.auth_required);
        let get = p.ops.iter().find(|o| o.method == "GET").unwrap();
        assert_eq!(get.params[0].name, "orderId");
        assert!(chunk_document(&doc, 6000).len() > 1);
        let (s, n) = scrub_tokens("Authorization: Bearer abcdefghijklmnopqrstuv");
        assert!(n == 1 && !s.contains("abcdefghijkl"));
        assert!(parse_markdown("nothing here").is_err());
    }
}
