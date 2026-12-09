mod common;

use std::sync::Arc;

use chrono::Utc;
use common::fixtures::*;
use common::{golden, respond, Mock, TestEnv, TEST_KEY};
use sha2::{Digest, Sha256};

fn closed_url() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("http://127.0.0.1:{port}")
}

#[test]
fn doctor() {
    let e = TestEnv::new();
    *e.now.lock().unwrap() = Utc::now();
    e.mock.on("GET", "/ping", 200, r#"{"project": "01jproj"}"#);
    e.mock.on("GET", "/cli/apps", 200, &apps_json());
    let r = e.run(&["doctor", "--no-color"]);
    assert_eq!(r.code, 0, "{}\n{}", r.out, r.err);
    for want in [
        "[ ok ]  reachable",
        "[ ok ]  clock",
        "[skip]  login",
        "[ ok ]  REST key  ",
        "from PUSHEE_API_KEY",
        "[ ok ]  REST key accepted",
        "project 01jproj",
        "[ ok ]  REST key scopes",
        "all (full access)",
        "[ ok ]  app ios com.acme.app",
        "[warn]  app android com.acme.app",
        "never verified",
    ] {
        assert!(
            r.out.contains(want),
            "doctor output lacks {want:?}:\n{}",
            r.out
        );
    }
    let calls = e.mock.calls();
    assert_eq!(calls[0].path, "/api/v1/ping");
    assert_eq!(calls[0].auth(), format!("Bearer {TEST_KEY}"));
}

#[test]
fn doctor_scoped_key() {
    let e = TestEnv::new();
    *e.now.lock().unwrap() = Utc::now();
    e.mock.on(
        "GET",
        "/ping",
        200,
        r#"{"project": "01jproj", "scopes": ["notifications:write", "subscribers:read"]}"#,
    );
    e.mock.on("GET", "/cli/apps", 200, &apps_json());
    let r = e.run(&["doctor", "--no-color"]);
    assert!(
        r.out.contains("REST key scopes") && r.out.contains("notifications:write,subscribers:read"),
        "{}",
        r.out
    );
}

#[test]
fn doctor_failures() {
    // Rejected key and a skewed clock: exit 1, JSON lists the failures.
    let e = TestEnv::new();
    *e.now.lock().unwrap() = Utc::now() + chrono::Duration::minutes(10);
    e.mock
        .on("GET", "/ping", 401, r#"{"message": "Unauthenticated."}"#);
    let r = e.run(&["doctor", "-o", "json"]);
    assert_eq!(r.code, 1, "{}", r.out);
    for want in [
        r#""ok": false"#,
        r#""name": "clock""#,
        r#""status": "fail""#,
        "the key was rejected",
    ] {
        assert!(r.out.contains(want), "lacks {want:?}:\n{}", r.out);
    }
    // Nothing configured and an unreachable server.
    let mut n = TestEnv::new();
    n.unset("PUSHEE_API_KEY");
    n.api_url = closed_url();
    let r = n.run(&["doctor"]);
    assert!(
        r.code == 1 && r.out.contains("[FAIL]  reachable") && r.out.contains("[FAIL]  login"),
        "{}\n{}",
        r.code,
        r.out
    );
}

#[test]
#[allow(deprecated)] // ring provider: fine for a test server
fn doctor_tls() {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let der = cert.cert.der().to_vec();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.key_pair.serialize_der().into());
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![der.clone().into()], key)
    .unwrap();
    let srv = Mock::tls(Arc::new(cfg));
    srv.on("GET", "/ping", 200, r#"{"project": "p"}"#);
    srv.on("GET", "/cli/apps", 200, r#"{"data": []}"#);
    let mut e = TestEnv::new();
    *e.now.lock().unwrap() = Utc::now();
    e.api_url = srv.url.clone();
    e.root_cert = Some(der);
    let r = e.run(&["doctor"]);
    assert!(
        r.code == 0
            && r.out.contains("[ ok ]  TLS")
            && r.out.contains("certificate valid until")
            && r.out.contains("no apps yet"),
        "{}\n{}\n{}",
        r.code,
        r.out,
        r.err
    );
}

#[test]
fn completion() {
    let e = TestEnv::new();
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let r = e.run(&["completion", shell]);
        assert!(
            r.code == 0 && r.out.contains("__complete"),
            "{shell}: {}",
            r.code
        );
        golden(&format!("completion_{shell}"), &r.out);
    }
    assert_eq!(e.run(&["completion", "tcsh"]).code, 2);
    let cases: Vec<(Vec<&str>, &str, &str)> = vec![
        (vec!["__complete", "web"], "webhooks\n", ""),
        (vec!["__complete", ""], "send\n", "__complete"),
        (vec!["__complete", "webhooks", ""], "listen\n", ""),
        (
            vec!["__complete", "webhooks", "listen", "--for"],
            "--forward-to\n",
            "",
        ),
        (
            vec!["__complete", "notifications", "list", "--output", ""],
            "table\njson\nyaml\n",
            "",
        ),
        (
            vec!["__complete", "--context", "prod", "noti"],
            "notifications\n",
            "",
        ),
        (
            vec!["__complete", "send", "--"],
            "--idempotency-key\n",
            "(hidden)",
        ),
        (
            vec!["__complete", "notifications", "--"],
            "--output\n",
            "--status",
        ),
    ];
    for (args, want, not) in cases {
        let r = e.run(&args);
        assert!(
            r.code == 0 && r.out.contains(want) && (not.is_empty() || !r.out.contains(not)),
            "{args:?}: {:?}",
            r.out
        );
    }
}

#[test]
fn version() {
    let e = TestEnv::new();
    let r = e.run(&["version"]);
    let want = format!(
        "pushee 2.0.0 ({}/{})",
        pushee::util::os_name(),
        pushee::util::arch_name()
    );
    assert!(r.code == 0 && r.out.starts_with(&want), "{:?}", r.out);
    let r = e.run(&["version", "-o", "json"]);
    assert!(
        r.out.contains(r#""version""#) && r.out.contains(r#""arch""#),
        "{}",
        r.out
    );
    let r = e.run(&["--version"]);
    assert!(r.code == 0 && r.out.contains("2.0.0"), "{:?}", r.out);
}

fn tgz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        vec![],
        flate2::Compression::default(),
    ));
    for (name, data) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o755);
        h.set_cksum();
        b.append_data(&mut h, name, *data).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

/// A GitHub-like release list with an archive for this platform.
fn release_server(binary: &[u8], corrupt: bool) -> Mock {
    let name = pushee::update::asset_name(pushee::update::TARGET);
    let dir = format!("pushee-{}", pushee::update::TARGET);
    let archive = tgz(&[
        (&format!("{dir}/README.md"), b"readme"),
        (
            &format!(
                "{dir}/{}",
                pushee::update::binary_name(pushee::update::TARGET)
            ),
            binary,
        ),
    ]);
    let mut sum = Sha256::digest(&archive).to_vec();
    if corrupt {
        sum[0] ^= 0xff;
    }
    let sums = format!("{}  {name}\n0000  other_file\n", hex::encode(sum));
    let m = Mock::new();
    let url = m.url.clone();
    let list = format!(
        r#"[
        {{"tag_name": "v9.0.0", "draft": true, "prerelease": false, "assets": []}},
        {{"tag_name": "v8.0.0-rc.1", "draft": false, "prerelease": true, "assets": []}},
        {{"tag_name": "swift-10.0.0", "draft": false, "prerelease": false, "assets": []}},
        {{"tag_name": "v1.1.0", "draft": false, "prerelease": false, "assets": []}},
        {{"tag_name": "v2.1.0", "draft": false, "prerelease": false, "html_url": "https://github.com/pusheedotio/pushee-cli/releases/tag/v2.1.0",
         "assets": [{{"name": "{name}", "browser_download_url": "{url}/dl/{name}"}}, {{"name": "sha256.sum", "browser_download_url": "{url}/dl/sha256.sum"}}]}}
    ]"#
    );
    m.on_raw("GET", "/repos/pusheedotio/pushee-cli/releases", 200, &list);
    m.on_raw("GET", &format!("/dl/{name}"), 200, "")
        .handle(move |_, w| respond(w, 200, &[], &archive));
    m.on_raw("GET", "/dl/sha256.sum", 200, &sums)
        .header("Content-Type", "text/plain");
    m
}

fn fake_executable(e: &mut TestEnv) -> std::path::PathBuf {
    let exe = e.dir.path().join("bin").join("pushee");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "OLD").unwrap();
    e.executable = Some(exe.clone());
    exe
}

#[test]
fn update() {
    let srv = release_server(b"NEWBINARY", false);
    let mut e = TestEnv::new();
    let exe = fake_executable(&mut e);
    e.set("PUSHEE_UPDATE_URL", &srv.url);
    let r = e.run(&["update", "--check"]);
    assert!(
        r.code == 0 && r.out.contains("pushee 2.1.0 is available (you have 2.0.0)"),
        "check: {} {} {}",
        r.code,
        r.out,
        r.err
    );
    assert_eq!(
        std::fs::read_to_string(&exe).unwrap(),
        "OLD",
        "--check replaced the binary"
    );
    let r = e.run(&["update"]);
    assert!(
        r.code == 0 && r.out.contains("Updated pushee 2.0.0 -> 2.1.0"),
        "update: {} {} {}",
        r.code,
        r.out,
        r.err
    );
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "NEWBINARY");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

#[test]
fn update_rejects_bad_checksum() {
    let srv = release_server(b"EVIL", true);
    let mut e = TestEnv::new();
    let exe = fake_executable(&mut e);
    e.set("PUSHEE_UPDATE_URL", &srv.url);
    let r = e.run(&["update"]);
    assert!(
        r.code == 1 && r.err.contains("checksum mismatch"),
        "{} {}",
        r.code,
        r.err
    );
    assert_eq!(
        std::fs::read_to_string(&exe).unwrap(),
        "OLD",
        "binary replaced despite a bad checksum"
    );
}

#[test]
fn update_up_to_date_dev_and_homebrew() {
    let srv = release_server(b"NEW", false);
    let mut e = TestEnv::new();
    let exe = fake_executable(&mut e);
    e.set("PUSHEE_UPDATE_URL", &srv.url);
    e.version = "2.1.0".into();
    let r = e.run(&["update"]);
    assert!(
        r.code == 0 && r.out.contains("latest version"),
        "{} {}",
        r.code,
        r.out
    );
    e.version = "dev".into();
    let r = e.run(&["update"]);
    assert!(
        r.code == 1 && r.err.contains("development build"),
        "dev: {} {}",
        r.code,
        r.err
    );
    assert_eq!(
        std::fs::read_to_string(&exe).unwrap(),
        "OLD",
        "binary replaced"
    );
    // Installed with Homebrew: print the brew hint instead.
    e.version = "2.0.0".into();
    e.executable = Some("/opt/homebrew/Cellar/pushee/2.0.0/bin/pushee".into());
    let r = e.run(&["update"]);
    assert!(
        r.code == 1 && r.err.contains("brew upgrade pushee"),
        "brew: {} {}",
        r.code,
        r.err
    );
}

#[test]
fn update_hint() {
    let srv = release_server(b"NEW", false);
    let mut e = TestEnv::new();
    e.set("PUSHEE_UPDATE_URL", &srv.url);
    e.mock.on(
        "GET",
        "/segments",
        200,
        r#"{"data": [], "truncated": false}"#,
    );
    e.stderr_tty = true;
    e.update_hint = true;
    let r = e.run(&["segments", "list"]);
    assert!(
        r.err
            .contains("A new version of pushee is available: 2.1.0"),
        "no hint: {}",
        r.err
    );
    // Cached for a day: no second request.
    let r = e.run(&["segments", "list"]);
    let hits = srv
        .calls()
        .iter()
        .filter(|c| c.path.ends_with("/releases"))
        .count();
    assert!(
        hits == 1 && r.err.contains("2.1.0"),
        "hits {hits}, stderr {}",
        r.err
    );
    // Disabled by the environment, and never without a terminal.
    e.set("PUSHEE_NO_UPDATE_CHECK", "1");
    assert!(
        !e.run(&["segments", "list"]).err.contains("new version"),
        "hint despite PUSHEE_NO_UPDATE_CHECK"
    );
    e.unset("PUSHEE_NO_UPDATE_CHECK");
    e.stderr_tty = false;
    assert!(
        !e.run(&["segments", "list"]).err.contains("new version"),
        "hint without a terminal"
    );
}
