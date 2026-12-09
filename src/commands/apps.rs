//! pushee apps list | apps credentials check

use reqwest::Method;
use serde_json::{json, Value};

use super::{call, decode, p, rest_call};
use crate::app::Ctx;
use crate::cli::{AppsCmd, CredentialsCmd};
use crate::error::{exitf, CliError, Result, EXIT_GENERAL, EXIT_NOT_FOUND};
use crate::output::{date, get, ordered, s, Rows};

/// One app of /cli/apps.
pub struct AppInfo {
    pub id: String,
    pub platform: String,
    pub identifier: String,
    pub has_credentials: bool,
    pub verified_at: Option<String>,
    pub error: Option<String>,
}

pub fn app_info(v: &Value) -> AppInfo {
    let st = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    AppInfo {
        id: st("id").unwrap_or_default(),
        platform: st("platform").unwrap_or_default(),
        identifier: st("identifier").unwrap_or_default(),
        has_credentials: v.get("hasCredentials") == Some(&Value::Bool(true)),
        verified_at: st("credentialsVerifiedAt"),
        error: st("credentialsError"),
    }
}

pub async fn run(c: &Ctx<'_>, cmd: AppsCmd) -> Result<()> {
    match cmd {
        AppsCmd::List => {
            let raw = rest_call(c, Method::GET, "/cli/apps", vec![], None).await?;
            c.render_list(
                &raw,
                &[
                    "ID",
                    "PLATFORM",
                    "IDENTIFIER",
                    "CREDENTIALS",
                    "VERIFIED",
                    "ERROR",
                ],
                |it| {
                    vec![
                        s(it, "id"),
                        s(it, "platform"),
                        s(it, "identifier"),
                        s(it, "hasCredentials"),
                        date(get(it, "credentialsVerifiedAt")),
                        s(it, "credentialsError"),
                    ]
                },
            )
        }
        AppsCmd::Credentials {
            cmd: CredentialsCmd::Check { app },
        } => check(c, app.filter(|a| !a.is_empty())).await,
    }
}

async fn check(c: &Ctx<'_>, only: Option<String>) -> Result<()> {
    let client = c.rest()?;
    let raw = call(&client, Method::GET, "/cli/apps", vec![], None).await?;
    let apps: Vec<AppInfo> = crate::output::list(&decode(&raw))
        .iter()
        .map(app_info)
        .collect();
    let mut results: Vec<(String, &str, String)> = vec![];
    let mut failed = false;
    let mut found = false;
    for a in &apps {
        if only.as_ref().is_some_and(|o| *o != a.id) {
            continue;
        }
        found = true;
        let label = format!("{} {} ({})", a.platform, a.identifier, a.id);
        if !a.has_credentials {
            results.push((label, "missing", "no credentials uploaded".into()));
            failed = true;
            continue;
        }
        let vr = match call(
            &client,
            Method::POST,
            &p(&["/cli/apps/", &a.id, "/verify"]),
            vec![],
            None,
        )
        .await
        {
            Ok(vr) => vr,
            Err(CliError::Api(e)) if matches!(e.status, 409 | 503 | 429) => {
                let mut msg = e.message.clone();
                if !e.code.is_empty() {
                    msg.push_str(&format!(" ({})", e.code));
                }
                results.push((label, "inconclusive", msg));
                continue;
            }
            Err(e) => return Err(e),
        };
        let after = app_info(&decode(&vr));
        if let Some(err) = after.error.filter(|e| !e.is_empty()) {
            results.push((label, "invalid", err));
            failed = true;
            continue;
        }
        let mut detail = "accepted by the provider".to_string();
        if let Some(at) = after.verified_at {
            detail.push_str(&format!(" at {at}"));
        }
        results.push((label, "ok", detail));
    }
    if only.is_some() && !found {
        return Err(exitf(
            EXIT_NOT_FOUND,
            format!("no app {:?} in this project", only.unwrap_or_default()),
        ));
    }
    if c.machine() {
        let data: Vec<Value> = results
            .iter()
            .map(|(a, st, d)| {
                ordered(vec![
                    ("app", json!(a)),
                    ("status", json!(st)),
                    ("detail", json!(d)),
                ])
            })
            .collect();
        c.encode(&json!({ "data": data }));
    } else if results.is_empty() {
        c.info("The project has no apps.");
    } else {
        let mut t = Rows::new(&["APP", "STATUS", "DETAIL"]);
        for (a, st, d) in &results {
            t.add(vec![a.clone(), st.to_string(), d.clone()]);
        }
        c.out(&t.render());
    }
    if failed {
        return Err(CliError::Silent(EXIT_GENERAL));
    }
    Ok(())
}
