//! Rolling 24-hour observations from actual routed requests. No active probes.
use super::{data_source_expr, select_median};
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteMetrics {
    app_type: String,
    provider_id: String,
    window_start: i64,
    request_count: u64,
    output_tps: Option<f64>,
    success_rate: f64,
    ttft_p50_ms: Option<u64>,
    hourly_success: [Option<f64>; 24],
}

#[derive(Default)]
struct Samples {
    hours: [(u64, u64); 24],
    weighted_tps: f64,
    tokens: f64,
    first_tokens: Vec<u64>,
}

impl Samples {
    fn record(&mut self, hour: usize, status: i64, tokens: i64, ms: i64, first: Option<i64>) {
        self.hours[hour].1 += 1;
        if !(200..300).contains(&status) {
            return;
        }
        self.hours[hour].0 += 1;
        if let Some(value) = first.filter(|&n| n >= 0 && n <= ms) {
            self.first_tokens.push(value as u64);
        }
        // Match CloudRelay group-status: each request's output tokens per
        // elapsed second (including TTFT), weighted by its output tokens.
        if tokens > 0 && ms > 0 {
            let output = tokens as f64;
            self.weighted_tps += output * output * 1000.0 / ms as f64;
            self.tokens += output;
        }
    }

    fn finish(mut self, provider_id: &str, app_type: String, window_start: i64) -> RouteMetrics {
        let total: u64 = self.hours.iter().map(|h| h.1).sum();
        let success: u64 = self.hours.iter().map(|h| h.0).sum();
        RouteMetrics {
            app_type,
            provider_id: provider_id.to_owned(),
            window_start,
            request_count: total,
            output_tps: (self.tokens > 0.0).then(|| self.weighted_tps / self.tokens),
            success_rate: success as f64 / total as f64,
            ttft_p50_ms: (!self.first_tokens.is_empty())
                .then(|| select_median(&mut self.first_tokens)),
            hourly_success: self
                .hours
                .map(|(ok, n)| (n > 0).then(|| ok as f64 / n as f64)),
        }
    }
}

impl Database {
    pub fn get_route_metrics(&self, end: i64) -> Result<Vec<RouteMetrics>, AppError> {
        let start = end - 86_400;
        let mut groups: HashMap<String, HashMap<String, Samples>> = HashMap::new();
        {
            let conn = lock_conn!(self.conn);
            let source = data_source_expr("l");
            let mut stmt = conn.prepare(&format!(
                "SELECT provider_id, app_type, created_at, status_code, output_tokens,
                        latency_ms, first_token_ms
                 FROM proxy_request_logs l
                 WHERE created_at > ?1 AND created_at <= ?2 AND {source} = 'proxy'
                   AND app_type IN ('claude', 'codex', 'gemini')"
            ))?;
            let mut rows = stmt.query([start, end])?;
            while let Some(row) = rows.next()? {
                let id = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
                let app = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                let hour = ((row.get::<_, i64>(2)? - start - 1) / 3600) as usize;
                let by_app = match groups.get_mut(id) {
                    Some(group) => group,
                    None => groups.entry(id.to_owned()).or_default(),
                };
                let samples = match by_app.get_mut(app) {
                    Some(group) => group,
                    None => by_app.entry(app.to_owned()).or_default(),
                };
                samples.record(hour, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?);
            }
        }
        let mut metrics = Vec::new();
        for (id, by_app) in groups {
            for (app, samples) in by_app {
                metrics.push(samples.finish(&id, app, start));
            }
        }
        Ok(metrics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    #[test]
    fn scope_and_weight_real_proxy_requests_over_exactly_one_day() -> Result<(), AppError> {
        let db = Database::memory()?;
        let id = format!("cr-{}", "a".repeat(48));
        let end = 100_000;
        {
            let conn = lock_conn!(db.conn);
            let add = |key: &str,
                       app: &str,
                       age: i64,
                       status: i64,
                       out: i64,
                       ms: i64,
                       first: Option<i64>,
                       source: &str| {
                conn.execute(
                    "INSERT INTO proxy_request_logs
                     (request_id,provider_id,app_type,model,created_at,status_code,output_tokens,latency_ms,first_token_ms,data_source)
                     VALUES (lower(hex(randomblob(16))),?1,?2,'m',?3,?4,?5,?6,?7,?8)",
                    params![key,app,end-age,status,out,ms,first,source])
            };
            add(&id, "codex", 86_399, 200, 100, 2_000, Some(100), "proxy")?;
            add(&id, "codex", 0, 200, 300, 3_000, Some(500), "proxy")?;
            add(&id, "codex", 0, 503, 999, 1, Some(1), "proxy")?;
            add(&id, "codex", 0, 200, 888, 1, Some(1), "session_log")?;
            add(&id, "codex", 86_400, 200, 500, 1, None, "proxy")?;
            add(&id, "codex", -1, 200, 500, 1, None, "proxy")?;
            add(&id, "claude", 1, 200, 0, 0, None, "proxy")?;
            add("local", "claude", 1, 500, 0, 500, None, "proxy")?;
            add("local", "cursor", 1, 200, 300, 900, None, "proxy")?;
        }
        let rows = db.get_route_metrics(end)?;
        assert_eq!(rows.len(), 3);
        let codex = rows.iter().find(|r| r.app_type == "codex").unwrap();
        assert_eq!(codex.window_start, end - 86_400);
        assert_eq!(codex.request_count, 3);
        let public = serde_json::to_value(codex).unwrap();
        assert_eq!(public["ttftP50Ms"], 300);
        assert_eq!(public["outputTps"], 87.5);
        assert_eq!(public["hourlySuccess"].as_array().unwrap().len(), 24);
        assert_eq!(codex.output_tps, Some(87.5));
        assert_eq!(codex.ttft_p50_ms, Some(300));
        assert_eq!(codex.hourly_success[0], Some(1.0));
        assert_eq!(codex.hourly_success[1], None);
        assert_eq!(codex.hourly_success[23], Some(0.5));
        let claude = rows
            .iter()
            .find(|r| r.app_type == "claude" && r.provider_id == id)
            .unwrap();
        assert_eq!(claude.request_count, 1);
        assert_eq!(claude.success_rate, 1.0);
        assert!(claude.output_tps.is_none());
        let local = rows.iter().find(|r| r.provider_id == "local").unwrap();
        assert_eq!(local.success_rate, 0.0);
        assert!(local.output_tps.is_none() && local.ttft_p50_ms.is_none());
        assert!(db.get_route_metrics(end + 100_000)?.is_empty());
        Ok(())
    }
}
