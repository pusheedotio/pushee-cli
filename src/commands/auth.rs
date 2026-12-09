//! login (device authorization), logout, whoami.

use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use super::{call, decode};
use crate::app::Ctx;
use crate::config::{SECRET_REST_KEY, SECRET_TOKEN};
use crate::error::{exitf, general, CliError, Result, EXIT_AUTH, EXIT_GENERAL, EXIT_SERVER};
use crate::output::{self, s, sorted};

fn st(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn int(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64()).unwrap_or(0)
}

pub async fn login(c: &Ctx<'_>, no_browser: bool) -> Result<()> {
    let (ctx_name, _) = c.context_name();
    let anon = c.client("");
    let host = if c.env.hostname.is_empty() {
        "unknown host".to_string()
    } else {
        c.env.hostname.clone()
    };
    let client_name: String = format!("pushee-cli on {host}").chars().take(100).collect();
    let raw = call(
        &anon,
        Method::POST,
        "/cli/device/code",
        vec![],
        Some(json!({"client_name": client_name})),
    )
    .await?;
    let dc = decode(&raw);
    let device_code = st(&dc, "device_code");
    if device_code.is_empty() {
        return Err(exitf(EXIT_SERVER, "unexpected answer: no device code"));
    }
    let mut link = st(&dc, "verification_uri_complete");
    if link.is_empty() {
        link = st(&dc, "verification_uri");
    }
    c.err(&format!(
        "To log in, open this page and confirm the code:\n\n  {link}\n\n  Code: {}\n\n",
        st(&dc, "user_code")
    ));
    match &c.env.open_browser {
        Some(open) if !no_browser && c.stdout_tty() && c.stdin_tty() => {
            if open(&link) {
                c.err("Opened your browser. Waiting for approval...\n");
            } else {
                c.err(
                    "Could not open a browser; open the page yourself. Waiting for approval...\n",
                );
            }
        }
        _ => c.err("Waiting for approval...\n"),
    }

    let tok = poll_device_token(
        c,
        &anon,
        &device_code,
        int(&dc, "interval"),
        int(&dc, "expires_in"),
    )
    .await?;
    let access = st(&tok, "access_token");
    let store = c.store()?;

    // A previous token of this context: revoke it (its CLI keys go with it).
    let mut clear_key = false;
    if let Some((old, _)) = c.token() {
        if old != access {
            let _ = call(&c.client(&old), Method::DELETE, "/cli/token", vec![], None).await;
            let _ = store.delete_secret(&ctx_name, SECRET_REST_KEY);
            clear_key = true;
        }
    }
    let where_ = store
        .set_secret(&ctx_name, SECRET_TOKEN, &access)
        .map_err(|e| general(format!("could not store the token: {e}")))?;
    let user_name = s(&tok, "user.name");
    let user_email = s(&tok, "user.email");
    let user_name = if user_name == "-" {
        String::new()
    } else {
        user_name
    };
    let user_email = if user_email == "-" {
        String::new()
    } else {
        user_email
    };
    let mut project_id = String::new();
    c.update_config(|cfg| {
        let ctx = cfg.ensure(&ctx_name);
        if clear_key {
            ctx.key_id.clear();
        }
        if !ctx.user_email.is_empty() && ctx.user_email != user_email {
            ctx.project_id.clear();
            ctx.project_name.clear();
            ctx.key_id.clear();
            let _ = store.delete_secret(&ctx_name, SECRET_REST_KEY);
        }
        ctx.user_name = user_name.clone();
        ctx.user_email = user_email.clone();
        project_id = ctx.project_id.clone();
        if cfg.current_context.is_empty() {
            cfg.current_context = ctx_name.clone();
        }
    })?;

    // Keep the selected project: mint a key for it with the new token.
    let mut reselected = false;
    if !project_id.is_empty() {
        match super::projects::mint_project_key(c, &c.client(&access), &ctx_name, &project_id).await
        {
            Ok(_) => reselected = true,
            Err(_) => c.update_config(|cfg| {
                let ctx = cfg.ensure(&ctx_name);
                ctx.project_id.clear();
                ctx.project_name.clear();
                ctx.key_id.clear();
            })?,
        }
    }

    if c.machine() {
        let user = output::get(&tok, "user").cloned().unwrap_or(Value::Null);
        c.encode(&sorted(vec![
            ("context", json!(ctx_name)),
            (
                "user",
                sorted(vec![
                    ("id", user.get("id").cloned().unwrap_or(Value::Null)),
                    ("name", json!(user_name)),
                    ("email", json!(user_email)),
                ]),
            ),
            ("expires_at", output::nullable(&st(&tok, "expires_at"))),
            ("stored_in", json!(where_)),
        ]));
        return Ok(());
    }
    c.out(&format!(
        "Logged in as {user_name} <{user_email}> (context {ctx_name:?}).\n"
    ));
    let label = if where_ == "file" {
        format!("credentials file {}", store.credentials_path().display())
    } else {
        where_
    };
    c.info(&format!("Token stored in the {label}."));
    if reselected {
        let name = c
            .current_context()
            .map(|x| x.project_name)
            .unwrap_or_default();
        c.info(&format!("Project {name} is still selected."));
    } else {
        c.info("Next: `pushee projects list`, then `pushee projects use <project>`.");
    }
    Ok(())
}

async fn poll_device_token(
    c: &Ctx<'_>,
    anon: &crate::api::Client,
    device_code: &str,
    interval: i64,
    expires: i64,
) -> Result<Value> {
    let mut interval = if interval <= 0 {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(interval as u64)
    };
    let expires = if expires <= 0 { 600 } else { expires };
    let deadline = c.now() + chrono::Duration::seconds(expires);
    let mut transient = 0;
    let mut wait = interval;
    loop {
        c.sleep(wait).await?;
        wait = interval;
        if c.now() > deadline {
            return Err(exitf(
                EXIT_GENERAL,
                "the code expired before it was approved; run `pushee login` again",
            ));
        }
        let res = call(
            anon,
            Method::POST,
            "/cli/device/token",
            vec![],
            Some(json!({"device_code": device_code})),
        )
        .await;
        let e = match res {
            Ok(raw) => {
                let tok = decode(&raw);
                if st(&tok, "access_token").is_empty() {
                    return Err(exitf(EXIT_SERVER, "unexpected answer: no access token"));
                }
                return Ok(tok);
            }
            Err(CliError::Api(e)) => e,
            Err(e) => return Err(e),
        };
        if e.status == 400 {
            match e.code.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    interval += Duration::from_secs(5);
                    wait = interval;
                    continue;
                }
                "access_denied" => {
                    return Err(exitf(EXIT_AUTH, "the login was denied in the browser"))
                }
                "expired_token" => {
                    return Err(exitf(
                        EXIT_GENERAL,
                        "the code expired before it was approved; run `pushee login` again",
                    ))
                }
                "invalid_grant" => {
                    return Err(exitf(
                        EXIT_AUTH,
                        "the device code is not valid (already used?); run `pushee login` again",
                    ))
                }
                _ => return Err(e.into()),
            }
        }
        if e.status == 429 {
            if e.retry_after > wait {
                wait = e.retry_after;
            }
            continue;
        }
        if e.is_network() || e.status >= 500 {
            transient += 1;
            if transient > 5 {
                return Err(e.into());
            }
            continue;
        }
        return Err(e.into());
    }
}

pub async fn logout(c: &Ctx<'_>) -> Result<()> {
    let (ctx_name, _) = c.context_name();
    let store = c.store()?;
    let tok = c.token();
    let key = store.get_secret(&ctx_name, SECRET_REST_KEY);
    if tok.is_none() && key.is_none() {
        c.out(&format!("Not logged in (context {ctx_name:?}).\n"));
        return Ok(());
    }
    if let Some((t, _)) = tok {
        match call(&c.client(&t), Method::DELETE, "/cli/token", vec![], None).await {
            Ok(_) => {}
            Err(CliError::Api(e)) if e.status != 401 => c.err(&format!(
                "Warning: could not revoke the token on the server ({e}). Revoke it in the dashboard under Profile > Devices.\n"
            )),
            Err(CliError::Api(_)) => {}
            Err(e) => return Err(e),
        }
    }
    let _ = store.delete_secret(&ctx_name, SECRET_TOKEN);
    let _ = store.delete_secret(&ctx_name, SECRET_REST_KEY);
    if c.config()?.get(&ctx_name).is_some() {
        c.update_config(|cfg| {
            let ctx = cfg.ensure(&ctx_name);
            let host = std::mem::take(&mut ctx.host);
            *ctx = Default::default();
            ctx.host = host;
        })?;
    }
    c.out(&format!("Logged out of context {ctx_name:?}.\n"));
    Ok(())
}

pub async fn whoami(c: &Ctx<'_>) -> Result<()> {
    let (ctx_name, _) = c.context_name();
    let ctx = c.current_context();
    let key = c.rest_key();
    let explicit_key = c.g.api_key.as_deref().is_some_and(|k| !k.is_empty())
        || !c.getenv("PUSHEE_API_KEY").is_empty();
    if let Some((tok, _)) = c.token() {
        if !explicit_key {
            let raw = call(&c.client(&tok), Method::GET, "/cli/user", vec![], None).await?;
            return c.render(&raw, |v| {
                let project = match &ctx {
                    Some(x) if !x.project_id.is_empty() => {
                        format!("{} ({})", x.project_name, x.project_id)
                    }
                    _ => "-".into(),
                };
                Ok(output::kv(&[
                    (
                        "User".into(),
                        format!("{} <{}>", s(v, "name"), s(v, "email")),
                    ),
                    ("Token".into(), s(v, "token.name")),
                    ("Token expires".into(), s(v, "token.expires_at")),
                    ("Context".into(), ctx_name.clone()),
                    ("Project".into(), project),
                ]))
            });
        }
    }
    let Some((key, src)) = key else {
        return Err(exitf(
            EXIT_AUTH,
            format!("not logged in (context {ctx_name:?}). Run `pushee login`, or pass --api-key"),
        ));
    };
    let raw = call(&c.client(&key), Method::GET, "/ping", vec![], None).await?;
    c.render(&raw, |v| {
        Ok(output::kv(&[
            ("Authenticated".into(), format!("REST key ({src})")),
            ("Project".into(), s(v, "project")),
            ("Context".into(), ctx_name.clone()),
        ]))
    })
}
