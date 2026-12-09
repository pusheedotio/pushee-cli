//! The invocation environment (injectable for tests) and the per-command context.

use std::cell::RefCell;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::api::{Client, SleepFn, HOST};
use crate::cli::Global;
use crate::config::{
    self, Config, Context, Keyring, Store, DEFAULT_CONTEXT, SECRET_REST_KEY, SECRET_TOKEN,
};
use crate::error::{exitf, general, usage, CliError, Result, EXIT_AUTH, EXIT_GENERAL};
use crate::output::{self, Format, Rows};

/// A shared writer (stdout or stderr).
pub type Out = Arc<Mutex<Box<dyn Write + Send>>>;

/// Everything a run touches outside the process. Tests build it with fakes.
pub struct Env {
    pub stdin: Mutex<Box<dyn Read + Send>>,
    pub stdout: Out,
    pub stderr: Out,
    pub vars: Arc<dyn Fn(&str) -> String + Send + Sync>,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub stderr_tty: bool,
    /// The credential store; None means the 0600 file only.
    pub keyring: Option<Arc<dyn Keyring>>,
    /// Replaces https://pushee.io (tests).
    pub api_url: Option<String>,
    pub now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    pub sleep: SleepFn,
    /// Opens a URL in the browser; None disables it.
    pub open_browser: Option<Arc<dyn Fn(&str) -> bool + Send + Sync>>,
    pub hostname: String,
    /// Print the passive once-a-day update hint after successful commands.
    pub update_hint: bool,
    /// Cancelled on Ctrl-C.
    pub cancel: CancellationToken,
    /// An extra trusted root certificate (DER), for tests.
    pub root_cert_der: Option<Vec<u8>>,
    /// The path of the running executable (for `pushee update`).
    pub executable: Arc<dyn Fn() -> std::io::Result<PathBuf> + Send + Sync>,
    pub version: String,
}

pub fn shared<W: Write + Send + 'static>(w: W) -> Out {
    Arc::new(Mutex::new(Box::new(w)))
}

impl Env {
    /// The real process environment.
    pub fn system() -> Env {
        use std::io::IsTerminal;
        let vars: Arc<dyn Fn(&str) -> String + Send + Sync> =
            Arc::new(|k: &str| std::env::var(k).unwrap_or_default());
        let keyring = config::system_keyring(&*vars);
        Env {
            stdin: Mutex::new(Box::new(std::io::stdin())),
            stdout: shared(std::io::stdout()),
            stderr: shared(std::io::stderr()),
            stdin_tty: std::io::stdin().is_terminal(),
            stdout_tty: std::io::stdout().is_terminal(),
            stderr_tty: std::io::stderr().is_terminal(),
            vars,
            keyring,
            api_url: None,
            now: Arc::new(Utc::now),
            sleep: Arc::new(|d| Box::pin(tokio::time::sleep(d))),
            open_browser: Some(Arc::new(open_browser)),
            hostname: hostname(),
            update_hint: true,
            cancel: CancellationToken::new(),
            root_cert_der: None,
            executable: Arc::new(|| std::env::current_exe().and_then(std::fs::canonicalize)),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    pub fn getenv(&self, k: &str) -> String {
        (self.vars)(k)
    }

    pub fn out(&self, s: &str) {
        let mut w = self.stdout.lock().unwrap();
        let _ = w.write_all(s.as_bytes());
        let _ = w.flush();
    }

    pub fn err(&self, s: &str) {
        let mut w = self.stderr.lock().unwrap();
        let _ = w.write_all(s.as_bytes());
        let _ = w.flush();
    }

    /// The User-Agent header the CLI sends.
    pub fn user_agent(&self) -> String {
        format!(
            "pushee-cli/{} ({}/{})",
            self.version,
            crate::util::os_name(),
            crate::util::arch_name()
        )
    }
}

fn hostname() -> String {
    let out = std::process::Command::new("hostname").output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_default(),
    }
}

/// Opens url in the default browser.
pub fn open_browser(url: &str) -> bool {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler").arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// What a running command gets.
pub struct Ctx<'a> {
    pub env: &'a Env,
    pub g: Global,
    pub format: Format,
    /// Top-level command name (for the update hint).
    pub cmd: String,
    cfg: RefCell<Option<Config>>,
}

impl<'a> Ctx<'a> {
    pub fn new(env: &'a Env, g: Global, cmd: String) -> Self {
        let format = if g.json { Format::Json } else { g.output };
        Ctx {
            env,
            g,
            format,
            cmd,
            cfg: RefCell::new(None),
        }
    }

    pub fn out(&self, s: &str) {
        self.env.out(s)
    }

    pub fn err(&self, s: &str) {
        self.env.err(s)
    }

    pub fn getenv(&self, k: &str) -> String {
        self.env.getenv(k)
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.env.now)()
    }

    /// Waits d or until the command is interrupted.
    pub async fn sleep(&self, d: Duration) -> Result<()> {
        tokio::select! {
            _ = (self.env.sleep)(d) => {
                if self.env.cancel.is_cancelled() { Err(CliError::Interrupted) } else { Ok(()) }
            }
            _ = self.env.cancel.cancelled() => Err(CliError::Interrupted),
        }
    }

    /// Prints a hint on stderr unless --quiet.
    pub fn info(&self, msg: &str) {
        if self.g.quiet {
            return;
        }
        if msg.ends_with('\n') {
            self.err(msg);
        } else {
            self.err(&format!("{msg}\n"));
        }
    }

    /// Whether the output format is json or yaml.
    pub fn machine(&self) -> bool {
        self.format != Format::Table
    }

    /// Whether the CLI may prompt, open a browser or draw live progress lines.
    pub fn interactive(&self) -> bool {
        !(self.g.non_interactive
            || self.g.json
            || !self.getenv("PUSHEE_NON_INTERACTIVE").is_empty())
    }

    pub fn stdin_tty(&self) -> bool {
        self.env.stdin_tty && self.interactive()
    }

    pub fn stdout_tty(&self) -> bool {
        self.env.stdout_tty && self.interactive()
    }

    pub fn stderr_tty(&self) -> bool {
        self.env.stderr_tty && self.interactive()
    }

    /// Whether colored output may be written to stdout.
    pub fn color_enabled(&self) -> bool {
        self.env.stdout_tty
            && !self.g.no_color
            && self.getenv("NO_COLOR").is_empty()
            && self.getenv("TERM") != "dumb"
    }

    /// Wraps s in an ANSI color when colors are enabled.
    pub fn color(&self, color: &str, s: &str) -> String {
        if !self.color_enabled() {
            return s.to_string();
        }
        let code = match color {
            "green" => "32",
            "yellow" => "33",
            "red" => "31",
            "bold" => "1",
            "dim" => "2",
            "cyan" => "36",
            _ => return s.to_string(),
        };
        format!("\x1b[{code}m{s}\x1b[0m")
    }

    pub fn store(&self) -> Result<Store> {
        let dir = config::dir(&*self.env.vars).map_err(general)?;
        Ok(Store {
            dir,
            keyring: self.env.keyring.clone(),
        })
    }

    /// Loads (once) and returns a copy of the config.
    pub fn config(&self) -> Result<Config> {
        if let Some(c) = self.cfg.borrow().as_ref() {
            return Ok(c.clone());
        }
        let c = self.store()?.load().map_err(general)?;
        *self.cfg.borrow_mut() = Some(c.clone());
        Ok(c)
    }

    /// Changes and saves the config.
    pub fn update_config(&self, f: impl FnOnce(&mut Config)) -> Result<()> {
        let mut c = self.config()?;
        f(&mut c);
        self.store()?.save(&c).map_err(general)?;
        *self.cfg.borrow_mut() = Some(c);
        Ok(())
    }

    /// The selected context and where the choice came from.
    pub fn context_name(&self) -> (String, &'static str) {
        if let Some(c) = &self.g.context {
            if !c.is_empty() {
                return (c.clone(), "--context");
            }
        }
        let v = self.getenv("PUSHEE_CONTEXT");
        if !v.is_empty() {
            return (v, "PUSHEE_CONTEXT");
        }
        if let Ok(cfg) = self.config() {
            if !cfg.current_context.is_empty() {
                return (cfg.current_context, "config");
            }
        }
        (DEFAULT_CONTEXT.to_string(), "default")
    }

    /// The selected context's settings (None when it does not exist yet).
    pub fn current_context(&self) -> Option<Context> {
        let cfg = self.config().ok()?;
        cfg.get(&self.context_name().0).cloned()
    }

    /// The Pushee host every request goes to.
    pub fn base_url(&self) -> String {
        if let Some(u) = &self.env.api_url {
            return u.clone();
        }
        let h = self.getenv("PUSHEE_HOST");
        if !h.is_empty() {
            return h.trim_end_matches('/').to_string();
        }
        if let Some(c) = self.current_context() {
            if !c.host.is_empty() {
                return c.host.trim_end_matches('/').to_string();
            }
        }
        HOST.to_string()
    }

    /// The project REST key and where it came from.
    pub fn rest_key(&self) -> Option<(String, String)> {
        if let Some(k) = &self.g.api_key {
            if !k.is_empty() {
                return Some((k.clone(), "--api-key".into()));
            }
        }
        let v = self.getenv("PUSHEE_API_KEY");
        if !v.is_empty() {
            return Some((v, "PUSHEE_API_KEY".into()));
        }
        self.store()
            .ok()?
            .get_secret(&self.context_name().0, SECRET_REST_KEY)
    }

    /// The personal CLI token and where it is stored.
    pub fn token(&self) -> Option<(String, String)> {
        self.store()
            .ok()?
            .get_secret(&self.context_name().0, SECRET_TOKEN)
    }

    pub fn http_client(&self, timeout: Duration) -> reqwest::Client {
        let mut b = reqwest::Client::builder().tls_info(true);
        if timeout > Duration::ZERO {
            b = b.timeout(timeout);
        }
        if let Some(der) = &self.env.root_cert_der {
            if let Ok(c) = reqwest::Certificate::from_der(der) {
                b = b.add_root_certificate(c);
            }
        }
        b.build().unwrap_or_default()
    }

    /// An API client with the given bearer token ("" for none).
    pub fn client(&self, token: &str) -> Client {
        self.client_with(token, self.g.timeout)
    }

    /// Like `client` but without an overall request timeout (streams, uploads).
    pub fn client_with(&self, token: &str, timeout: Duration) -> Client {
        Client {
            base_url: self.base_url(),
            token: token.to_string(),
            http: self.http_client(timeout),
            user_agent: self.env.user_agent(),
            sleep: self.env.sleep.clone(),
            cancel: self.env.cancel.clone(),
            max_retries: 2,
            max_retry_after: Duration::from_secs(30),
        }
    }

    /// A client authenticated with the project REST key.
    pub fn rest(&self) -> Result<Client> {
        match self.rest_key() {
            Some((k, _)) => Ok(self.client(&k)),
            None => Err(exitf(
                EXIT_AUTH,
                format!(
                    "no REST key for context {:?}. Run `pushee login` and `pushee projects use <project>`, or pass --api-key / set PUSHEE_API_KEY",
                    self.context_name().0
                ),
            )),
        }
    }

    /// A client authenticated with the personal CLI token.
    pub fn personal(&self) -> Result<Client> {
        match self.token() {
            Some((t, _)) => Ok(self.client(&t)),
            None => Err(exitf(
                EXIT_AUTH,
                format!(
                    "not logged in (context {:?}). Run `pushee login`",
                    self.context_name().0
                ),
            )),
        }
    }

    /// Asks before a destructive action. With yes it passes; without a
    /// terminal on stdin (or in non-interactive mode) it refuses.
    pub fn confirm(&self, yes: bool, prompt: &str) -> Result<()> {
        if yes {
            return Ok(());
        }
        if !self.stdin_tty() {
            return Err(usage(format!(
                "{}: pass --yes to confirm (no terminal to ask on)",
                prompt.trim_end_matches('?')
            )));
        }
        self.err(&format!("{prompt} [y/N] "));
        let mut line = String::new();
        {
            let mut stdin = self.env.stdin.lock().unwrap();
            let mut r = std::io::BufReader::new(&mut *stdin);
            r.read_line(&mut line)?;
        }
        match line.trim().to_lowercase().as_str() {
            "y" | "yes" => Ok(()),
            _ => Err(exitf(EXIT_GENERAL, "aborted")),
        }
    }

    /// Reads all of stdin.
    pub fn read_stdin(&self) -> Result<Vec<u8>> {
        let mut b = vec![];
        self.env.stdin.lock().unwrap().read_to_end(&mut b)?;
        Ok(b)
    }

    /// Prints an API answer: raw JSON/YAML, or the table built by `table`.
    pub fn render(&self, raw: &[u8], table: impl FnOnce(&Value) -> Result<String>) -> Result<()> {
        match self.format {
            Format::Json => self.out(&output::json_pretty(raw)?),
            Format::Yaml => self.out(&output::yaml(raw)?),
            Format::Table => {
                let v = output::decode(raw)?;
                let s = table(&v)?;
                self.out(&s);
            }
        }
        Ok(())
    }

    /// Prints a raw API answer in the machine format (table mode: JSON).
    pub fn render_raw(&self, raw: &[u8]) -> Result<()> {
        match self.format {
            Format::Yaml => self.out(&output::yaml(raw)?),
            _ => self.out(&output::json_pretty(raw)?),
        }
        Ok(())
    }

    /// Prints a CLI-built value in the machine format.
    pub fn encode(&self, v: &Value) {
        self.out(&output::encode(self.format, v));
    }

    /// Prints a single object: all top-level fields as key/value lines.
    pub fn render_object(&self, raw: &[u8]) -> Result<()> {
        self.render(raw, |_| {
            let pairs = output::object_pairs(&unwrap_data(raw))
                .ok_or_else(|| general("not a JSON object"))?;
            Ok(output::kv(&pairs))
        })
    }

    /// Prints an object with nested objects flattened (table mode).
    pub fn render_flat(&self, raw: &[u8]) -> Result<()> {
        self.render(raw, |_| {
            let pairs =
                flat_pairs(&unwrap_data(raw)).ok_or_else(|| general("not a JSON object"))?;
            Ok(output::kv(&pairs))
        })
    }

    /// Prints a list answer ({"data": [...], "next_cursor": ...}) as a table.
    pub fn render_list(
        &self,
        raw: &[u8],
        headers: &[&str],
        row: impl Fn(&Value) -> Vec<String>,
    ) -> Result<()> {
        self.render(raw, |v| {
            let items = output::list(v);
            if items.is_empty() {
                self.info("No results.");
                return Ok(String::new());
            }
            let mut t = Rows::new(headers);
            for it in &items {
                t.add(row(it));
            }
            let s = t.render();
            self.out(&s);
            if let Some(next) = output::get(v, "next_cursor") {
                let n = output::str_of(Some(next));
                if n != "-" {
                    self.info(&format!("More results: add --cursor {n}"));
                }
            }
            if output::get(v, "truncated") == Some(&Value::Bool(true)) {
                self.info("The list is truncated; the dashboard shows all of them.");
            }
            Ok(String::new())
        })
    }

    /// Prints a confirmation sentence in table mode, or the raw answer in json/yaml.
    pub fn done(&self, raw: &[u8], msg: &str) -> Result<()> {
        if self.machine() {
            if raw.iter().all(|b| b.is_ascii_whitespace()) {
                self.encode(&serde_json::json!({"ok": true}));
                return Ok(());
            }
            return self.render_raw(raw);
        }
        self.out(&format!("{msg}\n"));
        Ok(())
    }
}

/// Returns the "data" object of {"data": {...}} answers.
pub fn unwrap_data(raw: &[u8]) -> Vec<u8> {
    if let Some(f) = output::fields(raw) {
        if f.len() == 1 && f[0].0 == "data" && f[0].1.is_object() {
            return serde_json::to_vec(&f[0].1).unwrap_or_default();
        }
    }
    raw.to_vec()
}

/// Flattens nested objects into dotted keys (lists stay compact JSON).
pub fn flat_pairs(raw: &[u8]) -> Option<Vec<(String, String)>> {
    fn walk(prefix: &str, m: &serde_json::Map<String, Value>, out: &mut Vec<(String, String)>) {
        for (k, v) in m {
            let key = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            match v {
                Value::Object(sub) if !sub.is_empty() => walk(&key, sub, out),
                v => out.push((key, output::raw_string(v))),
            }
        }
    }
    let v = output::decode(raw).ok()?;
    let m = v.as_object()?;
    let mut out = vec![];
    walk("", m, &mut out);
    Some(out)
}
