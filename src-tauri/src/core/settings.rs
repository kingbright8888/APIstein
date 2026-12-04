//! `app_settings` access with typed defaults, plus the settings actions.
use super::db;
use super::http::NetSettings;
use super::util::*;
use super::Core;
use serde_json::{json, Value};

pub const DEFAULTS: &[(&str, &str)] = &[
    ("ui.theme", "glacier"),
    ("ui.locale", "zh-CN"),
    ("ui.split", "vertical"),
    ("net.insecure_tls", "0"),
    ("net.proxy_enabled", "0"),
    ("net.proxy_type", "http"),
    ("net.proxy_addr", ""),
    ("net.timeout_ms", "30000"),
    ("net.mock_start_port", "4321"),
    ("stress.vu_threshold", "100"),
    ("stress.breaker_pct", "30"),
    ("stress.confirm_external", "1"),
    ("history.retention_days", "30"),
    ("history.max_rows", "200000"),
    ("history.sensitive_headers", ""),
    ("git.sync_dir", ""),
    ("memory.long", "1"),
    ("memory.short", "1"),
    ("memory.auto", "1"),
    ("ai.default_model", ""),
];

pub fn default_of(key: &str) -> Option<&'static str> {
    DEFAULTS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

impl Core {
    pub fn setting(&self, key: &str) -> String {
        let db = self.db.lock();
        db::get_setting(&db, key).or_else(|| default_of(key).map(String::from)).unwrap_or_default()
    }

    pub fn setting_i64(&self, key: &str) -> i64 {
        self.setting(key).trim().parse().unwrap_or_else(|_| default_of(key).and_then(|d| d.parse().ok()).unwrap_or(0))
    }

    pub fn setting_bool(&self, key: &str) -> bool {
        matches!(self.setting(key).as_str(), "1" | "true" | "on")
    }

    pub fn net_settings(&self) -> NetSettings {
        let proxy_url = if self.setting_bool("net.proxy_enabled") && !self.setting("net.proxy_addr").trim().is_empty() {
            let addr = self.setting("net.proxy_addr");
            let addr = addr.trim();
            Some(if addr.contains("://") { addr.to_string() } else { format!("{}://{}", if self.setting("net.proxy_type") == "socks5" { "socks5" } else { "http" }, addr) })
        } else {
            None
        };
        NetSettings { insecure_tls: self.setting_bool("net.insecure_tls"), proxy_url, timeout_ms: self.setting_i64("net.timeout_ms").max(100) as u64 }
    }

    pub fn sensitive_headers(&self) -> Vec<String> {
        self.setting("history.sensitive_headers").split([',', '\n', ';']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    }

    pub fn retention(&self) -> (i64, i64) {
        (self.setting_i64("history.retention_days"), self.setting_i64("history.max_rows"))
    }

    /// (vu threshold, breaker percent, confirm external)
    pub fn stress_guard(&self) -> (i64, f64, bool) {
        (self.setting_i64("stress.vu_threshold").max(1), self.setting_i64("stress.breaker_pct").clamp(1, 100) as f64, self.setting_bool("stress.confirm_external"))
    }
}

pub fn dispatch(core: &Core, action: &str, p: &Value) -> Res<Value> {
    match action {
        "settings.get" => {
            let mut m = serde_json::Map::new();
            for (k, d) in DEFAULTS {
                m.insert((*k).to_string(), json!(core.setting(k)));
                let _ = d;
            }
            let db_version = { let db = core.db.lock(); db::user_version(&db)? };
            Ok(json!({
                "settings": m,
                "data_dir": core.data_dir.to_string_lossy(),
                "db_path": core.db_path().to_string_lossy(),
                "db_version": db_version,
                "backup": core.last_backup.lock().clone(),
            }))
        }
        "settings.save" => {
            let key = req_s(p, "key")?;
            if default_of(key).is_none() {
                return Err(AppError::bad(format!("unknown setting `{}`", key)));
            }
            let value = match p.get("value") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Bool(b)) => if *b { "1".into() } else { "0".into() },
                Some(other) => other.to_string(),
                None => return Err(AppError::bad("missing `value`")),
            };
            validate(key, &value)?;
            let db = core.db.lock();
            db::set_setting(&db, key, &value)?;
            drop(db);
            core.on_setting_changed(key, &value);
            Ok(json!({"key": key, "value": value}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

fn validate(key: &str, value: &str) -> Res<()> {
    let num = |lo: i64, hi: i64| -> Res<()> {
        match value.trim().parse::<i64>() {
            Ok(n) if (lo..=hi).contains(&n) => Ok(()),
            _ => Err(AppError::bad(format!("`{}` must be an integer in {}..{}", key, lo, hi))),
        }
    };
    match key {
        "ui.theme" if !["glacier", "aurora", "sapphire"].contains(&value) => Err(AppError::bad("unknown theme")),
        "ui.locale" if !["zh-CN", "en-US"].contains(&value) => Err(AppError::bad("unknown locale")),
        "net.timeout_ms" => num(100, 600_000),
        "net.mock_start_port" => num(1024, 65_000),
        "stress.vu_threshold" => num(1, 100_000),
        "stress.breaker_pct" => num(1, 100),
        "history.retention_days" => num(0, 36_500),
        "history.max_rows" => num(0, 100_000_000),
        "net.proxy_type" if !["http", "socks5"].contains(&value) => Err(AppError::bad("proxy type must be http or socks5")),
        _ => Ok(()),
    }
}
