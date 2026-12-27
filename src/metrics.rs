use prometheus::{Encoder, HistogramVec, IntCounterVec, Opts, Registry, TextEncoder};
use std::time::Instant;

#[derive(Clone)]
pub struct AppMetrics {
    pub registry: Registry,
    pub requests_total: IntCounterVec,
    pub request_duration_seconds: HistogramVec,
}

impl AppMetrics {
    pub fn new() -> Self {
        let registry = Registry::new();
        let requests_total = IntCounterVec::new(
            Opts::new("picplat_http_requests_total", "Total HTTP requests"),
            &["method", "path", "status"],
        )
        .expect("request counter metric is valid");
        let request_duration_seconds = HistogramVec::new(
            prometheus::HistogramOpts::new(
                "picplat_http_request_duration_seconds",
                "HTTP request duration in seconds",
            ),
            &["method", "path"],
        )
        .expect("request duration metric is valid");
        registry
            .register(Box::new(requests_total.clone()))
            .expect("request counter registration is valid");
        registry
            .register(Box::new(request_duration_seconds.clone()))
            .expect("request duration registration is valid");
        Self {
            registry,
            requests_total,
            request_duration_seconds,
        }
    }

    pub fn observe_request(&self, method: &str, path: &str, status: u16, started: Instant) {
        self.requests_total
            .with_label_values(&[method, path, &status.to_string()])
            .inc();
        self.request_duration_seconds
            .with_label_values(&[method, path])
            .observe(started.elapsed().as_secs_f64());
    }

    pub fn render(&self) -> Result<String, prometheus::Error> {
        let families = self.registry.gather();
        let mut output = Vec::new();
        TextEncoder::new().encode(&families, &mut output)?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }
}

impl Default for AppMetrics {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_prometheus_metrics() {
        let metrics = AppMetrics::new();
        metrics.observe_request("GET", "/api/health", 200, Instant::now());
        let output = metrics.render().expect("metrics should render");
        assert!(output.contains("picplat_http_requests_total"));
        assert!(output.contains("path=\"/api/health\""));
    }
}
