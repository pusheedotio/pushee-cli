//! A small HTTP client for the Pushee REST API.

use std::time::Duration;

use reqwest::header::HeaderMap;
use reqwest::Method;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::error::{ApiError, CliError, Result};
use crate::util::encode_query;

/// The Pushee host the CLI talks to by default.
pub const HOST: &str = "https://pushee.io";

/// Waits between retries; tests replace it.
pub type SleepFn = std::sync::Arc<
    dyn Fn(Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

/// Talks to Pushee with one bearer token.
#[derive(Clone)]
pub struct Client {
    pub base_url: String,
    pub token: String,
    pub http: reqwest::Client,
    pub user_agent: String,
    pub sleep: SleepFn,
    pub cancel: CancellationToken,
    /// Extra attempts for idempotent GET requests.
    pub max_retries: u32,
    /// Caps how long a Retry-After header may make us wait.
    pub max_retry_after: Duration,
}

/// The body of a request.
pub enum Body {
    None,
    Json(Value),
    Form(reqwest::multipart::Form),
}

/// One API call.
pub struct Request {
    pub method: Method,
    /// Path below /api/v1; segments must already be escaped.
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: Body,
    pub headers: Vec<(String, String)>,
    /// Overrides the default "application/json".
    pub accept: Option<String>,
}

impl Request {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Request {
            method,
            path: path.into(),
            query: vec![],
            body: Body::None,
            headers: vec![],
            accept: None,
        }
    }

    pub fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path)
    }
}

/// A completed API response.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Client {
    /// The absolute URL for an API path.
    pub fn url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut u = format!("{}/api/v1{}", self.base_url, path);
        if !query.is_empty() {
            u.push('?');
            u.push_str(&encode_query(query));
        }
        u
    }

    /// Performs the request. Non-2xx answers are returned as `CliError::Api`.
    pub async fn send(&self, r: Request) -> Result<Response> {
        let resp = self.raw(r).await?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let body = tokio::select! {
            b = resp.bytes() => b.map_err(|e| ApiError { network: Some(root_cause(&e)), ..Default::default() })?,
            _ = self.cancel.cancelled() => return Err(CliError::Interrupted),
        };
        if !(200..300).contains(&status) {
            return Err(http_error(status, &headers, &body).into());
        }
        Ok(Response {
            status,
            headers,
            body: body.to_vec(),
        })
    }

    /// Performs the request and returns the open response for 2xx answers (streams).
    pub async fn stream(&self, r: Request) -> Result<reqwest::Response> {
        let resp = self.raw(r).await?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let headers = resp.headers().clone();
            let body = resp.bytes().await.unwrap_or_default();
            return Err(http_error(status, &headers, &body).into());
        }
        Ok(resp)
    }

    async fn raw(&self, r: Request) -> Result<reqwest::Response> {
        let retryable = r.method == Method::GET && matches!(r.body, Body::None);
        let attempts = if retryable { 1 + self.max_retries } else { 1 };
        let url = self.url(&r.path, &r.query);
        let (mut form, json) = match r.body {
            Body::Form(f) => (Some(f), None),
            Body::Json(v) => (None, Some(crate::output::to_compact(&v))),
            Body::None => (None, None),
        };
        let mut last: Option<ApiError> = None;
        for attempt in 0..attempts {
            if attempt > 0 {
                let mut wait = Duration::from_millis(500 * attempt as u64);
                if let Some(e) = &last {
                    if e.retry_after > Duration::ZERO {
                        wait = e.retry_after;
                    }
                }
                if self.max_retry_after > Duration::ZERO && wait > self.max_retry_after {
                    wait = self.max_retry_after;
                }
                tokio::select! {
                    _ = (self.sleep)(wait) => {},
                    _ = self.cancel.cancelled() => return Err(CliError::Interrupted),
                }
            }
            let mut req = self.http.request(r.method.clone(), &url);
            if let Some(j) = &json {
                req = req
                    .header("Content-Type", "application/json")
                    .body(j.clone());
            }
            if let Some(f) = form.take() {
                req = req.multipart(f);
            }
            req = req.header("Accept", r.accept.as_deref().unwrap_or("application/json"));
            if !self.user_agent.is_empty() {
                req = req.header("User-Agent", &self.user_agent);
            }
            if !self.token.is_empty() {
                req = req.header("Authorization", format!("Bearer {}", self.token));
            }
            for (k, v) in &r.headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let res = tokio::select! {
                r = req.send() => r,
                _ = self.cancel.cancelled() => return Err(CliError::Interrupted),
            };
            match res {
                Err(e) => {
                    last = Some(ApiError {
                        network: Some(net_message(&r.method, &url, &e)),
                        ..Default::default()
                    });
                    continue;
                }
                Ok(resp) => {
                    let st = resp.status().as_u16();
                    if retryable && attempt + 1 < attempts && matches!(st, 502..=504) {
                        let headers = resp.headers().clone();
                        let body = resp.bytes().await.unwrap_or_default();
                        last = Some(http_error(st, &headers, &body));
                        continue;
                    }
                    return Ok(resp);
                }
            }
        }
        Err(last.unwrap_or_default().into())
    }
}

/// The innermost cause of an error (never contains the URL or headers).
pub fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur: &dyn std::error::Error = e;
    while let Some(s) = cur.source() {
        cur = s;
    }
    cur.to_string()
}

fn net_message(method: &Method, url: &str, e: &reqwest::Error) -> String {
    let short = url.split('?').next().unwrap_or(url);
    let m = method.as_str();
    let op = format!("{}{}", &m[..1], m[1..].to_lowercase());
    if e.is_timeout() {
        return format!("{op} {short}: timeout");
    }
    format!("{op} {short}: {}", root_cause(e))
}

/// Builds the error of a non-2xx answer.
pub fn http_error(status: u16, headers: &HeaderMap, body: &[u8]) -> ApiError {
    let retry = headers
        .get("Retry-After")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut e = ApiError {
        status,
        body: body.to_vec(),
        retry_after: parse_retry_after(retry, chrono::Utc::now()),
        ..Default::default()
    };
    if let Ok(Value::Object(m)) = serde_json::from_slice::<Value>(body) {
        let st = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        e.message = st("message");
        e.code = st("code");
        if e.code.is_empty() {
            e.code = st("error");
        }
        e.required_scope = st("required_scope");
        if let Some(Value::Object(errs)) = m.get("errors") {
            for (k, v) in errs {
                if let Value::Array(a) = v {
                    e.errors.insert(
                        k.clone(),
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect(),
                    );
                }
            }
        }
    }
    e
}

/// Parses a Retry-After header (seconds or an HTTP date).
pub fn parse_retry_after(v: &str, now: chrono::DateTime<chrono::Utc>) -> Duration {
    let v = v.trim();
    if v.is_empty() {
        return Duration::ZERO;
    }
    if let Ok(s) = v.parse::<i64>() {
        return if s < 0 {
            Duration::ZERO
        } else {
            Duration::from_secs(s as u64)
        };
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc2822(v) {
        let d = t.with_timezone(&chrono::Utc) - now;
        if let Ok(d) = d.to_std() {
            return d;
        }
    }
    Duration::ZERO
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn retry_after() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 12, 7, 10, 0, 0).unwrap();
        assert_eq!(parse_retry_after("30", now), Duration::from_secs(30));
        assert_eq!(
            parse_retry_after("Mon, 07 Dec 2026 10:01:00 GMT", now),
            Duration::from_secs(60)
        );
        assert_eq!(parse_retry_after("soon", now), Duration::ZERO);
    }

    #[test]
    fn error_parsing() {
        let e = http_error(
            422,
            &HeaderMap::new(),
            br#"{"message": "Invalid.", "errors": {"title": ["The title field is required."]}, "error": "x"}"#,
        );
        assert_eq!(e.message, "Invalid.");
        assert_eq!(e.code, "x");
        assert_eq!(e.errors["title"][0], "The title field is required.");
    }
}
