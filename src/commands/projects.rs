//! pushee projects list|use

use reqwest::Method;
use serde_json::{json, Value};

use super::{call, decode, p};
use crate::api::Client;
use crate::app::Ctx;
use crate::cli::ProjectsCmd;
use crate::config::SECRET_REST_KEY;
use crate::error::{
    exitf, general, usage, CliError, Result, EXIT_AUTH, EXIT_NOT_FOUND, EXIT_SERVER,
};
use crate::output::{s, sorted};

pub async fn run(c: &Ctx<'_>, cmd: ProjectsCmd) -> Result<()> {
    match cmd {
        ProjectsCmd::List => {
            let client = c.personal()?;
            let raw = call(&client, Method::GET, "/cli/projects", vec![], None).await?;
            let current = c
                .current_context()
                .map(|x| x.project_id)
                .unwrap_or_default();
            c.render_list(
                &raw,
                &["CURRENT", "ID", "NAME", "ORGANIZATION", "CAN MANAGE KEYS"],
                |it| {
                    let mark = if s(it, "id") == current { "*" } else { "" };
                    vec![
                        mark.into(),
                        s(it, "id"),
                        s(it, "name"),
                        s(it, "organization.name"),
                        s(it, "can_manage_keys"),
                    ]
                },
            )
        }
        ProjectsCmd::Use { project } => {
            let client = c.personal()?;
            let raw = call(&client, Method::GET, "/cli/projects", vec![], None).await?;
            let list = crate::output::list(&decode(&raw));
            let mut matches: Vec<&Value> = vec![];
            for pr in &list {
                let id = pr.get("id").and_then(|x| x.as_str()).unwrap_or("");
                let name = pr.get("name").and_then(|x| x.as_str()).unwrap_or("");
                if id == project {
                    matches = vec![pr];
                    break;
                }
                if name.to_lowercase() == project.to_lowercase() {
                    matches.push(pr);
                }
            }
            let pr = match matches.len() {
                0 => {
                    return Err(exitf(
                        EXIT_NOT_FOUND,
                        format!("no project {project:?}; see `pushee projects list`"),
                    ))
                }
                1 => matches[0],
                n => {
                    return Err(usage(format!(
                        "{n} projects are called {project:?}; use the id"
                    )))
                }
            };
            let id = pr
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let name = pr
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            if pr.get("can_manage_keys") != Some(&Value::Bool(true)) {
                return Err(not_allowed_keys(&name));
            }
            let (ctx_name, _) = c.context_name();
            let key_id = match mint_project_key(c, &client, &ctx_name, &id).await {
                Ok(k) => k,
                Err(CliError::Api(e)) if e.status == 403 => return Err(not_allowed_keys(&name)),
                Err(e) => return Err(e),
            };
            if c.machine() {
                c.encode(&sorted(vec![
                    ("context", json!(ctx_name)),
                    (
                        "project",
                        sorted(vec![("id", json!(id)), ("name", json!(name))]),
                    ),
                    ("key_id", json!(key_id)),
                ]));
                return Ok(());
            }
            c.out(&format!(
                "Using project {name} ({id}) in context {ctx_name:?}.\n"
            ));
            Ok(())
        }
    }
}

fn not_allowed_keys(project: &str) -> CliError {
    exitf(
        EXIT_AUTH,
        format!("you may not create API keys for project {project:?} (only organization owners and admins can). Ask one for a REST key and pass it with --api-key or PUSHEE_API_KEY"),
    )
}

/// Asks the server for a REST key of the project and stores it for the context. Returns the key id.
pub async fn mint_project_key(
    c: &Ctx<'_>,
    client: &Client,
    ctx_name: &str,
    project_id: &str,
) -> Result<String> {
    let raw = call(
        client,
        Method::POST,
        &p(&["/cli/projects/", project_id, "/key"]),
        vec![],
        None,
    )
    .await?;
    let k = decode(&raw);
    let key = k.get("key").and_then(|x| x.as_str()).unwrap_or("");
    if key.is_empty() {
        return Err(exitf(EXIT_SERVER, "unexpected answer: no key"));
    }
    c.store()?
        .set_secret(ctx_name, SECRET_REST_KEY, key)
        .map_err(general)?;
    let str_at = |path: &str| {
        let v = s(&k, path);
        if v == "-" {
            String::new()
        } else {
            v
        }
    };
    let key_id = str_at("key_id");
    c.update_config(|cfg| {
        let ctx = cfg.ensure(ctx_name);
        ctx.project_id = str_at("project.id");
        if ctx.project_id.is_empty() {
            ctx.project_id = project_id.to_string();
        }
        ctx.project_name = str_at("project.name");
        ctx.key_id = key_id.clone();
        if cfg.current_context.is_empty() {
            cfg.current_context = ctx_name.to_string();
        }
    })?;
    Ok(key_id)
}
