//! pushee notifications list | get | cancel | watch

use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::{decode, p, page_query, rest_call};
use crate::api::{Client, Request};
use crate::app::Ctx;
use crate::cli::NotificationsCmd;
use crate::error::{exitf, Result, EXIT_FAILED, EXIT_GENERAL};
use crate::output::{date, get, s, str_of, truncate};
use crate::util::fmt_duration;

pub const HEADERS: &[&str] = &[
    "ID",
    "STATUS",
    "TITLE",
    "TARGET",
    "RECIPIENTS",
    "SENT",
    "FAILED",
    "OPENED",
    "CREATED",
];

pub fn row(it: &Value) -> Vec<String> {
    vec![
        s(it, "id"),
        s(it, "status"),
        truncate(&s(it, "title"), 40),
        s(it, "targeting.type"),
        s(it, "recipient_count"),
        s(it, "sent_count"),
        s(it, "failed_count"),
        s(it, "opened_count"),
        date(get(it, "created_at")),
    ]
}

pub async fn run(c: &Ctx<'_>, cmd: NotificationsCmd) -> Result<()> {
    match cmd {
        NotificationsCmd::List { page, status } => {
            let mut q = page_query(page.limit, &page.cursor);
            super::add_query(&mut q, "status", &status);
            let raw = rest_call(c, Method::GET, "/notifications", q, None).await?;
            c.render_list(&raw, HEADERS, row)
        }
        NotificationsCmd::Get { id } => {
            let raw =
                rest_call(c, Method::GET, &p(&["/notifications/", &id]), vec![], None).await?;
            c.render_object(&raw)
        }
        NotificationsCmd::Cancel { id, yes } => {
            c.confirm(yes, &format!("Cancel notification {id}?"))?;
            let raw = rest_call(
                c,
                Method::POST,
                &p(&["/notifications/", &id, "/cancel"]),
                vec![],
                None,
            )
            .await?;
            c.done(&raw, &format!("Notification {id} cancelled."))
        }
        NotificationsCmd::Watch {
            id,
            interval,
            max_wait,
        } => {
            let client = c.rest()?;
            watch(c, &client, &id, interval, max_wait).await
        }
    }
}

fn is_final(status: &str) -> bool {
    matches!(status, "sent" | "failed" | "cancelled")
}

pub fn progress_line(v: &Value) -> String {
    let mut parts = vec![format!("status={}", s(v, "status"))];
    for (name, key) in [
        ("recipients", "recipient_count"),
        ("sent", "sent_count"),
        ("failed", "failed_count"),
        ("received", "received_count"),
        ("opened", "opened_count"),
        ("clicked", "clicked_count"),
    ] {
        parts.push(format!("{name}={}", s(v, key)));
    }
    if let Some(ec) = get(v, "error_code").filter(|e| !e.is_null()) {
        parts.push(format!("error={}", str_of(Some(ec))));
    }
    parts.join(" ")
}

/// Polls a notification until it reaches a final status. Progress goes to
/// stdout in table mode (stderr for json/yaml); on a terminal it is one
/// updating line, otherwise one line per change.
pub async fn watch(
    c: &Ctx<'_>,
    client: &Client,
    id: &str,
    interval: Duration,
    max_wait: Duration,
) -> Result<()> {
    let interval = if interval.is_zero() {
        Duration::from_secs(2)
    } else {
        interval
    };
    let machine = c.machine();
    let tty = if machine {
        c.stderr_tty()
    } else {
        c.stdout_tty()
    };
    let w = |s: &str| if machine { c.err(s) } else { c.out(s) };
    let quiet = c.g.quiet;
    let start = c.now();
    let mut last = String::new();
    let (raw, v) = loop {
        let resp = match client.send(Request::get(p(&["/notifications/", id]))).await {
            Ok(r) => r,
            Err(e) => {
                if tty && !last.is_empty() {
                    w("\n");
                }
                return Err(e);
            }
        };
        let v = decode(&resp.body);
        let line = progress_line(&v);
        if !quiet {
            if tty {
                w(&format!("\r\x1b[K{id} {line}"));
            } else if line != last {
                w(&format!(
                    "{} {id} {line}\n",
                    c.now().format("%Y-%m-%dT%H:%M:%SZ")
                ));
            }
        }
        last = line;
        let status = s(&v, "status");
        if is_final(&status) {
            if tty && !quiet {
                w("\n");
            }
            break (resp.body, v);
        }
        if !max_wait.is_zero() && (c.now() - start).to_std().unwrap_or_default() >= max_wait {
            if tty && !quiet {
                w("\n");
            }
            return Err(exitf(
                EXIT_GENERAL,
                format!(
                    "notification {id} is still {status} after {}",
                    fmt_duration(max_wait)
                ),
            ));
        }
        if let Err(e) = c.sleep(interval).await {
            if tty && !quiet {
                w("\n");
            }
            return Err(e);
        }
    };
    let status = s(&v, "status");
    if machine {
        c.render_raw(&raw)?;
    } else {
        let mut msg = format!(
            "Notification {id} {status}: {} recipients, {} sent, {} failed",
            s(&v, "recipient_count"),
            s(&v, "sent_count"),
            s(&v, "failed_count")
        );
        if let Some(ec) = get(&v, "error_code").filter(|e| !e.is_null()) {
            msg.push_str(&format!(" ({})", str_of(Some(ec))));
        }
        c.out(&format!("{msg}.\n"));
    }
    if status == "failed" {
        return Err(exitf(
            EXIT_FAILED,
            format!("notification {id} failed ({})", s(&v, "error_code")),
        ));
    }
    Ok(())
}
