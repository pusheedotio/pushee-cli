//! pushee doctor: a checklist of connection, credentials and app credentials.

use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::Method;
use serde_json::{json, Value};

use super::{call, decode, rest_call};
use crate::api::root_cause;
use crate::app::Ctx;
use crate::error::{CliError, Result, EXIT_GENERAL};
use crate::output::{get, ordered, s, sorted, str_of, Rows};
use crate::util::{fmt_duration, fmt_signed, round};

struct Checks(Vec<(String, &'static str, String)>);

impl Checks {
    fn add(&mut self, name: &str, status: &'static str, detail: impl Into<String>) {
        self.0.push((name.to_string(), status, detail.into()));
    }
}

pub async fn run(c: &Ctx<'_>) -> Result<()> {
    let mut checks = Checks(vec![]);
    let (ctx_name, ctx_src) = c.context_name();
    let base = c.base_url();
    checks.add("context", "ok", format!("{ctx_name} (from {ctx_src})"));

    let (key, key_src) = c.rest_key().unwrap_or_default();
    let (tok, tok_src) = c.token().unwrap_or_default();

    // Reachability, TLS and clock, with a plain request to /api/v1/ping.
    let mut ping_status = 0u16;
    let mut ping_body = Value::Null;
    let mut reachable = false;
    let hc = c.http_client(c.g.timeout);
    let url = format!("{base}/api/v1/ping");
    let mut req = hc
        .get(&url)
        .header("Accept", "application/json")
        .header("User-Agent", c.env.user_agent());
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let start = c.now();
    let cancel = c.env.cancel.clone();
    let resp = tokio::select! {
        r = req.send() => r,
        _ = cancel.cancelled() => return Err(CliError::Interrupted),
    };
    match resp {
        Err(e) => checks.add("reachable", "fail", format!("{url:?}: {}", root_cause(&e))),
        Ok(resp) => {
            reachable = true;
            ping_status = resp.status().as_u16();
            let elapsed = (c.now() - start).to_std().unwrap_or_default();
            checks.add(
                "reachable",
                "ok",
                format!(
                    "HTTP {ping_status} in {}",
                    fmt_duration(round(elapsed, Duration::from_millis(1)))
                ),
            );
            if let Some(not_after) = peer_not_after(&resp) {
                let days = (not_after - c.now()).num_hours() / 24;
                let status = if days < 14 { "warn" } else { "ok" };
                checks.add(
                    "TLS",
                    status,
                    format!(
                        "certificate valid until {} ({days} days)",
                        not_after.format("%Y-%m-%d")
                    ),
                );
            }
            let date = resp
                .headers()
                .get("Date")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| DateTime::parse_from_rfc2822(v).ok());
            let body = resp.bytes().await.unwrap_or_default();
            ping_body = decode(&body[..body.len().min(64 << 10)]);
            match date {
                Some(d) => {
                    let skew = (c.now() - d.with_timezone(&Utc))
                        .num_nanoseconds()
                        .unwrap_or(i64::MAX) as i128;
                    let rounded = fmt_signed(round_signed(skew, 1_000_000_000));
                    let abs = skew.unsigned_abs();
                    if abs <= 60_000_000_000 {
                        checks.add("clock", "ok", format!("skew {rounded}"));
                    } else if abs <= 300_000_000_000 {
                        checks.add(
                            "clock",
                            "warn",
                            format!("this computer's clock is off by {rounded}"),
                        );
                    } else {
                        checks.add(
                            "clock",
                            "fail",
                            format!("this computer's clock is off by {rounded}: webhook signature checks and token expiry will misbehave"),
                        );
                    }
                }
                None => checks.add("clock", "skip", "the server sent no Date header"),
            }
        }
    }

    // Credentials.
    if !tok.is_empty() {
        checks.add(
            "login",
            "ok",
            format!("personal token stored in the {tok_src}"),
        );
    } else if !key.is_empty() {
        checks.add(
            "login",
            "skip",
            "not logged in (a REST key is enough for most commands)",
        );
    } else {
        checks.add(
            "login",
            "fail",
            "no credentials: run `pushee login`, or pass --api-key / PUSHEE_API_KEY",
        );
    }
    if !key.is_empty() {
        checks.add("REST key", "ok", format!("from {key_src}"));
    } else if !tok.is_empty() {
        checks.add(
            "REST key",
            "warn",
            "no project selected: run `pushee projects use <project>`",
        );
    }

    if reachable && !tok.is_empty() {
        match call(&c.client(&tok), Method::GET, "/cli/user", vec![], None).await {
            Err(CliError::Interrupted) => return Err(CliError::Interrupted),
            Err(e) => checks.add(
                "token accepted",
                "fail",
                auth_hint(&e, "run `pushee login`"),
            ),
            Ok(raw) => {
                let v = decode(&raw);
                checks.add(
                    "token accepted",
                    "ok",
                    format!("{} <{}>", s(&v, "name"), s(&v, "email")),
                );
            }
        }
    }
    let mut rest_ok = false;
    if reachable && !key.is_empty() {
        match ping_status {
            200 => {
                rest_ok = true;
                let project = s(&ping_body, "project");
                let selected = c.current_context().map(|x| x.project_id).unwrap_or_default();
                if !selected.is_empty() && selected != project && key_src != "--api-key" && key_src != "PUSHEE_API_KEY" {
                    checks.add("REST key accepted", "warn", format!("project {project}, but the context selected {selected}"));
                } else {
                    checks.add("REST key accepted", "ok", format!("project {project}"));
                }
                let sc = key_scopes(&ping_body);
                if sc == "none" {
                    checks.add("REST key scopes", "warn", "the key has no scopes: every route except /ping answers 403");
                } else {
                    checks.add("REST key scopes", "ok", sc);
                }
            }
            401 | 403 => checks.add(
                "REST key accepted",
                "fail",
                format!("the key was rejected (HTTP {ping_status}): select the project again or check the key"),
            ),
            _ => checks.add("REST key accepted", "fail", format!("HTTP {ping_status} from /api/v1/ping")),
        }
    }

    // Apps and their push credentials.
    if rest_ok {
        match rest_call(c, Method::GET, "/cli/apps", vec![], None).await {
            Err(CliError::Interrupted) => return Err(CliError::Interrupted),
            Err(e) => checks.add(
                "apps",
                "warn",
                format!("cannot list apps: {}", auth_hint(&e, "")),
            ),
            Ok(raw) => {
                let apps: Vec<_> = match get(&decode(&raw), "data") {
                    Some(Value::Array(a)) => a.iter().map(super::apps::app_info).collect(),
                    _ => vec![],
                };
                if apps.is_empty() {
                    checks.add("apps", "warn", "the project has no apps yet");
                }
                for a in apps {
                    let name = format!("app {} {}", a.platform, a.identifier);
                    match (&a.error, &a.verified_at) {
                        _ if !a.has_credentials => {
                            checks.add(&name, "fail", "no push credentials uploaded")
                        }
                        (Some(e), _) if !e.is_empty() => {
                            checks.add(&name, "fail", format!("credentials rejected: {e}"))
                        }
                        (_, None) => checks.add(
                            &name,
                            "warn",
                            "credentials never verified: run `pushee apps credentials check`",
                        ),
                        (_, Some(at)) => {
                            checks.add(&name, "ok", format!("credentials verified {at}"))
                        }
                    }
                }
            }
        }
    }

    let failed = checks.0.iter().any(|ch| ch.1 == "fail");
    if c.machine() {
        let list: Vec<Value> = checks
            .0
            .iter()
            .map(|(n, st, d)| {
                ordered(vec![
                    ("name", json!(n)),
                    ("status", json!(st)),
                    ("detail", json!(d)),
                ])
            })
            .collect();
        c.encode(&sorted(vec![
            ("ok", json!(!failed)),
            ("checks", Value::Array(list)),
        ]));
    } else {
        let mut t = Rows::new(&[]);
        for (n, st, d) in &checks.0 {
            let mark = match *st {
                "ok" => c.color("green", "[ ok ]"),
                "warn" => c.color("yellow", "[warn]"),
                "fail" => c.color("red", "[FAIL]"),
                _ => c.color("dim", "[skip]"),
            };
            t.add(vec![mark, n.clone(), d.clone()]);
        }
        c.out(&t.render());
    }
    if failed {
        return Err(CliError::Silent(EXIT_GENERAL));
    }
    Ok(())
}

/// Rounds signed nanoseconds half away from zero, like Go's Duration.Round.
fn round_signed(n: i128, unit: i128) -> i128 {
    let r = (n.abs() + unit / 2) / unit * unit;
    if n < 0 {
        -r
    } else {
        r
    }
}

/// The expiry of the server's leaf certificate (https only).
fn peer_not_after(resp: &reqwest::Response) -> Option<DateTime<Utc>> {
    let info = resp.extensions().get::<reqwest::tls::TlsInfo>()?;
    let der = info.peer_certificate()?;
    let (_, cert) = x509_parser::parse_x509_certificate(der).ok()?;
    DateTime::from_timestamp(cert.validity().not_after.timestamp(), 0)
}

/// Describes the "scopes" field of /ping (null or missing: every scope).
fn key_scopes(v: &Value) -> String {
    match get(v, "scopes") {
        Some(Value::Array(a)) if a.is_empty() => "none".into(),
        Some(l @ Value::Array(_)) => str_of(Some(l)),
        _ => "all (full access)".into(),
    }
}

fn auth_hint(err: &CliError, hint: &str) -> String {
    if let CliError::Api(e) = err {
        if (e.status == 401 || e.status == 403) && !hint.is_empty() {
            return format!("{err}: {hint}");
        }
    }
    err.to_string()
}
