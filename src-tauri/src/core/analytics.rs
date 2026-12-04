//! Observability: aggregates debug, anomaly, stress and Mock inbound traffic with the
//! definitions of method section 7.4 (mutually exclusive categories, percentiles only over
//! samples that received a full response, `null` when there are no samples).
use super::util::*;
use super::Core;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;

struct Row {
    id: String,
    ts_ms: i64,
    run_kind: String,
    method: String,
    path: String,
    status: i64,
    dur_ms: f64,
    cat: String,
    target_id: String,
    name: String,
    batch_id: String,
    source: String,
}

fn pct(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        None
    } else {
        Some(sorted[((sorted.len() as f64 - 1.0) * q).round() as usize])
    }
}

fn bucket_of(ms: f64) -> &'static str {
    if ms < 50.0 { "<50ms" } else if ms < 200.0 { "50-200ms" } else if ms < 1000.0 { "200ms-1s" } else { ">1s" }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn load_rows(c: &Connection, since: i64, until: i64, run_kinds: &[String], batch: Option<&str>) -> Res<Vec<Row>> {
    let mut sql = String::from("SELECT id,ts_ms,run_kind,method,path,status,dur_ms,error_category,target_id,name,batch_id,source FROM traffic WHERE ts_ms>=?1 AND ts_ms<=?2 AND method<>'EVENT'");
    let mut args: Vec<rusqlite::types::Value> = vec![since.into(), until.into()];
    if !run_kinds.is_empty() {
        sql.push_str(&format!(" AND run_kind IN ({})", vec!["?"; run_kinds.len()].join(",")));
        for k in run_kinds {
            args.push(k.clone().into());
        }
    }
    if let Some(b) = batch {
        sql.push_str(" AND batch_id=?");
        args.push(b.to_string().into());
    }
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
        Ok(Row { id: r.get(0)?, ts_ms: r.get(1)?, run_kind: r.get(2)?, method: r.get(3)?, path: r.get(4)?, status: r.get(5)?, dur_ms: r.get(6)?, cat: r.get(7)?, target_id: r.get(8)?, name: r.get(9)?, batch_id: r.get(10)?, source: r.get(11)? })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn row_json(r: &Row) -> Value {
    json!({"id": r.id, "ts_ms": r.ts_ms, "run_kind": r.run_kind, "method": r.method, "path": r.path, "status": r.status, "dur_ms": round1(r.dur_ms), "error_category": r.cat, "target_id": r.target_id, "name": r.name, "batch_id": r.batch_id, "source": r.source})
}

pub fn overview(core: &Core, p: &Value) -> Res<Value> {
    let now = now_ms();
    let until = i(p, "until_ms").unwrap_or(now + 1000);
    let since = i(p, "since_ms").unwrap_or_else(|| until - i(p, "window_s").unwrap_or(3600) * 1000);
    let kinds: Vec<String> = arr(p, "run_kinds").iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let db = core.db.lock();
    let all = load_rows(&db, since, until, &kinds, s(p, "batch_id").filter(|x| !x.is_empty()))?;
    let span_s = ((until - since) / 1000).max(1);
    let bucket_s: i64 = if span_s <= 900 { 1 } else if span_s <= 7200 { 10 } else if span_s <= 86_400 { 60 } else { 600 };
    // ---- KPI
    let total = all.len() as i64;
    let ok = all.iter().filter(|r| r.cat == "ok").count() as i64;
    let mut lat: Vec<f64> = all.iter().filter(|r| r.status > 0).map(|r| r.dur_ms).collect();
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut per_sec: HashMap<i64, i64> = HashMap::new();
    for r in &all {
        *per_sec.entry(r.ts_ms / 1000).or_insert(0) += 1;
    }
    let peak_qps = per_sec.values().max().copied().unwrap_or(0);
    let chaos: i64 = db.query_row("SELECT count(*) FROM mock_route WHERE chaos_preset<>'normal'", [], |r| r.get(0)).unwrap_or(0);
    let chaos_services: i64 = db.query_row("SELECT count(DISTINCT service_id) FROM mock_route WHERE chaos_preset<>'normal'", [], |r| r.get(0)).unwrap_or(0);
    // ---- series
    let mut buckets: std::collections::BTreeMap<i64, (i64, i64)> = Default::default();
    for r in &all {
        let k = (r.ts_ms / 1000) / bucket_s * bucket_s;
        let e = buckets.entry(k).or_insert((0, 0));
        e.0 += 1;
        if r.cat != "ok" {
            e.1 += 1;
        }
    }
    let series: Vec<Value> = buckets.iter().map(|(k, (c, e))| json!({"t_ms": k * 1000, "bucket_s": bucket_s, "total": c, "qps": round1(*c as f64 / bucket_s as f64), "errors": e, "err_rate": if *c > 0 { *e as f64 / *c as f64 } else { 0.0 }})).collect();
    // ---- categories & histogram
    let mut cats: HashMap<String, i64> = HashMap::new();
    for r in &all {
        *cats.entry(r.cat.clone()).or_insert(0) += 1;
    }
    let mut hist: HashMap<&str, i64> = HashMap::new();
    for r in all.iter().filter(|r| r.status > 0) {
        *hist.entry(bucket_of(r.dur_ms)).or_insert(0) += 1;
    }
    // ---- ranking
    let mut groups: HashMap<String, Vec<&Row>> = HashMap::new();
    for r in &all {
        groups.entry(format!("{}|{}|{}", r.target_id, r.method, r.path)).or_default().push(r);
    }
    let mut ranking: Vec<Value> = groups
        .iter()
        .map(|(_, rs)| {
            let mut l: Vec<f64> = rs.iter().filter(|r| r.status > 0).map(|r| r.dur_ms).collect();
            l.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let errs = rs.iter().filter(|r| r.cat != "ok").count();
            let first = rs[0];
            let is_request = !first.target_id.is_empty() && first.source == "history";
            json!({"target_id": first.target_id, "name": if first.name.is_empty() { first.path.clone() } else { first.name.clone() }, "method": first.method, "path": first.path,
                "count": rs.len(), "p95": pct(&l, 0.95).map(round1), "avg": if l.is_empty() { Value::Null } else { json!(round1(l.iter().sum::<f64>() / l.len() as f64)) },
                "error_rate": errs as f64 / rs.len() as f64, "linkable": is_request, "source": first.source})
        })
        .collect();
    ranking.sort_by(|a, b| {
        let key = |v: &Value| v["p95"].as_f64().unwrap_or(0.0) * (1.0 + v["error_rate"].as_f64().unwrap_or(0.0) * 4.0);
        key(b).partial_cmp(&key(a)).unwrap()
    });
    ranking.truncate(10);
    // ---- drill-down details (same filters as the charts)
    let f_cat = s(p, "error_category").filter(|x| !x.is_empty());
    let f_lat = s(p, "latency_bucket").filter(|x| !x.is_empty());
    let f_time = i(p, "time_bucket");
    let f_target = s(p, "target_id").filter(|x| !x.is_empty());
    let mut details: Vec<&Row> = all
        .iter()
        .filter(|r| f_cat.map(|c| r.cat == c).unwrap_or(true))
        .filter(|r| f_lat.map(|b| r.status > 0 && bucket_of(r.dur_ms) == b).unwrap_or(true))
        .filter(|r| f_time.map(|t| { let k = ((r.ts_ms / 1000) / bucket_s * bucket_s) * 1000; k == t }).unwrap_or(true))
        .filter(|r| f_target.map(|t| r.target_id == t).unwrap_or(true))
        .collect();
    details.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms));
    let detail_total = details.len();
    details.truncate(i(p, "limit").unwrap_or(200).clamp(1, 1000) as usize);
    // ---- insight (rule based, no model needed)
    let worst = series.iter().filter(|s| s["total"].as_i64().unwrap_or(0) >= 5).max_by(|a, b| a["err_rate"].as_f64().partial_cmp(&b["err_rate"].as_f64()).unwrap());
    let insight = match worst {
        Some(w) if w["err_rate"].as_f64().unwrap_or(0.0) >= 0.1 => {
            let t0 = w["t_ms"].as_i64().unwrap_or(0);
            let mut by: HashMap<(&str, &str), i64> = HashMap::new();
            for r in all.iter().filter(|r| r.cat != "ok" && (r.ts_ms / 1000) / bucket_s * bucket_s * 1000 == t0) {
                *by.entry((r.name.as_str(), r.cat.as_str())).or_insert(0) += 1;
            }
            let top = by.iter().max_by_key(|(_, v)| **v).map(|((n, c), _)| json!({"name": n, "category": c}));
            json!({"kind": "spike", "t_ms": t0, "err_rate": w["err_rate"], "top": top})
        }
        _ if total == 0 => json!({"kind": "empty"}),
        _ => json!({"kind": "healthy", "pass_rate": if total > 0 { ok as f64 / total as f64 } else { 0.0 }}),
    };
    let batches = list_batches(&db, 12)?;
    Ok(json!({
        "window": {"since_ms": since, "until_ms": until, "bucket_s": bucket_s},
        "kpi": {"total": total, "peak_qps": peak_qps, "p50": pct(&lat, 0.5).map(round1), "p90": pct(&lat, 0.9).map(round1), "p95": pct(&lat, 0.95).map(round1), "p99": pct(&lat, 0.99).map(round1),
            "pass_rate": if total > 0 { json!(ok as f64 / total as f64) } else { Value::Null }, "chaos_routes": chaos, "chaos_services": chaos_services, "latency_samples": lat.len()},
        "series": series, "categories": cats, "histogram": hist, "ranking": ranking,
        "details": details.iter().map(|r| row_json(r)).collect::<Vec<_>>(), "detail_total": detail_total, "insight": insight, "batches": batches,
    }))
}

fn list_batches(c: &Connection, limit: i64) -> Res<Vec<Value>> {
    let mut st = c.prepare("SELECT id,target_kind,target_id,run_kind,summary_json,config_json,circuit_broken,created_at FROM test_run_batch ORDER BY created_at DESC, rowid DESC LIMIT ?1")?;
    let rows = st.query_map([limit], |r| {
        Ok(json!({"id": r.get::<_, String>(0)?, "target_kind": r.get::<_, String>(1)?, "target_id": r.get::<_, String>(2)?, "run_kind": r.get::<_, String>(3)?,
            "summary": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or(json!({})), "config": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or(json!({})),
            "circuit_broken": r.get::<_, i64>(6)? == 1, "created_at": r.get::<_, String>(7)?}))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn batch_full(c: &Connection, id: &str) -> Res<Value> {
    c.query_row("SELECT id,target_kind,target_id,run_kind,config_json,summary_json,timeseries_json,histogram_json,status_breakdown_json,circuit_broken,created_at FROM test_run_batch WHERE id=?1", [id], |r| {
        let pj = |i: usize| -> rusqlite::Result<Value> { Ok(serde_json::from_str(&r.get::<_, String>(i)?).unwrap_or(Value::Null)) };
        Ok(json!({"id": r.get::<_, String>(0)?, "target_kind": r.get::<_, String>(1)?, "target_id": r.get::<_, String>(2)?, "run_kind": r.get::<_, String>(3)?, "config": pj(4)?, "summary": pj(5)?,
            "timeseries": pj(6)?, "histogram": pj(7)?, "categories": pj(8)?, "circuit_broken": r.get::<_, i64>(9)? == 1, "created_at": r.get::<_, String>(10)?}))
    })
    .map_err(|_| AppError::not_found("batch not found"))
}

pub fn compare(core: &Core, a: &str, b: &str) -> Res<Value> {
    let db = core.db.lock();
    let (x, y) = (batch_full(&db, a)?, batch_full(&db, b)?);
    let metric = |k: &str| -> Value {
        let (va, vb) = (x["summary"][k].as_f64(), y["summary"][k].as_f64());
        match (va, vb) {
            (Some(va), Some(vb)) => {
                let dp = if va != 0.0 { json!(round1((vb - va) / va * 100.0)) } else { Value::Null };
                json!({"metric": k, "a": va, "b": vb, "delta": round1(vb - va), "delta_pct": dp})
            }
            _ => json!({"metric": k, "a": va, "b": vb, "delta": Value::Null, "delta_pct": Value::Null}),
        }
    };
    let metrics: Vec<Value> = ["qps_avg", "p50", "p95", "p99", "error_rate"].iter().map(|k| metric(k)).collect();
    Ok(json!({"a": x, "b": y, "metrics": metrics}))
}

pub fn report_markdown(core: &Core, id: &str) -> Res<(String, String)> {
    let db = core.db.lock();
    let b = batch_full(&db, id)?;
    let s = &b["summary"];
    let f = |k: &str| s[k].as_f64().map(|v| format!("{:.1}", v)).unwrap_or_else(|| "—".into());
    let mut md = format!("# APIstein stress report\n\n- Batch: `{}`\n- Created: {}\n- Kind: {}\n- Model: {} · VU {}\n- Circuit breaker: {}\n\n", id, b["created_at"].as_str().unwrap_or(""), b["run_kind"].as_str().unwrap_or(""), s["model"].as_str().unwrap_or(""), s["vu"], if b["circuit_broken"].as_bool().unwrap_or(false) { "TRIPPED" } else { "not tripped" });
    md.push_str("## Summary\n\n| Metric | Value |\n| --- | --- |\n");
    md.push_str(&format!("| Requests | {} |\n| Errors | {} ({:.1}%) |\n| Avg QPS | {} |\n| Peak QPS | {} |\n| P50 / P90 / P95 / P99 (ms) | {} / {} / {} / {} |\n| Duration (s) | {} |\n\n", s["total"], s["errors"], s["error_rate"].as_f64().unwrap_or(0.0) * 100.0, f("qps_avg"), s["qps_peak"], f("p50"), f("p90"), f("p95"), f("p99"), s["dur_s"]));
    if let Some(ts) = s["targets"].as_array() {
        md.push_str("## Per endpoint\n\n| Endpoint | Requests | Error rate | P95 (ms) |\n| --- | --- | --- | --- |\n");
        for t in ts {
            md.push_str(&format!("| {} | {} | {:.1}% | {} |\n", t["name"].as_str().unwrap_or(""), t["count"], t["error_rate"].as_f64().unwrap_or(0.0) * 100.0, t["p95"].as_f64().map(|v| format!("{:.1}", v)).unwrap_or("—".into())));
        }
        md.push('\n');
    }
    if let Some(c) = s["categories"].as_object() {
        md.push_str("## Status categories\n\n| Category | Count |\n| --- | --- |\n");
        for (k, v) in c {
            md.push_str(&format!("| {} | {} |\n", k, v));
        }
        md.push('\n');
    }
    if let Some(ts) = b["timeseries"].as_array() {
        md.push_str("## Time series\n\n| t (s) | QPS | Errors | P95 (ms) |\n| --- | --- | --- | --- |\n");
        for p in ts {
            md.push_str(&format!("| {} | {} | {} | {} |\n", p["t"], p["qps"], p["errors"], p["p95"].as_f64().map(|v| format!("{:.1}", v)).unwrap_or("—".into())));
        }
    }
    Ok((format!("stress-report-{}.md", id), md))
}

pub fn dispatch(core: &Core, action: &str, p: &Value) -> Res<Value> {
    match action {
        "analytics.overview" => overview(core, p),
        "analytics.batch" => { let db = core.db.lock(); batch_full(&db, req_s(p, "batch_id")?) }
        "analytics.batches" => {
            let db = core.db.lock();
            let mut v = list_batches(&db, i(p, "limit").unwrap_or(30))?;
            if let Some(k) = s(p, "run_kind") {
                v.retain(|b| b["run_kind"] == k);
            }
            Ok(json!({"batches": v}))
        }
        "analytics.compare" => compare(core, req_s(p, "batch_a")?, req_s(p, "batch_b")?),
        "analytics.exportReport" => {
            let (filename, content) = report_markdown(core, req_s(p, "batch_id")?)?;
            Ok(json!({"filename": filename, "content": content}))
        }
        _ => Err(AppError::bad(format!("unknown action `{}`", action))),
    }
}
