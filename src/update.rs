//! Finds, downloads, verifies and installs new CLI releases from the GitHub
//! releases of pusheedotio/pushee-cli (tags v<semver>).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The GitHub repository that publishes the CLI.
pub const REPO: &str = "pusheedotio/pushee-cli";
/// The GitHub API base; PUSHEE_UPDATE_URL overrides it.
pub const DEFAULT_API: &str = "https://api.github.com";
/// Caps a downloaded archive.
pub const MAX_DOWNLOAD: usize = 200 << 20;
/// The target triple this binary was built for.
pub const TARGET: &str = env!("PUSHEE_TARGET");

/// One CLI release.
#[derive(Debug, Clone)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub url: String,
    /// Asset name -> download URL.
    pub assets: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// The newest non-draft, non-prerelease v* release.
pub async fn latest(
    hc: &reqwest::Client,
    api_base: &str,
    user_agent: &str,
) -> Result<Release, String> {
    let base = if api_base.is_empty() {
        DEFAULT_API
    } else {
        api_base
    };
    let u = format!(
        "{}/repos/{REPO}/releases?per_page=100",
        base.trim_end_matches('/')
    );
    let resp = hc
        .get(&u)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", user_agent)
        .send()
        .await
        .map_err(|e| crate::api::root_cause(&e))?;
    if resp.status().as_u16() != 200 {
        return Err(format!("GitHub answered HTTP {}", resp.status().as_u16()));
    }
    let body = resp.bytes().await.map_err(|e| e.to_string())?;
    let list: Vec<GhRelease> =
        serde_json::from_slice(&body).map_err(|e| format!("cannot read the release list: {e}"))?;
    let mut best: Option<Release> = None;
    for r in list {
        if r.draft || r.prerelease || !r.tag_name.starts_with('v') {
            continue;
        }
        let v = r.tag_name.trim_start_matches('v').to_string();
        if parse(&v).is_none() {
            continue;
        }
        if let Some(b) = &best {
            if compare(&v, &b.version) != Ordering::Greater {
                continue;
            }
        }
        best = Some(Release {
            tag: r.tag_name.clone(),
            version: v,
            url: r.html_url,
            assets: r
                .assets
                .into_iter()
                .map(|a| (a.name, a.browser_download_url))
                .collect(),
        });
    }
    best.ok_or_else(|| "no CLI release found".to_string())
}

fn parse(v: &str) -> Option<([u64; 3], String)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next().unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, p.to_string()),
        None => (v, String::new()),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let mut nums = [0u64; 3];
    for (i, p) in parts.iter().enumerate() {
        nums[i] = p.parse().ok()?;
    }
    Some((nums, pre))
}

/// Compares two semantic versions. Invalid versions sort first.
pub fn compare(a: &str, b: &str) -> Ordering {
    match (parse(a), parse(b)) {
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Less,
        (_, None) => Ordering::Greater,
        (Some((na, pa)), Some((nb, pb))) => {
            na.cmp(&nb)
                .then_with(|| match (pa.is_empty(), pb.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    _ => pa.cmp(&pb),
                })
        }
    }
}

/// The archive name for a target: pushee-<target>.tar.gz (.zip on Windows).
pub fn asset_name(target: &str) -> String {
    if target.contains("windows") {
        format!("pushee-{target}.zip")
    } else {
        format!("pushee-{target}.tar.gz")
    }
}

/// The executable inside the archive.
pub fn binary_name(target: &str) -> &'static str {
    if target.contains("windows") {
        "pushee.exe"
    } else {
        "pushee"
    }
}

/// Fetches a URL (at most MAX_DOWNLOAD bytes).
pub async fn download(
    hc: &reqwest::Client,
    url: &str,
    user_agent: &str,
) -> Result<Vec<u8>, String> {
    let resp = hc
        .get(url)
        .header("User-Agent", user_agent)
        .header("Accept", "application/octet-stream")
        .send()
        .await
        .map_err(|e| crate::api::root_cause(&e))?;
    if resp.status().as_u16() != 200 {
        return Err(format!(
            "download of {url}: HTTP {}",
            resp.status().as_u16()
        ));
    }
    let b = resp.bytes().await.map_err(|e| e.to_string())?;
    if b.len() > MAX_DOWNLOAD {
        return Err("download too large".into());
    }
    Ok(b.to_vec())
}

/// Checks data against the "<sha256>  <name>" line of a checksum file
/// (sha256.sum, or the single line of <archive>.sha256).
pub fn verify_checksum(checksums: &str, name: &str, data: &[u8]) -> Result<(), String> {
    let got = hex::encode(Sha256::digest(data));
    for line in checksums.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() != 2 || fields[1].trim_start_matches('*') != name {
            continue;
        }
        if !fields[0].eq_ignore_ascii_case(&got) {
            return Err(format!(
                "checksum mismatch for {name}: expected {}, got {got}",
                fields[0]
            ));
        }
        return Ok(());
    }
    Err(format!("the checksums have no entry for {name}"))
}

/// Returns the executable from a .tar.gz or .zip archive.
pub fn extract(archive: &[u8], binary: &str, is_zip: bool) -> Result<Vec<u8>, String> {
    let base = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string();
    if is_zip {
        let mut z =
            zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|e| e.to_string())?;
            if f.is_dir() || base(f.name()) != binary {
                continue;
            }
            let mut out = vec![];
            f.by_ref()
                .take(MAX_DOWNLOAD as u64)
                .read_to_end(&mut out)
                .map_err(|e| e.to_string())?;
            return Ok(out);
        }
        return Err(format!("{binary} not found in the archive"));
    }
    let gz = flate2::read::GzDecoder::new(archive);
    let mut tr = tar::Archive::new(gz);
    for entry in tr.entries().map_err(|e| e.to_string())? {
        let mut e = entry.map_err(|e| e.to_string())?;
        if e.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let path = e
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        if base(&path) != binary {
            continue;
        }
        let mut out = vec![];
        e.by_ref()
            .take(MAX_DOWNLOAD as u64)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?;
        return Ok(out);
    }
    Err(format!("{binary} not found in the archive"))
}

/// Atomically replaces the executable at path with data. On Windows the
/// running executable is moved to <path>.old first (removed on the next update).
pub fn replace(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no directory")?;
    let tmp = dir.join(format!(".pushee-update-{}", std::process::id()));
    let res = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, data)?;
        crate::config::set_mode(&tmp, 0o755);
        if cfg!(windows) {
            let old = path.with_extension("old");
            let _ = std::fs::remove_file(&old);
            std::fs::rename(path, &old)?;
            if let Err(e) = std::fs::rename(&tmp, path) {
                let _ = std::fs::rename(&old, path);
                return Err(e);
            }
            return Ok(());
        }
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res.map_err(|e| e.to_string())
}

/// Deletes a <path>.old left by a Windows update.
pub fn remove_old(path: &Path) {
    let _ = std::fs::remove_file(path.with_extension("old"));
}

/// Whether the executable was installed by Homebrew.
pub fn is_homebrew(exe: &Path) -> bool {
    let p = exe.to_string_lossy().replace('\\', "/");
    p.contains("/Cellar/") || p.contains("/homebrew/") || p.contains("/linuxbrew/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn compare_versions() {
        for (a, b, want) in [
            ("1.2.0", "1.10.0", Ordering::Less),
            ("2.0.0", "1.99.99", Ordering::Greater),
            ("1.0.0", "v1.0.0", Ordering::Equal),
            ("1.0.0-rc.1", "1.0.0", Ordering::Less),
            ("1.0.0", "dev", Ordering::Greater),
            ("1.0.0+build", "1.0.0", Ordering::Equal),
        ] {
            assert_eq!(compare(a, b), want, "{a} vs {b}");
        }
    }

    #[test]
    fn checksums() {
        let data = b"archive";
        let sums = format!(
            "{}  pushee-x86_64-unknown-linux-gnu.tar.gz\nabc  other\n",
            hex::encode(Sha256::digest(data))
        );
        assert!(verify_checksum(&sums, "pushee-x86_64-unknown-linux-gnu.tar.gz", data).is_ok());
        let err = verify_checksum(&sums, "pushee-x86_64-unknown-linux-gnu.tar.gz", b"tampered")
            .unwrap_err();
        assert!(err.contains("mismatch"));
        assert!(verify_checksum(&sums, "missing.tar.gz", data).is_err());
        // The *name form of per-file .sha256 files.
        let one = format!("{} *pushee-a.zip\n", hex::encode(Sha256::digest(data)));
        assert!(verify_checksum(&one, "pushee-a.zip", data).is_ok());
    }

    pub fn tgz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        {
            let mut tw = tar::Builder::new(&mut gz);
            for (name, data) in files {
                let mut h = tar::Header::new_gnu();
                h.set_size(data.len() as u64);
                h.set_mode(0o755);
                h.set_entry_type(tar::EntryType::Regular);
                h.set_cksum();
                tw.append_data(&mut h, name, *data).unwrap();
            }
            tw.finish().unwrap();
        }
        gz.finish().unwrap()
    }

    #[test]
    fn extract_archives() {
        let a = tgz(&[("pushee-x86_64-unknown-linux-gnu/pushee", b"BIN")]);
        assert_eq!(extract(&a, "pushee", false).unwrap(), b"BIN");
        let mut zb = std::io::Cursor::new(vec![]);
        {
            let mut zw = zip::ZipWriter::new(&mut zb);
            let o = zip::write::SimpleFileOptions::default();
            zw.start_file("README.md", o).unwrap();
            zw.write_all(b"x").unwrap();
            zw.start_file("pushee.exe", o).unwrap();
            zw.write_all(b"EXE").unwrap();
            zw.finish().unwrap();
        }
        let z = zb.into_inner();
        assert_eq!(extract(&z, "pushee.exe", true).unwrap(), b"EXE");
        assert!(extract(&z, "pushee", true).is_err());
    }

    #[test]
    fn replace_binary() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("pushee");
        std::fs::write(&exe, "OLD").unwrap();
        replace(&exe, b"NEW").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"NEW");
        let left: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(left.len(), 1, "temp file left behind");
    }

    #[test]
    fn names() {
        assert_eq!(
            asset_name("x86_64-pc-windows-msvc"),
            "pushee-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            asset_name("aarch64-apple-darwin"),
            "pushee-aarch64-apple-darwin.tar.gz"
        );
        assert!(is_homebrew(Path::new(
            "/opt/homebrew/Cellar/pushee/2.0.0/bin/pushee"
        )));
        assert!(!is_homebrew(Path::new("/usr/local/bin/pushee")));
    }
}
