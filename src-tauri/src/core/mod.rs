//! APIstein engine. Independent of Tauri: the desktop shell injects an event emitter,
//! tests inject a collector. Everything the UI does goes through `Core::dispatch`.
pub mod analytics;
pub mod anomaly;
pub mod bundle;
pub mod capture;
pub mod dataset;
pub mod db;
pub mod docimport;
pub mod gitsync;
pub mod history;
pub mod http;
pub mod jsonpath;
pub mod llm;
pub mod mock;
pub mod model;
pub mod openapi;
pub mod redact;
pub mod requests;
pub mod scanner;
pub mod secrets;
pub mod settings;
pub mod stress;
pub mod template;
pub mod util;

use parking_lot::Mutex;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use util::{AppError, Res};

pub type Emitter = Arc<dyn Fn(&str, Value) + Send + Sync>;

pub struct Core {
    pub db: Mutex<Connection>,
    pub data_dir: PathBuf,
    pub emit: Emitter,
    pub mocks: mock::MockManager,
    pub stress: stress::StressManager,
    pub stress_targets: Mutex<std::collections::HashMap<String, Vec<(String, String, String, String)>>>,
    pub last_backup: Mutex<Option<String>>,
    pub session_keys: Mutex<std::collections::HashMap<String, String>>,
    /// Short-term copilot dialogue (user, reply), at most llm::CHAT_BUFFER_ROUNDS rounds, RAM only.
    pub chat_buffer: Mutex<Vec<(String, String)>>,
}

impl Core {
    /// Opens (and migrates) the database under `data_dir`.
    pub fn open(data_dir: PathBuf, emit: Emitter) -> Res<Arc<Core>> {
        std::fs::create_dir_all(&data_dir)?;
        let (conn, backup) = db::open(&data_dir.join("apistein.sqlite3"), &data_dir.join("backups"))?;
        // Sharing on the LAN never survives a restart.
        conn.execute("UPDATE mock_service SET lan_share=0", [])?;
        // Short-term session memory is only valid for one run (FR-54).
        conn.execute("DELETE FROM agent_memory WHERE scope='short'", [])?;
        let core = Arc::new(Core {
            db: Mutex::new(conn),
            data_dir,
            emit,
            mocks: mock::MockManager::default(),
            stress: stress::StressManager::default(),
            stress_targets: Mutex::new(Default::default()),
            last_backup: Mutex::new(backup.map(|b| b.to_string_lossy().to_string())),
            session_keys: Mutex::new(Default::default()),
            chat_buffer: Mutex::new(Vec::new()),
        });
        Ok(core)
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("apistein.sqlite3")
    }

    pub fn on_setting_changed(&self, key: &str, value: &str) {
        // Switching short-term memory off ends the session context immediately.
        if key == "memory.short" && !matches!(value.trim(), "1" | "true" | "on") {
            llm::clear_session(self);
        }
    }
    /// Number of dialogue rounds currently buffered for the copilot.
    pub fn chat_rounds(&self) -> usize {
        self.chat_buffer.lock().len()
    }

    pub async fn shutdown(self: &Arc<Self>) {
        self.stress.stop_all().await;
        mock::shutdown(self).await;
        llm::clear_session(self);
        let db = self.db.lock();
        let _ = db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    pub async fn dispatch(self: &Arc<Self>, action: &str, payload: Value) -> Res<Value> {
        let p = &payload;
        if action.starts_with("history.") || action.starts_with("analytics.") {
            self.mocks.flush().await;
        }
        match action.split('.').next().unwrap_or("") {
            "collection" => match action {
                "collection.applyBundle" => bundle::apply(self, p).await,
                "collection.importCurl" | "collection.importOpenApiFile" => docimport::dispatch(self, action, p).await,
                _ => requests::dispatch(self, action, p),
            },
            "env" => requests::dispatch(self, action, p),
            "dataset" => dataset::dispatch(self, action, p).await,
            "stress" => stress::dispatch(self, action, p).await,
            "http" => http::dispatch(self, action, p).await,
            "history" => history::dispatch(self, action, p).await,
            "mock" => mock::dispatch(self, action, p).await,
            "anomaly" => anomaly::dispatch(self, action, p).await,
            "analytics" => analytics::dispatch(self, action, p),
            "settings" => match action {
                "settings.get" | "settings.save" => settings::dispatch(self, action, p),
                "settings.gitSync" => {
                    let dir = util::s(p, "dir").map(String::from).unwrap_or_else(|| self.setting("git.sync_dir"));
                    gitsync::sync(self, std::path::Path::new(dir.trim()))
                }
                _ => llm::dispatch(self, action, p).await,
            },
            "ai" => match action {
                "ai.parseDoc" => docimport::dispatch(self, action, p).await,
                "ai.importApiBundle" => bundle::build_draft(self, p),
                "ai.exportSpec" => export_spec(p),
                "ai.scanPreview" | "ai.scanCode" => {
                    let (a, pp) = (action.to_string(), p.clone());
                    tokio::task::spawn_blocking(move || scanner::dispatch(&pp, &a)).await.map_err(|e| AppError::internal(e.to_string()))?
                }
                "ai.importMock" => {
                    let mut q = p.clone();
                    q["outputs"] = json!({"apis": false, "mock": true});
                    bundle::build_draft(self, &q)
                }
                "ai.generateDataset" => dataset::dispatch(self, action, p).await,
                _ => llm::dispatch(self, action, p).await,
            },
            "app" => match action {
                "app.ping" => Ok(json!({"pong": true, "version": "2.0.0"})),
                "app.status" => Ok(self.status()),
                "app.statPath" => util::stat_dropped_path(util::req_s(p, "path")?),
                _ => Err(AppError::bad(format!("unknown action `{}`", action))),
            },
            _ => Err(AppError::bad(format!("unknown action `{}`", action))),
        }
    }

    pub fn status(&self) -> Value {
        let db = self.db.lock();
        let n = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };
        let running: Vec<Value> = {
            let mut st = db.prepare("SELECT id,name,port FROM mock_service").unwrap();
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))
                .unwrap()
                .filter_map(|x| x.ok())
                .filter_map(|(id, name, port)| self.mocks.is_running(&id).map(|p| json!({"id": id, "name": name, "port": p, "configured_port": port})))
                .collect()
        };
        json!({
            "sqlite_ready": true, "db_version": db::user_version(&db).unwrap_or(0),
            "mock_running": running, "datasets": n("SELECT count(*) FROM test_dataset"),
            "requests": n("SELECT count(*) FROM request_item"), "history": n("SELECT count(*) FROM request_history"),
        })
    }
}

fn export_spec(p: &Value) -> Res<Value> {
    let fmt = util::req_s(p, "format")?;
    let ops: Vec<model::ApiOp> = serde_json::from_value(p.get("operations").cloned().unwrap_or(json!([])))?;
    let title = util::s(p, "title").unwrap_or("APIstein export");
    match fmt {
        "openapi_json" => {
            let doc = openapi::export_openapi(title, &ops);
            Ok(json!({"filename": format!("{}.openapi.json", slug_file(title)), "content": serde_json::to_string_pretty(&doc)?}))
        }
        "markdown" => Ok(json!({"filename": format!("{}.md", slug_file(title)), "content": openapi::export_markdown(title, &ops)})),
        other => Err(AppError::bad(format!("unsupported format `{}`", other))),
    }
}

pub fn slug_file(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let t = t.trim_matches('-').to_string();
    if t.is_empty() { "export".into() } else { t }
}
