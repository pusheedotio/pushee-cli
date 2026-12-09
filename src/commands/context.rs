//! pushee context ...

use serde_json::{json, Value};

use crate::app::Ctx;
use crate::cli::ContextCmd;
use crate::config::{SECRET_REST_KEY, SECRET_TOKEN};
use crate::error::{general, usage, Result};
use crate::output::{nullable, sorted, str_of, Rows};

pub async fn run(c: &Ctx<'_>, cmd: ContextCmd) -> Result<()> {
    match cmd {
        ContextCmd::List => list(c),
        ContextCmd::Current => {
            let (name, src) = c.context_name();
            if c.machine() {
                c.encode(&sorted(vec![("name", json!(name)), ("source", json!(src))]));
            } else {
                c.out(&format!("{name}\n"));
            }
            Ok(())
        }
        ContextCmd::Use { name } => {
            if c.config()?.get(&name).is_none() {
                return Err(general(format!(
                    "context {name:?} does not exist; create it with `pushee context create {name}` or `pushee login --context {name}`"
                )));
            }
            c.update_config(|cfg| cfg.current_context = name.clone())?;
            c.out(&format!("Switched to context {name:?}.\n"));
            Ok(())
        }
        ContextCmd::Create { name, use_it, host } => {
            if c.config()?.get(&name).is_some() {
                return Err(general(format!("context {name:?} already exists")));
            }
            let host = host.unwrap_or_default();
            if !host.is_empty() && !(host.starts_with("https://") || host.starts_with("http://")) {
                return Err(usage(
                    "--host must be an http(s) URL, e.g. https://push.example.com",
                ));
            }
            c.update_config(|cfg| {
                cfg.ensure(&name).host = host.trim_end_matches('/').to_string();
                if use_it || cfg.current_context.is_empty() {
                    cfg.current_context = name.clone();
                }
            })?;
            c.out(&format!("Created context {name:?}.\n"));
            c.info(&format!("Log in with `pushee login --context {name}`."));
            Ok(())
        }
        ContextCmd::Delete { name, yes } => {
            if c.config()?.get(&name).is_none() {
                return Err(general(format!("context {name:?} does not exist")));
            }
            c.confirm(
                yes,
                &format!("Delete context {name:?} and its credentials?"),
            )?;
            let store = c.store()?;
            let _ = store.delete_secret(&name, SECRET_TOKEN);
            let _ = store.delete_secret(&name, SECRET_REST_KEY);
            c.update_config(|cfg| {
                cfg.contexts.remove(&name);
                if cfg.current_context == name {
                    cfg.current_context.clear();
                }
            })?;
            c.out(&format!("Deleted context {name:?}.\n"));
            Ok(())
        }
    }
}

fn list(c: &Ctx<'_>) -> Result<()> {
    let cfg = c.config()?;
    let (current, _) = c.context_name();
    let store = c.store()?;
    let mut items: Vec<Value> = vec![];
    let mut t = Rows::new(&["CURRENT", "NAME", "USER", "PROJECT", "AUTH"]);
    for (name, ctx) in &cfg.contexts {
        let tok = store.get_secret(name, SECRET_TOKEN).is_some();
        let key = store.get_secret(name, SECRET_REST_KEY).is_some();
        let auth = match (tok, key) {
            (true, true) => "token+rest key",
            (true, false) => "token",
            (false, true) => "rest key",
            _ => "-",
        };
        let mark = if *name == current { "*" } else { "" };
        t.add(vec![
            mark.into(),
            name.clone(),
            str_of(Some(&json!(ctx.user_email))),
            str_of(Some(&json!(ctx.project_name))),
            auth.into(),
        ]);
        items.push(sorted(vec![
            ("name", json!(name)),
            ("current", json!(*name == current)),
            ("user_email", nullable(&ctx.user_email)),
            ("project_id", nullable(&ctx.project_id)),
            ("project_name", nullable(&ctx.project_name)),
            ("logged_in", json!(tok)),
            ("has_rest_key", json!(key)),
        ]));
    }
    if c.machine() {
        c.encode(&json!({ "data": items }));
        return Ok(());
    }
    if t.rows.is_empty() {
        c.info("No contexts yet. Run `pushee login` or `pushee context create <name>`.");
        return Ok(());
    }
    c.out(&t.render());
    Ok(())
}
