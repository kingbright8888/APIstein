//! SQLite storage: WAL + foreign keys, `user_version` 1 -> 2 -> 3 -> 4 migrations,
//! automatic backup before any upgrade of an existing database.
use super::util::{AppError, Res};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

pub const LATEST_VERSION: i64 = 4;

/// Baseline schema (user_version = 1).
pub fn schema_v1(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        r#"
CREATE TABLE IF NOT EXISTS workspace (
  id TEXT PRIMARY KEY, name TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
INSERT OR IGNORE INTO workspace(id, name) VALUES ('local', 'Local workspace');

CREATE TABLE IF NOT EXISTS folder (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  parent_id TEXT REFERENCES folder(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  headers_json TEXT NOT NULL DEFAULT '[]',
  sort INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS request_item (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  folder_id TEXT REFERENCES folder(id) ON DELETE SET NULL,
  name TEXT NOT NULL,
  method TEXT NOT NULL DEFAULT 'GET',
  url TEXT NOT NULL DEFAULT '',
  params_json TEXT NOT NULL DEFAULT '[]',
  headers_json TEXT NOT NULL DEFAULT '[]',
  auth_json TEXT NOT NULL DEFAULT '{"type":"none"}',
  body_json TEXT NOT NULL DEFAULT '{"mode":"none"}',
  assertions_json TEXT NOT NULL DEFAULT '[]',
  extract_json TEXT NOT NULL DEFAULT '[]',
  mock_route_id TEXT,
  op_key TEXT NOT NULL DEFAULT '',
  op_sig TEXT NOT NULL DEFAULT '',
  sort INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS request_op_key ON request_item(op_key);

CREATE TABLE IF NOT EXISTS environment (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  name TEXT NOT NULL,
  vars_json TEXT NOT NULL DEFAULT '{"vars":[],"headers":[]}',
  is_active INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS request_history (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  request_id TEXT,
  request_name TEXT NOT NULL DEFAULT '',
  method TEXT NOT NULL,
  url TEXT NOT NULL,
  host TEXT NOT NULL DEFAULT '',
  path TEXT NOT NULL DEFAULT '',
  req_headers_json TEXT NOT NULL DEFAULT '[]',
  req_body TEXT NOT NULL DEFAULT '',
  status INTEGER NOT NULL DEFAULT 0,
  resp_headers_json TEXT NOT NULL DEFAULT '[]',
  resp_body TEXT NOT NULL DEFAULT '',
  dur_ms REAL NOT NULL DEFAULT 0,
  resp_size INTEGER NOT NULL DEFAULT 0,
  assertions_json TEXT NOT NULL DEFAULT '[]',
  error TEXT NOT NULL DEFAULT '',
  starred INTEGER NOT NULL DEFAULT 0,
  archived_folder TEXT NOT NULL DEFAULT '',
  replay_of TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  ts_ms INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS history_time ON request_history(ts_ms DESC);
CREATE INDEX IF NOT EXISTS history_request ON request_history(request_id);

CREATE TABLE IF NOT EXISTS mock_service (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  name TEXT NOT NULL,
  port INTEGER NOT NULL,
  base_path TEXT NOT NULL DEFAULT '',
  lan_share INTEGER NOT NULL DEFAULT 0,
  lan_key TEXT NOT NULL DEFAULT '',
  proxy_enabled INTEGER NOT NULL DEFAULT 0,
  proxy_upstream TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS mock_route (
  id TEXT PRIMARY KEY,
  service_id TEXT NOT NULL REFERENCES mock_service(id) ON DELETE CASCADE,
  method TEXT NOT NULL,
  path TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  sort INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS mock_rule (
  id TEXT PRIMARY KEY,
  route_id TEXT NOT NULL REFERENCES mock_route(id) ON DELETE CASCADE,
  ord INTEGER NOT NULL DEFAULT 0,
  name TEXT NOT NULL DEFAULT '',
  logic TEXT NOT NULL DEFAULT 'AND',
  conditions_json TEXT NOT NULL DEFAULT '[]',
  status INTEGER NOT NULL DEFAULT 200,
  headers_json TEXT NOT NULL DEFAULT '[]',
  body TEXT NOT NULL DEFAULT '',
  delay_min INTEGER NOT NULL DEFAULT 0,
  delay_max INTEGER NOT NULL DEFAULT 0,
  fault_rate REAL NOT NULL DEFAULT 0,
  fault_status INTEGER NOT NULL DEFAULT 503
);

CREATE TABLE IF NOT EXISTS mock_log (
  id TEXT PRIMARY KEY,
  service_id TEXT NOT NULL,
  route_id TEXT NOT NULL DEFAULT '',
  rule_name TEXT NOT NULL DEFAULT '',
  ip TEXT NOT NULL DEFAULT '',
  method TEXT NOT NULL,
  path TEXT NOT NULL,
  query TEXT NOT NULL DEFAULT '',
  req_headers_json TEXT NOT NULL DEFAULT '[]',
  req_body TEXT NOT NULL DEFAULT '',
  status INTEGER NOT NULL DEFAULT 0,
  resp_body TEXT NOT NULL DEFAULT '',
  dur_ms REAL NOT NULL DEFAULT 0,
  note TEXT NOT NULL DEFAULT '',
  error_category TEXT NOT NULL DEFAULT 'none',
  ts_ms INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS mock_log_time ON mock_log(service_id, ts_ms DESC);

CREATE TABLE IF NOT EXISTS llm_model (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  provider TEXT NOT NULL DEFAULT 'openai',
  base_url TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL DEFAULT '',
  temperature REAL NOT NULL DEFAULT 0.2,
  max_tokens INTEGER NOT NULL DEFAULT 4096,
  vision INTEGER NOT NULL DEFAULT 0,
  use_keychain INTEGER NOT NULL DEFAULT 1,
  is_default INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS agent_memory (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  scope TEXT NOT NULL DEFAULT 'long',
  category TEXT NOT NULL DEFAULT 'general',
  content TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS app_settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS import_bundle (
  id TEXT PRIMARY KEY,
  payload_json TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
PRAGMA user_version = 1;
"#,
    )
}

fn migrate_v1_to_v2(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        r#"
ALTER TABLE mock_route   ADD COLUMN name         TEXT NOT NULL DEFAULT '';
ALTER TABLE mock_route   ADD COLUMN description  TEXT NOT NULL DEFAULT '';
ALTER TABLE mock_route   ADD COLUMN source_ref   TEXT NOT NULL DEFAULT '';
ALTER TABLE mock_route   ADD COLUMN chaos_preset TEXT NOT NULL DEFAULT 'normal';

ALTER TABLE request_item ADD COLUMN description        TEXT NOT NULL DEFAULT '';
ALTER TABLE request_item ADD COLUMN source_ref         TEXT NOT NULL DEFAULT '';
ALTER TABLE request_item ADD COLUMN anomaly_cases_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE request_item ADD COLUMN stress_config_json TEXT NOT NULL DEFAULT '{}';
PRAGMA user_version = 2;
"#,
    )
}

fn migrate_v2_to_v3(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        r#"
CREATE TABLE IF NOT EXISTS test_run_batch (
  id                    TEXT PRIMARY KEY,
  workspace_id          TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  target_kind           TEXT NOT NULL CHECK(target_kind IN ('request','folder')),
  target_id             TEXT NOT NULL,
  run_kind              TEXT NOT NULL CHECK(run_kind IN ('suite','anomaly','stress')),
  config_json           TEXT NOT NULL DEFAULT '{}',
  summary_json          TEXT NOT NULL DEFAULT '{}',
  timeseries_json       TEXT NOT NULL DEFAULT '[]',
  histogram_json        TEXT NOT NULL DEFAULT '{}',
  status_breakdown_json TEXT NOT NULL DEFAULT '{}',
  circuit_broken        INTEGER NOT NULL DEFAULT 0,
  created_at            TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS batch_target_time ON test_run_batch(target_id, created_at DESC);

ALTER TABLE request_history ADD COLUMN batch_id       TEXT REFERENCES test_run_batch(id) ON DELETE SET NULL;
ALTER TABLE request_history ADD COLUMN run_kind       TEXT NOT NULL DEFAULT 'debug';
ALTER TABLE request_history ADD COLUMN error_category TEXT NOT NULL DEFAULT 'none';
CREATE INDEX IF NOT EXISTS history_batch_cat ON request_history(batch_id, error_category);
PRAGMA user_version = 3;
"#,
    )
}

fn migrate_v3_to_v4(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        r#"
CREATE TABLE IF NOT EXISTS test_dataset (
  id                     TEXT PRIMARY KEY,
  workspace_id           TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  name                   TEXT NOT NULL,
  format                 TEXT NOT NULL CHECK(format IN ('csv','json','jsonl')),
  storage_mode           TEXT NOT NULL CHECK(storage_mode IN ('managed','stream_ref')),
  file_path              TEXT NOT NULL,
  size_bytes             INTEGER NOT NULL DEFAULT 0,
  row_count              INTEGER NOT NULL DEFAULT 0,
  columns_json           TEXT NOT NULL DEFAULT '[]',
  sensitive_columns_json TEXT NOT NULL DEFAULT '[]',
  sha256                 TEXT NOT NULL DEFAULT '',
  created_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX IF NOT EXISTS dataset_ws_time ON test_dataset(workspace_id, created_at DESC);

CREATE TABLE IF NOT EXISTS test_fuzz_dict (
  id           TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL DEFAULT 'local' REFERENCES workspace(id),
  name         TEXT NOT NULL,
  category     TEXT NOT NULL DEFAULT 'custom',
  builtin      INTEGER NOT NULL DEFAULT 0,
  entries_json TEXT NOT NULL DEFAULT '[]',
  created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
PRAGMA user_version = 4;
"#,
    )
}

/// Unified read-only view over debug/anomaly/stress history and Mock inbound logs.
fn refresh_views(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        r#"
DROP VIEW IF EXISTS traffic;
CREATE VIEW traffic AS
SELECT id, ts_ms, run_kind, method, host, path, status, dur_ms, error_category,
       COALESCE(request_id,'') AS target_id, request_name AS name, COALESCE(batch_id,'') AS batch_id,
       'history' AS source
  FROM request_history
UNION ALL
SELECT id, ts_ms, 'mock' AS run_kind, method, '' AS host, path, status, dur_ms, error_category,
       route_id AS target_id, COALESCE((SELECT r.name FROM mock_route r WHERE r.id = mock_log.route_id), rule_name) AS name, '' AS batch_id, 'mock_log' AS source
  FROM mock_log;
"#,
    )
}

pub fn user_version(c: &Connection) -> rusqlite::Result<i64> {
    c.query_row("PRAGMA user_version", [], |r| r.get(0))
}

/// Opens (creating if needed) the database and migrates it to the latest version.
/// Returns the connection and, when an existing database was upgraded, the backup path.
pub fn open(db_path: &Path, backup_dir: &Path) -> Res<(Connection, Option<PathBuf>)> {
    if let Some(dir) = db_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let existed = db_path.exists() && std::fs::metadata(db_path).map(|m| m.len() > 0).unwrap_or(false);
    let mut c = Connection::open(db_path)?;
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
    let mut ver = user_version(&c)?;
    let mut backup = None;
    if ver == 0 {
        // Either a fresh file or a file without any of our tables.
        let has_tables: i64 =
            c.query_row("SELECT count(*) FROM sqlite_master WHERE type='table'", [], |r| r.get(0))?;
        if has_tables == 0 {
            schema_v1(&c)?;
            ver = 1;
        } else {
            return Err(AppError::new("db", "database has no user_version but contains foreign tables"));
        }
    } else if ver < LATEST_VERSION && existed {
        backup = Some(backup_db(&c, db_path, backup_dir, ver)?);
    }
    if ver > LATEST_VERSION {
        return Err(AppError::new("db", format!("database version {} is newer than supported {}", ver, LATEST_VERSION)));
    }
    while ver < LATEST_VERSION {
        let tx = c.transaction()?;
        match ver {
            1 => migrate_v1_to_v2(&tx)?,
            2 => migrate_v2_to_v3(&tx)?,
            3 => migrate_v3_to_v4(&tx)?,
            _ => break,
        }
        tx.commit()?;
        ver = user_version(&c)?;
    }
    refresh_views(&c)?;
    Ok((c, backup))
}

fn backup_db(c: &Connection, db_path: &Path, backup_dir: &Path, ver: i64) -> Res<PathBuf> {
    std::fs::create_dir_all(backup_dir)?;
    let _ = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%3f");
    let dest = backup_dir.join(format!("apistein-v{}-{}.sqlite3", ver, stamp));
    std::fs::copy(db_path, &dest)?;
    Ok(dest)
}

pub fn get_setting(c: &Connection, key: &str) -> Option<String> {
    c.query_row("SELECT value FROM app_settings WHERE key=?1", [key], |r| r.get::<_, String>(0)).ok()
}

pub fn set_setting(c: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO app_settings(key,value,updated_at) VALUES(?1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))
         ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        [key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_database_reaches_v4_with_wal_and_fk() {
        let dir = tempfile::tempdir().unwrap();
        let (c, backup) = open(&dir.path().join("a.sqlite3"), &dir.path().join("bk")).unwrap();
        assert_eq!(user_version(&c).unwrap(), 4);
        assert!(backup.is_none());
        let mode: String = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let fk: i64 = c.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 1);
        for t in ["test_run_batch", "test_dataset", "test_fuzz_dict", "mock_log"] {
            let n: i64 = c
                .query_row("SELECT count(*) FROM sqlite_master WHERE name=?1", [t], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 1, "{t}");
        }
    }

    #[test]
    fn v1_database_is_backed_up_and_migrated_keeping_data() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("old.sqlite3");
        {
            let c = Connection::open(&p).unwrap();
            c.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
            schema_v1(&c).unwrap();
            c.execute(
                "INSERT INTO request_item(id,name,method,url) VALUES('r1','legacy order','GET','http://x/orders')",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO request_history(id,method,url,status) VALUES('h1','GET','http://x/orders',200)",
                [],
            )
            .unwrap();
            assert_eq!(user_version(&c).unwrap(), 1);
        }
        let bk = dir.path().join("bk");
        let (c, backup) = open(&p, &bk).unwrap();
        assert_eq!(user_version(&c).unwrap(), 4);
        let backup = backup.expect("backup path");
        assert!(backup.exists());
        // Backup stays at v1 and keeps the data.
        let b = Connection::open(&backup).unwrap();
        assert_eq!(user_version(&b).unwrap(), 1);
        // Migrated data stays readable and new columns have defaults.
        let (name, desc): (String, String) = c
            .query_row("SELECT name, description FROM request_item WHERE id='r1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((name.as_str(), desc.as_str()), ("legacy order", ""));
        let kind: String = c.query_row("SELECT run_kind FROM request_history WHERE id='h1'", [], |r| r.get(0)).unwrap();
        assert_eq!(kind, "debug");
    }

    #[test]
    fn reopening_a_current_database_does_not_backup() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.sqlite3");
        drop(open(&p, &dir.path().join("bk")).unwrap());
        let (_c, backup) = open(&p, &dir.path().join("bk")).unwrap();
        assert!(backup.is_none());
    }
}
