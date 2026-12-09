mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{golden, json_eq, TestEnv};
use pushee::config::{Config, Context, SECRET_REST_KEY, SECRET_TOKEN};

const DEVICE_CODE_JSON: &str = r#"{"device_code": "dc_1234", "user_code": "ABCD-EFGH", "verification_uri": "https://host/cli/authorize", "verification_uri_complete": "https://host/cli/authorize?code=ABCD-EFGH", "expires_in": 600, "interval": 5}"#;
const TOKEN_JSON: &str = r#"{"access_token": "12|personaltoken", "token_type": "Bearer", "expires_at": null, "user": {"id": 1, "name": "Ada", "email": "ada@example.com"}}"#;
const PROJECTS_JSON: &str = r#"{"data": [
  {"id": "01jproj00000000000000000a", "name": "Acme", "organization": {"id": "o1", "name": "Acme Inc"}, "can_manage_keys": true},
  {"id": "01jproj00000000000000000b", "name": "Other", "organization": {"id": "o2", "name": "Other Ltd"}, "can_manage_keys": false}
]}"#;

/// An env without a REST key in the environment.
fn login_env() -> TestEnv {
    let mut e = TestEnv::new();
    e.unset("PUSHEE_API_KEY");
    e
}

/// Prepares a context with a personal token.
fn logged_in(e: &TestEnv) {
    let s = e.store();
    s.set_secret("default", SECRET_TOKEN, "12|personaltoken")
        .unwrap();
    let mut cfg = Config {
        current_context: "default".into(),
        ..Default::default()
    };
    cfg.contexts.insert(
        "default".into(),
        Context {
            user_name: "Ada".into(),
            user_email: "ada@example.com".into(),
            ..Default::default()
        },
    );
    s.save(&cfg).unwrap();
}

#[test]
fn login_device_flow_polling() {
    let e = login_env();
    e.mock.on("POST", "/cli/device/code", 200, DEVICE_CODE_JSON);
    e.mock
        .on(
            "POST",
            "/cli/device/token",
            400,
            r#"{"error": "authorization_pending", "message": "pending"}"#,
        )
        .once();
    e.mock
        .on(
            "POST",
            "/cli/device/token",
            400,
            r#"{"error": "slow_down", "message": "slow down"}"#,
        )
        .once();
    e.mock
        .on(
            "POST",
            "/cli/device/token",
            400,
            r#"{"error": "authorization_pending", "message": "pending"}"#,
        )
        .once();
    e.mock.on("POST", "/cli/device/token", 200, TOKEN_JSON);
    let r = e.run(&["login", "--no-browser"]);
    assert_eq!(r.code, 0, "{}\n{}", r.out, r.err);
    assert!(
        r.err.contains("ABCD-EFGH") && r.err.contains("https://host/cli/authorize?code=ABCD-EFGH"),
        "{}",
        r.err
    );
    assert!(
        r.out.contains("Logged in as Ada <ada@example.com>"),
        "stdout: {}",
        r.out
    );
    // interval 5 s; slow_down adds 5 s for every following poll.
    let s = Duration::from_secs;
    assert_eq!(e.sleeps(), vec![s(5), s(5), s(10), s(10)]);
    let calls = e.mock.calls();
    json_eq(
        &calls[0].body,
        r#"{"client_name": "pushee-cli on testhost"}"#,
    );
    json_eq(&calls[1].body, r#"{"device_code": "dc_1234"}"#);
    assert_eq!(
        calls[0].auth(),
        "",
        "device code request must not be authenticated"
    );
    assert_eq!(
        e.store().get_secret("default", SECRET_TOKEN),
        Some(("12|personaltoken".into(), "memory".into()))
    );
    let cfg = e.store().load().unwrap();
    assert_eq!(cfg.current_context, "default");
    assert_eq!(cfg.contexts["default"].user_email, "ada@example.com");
    assert!(!(r.out + &r.err).contains("personaltoken"), "token printed");
}

#[test]
fn login_opens_browser_on_tty() {
    let mut e = login_env();
    e.stdin_tty = true;
    e.stdout_tty = true;
    e.mock.on("POST", "/cli/device/code", 200, DEVICE_CODE_JSON);
    e.mock.on("POST", "/cli/device/token", 200, TOKEN_JSON);
    let r = e.run(&["login"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(
        *e.opened.lock().unwrap(),
        vec!["https://host/cli/authorize?code=ABCD-EFGH".to_string()]
    );
    // Non-interactive mode never opens the browser.
    let mut n = login_env();
    n.stdin_tty = true;
    n.stdout_tty = true;
    n.mock.on("POST", "/cli/device/code", 200, DEVICE_CODE_JSON);
    n.mock.on("POST", "/cli/device/token", 200, TOKEN_JSON);
    assert_eq!(n.run(&["login", "--non-interactive"]).code, 0);
    assert!(n.opened.lock().unwrap().is_empty());
}

#[test]
fn login_terminal_errors() {
    for (err_code, exit, msg) in [
        ("access_denied", 3, "denied"),
        ("expired_token", 1, "expired"),
        ("invalid_grant", 3, "not valid"),
    ] {
        let e = login_env();
        e.mock.on("POST", "/cli/device/code", 200, DEVICE_CODE_JSON);
        e.mock
            .on(
                "POST",
                "/cli/device/token",
                400,
                r#"{"error": "authorization_pending", "message": "x"}"#,
            )
            .once();
        e.mock.on(
            "POST",
            "/cli/device/token",
            400,
            &format!(r#"{{"error": "{err_code}", "message": "x"}}"#),
        );
        let r = e.run(&["login", "--no-browser"]);
        assert!(
            r.code == exit && r.err.contains(msg),
            "{err_code}: exit {}, stderr {}",
            r.code,
            r.err
        );
        assert!(
            e.store().get_secret("default", SECRET_TOKEN).is_none(),
            "a token was stored"
        );
    }
}

#[test]
fn login_expires_locally() {
    let e = login_env();
    e.advance_clock.store(true, Ordering::SeqCst);
    e.mock.on(
        "POST",
        "/cli/device/code",
        200,
        r#"{"device_code": "d", "user_code": "U", "verification_uri": "https://h", "expires_in": 12, "interval": 5}"#,
    );
    e.mock.on(
        "POST",
        "/cli/device/token",
        400,
        r#"{"error": "authorization_pending"}"#,
    );
    let r = e.run(&["login", "--no-browser"]);
    assert!(
        r.code == 1 && r.err.contains("expired"),
        "{} {}",
        r.code,
        r.err
    );
    assert_eq!(e.mock.calls().len(), 3, "code + 2 polls");
}

#[test]
fn login_with_context() {
    let e = login_env();
    e.mock.on("POST", "/cli/device/code", 200, DEVICE_CODE_JSON);
    e.mock.on("POST", "/cli/device/token", 200, TOKEN_JSON);
    let r = e.run(&["login", "--context", "work", "--no-browser", "-o", "json"]);
    assert_eq!(r.code, 0, "{}", r.err);
    let cfg = e.store().load().unwrap();
    assert_eq!(
        cfg.contexts.get("work").map(|c| c.user_email.as_str()),
        Some("ada@example.com")
    );
}

#[test]
fn projects_list_and_use() {
    let e = login_env();
    logged_in(&e);
    e.mock.on("GET", "/cli/projects", 200, PROJECTS_JSON);
    e.mock.on(
        "POST",
        "/cli/projects/01jproj00000000000000000a/key",
        201,
        r#"{"key": "sk_minted", "key_id": "k1", "project": {"id": "01jproj00000000000000000a", "name": "Acme"}}"#,
    );
    let r = e.run(&["projects", "list"]);
    assert!(
        r.code == 0 && r.out.contains("Acme Inc"),
        "list: {} {} {}",
        r.code,
        r.out,
        r.err
    );
    let r = e.run(&["projects", "use", "acme"]);
    assert!(
        r.code == 0 && r.out.contains("Using project Acme"),
        "use: {} {} {}",
        r.code,
        r.out,
        r.err
    );
    for c in e.mock.calls() {
        assert_eq!(
            c.auth(),
            "Bearer 12|personaltoken",
            "{} {}",
            c.method,
            c.path
        );
    }
    assert_eq!(
        e.store()
            .get_secret("default", SECRET_REST_KEY)
            .map(|k| k.0),
        Some("sk_minted".into())
    );
    let cfg = e.store().load().unwrap();
    assert_eq!(
        cfg.contexts["default"].project_id,
        "01jproj00000000000000000a"
    );
    assert_eq!(cfg.contexts["default"].key_id, "k1");
    // The stored key is now used by REST commands.
    e.mock.on(
        "GET",
        "/segments",
        200,
        r#"{"data": [], "truncated": false}"#,
    );
    let r = e.run(&["segments", "list"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(e.mock.calls().last().unwrap().auth(), "Bearer sk_minted");
}

#[test]
fn projects_use_not_allowed() {
    let e = login_env();
    logged_in(&e);
    e.mock.on("GET", "/cli/projects", 200, PROJECTS_JSON);
    let r = e.run(&["projects", "use", "01jproj00000000000000000b"]);
    assert!(
        r.code == 3 && r.err.contains("--api-key"),
        "{} {}",
        r.code,
        r.err
    );
    // Server-side refusal is reported the same way.
    let e2 = login_env();
    logged_in(&e2);
    e2.mock.on("GET", "/cli/projects", 200, PROJECTS_JSON);
    e2.mock.on(
        "POST",
        "/cli/projects/01jproj00000000000000000a/key",
        403,
        r#"{"message": "Forbidden."}"#,
    );
    let r = e2.run(&["projects", "use", "Acme"]);
    assert!(
        r.code == 3 && r.err.contains("PUSHEE_API_KEY"),
        "{} {}",
        r.code,
        r.err
    );
    assert_eq!(e2.run(&["projects", "use", "missing"]).code, 4);
}

#[test]
fn not_logged_in() {
    let e = login_env();
    let r = e.run(&["projects", "list"]);
    assert!(
        r.code == 3 && r.err.contains("pushee login"),
        "{} {}",
        r.code,
        r.err
    );
    let r = e.run(&["notifications", "list"]);
    assert!(
        r.code == 3 && r.err.contains("--api-key"),
        "{} {}",
        r.code,
        r.err
    );
    assert!(
        e.mock.calls().is_empty(),
        "requests were sent without credentials"
    );
}

#[test]
fn whoami() {
    let e = login_env();
    logged_in(&e);
    e.mock.on(
        "GET",
        "/cli/user",
        200,
        r#"{"id": 1, "name": "Ada", "email": "ada@example.com", "token": {"id": 12, "name": "pushee-cli on testhost", "expires_at": null}}"#,
    );
    let r = e.run(&["whoami"]);
    assert!(
        r.code == 0
            && r.out.contains("Ada <ada@example.com>")
            && r.out.contains("pushee-cli on testhost"),
        "{} {} {}",
        r.code,
        r.out,
        r.err
    );
    // With a REST key only.
    let k = TestEnv::new();
    k.mock.on("GET", "/ping", 200, r#"{"project": "01jproj"}"#);
    let r = k.run(&["whoami"]);
    assert!(
        r.code == 0 && r.out.contains("01jproj") && r.out.contains("PUSHEE_API_KEY"),
        "{} {}",
        r.code,
        r.out
    );
}

#[test]
fn logout() {
    let e = login_env();
    logged_in(&e);
    e.store()
        .set_secret("default", SECRET_REST_KEY, "sk_minted")
        .unwrap();
    e.mock.on("DELETE", "/cli/token", 204, "");
    let r = e.run(&["logout"]);
    assert!(
        r.code == 0 && r.out.contains("Logged out"),
        "{} {} {}",
        r.code,
        r.out,
        r.err
    );
    let calls = e.mock.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].method.as_str(), calls[0].path.as_str()),
        ("DELETE", "/api/v1/cli/token")
    );
    assert_eq!(calls[0].auth(), "Bearer 12|personaltoken");
    assert!(
        e.store().get_secret("default", SECRET_TOKEN).is_none(),
        "token kept"
    );
    assert!(
        e.store().get_secret("default", SECRET_REST_KEY).is_none(),
        "REST key kept"
    );
    // A revoked token (401) still logs out locally.
    let e2 = login_env();
    logged_in(&e2);
    e2.mock.on(
        "DELETE",
        "/cli/token",
        401,
        r#"{"message": "Unauthenticated."}"#,
    );
    let r = e2.run(&["logout"]);
    assert!(
        r.code == 0 && !r.err.contains("Warning"),
        "{} {}",
        r.code,
        r.err
    );
}

#[test]
fn context_commands() {
    let mut e = login_env();
    assert_eq!(e.run(&["context", "create", "prod"]).code, 0);
    assert_eq!(e.run(&["context", "create", "staging"]).code, 0);
    assert_eq!(
        e.run(&["context", "create", "prod"]).code,
        1,
        "duplicate create"
    );
    assert_eq!(e.run(&["context", "current"]).out.trim(), "prod");
    let r = e.run(&["context", "use", "staging"]);
    assert!(r.code == 0 && r.out.contains("staging"), "use: {}", r.out);
    assert_eq!(e.run(&["context", "use", "nope"]).code, 1);
    golden("context_list.table", &e.run(&["context", "list"]).out);
    golden(
        "context_list.json",
        &e.run(&["context", "list", "-o", "json"]).out,
    );

    // PUSHEE_CONTEXT picks the context.
    e.set("PUSHEE_CONTEXT", "prod");
    let r = e.run(&["context", "current", "-o", "json"]);
    assert!(
        r.out.contains(r#""name": "prod""#) && r.out.contains(r#""source": "PUSHEE_CONTEXT""#),
        "{}",
        r.out
    );
    e.unset("PUSHEE_CONTEXT");

    // delete: refuses without --yes on a non-terminal.
    let r = e.run(&["context", "delete", "prod"]);
    assert!(
        r.code == 2 && r.err.contains("--yes"),
        "{} {}",
        r.code,
        r.err
    );
    assert_eq!(e.run(&["context", "delete", "prod", "--yes"]).code, 0);
    assert!(
        e.store().load().unwrap().get("prod").is_none(),
        "not deleted"
    );

    // A self-hosted context sends its requests to its host.
    let srv = common::Mock::new();
    srv.on(
        "GET",
        "/segments",
        200,
        r#"{"data": [], "truncated": false}"#,
    );
    let mut h = TestEnv::new();
    assert_eq!(
        h.run(&[
            "context",
            "create",
            "self",
            "--use",
            "--host",
            &format!("{}/", srv.url)
        ])
        .code,
        0
    );
    h.api_url = String::new();
    let (out, err) = (common::Buf::default(), common::Buf::default());
    let mut env = h.env(out, err.clone());
    env.api_url = None;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let code = rt.block_on(pushee::run(&env, vec!["segments".into(), "list".into()]));
    assert_eq!(code, 0, "{}", err.text());
    assert_eq!(srv.calls().len(), 1);
}

#[test]
fn confirmation_on_tty() {
    let mut e = TestEnv::new();
    e.stdin_tty = true;
    e.stdin = "n\n".into();
    let r = e.run(&["segments", "delete", "01jseg"]);
    assert!(
        r.code == 1 && r.err.contains("aborted") && e.mock.calls().is_empty(),
        "{} {}",
        r.code,
        r.err
    );
    e.stdin = "yes\n".into();
    e.mock.on("DELETE", "/segments/01jseg", 204, "");
    let r = e.run(&["segments", "delete", "01jseg"]);
    assert_eq!(r.code, 0, "{}", r.err);
    // --json never prompts.
    let r = e.run(&["segments", "delete", "01jseg", "--json"]);
    assert_eq!(r.code, 2, "{}", r.err);
}

#[test]
fn credentials_fallback_file() {
    let e = login_env();
    e.keyring.fail.store(true, Ordering::SeqCst);
    e.mock.on("POST", "/cli/device/code", 200, DEVICE_CODE_JSON);
    e.mock.on("POST", "/cli/device/token", 200, TOKEN_JSON);
    let r = e.run(&["login", "--no-browser"]);
    assert!(
        r.code == 0 && r.err.contains("credentials file"),
        "{} {}",
        r.code,
        r.err
    );
    let path = e.config_dir().join("credentials.json");
    let meta = std::fs::metadata(&path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }
    let _ = meta;
}
