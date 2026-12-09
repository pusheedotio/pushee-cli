//! pushee mcp config: ready-to-paste MCP client configuration.

use serde_json::{json, Value};

use crate::app::Ctx;
use crate::cli::McpCmd;
use crate::error::{exitf, usage, Result, EXIT_AUTH};
use crate::output::{ordered, Format};

const CLIENTS: &[&str] = &["claude-code", "claude-desktop", "cursor"];

pub async fn run(c: &Ctx<'_>, cmd: McpCmd) -> Result<()> {
    let McpCmd::Config { client, with_key } = cmd;
    let clients: Vec<&str> = match client.as_deref().filter(|s| !s.is_empty()) {
        None => CLIENTS.to_vec(),
        Some(cl) if CLIENTS.contains(&cl) => {
            vec![CLIENTS[CLIENTS.iter().position(|x| *x == cl).unwrap()]]
        }
        Some(cl) => {
            return Err(usage(format!(
                "--client {cl:?} must be claude-code, claude-desktop or cursor"
            )))
        }
    };
    let url = format!("{}/mcp", c.base_url());
    let key = if with_key {
        match c.rest_key() {
            Some((k, _)) => Some(k),
            None => return Err(exitf(
                EXIT_AUTH,
                "no REST key to write in: run `pushee projects use <project>` or pass --api-key",
            )),
        }
    } else {
        None
    };
    let mut out = vec![];
    for cl in &clients {
        out.push((*cl, snippet(cl, &url, key.as_deref())));
    }
    if c.machine() {
        let data: Vec<Value> = out
            .iter()
            .map(|(cl, (file, cfg, cmd))| {
                ordered(vec![
                    ("client", json!(cl)),
                    ("file", json!(file)),
                    ("config", cfg.clone()),
                    (
                        "command",
                        cmd.as_ref().map(|s| json!(s)).unwrap_or(Value::Null),
                    ),
                ])
            })
            .collect();
        c.encode(&ordered(vec![
            ("url", json!(url)),
            ("clients", Value::Array(data)),
        ]));
        return Ok(());
    }
    let mut s = format!("Pushee MCP server: {url}\n");
    if key.is_none() {
        s.push_str("Authentication: a project REST key (sk_...) as Bearer token, read from $PUSHEE_API_KEY.\n");
    }
    for (cl, (file, cfg, cmd)) in &out {
        s.push_str(&format!("\n# {}\n", title(cl)));
        if let Some(cmd) = cmd {
            s.push_str(&format!("Run:\n  {cmd}\nor add to {file}:\n"));
        } else {
            s.push_str(&format!("Add to {file}:\n"));
        }
        s.push_str(&crate::output::encode(Format::Json, cfg));
    }
    c.out(&s);
    Ok(())
}

fn title(cl: &str) -> &'static str {
    match cl {
        "claude-code" => "Claude Code",
        "claude-desktop" => "Claude Desktop",
        _ => "Cursor",
    }
}

/// (config file, config JSON, optional one-line command) for a client.
fn snippet(cl: &str, url: &str, key: Option<&str>) -> (&'static str, Value, Option<String>) {
    match cl {
        "claude-code" => {
            let auth = match key {
                Some(k) => format!("Bearer {k}"),
                None => "Bearer ${PUSHEE_API_KEY}".into(),
            };
            let cmd_auth = match key {
                Some(k) => format!("Bearer {k}"),
                None => "Bearer $PUSHEE_API_KEY".into(),
            };
            let cfg = json!({"mcpServers": {"pushee": {"type": "http", "url": url, "headers": {"Authorization": auth}}}});
            let cmd = format!("claude mcp add --transport http pushee {url} --header \"Authorization: {cmd_auth}\"");
            (".mcp.json", cfg, Some(cmd))
        }
        "claude-desktop" => {
            // Claude Desktop starts local (stdio) servers; mcp-remote bridges to HTTP.
            let auth = match key {
                Some(k) => format!("Bearer {k}"),
                None => "Bearer sk_your_rest_key".into(),
            };
            let cfg = json!({"mcpServers": {"pushee": {
                "command": "npx",
                "args": ["-y", "mcp-remote", url, "--header", "Authorization:${PUSHEE_AUTH}"],
                "env": {"PUSHEE_AUTH": auth},
            }}});
            ("claude_desktop_config.json", cfg, None)
        }
        _ => {
            let auth = match key {
                Some(k) => format!("Bearer {k}"),
                None => "Bearer ${env:PUSHEE_API_KEY}".into(),
            };
            let cfg =
                json!({"mcpServers": {"pushee": {"url": url, "headers": {"Authorization": auth}}}});
            ("~/.cursor/mcp.json", cfg, None)
        }
    }
}
