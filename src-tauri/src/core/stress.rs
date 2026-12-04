//! Data-driven stress engine: Tokio VU pool, three load models, HDR histograms, 1-second
//! circuit breaker, in-memory token pool (zeroized) and persisted batches.
use super::dataset::{self, Consumer, Strategy};
use super::http::{self, Prepared};
use super::jsonpath;
use super::model::*;
use super::requests;
use super::template::Ctx;
use super::util::*;
use super::Core;
use hdrhistogram::Histogram;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

const SAMPLE_CAP: usize = 200_000;

// ---------------- config ----------------

#[derive(Clone, Debug)]
pub struct StressConfig {
    pub vu: u32,
    pub duration_s: Option<u64>,
    pub total_requests: Option<u64>,
    pub qps_limit: Option<f64>,
    pub model: String,
    pub ramp_s: Option<u64>,
    pub timeout_ms: u64,
    pub breaker_pct: Option<f64>,
}

impl StressConfig {
    pub fn parse(v: &Value) -> Res<StressConfig> {
        let vu = i(v, "vu").unwrap_or(10);
        if !(1..=5000).contains(&vu) {
            return Err(AppError::bad("vu must be between 1 and 5000"));
        }
        let duration_s = i(v, "duration_s").filter(|d| *d > 0).map(|d| d as u64);
        let total_requests = i(v, "total_requests").filter(|d| *d > 0).map(|d| d as u64);
        if duration_s.is_none() && total_requests.is_none() {
            return Err(AppError::bad("set a duration (seconds) or a total request count"));
        }
        let model = s_or(v, "model", "constant").to_string();
        if !["constant", "ramp", "spike"].contains(&model.as_str()) {
            return Err(AppError::bad("model must be constant, ramp or spike"));
        }
        Ok(StressConfig {
            vu: vu as u32,
            duration_s: duration_s.map(|d| d.min(3600)),
            total_requests,
            qps_limit: v.get("qps_limit").and_then(|x| x.as_f64()).filter(|q| *q > 0.0),
            model,
            ramp_s: i(v, "ramp_s").filter(|r| *r > 0).map(|r| r as u64),
            timeout_ms: i(v, "timeout_ms").unwrap_or(10_000).clamp(100, 120_000) as u64,
            breaker_pct: v.get("breaker_pct").and_then(|x| x.as_f64()).filter(|p| *p > 0.0 && *p <= 100.0),
        })
    }
}

/// How many VUs are allowed to run at second `t` (constant / ramp-up / spike).
pub fn active_vus(model: &str, vu: u32, t: f64, duration: Option<f64>, ramp_s: Option<f64>) -> u32 {
    let d = match duration {
        Some(d) if d > 0.0 => d,
        _ => return vu,
    };
    match model {
        "ramp" => {
            let r = ramp_s.unwrap_or(d / 2.0).max(1.0);
            (((vu as f64) * (t / r).min(1.0)).ceil() as u32).clamp(1, vu)
        }
        "spike" => {
            let base = ((vu as f64) * 0.2).ceil().max(1.0) as u32;
            if t >= 0.4 * d && t < 0.6 * d { vu } else { base.min(vu) }
        }
        _ => vu,
    }
}

// ---------------- circuit breaker ----------------

pub struct Breaker {
    threshold_pct: f64,
    min_samples: u64,
    need: u32,
    hits: u32,
}

impl Breaker {
    pub fn new(threshold_pct: f64) -> Breaker {
        Breaker { threshold_pct, min_samples: 20, need: 2, hits: 0 }
    }
    /// Feed one closed 1-second window. Returns true when the breaker trips
    /// (>= 20 samples and the error rate stayed at or above the threshold for consecutive windows).
    pub fn observe(&mut self, total: u64, errors: u64) -> bool {
        if total >= self.min_samples && (errors as f64 * 100.0 / total as f64) >= self.threshold_pct {
            self.hits += 1;
        } else {
            self.hits = 0;
        }
        self.hits >= self.need
    }
}

// ---------------- token pool ----------------

pub struct Pool {
    tokens: Mutex<Vec<Option<Zeroizing<String>>>>,
    pub ready: usize,
    pub failed: usize,
}

impl Pool {
    pub fn len(&self) -> usize {
        self.tokens.lock().len()
    }
    pub fn get(&self, idx: usize) -> Option<String> {
        let g = self.tokens.lock();
        if g.is_empty() {
            return None;
        }
        g[idx % g.len()].as_ref().map(|z| z.to_string())
    }
    /// Zeroizes every token and drops the storage.
    pub fn wipe(&self) {
        let mut g = self.tokens.lock();
        for t in g.iter_mut().flatten() {
            t.zeroize();
        }
        g.clear();
        g.shrink_to_fit();
    }
}

#[derive(Default)]
pub struct StressManager {
    runs: Mutex<HashMap<String, RunHandle>>,
    pools: Mutex<HashMap<String, Arc<Pool>>>,
    finished: Mutex<HashMap<String, Value>>,
}

struct RunHandle {
    cancel: CancellationToken,
    done: tokio::sync::watch::Receiver<Option<Value>>,
    user_stop: Arc<AtomicBool>,
}

impl StressManager {
    pub fn pool_count(&self) -> usize {
        self.pools.lock().len()
    }
    pub fn running(&self) -> Vec<String> {
        self.runs.lock().keys().cloned().collect()
    }
    pub async fn stop_all(&self) {
        let handles: Vec<(String, CancellationToken, tokio::sync::watch::Receiver<Option<Value>>)> = self.runs.lock().iter().map(|(k, v)| (k.clone(), v.cancel.clone(), v.done.clone())).collect();
        for (_, c, mut d) in handles {
            c.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(5), d.wait_for(|v| v.is_some())).await;
        }
        let pools: Vec<Arc<Pool>> = self.pools.lock().drain().map(|(_, p)| p).collect();
        for p in pools {
            p.wipe();
        }
    }
}

pub async fn warm_pool(core: &Arc<Core>, login_id: &str, consumer: &Consumer, extract_path: &str, env_id: Option<&str>, max_conc: usize, limit: usize) -> Res<Pool> {
    let def = { let db = core.db.lock(); requests::load_request(&db, login_id)? };
    let prepared = Arc::new(Prepared::new(core, def, env_id));
    let n = consumer.total().min(limit).max(1);
    let client = http::build_client(&core.net_settings(), Some(10_000))?;
    let sem = Arc::new(tokio::sync::Semaphore::new(max_conc.clamp(1, 50)));
    let mut rng = Rng::from_entropy();
    let mut set = tokio::task::JoinSet::new();
    let mut slots: Vec<Option<Zeroizing<String>>> = (0..n).map(|_| None).collect();
    for k in 0..n {
        let row = consumer.next(1, &mut rng);
        let permit = sem.clone().acquire_owned().await.map_err(|e| AppError::internal(e.to_string()))?;
        let (pr, cl, path) = (prepared.clone(), client.clone(), extract_path.to_string());
        set.spawn(async move {
            let _p = permit;
            let rowmap = row;
            let ctx = Ctx { data: rowmap.as_ref(), vu: 1, iter: k as u64, ..Default::default() };
            let rendered = match pr.render(&ctx) {
                Ok(r) => r,
                Err(_) => return (k, None),
            };
            let ex = http::execute(&cl, &rendered).await;
            let tok = serde_json::from_str::<Value>(&ex.body).ok().and_then(|j| jsonpath::first(&j, &path).and_then(|v| v.as_str().map(String::from)));
            (k, if ex.status >= 200 && ex.status < 300 { tok } else { None })
        });
    }
    let (mut ready, mut failed) = (0, 0);
    while let Some(r) = set.join_next().await {
        if let Ok((k, tok)) = r {
            match tok {
                Some(t) => { slots[k] = Some(Zeroizing::new(t)); ready += 1; }
                None => failed += 1,
            }
        }
    }
    Ok(Pool { tokens: Mutex::new(slots), ready, failed })
}

// ---------------- run ----------------

struct Sample {
    ts_ms: i64,
    target: usize,
    status: u16,
    dur_ms: f64,
    cat: &'static str,
    size: usize,
    err: String,
    body: String,
}

struct Target {
    prepared: Prepared,
    weight: f64,
    name: String,
    display_url: String,
    method: String,
    request_id: String,
}

struct RunCtx {
    cfg: StressConfig,
    targets: Vec<Target>,
    total_weight: f64,
    client: reqwest::Client,
    consumer: Option<Consumer>,
    pool: Option<Arc<Pool>>,
    start: Instant,
    cancel: CancellationToken,
    issued: AtomicU64,
    seq: AtomicU64,
    next_slot: tokio::sync::Mutex<tokio::time::Instant>,
    exhausted: AtomicBool,
    tx: tokio::sync::mpsc::UnboundedSender<Sample>,
}

async fn vu_task(vu: u32, c: Arc<RunCtx>) {
    let mut rng = Rng::seeded(((vu as u64) << 32) ^ (now_ms() as u64) ^ 0xA5A5);
    let mut iter = 0u64;
    let dur = c.cfg.duration_s.map(|d| d as f64);
    loop {
        if c.cancel.is_cancelled() {
            break;
        }
        let t = c.start.elapsed().as_secs_f64();
        if let Some(d) = dur {
            if t >= d {
                break;
            }
        }
        if vu > active_vus(&c.cfg.model, c.cfg.vu, t, dur, c.cfg.ramp_s.map(|r| r as f64)) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        }
        if let Some(total) = c.cfg.total_requests {
            if c.issued.fetch_add(1, Ordering::SeqCst) >= total {
                break;
            }
        }
        if let Some(q) = c.cfg.qps_limit {
            let wait_until = {
                let mut g = c.next_slot.lock().await;
                let now = tokio::time::Instant::now();
                let slot = (*g).max(now);
                *g = slot + Duration::from_secs_f64(1.0 / q);
                slot
            };
            tokio::select! { _ = tokio::time::sleep_until(wait_until) => {}, _ = c.cancel.cancelled() => break }
        }
        let row = match &c.consumer {
            Some(cons) => match cons.next(vu as u64, &mut rng) {
                Some(r) => Some(r),
                None => {
                    c.exhausted.store(true, Ordering::SeqCst);
                    break;
                }
            },
            None => None,
        };
        // pick target by weight
        let mut idx = 0;
        if c.targets.len() > 1 {
            let mut x = rng.f64() * c.total_weight;
            for (k, tg) in c.targets.iter().enumerate() {
                if x < tg.weight {
                    idx = k;
                    break;
                }
                x -= tg.weight;
                idx = k;
            }
        }
        let tg = &c.targets[idx];
        let token = match (&c.pool, &row) {
            (Some(p), Some(r)) => p.get(r.get("__row").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0)),
            (Some(p), None) => p.get(vu as usize - 1),
            _ => None,
        };
        let ctx = Ctx { data: row.as_ref(), auth_token: token.as_deref(), vu: vu as u64, iter, seq: Some(&c.seq), ..Default::default() };
        iter += 1;
        let rendered = match tg.prepared.render(&ctx) {
            Ok(r) => r,
            Err(e) => {
                let _ = c.tx.send(Sample { ts_ms: now_ms(), target: idx, status: 0, dur_ms: 0.0, cat: "timeout", size: 0, err: e.message, body: String::new() });
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            }
        };
        let ex = tokio::select! { r = http::execute(&c.client, &rendered) => r, _ = c.cancel.cancelled() => break };
        let cat = http::categorize(ex.status, &ex.error_kind, false);
        let body = if cat != "ok" { truncate_chars(&ex.body, 512) } else { String::new() };
        let _ = c.tx.send(Sample { ts_ms: now_ms(), target: idx, status: ex.status, dur_ms: ex.dur_ms, cat, size: ex.size, err: ex.error, body });
    }
}

fn hist() -> Histogram<u64> {
    Histogram::<u64>::new_with_bounds(1, 120_000_000, 3).expect("histogram bounds")
}

fn q_ms(h: &Histogram<u64>, q: f64) -> Option<f64> {
    if h.is_empty() { None } else { Some(h.value_at_quantile(q) as f64 / 1000.0) }
}

fn is_err(cat: &str) -> bool {
    cat != "ok"
}

fn insight(p95: Option<f64>, err_rate: f64, tripped: bool) -> Value {
    let kind = if tripped { "breaker" } else if err_rate >= 0.2 { "errors" } else if p95.map(|p| p >= 500.0).unwrap_or(false) { "latency" } else if err_rate >= 0.05 { "errors_mild" } else { "healthy" };
    json!({"kind": kind, "p95_ms": p95.map(|p| p.round()), "error_rate": err_rate})
}

struct Agg {
    batch_id: String,
    start_ms: i64,
    cfg: StressConfig,
    names: Vec<String>,
    hist_all: Histogram<u64>,
    hist_t: Vec<Histogram<u64>>,
    cnt_t: Vec<(u64, u64)>,
    secs: Vec<(u64, u64, u64, Vec<f32>)>, // count, errors(non-ok), breaker errors, latencies
    cats: HashMap<&'static str, u64>,
    codes: HashMap<u16, u64>,
    window: VecDeque<i64>,
    total: u64,
    errors: u64,
    samples: Vec<Sample>,
    truncated: bool,
    breaker: Option<Breaker>,
    evaluated: usize,
    tripped_at: Option<(usize, f64)>,
}

impl Agg {
    fn add(&mut self, s: Sample, cancel: &CancellationToken) {
        let sec = (((s.ts_ms - self.start_ms).max(0)) / 1000) as usize;
        while self.secs.len() <= sec {
            self.secs.push((0, 0, 0, vec![]));
        }
        let err = is_err(s.cat);
        let b_err = matches!(s.cat, "server_error" | "timeout");
        let e = &mut self.secs[sec];
        e.0 += 1;
        if err { e.1 += 1; }
        if b_err { e.2 += 1; }
        self.total += 1;
        if err { self.errors += 1; }
        *self.cats.entry(s.cat).or_insert(0) += 1;
        *self.codes.entry(s.status).or_insert(0) += 1;
        self.cnt_t[s.target].0 += 1;
        if err { self.cnt_t[s.target].1 += 1; }
        if s.status > 0 {
            let us = ((s.dur_ms * 1000.0).round() as u64).clamp(1, 120_000_000);
            let _ = self.hist_all.record(us);
            let _ = self.hist_t[s.target].record(us);
            self.secs[sec].3.push(s.dur_ms as f32);
        }
        self.window.push_back(s.ts_ms);
        if self.samples.len() < SAMPLE_CAP || err {
            self.samples.push(s);
        } else {
            self.truncated = true;
        }
        self.eval_breaker(sec, cancel);
    }

    /// Evaluates every second that is already closed (index < `now_sec`).
    fn eval_breaker(&mut self, now_sec: usize, cancel: &CancellationToken) {
        let Some(br) = self.breaker.as_mut() else { return };
        while self.evaluated < now_sec && self.evaluated < self.secs.len() {
            let (tot, _, be, _) = &self.secs[self.evaluated];
            let rate = if *tot > 0 { *be as f64 * 100.0 / *tot as f64 } else { 0.0 };
            if br.observe(*tot, *be) && self.tripped_at.is_none() {
                self.tripped_at = Some((self.evaluated, rate));
                cancel.cancel();
            }
            self.evaluated += 1;
        }
    }

    fn snapshot(&mut self, elapsed_ms: i64) -> Value {
        let now = self.start_ms + elapsed_ms;
        while self.window.front().map(|t| *t < now - 1000).unwrap_or(false) {
            self.window.pop_front();
        }
        let sec_idx = (elapsed_ms / 1000) as usize;
        let rate = if self.total > 0 { self.errors as f64 / self.total as f64 } else { 0.0 };
        let (p50, p95, p99) = (q_ms(&self.hist_all, 0.5), q_ms(&self.hist_all, 0.95), q_ms(&self.hist_all, 0.99));
        let cur = self.secs.get(sec_idx.saturating_sub(1)).map(|s| (s.0, s.1)).unwrap_or((0, 0));
        json!({
            "batch_id": self.batch_id, "elapsed_s": elapsed_ms as f64 / 1000.0, "qps": self.window.len(), "p50": p50, "p95": p95, "p99": p99,
            "error_rate": rate, "completed": self.total, "errors": self.errors, "vu": self.cfg.vu,
            "categories": self.cats.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
            "point": {"t": sec_idx, "qps": cur.0, "err_rate": if cur.0 > 0 { cur.1 as f64 / cur.0 as f64 } else { 0.0 }},
            "insight": insight(p95, rate, self.tripped_at.is_some()),
        })
    }
}

fn pct_series(lat: &[f32], q: f64) -> Option<f64> {
    if lat.is_empty() { return None; }
    let mut v = lat.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(v[((v.len() as f64 - 1.0) * q).round() as usize] as f64)
}

async fn aggregate(core: Arc<Core>, mut a: Agg, mut rx: tokio::sync::mpsc::UnboundedReceiver<Sample>, cancel: CancellationToken, started: Instant) -> Value {
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                Some(s) => a.add(s, &cancel),
                None => break,
            },
            _ = tick.tick() => {
                let el = started.elapsed().as_millis() as i64;
                a.eval_breaker((el / 1000) as usize, &cancel);
                let snap = a.snapshot(el);
                (core.emit)("stress:tick", snap);
            }
        }
    }
    // close the last second for the breaker as well
    let last = a.secs.len();
    a.eval_breaker(last, &cancel);
    finish(core, a, started.elapsed()).await
}

async fn finish(core: Arc<Core>, a: Agg, wall: Duration) -> Value {
    let dur_s = wall.as_secs_f64().max(0.001);
    let ok = a.total - a.errors;
    let rate = if a.total > 0 { a.errors as f64 / a.total as f64 } else { 0.0 };
    let series: Vec<Value> = a.secs.iter().enumerate().map(|(t, (c, e, _, lat))| json!({"t": t, "qps": c, "errors": e, "err_rate": if *c > 0 { *e as f64 / *c as f64 } else { 0.0 }, "p50": pct_series(lat, 0.5), "p95": pct_series(lat, 0.95)})).collect();
    let peak = a.secs.iter().map(|s| s.0).max().unwrap_or(0);
    let mut buckets = [0u64; 4];
    for s in &a.samples {
        if s.status == 0 { continue; }
        let b = if s.dur_ms < 50.0 { 0 } else if s.dur_ms < 200.0 { 1 } else if s.dur_ms < 1000.0 { 2 } else { 3 };
        buckets[b] += 1;
    }
    let targets: Vec<Value> = a.names.iter().enumerate().map(|(k, n)| json!({"name": n, "count": a.cnt_t[k].0, "errors": a.cnt_t[k].1, "error_rate": if a.cnt_t[k].0 > 0 { a.cnt_t[k].1 as f64 / a.cnt_t[k].0 as f64 } else { 0.0 }, "p50": q_ms(&a.hist_t[k], 0.5), "p95": q_ms(&a.hist_t[k], 0.95), "p99": q_ms(&a.hist_t[k], 0.99)})).collect();
    let cats: serde_json::Map<String, Value> = a.cats.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    let codes: serde_json::Map<String, Value> = a.codes.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    let tripped = a.tripped_at;
    let summary = json!({
        "batch_id": a.batch_id, "total": a.total, "ok": ok, "errors": a.errors, "error_rate": rate, "dur_s": (dur_s * 100.0).round() / 100.0,
        "qps_avg": (a.total as f64 / dur_s * 10.0).round() / 10.0, "qps_peak": peak,
        "p50": q_ms(&a.hist_all, 0.5), "p90": q_ms(&a.hist_all, 0.9), "p95": q_ms(&a.hist_all, 0.95), "p99": q_ms(&a.hist_all, 0.99), "max": if a.hist_all.is_empty() { None } else { Some(a.hist_all.max() as f64 / 1000.0) },
        "vu": a.cfg.vu, "model": a.cfg.model, "circuit_broken": tripped.is_some(), "circuit_at_s": tripped.map(|t| t.0), "circuit_rate": tripped.map(|t| t.1),
        "targets": targets, "categories": cats, "status_codes": codes, "samples_truncated": a.truncated,
        "insight": insight(q_ms(&a.hist_all, 0.95), rate, tripped.is_some()),
    });
    let histogram = json!({"<50ms": buckets[0], "50-200ms": buckets[1], "200ms-1s": buckets[2], ">1s": buckets[3]});
    let (c2, batch, summary2, series2, hist2) = (core.clone(), a.batch_id.clone(), summary.clone(), series.clone(), histogram.clone());
    let cats2 = Value::Object(cats);
    let samples = a.samples;
    let meta = core.stress_targets.lock().remove(&batch).unwrap_or_default();
    let circuit = tripped;
    let start_ms = a.start_ms;
    let _ = tokio::task::spawn_blocking(move || {
        let mut db = c2.db.lock();
        let Ok(tx) = db.transaction() else { return };
        let _ = tx.execute(
            "UPDATE test_run_batch SET summary_json=?1, timeseries_json=?2, histogram_json=?3, status_breakdown_json=?4, circuit_broken=?5 WHERE id=?6",
            rusqlite::params![summary2.to_string(), json!(series2).to_string(), hist2.to_string(), cats2.to_string(), circuit.is_some() as i64, batch],
        );
        if let Ok(mut st) = tx.prepare(
            "INSERT INTO request_history(id,request_id,request_name,method,url,host,path,status,resp_body,dur_ms,resp_size,error,run_kind,batch_id,error_category,note,ts_ms,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,'stress',?13,?14,?15,?16,?17)",
        ) {
            for s in &samples {
                let m = meta.get(s.target);
                let (rid, name, method, url) = m.cloned().unwrap_or_default();
                let (host, path) = http::parse_host_path(&url);
                let _ = st.execute(rusqlite::params![new_id("his"), if rid.is_empty() { None } else { Some(rid) }, name, method, url, host, path, s.status as i64, s.body, s.dur_ms, s.size as i64, s.err, batch, s.cat, "", s.ts_ms, iso_from_ms(s.ts_ms)]);
            }
            if let Some((sec, rate)) = circuit {
                let _ = st.execute(rusqlite::params![new_id("his"), Option::<String>::None, "压测熔断 / circuit breaker", "EVENT", "", "", "", 0, "", 0.0, 0, "", batch, "none", format!("circuit breaker tripped at second {} (5xx+timeout rate {:.1}%)", sec, rate), start_ms + (sec as i64) * 1000, iso_from_ms(start_ms + (sec as i64) * 1000)]);
            }
        }
        let _ = tx.commit();
    })
    .await;
    summary
}

// ---------------- actions ----------------

fn normalize_weights(ids: &[String], w: &Value) -> Res<Vec<f64>> {
    let raw: Vec<f64> = ids.iter().map(|id| w.get(id).and_then(|x| x.as_f64()).unwrap_or(1.0)).collect();
    if raw.iter().any(|x| *x < 0.0 || !x.is_finite()) {
        return Err(AppError::bad("weights must be non-negative numbers"));
    }
    let sum: f64 = raw.iter().sum();
    if sum <= 0.0 {
        return Err(AppError::bad("at least one weight must be greater than 0"));
    }
    Ok(raw.iter().map(|x| x / sum).collect())
}

pub async fn start(core: &Arc<Core>, p: &Value) -> Res<Value> {
    let cfg = StressConfig::parse(p.get("config").ok_or_else(|| AppError::bad("missing `config`"))?)?;
    let kind = s_or(p, "target_kind", "request");
    let target_id = req_s(p, "target_id")?.to_string();
    let env_id = s(p, "env_id").filter(|x| !x.is_empty()).map(String::from);
    let param = p.get("param_config").cloned().unwrap_or(json!({}));
    // ---- targets
    let ids: Vec<String> = if kind == "folder" {
        let wanted: Vec<String> = arr(p, "request_ids").iter().filter_map(|v| v.as_str().map(String::from)).collect();
        if wanted.is_empty() {
            let db = core.db.lock();
            let mut st = db.prepare("SELECT id FROM request_item WHERE folder_id=?1 ORDER BY sort")?;
            let v: Vec<String> = st.query_map([&target_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        } else {
            wanted
        }
    } else {
        vec![target_id.clone()]
    };
    if ids.is_empty() {
        return Err(AppError::bad("the target has no requests"));
    }
    let weights = normalize_weights(&ids, p.get("weights").unwrap_or(&Value::Null))?;
    let mut targets = vec![];
    for (id, w) in ids.iter().zip(weights.iter()) {
        let def = if let (Some(r), "request") = (p.get("request").filter(|v| !v.is_null()), kind) {
            serde_json::from_value::<RequestDef>(r.clone())?
        } else {
            let db = core.db.lock();
            requests::load_request(&db, id)?
        };
        let prepared = Prepared::new(core, def, env_id.as_deref());
        let rendered = prepared.render(&Ctx::default())?;
        if !rendered.url.starts_with("http://") && !rendered.url.starts_with("https://") {
            return Err(AppError::bad(format!("`{}` has no absolute URL (`{}`); pick an environment with baseUrl", prepared.def.name, rendered.url)));
        }
        let display_url = super::redact::redact_url(&rendered.url, &rendered.secrets);
        targets.push(Target { name: prepared.def.name.clone(), method: prepared.def.method.clone(), request_id: prepared.def.id.clone(), prepared, weight: *w, display_url });
    }
    // ---- safety guard (FR-38)
    let (vu_threshold, default_breaker, confirm_external) = core.stress_guard();
    let external: Vec<String> = targets.iter().filter_map(|t| { let (h, _) = http::parse_host_path(&t.display_url); if http::is_local_host(&h) { None } else { Some(h) } }).collect();
    let mut reasons = vec![];
    if !external.is_empty() && confirm_external {
        reasons.push(format!("external target host(s): {}", external.join(", ")));
    }
    if cfg.vu as i64 > vu_threshold {
        reasons.push(format!("{} VUs exceeds the confirmation threshold of {}", cfg.vu, vu_threshold));
    }
    if !reasons.is_empty() && b(p, "confirmed_external") != Some(true) {
        return Err(AppError::confirm(format!("stress start needs `confirmed_external: true`: {}", reasons.join("; "))));
    }
    // ---- dataset / consumer
    let strategy = Strategy::parse(s_or(&param, "consumption_mode", "sequential_loop"));
    let mut consumer: Option<Consumer> = None;
    let mut dataset_meta: Option<dataset::DatasetMeta> = None;
    if let Some(ds) = s(&param, "dataset_id").filter(|x| !x.is_empty()) {
        let meta = { let db = core.db.lock(); dataset::load_meta(&db, ds)? };
        let (c2, m2, mv) = (core.clone(), meta.clone(), cfg.vu as usize);
        consumer = Some(tokio::task::spawn_blocking(move || Consumer::open(&c2, &m2, strategy, mv)).await.map_err(|e| AppError::internal(e.to_string()))??);
        dataset_meta = Some(meta);
    }
    // ---- token pool (memory only)
    let hook = param.get("pre_auth_hook").cloned().unwrap_or(json!({}));
    let mut pool: Option<Arc<Pool>> = None;
    if let Some(pid) = s(&param, "pool_id").filter(|x| !x.is_empty()) {
        pool = core.stress.pools.lock().get(pid).cloned();
        if pool.is_none() {
            return Err(AppError::not_found("token pool not found (it may have been wiped)"));
        }
    } else if b(&hook, "enabled") == Some(true) {
        let login = req_s(&hook, "login_request_id")?;
        let path = s_or(&hook, "extract_jsonpath", "$.data.accessToken");
        let m = dataset_meta.clone().ok_or_else(|| AppError::bad("the token pool needs a dataset with account rows"))?;
        let warm_consumer = Consumer::open(core, &m, Strategy::SequentialLoop, 1)?;
        let pl = warm_pool(core, login, &warm_consumer, path, env_id.as_deref(), i(&hook, "max_warmup_concurrency").unwrap_or(10) as usize, 500).await?;
        if pl.ready == 0 {
            pl.wipe();
            return Err(AppError::bad(format!("token pool warm-up failed for all {} account rows; check the login request and extract path", pl.failed)));
        }
        pool = Some(Arc::new(pl));
    }
    // ---- batch row
    let batch_id = new_id("batch");
    let config_json = json!({"config": {"vu": cfg.vu, "duration_s": cfg.duration_s, "total_requests": cfg.total_requests, "qps_limit": cfg.qps_limit, "model": cfg.model, "timeout_ms": cfg.timeout_ms},
        "targets": targets.iter().map(|t| json!({"name": t.name, "weight": t.weight})).collect::<Vec<_>>(),
        "dataset": dataset_meta.as_ref().map(|m| json!({"id": m.id, "name": m.name, "rows": m.row_count, "mode": m.storage_mode})), "consumption_mode": s_or(&param, "consumption_mode", "sequential_loop"),
        "token_pool": pool.is_some()});
    {
        let db = core.db.lock();
        db.execute(
            "INSERT INTO test_run_batch(id,target_kind,target_id,run_kind,config_json) VALUES(?1,?2,?3,'stress',?4)",
            rusqlite::params![batch_id, if kind == "folder" { "folder" } else { "request" }, target_id, config_json.to_string()],
        )?;
    }
    core.stress_targets.lock().insert(batch_id.clone(), targets.iter().map(|t| (t.request_id.clone(), t.name.clone(), t.method.clone(), t.display_url.clone())).collect());
    let breaker_pct = cfg.breaker_pct.unwrap_or(default_breaker);
    let client = http::build_client(&core.net_settings(), Some(cfg.timeout_ms))?;
    let cancel = CancellationToken::new();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Sample>();
    let start_ms = now_ms();
    let started = Instant::now();
    let total_weight: f64 = targets.iter().map(|t| t.weight).sum();
    let names: Vec<String> = targets.iter().map(|t| t.name.clone()).collect();
    let n_t = targets.len();
    let ctx = Arc::new(RunCtx {
        cfg: cfg.clone(), total_weight, targets, client, consumer, pool: pool.clone(), start: started, cancel: cancel.clone(),
        issued: AtomicU64::new(0), seq: AtomicU64::new(0), next_slot: tokio::sync::Mutex::new(tokio::time::Instant::now()), exhausted: AtomicBool::new(false), tx,
    });
    let agg = Agg {
        batch_id: batch_id.clone(), start_ms, cfg: cfg.clone(), names, hist_all: hist(), hist_t: (0..n_t).map(|_| hist()).collect(), cnt_t: vec![(0, 0); n_t],
        secs: vec![], cats: HashMap::new(), codes: HashMap::new(), window: VecDeque::new(), total: 0, errors: 0, samples: vec![], truncated: false,
        breaker: Some(Breaker::new(breaker_pct)), evaluated: 0, tripped_at: None,
    };
    let (done_tx, done_rx) = tokio::sync::watch::channel::<Option<Value>>(None);
    let user_stop = Arc::new(AtomicBool::new(false));
    core.stress.runs.lock().insert(batch_id.clone(), RunHandle { cancel: cancel.clone(), done: done_rx, user_stop: user_stop.clone() });
    let pool_id = if let Some(pl) = &pool { let id = new_id("pool"); core.stress.pools.lock().insert(id.clone(), pl.clone()); Some(id) } else { None };
    let (c3, bid, pool_id2) = (core.clone(), batch_id.clone(), pool_id.clone());
    tokio::spawn(async move {
        let agg_task = tokio::spawn(aggregate(c3.clone(), agg, rx, cancel.clone(), started));
        let mut vus = tokio::task::JoinSet::new();
        for v in 1..=ctx.cfg.vu {
            vus.spawn(vu_task(v, ctx.clone()));
        }
        while vus.join_next().await.is_some() {}
        let exhausted = ctx.exhausted.load(Ordering::SeqCst);
        drop(ctx); // closes the sample channel
        let mut summary = agg_task.await.unwrap_or(json!({}));
        summary["stopped"] = json!(user_stop.load(Ordering::SeqCst));
        summary["exhausted"] = json!(exhausted);
        // the token pool never outlives the run
        if let Some(pid) = pool_id2 {
            if let Some(pl) = c3.stress.pools.lock().remove(&pid) {
                pl.wipe();
            }
        }
        if let Some(pl) = pool {
            pl.wipe();
        }
        {
            let db = c3.db.lock();
            let _ = db.execute("UPDATE test_run_batch SET summary_json=?1 WHERE id=?2", rusqlite::params![summary.to_string(), bid]);
        }
        c3.stress.finished.lock().insert(bid.clone(), summary.clone());
        c3.stress.runs.lock().remove(&bid);
        (c3.emit)("stress:done", json!({"batch_id": bid, "summary": summary}));
        let _ = done_tx.send(Some(summary));
    });
    Ok(json!({"batch_id": batch_id, "weights": ids.iter().zip(weights.iter()).map(|(i, w)| json!({"request_id": i, "weight": w})).collect::<Vec<_>>(), "breaker_pct": breaker_pct, "token_pool": pool_id.is_some() || b(&hook, "enabled") == Some(true), "dataset": dataset_meta.map(|m| m.name)}))
}

pub async fn dispatch(core: &Arc<Core>, action: &str, p: &Value) -> Res<Value> {
    match action {
        "stress.start" => start(core, p).await,
        "stress.stop" => {
            let id = req_s(p, "batch_id")?;
            let handle = core.stress.runs.lock().get(id).map(|h| (h.cancel.clone(), h.done.clone(), h.user_stop.clone()));
            match handle {
                Some((cancel, mut done, flag)) => {
                    flag.store(true, Ordering::SeqCst);
                    cancel.cancel();
                    let r = tokio::time::timeout(Duration::from_secs(10), done.wait_for(|v| v.is_some())).await;
                    let summary = r.ok().and_then(|x| x.ok()).and_then(|v| v.clone()).unwrap_or(json!({}));
                    Ok(json!({"stopped": true, "summary": summary}))
                }
                None => {
                    let summary = core.stress.finished.lock().get(id).cloned().unwrap_or(json!({}));
                    Ok(json!({"stopped": false, "already_finished": true, "summary": summary}))
                }
            }
        }
        "stress.prepareTokenPool" => {
            let ds = req_s(p, "dataset_id")?;
            let meta = { let db = core.db.lock(); dataset::load_meta(&db, ds)? };
            let (c2, m2) = (core.clone(), meta.clone());
            let cons = tokio::task::spawn_blocking(move || Consumer::open(&c2, &m2, Strategy::SequentialLoop, 1)).await.map_err(|e| AppError::internal(e.to_string()))??;
            let pl = warm_pool(core, req_s(p, "login_request_id")?, &cons, s_or(p, "extract_jsonpath", "$.data.accessToken"), s(p, "env_id"), i(p, "max_concurrency").unwrap_or(10) as usize, 500).await?;
            let (ready, failed) = (pl.ready, pl.failed);
            let pool_id = new_id("pool");
            core.stress.pools.lock().insert(pool_id.clone(), Arc::new(pl));
            Ok(json!({"pool_id": pool_id, "ready_count": ready, "failed_count": failed, "memory_only": true}))
        }
        "stress.wipePool" => {
            let id = req_s(p, "pool_id")?;
            if let Some(pl) = core.stress.pools.lock().remove(id) {
                pl.wipe();
            }
            Ok(json!({"wiped": true}))
        }
        "stress.status" => {
            let running = core.stress.running();
            Ok(json!({"running": running, "pools": core.stress.pool_count()}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_models_shape_the_active_vu_count() {
        assert_eq!(active_vus("constant", 50, 3.0, Some(20.0), None), 50);
        assert_eq!(active_vus("ramp", 100, 0.0, Some(20.0), None), 1);
        assert_eq!(active_vus("ramp", 100, 5.0, Some(20.0), Some(10.0)), 50);
        assert_eq!(active_vus("ramp", 100, 15.0, Some(20.0), Some(10.0)), 100);
        assert_eq!(active_vus("spike", 100, 1.0, Some(20.0), None), 20);
        assert_eq!(active_vus("spike", 100, 9.0, Some(20.0), None), 100);
        assert_eq!(active_vus("spike", 100, 15.0, Some(20.0), None), 20);
        assert_eq!(active_vus("spike", 3, 1.0, Some(20.0), None), 1);
    }

    #[test]
    fn breaker_needs_enough_samples_and_consecutive_windows() {
        let mut b = Breaker::new(30.0);
        assert!(!b.observe(10, 10), "fewer than 20 samples never trips");
        assert!(!b.observe(100, 40));
        assert!(b.observe(100, 35), "second consecutive window over the threshold trips");
        let mut b = Breaker::new(30.0);
        assert!(!b.observe(100, 40));
        assert!(!b.observe(100, 5), "a healthy window resets the streak");
        assert!(!b.observe(100, 40));
        assert!(b.observe(100, 31));
    }

    #[test]
    fn token_pool_is_wiped_and_zeroized() {
        let pool = Pool { tokens: Mutex::new(vec![Some(Zeroizing::new("tok-1".into())), Some(Zeroizing::new("tok-2".into()))]), ready: 2, failed: 0 };
        assert_eq!(pool.get(3).as_deref(), Some("tok-2"));
        pool.wipe();
        assert_eq!(pool.len(), 0);
        assert!(pool.get(0).is_none());
        let mut s = Zeroizing::new(String::from("secret"));
        s.zeroize();
        assert!(s.is_empty());
    }

    #[test]
    fn weights_are_validated_and_normalised() {
        let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let w = normalize_weights(&ids, &json!({"a": 20, "b": 50, "c": 30})).unwrap();
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-9 && (w[1] - 0.5).abs() < 1e-9);
        assert!(normalize_weights(&ids, &json!({"a": 0, "b": 0, "c": 0})).is_err());
        assert!(normalize_weights(&ids, &json!({"a": -1})).is_err());
        let w = normalize_weights(&ids, &json!({"a": 1, "b": 1, "c": 2})).unwrap();
        assert!((w[2] - 0.5).abs() < 1e-9);
    }

    #[test]
    fn config_requires_a_budget_and_caps_vu() {
        assert!(StressConfig::parse(&json!({"vu": 10})).is_err());
        assert!(StressConfig::parse(&json!({"vu": 0, "duration_s": 5})).is_err());
        assert!(StressConfig::parse(&json!({"vu": 10, "duration_s": 5, "model": "zigzag"})).is_err());
        let c = StressConfig::parse(&json!({"vu": 10, "total_requests": 100})).unwrap();
        assert_eq!((c.vu, c.total_requests), (10, Some(100)));
    }
}
