//! pushee version | update, and the passive once-a-day update hint.

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::json;

use crate::app::Ctx;
use crate::error::{exitf, Result, EXIT_GENERAL, EXIT_SERVER};
use crate::output::{nullable, sorted};
use crate::update as up;
use crate::util::{arch_name, os_name};

const COMMIT: &str = match option_env!("PUSHEE_COMMIT") {
    Some(s) => s,
    None => "",
};
const DATE: &str = match option_env!("PUSHEE_BUILD_DATE") {
    Some(s) => s,
    None => "",
};

fn is_dev(v: &str) -> bool {
    v.is_empty() || v == "dev"
}

pub fn version(c: &Ctx<'_>) -> Result<()> {
    let v = &c.env.version;
    if c.machine() {
        c.encode(&sorted(vec![
            ("version", json!(v)),
            ("commit", nullable(COMMIT)),
            ("date", nullable(DATE)),
            ("os", json!(os_name())),
            ("arch", json!(arch_name())),
        ]));
        return Ok(());
    }
    let mut out = format!("pushee {v} ({}/{})", os_name(), arch_name());
    if !COMMIT.is_empty() {
        out.push_str(&format!(" commit {COMMIT}"));
    }
    if !DATE.is_empty() {
        out.push_str(&format!(" built {DATE}"));
    }
    c.out(&format!("{out}\n"));
    Ok(())
}

pub async fn run(c: &Ctx<'_>, check: bool, force: bool) -> Result<()> {
    let hc = c.http_client(Duration::from_secs(60));
    let ua = c.env.user_agent();
    let rel = up::latest(&hc, &c.getenv("PUSHEE_UPDATE_URL"), &ua)
        .await
        .map_err(|e| exitf(EXIT_SERVER, format!("cannot check for updates: {e}")))?;
    let current = c.env.version.clone();
    let dev = is_dev(&current);
    let newer = dev || up::compare(&rel.version, &current).is_gt();
    if check {
        if c.machine() {
            c.encode(&sorted(vec![
                ("current", json!(current)),
                ("latest", json!(rel.version)),
                ("update_available", json!(newer)),
                ("url", nullable(&rel.url)),
            ]));
        } else if newer {
            c.out(&format!(
                "pushee {} is available (you have {current}). Run `pushee update`.\n",
                rel.version
            ));
        } else {
            c.out(&format!("pushee {current} is the latest version.\n"));
        }
        return Ok(());
    }
    if dev && !force {
        return Err(exitf(
            EXIT_GENERAL,
            format!(
                "this is a development build; pass --force to replace it with {}",
                rel.version
            ),
        ));
    }
    if !newer && !force {
        c.out(&format!("pushee {current} is the latest version.\n"));
        return Ok(());
    }
    let exe = (c.env.executable)().map_err(|e| {
        exitf(
            EXIT_GENERAL,
            format!("cannot find the running executable: {e}"),
        )
    })?;
    if up::is_homebrew(&exe) {
        return Err(exitf(
            EXIT_GENERAL,
            "pushee was installed with Homebrew; run `brew upgrade pushee`",
        ));
    }
    up::remove_old(&exe);
    let name = up::asset_name(up::TARGET);
    let Some(archive_url) = rel.assets.get(&name) else {
        return Err(exitf(
            EXIT_GENERAL,
            format!(
                "release {} has no archive {name} for this platform",
                rel.tag
            ),
        ));
    };
    let sums_url = rel
        .assets
        .get("sha256.sum")
        .or_else(|| rel.assets.get(&format!("{name}.sha256")));
    let Some(sums_url) = sums_url else {
        return Err(exitf(
            EXIT_GENERAL,
            format!(
                "release {} has no checksums for {name}; refusing to install unverified binaries",
                rel.tag
            ),
        ));
    };
    c.info(&format!("Downloading {name}..."));
    let archive = up::download(&hc, archive_url, &ua)
        .await
        .map_err(|e| exitf(EXIT_SERVER, e))?;
    let sums = up::download(&hc, sums_url, &ua)
        .await
        .map_err(|e| exitf(EXIT_SERVER, e))?;
    up::verify_checksum(&String::from_utf8_lossy(&sums), &name, &archive)
        .map_err(|e| exitf(EXIT_GENERAL, e))?;
    let bin = up::extract(
        &archive,
        up::binary_name(up::TARGET),
        name.ends_with(".zip"),
    )
    .map_err(|e| exitf(EXIT_GENERAL, e))?;
    up::replace(&exe, &bin).map_err(|e| {
        exitf(
            EXIT_GENERAL,
            format!(
                "cannot replace {}: {e} (reinstall with the install script, or run with permission to write there)",
                exe.display()
            ),
        )
    })?;
    c.out(&format!("Updated pushee {current} -> {}.\n", rel.version));
    Ok(())
}

/// Prints a once-a-day "new version available" hint on stderr. Only on a
/// terminal, for release builds, and not with PUSHEE_NO_UPDATE_CHECK or CI.
pub async fn update_hint(c: &Ctx<'_>) {
    let v = c.env.version.clone();
    if !c.env.stderr_tty
        || !c.getenv("PUSHEE_NO_UPDATE_CHECK").is_empty()
        || !c.getenv("CI").is_empty()
        || is_dev(&v)
        || c.g.quiet
    {
        return;
    }
    if matches!(
        c.cmd.rsplit(' ').next(),
        Some("update" | "version" | "completion" | "listen")
    ) {
        return;
    }
    let Ok(store) = c.store() else { return };
    let mut checked_at: Option<DateTime<Utc>> = None;
    let mut latest = String::new();
    if let Ok(b) = store.read_named("update-check.json") {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
            checked_at = v["checked_at"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc));
            latest = v["latest"].as_str().unwrap_or_default().to_string();
        }
    }
    let stale = checked_at.is_none_or(|t| c.now() - t > chrono::Duration::hours(24));
    if stale {
        let hc = c.http_client(Duration::from_secs(2));
        let res = tokio::time::timeout(
            Duration::from_secs(2),
            up::latest(&hc, &c.getenv("PUSHEE_UPDATE_URL"), &c.env.user_agent()),
        )
        .await;
        if let Ok(Ok(rel)) = res {
            latest = rel.version;
        }
        let cache = crate::output::ordered(vec![
            (
                "checked_at",
                json!(c.now().to_rfc3339_opts(SecondsFormat::AutoSi, true)),
            ),
            ("latest", json!(latest)),
        ]);
        let _ = store.write_named(
            "update-check.json",
            crate::output::to_compact(&cache).as_bytes(),
        );
    }
    if !latest.is_empty() && up::compare(&latest, &v).is_gt() {
        c.err(&format!("\nA new version of pushee is available: {latest} (you have {v}). Run `pushee update`.\n"));
    }
}
