//! The pushee commands, one file per resource.

pub mod api_cmd;
pub mod apps;
pub mod auth;
pub mod context;
pub mod doctor;
pub mod imports;
pub mod listen;
pub mod mcp;
pub mod notifications;
pub mod projects;
pub mod resources;
pub mod send;
pub mod update;

use reqwest::Method;
use serde_json::{Map, Value};

use crate::api::{Body, Client, Request};
use crate::app::Ctx;
use crate::cli::Cmd;
use crate::error::{general, usage, Result};
use crate::output::sort_keys;
use crate::util::seg;

/// Runs the parsed command.
pub async fn dispatch(c: &Ctx<'_>, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Login { no_browser } => auth::login(c, no_browser).await,
        Cmd::Logout => auth::logout(c).await,
        Cmd::Whoami => auth::whoami(c).await,
        Cmd::Api {
            method,
            path,
            data,
            query,
            header,
            personal,
        } => api_cmd::run(c, &method, &path, data, &query, &header, personal).await,
        Cmd::Apps { cmd } => apps::run(c, cmd).await,
        Cmd::Completion { shell } => {
            let s = crate::complete::script(&shell, "pushee")?;
            c.out(&s);
            Ok(())
        }
        Cmd::Context { cmd } => context::run(c, cmd).await,
        Cmd::Doctor => doctor::run(c).await,
        Cmd::Emails { cmd } => resources::emails(c, cmd).await,
        Cmd::Erasures { cmd } => resources::erasures(c, cmd).await,
        Cmd::Events { cmd } => resources::events(c, cmd).await,
        Cmd::Imports { cmd } => imports::run(c, cmd).await,
        Cmd::Journeys { cmd } => resources::journeys(c, cmd).await,
        Cmd::LiveActivities { cmd } => resources::live_activities(c, cmd).await,
        Cmd::Mcp { cmd } => mcp::run(c, cmd).await,
        Cmd::Notifications { cmd } => notifications::run(c, cmd).await,
        Cmd::Projects { cmd } => projects::run(c, cmd).await,
        Cmd::Segments { cmd } => resources::segments(c, cmd).await,
        Cmd::Send(a) => send::run(c, *a).await,
        Cmd::Sms { cmd } => resources::sms(c, cmd).await,
        Cmd::Subscribers { cmd } => resources::subscribers(c, cmd).await,
        Cmd::Templates { cmd } => resources::templates(c, cmd).await,
        Cmd::TestPush {
            device,
            title,
            body,
            no_watch,
            interval,
        } => send::test_push(c, device, title, body, no_watch, interval).await,
        Cmd::Update { check, force } => update::run(c, check, force).await,
        Cmd::Users { cmd } => resources::users(c, cmd).await,
        Cmd::Version => update::version(c),
        Cmd::Webhooks { cmd } => resources::webhooks(c, cmd).await,
    }
}

/// Performs a JSON API call and returns the raw answer body.
pub async fn call(
    client: &Client,
    method: Method,
    path: &str,
    query: Vec<(String, String)>,
    body: Option<Value>,
) -> Result<Vec<u8>> {
    let mut r = Request::new(method, path);
    r.query = query;
    if let Some(b) = body {
        r.body = Body::Json(sort_keys(b));
    }
    Ok(client.send(r).await?.body)
}

/// `call` with the project REST key.
pub async fn rest_call(
    c: &Ctx<'_>,
    method: Method,
    path: &str,
    query: Vec<(String, String)>,
    body: Option<Value>,
) -> Result<Vec<u8>> {
    let client = c.rest()?;
    call(&client, method, path, query, body).await
}

/// Builds an API path from literal parts and escaped ids: p(&["/notifications/", id, "/cancel"]).
pub fn p(parts: &[&str]) -> String {
    parts
        .iter()
        .enumerate()
        .map(|(i, s)| if i % 2 == 1 { seg(s) } else { s.to_string() })
        .collect()
}

/// Decodes a raw answer (Null when it is not JSON).
pub fn decode(raw: &[u8]) -> Value {
    crate::output::decode(raw).unwrap_or(Value::Null)
}

/// Reads a JSON or YAML file into generic values ("-" is stdin).
pub fn read_data_file(c: &Ctx<'_>, path: &str) -> Result<Value> {
    let b = if path == "-" {
        c.read_stdin()?
    } else {
        std::fs::read(path).map_err(|e| general(format!("open {path}: {e}")))?
    };
    parse_data(&b, path)
}

/// Parses JSON (by extension or a leading { / [) or YAML.
pub fn parse_data(b: &[u8], path: &str) -> Result<Value> {
    let text = String::from_utf8_lossy(b);
    let trimmed = text.trim();
    let ext = std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let looks_json = trimmed.starts_with('{') || trimmed.starts_with('[');
    if ext == "json" || (ext != "yaml" && ext != "yml" && looks_json) {
        return serde_json::from_str(trimmed)
            .map_err(|e| general(format!("{path}: invalid JSON: {e}")));
    }
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    serde_yaml::from_str::<Value>(&text).map_err(|e| general(format!("{path}: invalid YAML: {e}")))
}

/// Reads a JSON/YAML file that must hold an object.
pub fn read_object_file(c: &Ctx<'_>, path: &str) -> Result<Map<String, Value>> {
    match read_data_file(c, path)? {
        Value::Object(m) => Ok(m),
        _ => Err(usage(format!("{path} must contain an object"))),
    }
}

/// Splits "key=value".
pub fn split_kv(s: &str) -> std::result::Result<(String, String), String> {
    match s.split_once('=') {
        Some((k, v)) if !k.trim().is_empty() => Ok((k.trim().to_string(), v.to_string())),
        _ => Err(format!("{s:?} is not key=value")),
    }
}

/// Turns a flag value into a JSON scalar: numbers and booleans stay typed.
pub fn parse_scalar(s: &str) -> Value {
    match s {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if !s.contains(['x', 'X', 'e', 'E', '_']) && !s.starts_with('+') {
        if let Ok(n) = s.parse::<serde_json::Number>() {
            return Value::Number(n);
        }
    }
    Value::String(s.to_string())
}

/// Parses key=value pairs; raw keeps values as strings.
pub fn kv_map(pairs: &[String], raw: bool) -> Result<Map<String, Value>> {
    let mut m = Map::new();
    for pair in pairs {
        let (k, v) = split_kv(pair).map_err(usage)?;
        m.insert(
            k,
            if raw {
                Value::String(v)
            } else {
                parse_scalar(&v)
            },
        );
    }
    Ok(m)
}

/// The usual limit/cursor query.
pub fn page_query(limit: i64, cursor: &Option<String>) -> Vec<(String, String)> {
    let mut q = vec![];
    if limit > 0 {
        q.push(("limit".to_string(), limit.to_string()));
    }
    if let Some(cur) = cursor {
        if !cur.is_empty() {
            q.push(("cursor".to_string(), cur.clone()));
        }
    }
    q
}

/// Adds key=value to the query when value is set and not empty.
pub fn add_query(q: &mut Vec<(String, String)>, key: &str, v: &Option<String>) {
    if let Some(v) = v {
        if !v.is_empty() {
            q.push((key.to_string(), v.clone()));
        }
    }
}

/// `Some("")` counts as unset (like an empty Go flag).
pub fn opt(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.is_empty())
}
