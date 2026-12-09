//! pushee webhooks listen: streams a temporary listener's events (SSE) and
//! optionally forwards them to a local URL.

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{call, p};
use crate::api::{root_cause, Client, Request};
use crate::app::Ctx;
use crate::error::{exitf, usage, CliError, Result, EXIT_SERVER};
use crate::output::{self, sort_keys, Format};
use crate::sse::{Event, Parser};

/// The server sends a heartbeat every ~15 s, so a silent stream for this long is dead.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// Matches the 10 s a real delivery waits for an answer.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(10);
/// Hop-by-hop and computed headers are never copied.
const SKIP_FORWARD_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "transfer-encoding",
    "keep-alive",
    "upgrade",
];

#[derive(Deserialize, Default)]
struct ListenerInfo {
    #[serde(default)]
    id: String,
    #[serde(default)]
    secret: String,
    #[serde(default)]
    events: Vec<String>,
}

#[derive(Deserialize)]
struct Frame {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: String,
}

struct Listener<'a, 'b> {
    c: &'a Ctx<'b>,
    events: Vec<String>,
    forward: Option<String>,
    print_body: bool,
    rest: Client,
    stream: Client,
    fwd: reqwest::Client,
    id: String,
    last_id: String,
    retry: u64,
}

pub async fn run(
    c: &Ctx<'_>,
    events: Vec<String>,
    forward: Option<String>,
    print_body: bool,
) -> Result<()> {
    if let Some(f) = &forward {
        let ok = reqwest::Url::parse(f).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
        });
        if !ok {
            return Err(usage("--forward-to must be an http(s) URL"));
        }
    }
    let events = if events.is_empty() {
        vec!["*".to_string()]
    } else {
        events
    };
    let rest = c.rest()?;
    let key = c.rest_key().map(|k| k.0).unwrap_or_default();
    let mut l = Listener {
        c,
        events,
        forward,
        print_body,
        rest,
        stream: c.client_with(&key, Duration::ZERO),
        fwd: c.http_client(FORWARD_TIMEOUT),
        id: String::new(),
        last_id: String::new(),
        retry: 0,
    };
    l.create(false).await?;
    let res = l.run().await;
    l.cleanup().await;
    res
}

impl Listener<'_, '_> {
    fn cancelled(&self) -> bool {
        self.c.env.cancel.is_cancelled()
    }

    async fn run(&mut self) -> Result<()> {
        let c = self.c;
        let mut backoff = Duration::from_secs(1);
        loop {
            if self.cancelled() {
                return Ok(());
            }
            let res = self.stream_once().await;
            if self.cancelled() {
                return Ok(());
            }
            let err = match res {
                Ok(true) => {
                    backoff = Duration::from_secs(1);
                    continue;
                }
                Ok(false) => {
                    // The stream ended without a reconnect frame: wait the server's retry.
                    backoff = Duration::from_secs(1);
                    let wait = if self.retry > 0 {
                        Duration::from_millis(self.retry)
                    } else {
                        Duration::from_secs(1)
                    };
                    if c.sleep(wait).await.is_err() {
                        return Ok(());
                    }
                    continue;
                }
                Err(e) => e,
            };
            if let CliError::Api(e) = &err {
                match e.status {
                    404 => {
                        c.err("The listener expired; creating a new one.\n");
                        self.create(true).await?;
                        continue;
                    }
                    401 | 403 | 422 => return Err(err),
                    _ => {}
                }
            }
            c.err(&format!(
                "Connection lost ({err}); reconnecting in {}.\n",
                crate::util::fmt_duration(backoff)
            ));
            if c.sleep(backoff).await.is_err() {
                return Ok(());
            }
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    async fn create(&mut self, again: bool) -> Result<()> {
        let c = self.c;
        let raw = call(
            &self.rest,
            Method::POST,
            "/cli/webhooks/listeners",
            vec![],
            Some(json!({"events": self.events})),
        )
        .await?;
        let info: ListenerInfo = serde_json::from_slice(&raw).unwrap_or_default();
        if info.id.is_empty() {
            return Err(exitf(EXIT_SERVER, "unexpected answer: no listener id"));
        }
        self.id = info.id.clone();
        self.last_id.clear();
        // The secret is printed even with --quiet: it is needed to verify signatures.
        if again {
            c.err(&format!(
                "New listener {}. Its signing secret changed: {}\n",
                info.id, info.secret
            ));
        } else {
            c.err(&format!(
                "Ready. Listening for {} events (listener {}).\n",
                info.events.join(","),
                info.id
            ));
            c.err(&format!(
                "Webhook signing secret (shown once): {}\n",
                info.secret
            ));
            match &self.forward {
                Some(f) => c.err(&format!("Forwarding to {f}. Press Ctrl-C to stop.\n")),
                None => c.err("Press Ctrl-C to stop.\n"),
            }
        }
        Ok(())
    }

    async fn cleanup(&self) {
        if self.id.is_empty() {
            return;
        }
        // A fresh token: the command's one is cancelled after Ctrl-C.
        let mut client = self.rest.clone();
        client.cancel = CancellationToken::new();
        let req = Request::new(Method::DELETE, p(&["/cli/webhooks/listeners/", &self.id]));
        let res = match tokio::time::timeout(Duration::from_secs(5), client.send(req)).await {
            Ok(r) => r.map(|_| ()),
            Err(_) => Err(crate::error::general("timeout")),
        };
        match res {
            Ok(()) => {}
            Err(CliError::Api(e)) if e.status == 404 => {}
            Err(e) => {
                self.c.err(&format!(
                    "Could not delete listener {}: {e} (it expires by itself).\n",
                    self.id
                ));
                return;
            }
        }
        self.c.err("Stopped; listener deleted.\n");
    }

    /// Connects once and handles events until the stream ends. Ok(true)
    /// means the server asked for a reconnect.
    async fn stream_once(&mut self) -> Result<bool> {
        let mut r = Request::get(p(&["/cli/webhooks/listeners/", &self.id, "/stream"]));
        r.accept = Some("text/event-stream".into());
        if !self.last_id.is_empty() {
            r.headers
                .push(("Last-Event-ID".into(), self.last_id.clone()));
        }
        let cancel = self.c.env.cancel.clone();
        let mut resp = tokio::select! {
            r = tokio::time::timeout(STREAM_IDLE_TIMEOUT, self.stream.stream(r)) => match r {
                Ok(r) => r?,
                Err(_) => return Err(crate::error::general(format!("no data for {}", crate::util::fmt_duration(STREAM_IDLE_TIMEOUT)))),
            },
            _ = cancel.cancelled() => return Err(CliError::Interrupted),
        };
        let mut parser = Parser::new();
        loop {
            let chunk = tokio::select! {
                c = tokio::time::timeout(STREAM_IDLE_TIMEOUT, resp.chunk()) => c,
                _ = cancel.cancelled() => return Err(CliError::Interrupted),
            };
            let bytes = match chunk {
                Err(_) => {
                    return Err(crate::error::general(format!(
                        "no data for {}",
                        crate::util::fmt_duration(STREAM_IDLE_TIMEOUT)
                    )))
                }
                Ok(Err(e)) => return Err(crate::error::general(root_cause(&e))),
                Ok(Ok(None)) => {
                    if parser.retry > 0 {
                        self.retry = parser.retry;
                    }
                    return Ok(false);
                }
                Ok(Ok(Some(b))) => b,
            };
            let events = parser.push(&bytes);
            if parser.retry > 0 {
                self.retry = parser.retry;
            }
            for ev in events {
                if !ev.id.is_empty() {
                    self.last_id = ev.id.clone();
                } else if !parser.last_event_id.is_empty() {
                    self.last_id = parser.last_event_id.clone();
                }
                match ev.kind.as_str() {
                    "reconnect" => return Ok(true),
                    "webhook" => self.handle(&ev).await,
                    _ => {}
                }
            }
        }
    }

    async fn handle(&self, ev: &Event) {
        let c = self.c;
        let f: Frame = match serde_json::from_str(&ev.data) {
            Ok(f) => f,
            Err(_) => {
                c.err(&format!(
                    "Skipping an event that is not valid JSON (stream id {}).\n",
                    ev.id
                ));
                return;
            }
        };
        let status = match &self.forward {
            Some(url) => Some(self.forward_event(url, &f).await),
            None => None,
        };
        if c.machine() {
            let mut rec = serde_json::Map::new();
            rec.insert(
                "time".into(),
                json!(c.now().format("%Y-%m-%dT%H:%M:%SZ").to_string()),
            );
            rec.insert("id".into(), json!(f.id));
            rec.insert("type".into(), json!(f.kind));
            if let Some(s) = &status {
                rec.insert("forward_status".into(), json!(s));
            }
            let body = serde_json::from_str::<Value>(&f.body)
                .unwrap_or_else(|_| Value::String(f.body.clone()));
            rec.insert("body".into(), body);
            let rec = sort_keys(Value::Object(rec));
            if c.format == Format::Json {
                c.out(&format!("{}\n", output::to_compact(&rec)));
            } else {
                c.out("---\n");
                c.out(&output::encode(c.format, &rec));
            }
            return;
        }
        let now = c
            .now()
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S");
        match &status {
            Some(s) => c.out(&format!("{now} {} {} -> {s}\n", f.kind, f.id)),
            None => c.out(&format!("{now} {} {}\n", f.kind, f.id)),
        }
        if self.print_body {
            let body = match serde_json::from_str::<Value>(&f.body) {
                Ok(_) => output::json_pretty(f.body.as_bytes())
                    .map(|s| s.trim_end().replace('\n', "\n  "))
                    .unwrap_or_else(|_| f.body.clone()),
                Err(_) => f.body.clone(),
            };
            c.out(&format!("  {body}\n"));
        }
    }

    async fn forward_event(&self, url: &str, f: &Frame) -> String {
        let mut req = self.fwd.post(url).body(f.body.clone());
        let mut has_type = false;
        for (k, v) in &f.headers {
            let lk = k.to_ascii_lowercase();
            if SKIP_FORWARD_HEADERS.contains(&lk.as_str()) {
                continue;
            }
            has_type |= lk == "content-type" && !v.is_empty();
            req = req.header(k.as_str(), v.as_str());
        }
        if !has_type {
            req = req.header("Content-Type", "application/json");
        }
        let cancel = self.c.env.cancel.clone();
        let resp = tokio::select! {
            r = req.send() => r,
            _ = cancel.cancelled() => return "error: context canceled".into(),
        };
        match resp {
            Ok(r) => {
                let code = r.status().as_u16();
                let _ = r.bytes().await;
                code.to_string()
            }
            Err(e) => format!("error: {}", root_cause(&e)),
        }
    }
}
