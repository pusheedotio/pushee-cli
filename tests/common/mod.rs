//! Test harness: a mock HTTP server and an isolated CLI environment.
#![allow(dead_code)]

pub mod fixtures;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use pushee::app::{shared, Env};
use pushee::config::{MemoryKeyring, Store};
use tokio_util::sync::CancellationToken;

pub const TEST_KEY: &str = "sk_test_123";

/// One request the mock server received.
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    pub method: String,
    /// Escaped path, with /api/v1.
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Recorded {
    pub fn header(&self, k: &str) -> String {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
    pub fn auth(&self) -> String {
        self.header("Authorization")
    }
    pub fn body_str(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

/// Writes a whole response.
pub fn respond(w: &mut dyn Conn, status: u16, headers: &[(&str, &str)], body: impl AsRef<[u8]>) {
    let body = body.as_ref();
    let mut s = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (k, v) in headers {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    s.push_str(&format!("Date: {}\r\n", httpdate()));
    s.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let _ = w.write_all(s.as_bytes());
    let _ = w.write_all(body);
    let _ = w.flush();
}

/// Starts a close-delimited streaming response (e.g. text/event-stream).
pub fn start_stream(w: &mut dyn Conn, content_type: &str) {
    let s = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nDate: {}\r\nConnection: close\r\n\r\n",
        httpdate()
    );
    let _ = w.write_all(s.as_bytes());
    let _ = w.flush();
}

fn httpdate() -> String {
    Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

fn reason(s: u16) -> &'static str {
    match s {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

pub type Handler = Arc<dyn Fn(&Recorded, &mut dyn Conn) + Send + Sync>;

struct Route {
    method: String,
    path: String,
    status: u16,
    body: String,
    headers: Vec<(String, String)>,
    times: usize,
    used: usize,
    handler: Option<Handler>,
}

#[derive(Default)]
struct State {
    routes: Vec<Route>,
    calls: Vec<Recorded>,
}

#[derive(Clone)]
pub struct Mock {
    pub url: String,
    state: Arc<Mutex<State>>,
}

pub struct RouteRef<'a> {
    mock: &'a Mock,
    idx: usize,
}

impl RouteRef<'_> {
    fn with(self, f: impl FnOnce(&mut Route)) -> Self {
        f(&mut self.mock.state.lock().unwrap().routes[self.idx]);
        self
    }
    pub fn once(self) -> Self {
        self.with(|r| r.times = 1)
    }
    pub fn times(self, n: usize) -> Self {
        self.with(|r| r.times = n)
    }
    pub fn header(self, k: &str, v: &str) -> Self {
        let (k, v) = (k.to_string(), v.to_string());
        self.with(|r| r.headers.push((k, v)))
    }
    pub fn handle(self, f: impl Fn(&Recorded, &mut dyn Conn) + Send + Sync + 'static) -> Self {
        self.with(|r| r.handler = Some(Arc::new(f)))
    }
}

impl Mock {
    pub fn new() -> Mock {
        Self::start(None)
    }

    /// A TLS server with the given rustls config.
    pub fn tls(cfg: Arc<rustls::ServerConfig>) -> Mock {
        Self::start(Some(cfg))
    }

    fn start(tls: Option<Arc<rustls::ServerConfig>>) -> Mock {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let scheme = if tls.is_some() {
            "https://localhost"
        } else {
            "http://127.0.0.1"
        };
        let m = Mock {
            url: format!("{scheme}:{port}"),
            state: Arc::default(),
        };
        let st = m.state.clone();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(conn) = conn else { continue };
                let st = st.clone();
                let tls = tls.clone();
                std::thread::spawn(move || match tls {
                    None => serve(conn, &st),
                    Some(cfg) => {
                        let Ok(sc) = rustls::ServerConnection::new(cfg) else {
                            return;
                        };
                        serve(rustls::StreamOwned::new(sc, conn), &st)
                    }
                });
            }
        });
        m
    }

    /// Registers an answer for method + path (path without /api/v1).
    pub fn on(&self, method: &str, path: &str, status: u16, body: &str) -> RouteRef<'_> {
        self.on_raw(method, &format!("/api/v1{path}"), status, body)
    }

    /// Like `on` with the full path.
    pub fn on_raw(&self, method: &str, path: &str, status: u16, body: &str) -> RouteRef<'_> {
        let mut st = self.state.lock().unwrap();
        st.routes.push(Route {
            method: method.into(),
            path: path.into(),
            status,
            body: body.into(),
            headers: vec![],
            times: 0,
            used: 0,
            handler: None,
        });
        RouteRef {
            mock: self,
            idx: st.routes.len() - 1,
        }
    }

    pub fn calls(&self) -> Vec<Recorded> {
        self.state.lock().unwrap().calls.clone()
    }

    /// The calls to one method + path (without /api/v1).
    pub fn calls_to(&self, method: &str, path: &str) -> Vec<Recorded> {
        let full = format!("/api/v1{path}");
        self.calls()
            .into_iter()
            .filter(|c| c.method == method && c.path == full)
            .collect()
    }
}

fn read_request<R: BufRead>(r: &mut R) -> Option<Recorded> {
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let mut headers = vec![];
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let get = |k: &str| {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.clone())
    };
    let mut body = vec![];
    if get("Transfer-Encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        loop {
            let mut size = String::new();
            r.read_line(&mut size).ok()?;
            let n = usize::from_str_radix(size.trim().split(';').next()?, 16).ok()?;
            let mut chunk = vec![0; n + 2];
            r.read_exact(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    } else if let Some(n) = get("Content-Length").and_then(|v| v.parse::<usize>().ok()) {
        body = vec![0; n];
        r.read_exact(&mut body).ok()?;
    }
    Some(Recorded {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn serve<C: Conn>(mut conn: C, st: &Arc<Mutex<State>>) {
    let rec = {
        let mut r = BufReader::new(&mut conn);
        match read_request(&mut r) {
            Some(rec) => rec,
            None => return,
        }
    };
    let conn: &mut dyn Conn = &mut conn;
    let found = {
        let mut s = st.lock().unwrap();
        s.calls.push(rec.clone());
        let idx = s.routes.iter().position(|r| {
            r.method == rec.method && r.path == rec.path && (r.times == 0 || r.used < r.times)
        });
        idx.map(|i| {
            let r = &mut s.routes[i];
            r.used += 1;
            (
                r.status,
                r.body.clone(),
                r.headers.clone(),
                r.handler.clone(),
            )
        })
    };
    match found {
        None => {
            let body = format!(
                r#"{{"message": "no mock route for {} {}"}}"#,
                rec.method, rec.path
            );
            respond(conn, 404, &[("Content-Type", "application/json")], &body);
        }
        Some((_, _, _, Some(h))) => h(&rec, conn),
        Some((status, body, headers, None)) => {
            let mut hs: Vec<(&str, &str)> = headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            if !body.is_empty()
                && !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            {
                hs.push(("Content-Type", "application/json"));
            }
            respond(conn, status, &hs, &body);
        }
    }
}

/// A Write that appends to a shared buffer.
#[derive(Clone, Default)]
pub struct Buf(pub Arc<Mutex<Vec<u8>>>);

impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Buf {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// An isolated CLI environment: temp config dir, memory keychain, fake clock.
pub struct TestEnv {
    pub mock: Mock,
    pub dir: tempfile::TempDir,
    pub api_url: String,
    pub vars: HashMap<String, String>,
    pub keyring: Arc<MemoryKeyring>,
    pub now: Arc<Mutex<DateTime<Utc>>>,
    pub sleeps: Arc<Mutex<Vec<Duration>>>,
    pub opened: Arc<Mutex<Vec<String>>>,
    pub stdin: String,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub stderr_tty: bool,
    pub advance_clock: Arc<AtomicBool>,
    pub update_hint: bool,
    pub root_cert: Option<Vec<u8>>,
    pub executable: Option<PathBuf>,
    pub version: String,
    /// Cancelled after this many sleeps (simulates Ctrl-C).
    pub cancel_after_sleeps: Option<usize>,
    pub cancel: CancellationToken,
}

pub struct Res {
    pub out: String,
    pub err: String,
    pub code: i32,
}

impl TestEnv {
    pub fn new() -> TestEnv {
        // Times printed in local time (webhooks listen) are compared in UTC.
        std::env::set_var("TZ", "UTC");
        let mock = Mock::new();
        let dir = tempfile::tempdir().unwrap();
        let mut vars = HashMap::new();
        vars.insert(
            "PUSHEE_CONFIG_DIR".to_string(),
            dir.path().join("config").to_string_lossy().into_owned(),
        );
        vars.insert("PUSHEE_API_KEY".to_string(), TEST_KEY.to_string());
        TestEnv {
            api_url: mock.url.clone(),
            mock,
            dir,
            vars,
            keyring: Arc::new(MemoryKeyring::default()),
            now: Arc::new(Mutex::new(
                Utc.with_ymd_and_hms(2026, 12, 7, 10, 0, 0).unwrap(),
            )),
            sleeps: Arc::default(),
            opened: Arc::default(),
            stdin: String::new(),
            stdin_tty: false,
            stdout_tty: false,
            stderr_tty: false,
            advance_clock: Arc::new(AtomicBool::new(false)),
            update_hint: false,
            root_cert: None,
            executable: None,
            version: "2.0.0".into(),
            cancel_after_sleeps: None,
            cancel: CancellationToken::new(),
        }
    }

    pub fn set(&mut self, k: &str, v: &str) {
        self.vars.insert(k.into(), v.into());
    }

    pub fn unset(&mut self, k: &str) {
        self.vars.remove(k);
    }

    pub fn config_dir(&self) -> PathBuf {
        PathBuf::from(&self.vars["PUSHEE_CONFIG_DIR"])
    }

    pub fn store(&self) -> Store {
        let kr: Arc<dyn pushee::config::Keyring> = self.keyring.clone();
        Store {
            dir: self.config_dir(),
            keyring: Some(kr),
        }
    }

    pub fn sleeps(&self) -> Vec<Duration> {
        self.sleeps.lock().unwrap().clone()
    }

    pub fn env(&self, out: Buf, err: Buf) -> Env {
        let vars = self.vars.clone();
        let now = self.now.clone();
        let sleeps = self.sleeps.clone();
        let advance = self.advance_clock.clone();
        let now2 = self.now.clone();
        let cancel = self.cancel.clone();
        let cancel_after = self.cancel_after_sleeps;
        let opened = self.opened.clone();
        let exe = self.executable.clone();
        let kr: Arc<dyn pushee::config::Keyring> = self.keyring.clone();
        let cancel2 = cancel.clone();
        Env {
            stdin: Mutex::new(Box::new(std::io::Cursor::new(
                self.stdin.clone().into_bytes(),
            ))),
            stdout: shared(out),
            stderr: shared(err),
            vars: Arc::new(move |k: &str| vars.get(k).cloned().unwrap_or_default()),
            stdin_tty: self.stdin_tty,
            stdout_tty: self.stdout_tty,
            stderr_tty: self.stderr_tty,
            keyring: Some(kr),
            api_url: Some(self.api_url.clone()),
            now: Arc::new(move || *now.lock().unwrap()),
            sleep: Arc::new(move |d| {
                let mut s = sleeps.lock().unwrap();
                s.push(d);
                if advance.load(Ordering::SeqCst) {
                    let mut n = now2.lock().unwrap();
                    *n += chrono::Duration::from_std(d).unwrap();
                }
                if cancel_after.is_some_and(|n| s.len() >= n) {
                    cancel2.cancel();
                }
                Box::pin(async { tokio::task::yield_now().await })
            }),
            open_browser: Some(Arc::new(move |u: &str| {
                opened.lock().unwrap().push(u.to_string());
                true
            })),
            hostname: "testhost".into(),
            update_hint: self.update_hint,
            cancel,
            root_cert_der: self.root_cert.clone(),
            executable: Arc::new(move || {
                exe.clone()
                    .ok_or_else(|| std::io::Error::other("no executable"))
            }),
            version: self.version.clone(),
        }
    }

    /// Runs the CLI and returns stdout, stderr and the exit code.
    pub fn run(&self, args: &[&str]) -> Res {
        let (out, err) = (Buf::default(), Buf::default());
        let env = self.env(out.clone(), err.clone());
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let code = rt.block_on(pushee::run(&env, args));
        Res {
            out: out.text(),
            err: err.text(),
            code,
        }
    }
}

/// Compares two JSON documents semantically.
pub fn json_eq(got: &[u8], want: &str) {
    let g: serde_json::Value = serde_json::from_slice(got)
        .unwrap_or_else(|_| panic!("not JSON: {:?}", String::from_utf8_lossy(got)));
    let w: serde_json::Value = serde_json::from_str(want).expect("bad expected JSON");
    assert_eq!(
        g,
        w,
        "\n got: {}\nwant: {want}",
        String::from_utf8_lossy(got)
    );
}

/// Compares got with tests/testdata/<name>.golden (UPDATE_GOLDEN=1 rewrites).
pub fn golden(name: &str, got: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/testdata")
        .join(format!("{name}.golden"));
    if std::env::var("UPDATE_GOLDEN").is_ok() {
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing golden {}: {e}", path.display()));
    assert_eq!(
        got,
        want,
        "output differs from {}\n--- got ---\n{got}\n--- want ---\n{want}",
        path.display()
    );
}
