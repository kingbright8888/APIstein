//! Shared data shapes exchanged between the engine, SQLite JSON columns and the UI.
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct KV {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub desc: String,
}

impl KV {
    pub fn new(k: &str, v: &str) -> KV {
        KV { key: k.into(), value: v.into(), enabled: true, desc: String::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AuthDef {
    #[serde(default = "none_s", rename = "type")]
    pub kind: String, // none | bearer | apikey | basic
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "header_s")]
    pub location: String, // header | query
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}
fn none_s() -> String {
    "none".into()
}
fn header_s() -> String {
    "header".into()
}
impl Default for AuthDef {
    fn default() -> Self {
        AuthDef { kind: "none".into(), token: String::new(), key: String::new(), value: String::new(), location: "header".into(), username: String::new(), password: String::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BodyReq {
    #[serde(default = "none_s")]
    pub mode: String, // none | raw | form | urlencoded | binary
    #[serde(default)]
    pub raw: String,
    #[serde(default = "json_s")]
    pub raw_type: String, // json | xml | text
    #[serde(default)]
    pub form: Vec<KV>,
    #[serde(default)]
    pub binary_path: String,
}
fn json_s() -> String {
    "json".into()
}
impl Default for BodyReq {
    fn default() -> Self {
        BodyReq { mode: "none".into(), raw: String::new(), raw_type: "json".into(), form: vec![], binary_path: String::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Assertion {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// status | jsonpath | header | body_contains | time_lt
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub target: String,
    /// eq | ne | gt | lt | gte | lte | contains | exists | not_exists | type_is | matches
    #[serde(default)]
    pub op: String,
    #[serde(default)]
    pub expected: Value,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Extractor {
    #[serde(default)]
    pub id: String,
    /// jsonpath | header
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub var: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RequestDef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub params: Vec<KV>,
    #[serde(default)]
    pub headers: Vec<KV>,
    #[serde(default)]
    pub auth: AuthDef,
    #[serde(default)]
    pub body: BodyReq,
    #[serde(default)]
    pub assertions: Vec<Assertion>,
    #[serde(default)]
    pub extract: Vec<Extractor>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source_ref: String,
    #[serde(default)]
    pub mock_route_id: Option<String>,
    #[serde(default)]
    pub op_key: String,
    #[serde(default)]
    pub anomaly_cases: Vec<Value>,
    #[serde(default)]
    pub stress_config: Value,
}

// -------- API operation (source-neutral) --------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ApiParam {
    pub name: String,
    #[serde(rename = "in")]
    pub location: String, // path | query | header | cookie
    #[serde(default)]
    pub required: bool,
    #[serde(default, rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub example: Option<Value>,
    #[serde(default)]
    pub description: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ApiBody {
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub schema: Value,
    #[serde(default)]
    pub example: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ApiOp {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub module: String,
    #[serde(default)]
    pub controller: String,
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub doc_source: String,
    #[serde(default)]
    pub source_ref: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub params: Vec<ApiParam>,
    #[serde(default)]
    pub body: Option<ApiBody>,
    #[serde(default)]
    pub auth_required: bool,
    #[serde(default)]
    pub auth_scheme: String,
    #[serde(default)]
    pub success_status: u16,
    #[serde(default)]
    pub response_example: Value,
    #[serde(default)]
    pub envelope: String,
    #[serde(default)]
    pub idempotent: bool,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub dto_source: String,
    #[serde(default)]
    pub inferred_req_fields: Vec<String>,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub origin: String, // openapi | code | markdown | postman | curl | text
}

/// Stable matching key: `METHOD /normalized/path` with `{param}` placeholders unified.
/// Colon actions such as `/auth/login:wechat` stay literal (the colon is not at a segment start).
pub fn op_key(method: &str, path: &str) -> String {
    let mut p = path.trim();
    if let Some((a, _)) = p.split_once('?') {
        p = a;
    }
    let segs: Vec<String> = p
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let is_brace = s.starts_with('{') && s.ends_with('}');
            let is_colon = s.starts_with(':') && s.len() > 1 && s[1..].chars().all(|c| c.is_alphanumeric() || c == '_');
            if is_brace || is_colon { "{}".to_string() } else { s.to_ascii_lowercase() }
        })
        .collect();
    format!("{} /{}", method.to_ascii_uppercase(), segs.join("/"))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_key_unifies_path_parameter_styles() {
        assert_eq!(op_key("get", "/api/Orders/{orderId}/"), "GET /api/orders/{}");
        assert_eq!(op_key("GET", "/api/orders/:id"), "GET /api/orders/{}");
        assert_eq!(op_key("POST", "/api/auth/login:wechat"), "POST /api/auth/login:wechat");
    }

    #[test]
    fn request_def_accepts_partial_json() {
        let r: RequestDef = serde_json::from_str(r#"{"name":"x","method":"GET","url":"http://a","headers":[{"key":"A","value":"b"}]}"#).unwrap();
        assert!(r.headers[0].enabled);
        assert_eq!(r.auth.kind, "none");
        assert_eq!(r.body.mode, "none");
    }
}
