//! Request metrics in the Prometheus text format.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Method, header};
use axum::response::IntoResponse;
use tokio::time::Instant;

use crate::middleware::{Next, RouteLabel, from_fn, service_fn};
use crate::{Middleware, Request, Service};

const BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

#[derive(Default)]
struct Series {
    statuses: BTreeMap<u16, u64>,
    buckets: [u64; BUCKETS.len()],
    sum: f64,
    count: u64,
}

#[derive(Default)]
struct State {
    in_flight: AtomicI64,
    series: Mutex<BTreeMap<(Arc<str>, &'static str), Series>>,
}

#[derive(Clone, Default)]
pub struct Metrics(Arc<State>);

// Dropped with the request, also when the client goes away.
struct InFlight(Arc<State>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

// Any other method would let a client create series.
fn method_label(method: &Method) -> &'static str {
    [
        "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "CONNECT", "TRACE",
    ]
    .into_iter()
    .find(|known| *known == method.as_str())
    .unwrap_or("OTHER")
}

fn escape(label: &str) -> String {
    label
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

impl Metrics {
    /// Counts requests. Install it before middleware whose rejections should be counted.
    pub fn middleware(&self) -> Middleware {
        let state = self.0.clone();
        from_fn(move |request: Request, next: Next| {
            let state = state.clone();
            async move {
                state.in_flight.fetch_add(1, Ordering::Relaxed);
                let _guard = InFlight(state.clone());
                let start = Instant::now();
                let method = method_label(request.method());
                let response = next.run(request).await;
                let route = response
                    .extensions()
                    .get::<RouteLabel>()
                    .map_or_else(|| "unrouted".into(), |label| label.0.clone());
                state.observe(route, method, response.status().as_u16(), start.elapsed());
                response
            }
        })
    }

    pub fn service(&self) -> Service {
        let metrics = self.clone();
        service_fn(move |_| {
            let body = metrics.render();
            async move {
                (
                    [(
                        header::CONTENT_TYPE,
                        "text/plain; version=0.0.4; charset=utf-8",
                    )],
                    body,
                )
                    .into_response()
            }
        })
    }

    pub fn render(&self) -> String {
        let series = self.0.series.lock().unwrap();
        let mut out = String::from(
            "# HELP http_requests_total Total HTTP requests handled.\n\
             # TYPE http_requests_total counter\n",
        );
        for ((route, method), data) in series.iter() {
            for (status, count) in &data.statuses {
                let _ = writeln!(
                    out,
                    "http_requests_total{{method=\"{method}\",route=\"{}\",status=\"{status}\"}} {count}",
                    escape(route)
                );
            }
        }
        out.push_str(
            "# HELP http_request_duration_seconds HTTP request latency.\n\
             # TYPE http_request_duration_seconds histogram\n",
        );
        for ((route, method), data) in series.iter() {
            let labels = format!("method=\"{method}\",route=\"{}\"", escape(route));
            let mut cumulative = 0;
            for (limit, count) in BUCKETS.iter().zip(data.buckets) {
                cumulative += count;
                let _ = writeln!(
                    out,
                    "http_request_duration_seconds_bucket{{{labels},le=\"{limit}\"}} {cumulative}"
                );
            }
            let _ = writeln!(
                out,
                "http_request_duration_seconds_bucket{{{labels},le=\"+Inf\"}} {count}\n\
                 http_request_duration_seconds_sum{{{labels}}} {}\n\
                 http_request_duration_seconds_count{{{labels}}} {count}",
                data.sum,
                count = data.count
            );
        }
        let _ = writeln!(
            out,
            "# HELP http_requests_in_flight Requests being handled right now.\n\
             # TYPE http_requests_in_flight gauge\n\
             http_requests_in_flight {}",
            self.0.in_flight.load(Ordering::Relaxed)
        );
        out
    }
}

impl State {
    fn observe(&self, route: Arc<str>, method: &'static str, status: u16, duration: Duration) {
        let mut series = self.series.lock().unwrap();
        let data = series.entry((route, method)).or_default();
        *data.statuses.entry(status).or_default() += 1;
        let seconds = duration.as_secs_f64();
        if let Some(bucket) = BUCKETS.iter().position(|limit| seconds <= *limit) {
            data.buckets[bucket] += 1;
        }
        data.sum += seconds;
        data.count += 1;
    }
}
