//! pushee api <METHOD> <path>: calls any REST endpoint.

use reqwest::Method;
use serde_json::Value;

use super::{parse_data, read_data_file, split_kv};
use crate::api::{Body, Request};
use crate::app::Ctx;
use crate::error::{usage, Result};

pub async fn run(
    c: &Ctx<'_>,
    method: &str,
    path: &str,
    data: Option<String>,
    query: &[String],
    header: &[String],
    personal: bool,
) -> Result<()> {
    let method = match method.to_ascii_uppercase().as_str() {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        m => {
            return Err(usage(format!(
                "method {m:?} is not one of GET, POST, PUT, PATCH, DELETE"
            )))
        }
    };
    let mut path = path.trim().to_string();
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    if let Some(rest) = path.strip_prefix("/api/v1") {
        path = if rest.is_empty() {
            "/".into()
        } else {
            rest.to_string()
        };
    }
    let mut q = vec![];
    if let Some((p, qs)) = path.clone().split_once('?') {
        path = p.to_string();
        for pair in qs.split('&').filter(|s| !s.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            q.push((k.to_string(), v.to_string()));
        }
    }
    for pair in query {
        let (k, v) = split_kv(pair).map_err(|e| usage(format!("--query: {e}")))?;
        q.push((k, v));
    }
    let mut r = Request::new(method, path);
    r.query = q;
    for h in header {
        let (k, v) = h
            .split_once(':')
            .ok_or_else(|| usage(format!("--header {h:?} is not \"Name: value\"")))?;
        r.headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    if let Some(d) = data {
        let v: Value = if d == "-" {
            parse_data(&c.read_stdin()?, "-")?
        } else if let Some(f) = d.strip_prefix('@') {
            read_data_file(c, f)?
        } else {
            serde_json::from_str(&d).map_err(|e| usage(format!("--data is not valid JSON: {e}")))?
        };
        r.body = Body::Json(v);
    }
    let client = if personal { c.personal()? } else { c.rest()? };
    let resp = client.send(r).await?;
    if resp.body.iter().all(|b| b.is_ascii_whitespace()) {
        if c.machine() {
            c.encode(&serde_json::json!({"ok": true}));
        } else {
            c.info(&format!("HTTP {} (no content)", resp.status));
        }
        return Ok(());
    }
    if crate::output::decode(&resp.body).is_ok() {
        return c.render_raw(&resp.body);
    }
    let text = String::from_utf8_lossy(&resp.body);
    c.out(&text);
    if !text.ends_with('\n') {
        c.out("\n");
    }
    Ok(())
}
