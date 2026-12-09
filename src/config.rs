//! Contexts (config.json) and credentials (OS keychain, or a 0600
//! credentials.json next to the config). The file layout and the keychain
//! entries are the same as in the 1.x CLI, so existing logins keep working.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// The context used when none is selected.
pub const DEFAULT_CONTEXT: &str = "default";
/// The keychain service the CLI stores its secrets under.
pub const SERVICE_NAME: &str = "pushee-cli";
/// Personal CLI token.
pub const SECRET_TOKEN: &str = "token";
/// Project REST key.
pub const SECRET_REST_KEY: &str = "rest_key";

fn empty(s: &str) -> bool {
    s.is_empty()
}

/// The content of config.json.
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct Config {
    #[serde(default, skip_serializing_if = "empty")]
    pub current_context: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub contexts: BTreeMap<String, Context>,
}

/// One named account + project.
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub struct Context {
    #[serde(default, skip_serializing_if = "empty")]
    pub user_name: String,
    #[serde(default, skip_serializing_if = "empty")]
    pub user_email: String,
    #[serde(default, skip_serializing_if = "empty")]
    pub project_id: String,
    #[serde(default, skip_serializing_if = "empty")]
    pub project_name: String,
    #[serde(default, skip_serializing_if = "empty")]
    pub key_id: String,
    /// Pushee host of this context (self-hosted installations); empty means https://pushee.io.
    #[serde(default, skip_serializing_if = "empty")]
    pub host: String,
}

impl Config {
    pub fn get(&self, name: &str) -> Option<&Context> {
        self.contexts.get(name)
    }

    pub fn ensure(&mut self, name: &str) -> &mut Context {
        self.contexts.entry(name.to_string()).or_default()
    }
}

/// The configuration directory: $PUSHEE_CONFIG_DIR or <user config dir>/pushee
/// (the same directory Go's os.UserConfigDir picked for the 1.x CLI).
pub fn dir(getenv: &dyn Fn(&str) -> String) -> Result<PathBuf, String> {
    let d = getenv("PUSHEE_CONFIG_DIR");
    if !d.is_empty() {
        return Ok(PathBuf::from(d));
    }
    let base = user_config_dir(getenv).ok_or("cannot find the user config directory")?;
    Ok(base.join("pushee"))
}

fn user_config_dir(getenv: &dyn Fn(&str) -> String) -> Option<PathBuf> {
    if cfg!(windows) {
        let d = getenv("AppData");
        return if d.is_empty() {
            None
        } else {
            Some(PathBuf::from(d))
        };
    }
    let home = getenv("HOME");
    if cfg!(target_os = "macos") {
        return if home.is_empty() {
            None
        } else {
            Some(Path::new(&home).join("Library/Application Support"))
        };
    }
    let xdg = getenv("XDG_CONFIG_HOME");
    if !xdg.is_empty() && Path::new(&xdg).is_absolute() {
        return Some(PathBuf::from(xdg));
    }
    if home.is_empty() {
        None
    } else {
        Some(Path::new(&home).join(".config"))
    }
}

/// An OS credential store.
pub trait Keyring: Send + Sync {
    fn name(&self) -> String;
    /// Ok(None) when the secret does not exist.
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// The keychain account name of a secret of a context.
pub fn account(context: &str, kind: &str) -> String {
    format!("{context}/{kind}")
}

/// Reads and writes the config and the credentials in `dir`.
#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
    pub keyring: Option<Arc<dyn Keyring>>,
}

impl Store {
    pub fn config_path(&self) -> PathBuf {
        self.dir.join("config.json")
    }

    pub fn credentials_path(&self) -> PathBuf {
        self.dir.join("credentials.json")
    }

    /// Reads config.json; a missing file is an empty config.
    pub fn load(&self) -> Result<Config, String> {
        match std::fs::read(self.config_path()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.to_string()),
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|e| format!("{} is not valid JSON: {e}", self.config_path().display())),
        }
    }

    /// Writes config.json with mode 0600.
    pub fn save(&self, cfg: &Config) -> Result<(), String> {
        let mut b = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
        b.push(b'\n');
        self.write_file(&self.config_path(), &b)
    }

    /// Writes atomically with 0600 inside a 0700 directory.
    fn write_file(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        set_mode(&self.dir, 0o700);
        let mut tmp = tempfile_in(&self.dir).map_err(|e| e.to_string())?;
        tmp.1.write_all(data).map_err(|e| e.to_string())?;
        drop(tmp.1);
        if std::fs::rename(&tmp.0 .0, path).is_err() {
            let _ = std::fs::remove_file(path);
            if let Err(e) = std::fs::rename(&tmp.0 .0, path) {
                let _ = std::fs::remove_file(&tmp.0 .0);
                return Err(e.to_string());
            }
        }
        set_mode(path, 0o600);
        tmp.0.clear();
        Ok(())
    }

    /// Writes another file of the config dir (0600).
    pub fn write_named(&self, name: &str, data: &[u8]) -> Result<(), String> {
        self.write_file(&self.dir.join(name), data)
    }

    /// Reads another file of the config dir.
    pub fn read_named(&self, name: &str) -> std::io::Result<Vec<u8>> {
        std::fs::read(self.dir.join(name))
    }

    /// Returns a secret and where it was found (the keychain name or "file").
    pub fn get_secret(&self, context: &str, kind: &str) -> Option<(String, String)> {
        let acct = account(context, kind);
        if let Some(kr) = &self.keyring {
            if let Ok(Some(v)) = kr.get(&acct) {
                if !v.is_empty() {
                    return Some((v, kr.name()));
                }
            }
        }
        let creds = self.load_credentials().ok()?;
        match creds.get(&acct) {
            Some(v) if !v.is_empty() => Some((v.clone(), "file".into())),
            _ => None,
        }
    }

    /// Stores a secret in the keychain, or in credentials.json when the
    /// keychain is unavailable or fails. Returns where the secret went.
    pub fn set_secret(&self, context: &str, kind: &str, secret: &str) -> Result<String, String> {
        let acct = account(context, kind);
        if let Some(kr) = &self.keyring {
            if kr.set(&acct, secret).is_ok() {
                // Never keep a stale copy in the file.
                let _ = self.delete_from_file(&acct);
                return Ok(kr.name());
            }
        }
        let mut creds = self.load_credentials()?;
        creds.insert(acct, secret.to_string());
        self.save_credentials(&creds)?;
        Ok("file".into())
    }

    /// Removes a secret from the keychain and the file.
    pub fn delete_secret(&self, context: &str, kind: &str) -> Result<(), String> {
        let acct = account(context, kind);
        if let Some(kr) = &self.keyring {
            let _ = kr.delete(&acct);
        }
        self.delete_from_file(&acct)
    }

    fn delete_from_file(&self, acct: &str) -> Result<(), String> {
        let mut creds = self.load_credentials()?;
        if creds.remove(acct).is_none() {
            return Ok(());
        }
        self.save_credentials(&creds)
    }

    fn load_credentials(&self) -> Result<BTreeMap<String, String>, String> {
        match std::fs::read(self.credentials_path()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.to_string()),
            Ok(b) if b.is_empty() => Ok(BTreeMap::new()),
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|_| format!("{} is not valid JSON", self.credentials_path().display())),
        }
    }

    fn save_credentials(&self, creds: &BTreeMap<String, String>) -> Result<(), String> {
        if creds.is_empty() {
            return match std::fs::remove_file(self.credentials_path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let mut b = serde_json::to_vec_pretty(creds).map_err(|e| e.to_string())?;
        b.push(b'\n');
        self.write_file(&self.credentials_path(), &b)
    }
}

/// A temp file in dir (0600); the path is cleared once the file was renamed.
struct TempPath(PathBuf);

impl TempPath {
    fn clear(&mut self) {
        self.0 = PathBuf::new();
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

impl std::ops::Deref for TempPath {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

fn tempfile_in(dir: &Path) -> std::io::Result<(TempPath, std::fs::File)> {
    use std::time::{SystemTime, UNIX_EPOCH};
    for i in 0..100u32 {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let p = dir.join(format!(".tmp-{}-{n}-{i}", std::process::id()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&p) {
            Ok(f) => return Ok((TempPath(p), f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("cannot create a temporary file"))
}

#[cfg(unix)]
pub fn set_mode(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
pub fn set_mode(_p: &Path, _mode: u32) {}

/// An in-memory keyring for tests.
#[derive(Default)]
pub struct MemoryKeyring {
    pub secrets: Mutex<BTreeMap<String, String>>,
    /// Makes `set` fail (to test the file fallback).
    pub fail: std::sync::atomic::AtomicBool,
}

impl Keyring for MemoryKeyring {
    fn name(&self) -> String {
        "memory".into()
    }
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.secrets.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("keyring unavailable".into());
        }
        self.secrets
            .lock()
            .unwrap()
            .insert(account.into(), secret.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.secrets.lock().unwrap().remove(account);
        Ok(())
    }
}

/// The OS keychain, or None when there is none or PUSHEE_KEYRING=none/file disables it.
pub fn system_keyring(getenv: &dyn Fn(&str) -> String) -> Option<Arc<dyn Keyring>> {
    if matches!(
        getenv("PUSHEE_KEYRING").as_str(),
        "none" | "file" | "off" | "0"
    ) {
        return None;
    }
    sys::keyring()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_tool(bin: &str, stdin: &str, args: &[&str]) -> Result<(i32, String), String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(stdin.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

/// macOS: the login keychain through /usr/bin/security (Apple-signed, so
/// reading never prompts, also after `brew upgrade`). Secrets go over stdin.
#[cfg(target_os = "macos")]
mod sys {
    use super::*;

    const SECURITY: &str = "/usr/bin/security";

    pub struct MacKeychain;

    pub fn keyring() -> Option<Arc<dyn Keyring>> {
        if Path::new(SECURITY).exists() {
            Some(Arc::new(MacKeychain))
        } else {
            None
        }
    }

    impl Keyring for MacKeychain {
        fn name(&self) -> String {
            "macOS keychain".into()
        }
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            let (code, out) = run_tool(
                SECURITY,
                "",
                &[
                    "find-generic-password",
                    "-s",
                    SERVICE_NAME,
                    "-a",
                    account,
                    "-w",
                ],
            )?;
            match code {
                0 => Ok(Some(out.trim_end_matches(['\r', '\n']).to_string())),
                44 => Ok(None),
                c => Err(format!("security exited with {c}")),
            }
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            let bad = |s: &str| s.contains(['"', '\\', '\n', '\r']);
            if bad(secret) || bad(account) {
                return Err("secret cannot be stored in the keychain".into());
            }
            let line = format!(
                "add-generic-password -U -s \"{SERVICE_NAME}\" -a \"{account}\" -l \"Pushee CLI ({account})\" -w \"{secret}\"\n"
            );
            run_tool(SECURITY, &line, &["-i"])?;
            // Interactive mode does not always report errors in its exit status: read it back.
            match self.get(account)? {
                Some(v) if v == secret => Ok(()),
                _ => Err("keychain write could not be verified".into()),
            }
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            let (code, _) = run_tool(
                SECURITY,
                "",
                &["delete-generic-password", "-s", SERVICE_NAME, "-a", account],
            )?;
            match code {
                0 | 44 => Ok(()),
                c => Err(format!("security exited with {c}")),
            }
        }
    }
}

/// Linux: libsecret's secret-tool (GNOME Keyring, KWallet, ...), attributes
/// service=pushee-cli account=<context>/<kind>.
#[cfg(target_os = "linux")]
mod sys {
    use super::*;

    pub struct SecretTool(String);

    pub fn keyring() -> Option<Arc<dyn Keyring>> {
        let path = std::env::var_os("PATH")?;
        for d in std::env::split_paths(&path) {
            let p = d.join("secret-tool");
            if p.is_file() {
                return Some(Arc::new(SecretTool(p.to_string_lossy().into_owned())));
            }
        }
        None
    }

    impl Keyring for SecretTool {
        fn name(&self) -> String {
            "secret service".into()
        }
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            let (code, out) = run_tool(
                &self.0,
                "",
                &["lookup", "service", SERVICE_NAME, "account", account],
            )?;
            if code == 1 && out.is_empty() {
                return Ok(None);
            }
            if code != 0 {
                return Err(format!("secret-tool exited with {code}"));
            }
            if out.is_empty() {
                return Ok(None);
            }
            Ok(Some(out.trim_end_matches(['\r', '\n']).to_string()))
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            let label = format!("--label=Pushee CLI ({account})");
            let (code, _) = run_tool(
                &self.0,
                secret,
                &["store", &label, "service", SERVICE_NAME, "account", account],
            )?;
            if code == 0 {
                Ok(())
            } else {
                Err(format!("secret-tool exited with {code}"))
            }
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            run_tool(
                &self.0,
                "",
                &["clear", "service", SERVICE_NAME, "account", account],
            )
            .map(|_| ())
        }
    }
}

/// Windows: the Credential Manager (generic credential "pushee-cli:<account>").
#[cfg(windows)]
mod sys {
    use super::*;

    pub struct WinCred;

    pub fn keyring() -> Option<Arc<dyn Keyring>> {
        Some(Arc::new(WinCred))
    }

    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new_with_target(&format!("{SERVICE_NAME}:{account}"), SERVICE_NAME, account)
            .map_err(|e| e.to_string())
    }

    impl Keyring for WinCred {
        fn name(&self) -> String {
            "Windows Credential Manager".into()
        }
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            match entry(account)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            entry(account)?
                .set_password(secret)
                .map_err(|e| e.to_string())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            match entry(account)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod sys {
    use super::*;
    pub fn keyring() -> Option<Arc<dyn Keyring>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perm(p: &Path) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777
        }
        #[cfg(not(unix))]
        {
            let _ = p;
            0o600
        }
    }

    #[test]
    fn file_fallback_permissions() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pushee");
        let s = Store {
            dir: dir.clone(),
            keyring: None,
        };
        assert_eq!(
            s.set_secret("default", SECRET_TOKEN, "12|secret").unwrap(),
            "file"
        );
        s.save(&Config {
            current_context: "default".into(),
            ..Default::default()
        })
        .unwrap();
        if cfg!(unix) {
            assert_eq!(perm(&dir), 0o700);
            assert_eq!(perm(&s.credentials_path()), 0o600);
            assert_eq!(perm(&dir.join("config.json")), 0o600);
        }
        assert_eq!(
            s.get_secret("default", SECRET_TOKEN),
            Some(("12|secret".into(), "file".into()))
        );
        let cfg = std::fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!cfg.contains("secret"));
        assert_eq!(cfg, "{\n  \"current_context\": \"default\"\n}\n");
        s.delete_secret("default", SECRET_TOKEN).unwrap();
        assert!(
            !s.credentials_path().exists(),
            "empty credentials file kept"
        );
        assert_eq!(s.get_secret("default", SECRET_TOKEN), None);
        // No temp files are left behind.
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn keyring_preferred_and_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let kr = Arc::new(MemoryKeyring::default());
        let s = Store {
            dir: tmp.path().into(),
            keyring: Some(kr.clone()),
        };
        assert_eq!(
            s.set_secret("prod", SECRET_REST_KEY, "sk_1").unwrap(),
            "memory"
        );
        assert!(!s.credentials_path().exists());
        assert_eq!(kr.secrets.lock().unwrap()["prod/rest_key"], "sk_1");
        kr.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(s.set_secret("prod", SECRET_TOKEN, "tok").unwrap(), "file");
        assert_eq!(
            s.get_secret("prod", SECRET_TOKEN),
            Some(("tok".into(), "file".into()))
        );
        kr.fail.store(false, std::sync::atomic::Ordering::SeqCst);
        s.set_secret("prod", SECRET_TOKEN, "tok2").unwrap();
        assert!(!s.credentials_path().exists(), "stale file copy kept");
    }

    #[test]
    fn load_empty_corrupt_and_go_format() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Store {
            dir: tmp.path().into(),
            keyring: None,
        };
        assert_eq!(s.load().unwrap().current_context, "");
        std::fs::write(s.config_path(), "{").unwrap();
        assert!(s.load().is_err());
        // A config.json written by the 1.x (Go) CLI.
        std::fs::write(
            s.config_path(),
            r#"{"current_context": "work", "contexts": {"work": {"user_name": "Ada", "user_email": "ada@example.com", "project_id": "p1", "project_name": "Acme", "key_id": "k1"}, "empty": {}}}"#,
        )
        .unwrap();
        let cfg = s.load().unwrap();
        assert_eq!(cfg.current_context, "work");
        assert_eq!(cfg.get("work").unwrap().key_id, "k1");
        s.save(&cfg).unwrap();
        assert_eq!(
            std::fs::read_to_string(s.config_path()).unwrap(),
            "{\n  \"current_context\": \"work\",\n  \"contexts\": {\n    \"empty\": {},\n    \"work\": {\n      \"user_name\": \"Ada\",\n      \"user_email\": \"ada@example.com\",\n      \"project_id\": \"p1\",\n      \"project_name\": \"Acme\",\n      \"key_id\": \"k1\"\n    }\n  }\n}\n"
        );
    }

    #[test]
    fn dir_and_keyring_switch() {
        let get = |k: &str| match k {
            "PUSHEE_CONFIG_DIR" => "/x/y".to_string(),
            "PUSHEE_KEYRING" => "file".to_string(),
            _ => String::new(),
        };
        assert_eq!(dir(&get).unwrap(), PathBuf::from("/x/y"));
        assert!(system_keyring(&get).is_none());
        let home = |k: &str| {
            if k == "HOME" {
                "/home/u".to_string()
            } else {
                String::new()
            }
        };
        let d = dir(&home).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(
                d,
                PathBuf::from("/home/u/Library/Application Support/pushee")
            );
        } else if cfg!(target_os = "linux") {
            assert_eq!(d, PathBuf::from("/home/u/.config/pushee"));
        }
    }

    /// Writes, reads and deletes a secret in the real OS keychain.
    /// Runs only with PUSHEE_TEST_SYSTEM_KEYRING=1.
    #[test]
    fn system_keyring_roundtrip() {
        if std::env::var("PUSHEE_TEST_SYSTEM_KEYRING").as_deref() != Ok("1") {
            return;
        }
        let Some(kr) = sys::keyring() else { return };
        let acct = "selftest/token";
        let _ = kr.delete(acct);
        assert_eq!(kr.get(acct).unwrap(), None);
        kr.set(acct, "12|abc def").unwrap();
        kr.set(acct, "12|updated").unwrap();
        assert_eq!(kr.get(acct).unwrap().as_deref(), Some("12|updated"));
        kr.delete(acct).unwrap();
        assert_eq!(kr.get(acct).unwrap(), None);
    }
}
