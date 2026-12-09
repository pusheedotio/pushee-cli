mod common;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{golden, json_eq, respond, start_stream, Mock, Recorded, Res, TestEnv, TEST_KEY};
use serde_json::json;

fn sse_frame(id: u32, ev_id: &str, ev_type: &str, body: &str) -> String {
    let data = json!({
        "id": ev_id,
        "type": ev_type,
        "headers": {
            "Content-Type": "application/json",
            "User-Agent": "Pushee-Webhooks/1.0",
            "Pushee-Event-Id": ev_id,
            "Pushee-Event-Type": ev_type,
            "Pushee-Delivery-Attempt": "1",
            "Pushee-Signature": "t=1765101600,v1=deadbeef",
        },
        "body": body,
    });
    format!("event: webhook\nid: {id}\ndata: {data}\n\n")
}

/// Blocks until the client closes the connection.
fn wait_close(w: &mut dyn common::Conn) {
    let mut b = [0u8; 64];
    while matches!(w.read(&mut b), Ok(n) if n > 0) {}
}

/// Runs the CLI in a thread; `wait` is called, then Ctrl-C is simulated.
fn run_until(e: &TestEnv, args: &[&str], wait: impl FnOnce()) -> Res {
    std::thread::scope(|s| {
        let h = s.spawn(|| e.run(args));
        wait();
        // Let the CLI print the last event before stopping it.
        std::thread::sleep(Duration::from_millis(300));
        e.cancel.cancel();
        h.join().unwrap()
    })
}

#[test]
fn webhooks_listen_forwards_and_reconnects() {
    let e = TestEnv::new();
    let (tx, rx) = mpsc::channel::<Recorded>();
    let target = Mock::new();
    let tx = Mutex::new(tx);
    target.on_raw("POST", "/hook", 204, "").handle(move |r, w| {
        respond(w, 204, &[], "");
        let _ = tx.lock().unwrap().send(r.clone());
    });

    // Bodies with unusual spacing and unicode: they must arrive byte for byte.
    let body1 = r#"{"id":"evt_1",  "type":"notification.sent","data":{"title":"Grüße é"}}"#;
    let body2 = "{\n  \"id\": \"evt_2\",\n  \"type\": \"notification.sent\"\n}";
    e.mock.on(
        "POST",
        "/cli/webhooks/listeners",
        201,
        r#"{"id": "lst1", "secret": "whsec_listen", "events": ["notification.sent"], "expires_at": "2026-12-07T10:02:00+00:00"}"#,
    );
    e.mock.on("DELETE", "/cli/webhooks/listeners/lst1", 204, "");
    let conns = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let c2 = conns.clone();
    let (f1, f2) = (
        sse_frame(1, "evt_1", "notification.sent", body1),
        sse_frame(2, "evt_2", "notification.sent", body2),
    );
    e.mock
        .on("GET", "/cli/webhooks/listeners/lst1/stream", 200, "")
        .handle(move |r, w| {
            let n = {
                let mut c = c2.lock().unwrap();
                c.push((r.header("Last-Event-ID"), r.header("Accept")));
                c.len()
            };
            start_stream(w, "text/event-stream");
            if n == 1 {
                let _ = w.write_all(
                    format!("retry: 1000\n\n: keepalive\n\n{f1}event: reconnect\ndata: {{}}\n\n")
                        .as_bytes(),
                );
                return;
            }
            let _ = w.write_all(format!(": keepalive\n\n{f2}").as_bytes());
            let _ = w.flush();
            wait_close(w);
        });

    let fwd = format!("{}/hook", target.url);
    let mut got = vec![];
    let res = run_until(
        &e,
        &[
            "webhooks",
            "listen",
            "--events",
            "notification.sent",
            "--forward-to",
            &fwd,
        ],
        || {
            while got.len() < 2 {
                got.push(
                    rx.recv_timeout(Duration::from_secs(10))
                        .expect("events were not forwarded"),
                );
            }
        },
    );
    assert_eq!(res.code, 0, "{}", res.err);
    assert_eq!(got[0].body_str(), body1, "bodies changed");
    assert_eq!(got[1].body_str(), body2, "bodies changed");
    for (k, v) in [
        ("Content-Type", "application/json"),
        ("User-Agent", "Pushee-Webhooks/1.0"),
        ("Pushee-Event-Id", "evt_1"),
        ("Pushee-Event-Type", "notification.sent"),
        ("Pushee-Delivery-Attempt", "1"),
        ("Pushee-Signature", "t=1765101600,v1=deadbeef"),
    ] {
        assert_eq!(got[0].header(k), v, "forwarded header {k}");
    }
    let conns = conns.lock().unwrap().clone();
    assert_eq!(
        conns,
        vec![
            ("".to_string(), "text/event-stream".to_string()),
            ("1".to_string(), "text/event-stream".to_string())
        ],
        "Last-Event-ID / Accept per connection"
    );
    assert!(
        res.err.contains("whsec_listen"),
        "secret not printed: {}",
        res.err
    );
    assert!(
        res.err.contains("Stopped; listener deleted."),
        "{}",
        res.err
    );
    golden("webhooks_listen.table", &res.out);
    let calls = e.mock.calls();
    json_eq(&calls[0].body, r#"{"events": ["notification.sent"]}"#);
    let last = calls.last().unwrap();
    assert_eq!(
        (last.method.as_str(), last.path.as_str()),
        ("DELETE", "/api/v1/cli/webhooks/listeners/lst1"),
        "listener not deleted on Ctrl-C"
    );
    for c in &calls {
        assert_eq!(
            c.auth(),
            format!("Bearer {TEST_KEY}"),
            "{} {}",
            c.method,
            c.path
        );
    }
}

#[test]
fn webhooks_listen_recreates_expired_listener() {
    let e = TestEnv::new();
    e.mock
        .on(
            "POST",
            "/cli/webhooks/listeners",
            201,
            r#"{"id": "lst1", "secret": "whsec_one", "events": ["*"], "expires_at": "x"}"#,
        )
        .once();
    e.mock.on(
        "POST",
        "/cli/webhooks/listeners",
        201,
        r#"{"id": "lst2", "secret": "whsec_two", "events": ["*"], "expires_at": "x"}"#,
    );
    e.mock.on(
        "GET",
        "/cli/webhooks/listeners/lst1/stream",
        404,
        r#"{"message": "Not found."}"#,
    );
    e.mock.on("DELETE", "/cli/webhooks/listeners/lst2", 204, "");
    let (tx, rx) = mpsc::channel::<()>();
    let tx = Mutex::new(tx);
    let frame = sse_frame(7, "evt_9", "subscriber.created", r#"{"id":"evt_9"}"#);
    e.mock
        .on("GET", "/cli/webhooks/listeners/lst2/stream", 200, "")
        .handle(move |_, w| {
            start_stream(w, "text/event-stream");
            let _ = w.write_all(frame.as_bytes());
            let _ = w.flush();
            let _ = tx.lock().unwrap().send(());
            wait_close(w);
        });
    let res = run_until(&e, &["webhooks", "listen", "--print-body"], || {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("no second stream");
    });
    assert_eq!(res.code, 0, "{}", res.err);
    assert!(
        res.err.contains("whsec_two") && res.err.contains("expired"),
        "new secret not printed: {}",
        res.err
    );
    assert!(
        res.out.contains("subscriber.created evt_9\n") && res.out.contains(r#""id": "evt_9""#),
        "stdout: {}",
        res.out
    );
    assert!(
        !res.out.contains("->"),
        "no forward target, but a status was printed: {}",
        res.out
    );
}

#[test]
fn webhooks_listen_json_output_and_usage() {
    let e = TestEnv::new();
    assert_eq!(
        e.run(&["webhooks", "listen", "--forward-to", "localhost:3000"])
            .code,
        2
    );
    e.mock.on(
        "POST",
        "/cli/webhooks/listeners",
        201,
        r#"{"id": "lst1", "secret": "whsec_x", "events": ["*"], "expires_at": "x"}"#,
    );
    e.mock.on("DELETE", "/cli/webhooks/listeners/lst1", 204, "");
    let (tx, rx) = mpsc::channel::<()>();
    let tx = Mutex::new(tx);
    let frame = sse_frame(
        1,
        "evt_1",
        "import.completed",
        r#"{"id":"evt_1","data":{"n":1}}"#,
    );
    e.mock
        .on("GET", "/cli/webhooks/listeners/lst1/stream", 200, "")
        .handle(move |_, w| {
            start_stream(w, "text/event-stream");
            let _ = w.write_all(frame.as_bytes());
            let _ = w.flush();
            let _ = tx.lock().unwrap().send(());
            wait_close(w);
        });
    let res = run_until(&e, &["webhooks", "listen", "-o", "json"], || {
        rx.recv_timeout(Duration::from_secs(10)).expect("no stream");
    });
    let rec: serde_json::Value = serde_json::from_str(res.out.trim())
        .unwrap_or_else(|_| panic!("not one JSON line: {:?}", res.out));
    assert_eq!(rec["type"], "import.completed");
    assert_eq!(rec["body"]["id"], "evt_1");
}
