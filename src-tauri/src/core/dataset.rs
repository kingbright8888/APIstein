//! Workspace shared datasets: CSV / JSON / JSONL import, tiered storage (<= 5 MiB managed copy,
//! larger files are referenced and streamed), sensitive column masking and the four consumption strategies.
use super::redact::{self, MASK};
use super::util::*;
use super::Core;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

pub const MANAGED_LIMIT: u64 = 5 * 1024 * 1024;
pub const PREVIEW_LIMIT: usize = 20;
const INDEX_STEP: usize = 1024;

pub type Row = HashMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Csv,
    Json,
    Jsonl,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s {
            "csv" => Some(Format::Csv),
            "json" => Some(Format::Json),
            "jsonl" | "ndjson" => Some(Format::Jsonl),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Json => "json",
            Format::Jsonl => "jsonl",
        }
    }
}

fn val_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn json_row(v: &Value) -> Option<Row> {
    v.as_object().map(|m| m.iter().map(|(k, x)| (k.clone(), val_to_string(x))).collect())
}

fn csv_record(line: &str) -> Option<Vec<String>> {
    let mut rdr = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(line.as_bytes());
    rdr.records().next().and_then(|r| r.ok()).map(|r| r.iter().map(String::from).collect())
}

// ---------------- streaming reader ----------------

/// Sequential reader over a file that never holds more than one row (plus the BufReader window).
pub struct StreamReader {
    #[allow(dead_code)]
    path: PathBuf,
    format: Format,
    pub columns: Vec<String>,
    reader: BufReader<File>,
    started: bool,
    pub rows_materialized: usize,
}

impl StreamReader {
    pub fn open(path: &Path, format: Format, columns: Vec<String>) -> Res<StreamReader> {
        let f = File::open(path).map_err(|e| AppError::bad(format!("cannot open dataset `{}`: {}", path.display(), e)))?;
        Ok(StreamReader { path: path.to_path_buf(), format, columns, reader: BufReader::with_capacity(64 * 1024, f), started: false, rows_materialized: 0 })
    }

    pub fn rewind(&mut self) -> Res<()> {
        self.reader.seek(SeekFrom::Start(0))?;
        self.started = false;
        Ok(())
    }

    /// Positions the reader on the first data row (skips the CSV header / the JSON `[`).
    pub fn prime(&mut self) {
        if self.started {
            return;
        }
        match self.format {
            Format::Csv => {
                let mut l = String::new();
                let _ = self.reader.read_line(&mut l);
            }
            Format::Json => {
                let mut b = [0u8; 1];
                while self.reader.read(&mut b).unwrap_or(0) == 1 {
                    if b[0] == b'[' {
                        break;
                    }
                }
            }
            Format::Jsonl => {}
        }
        self.started = true;
    }

    pub fn tell(&mut self) -> u64 {
        self.reader.stream_position().unwrap_or(0)
    }

    pub fn seek_to(&mut self, off: u64) -> Res<()> {
        self.reader.seek(SeekFrom::Start(off))?;
        self.started = true;
        Ok(())
    }

    fn next_json_element(&mut self) -> Option<String> {
        // Reads the next top-level object / value of a JSON array without loading the array.
        let mut byte = [0u8; 1];
        if !self.started {
            loop {
                if self.reader.read(&mut byte).ok()? == 0 {
                    return None;
                }
                match byte[0] {
                    b'[' => break,
                    b' ' | b'\n' | b'\r' | b'\t' | 0xEF | 0xBB | 0xBF => continue,
                    _ => return None,
                }
            }
            self.started = true;
        }
        let mut buf: Vec<u8> = vec![];
        let (mut depth, mut in_str, mut esc) = (0i32, false, false);
        loop {
            if self.reader.read(&mut byte).ok()? == 0 {
                return None;
            }
            let b = byte[0];
            if depth == 0 && buf.is_empty() {
                if matches!(b, b' ' | b'\n' | b'\r' | b'\t' | b',') {
                    continue;
                }
                if b == b']' {
                    return None;
                }
            }
            buf.push(b);
            if in_str {
                if esc {
                    esc = false;
                } else if b == b'\\' {
                    esc = true;
                } else if b == b'"' {
                    in_str = false;
                }
                continue;
            }
            match b {
                b'"' => in_str = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return String::from_utf8(buf).ok();
                    }
                }
                _ => {}
            }
        }
    }

    /// Next row, or `None` at EOF.
    pub fn next_row(&mut self) -> Option<Row> {
        match self.format {
            Format::Json => {
                let el = self.next_json_element()?;
                self.rows_materialized += 1;
                json_row(&serde_json::from_str::<Value>(&el).ok()?)
            }
            Format::Jsonl | Format::Csv => {
                let mut line = String::new();
                loop {
                    line.clear();
                    let n = self.reader.read_line(&mut line).ok()?;
                    if n == 0 {
                        return None;
                    }
                    let t = line.trim_end_matches(['\r', '\n']);
                    if t.trim().is_empty() {
                        continue;
                    }
                    let t = if !self.started { t.trim_start_matches('\u{feff}') } else { t };
                    if self.format == Format::Csv && !self.started {
                        self.started = true; // header line
                        continue;
                    }
                    self.started = true;
                    self.rows_materialized += 1;
                    return if self.format == Format::Jsonl {
                        serde_json::from_str::<Value>(t).ok().and_then(|v| json_row(&v))
                    } else {
                        let rec = csv_record(t)?;
                        Some(self.columns.iter().cloned().zip(rec.into_iter().chain(std::iter::repeat(String::new()))).collect())
                    };
                }
            }
        }
    }
}

// ---------------- metadata ----------------

#[derive(Clone, Debug, serde::Serialize)]
pub struct DatasetMeta {
    pub id: String,
    pub name: String,
    pub format: String,
    pub storage_mode: String,
    pub file_path: String,
    pub size_bytes: i64,
    pub row_count: i64,
    pub columns: Vec<String>,
    pub sensitive_columns: Vec<String>,
    pub sha256: String,
}

fn detect_format(p: &Path) -> Res<Format> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    Format::parse(&ext).ok_or_else(|| AppError::bad("dataset files must be .csv, .json or .jsonl"))
}

fn hash_file(p: &Path) -> Res<String> {
    use sha2::{Digest, Sha256};
    let mut f = File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Streams the file once to learn columns and row count (constant memory).
fn inspect(p: &Path, format: Format) -> Res<(Vec<String>, usize)> {
    let mut columns: Vec<String> = vec![];
    if format == Format::Csv {
        let f = File::open(p)?;
        let mut first = String::new();
        BufReader::new(f).read_line(&mut first)?;
        let first = first.trim_start_matches('\u{feff}').trim_end_matches(['\r', '\n']);
        columns = csv_record(first).unwrap_or_default().into_iter().map(|c| c.trim().to_string()).collect();
        if columns.is_empty() || columns.iter().all(|c| c.is_empty()) {
            return Err(AppError::bad("the CSV file has no header row"));
        }
    }
    let mut sr = StreamReader::open(p, format, columns.clone())?;
    let mut count = 0usize;
    while let Some(r) = sr.next_row() {
        if columns.is_empty() {
            let mut k: Vec<String> = r.keys().cloned().collect();
            k.sort();
            columns = k;
        }
        count += 1;
    }
    if count == 0 {
        return Err(AppError::bad("the dataset has no data rows (or the file is malformed)"));
    }
    Ok((columns, count))
}

pub fn load_meta(c: &rusqlite::Connection, id: &str) -> Res<DatasetMeta> {
    c.query_row("SELECT id,name,format,storage_mode,file_path,size_bytes,row_count,columns_json,sensitive_columns_json,sha256 FROM test_dataset WHERE id=?1", [id], |r| {
        Ok(DatasetMeta {
            id: r.get(0)?, name: r.get(1)?, format: r.get(2)?, storage_mode: r.get(3)?, file_path: r.get(4)?, size_bytes: r.get(5)?, row_count: r.get(6)?,
            columns: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
            sensitive_columns: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
            sha256: r.get(9)?,
        })
    })
    .map_err(|_| AppError::not_found(format!("dataset `{}` not found", id)))
}

pub fn resolve_path(core: &Core, m: &DatasetMeta) -> PathBuf {
    let p = PathBuf::from(&m.file_path);
    if p.is_absolute() { p } else { core.data_dir.join(p) }
}

pub fn import_file(core: &Core, src: &Path, name: Option<&str>) -> Res<(DatasetMeta, Vec<Row>)> {
    let format = detect_format(src)?;
    let meta_fs = std::fs::metadata(src).map_err(|e| AppError::bad(format!("cannot read `{}`: {}", src.display(), e)))?;
    let size = meta_fs.len();
    let id = new_id("ds");
    let (columns, rows) = inspect(src, format)?;
    let sensitive: Vec<String> = columns.iter().filter(|c| redact::is_sensitive_column(c)).cloned().collect();
    let sha = hash_file(src)?;
    let (mode, stored) = if size <= MANAGED_LIMIT {
        let dir = core.data_dir.join("datasets");
        std::fs::create_dir_all(&dir)?;
        let dest = dir.join(format!("{}.{}", id, format.as_str()));
        std::fs::copy(src, &dest)?;
        ("managed", format!("datasets/{}.{}", id, format.as_str()))
    } else {
        ("stream_ref", src.to_string_lossy().to_string())
    };
    let name = name.map(String::from).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "dataset".into()));
    {
        let db = core.db.lock();
        db.execute(
            "INSERT INTO test_dataset(id,name,format,storage_mode,file_path,size_bytes,row_count,columns_json,sensitive_columns_json,sha256) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            rusqlite::params![id, name, format.as_str(), mode, stored, size as i64, rows as i64, serde_json::to_string(&columns)?, serde_json::to_string(&sensitive)?, sha],
        )?;
    }
    let meta = DatasetMeta { id, name, format: format.as_str().into(), storage_mode: mode.into(), file_path: stored, size_bytes: size as i64, row_count: rows as i64, columns, sensitive_columns: sensitive, sha256: sha };
    let preview = preview_rows(core, &meta, PREVIEW_LIMIT)?;
    Ok((meta, preview))
}

/// First rows with sensitive columns masked (`••••••`). Never returns more than 20 rows.
pub fn preview_rows(core: &Core, m: &DatasetMeta, limit: usize) -> Res<Vec<Row>> {
    let limit = limit.clamp(1, PREVIEW_LIMIT);
    let format = Format::parse(&m.format).ok_or_else(|| AppError::internal("bad format"))?;
    let mut sr = StreamReader::open(&resolve_path(core, m), format, m.columns.clone())?;
    let mut out = vec![];
    while out.len() < limit {
        let Some(mut r) = sr.next_row() else { break };
        for c in &m.sensitive_columns {
            if r.contains_key(c) {
                r.insert(c.clone(), MASK.to_string());
            }
        }
        out.push(r);
    }
    Ok(out)
}

// ---------------- consumption ----------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Strategy {
    SequentialLoop,
    PerVu,
    Random,
    UniqueOnce,
}

impl Strategy {
    pub fn parse(s: &str) -> Strategy {
        match s {
            "per_vu" => Strategy::PerVu,
            "random" => Strategy::Random,
            "unique_once" => Strategy::UniqueOnce,
            _ => Strategy::SequentialLoop,
        }
    }
}

enum Source {
    Memory(Arc<Vec<Row>>),
    Stream { reader: Mutex<StreamReader>, offsets: Vec<u64>, per_vu: HashMap<usize, Row> },
}

/// Thread-safe row dispenser. Rows carry a hidden `__row` index used to map token pools.
pub struct Consumer {
    strategy: Strategy,
    total: usize,
    source: Source,
    counter: AtomicUsize,
    exhausted: AtomicBool,
}

impl Consumer {
    pub fn open(core: &Core, m: &DatasetMeta, strategy: Strategy, max_vu: usize) -> Res<Consumer> {
        let format = Format::parse(&m.format).ok_or_else(|| AppError::internal("bad format"))?;
        let path = resolve_path(core, m);
        let total = m.row_count.max(0) as usize;
        let source = if m.storage_mode == "stream_ref" {
            let mut reader = StreamReader::open(&path, format, m.columns.clone())?;
            let mut offsets = vec![];
            let mut per_vu = HashMap::new();
            if matches!(strategy, Strategy::Random | Strategy::PerVu) {
                // one constant-memory pass: sparse offset index (random) / rows 0..max_vu (per_vu)
                reader.prime();
                let mut i = 0usize;
                loop {
                    if i % INDEX_STEP == 0 && strategy == Strategy::Random {
                        // offset of the row about to be read; for CSV the header is skipped on the first read
                        offsets.push(reader.tell());
                    }
                    let Some(mut r) = reader.next_row() else { break };
                    if strategy == Strategy::PerVu && i < max_vu {
                        r.insert("__row".into(), i.to_string());
                        per_vu.insert(i, r);
                    }
                    i += 1;
                    if strategy == Strategy::PerVu && i >= max_vu.min(total) {
                        break;
                    }
                }
                reader.rewind()?;
            }
            Source::Stream { reader: Mutex::new(reader), offsets, per_vu }
        } else {
            let mut sr = StreamReader::open(&path, format, m.columns.clone())?;
            let mut rows = Vec::with_capacity(total);
            while let Some(mut r) = sr.next_row() {
                r.insert("__row".into(), rows.len().to_string());
                rows.push(r);
            }
            Source::Memory(Arc::new(rows))
        };
        Ok(Consumer { strategy, total, source, counter: AtomicUsize::new(0), exhausted: AtomicBool::new(false) })
    }

    pub fn from_rows(rows: Vec<Row>, strategy: Strategy) -> Consumer {
        let rows: Vec<Row> = rows.into_iter().enumerate().map(|(i, mut r)| { r.insert("__row".into(), i.to_string()); r }).collect();
        Consumer { strategy, total: rows.len(), source: Source::Memory(Arc::new(rows)), counter: AtomicUsize::new(0), exhausted: AtomicBool::new(false) }
    }

    pub fn total(&self) -> usize {
        self.total
    }
    pub fn exhausted(&self) -> bool {
        self.exhausted.load(Ordering::SeqCst)
    }
    pub fn is_streaming(&self) -> bool {
        matches!(self.source, Source::Stream { .. })
    }
    /// Rows resident in memory (0 for streamed datasets apart from the per-VU rows).
    pub fn resident_rows(&self) -> usize {
        match &self.source {
            Source::Memory(r) => r.len(),
            Source::Stream { per_vu, .. } => per_vu.len(),
        }
    }

    pub fn next(&self, vu: u64, rng: &mut Rng) -> Option<Row> {
        if self.total == 0 {
            return None;
        }
        match &self.source {
            Source::Memory(rows) => {
                let idx = match self.strategy {
                    Strategy::SequentialLoop => self.counter.fetch_add(1, Ordering::Relaxed) % self.total,
                    Strategy::PerVu => (vu.saturating_sub(1) as usize) % self.total,
                    Strategy::Random => rng.range(0, self.total as i64 - 1) as usize,
                    Strategy::UniqueOnce => {
                        let i = self.counter.fetch_add(1, Ordering::SeqCst);
                        if i >= self.total {
                            self.exhausted.store(true, Ordering::SeqCst);
                            return None;
                        }
                        i
                    }
                };
                rows.get(idx).cloned()
            }
            Source::Stream { reader, offsets, per_vu } => match self.strategy {
                Strategy::PerVu => per_vu.get(&((vu.saturating_sub(1) as usize) % self.total)).cloned(),
                Strategy::Random => {
                    let r = rng.range(0, self.total as i64 - 1) as usize;
                    let block = (r / INDEX_STEP).min(offsets.len().saturating_sub(1));
                    let mut g = reader.lock();
                    g.seek_to(*offsets.get(block)?).ok()?;
                    let mut row = None;
                    // the first row after a block offset of 0 is the CSV header; `started=true` after seek means we read raw rows
                    for _ in 0..=(r - block * INDEX_STEP) {
                        row = g.next_row();
                    }
                    let mut row = row?;
                    row.insert("__row".into(), r.to_string());
                    Some(row)
                }
                Strategy::SequentialLoop => {
                    let mut g = reader.lock();
                    let i = self.counter.fetch_add(1, Ordering::Relaxed);
                    let mut row = g.next_row();
                    if row.is_none() {
                        g.rewind().ok()?;
                        row = g.next_row();
                    }
                    let mut row = row?;
                    row.insert("__row".into(), (i % self.total).to_string());
                    Some(row)
                }
                Strategy::UniqueOnce => {
                    let mut g = reader.lock();
                    let i = self.counter.fetch_add(1, Ordering::SeqCst);
                    match g.next_row() {
                        Some(mut row) => {
                            row.insert("__row".into(), i.to_string());
                            Some(row)
                        }
                        None => {
                            self.exhausted.store(true, Ordering::SeqCst);
                            None
                        }
                    }
                }
            },
        }
    }
}

// ---------------- templates & generation ----------------

pub fn template(kind: &str) -> Res<(String, String)> {
    match kind {
        "stress_csv" => Ok(("stress-dataset-template.csv".into(), "partyId,accountName,password,token,plannedAt\n1111-2222-0001,13800138001,Passw0rd!01,,2026-12-05T09:30:00Z\n1111-2222-0002,13800138002,Passw0rd!02,,2026-12-05T10:30:00Z\n".into())),
        "anomaly_csv" => Ok(("anomaly-cases-template.csv".into(), super::anomaly::template_csv())),
        "fuzz_txt" => Ok(("fuzz-dictionary-template.txt".into(), "# one payload per line; lines starting with # are ignored\nnot-a-date\n2026-02-30T99:99:99Z\n' OR '1'='1\n".into())),
        other => Err(AppError::bad(format!("unknown template `{}`", other))),
    }
}

/// Local synthetic dataset generator (works offline).
pub fn generate_csv(columns: &[String], count: usize) -> String {
    let count = count.clamp(1, 5000);
    let mut out = columns.join(",");
    out.push('\n');
    for i in 0..count {
        let row: Vec<String> = columns
            .iter()
            .map(|c| {
                let l = c.to_ascii_lowercase();
                let v = if l.contains("phone") || l.contains("account") || l.contains("mobile") { format!("138{:08}", 1000 + i) }
                    else if l.contains("password") { format!("Passw0rd!{:04}", i) }
                    else if l.contains("token") { String::new() }
                    else if l.ends_with("id") { uuid::Uuid::new_v4().to_string() }
                    else if l.contains("date") || l.ends_with("at") || l.contains("time") { format!("2026-12-{:02}T{:02}:30:00Z", 1 + i % 28, 8 + i % 10) }
                    else if l.contains("email") { format!("user{}@example.com", i) }
                    else if l.contains("name") { format!("User {}", i) }
                    else if l.contains("qty") || l.contains("quantity") || l.contains("count") { (1 + i % 9).to_string() }
                    else { format!("{}-{}", c, i) };
                if v.contains(',') || v.contains('"') { format!("\"{}\"", v.replace('"', "\"\"")) } else { v }
            })
            .collect();
        out.push_str(&row.join(","));
        out.push('\n');
    }
    out
}

fn meta_json(m: &DatasetMeta) -> Value {
    json!({"id": m.id, "name": m.name, "format": m.format, "storage_mode": m.storage_mode, "file_path": m.file_path, "size_bytes": m.size_bytes, "row_count": m.row_count,
        "columns": m.columns, "sensitive_columns": m.sensitive_columns, "sha256": m.sha256, "preview_rows_capped_20": true})
}

pub async fn dispatch(core: &Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "dataset.import" => {
            let path = PathBuf::from(req_s(p, "file_path")?);
            let (c2, name) = (core.clone(), s(p, "name").map(String::from));
            let (meta, preview) = tokio::task::spawn_blocking(move || import_file(&c2, &path, name.as_deref())).await.map_err(|e| AppError::internal(e.to_string()))??;
            let mut v = meta_json(&meta);
            v["preview"] = json!(preview);
            Ok(v)
        }
        "dataset.list" => {
            let db = core.db.lock();
            let mut st = db.prepare("SELECT id FROM test_dataset ORDER BY created_at DESC, rowid DESC")?;
            let ids: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            let mut out = vec![];
            for id in ids {
                out.push(meta_json(&load_meta(&db, &id)?));
            }
            Ok(json!({"datasets": out}))
        }
        "dataset.preview" => {
            let meta = { let db = core.db.lock(); load_meta(&db, req_s(p, "dataset_id")?)? };
            let rows = preview_rows(core, &meta, i(p, "limit").unwrap_or(20) as usize)?;
            Ok(json!({"meta": meta_json(&meta), "columns": meta.columns, "rows": rows}))
        }
        "dataset.delete" => {
            let id = req_s(p, "id")?;
            let meta = { let db = core.db.lock(); load_meta(&db, id)? };
            if meta.storage_mode == "managed" {
                let _ = std::fs::remove_file(resolve_path(core, &meta));
            }
            let db = core.db.lock();
            db.execute("DELETE FROM test_dataset WHERE id=?1", [id])?;
            Ok(json!({"deleted": id}))
        }
        "dataset.exportTemplate" => {
            let (filename, content) = template(req_s(p, "kind")?)?;
            Ok(json!({"filename": filename, "content": content}))
        }
        "dataset.generate" | "ai.generateDataset" => {
            let columns: Vec<String> = {
                let c: Vec<String> = arr(p, "columns").iter().filter_map(|v| v.as_str().map(String::from)).collect();
                if c.is_empty() { vec!["partyId".into(), "accountName".into(), "password".into(), "plannedAt".into()] } else { c }
            };
            let count = i(p, "count").unwrap_or(50) as usize;
            let csv = generate_csv(&columns, count);
            let tmp = core.data_dir.join(format!("gen-{}.csv", new_id("t")));
            std::fs::write(&tmp, csv)?;
            let name = s(p, "name").map(String::from).unwrap_or_else(|| format!("synthetic-{}.csv", count));
            let c2 = core.clone();
            let tmp2 = tmp.clone();
            let (meta, preview) = tokio::task::spawn_blocking(move || import_file(&c2, &tmp2, Some(&name))).await.map_err(|e| AppError::internal(e.to_string()))??;
            let _ = std::fs::remove_file(&tmp);
            let mut v = meta_json(&meta);
            v["preview"] = json!(preview);
            v["source"] = json!("local-generator");
            Ok(v)
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Row> {
        (0..n).map(|i| [("id".to_string(), i.to_string())].into_iter().collect()).collect()
    }

    #[test]
    fn four_strategies_behave_as_specified() {
        let mut rng = Rng::seeded(7);
        let seq = Consumer::from_rows(rows(3), Strategy::SequentialLoop);
        let got: Vec<String> = (0..7).map(|_| seq.next(1, &mut rng).unwrap()["id"].clone()).collect();
        assert_eq!(got, ["0", "1", "2", "0", "1", "2", "0"]);
        let per = Consumer::from_rows(rows(3), Strategy::PerVu);
        assert_eq!(per.next(1, &mut rng).unwrap()["id"], "0");
        assert_eq!(per.next(2, &mut rng).unwrap()["id"], "1");
        assert_eq!(per.next(4, &mut rng).unwrap()["id"], "0", "(vu-1) % total");
        assert_eq!(per.next(2, &mut rng).unwrap()["id"], "1", "a VU keeps its identity");
        let rnd = Consumer::from_rows(rows(5), Strategy::Random);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            seen.insert(rnd.next(1, &mut rng).unwrap()["id"].clone());
        }
        assert_eq!(seen.len(), 5);
        let once = Consumer::from_rows(rows(3), Strategy::UniqueOnce);
        let got: Vec<_> = (0..5).map(|_| once.next(1, &mut rng).map(|r| r["id"].clone())).collect();
        assert_eq!(got, [Some("0".into()), Some("1".into()), Some("2".into()), None, None]);
        assert!(once.exhausted());
    }

    #[test]
    fn import_masks_sensitive_columns_and_caps_preview() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(dir.path().join("d"), Arc::new(|_, _| {})).unwrap();
        let src = dir.path().join("users.csv");
        let mut csv = String::from("partyId,accountName,password,token\n");
        for i in 0..60 {
            csv.push_str(&format!("p{},1380013{:04},pw-{},tok-{}\n", i, i, i, i));
        }
        std::fs::write(&src, csv).unwrap();
        let (m, preview) = import_file(&core, &src, Some("users.csv")).unwrap();
        assert_eq!(m.storage_mode, "managed");
        assert_eq!(m.row_count, 60);
        assert_eq!(m.sensitive_columns, vec!["password".to_string(), "token".to_string()]);
        assert_eq!(m.sha256.len(), 64);
        assert_eq!(preview.len(), 20);
        assert!(preview.iter().all(|r| r["password"] == MASK && r["token"] == MASK && r["partyId"].starts_with('p')));
        assert!(dir.path().join("d").join(&m.file_path).exists(), "managed copy lives in the data directory");
        let again = preview_rows(&core, &m, 500).unwrap();
        assert_eq!(again.len(), 20, "preview never exceeds 20 rows");
        // jsonl / json
        let jl = dir.path().join("a.jsonl");
        std::fs::write(&jl, "{\"a\":1,\"secret\":\"x\"}\n{\"a\":2,\"secret\":\"y\"}\n").unwrap();
        let (m2, _) = import_file(&core, &jl, None).unwrap();
        assert_eq!((m2.row_count, m2.columns.clone()), (2, vec!["a".to_string(), "secret".to_string()]));
        let js = dir.path().join("b.json");
        std::fs::write(&js, "[{\"a\":\"x,\\\"y\\\"\"},{\"a\":\"}]\"}]").unwrap();
        let (m3, pv) = import_file(&core, &js, None).unwrap();
        assert_eq!(m3.row_count, 2);
        assert_eq!(pv[1]["a"], "}]");
        assert!(import_file(&core, &dir.path().join("x.txt"), None).is_err());
    }

    #[test]
    fn large_files_are_referenced_and_streamed_with_constant_memory() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(dir.path().join("d"), Arc::new(|_, _| {})).unwrap();
        let src = dir.path().join("big.csv");
        {
            use std::io::Write;
            let mut f = std::io::BufWriter::new(File::create(&src).unwrap());
            writeln!(f, "id,name,token").unwrap();
            for i in 0..140_000 {
                writeln!(f, "{},user-{:08}-padding-padding-padding,tok{}", i, i, i).unwrap();
            }
        }
        assert!(std::fs::metadata(&src).unwrap().len() > MANAGED_LIMIT);
        let (m, preview) = import_file(&core, &src, Some("big.csv")).unwrap();
        assert_eq!(m.storage_mode, "stream_ref");
        assert_eq!(m.file_path, src.to_string_lossy());
        assert!(!dir.path().join("d").join("datasets").exists() || std::fs::read_dir(dir.path().join("d").join("datasets")).unwrap().count() == 0, "no managed copy");
        assert_eq!(m.row_count, 140_000);
        assert_eq!(preview.len(), 20);
        let mut rng = Rng::seeded(3);
        // sequential loop wraps at EOF without loading the file
        let seq = Consumer::open(&core, &m, Strategy::SequentialLoop, 10).unwrap();
        assert!(seq.is_streaming() && seq.resident_rows() == 0);
        for i in 0..5 {
            assert_eq!(seq.next(1, &mut rng).unwrap()["id"], i.to_string());
        }
        // unique_once ends exactly at EOF
        let once = Consumer::open(&core, &m, Strategy::UniqueOnce, 10).unwrap();
        let mut n = 0;
        while once.next(1, &mut rng).is_some() {
            n += 1;
        }
        assert_eq!(n, 140_000);
        assert!(once.exhausted());
        // per_vu keeps only max_vu rows resident
        let per = Consumer::open(&core, &m, Strategy::PerVu, 50).unwrap();
        assert_eq!(per.resident_rows(), 50);
        assert_eq!(per.next(3, &mut rng).unwrap()["id"], "2");
        // random seeks through the sparse index
        let rnd = Consumer::open(&core, &m, Strategy::Random, 10).unwrap();
        assert_eq!(rnd.resident_rows(), 0);
        for _ in 0..40 {
            let r = rnd.next(1, &mut rng).unwrap();
            assert_eq!(r["id"], r["__row"], "row {} fetched through the offset index", r["__row"]);
        }
        // a wrap-around of the sequential loop
        let tiny = dir.path().join("tiny.jsonl");
        std::fs::write(&tiny, "{\"n\":\"a\"}\n{\"n\":\"b\"}\n").unwrap();
        let mut sr = StreamReader::open(&tiny, Format::Jsonl, vec!["n".into()]).unwrap();
        assert_eq!(sr.next_row().unwrap()["n"], "a");
        sr.next_row();
        assert!(sr.next_row().is_none());
        sr.rewind().unwrap();
        assert_eq!(sr.next_row().unwrap()["n"], "a");
        assert_eq!(sr.rows_materialized, 3);
    }
}
