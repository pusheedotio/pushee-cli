mod common;

use common::fixtures::*;
use common::{golden, json_eq, TestEnv, TEST_KEY};

fn notif(status: &str, recipients: &str, sent: &str, failed: &str, error_code: &str) -> String {
    let ec = if error_code.is_empty() {
        "null".to_string()
    } else {
        format!("\"{error_code}\"")
    };
    format!(
        r#"{{"id": "01jn", "status": "{status}", "recipient_count": {recipients}, "sent_count": {sent}, "failed_count": {failed}, "received_count": 0, "opened_count": 0, "clicked_count": 0, "error_code": {ec}, "targeting": {{"type": "all"}}, "title": "T"}}"#
    )
}

#[test]
fn notifications_watch_non_tty() {
    let e = TestEnv::new();
    e.mock
        .on(
            "GET",
            "/notifications/01jn",
            200,
            &notif("queued", "null", "0", "0", ""),
        )
        .once();
    e.mock
        .on(
            "GET",
            "/notifications/01jn",
            200,
            &notif("sending", "100", "40", "0", ""),
        )
        .once();
    e.mock
        .on(
            "GET",
            "/notifications/01jn",
            200,
            &notif("sending", "100", "40", "0", ""),
        )
        .once();
    e.mock.on(
        "GET",
        "/notifications/01jn",
        200,
        &notif("sent", "100", "98", "2", ""),
    );
    let r = e.run(&["notifications", "watch", "01jn"]);
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    golden("notifications_watch.table", &r.out);
    assert_eq!(e.mock.calls().len(), 4);
}

#[test]
fn notifications_watch_failed_exit_9() {
    let e = TestEnv::new();
    e.mock.on(
        "GET",
        "/notifications/01jn",
        200,
        &notif("failed", "100", "0", "100", "auth_failed"),
    );
    let r = e.run(&["notifications", "watch", "01jn", "-o", "json"]);
    assert!(
        r.code == 9 && r.err.contains("auth_failed"),
        "{} {}",
        r.code,
        r.err
    );
    assert!(
        r.out.contains(r#""status": "failed""#) && r.err.contains("status=failed"),
        "json mode: final object on stdout, progress on stderr\nstdout: {}\nstderr: {}",
        r.out,
        r.err
    );
}

#[test]
fn notifications_watch_tty() {
    let mut e = TestEnv::new();
    e.stdout_tty = true;
    e.mock
        .on(
            "GET",
            "/notifications/01jn",
            200,
            &notif("sending", "100", "40", "0", ""),
        )
        .once();
    e.mock.on(
        "GET",
        "/notifications/01jn",
        200,
        &notif("cancelled", "100", "40", "0", ""),
    );
    let r = e.run(&["notifications", "watch", "01jn", "--no-color"]);
    assert!(
        r.code == 0
            && r.out.contains("\r\x1b[K01jn status=sending")
            && r.out.contains("Notification 01jn cancelled"),
        "{} {:?}",
        r.code,
        r.out
    );
}

#[test]
fn send_watch_with_idempotency_and_file() {
    let e = TestEnv::new();
    let payload = e.dir.path().join("payload.yaml");
    std::fs::write(
        &payload,
        "title: From file\nbody: Body\nexternal_ids: [user-1]\ndata:\n  a: \"1\"\n",
    )
    .unwrap();
    e.mock
        .on(
            "POST",
            "/notifications",
            200,
            r#"{"id": "01jn", "status": "sent"}"#,
        )
        .header("Idempotent-Replayed", "true");
    e.mock.on(
        "GET",
        "/notifications/01jn",
        200,
        &notif("sent", "1", "1", "0", ""),
    );
    let p = payload.to_string_lossy();
    let r = e.run(&[
        "send",
        "--file",
        &p,
        "--title",
        "Override",
        "--all",
        "--data",
        "b=2",
        "--idempotency-key",
        "order-1042",
        "--watch",
    ]);
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    let calls = e.mock.calls();
    assert_eq!(calls[0].header("Idempotency-Key"), "order-1042");
    // Flags override the file; an audience flag replaces the file's audience.
    json_eq(
        &calls[0].body,
        r#"{"title": "Override", "body": "Body", "all": true, "data": {"a": "1", "b": 2}}"#,
    );
    assert!(
        r.err.contains("nothing was sent again"),
        "replay not reported: {}",
        r.err
    );
    assert!(
        r.out
            .contains("Notification 01jn sent: 1 recipients, 1 sent, 0 failed."),
        "stdout {}",
        r.out
    );
}

#[test]
fn send_usage_errors() {
    let e = TestEnv::new();
    for args in [
        vec!["send", "--title", "x"],
        vec!["send", "--title", "x", "--all", "--segment", "s"],
        vec!["send", "--all"],
        vec!["send", "--title", "x", "--all", "--at", "tomorrow"],
        vec!["send", "--title", "x", "--all", "--local-date", "d"],
        vec!["send", "--title", "x", "--all", "--data", "novalue"],
        vec!["send", "--title", "x", "--all", "--nope"],
        vec!["send", "--title", "x", "--all", "--file", "/missing"],
    ] {
        let r = e.run(&args);
        let want = if args.last() == Some(&"/missing") {
            1
        } else {
            2
        };
        assert_eq!(r.code, want, "{args:?}: {}", r.err);
    }
    assert!(e.mock.calls().is_empty(), "a request was sent");
}

#[test]
fn test_push() {
    let e = TestEnv::new();
    e.mock.on(
        "POST",
        "/notifications",
        202,
        &notif("queued", "null", "0", "0", ""),
    );
    e.mock.on(
        "GET",
        "/notifications/01jn",
        200,
        &notif("sent", "1", "1", "0", ""),
    );
    let r = e.run(&["test-push", "--device", "01jsub"]);
    assert!(
        r.code == 0 && r.out.contains("Notification 01jn sent"),
        "{} {} {}",
        r.code,
        r.out,
        r.err
    );
    json_eq(
        &e.mock.calls()[0].body,
        r#"{"title": "Test from the Pushee CLI", "body": "If you can read this, push works.", "subscriber_ids": ["01jsub"], "ignore_frequency_cap": true}"#,
    );
    let f = TestEnv::new();
    f.mock.on(
        "POST",
        "/notifications",
        202,
        &notif("queued", "null", "0", "0", ""),
    );
    f.mock.on(
        "GET",
        "/notifications/01jn",
        200,
        &notif("failed", "1", "0", "1", "all_failed"),
    );
    assert_eq!(
        f.run(&["test-push", "--device", "01jsub", "--title", "Hi"])
            .code,
        9
    );
    assert_eq!(f.run(&["test-push"]).code, 2);
}

#[test]
fn imports_onesignal_upload_and_wait() {
    let e = TestEnv::new();
    let csv = e.dir.path().join("export.csv");
    let content = "identifier,device_type\nabc,0\n";
    std::fs::write(&csv, content).unwrap();
    let csv = csv.to_string_lossy().into_owned();
    let imp = import_json();
    e.mock.on("POST", "/imports", 202, &imp);
    let processing = imp.replacen(r#""queued""#, r#""processing""#, 1).replacen(
        r#""processed_rows": 0"#,
        r#""processed_rows": 2"#,
        1,
    );
    let completed = imp
        .replacen(r#""queued""#, r#""completed""#, 1)
        .replacen(r#""processed_rows": 0"#, r#""processed_rows": 5"#, 1)
        .replacen(r#""imported": 0"#, r#""imported": 2"#, 1)
        .replacen(r#""reported": 0"#, r#""reported": 3"#, 1);
    e.mock
        .on(
            "GET",
            "/imports/01jimp0000000000000000000a",
            200,
            &processing,
        )
        .once();
    e.mock.on(
        "GET",
        "/imports/01jimp0000000000000000000a",
        200,
        &completed,
    );
    let r = e.run(&[
        "imports",
        "onesignal",
        &csv,
        "--platform",
        "ios",
        "--app-identifier",
        "com.acme.app",
    ]);
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    let up = &e.mock.calls()[0];
    assert!(
        up.header("Content-Type")
            .starts_with("multipart/form-data; boundary="),
        "{}",
        up.header("Content-Type")
    );
    let body = up.body_str();
    for want in [
        "name=\"platform\"\r\n\r\nios\r\n",
        "name=\"app_identifier\"\r\n\r\ncom.acme.app\r\n",
        "name=\"file\"; filename=\"export.csv\"\r\nContent-Type: application/octet-stream\r\n\r\nidentifier,device_type\nabc,0\n\r\n",
    ] {
        assert!(body.contains(want), "upload lacks {want:?}:\n{body}");
    }
    assert_eq!(
        up.auth(),
        format!("Bearer {TEST_KEY}"),
        "upload not authenticated"
    );
    golden("imports_onesignal.table", &r.out);
    assert!(
        r.err
            .contains("pushee imports errors 01jimp0000000000000000000a"),
        "no errors hint: {}",
        r.err
    );

    let failed = TestEnv::new();
    failed.mock.on("POST", "/imports", 202, &imp);
    failed.mock.on(
        "GET",
        "/imports/01jimp0000000000000000000a",
        200,
        &imp.replacen(r#""queued""#, r#""failed""#, 1),
    );
    assert_eq!(
        failed
            .run(&[
                "imports",
                "onesignal",
                &csv,
                "--platform",
                "ios",
                "--app-identifier",
                "x"
            ])
            .code,
        9
    );
    let no_wait = TestEnv::new();
    no_wait.mock.on("POST", "/imports", 202, &imp);
    let r = no_wait.run(&[
        "imports",
        "onesignal",
        &csv,
        "--platform",
        "ios",
        "--app-identifier",
        "x",
        "--no-wait",
    ]);
    assert!(
        r.code == 0 && r.out.contains("queued") && no_wait.mock.calls().len() == 1,
        "no-wait: {} {}",
        r.code,
        r.out
    );
    let busy = TestEnv::new();
    busy.mock.on(
        "POST",
        "/imports",
        409,
        r#"{"message": "An import is already running for this project.", "code": "import_in_progress"}"#,
    );
    assert_eq!(
        busy.run(&[
            "imports",
            "onesignal",
            &csv,
            "--platform",
            "ios",
            "--app-identifier",
            "x"
        ])
        .code,
        8
    );
}

#[test]
fn imports_watch() {
    let e = TestEnv::new();
    e.mock.on(
        "GET",
        "/imports/01jimp",
        200,
        &import_json().replacen(r#""queued""#, r#""completed""#, 1),
    );
    let r = e.run(&["imports", "watch", "01jimp"]);
    assert!(
        r.code == 0 && r.out.contains("completed"),
        "{} {}",
        r.code,
        r.out
    );
}

#[test]
fn apps_credentials_check() {
    let e = TestEnv::new();
    e.mock.on("GET", "/cli/apps", 200, &apps_json());
    e.mock.on("POST", "/cli/apps/01japp0000000000000000000a/verify", 200, r#"{"id": "01japp0000000000000000000a", "platform": "ios", "identifier": "com.acme.app", "hasCredentials": true, "credentialsVerifiedAt": "2026-12-07T10:00:00+00:00", "credentialsError": null}"#);
    e.mock.on("POST", "/cli/apps/01japp0000000000000000000b/verify", 200, r#"{"id": "01japp0000000000000000000b", "platform": "android", "identifier": "com.acme.app", "hasCredentials": true, "credentialsVerifiedAt": null, "credentialsError": "The service account was rejected."}"#);
    let r = e.run(&["apps", "credentials", "check"]);
    assert_eq!(r.code, 1, "{} {}", r.out, r.err);
    golden("apps_credentials_check.table", &r.out);

    let only = TestEnv::new();
    only.mock.on("GET", "/cli/apps", 200, &apps_json());
    only.mock.on(
        "POST",
        "/cli/apps/01japp0000000000000000000a/verify",
        503,
        r#"{"message": "APNs did not answer.", "code": "provider_unavailable"}"#,
    );
    let r = only.run(&[
        "apps",
        "credentials",
        "check",
        "--app",
        "01japp0000000000000000000a",
        "-o",
        "json",
    ]);
    assert!(
        r.code == 0 && r.out.contains(r#""status": "inconclusive""#),
        "inconclusive: {} {}",
        r.code,
        r.out
    );
    assert_eq!(
        only.mock.calls().len(),
        2,
        "--app must verify only that app"
    );
}
