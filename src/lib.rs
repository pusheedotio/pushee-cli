//! The pushee command-line tool.
#![allow(clippy::type_complexity)]

pub mod api;
pub mod app;
pub mod cli;
pub mod commands;
pub mod complete;
pub mod config;
pub mod error;
pub mod output;
pub mod sse;
pub mod update;
pub mod util;

use clap::{CommandFactory, FromArgMatches};

use app::{Ctx, Env};
use cli::Cli;
use error::{exit_code, CliError, EXIT_OK, EXIT_USAGE};

/// The clap command tree.
pub fn command() -> clap::Command {
    Cli::command()
}

/// Runs the process: real environment, Ctrl-C handling, exit code.
pub fn main_exit_code() -> i32 {
    let env = Env::system();
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cancel = env.cancel.clone();
    rt.block_on(async {
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                cancel.cancel();
            }
        });
        run(&env, args).await
    })
}

/// Whether the raw arguments ask for JSON (to format parse errors).
fn wants_json(args: &[String]) -> bool {
    args.iter().any(|a| a == "--json")
}

/// Runs one command line (without the program name) and returns the exit code.
pub async fn run(env: &Env, args: Vec<String>) -> i32 {
    if args.is_empty() {
        let mut cmd = command();
        env.out(&format!("{}\n", cmd.render_long_help()));
        return EXIT_OK;
    }
    if args[0] == "__complete" {
        for s in complete::complete(&command(), &args[1..]) {
            env.out(&format!("{s}\n"));
        }
        return EXIT_OK;
    }
    let json = wants_json(&args);
    let mut full = vec!["pushee".to_string()];
    full.extend(args);
    let matches = match command().try_get_matches_from(&full) {
        Ok(m) => m,
        Err(e) => return clap_error(env, e, json),
    };
    let parsed = match Cli::from_arg_matches(&matches) {
        Ok(c) => c,
        Err(e) => return clap_error(env, e, json),
    };
    // The command path, e.g. "webhooks listen".
    let mut path = vec![];
    let mut m = &matches;
    while let Some((name, sub)) = m.subcommand() {
        path.push(name);
        m = sub;
    }
    let ctx = Ctx::new(env, parsed.global.clone(), path.join(" "));
    match commands::dispatch(&ctx, parsed.command).await {
        Ok(()) => {
            if env.update_hint {
                commands::update::update_hint(&ctx).await;
            }
            EXIT_OK
        }
        Err(e) => {
            print_error(&ctx, &e);
            exit_code(&e)
        }
    }
}

fn clap_error(env: &Env, e: clap::Error, json: bool) -> i32 {
    use clap::error::ErrorKind;
    match e.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            env.out(&e.render().to_string());
            EXIT_OK
        }
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            env.err(&e.render().to_string());
            EXIT_USAGE
        }
        _ => {
            if json {
                let msg = e.render().to_string();
                let first = msg
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim_start_matches("error: ")
                    .to_string();
                let v = serde_json::json!({"error": {"code": "usage", "exit_code": EXIT_USAGE, "message": first}});
                env.err(&format!("{}\n", output::to_compact(&v)));
            } else {
                env.err(&e.render().to_string());
            }
            EXIT_USAGE
        }
    }
}

/// Writes an error to stderr: human text, or one JSON line with --json.
pub fn print_error(ctx: &Ctx, e: &CliError) {
    if ctx.g.json {
        if let Some(v) = error::machine(e) {
            ctx.err(&format!("{}\n", output::to_compact(&v)));
        }
        return;
    }
    ctx.err(&error::human(e));
}
