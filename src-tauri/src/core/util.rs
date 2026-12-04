//! Small shared helpers: ids, time, a tiny PRNG and JSON payload accessors.
use serde::Serialize;
use serde_json::Value;
use std::cell::Cell;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
}

pub type Res<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        AppError { code: code.to_string(), message: message.into() }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new("bad_request", message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }
    pub fn confirm(message: impl Into<String>) -> Self {
        Self::new("confirm_required", message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::new("db", e.to_string())
    }
}
impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::new("io", e.to_string())
    }
}
impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::new("json", e.to_string())
    }
}
impl From<reqwest::Error> for AppError {
    fn from(e: reqwest::Error) -> Self {
        AppError::new("network", e.to_string())
    }
}

pub fn new_id(prefix: &str) -> String {
    let u = uuid::Uuid::new_v4().simple().to_string();
    format!("{}-{}", prefix, &u[..12])
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn iso_from_ms(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// xorshift64* generator. Not cryptographic; used for sampling and fake data only.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn seeded(seed: u64) -> Self {
        Rng(if seed == 0 { 0x9E3779B97F4A7C15 } else { seed })
    }
    pub fn from_entropy() -> Self {
        let u = uuid::Uuid::new_v4().as_u128();
        Rng::seeded((u as u64) ^ ((u >> 64) as u64))
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Inclusive range.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo {
            return lo;
        }
        let span = (hi - lo + 1) as u64;
        lo + (self.next_u64() % span) as i64
    }
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            Some(&items[(self.next_u64() % items.len() as u64) as usize])
        }
    }
}

thread_local! {
    static TL_RNG: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Thread-local convenience random source.
pub fn rand_range(lo: i64, hi: i64) -> i64 {
    let mut r = TL_RNG.with(|c| match c.get() {
        Some(s) => Rng::seeded(s),
        None => Rng::from_entropy(),
    });
    let v = r.range(lo, hi);
    let next = r.next_u64();
    TL_RNG.with(|c| c.set(Some(next)));
    v
}

pub fn rand_f64() -> f64 {
    rand_range(0, 1_000_000) as f64 / 1_000_000.0
}

// ---- payload accessors ----
pub fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str())
}
pub fn s_or<'a>(v: &'a Value, k: &str, d: &'a str) -> &'a str {
    s(v, k).unwrap_or(d)
}
pub fn req_s<'a>(v: &'a Value, k: &str) -> Res<&'a str> {
    s(v, k).ok_or_else(|| AppError::bad(format!("missing field `{}`", k)))
}
pub fn b(v: &Value, k: &str) -> Option<bool> {
    v.get(k).and_then(|x| x.as_bool())
}
pub fn i(v: &Value, k: &str) -> Option<i64> {
    v.get(k).and_then(|x| x.as_i64())
}
pub fn arr<'a>(v: &'a Value, k: &str) -> Vec<&'a Value> {
    v.get(k).and_then(|x| x.as_array()).map(|a| a.iter().collect()).unwrap_or_default()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max).collect();
        format!("{}…[truncated]", t)
    }
}

/// True when `dir` exists (or can be created) and a file can be created and removed inside it.
pub fn is_writable(dir: &std::path::Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".apistein-write-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"probe") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
/// Picks the data directory: `preferred` when writable, otherwise `fallback`. The flag is true on fallback.
pub fn choose_data_dir(preferred: &std::path::Path, fallback: &std::path::Path) -> (PathBuf, bool) {
    if is_writable(preferred) {
        (preferred.to_path_buf(), false)
    } else {
        (fallback.to_path_buf(), true)
    }
}
/// Result of looking at a path the user dropped on the window (FR-01). Directories are never read;
/// only the first 64 KiB of a dropped file is sniffed to choose the import tab.
pub fn stat_dropped_path(path: &str) -> Res<Value> {
    use std::io::Read;
    let p = std::path::Path::new(path.trim().trim_matches('"'));
    let meta = std::fs::metadata(p).map_err(|e| AppError::bad(format!("cannot read `{}`: {}", p.display(), e)))?;
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if meta.is_dir() {
        return Ok(serde_json::json!({"kind": "dir", "path": p.to_string_lossy(), "name": name, "type": "code"}));
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut head = Vec::new();
    std::fs::File::open(p)?.take(64 * 1024).read_to_end(&mut head)?;
    let text = String::from_utf8_lossy(&head).to_lowercase();
    let ty = match ext.as_str() {
        "json" => {
            if (text.contains("_postman_id") || text.contains("schema.getpostman.com") || text.contains("\"item\"")) && !text.contains("\"openapi\"") && !text.contains("\"swagger\"") {
                "postman"
            } else {
                "openapi"
            }
        }
        "yaml" | "yml" => "openapi",
        "md" | "markdown" | "txt" => "doc",
        _ => "unsupported",
    };
    Ok(serde_json::json!({"kind": "file", "path": p.to_string_lossy(), "name": name, "ext": ext, "type": ty, "size": meta.len()}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn data_dir_falls_back_when_the_preferred_location_is_not_writable() {
        let tmp = tempfile::tempdir().unwrap();
        let ok = tmp.path().join("exe").join("data");
        let fallback = tmp.path().join("local").join("data");
        let (d, fell) = choose_data_dir(&ok, &fallback);
        assert_eq!((d, fell), (ok.clone(), false), "a writable preferred directory wins");
        assert!(std::fs::read_dir(&ok).unwrap().next().is_none(), "the probe file is removed again");
        // a directory below a regular file can never be created, like a read-only install location
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let (d, fell) = choose_data_dir(&blocker.join("data"), &fallback);
        assert_eq!((d, fell), (fallback.clone(), true));
        assert!(!is_writable(&blocker.join("data")));
    }
    #[test]
    fn dropped_paths_are_classified_without_reading_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let w = |n: &str, c: &str| {
            let p = tmp.path().join(n);
            std::fs::write(&p, c).unwrap();
            p.to_string_lossy().to_string()
        };
        let ty = |p: &str| stat_dropped_path(p).unwrap()["type"].as_str().unwrap().to_string();
        assert_eq!(stat_dropped_path(&tmp.path().to_string_lossy()).unwrap()["kind"], "dir");
        assert_eq!(ty(&w("a.json", "{\"openapi\":\"3.0.3\",\"info\":{},\"paths\":{}}")), "openapi");
        assert_eq!(ty(&w("b.json", "{\"info\":{\"_postman_id\":\"x\"},\"item\":[]}")), "postman");
        assert_eq!(ty(&w("c.yaml", "openapi: 3.0.3")), "openapi");
        assert_eq!(ty(&w("d.md", "# doc")), "doc");
        assert_eq!(ty(&w("e.exe", "MZ")), "unsupported");
        assert!(stat_dropped_path(&tmp.path().join("missing").to_string_lossy()).is_err());
    }
    #[test]
    fn rng_range_is_inclusive_and_bounded() {
        let mut r = Rng::seeded(42);
        for _ in 0..1000 {
            let v = r.range(3, 7);
            assert!((3..=7).contains(&v));
        }
    }
    #[test]
    fn ids_have_prefix() {
        assert!(new_id("req").starts_with("req-"));
    }
}
