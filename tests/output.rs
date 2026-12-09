mod common;

use std::time::Duration;

use common::fixtures::*;
use common::{golden, TestEnv, TEST_KEY};

#[test]
fn golden_outputs() {
    let seg_list = format!(r#"{{"data": [{}], "truncated": false}}"#, segment_json());
    let hook_list = format!(r#"{{"data": [{}]}}"#, webhook_json());
    let cases: Vec<(&str, &str, String, Vec<&str>)> = vec![
        (
            "notifications_list.table",
            "/notifications",
            notification_list_json(),
            vec!["notifications", "list"],
        ),
        (
            "notifications_list.json",
            "/notifications",
            notification_list_json(),
            vec!["notifications", "list", "--output", "json"],
        ),
        (
            "notifications_list.yaml",
            "/notifications",
            notification_list_json(),
            vec!["notifications", "list", "-o", "yaml"],
        ),
        (
            "notifications_get.table",
            "/notifications/01jnotif00000000000000000a",
            notification_json(),
            vec!["notifications", "get", "01jnotif00000000000000000a"],
        ),
        (
            "notifications_get.yaml",
            "/notifications/01jnotif00000000000000000a",
            notification_json(),
            vec![
                "notifications",
                "get",
                "01jnotif00000000000000000a",
                "-o",
                "yaml",
            ],
        ),
        (
            "subscribers_list.table",
            "/subscribers",
            subscriber_list_json(),
            vec!["subscribers", "list"],
        ),
        (
            "subscribers_get.table",
            "/subscribers/01jsub0000000000000000000a",
            subscriber_json(),
            vec!["subscribers", "get", "01jsub0000000000000000000a"],
        ),
        (
            "segments_list.table",
            "/segments",
            seg_list,
            vec!["segments", "list"],
        ),
        (
            "webhooks_list.table",
            "/webhooks",
            hook_list,
            vec!["webhooks", "list"],
        ),
        (
            "apps_list.table",
            "/cli/apps",
            apps_json(),
            vec!["apps", "list"],
        ),
        (
            "users_get.table",
            "/users/user%2F42",
            user_json(),
            vec!["users", "get", "user/42"],
        ),
    ];
    for (name, path, resp, args) in cases {
        let e = TestEnv::new();
        e.mock.on("GET", path, 200, &resp);
        let r = e.run(&args);
        assert_eq!(r.code, 0, "{name}: {}", r.err);
        golden(name, &r.out);
    }
}

#[test]
fn list_hints() {
    let e = TestEnv::new();
    e.mock
        .on("GET", "/notifications", 200, &notification_list_json());
    let r = e.run(&["notifications", "list"]);
    assert!(
        r.err.contains("--cursor 01jnotif00000000000000000b"),
        "no cursor hint: {}",
        r.err
    );
    let r = e.run(&["notifications", "list", "--quiet"]);
    assert_eq!(r.err, "", "--quiet printed hints");
    e.mock.on(
        "GET",
        "/segments",
        200,
        r#"{"data": [], "truncated": false}"#,
    );
    let r = e.run(&["segments", "list"]);
    assert!(
        r.out.is_empty() && r.err.contains("No results."),
        "{:?} {:?}",
        r.out,
        r.err
    );
}

#[test]
fn global_flags_anywhere() {
    let mut e = TestEnv::new();
    e.unset("PUSHEE_API_KEY");
    e.mock
        .on("GET", "/notifications/01jn", 200, &notification_json());
    let r = e.run(&[
        "--api-key",
        "sk_flag",
        "notifications",
        "-o",
        "json",
        "get",
        "01jn",
        "--quiet",
    ]);
    assert!(
        r.code == 0 && r.out.starts_with("{\n"),
        "{} {} {}",
        r.code,
        r.out,
        r.err
    );
    assert_eq!(e.mock.calls()[0].auth(), "Bearer sk_flag");
}

#[test]
fn usage_and_help() {
    let e = TestEnv::new();
    let cases: Vec<(Vec<&str>, i32, &str)> = vec![
        (vec![], 0, "Usage:"),
        (vec!["--help"], 0, "Commands:"),
        (vec!["help", "send"], 0, "--idempotency-key"),
        (vec!["notifications", "list", "--help"], 0, "--status"),
        (vec!["notifications"], 2, ""),
        (vec!["nope"], 2, ""),
        (vec!["notifications", "nope"], 2, ""),
        (vec!["notifications", "get"], 2, ""),
        (vec!["notifications", "get", "a", "b"], 2, ""),
        (vec!["notifications", "list", "--output", "xml"], 2, ""),
        (vec!["notifications", "list", "--limit", "ten"], 2, ""),
    ];
    for (args, code, out) in cases {
        let r = e.run(&args);
        assert!(
            r.code == code && r.out.contains(out),
            "{args:?}: exit {} stdout {:?} stderr {:?}",
            r.code,
            r.out,
            r.err
        );
    }
    assert!(
        e.mock.calls().is_empty(),
        "usage errors must not call the API"
    );
}

#[test]
fn delete_refuses_without_yes_non_interactive() {
    for args in [
        ["subscribers", "delete", "s"],
        ["segments", "delete", "s"],
        ["templates", "delete", "s"],
        ["webhooks", "delete", "s"],
        ["notifications", "cancel", "s"],
        ["users", "delete", "u"],
        ["sms", "cancel", "s"],
        ["emails", "cancel", "s"],
    ] {
        let e = TestEnv::new();
        let r = e.run(&args);
        assert!(
            r.code == 2 && r.err.contains("--yes") && e.mock.calls().is_empty(),
            "{args:?}: {} {}",
            r.code,
            r.err
        );
    }
}

#[test]
fn rate_limit_prints_retry_after() {
    let e = TestEnv::new();
    e.mock
        .on(
            "POST",
            "/events",
            429,
            r#"{"message": "Too Many Attempts."}"#,
        )
        .header("Retry-After", "42");
    let r = e.run(&["events", "track", "x", "--subscriber-id", "s"]);
    assert!(
        r.code == 6 && r.err.contains("Retry after 42s"),
        "{} {}",
        r.code,
        r.err
    );
}

#[test]
fn missing_scope_named() {
    let e = TestEnv::new();
    e.mock.on(
        "GET",
        "/templates",
        403,
        r#"{"message": "This API key lacks the templates:read scope.", "required_scope": "templates:read"}"#,
    );
    let r = e.run(&["templates", "list"]);
    assert!(
        r.code == 3
            && r.err.contains("lacks the templates:read scope")
            && r.err.contains("Create a key with that scope"),
        "{} {}",
        r.code,
        r.err
    );
}

#[test]
fn validation_errors_listed() {
    let e = TestEnv::new();
    e.mock.on("PATCH", "/segments/01jseg", 422, r#"{"message": "A segment with this name already exists in this project.", "errors": {"name": ["A segment with this name already exists in this project."], "definition": ["Rule 2 uses an unknown field."]}}"#);
    let r = e.run(&["segments", "update", "01jseg", "--name", "x"]);
    assert_eq!(r.code, 5);
    for want in [
        "Error: A segment with this name already exists in this project. (HTTP 422)",
        "  definition: Rule 2 uses an unknown field.",
        "  name\n",
    ] {
        assert!(r.err.contains(want), "stderr lacks {want:?}:\n{}", r.err);
    }
}

#[test]
fn server_and_network_errors() {
    // GETs are retried on 502/503/504, then fail with exit 7.
    let e = TestEnv::new();
    e.mock
        .on(
            "GET",
            "/segments",
            503,
            r#"{"message": "Service Unavailable"}"#,
        )
        .header("Retry-After", "1");
    let r = e.run(&["segments", "list"]);
    assert!(
        r.code == 7 && e.mock.calls().len() == 3,
        "exit {} after {} calls",
        r.code,
        e.mock.calls().len()
    );
    assert_eq!(
        e.sleeps()[0],
        Duration::from_secs(1),
        "Retry-After not honoured"
    );
    // A POST is never retried.
    let p = TestEnv::new();
    p.mock
        .on("POST", "/webhooks/w/test", 503, r#"{"message": "x"}"#);
    let r = p.run(&["webhooks", "test", "w"]);
    assert!(r.code == 7 && p.mock.calls().len() == 1, "POST retried");
    // Connection refused.
    let mut n = TestEnv::new();
    n.api_url = closed_url();
    let r = n.run(&["segments", "list"]);
    assert!(
        r.code == 7 && r.err.contains("pushee doctor") && !r.err.contains(TEST_KEY),
        "{} {}",
        r.code,
        r.err
    );
}

fn closed_url() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("http://127.0.0.1:{port}")
}
