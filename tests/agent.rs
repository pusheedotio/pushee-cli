//! Agent-facing features: `pushee api`, `pushee mcp config`, --json errors,
//! and the check that every command has a test.
mod common;

use common::fixtures::*;
use common::{json_eq, TestEnv, TEST_KEY};
use serde_json::Value;

#[test]
fn api_get_with_query_and_post_with_data() {
    let e = TestEnv::new();
    e.mock
        .on("GET", "/notifications", 200, &notification_list_json());
    let r = e.run(&[
        "api",
        "get",
        "/api/v1/notifications?status=sent",
        "--query",
        "limit=5",
    ]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(
        r.out.starts_with("{\n") && r.out.contains("01jnotif00000000000000000a"),
        "{}",
        r.out
    );
    let c = &e.mock.calls()[0];
    assert_eq!(
        (c.path.as_str(), c.query.as_str()),
        ("/api/v1/notifications", "limit=5&status=sent")
    );
    assert_eq!(c.auth(), format!("Bearer {TEST_KEY}"));

    let e = TestEnv::new();
    e.mock.on("POST", "/events", 200, r#"{"recorded": 1}"#);
    let f = e.dir.path().join("ev.yaml");
    std::fs::write(&f, "events:\n  - name: x\n    subscriber_id: s\n").unwrap();
    let at = format!("@{}", f.display());
    let r = e.run(&[
        "api",
        "POST",
        "events",
        "--data",
        &at,
        "-H",
        "Idempotency-Key: k1",
    ]);
    assert_eq!(r.code, 0, "{}", r.err);
    let c = &e.mock.calls()[0];
    json_eq(
        &c.body,
        r#"{"events": [{"name": "x", "subscriber_id": "s"}]}"#,
    );
    assert_eq!(c.header("Idempotency-Key"), "k1");

    // stdin and inline JSON; 204 answers print {"ok": true} with --json.
    let mut e = TestEnv::new();
    e.stdin = r#"{"name": "n"}"#.into();
    e.mock.on("PATCH", "/segments/s1", 200, &segment_json());
    assert_eq!(
        e.run(&["api", "PATCH", "/segments/s1", "--data", "-"]).code,
        0
    );
    json_eq(&e.mock.calls()[0].body, r#"{"name": "n"}"#);
    e.mock.on("DELETE", "/segments/s1", 204, "");
    let r = e.run(&["api", "DELETE", "/segments/s1", "--json"]);
    assert_eq!((r.code, r.out.as_str()), (0, "{\n  \"ok\": true\n}\n"));
}

#[test]
fn api_errors_and_personal_token() {
    let e = TestEnv::new();
    assert_eq!(e.run(&["api", "TRACE", "/x"]).code, 2);
    assert_eq!(e.run(&["api", "POST", "/x", "--data", "{nope"]).code, 2);
    e.mock.on(
        "GET",
        "/notifications/nope",
        404,
        r#"{"message": "Not found."}"#,
    );
    assert_eq!(e.run(&["api", "GET", "/notifications/nope"]).code, 4);
    // --personal needs a login.
    let r = e.run(&["api", "GET", "/cli/projects", "--personal"]);
    assert!(
        r.code == 3 && r.err.contains("pushee login"),
        "{} {}",
        r.code,
        r.err
    );
}

#[test]
fn json_errors_are_machine_readable() {
    let e = TestEnv::new();
    e.mock.on(
        "PATCH",
        "/segments/01jseg",
        422,
        r#"{"message": "Invalid.", "errors": {"name": ["Taken."]}}"#,
    );
    let r = e.run(&["segments", "update", "01jseg", "--name", "x", "--json"]);
    assert_eq!(r.code, 5);
    assert_eq!(r.err.lines().count(), 1, "one line: {:?}", r.err);
    let v: Value = serde_json::from_str(&r.err).unwrap();
    assert_eq!(v["error"]["code"], "validation");
    assert_eq!(v["error"]["exit_code"], 5);
    assert_eq!(v["error"]["status"], 422);
    assert_eq!(v["error"]["message"], "Invalid.");
    assert_eq!(v["error"]["errors"]["name"][0], "Taken.");

    e.mock
        .on(
            "POST",
            "/events",
            429,
            r#"{"message": "Too Many Attempts."}"#,
        )
        .header("Retry-After", "42");
    let r = e.run(&["--json", "events", "track", "x", "--subscriber-id", "s"]);
    let v: Value = serde_json::from_str(&r.err).unwrap();
    assert_eq!(
        (
            r.code,
            v["error"]["code"].as_str(),
            v["error"]["retry_after_seconds"].as_i64()
        ),
        (6, Some("rate_limited"), Some(42))
    );

    // Usage errors (clap and command checks) and refused confirmations too.
    for args in [
        vec!["send", "--json", "--nope"],
        vec!["send", "--json", "--title", "x"],
        vec!["segments", "delete", "s", "--json"],
    ] {
        let r = e.run(&args);
        let v: Value =
            serde_json::from_str(r.err.trim()).unwrap_or_else(|_| panic!("{args:?}: {:?}", r.err));
        assert_eq!(
            (r.code, v["error"]["code"].as_str()),
            (2, Some("usage")),
            "{args:?}"
        );
    }
    // Success: the answer as JSON on stdout.
    e.mock.on(
        "GET",
        "/segments",
        200,
        r#"{"data": [], "truncated": false}"#,
    );
    let r = e.run(&["segments", "list", "--json"]);
    assert!(
        r.code == 0 && serde_json::from_str::<Value>(&r.out).is_ok(),
        "{}",
        r.out
    );
}

#[test]
fn mcp_config() {
    let mut e = TestEnv::new();
    e.api_url = "https://push.example.com".into();
    let r = e.run(&["mcp", "config"]);
    assert_eq!(r.code, 0, "{}", r.err);
    for want in [
        "https://push.example.com/mcp",
        "claude mcp add --transport http pushee https://push.example.com/mcp --header \"Authorization: Bearer $PUSHEE_API_KEY\"",
        "Bearer ${PUSHEE_API_KEY}",
        "mcp-remote",
        "Bearer ${env:PUSHEE_API_KEY}",
    ] {
        assert!(r.out.contains(want), "lacks {want:?}:\n{}", r.out);
    }
    assert!(!r.out.contains(TEST_KEY), "key printed without --with-key");

    let r = e.run(&[
        "mcp",
        "config",
        "--client",
        "cursor",
        "--with-key",
        "--json",
    ]);
    let v: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(v["url"], "https://push.example.com/mcp");
    assert_eq!(v["clients"].as_array().unwrap().len(), 1);
    assert_eq!(
        v["clients"][0]["config"]["mcpServers"]["pushee"]["headers"]["Authorization"],
        format!("Bearer {TEST_KEY}")
    );

    assert_eq!(e.run(&["mcp", "config", "--client", "vim"]).code, 2);
    e.unset("PUSHEE_API_KEY");
    assert_eq!(e.run(&["mcp", "config", "--with-key"]).code, 3);
}

/// Every leaf command must be covered by a test somewhere in tests/.
#[test]
fn command_coverage() {
    fn leaves(c: &clap::Command, prefix: &str, out: &mut Vec<String>) {
        for s in c.get_subcommands() {
            if s.get_name() == "help" {
                continue;
            }
            let name = if prefix.is_empty() {
                s.get_name().to_string()
            } else {
                format!("{prefix} {}", s.get_name())
            };
            if s.has_subcommands() {
                leaves(s, &name, out);
            } else {
                out.push(name);
            }
        }
    }
    let mut names = vec![];
    leaves(&pushee::command(), "", &mut names);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let src: String = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    // rustfmt may wrap argument lists: compare with normalized whitespace.
    let src = src.split_whitespace().collect::<Vec<_>>().join(" ");
    let missing: Vec<&String> = names
        .iter()
        .filter(|n| !src.contains(&format!("\"{}\"", n.replace(' ', "\", \""))))
        .collect();
    assert!(missing.is_empty(), "commands without a test: {missing:?}");
    assert_eq!(names.len(), 71, "leaf commands: {names:?}");
}
