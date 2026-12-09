//! pushee imports onesignal | get | watch | errors

use std::time::Duration;

use reqwest::multipart::{Form, Part};
use reqwest::Method;
use serde_json::Value;

use super::{decode, opt, p, rest_call};
use crate::api::{Body, Client, Request};
use crate::app::Ctx;
use crate::cli::ImportsCmd;
use crate::error::{exitf, general, usage, Result, EXIT_FAILED};
use crate::output::{get, s};

pub async fn run(c: &Ctx<'_>, cmd: ImportsCmd) -> Result<()> {
    match cmd {
        ImportsCmd::Onesignal {
            file,
            platform,
            app_identifier,
            no_wait,
            interval,
        } => {
            let (Some(platform), Some(app)) = (opt(&platform), opt(&app_identifier)) else {
                return Err(usage("--platform and --app-identifier are required"));
            };
            let raw = upload(c, &file, platform, app).await?;
            let v = decode(&raw);
            let id = s(&v, "id");
            if no_wait {
                return c.render(&raw, |v| {
                    c.out(&format!(
                        "Import {id} queued ({} rows).\n",
                        s(v, "total_rows")
                    ));
                    c.info(&format!("Follow it with `pushee imports get {id}`."));
                    Ok(String::new())
                });
            }
            c.info(&format!(
                "Import {id} queued ({} rows).",
                s(&v, "total_rows")
            ));
            let client = c.rest()?;
            watch(c, &client, &id, interval).await
        }
        ImportsCmd::Get { id } => {
            let raw = rest_call(c, Method::GET, &p(&["/imports/", &id]), vec![], None).await?;
            c.render_object(&raw)
        }
        ImportsCmd::Watch { id, interval } => {
            let client = c.rest()?;
            watch(c, &client, &id, interval).await
        }
        ImportsCmd::Errors { id, out } => {
            let client = c.rest()?;
            let mut r = Request::get(p(&["/imports/", &id, "/errors"]));
            r.accept = Some("text/csv".into());
            let resp = client.send(r).await?;
            if let Some(path) = opt(&out) {
                std::fs::write(path, &resp.body)
                    .map_err(|e| general(format!("open {path}: {e}")))?;
                c.info(&format!("Wrote {path}."));
                return Ok(());
            }
            c.out(&String::from_utf8_lossy(&resp.body));
            Ok(())
        }
    }
}

/// Uploads the CSV as multipart/form-data.
async fn upload(c: &Ctx<'_>, path: &str, platform: &str, app: &str) -> Result<Vec<u8>> {
    let data = std::fs::read(path).map_err(|e| general(format!("open {path}: {e}")))?;
    c.rest()?; // the "no REST key" error
    let key = c.rest_key().map(|k| k.0).unwrap_or_default();
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let part = Part::bytes(data)
        .file_name(name)
        .mime_str("application/octet-stream")
        .map_err(|e| general(e.to_string()))?;
    let form = Form::new()
        .text("platform", platform.to_string())
        .text("app_identifier", app.to_string())
        .part("file", part);
    // Uploads of up to 50 MiB get more time than ordinary requests.
    let timeout = c.g.timeout.max(Duration::from_secs(600));
    let client = c.client_with(&key, timeout);
    let mut r = Request::new(Method::POST, "/imports");
    r.body = Body::Form(form);
    Ok(client.send(r).await?.body)
}

fn line(v: &Value) -> String {
    format!(
        "status={} rows={}/{} imported={} existing={} reported={}",
        s(v, "status"),
        s(v, "processed_rows"),
        s(v, "total_rows"),
        s(v, "imported"),
        s(v, "existing"),
        s(v, "reported")
    )
}

async fn watch(c: &Ctx<'_>, client: &Client, id: &str, interval: Duration) -> Result<()> {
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
    let mut last = String::new();
    let (raw, v) = loop {
        let resp = client.send(Request::get(p(&["/imports/", id]))).await?;
        let v = decode(&resp.body);
        let l = line(&v);
        if !quiet {
            if tty {
                w(&format!("\r\x1b[K{id} {l}"));
            } else if l != last {
                w(&format!(
                    "{} {id} {l}\n",
                    c.now().format("%Y-%m-%dT%H:%M:%SZ")
                ));
            }
        }
        last = l;
        if matches!(s(&v, "status").as_str(), "completed" | "failed") {
            if tty && !quiet {
                w("\n");
            }
            break (resp.body, v);
        }
        if let Err(e) = c.sleep(interval).await {
            if tty && !quiet {
                w("\n");
            }
            return Err(e);
        }
    };
    if machine {
        c.render_raw(&raw)?;
    } else {
        c.out(&format!(
            "Import {id} {}: {} imported, {} existing, {} reported ({} opted out).\n",
            s(&v, "status"),
            s(&v, "imported"),
            s(&v, "existing"),
            s(&v, "reported"),
            s(&v, "opted_out")
        ));
        if get(&v, "limit_reached") == Some(&Value::Bool(true)) {
            c.info("The plan's subscriber limit stopped new devices; import the file again after an upgrade.");
        }
        let reported = s(&v, "reported");
        if reported != "0" && reported != "-" {
            c.info(&format!(
                "See the rows that were not imported with `pushee imports errors {id}`."
            ));
        }
    }
    if s(&v, "status") == "failed" {
        return Err(exitf(
            EXIT_FAILED,
            format!("import {id} failed: {}", s(&v, "failure_message")),
        ));
    }
    Ok(())
}
