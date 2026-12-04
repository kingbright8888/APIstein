//! A small JSONPath subset: `$`, `.key`, `['key']`, `[n]`, `[*]`, `..key`.
//! Enough for assertions, extractors, Mock conditions and anomaly patches.
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Key(String),
    Index(usize),
    Wildcard,
    Recursive(String),
}

pub fn parse(path: &str) -> Option<Vec<Tok>> {
    let p = path.trim();
    let mut chars: Vec<char> = p.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut i = 0;
    if chars[0] == '$' {
        i = 1;
    } else if chars[0] != '.' && chars[0] != '[' {
        // allow bare `a.b.c`
        chars.insert(0, '.');
    }
    let mut out = Vec::new();
    while i < chars.len() {
        match chars[i] {
            '.' => {
                if i + 1 < chars.len() && chars[i + 1] == '.' {
                    i += 2;
                    let (k, n) = read_ident(&chars, i);
                    if k.is_empty() {
                        return None;
                    }
                    out.push(Tok::Recursive(k));
                    i = n;
                } else {
                    i += 1;
                    if i < chars.len() && chars[i] == '*' {
                        out.push(Tok::Wildcard);
                        i += 1;
                    } else {
                        let (k, n) = read_ident(&chars, i);
                        if k.is_empty() {
                            return None;
                        }
                        out.push(Tok::Key(k));
                        i = n;
                    }
                }
            }
            '[' => {
                let close = chars[i..].iter().position(|c| *c == ']')? + i;
                let inner: String = chars[i + 1..close].iter().collect();
                let inner = inner.trim();
                if inner == "*" {
                    out.push(Tok::Wildcard);
                } else if (inner.starts_with('\'') && inner.ends_with('\'') && inner.len() >= 2)
                    || (inner.starts_with('"') && inner.ends_with('"') && inner.len() >= 2)
                {
                    out.push(Tok::Key(inner[1..inner.len() - 1].to_string()));
                } else if let Ok(n) = inner.parse::<usize>() {
                    out.push(Tok::Index(n));
                } else {
                    return None;
                }
                i = close + 1;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn read_ident(chars: &[char], mut i: usize) -> (String, usize) {
    let mut s = String::new();
    while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
        s.push(chars[i]);
        i += 1;
    }
    (s, i)
}

fn find_recursive<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) {
                out.push(x);
            }
            for x in m.values() {
                find_recursive(x, key, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| find_recursive(x, key, out)),
        _ => {}
    }
}

pub fn select<'a>(root: &'a Value, path: &str) -> Vec<&'a Value> {
    let toks = match parse(path) {
        Some(t) => t,
        None => return vec![],
    };
    let mut cur: Vec<&Value> = vec![root];
    for t in toks {
        let mut next = Vec::new();
        for v in cur {
            match &t {
                Tok::Key(k) => {
                    if let Some(x) = v.get(k.as_str()) {
                        next.push(x);
                    }
                }
                Tok::Index(n) => {
                    if let Some(x) = v.get(*n) {
                        next.push(x);
                    }
                }
                Tok::Wildcard => match v {
                    Value::Array(a) => next.extend(a.iter()),
                    Value::Object(m) => next.extend(m.values()),
                    _ => {}
                },
                Tok::Recursive(k) => find_recursive(v, k, &mut next),
            }
        }
        cur = next;
    }
    cur
}

pub fn first<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    select(root, path).into_iter().next()
}

/// Sets the value at a concrete (wildcard-free) path, creating objects as needed.
pub fn set(root: &mut Value, path: &str, value: Value) -> bool {
    let toks = match parse(path) {
        Some(t) if !t.is_empty() => t,
        _ => return false,
    };
    let mut cur = root;
    for (idx, t) in toks.iter().enumerate() {
        let last = idx == toks.len() - 1;
        match t {
            Tok::Key(k) => {
                if !cur.is_object() {
                    if cur.is_null() {
                        *cur = Value::Object(Default::default());
                    } else {
                        return false;
                    }
                }
                let m = cur.as_object_mut().unwrap();
                if last {
                    m.insert(k.clone(), value);
                    return true;
                }
                cur = m.entry(k.clone()).or_insert(Value::Null);
            }
            Tok::Index(n) => {
                let a = match cur.as_array_mut() {
                    Some(a) => a,
                    None => return false,
                };
                if *n >= a.len() {
                    return false;
                }
                if last {
                    a[*n] = value;
                    return true;
                }
                cur = &mut a[*n];
            }
            _ => return false,
        }
    }
    false
}

/// Removes the value at a concrete path. Returns true when something was removed.
pub fn remove(root: &mut Value, path: &str) -> bool {
    let toks = match parse(path) {
        Some(t) if !t.is_empty() => t,
        _ => return false,
    };
    let mut cur = root;
    for (idx, t) in toks.iter().enumerate() {
        let last = idx == toks.len() - 1;
        match t {
            Tok::Key(k) => {
                let m = match cur.as_object_mut() {
                    Some(m) => m,
                    None => return false,
                };
                if last {
                    return m.remove(k).is_some();
                }
                cur = match m.get_mut(k) {
                    Some(x) => x,
                    None => return false,
                };
            }
            Tok::Index(n) => {
                let a = match cur.as_array_mut() {
                    Some(a) => a,
                    None => return false,
                };
                if *n >= a.len() {
                    return false;
                }
                if last {
                    a.remove(*n);
                    return true;
                }
                cur = &mut a[*n];
            }
            _ => return false,
        }
    }
    false
}

pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "integer"
            } else {
                "number"
            }
        }
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selects_nested_keys_indexes_and_wildcards() {
        let v = json!({"data":{"items":[{"id":1},{"id":2}],"accessToken":"t"}});
        assert_eq!(first(&v, "$.data.accessToken"), Some(&json!("t")));
        assert_eq!(first(&v, "$.data.items[1].id"), Some(&json!(2)));
        assert_eq!(select(&v, "$.data.items[*].id").len(), 2);
        assert_eq!(first(&v, "$..accessToken"), Some(&json!("t")));
        assert_eq!(first(&v, "$['data']['accessToken']"), Some(&json!("t")));
        assert!(first(&v, "$.data.missing").is_none());
        assert!(first(&v, "data.accessToken").is_some());
    }

    #[test]
    fn set_and_remove_concrete_paths() {
        let mut v = json!({"a":{"b":1},"list":[1,2]});
        assert!(set(&mut v, "$.a.b", json!("x")));
        assert!(set(&mut v, "$.a.c", json!(true)));
        assert!(set(&mut v, "$.list[1]", json!(9)));
        assert_eq!(v, json!({"a":{"b":"x","c":true},"list":[1,9]}));
        assert!(remove(&mut v, "$.a.b"));
        assert!(!remove(&mut v, "$.a.nope"));
        assert_eq!(v["a"], json!({"c":true}));
    }

    #[test]
    fn integer_and_string_types_are_distinct() {
        assert_eq!(type_name(&json!(2)), "integer");
        assert_eq!(type_name(&json!("2")), "string");
        assert_eq!(type_name(&json!(2.5)), "number");
    }
}
