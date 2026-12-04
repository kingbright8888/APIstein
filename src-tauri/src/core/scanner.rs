//! Read-only static scanner for Java / Spring Boot repositories (`CodeScanner` trait,
//! one implementation: `JavaSpringScanner`). It never writes, builds or sends requests.
use super::model::*;
use super::openapi;
use super::util::*;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const EXCLUDED_DIRS: [&str; 8] = [".git", "target", "build", "node_modules", "evidence", "deploy", ".idea", ".gradle"];
pub const SENSITIVE_PATTERNS: [&str; 8] = [".env*", "*secret*", "*key*", "*credential*", "*password*", "*.pem", "*.p12", "application-prod.*"];

pub trait CodeScanner {
    fn preview(&self, root: &Path) -> Res<Value>;
    fn scan(&self, root: &Path) -> Res<ScanResult>;
}

pub struct ScanResult {
    pub title: String,
    pub framework: String,
    pub skipped_gateways: Vec<String>,
    pub excluded_count: usize,
    pub files_read: usize,
    pub ops: Vec<ApiOp>,
}

pub struct JavaSpringScanner;

pub fn is_gateway_dir(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "gateway" || n.ends_with("-gateway") || n == "ws-gateway" || n.ends_with("_gateway")
}

pub fn is_sensitive_file(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with(".env")
        || n.contains("secret")
        || n.contains("key")
        || n.contains("credential")
        || n.contains("password")
        || n.ends_with(".pem")
        || n.ends_with(".p12")
        || n.starts_with("application-prod.")
}

fn is_test_path(p: &Path) -> bool {
    let s = p.to_string_lossy().replace('\\', "/");
    s.contains("/src/test/") || s.ends_with("/src/test")
}

struct Walk {
    java: Vec<PathBuf>,
    build_files: Vec<PathBuf>,
    skipped_gateways: Vec<String>,
    excluded: usize,
}

fn count_files(dir: &Path) -> usize {
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                let name = e.file_name().to_string_lossy().to_string();
                if EXCLUDED_DIRS.contains(&name.as_str()) {
                    n += 1;
                } else {
                    n += count_files(&p);
                }
            } else {
                n += 1;
            }
        }
    }
    n
}

fn walk(root: &Path) -> Walk {
    let mut w = Walk { java: vec![], build_files: vec![], skipped_gateways: vec![], excluded: 0 };
    fn rec(dir: &Path, w: &mut Walk) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if EXCLUDED_DIRS.contains(&name.as_str()) {
                    w.excluded += 1;
                    continue;
                }
                if is_gateway_dir(&name) {
                    if !w.skipped_gateways.contains(&name) {
                        w.skipped_gateways.push(name.clone());
                    }
                    w.excluded += count_files(&p).max(1);
                    continue;
                }
                if is_test_path(&p) {
                    w.excluded += 1;
                    continue;
                }
                rec(&p, w);
            } else {
                if is_sensitive_file(&name) {
                    w.excluded += 1;
                    continue;
                }
                if name.ends_with(".java") {
                    w.java.push(p);
                } else if name == "pom.xml" || name == "build.gradle" || name == "build.gradle.kts" {
                    w.build_files.push(p);
                }
            }
        }
    }
    rec(root, &mut w);
    w
}

fn module_of(root: &Path, file: &Path, build_dirs: &[PathBuf]) -> String {
    let mut best: Option<&PathBuf> = None;
    for d in build_dirs {
        if file.starts_with(d) && d != root && best.map(|b| d.components().count() > b.components().count()).unwrap_or(true) {
            best = Some(d);
        }
    }
    match best {
        Some(d) => d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        None => root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "root".into()),
    }
}

// ---------------- text helpers ----------------

fn match_close(s: &str, open_idx: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = '\0';
    for (i, c) in s[open_idx..].char_indices() {
        if in_str {
            if c == '"' && prev != '\\' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(open_idx + i);
            }
        }
        prev = c;
    }
    None
}

fn split_top_level(s: &str) -> Vec<String> {
    let mut out = vec![];
    let (mut depth, mut cur, mut in_str) = (0i32, String::new(), false);
    let mut prev = '\0';
    for c in s.chars() {
        if in_str {
            cur.push(c);
            if c == '"' && prev != '\\' {
                in_str = false;
            }
        } else {
            match c {
                '"' => { in_str = true; cur.push(c); }
                '(' | '<' | '{' | '[' => { depth += 1; cur.push(c); }
                ')' | '>' | '}' | ']' => { depth -= 1; cur.push(c); }
                ',' if depth == 0 => { out.push(std::mem::take(&mut cur)); }
                _ => cur.push(c),
            }
        }
        prev = c;
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out.into_iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

#[derive(Debug, Clone, Default)]
struct Ann {
    name: String,
    args: String,
}

/// Parses leading annotations from `s`, returning them and the remainder.
fn leading_annotations(s: &str) -> (Vec<Ann>, String) {
    let mut out = vec![];
    let mut rest = s.trim_start().to_string();
    loop {
        if !rest.starts_with('@') || rest.starts_with("@interface") {
            break;
        }
        let name_end = rest[1..].find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).map(|i| i + 1).unwrap_or(rest.len());
        let name = rest[1..name_end].to_string();
        let after = rest[name_end..].trim_start().to_string();
        if after.starts_with('(') {
            let off = rest.len() - after.len();
            match match_close(&rest, off, '(', ')') {
                Some(close) => {
                    out.push(Ann { name, args: rest[off + 1..close].to_string() });
                    rest = rest[close + 1..].trim_start().to_string();
                }
                None => break,
            }
        } else {
            out.push(Ann { name, args: String::new() });
            rest = after;
        }
    }
    (out, rest)
}

fn str_lits(s: &str) -> Vec<String> {
    Regex::new(r#""((?:\\.|[^"\\])*)""#).unwrap().captures_iter(s).map(|c| c[1].to_string()).collect()
}

fn named_arg<'a>(args: &'a str, names: &[&str]) -> Option<String> {
    for n in names {
        let re = Regex::new(&format!(r#"(?s)\b{}\s*=\s*("(?:\\.|[^"\\])*"|\{{[^}}]*\}}|[\w.]+)"#, regex::escape(n))).unwrap();
        if let Some(c) = re.captures(args) {
            return Some(c[1].to_string());
        }
    }
    None
}

fn first_value_arg(args: &str) -> Option<String> {
    // `@X("v")` or `@X(value="v")` / `path = {...}`
    if let Some(v) = named_arg(args, &["value", "path"]) {
        return Some(v);
    }
    let t = args.trim();
    if t.starts_with('"') || t.starts_with('{') {
        let end = if t.starts_with('{') { t.find('}').map(|i| i + 1).unwrap_or(t.len()) } else { t[1..].find('"').map(|i| i + 2).unwrap_or(t.len()) };
        return Some(t[..end].to_string());
    }
    None
}

fn paths_of(args: &str) -> Vec<String> {
    match first_value_arg(args) {
        Some(v) => {
            let l = str_lits(&v);
            if l.is_empty() { vec![String::new()] } else { l }
        }
        None => vec![String::new()],
    }
}

fn join_path(a: &str, b: &str) -> String {
    let a = a.trim_matches('/');
    let b = b.trim_matches('/');
    let j = match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (true, false) => b.to_string(),
        (false, true) => a.to_string(),
        _ => format!("{}/{}", a, b),
    };
    format!("/{}", j)
}

fn clean_javadoc(doc: &str) -> (String, String) {
    let mut lines: Vec<String> = vec![];
    for l in doc.lines() {
        let t = l.trim().trim_start_matches("/**").trim_end_matches("*/").trim().trim_start_matches('*').trim();
        if t.starts_with('@') || t.is_empty() {
            if t.starts_with('@') {
                break;
            }
            continue;
        }
        let no_html = Regex::new(r"<[^>]+>").unwrap().replace_all(t, "").to_string();
        let no_link = Regex::new(r"\{@\w+\s+([^}]*)\}").unwrap().replace_all(&no_html, "$1").to_string();
        lines.push(no_link.trim().to_string());
    }
    if lines.is_empty() {
        return (String::new(), String::new());
    }
    let joined = lines.join(" ");
    let first_end = joined.find(['。', '；']).map(|i| i + '。'.len_utf8()).or_else(|| joined.find(". ").map(|i| i + 1));
    let (name, rest) = match first_end {
        Some(i) if i < joined.len() => (joined[..i].trim().to_string(), joined[i..].trim().to_string()),
        _ => (joined.clone(), String::new()),
    };
    let name = name.trim_end_matches(['。', '.', '；']).to_string();
    let name = name.chars().take(60).collect::<String>();
    let desc = if rest.is_empty() { joined } else { format!("{}。{}", name, rest) };
    (name, desc)
}

fn line_of(src: &str, idx: usize) -> usize {
    src[..idx.min(src.len())].bytes().filter(|b| *b == b'\n').count() + 1
}

// ---------------- Java types ----------------

fn java_scalar(ty: &str) -> Option<(&'static str, &'static str)> {
    let t = ty.trim().trim_start_matches("final ").trim();
    Some(match t {
        "String" | "CharSequence" | "char" | "Character" => ("string", ""),
        "UUID" => ("string", "uuid"),
        "Instant" | "LocalDateTime" | "OffsetDateTime" | "ZonedDateTime" | "Date" | "Timestamp" => ("string", "date-time"),
        "LocalDate" => ("string", "date"),
        "Integer" | "int" | "Long" | "long" | "Short" | "short" | "BigInteger" | "byte" | "Byte" => ("integer", ""),
        "Double" | "double" | "Float" | "float" | "BigDecimal" | "Number" => ("number", ""),
        "Boolean" | "boolean" => ("boolean", ""),
        _ => return None,
    })
}

fn unwrap_generic(ty: &str) -> (String, Option<String>) {
    let t = ty.trim();
    if let (Some(a), true) = (t.find('<'), t.ends_with('>')) {
        (t[..a].trim().to_string(), Some(t[a + 1..t.len() - 1].trim().to_string()))
    } else {
        (t.to_string(), None)
    }
}

struct Dto {
    schema: Value,
    #[allow(dead_code)]
    source: String,
}

struct Ctx<'a> {
    index: HashMap<String, PathBuf>,
    files_read: &'a mut usize,
}

impl Ctx<'_> {
    fn read(&mut self, p: &Path) -> Option<String> {
        *self.files_read += 1;
        std::fs::read_to_string(p).ok()
    }

    fn schema_of(&mut self, ty: &str, depth: usize, snippets: &mut Vec<String>) -> Value {
        let (base, inner) = unwrap_generic(ty);
        if let Some((t, f)) = java_scalar(&base) {
            let mut s = json!({"type": t});
            if !f.is_empty() {
                s["format"] = json!(f);
            }
            return s;
        }
        match base.as_str() {
            "List" | "Set" | "Collection" | "Iterable" | "ArrayList" => {
                let item = inner.map(|i| self.schema_of(&i, depth + 1, snippets)).unwrap_or(json!({}));
                return json!({"type": "array", "items": item});
            }
            "Map" | "HashMap" | "Object" | "JsonNode" => return json!({"type": "object"}),
            "Optional" => return inner.map(|i| self.schema_of(&i, depth, snippets)).unwrap_or(json!({})),
            _ => {}
        }
        if ty.ends_with("[]") {
            let item = self.schema_of(ty.trim_end_matches("[]"), depth + 1, snippets);
            return json!({"type": "array", "items": item});
        }
        if depth > 3 {
            return json!({"type": "object"});
        }
        self.dto(&base, depth, snippets).map(|d| d.schema).unwrap_or(json!({"type": "object"}))
    }

    fn dto(&mut self, name: &str, depth: usize, snippets: &mut Vec<String>) -> Option<Dto> {
        let path = self.index.get(name)?.clone();
        let src = self.read(&path)?;
        // record Name(...)
        let rec = Regex::new(&format!(r"(?s)\brecord\s+{}\s*(?:<[^>]*>)?\s*\(", regex::escape(name))).unwrap();
        let mut fields: Vec<(String, String, bool)> = vec![];
        let mut text = String::new();
        if let Some(m) = rec.find(&src) {
            let open = m.end() - 1;
            if let Some(close) = match_close(&src, open, '(', ')') {
                text = src[m.start()..close + 1].to_string();
                for p in split_top_level(&src[open + 1..close]) {
                    let (anns, rest) = leading_annotations(&p);
                    let mut parts: Vec<&str> = rest.rsplitn(2, char::is_whitespace).collect();
                    if parts.len() == 2 {
                        let fname = parts.remove(0).to_string();
                        let fty = parts.remove(0).to_string();
                        let req = anns.iter().any(|a| matches!(a.name.as_str(), "NotNull" | "NotBlank" | "NotEmpty"));
                        fields.push((fname, fty, req));
                    }
                }
            }
        } else {
            let cls = Regex::new(&format!(r"\b(?:class|interface)\s+{}\b", regex::escape(name))).unwrap();
            if let Some(m) = cls.find(&src) {
                if let Some(open) = src[m.end()..].find('{').map(|i| i + m.end()) {
                    if let Some(close) = match_close(&src, open, '{', '}') {
                        let body = &src[open + 1..close];
                        text = src[m.start()..close + 1].chars().take(1800).collect();
                        let mut pending_req = false;
                        let field_re = Regex::new(r"^\s*(?:(?:private|protected|public)\s+)(?:final\s+)?(?:static\s+)?([\w<>\[\], ?.]+?)\s+(\w+)\s*(?:=[^;]*)?;").unwrap();
                        for line in body.lines() {
                            let tl = line.trim();
                            if tl.starts_with('@') {
                                if tl.starts_with("@NotNull") || tl.starts_with("@NotBlank") || tl.starts_with("@NotEmpty") {
                                    pending_req = true;
                                }
                                let rest = Regex::new(r"^(@\w+(\([^)]*\))?\s*)+").unwrap().replace(tl, "").to_string();
                                if rest.is_empty() {
                                    continue;
                                }
                                if let Some(c) = field_re.captures(&rest) {
                                    if !rest.contains("static ") {
                                        fields.push((c[2].to_string(), c[1].to_string(), pending_req));
                                    }
                                    pending_req = false;
                                }
                                continue;
                            }
                            if tl.contains('(') && !tl.contains('=') {
                                pending_req = false;
                                continue;
                            }
                            if let Some(c) = field_re.captures(line) {
                                if !tl.contains(" static ") {
                                    fields.push((c[2].to_string(), c[1].to_string(), pending_req));
                                }
                                pending_req = false;
                            }
                        }
                    }
                }
            }
        }
        if fields.is_empty() {
            return None;
        }
        snippets.push(format!("// {}\n{}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), text));
        let mut props = Map::new();
        let mut required = vec![];
        for (n, t, r) in fields {
            props.insert(n.clone(), self.schema_of(&t, depth + 1, snippets));
            if r {
                required.push(json!(n));
            }
        }
        let mut schema = json!({"type": "object", "properties": Value::Object(props)});
        if !required.is_empty() {
            schema["required"] = Value::Array(required);
        }
        Some(Dto { schema, source: text })
    }
}

// ---------------- naming ----------------

fn camel_words(s: &str) -> Vec<String> {
    let mut words = vec![];
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_uppercase() && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn infer_name(method_name: &str, path: &str) -> String {
    let words = camel_words(method_name);
    let verb = match words.first().map(|s| s.as_str()).unwrap_or("") {
        "list" | "query" | "search" | "find" | "page" => "查询",
        "get" | "fetch" | "read" | "detail" | "show" => "获取",
        "create" | "add" | "new" | "register" => "创建",
        "submit" | "post" | "send" => "提交",
        "update" | "edit" | "modify" | "patch" | "put" => "更新",
        "delete" | "remove" | "drop" => "删除",
        "login" | "signin" => "登录",
        "logout" => "退出登录",
        "cancel" => "取消",
        "upload" => "上传",
        "download" => "下载",
        "confirm" | "approve" => "确认",
        "pay" => "支付",
        _ => "",
    };
    let noun: Vec<String> = if verb.is_empty() { words.clone() } else { words.iter().skip(1).cloned().collect() };
    let noun = if noun.is_empty() { path.trim_matches('/').rsplit('/').next().unwrap_or("").to_string() } else { noun.join(" ") };
    if verb.is_empty() { format!("{}（语义推断）", noun) } else { format!("{} {}（语义推断）", verb, noun) }
}

fn status_of(text: &str) -> Option<u16> {
    let re_num = Regex::new(r"ResponseEntity\s*\.\s*status\s*\(\s*(\d{3})\s*\)").unwrap();
    if let Some(c) = re_num.captures(text) {
        return c[1].parse().ok();
    }
    for (needle, code) in [("CREATED", 201u16), ("ACCEPTED", 202), ("NO_CONTENT", 204), ("BAD_REQUEST", 400)] {
        if Regex::new(&format!(r"HttpStatus\s*\.\s*{}", needle)).unwrap().is_match(text) {
            return Some(code);
        }
    }
    if Regex::new(r"ResponseEntity\s*\.\s*created\s*\(").unwrap().is_match(text) {
        return Some(201);
    }
    if Regex::new(r"ResponseEntity\s*\.\s*noContent\s*\(").unwrap().is_match(text) {
        return Some(204);
    }
    None
}

impl JavaSpringScanner {
    fn scan_file(&self, ctx: &mut Ctx, root: &Path, build_dirs: &[PathBuf], file: &Path, src: &str, out: &mut Vec<ApiOp>) {
        if !(src.contains("@RestController") || src.contains("@Controller")) {
            return;
        }
        let Some(cm) = Regex::new(r"\bclass\s+(\w+)").unwrap().captures(src) else { return };
        let class_name = cm[1].to_string();
        let class_pos = cm.get(0).unwrap().start();
        let class_open = match src[class_pos..].find('{') {
            Some(i) => class_pos + i,
            None => return,
        };
        let class_close = match_close(src, class_open, '{', '}').unwrap_or(src.len() - 1);
        let head = &src[..class_pos];
        let head_start = head.rfind("*/").map(|i| (head[..i].rfind("/**").unwrap_or(0), i + 2));
        let class_doc = head_start.map(|(a, b)| head[a..b].to_string()).unwrap_or_default();
        let region_start = head.rfind("*/").map(|i| i + 2).max(head.rfind(';').map(|i| i + 1)).unwrap_or(0);
        let (head_anns, _) = leading_annotations(&head[region_start..]);
        let class_paths: Vec<String> = head_anns.iter().find(|a| a.name == "RequestMapping").map(|a| paths_of(&a.args)).unwrap_or_else(|| vec![String::new()]);
        let tag_name = head_anns.iter().find(|a| a.name == "Tag").and_then(|a| named_arg(&a.args, &["name"])).map(|s| str_lits(&s).first().cloned().unwrap_or_default()).unwrap_or_default();
        let class_auth = head_anns.iter().any(|a| matches!(a.name.as_str(), "PreAuthorize" | "SecurityRequirement" | "RequireLogin" | "Secured"));
        let (class_doc_name, _) = clean_javadoc(&class_doc);
        let module = module_of(root, file, build_dirs);
        let rel = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
        let body = &src[class_open + 1..class_close];
        let map_re = Regex::new(r"@(Get|Post|Put|Patch|Delete|Request)Mapping\b").unwrap();
        let mut prev_end = 0usize;
        let mut search_from = 0usize;
        while let Some(m) = map_re.find_at(body, search_from) {
            let kind = map_re.captures(&body[m.start()..]).map(|c| c[1].to_string()).unwrap_or_default();
            let after = &body[m.end()..];
            let (args, ann_end) = if after.trim_start().starts_with('(') {
                let off = m.end() + (after.len() - after.trim_start().len());
                match match_close(body, off, '(', ')') {
                    Some(c) => (body[off + 1..c].to_string(), c + 1),
                    None => (String::new(), m.end()),
                }
            } else {
                (String::new(), m.end())
            };
            // signature up to the method body
            let sig_end = body[ann_end..].find(['{', ';']).map(|i| i + ann_end).unwrap_or(body.len());
            let sig_all = &body[ann_end..sig_end];
            let (mut anns, header) = leading_annotations(sig_all);
            let before = &body[prev_end..m.start()];
            let (pre_anns, _) = {
                let b = before.rfind("*/").map(|i| &before[i + 2..]).unwrap_or(before);
                leading_annotations(b)
            };
            anns.extend(pre_anns);
            let doc = before.rfind("*/").and_then(|i| before[..i].rfind("/**").map(|a| before[a..i + 2].to_string())).unwrap_or_default();
            let method_body_end = if body.as_bytes().get(sig_end) == Some(&b'{') { match_close(body, sig_end, '{', '}').unwrap_or(body.len() - 1) } else { sig_end };
            let method_body = &body[sig_end.min(body.len())..(method_body_end + 1).min(body.len())];
            prev_end = (method_body_end + 1).min(body.len());
            search_from = prev_end.max(m.end());
            let header_re = Regex::new(r"(?s)^(?:(?:public|private|protected|static|final|default)\s+)*([\w<>\[\],.? ]+?)\s+(\w+)\s*\((.*)\)\s*(?:throws\s+[\w, .]+)?\s*$").unwrap();
            let Some(hc) = header_re.captures(header.trim()) else { continue };
            let ret_type = hc[1].trim().to_string();
            let method_name = hc[2].to_string();
            let params_src = hc[3].to_string();

            let http_methods: Vec<String> = if kind == "Request" {
                let ms = named_arg(&args, &["method"]).unwrap_or_default();
                let found: Vec<String> = Regex::new(r"RequestMethod\.(\w+)").unwrap().captures_iter(&ms).map(|c| c[1].to_string()).collect();
                if found.is_empty() { vec!["GET".into()] } else { found }
            } else {
                vec![kind.to_ascii_uppercase()]
            };
            let consumes = named_arg(&args, &["consumes"]).map(|s| str_lits(&s).join(",")).unwrap_or_default();
            let produces = named_arg(&args, &["produces"]).map(|s| str_lits(&s).join(",")).unwrap_or_default();

            // parameters
            let mut params: Vec<ApiParam> = vec![];
            let mut body_type: Option<String> = None;
            let mut auth = class_auth;
            let mut idem = false;
            let mut body_param_name = String::new();
            for p in split_top_level(&params_src) {
                let (pa, rest) = leading_annotations(&p);
                let mut parts: Vec<&str> = rest.trim().rsplitn(2, char::is_whitespace).collect();
                if parts.len() < 2 {
                    continue;
                }
                let pname = parts.remove(0).to_string();
                let pty = parts.remove(0).trim().trim_start_matches("final ").to_string();
                for a in &pa {
                    let explicit = first_value_arg(&a.args).and_then(|v| str_lits(&v).first().cloned()).or_else(|| named_arg(&a.args, &["name"]).and_then(|v| str_lits(&v).first().cloned()));
                    let schema = ctx_schema_scalar(&pty);
                    match a.name.as_str() {
                        "PathVariable" => params.push(ApiParam { name: explicit.unwrap_or(pname.clone()), location: "path".into(), required: true, ty: schema, ..Default::default() }),
                        "RequestParam" => {
                            let default = named_arg(&a.args, &["defaultValue"]).and_then(|v| str_lits(&v).first().cloned());
                            let required = named_arg(&a.args, &["required"]).map(|v| v != "false").unwrap_or(true) && default.is_none();
                            params.push(ApiParam { name: explicit.unwrap_or(pname.clone()), location: "query".into(), required, ty: schema, default: default.map(|d| json!(parse_default(&d))), ..Default::default() })
                        }
                        "RequestHeader" => {
                            let hn = explicit.unwrap_or(pname.clone());
                            if hn.eq_ignore_ascii_case("idempotency-key") {
                                idem = true;
                            }
                            if hn.eq_ignore_ascii_case("authorization") {
                                auth = true;
                            } else {
                                params.push(ApiParam { name: hn, location: "header".into(), required: named_arg(&a.args, &["required"]).map(|v| v != "false").unwrap_or(true), ty: "string".into(), ..Default::default() });
                            }
                        }
                        "RequestBody" => {
                            body_type = Some(pty.clone());
                            body_param_name = pname.clone();
                        }
                        "AuthenticationPrincipal" => auth = true,
                        _ => {}
                    }
                }
            }
            if anns.iter().any(|a| matches!(a.name.as_str(), "PreAuthorize" | "SecurityRequirement" | "RequireLogin" | "Secured")) {
                auth = true;
            }
            // names (4-level chain)
            let operation = anns.iter().find(|a| a.name == "Operation" || a.name == "ApiOperation");
            let mut name = String::new();
            let mut desc = String::new();
            let mut doc_source = String::new();
            if let Some(a) = operation {
                if let Some(v) = named_arg(&a.args, &["summary", "value"]).and_then(|v| str_lits(&v).first().cloned()) {
                    name = v;
                    desc = named_arg(&a.args, &["description", "notes"]).and_then(|v| str_lits(&v).first().cloned()).unwrap_or_default();
                    doc_source = if a.name == "Operation" { "@Operation".into() } else { "@ApiOperation".into() };
                }
            }
            if name.is_empty() {
                let (n, d) = clean_javadoc(&doc);
                if !n.is_empty() {
                    name = n;
                    desc = d;
                    doc_source = "JavaDoc".into();
                }
            }
            if name.is_empty() && !tag_name.is_empty() && operation.is_none() {
                // class-level tag alone is not specific enough; fall through to inference
            }
            let inferred = name.is_empty();
            if inferred {
                name = infer_name(&method_name, &join_path(&class_paths[0], &paths_of(&args)[0]));
                doc_source = "语义推断".into();
            }
            // business clue enhancement
            let status = status_of(&format!("{}{}", method_body, anns.iter().map(|a| format!("{}({})", a.name, a.args)).collect::<Vec<_>>().join(" "))).or_else(|| anns.iter().find(|a| a.name == "ResponseStatus").and_then(|a| status_of(&a.args))).unwrap_or(200);
            let mut clues: Vec<String> = vec![];
            if auth { clues.push("需要登录令牌".into()); }
            if idem { clues.push("支持 Idempotency-Key 幂等防重".into()); }
            if status != 200 { clues.push(format!("成功返回 {}", status)); }
            if desc.is_empty() { desc = name.clone(); }
            if !clues.is_empty() && !inferred_all_clues_present(&desc, &clues) {
                desc = format!("{}；{}", desc.trim_end_matches(['。', '.']), clues.join("，"));
                if doc_source == "JavaDoc" || doc_source.starts_with('@') { /* keep original source label */ }
            }

            // body schema
            let mut snippets: Vec<String> = vec![];
            let mut req_body: Option<ApiBody> = None;
            let mut inferred_fields: Vec<String> = vec![];
            if let Some(bt) = &body_type {
                let (base, inner) = unwrap_generic(bt);
                let is_map = matches!(base.as_str(), "Map" | "HashMap" | "JsonNode" | "Object");
                let schema = if is_map {
                    // static `body.get("field")` extraction
                    let re = Regex::new(&format!(r#"(\([A-Za-z]+\)\s*)?{}\s*\.\s*get\s*\(\s*"([^"]+)"\s*\)"#, regex::escape(&body_param_name))).unwrap();
                    let mut props = Map::new();
                    for c in re.captures_iter(method_body) {
                        let ty = match c.get(1).map(|m| m.as_str().trim().trim_matches(|ch| ch == '(' || ch == ')')).unwrap_or("") {
                            "Integer" | "Long" | "int" | "long" => json!({"type": "integer"}),
                            "Double" | "BigDecimal" | "Number" => json!({"type": "number"}),
                            "Boolean" => json!({"type": "boolean"}),
                            _ => json!({"type": "string"}),
                        };
                        props.entry(c[2].to_string()).or_insert(ty);
                    }
                    let _ = inner;
                    json!({"type": "object", "properties": Value::Object(props)})
                } else {
                    ctx.schema_of(bt, 0, &mut snippets)
                };
                if let Some(p) = schema.get("properties").and_then(|p| p.as_object()) {
                    inferred_fields = p.iter().map(|(k, v)| format!("{}:{}", k, v.get("format").and_then(|f| f.as_str()).or(v.get("type").and_then(|t| t.as_str())).unwrap_or("any"))).collect();
                }
                let example = openapi::example_from_schema(&schema, &Value::Null, 0, "");
                let ct = if consumes.is_empty() { "application/json".to_string() } else { consumes.split(',').next().unwrap_or("application/json").to_string() };
                req_body = Some(ApiBody { content_type: ct, schema, example });
            }
            // response
            let envelope = ret_type.contains("ApiResponse") || method_body.contains("ApiResponse.ok(") || method_body.contains("ApiResponse.success(");
            let mut resp_inner = ret_type.clone();
            for w in ["ResponseEntity", "ApiResponse", "Mono", "Result", "CompletableFuture"] {
                loop {
                    let (b, i) = unwrap_generic(&resp_inner);
                    if b == w { resp_inner = i.unwrap_or_default(); } else { break; }
                }
            }
            let data = if resp_inner.is_empty() || resp_inner == "void" || resp_inner == "Void" || resp_inner.starts_with('?') {
                Value::Null
            } else {
                let s = ctx.schema_of(&resp_inner, 0, &mut snippets);
                openapi::example_from_schema(&s, &Value::Null, 0, "")
            };
            let response_example = if envelope {
                json!({"code": "OK", "message": "success", "data": if data.is_null() { json!({}) } else { data }})
            } else {
                data
            };
            let line = line_of(src, class_open + 1 + m.start());
            let sig_snip: String = format!("{}{}\n{}", &body[m.start()..ann_end], sig_all.trim_end(), "").lines().take(12).collect::<Vec<_>>().join("\n");
            for hm in &http_methods {
                for cp in &class_paths {
                    for mp in paths_of(&args) {
                        let path = join_path(cp, &mp);
                        let mut op = ApiOp {
                            id: String::new(),
                            module: module.clone(),
                            controller: class_name.clone(),
                            method: hm.clone(),
                            path: path.clone(),
                            name: name.clone(),
                            summary: desc.clone(),
                            doc_source: doc_source.clone(),
                            source_ref: format!("{}:{}", rel, line),
                            tags: if !tag_name.is_empty() { vec![tag_name.clone()] } else if !class_doc_name.is_empty() { vec![class_doc_name.clone()] } else { vec![] },
                            params: params.clone(),
                            body: req_body.clone(),
                            auth_required: auth && !path.contains("/login") && !path.contains("/register"),
                            auth_scheme: if auth { "bearer".into() } else { String::new() },
                            success_status: status,
                            response_example: response_example.clone(),
                            envelope: if envelope { "ApiResponse<T>".into() } else { String::new() },
                            idempotent: idem,
                            snippet: sig_snip.clone(),
                            dto_source: snippets.join("\n\n").chars().take(4000).collect(),
                            inferred_req_fields: inferred_fields.clone(),
                            confidence: if inferred { 0.55 } else { 0.95 },
                            origin: "code".into(),
                        };
                        if !produces.is_empty() && op.snippet.is_empty() {
                            op.snippet = produces.clone();
                        }
                        op.id = format!("op-{}", op_key(hm, &path).replace([' ', '/', '{', '}'], "-").trim_matches('-'));
                        out.push(op);
                    }
                }
            }
        }
    }
}

fn inferred_all_clues_present(desc: &str, clues: &[String]) -> bool {
    clues.iter().all(|c| desc.contains(c.as_str()) || (c.contains("令牌") && desc.contains("token")) || (c.contains("幂等") && desc.to_lowercase().contains("idempotency")))
}

fn parse_default(s: &str) -> Value {
    s.parse::<i64>().map(|n| json!(n)).unwrap_or_else(|_| json!(s))
}

fn ctx_schema_scalar(ty: &str) -> String {
    java_scalar(ty).map(|(t, _)| t.to_string()).unwrap_or_else(|| "string".into())
}

impl CodeScanner for JavaSpringScanner {
    fn preview(&self, root: &Path) -> Res<Value> {
        if !root.is_dir() {
            return Err(AppError::bad(format!("`{}` is not a directory", root.display())));
        }
        let w = walk(root);
        // metadata only: file names, never file contents
        let controller_files = w.java.iter().filter(|p| p.file_name().map(|n| n.to_string_lossy().contains("Controller")).unwrap_or(false)).count();
        let build_dirs: Vec<PathBuf> = w.build_files.iter().filter_map(|p| p.parent().map(|d| d.to_path_buf())).collect();
        let mut modules: Vec<String> = build_dirs.iter().filter(|d| *d != root).filter_map(|d| d.file_name().map(|n| n.to_string_lossy().to_string())).collect();
        modules.sort();
        let has_maven = w.build_files.iter().any(|p| p.file_name().map(|n| n == "pom.xml").unwrap_or(false));
        let has_gradle = w.build_files.iter().any(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("build.gradle")).unwrap_or(false));
        let framework = if has_maven { "Java / Spring Boot (Maven)" } else if has_gradle { "Java / Spring Boot (Gradle)" } else if !w.java.is_empty() { "Java (build file not found)" } else { "unknown" };
        Ok(json!({
            "root": root.to_string_lossy(), "framework": framework, "modules": modules, "skipped_gateways": w.skipped_gateways,
            "excluded_patterns": EXCLUDED_DIRS.iter().map(|s| s.to_string()).chain(["src/test".to_string()]).collect::<Vec<_>>(),
            "sensitive_patterns": SENSITIVE_PATTERNS, "java_files": w.java.len(), "controller_files": controller_files,
            "files_read": 0, "business_requests_sent": 0
        }))
    }

    fn scan(&self, root: &Path) -> Res<ScanResult> {
        if !root.is_dir() {
            return Err(AppError::bad(format!("`{}` is not a directory", root.display())));
        }
        let w = walk(root);
        let build_dirs: Vec<PathBuf> = w.build_files.iter().filter_map(|p| p.parent().map(|d| d.to_path_buf())).collect();
        let mut index: HashMap<String, PathBuf> = HashMap::new();
        for p in &w.java {
            if let Some(stem) = p.file_stem() {
                index.entry(stem.to_string_lossy().to_string()).or_insert(p.clone());
            }
        }
        let mut files_read = 0usize;
        let mut ops = vec![];
        {
            let mut ctx = Ctx { index, files_read: &mut files_read };
            let candidates: Vec<&PathBuf> = w.java.iter().filter(|p| p.file_name().map(|n| n.to_string_lossy().contains("Controller")).unwrap_or(false)).collect();
            for f in candidates {
                if let Some(src) = ctx.read(f) {
                    self.scan_file(&mut ctx, root, &build_dirs, f, &src, &mut ops);
                }
            }
        }
        ops.sort_by(|a, b| (a.module.clone(), a.path.clone(), a.method.clone()).cmp(&(b.module.clone(), b.path.clone(), b.method.clone())));
        let has_maven = w.build_files.iter().any(|p| p.file_name().map(|n| n == "pom.xml").unwrap_or(false));
        Ok(ScanResult {
            title: root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into()),
            framework: if has_maven { "Java / Spring Boot (Maven)".into() } else { "Java / Spring Boot".into() },
            skipped_gateways: w.skipped_gateways,
            excluded_count: w.excluded,
            files_read,
            ops,
        })
    }
}

pub fn dispatch(p: &Value, action: &str) -> Res<Value> {
    let paths: Vec<String> = arr(p, "paths").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let root = PathBuf::from(paths.first().ok_or_else(|| AppError::bad("`paths` is empty"))?);
    let scanner = JavaSpringScanner;
    match action {
        "ai.scanPreview" => scanner.preview(&root),
        "ai.scanCode" => {
            if b(p, "confirmed") != Some(true) {
                return Err(AppError::confirm("ai.scanCode requires `confirmed: true`; run ai.scanPreview and ask the user first"));
            }
            let r = scanner.scan(&root)?;
            let openapi_doc = openapi::export_openapi(&r.title, &r.ops);
            Ok(json!({
                "title": r.title, "framework": r.framework, "skipped_gateways": r.skipped_gateways, "excluded_count": r.excluded_count,
                "openapi": openapi_doc, "operations": r.ops, "files_read": r.files_read, "business_requests_sent": 0, "kind": "code",
                "notes": [format!("{} source files read, {} excluded (gateways, build output, tests, sensitive files)", r.files_read, r.excluded_count)]
            }))
        }
        other => Err(AppError::bad(format!("unknown action `{}`", other))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn make_repo(dir: &Path) {
        let w = |rel: &str, text: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        w("pom.xml", "<project><modules><module>order-app</module></modules></project>");
        w("order-app/pom.xml", "<project/>");
        w("order-app/src/main/java/demo/dto/CreateOrderRequest.java", r#"package demo.dto;
public record CreateOrderRequest(@NotNull UUID customerId, @NotNull Integer quantity, Instant plannedAt, String note) {}
"#);
        w("order-app/src/main/java/demo/dto/OrderDto.java", r#"package demo.dto;
public class OrderDto {
    private UUID orderId;
    private String status;
    private BigDecimal totalAmount;
}
"#);
        w("order-app/src/main/java/demo/OrderController.java", r#"package demo;
import org.springframework.web.bind.annotation.*;

/**
 * 订单接口。
 */
@RestController
@RequestMapping("/api/orders")
@Tag(name = "orders")
public class OrderController {

    /**
     * 提交订单。个人端提交订单并返回 201，支持幂等防重。
     * @param req body
     */
    @PostMapping
    @PreAuthorize("isAuthenticated()")
    public ResponseEntity<ApiResponse<OrderDto>> submit(@RequestHeader("Idempotency-Key") String key, @Valid @RequestBody CreateOrderRequest req) {
        return ResponseEntity.status(201).body(ApiResponse.ok(new OrderDto()));
    }

    @Operation(summary = "查询订单列表", description = "分页查询当前用户订单")
    @GetMapping({"", "/mine"})
    public ApiResponse<List<OrderDto>> list(@RequestParam(value = "page", defaultValue = "1") int page, @RequestParam(required = false) String status) {
        return ApiResponse.ok(List.of());
    }

    @GetMapping("/{orderId}")
    public OrderDto getDetail(@PathVariable("orderId") UUID orderId) { return null; }

    @PostMapping("/auth/login:wechat")
    public ApiResponse<Map<String, Object>> loginWechat(@RequestBody Map<String, Object> body) {
        String code = (String) body.get("code");
        Integer age = (Integer) body.get("age");
        return ApiResponse.ok(Map.of());
    }

    @RequestMapping(value = "/legacy", method = RequestMethod.PUT, consumes = "application/json")
    public void cancelOrder() { }
}
"#);
        // must be excluded
        w("gateway/pom.xml", "<project/>");
        w("gateway/src/main/java/demo/GatewayController.java", "@RestController @RequestMapping(\"/gw\") class GatewayController { @GetMapping(\"/x\") public String x(){return \"\";} }");
        w("ws-gateway/src/main/java/demo/WsController.java", "@RestController class WsController { @GetMapping(\"/ws\") public String x(){return \"\";} }");
        w("order-app/src/test/java/demo/TestController.java", "@RestController class TestController { @GetMapping(\"/t\") public String x(){return \"\";} }");
        w("order-app/target/classes/Generated.java", "@RestController class G { @GetMapping(\"/g\") public String x(){return \"\";} }");
        w("order-app/.env", "DB_PASSWORD=super-secret-value");
        w("order-app/src/main/resources/application-prod.yml", "password: prod-secret-value");
        w("order-app/src/main/java/demo/KeyController.java", "@RestController class KeyController { @GetMapping(\"/k\") public String x(){return \"\";} }");
    }

    #[test]
    fn preview_reads_no_file_content_and_lists_gateways() {
        let d = tempfile::tempdir().unwrap();
        make_repo(d.path());
        let p = JavaSpringScanner.preview(d.path()).unwrap();
        assert_eq!(p["files_read"], 0);
        assert_eq!(p["framework"], "Java / Spring Boot (Maven)");
        let gws: Vec<String> = p["skipped_gateways"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        assert!(gws.contains(&"gateway".to_string()) && gws.contains(&"ws-gateway".to_string()));
        assert!(!p.to_string().contains("super-secret-value"));
    }

    #[test]
    fn scan_extracts_real_endpoints_with_chinese_names_and_excludes_noise() {
        let d = tempfile::tempdir().unwrap();
        make_repo(d.path());
        let before: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        let r = JavaSpringScanner.scan(d.path()).unwrap();
        // 1 read-only: directory listing unchanged
        let after: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(before.len(), after.len());
        let paths: Vec<String> = r.ops.iter().map(|o| format!("{} {}", o.method, o.path)).collect();
        for want in ["POST /api/orders", "GET /api/orders", "GET /api/orders/mine", "GET /api/orders/{orderId}", "POST /api/orders/auth/login:wechat", "PUT /api/orders/legacy"] {
            assert!(paths.contains(&want.to_string()), "missing {want}, got {paths:?}");
        }
        assert!(!paths.iter().any(|p| p.contains("/gw") || p.contains("/ws") || p.contains("/t") && !p.contains("orders") || p.contains("/g") && !p.contains("orders") || p.contains("/k")), "{paths:?}");
        assert_eq!(r.skipped_gateways.len(), 2);
        assert!(r.excluded_count >= 5);
        let submit = r.ops.iter().find(|o| o.method == "POST" && o.path == "/api/orders").unwrap();
        assert_eq!(submit.name, "提交订单");
        assert_eq!(submit.doc_source, "JavaDoc");
        assert_eq!(submit.success_status, 201);
        assert!(submit.auth_required && submit.idempotent);
        assert!(submit.summary.contains("需要登录令牌") || submit.summary.contains("201"));
        assert!(submit.params.iter().any(|p| p.name == "Idempotency-Key" && p.location == "header"));
        let b = submit.body.as_ref().unwrap();
        assert_eq!(b.schema["required"], json!(["customerId", "quantity"]));
        assert_eq!(b.example["customerId"].as_str().unwrap().len(), 36);
        assert_eq!(submit.response_example["code"], "OK");
        assert!(submit.response_example["data"]["orderId"].is_string());
        assert!(submit.source_ref.contains("OrderController.java:"));
        assert!(submit.dto_source.contains("CreateOrderRequest"));
        let list = r.ops.iter().find(|o| o.method == "GET" && o.path == "/api/orders").unwrap();
        assert_eq!(list.name, "查询订单列表");
        assert_eq!(list.doc_source, "@Operation");
        let page = list.params.iter().find(|p| p.name == "page").unwrap();
        assert!(!page.required && page.default == Some(json!(1)));
        assert!(!list.params.iter().find(|p| p.name == "status").unwrap().required);
        let detail = r.ops.iter().find(|o| o.path == "/api/orders/{orderId}").unwrap();
        assert!(detail.name.contains("语义推断") && detail.doc_source == "语义推断", "{}", detail.name);
        assert!(detail.params.iter().any(|p| p.location == "path" && p.name == "orderId"));
        let wx = r.ops.iter().find(|o| o.path.ends_with("login:wechat")).unwrap();
        assert!(wx.body.as_ref().unwrap().schema["properties"].get("code").is_some() && wx.body.as_ref().unwrap().schema["properties"]["age"]["type"] == "integer");
        assert!(!wx.auth_required);
        assert!(r.ops.iter().all(|o| !o.name.is_empty() && !o.summary.is_empty()), "every op has a readable name and description");
        // none of the secrets reach the output
        let dump = serde_json::to_string(&r.ops).unwrap();
        assert!(!dump.contains("super-secret-value") && !dump.contains("prod-secret-value"));
        // 3.0.3 export re-imports losslessly
        let doc = openapi::export_openapi(&r.title, &r.ops);
        let again = openapi::parse(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(again.ops.len(), r.ops.len());
        let s2 = again.ops.iter().find(|o| o.method == "POST" && o.path == "/api/orders").unwrap();
        assert_eq!(s2.name, "提交订单");
        assert_eq!(s2.source_ref, submit.source_ref);
    }

    #[test]
    fn scan_requires_confirmation() {
        let d = tempfile::tempdir().unwrap();
        let err = dispatch(&json!({"paths": [d.path().to_string_lossy()]}), "ai.scanCode").unwrap_err();
        assert_eq!(err.code, "confirm_required");
        assert!(dispatch(&json!({"paths": [d.path().to_string_lossy()], "confirmed": true}), "ai.scanCode").is_ok());
    }
}
