//! Errors, exit codes and how they are printed.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{json, Value};

use crate::util::{fmt_duration, round};

/// Exit codes. They are part of the public interface (docs/public/cli.md).
pub const EXIT_OK: i32 = 0;
pub const EXIT_GENERAL: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_AUTH: i32 = 3;
pub const EXIT_NOT_FOUND: i32 = 4;
pub const EXIT_VALIDATION: i32 = 5;
pub const EXIT_RATE_LIMITED: i32 = 6;
pub const EXIT_SERVER: i32 = 7;
pub const EXIT_CONFLICT: i32 = 8;
pub const EXIT_FAILED: i32 = 9;
pub const EXIT_INTERRUPTED: i32 = 130;

/// A failed API call: a non-2xx answer or a network failure.
#[derive(Debug, Clone, Default)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
    /// "code" or "error" field of the body, when present.
    pub code: String,
    pub errors: BTreeMap<String, Vec<String>>,
    /// The REST key scope a 403 asked for, when present.
    pub required_scope: String,
    pub retry_after: Duration,
    pub body: Vec<u8>,
    /// Set for network failures (status is 0 then).
    pub network: Option<String>,
}

impl ApiError {
    pub fn is_network(&self) -> bool {
        self.network.is_some()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(n) = &self.network {
            return write!(f, "network error: {n}");
        }
        let msg = if self.message.is_empty() {
            status_text(self.status).to_string()
        } else {
            self.message.clone()
        };
        write!(f, "{msg} (HTTP {})", self.status)
    }
}

impl std::error::Error for ApiError {}

fn status_text(s: u16) -> &'static str {
    match s {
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
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// Every error a command can end with.
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// A message with an exit code.
    #[error("{1}")]
    Exit(i32, String),
    /// Only sets the exit code (the message was already printed).
    #[error("exit status {0}")]
    Silent(i32),
    #[error("{0}")]
    Api(Box<ApiError>),
    #[error("interrupted")]
    Interrupted,
}

pub type Result<T> = std::result::Result<T, CliError>;

impl From<ApiError> for CliError {
    fn from(e: ApiError) -> Self {
        CliError::Api(Box::new(e))
    }
}

impl From<Box<ApiError>> for CliError {
    fn from(e: Box<ApiError>) -> Self {
        CliError::Api(e)
    }
}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        CliError::Exit(EXIT_GENERAL, e.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(e: serde_json::Error) -> Self {
        CliError::Exit(EXIT_GENERAL, e.to_string())
    }
}

/// An error with an exit code.
pub fn exitf(code: i32, msg: impl Into<String>) -> CliError {
    CliError::Exit(code, msg.into())
}

/// A usage error (exit code 2).
pub fn usage(msg: impl Into<String>) -> CliError {
    CliError::Exit(EXIT_USAGE, msg.into())
}

/// A general error (exit code 1).
pub fn general(msg: impl Into<String>) -> CliError {
    CliError::Exit(EXIT_GENERAL, msg.into())
}

/// Maps an API error to an exit code.
pub fn status_exit_code(e: &ApiError) -> i32 {
    if e.is_network() {
        return EXIT_SERVER;
    }
    match e.status {
        401 | 403 => EXIT_AUTH,
        404 => EXIT_NOT_FOUND,
        409 => EXIT_CONFLICT,
        422 => EXIT_VALIDATION,
        429 => EXIT_RATE_LIMITED,
        s if s >= 500 => EXIT_SERVER,
        _ => EXIT_GENERAL,
    }
}

/// Maps an error to the process exit code.
pub fn exit_code(err: &CliError) -> i32 {
    match err {
        CliError::Exit(c, _) | CliError::Silent(c) => *c,
        CliError::Api(e) => status_exit_code(e),
        CliError::Interrupted => EXIT_INTERRUPTED,
    }
}

/// The stable machine-readable name of an exit code.
pub fn code_name(code: i32) -> &'static str {
    match code {
        EXIT_OK => "ok",
        EXIT_USAGE => "usage",
        EXIT_AUTH => "auth",
        EXIT_NOT_FOUND => "not_found",
        EXIT_VALIDATION => "validation",
        EXIT_RATE_LIMITED => "rate_limited",
        EXIT_SERVER => "server",
        EXIT_CONFLICT => "conflict",
        EXIT_FAILED => "failed",
        EXIT_INTERRUPTED => "interrupted",
        _ => "error",
    }
}

/// The human-readable error text (empty for silent errors).
pub fn human(err: &CliError) -> String {
    let e = match err {
        CliError::Silent(_) => return String::new(),
        CliError::Interrupted => return "Interrupted.\n".into(),
        CliError::Exit(_, m) => return format!("Error: {m}\n"),
        CliError::Api(e) => e,
    };
    if let Some(n) = &e.network {
        return format!("Error: {n}\nCheck your connection; `pushee doctor` runs a full check.\n");
    }
    let msg = if e.message.is_empty() {
        format!("the server answered HTTP {}", e.status)
    } else {
        e.message.clone()
    };
    let mut out = format!("Error: {msg} (HTTP {})\n", e.status);
    for (k, msgs) in &e.errors {
        for m in msgs {
            if *m == msg {
                out.push_str(&format!("  {k}\n"));
            } else {
                out.push_str(&format!("  {k}: {m}\n"));
            }
        }
    }
    match e.status {
        403 if !e.required_scope.is_empty() => out.push_str(&format!(
            "The REST key lacks the {} scope. Create a key with that scope in the dashboard (API keys) and pass it with --api-key / PUSHEE_API_KEY, or run `pushee projects use` to mint a new CLI key.\n",
            e.required_scope
        )),
        401 => out.push_str("The token or REST key was not accepted. Run `pushee login` (and `pushee projects use`), or check --api-key / PUSHEE_API_KEY.\n"),
        429 => {
            if e.retry_after > Duration::ZERO {
                out.push_str(&format!(
                    "Rate limited. Retry after {}.\n",
                    fmt_duration(round(e.retry_after, Duration::from_secs(1)))
                ));
            } else {
                out.push_str("Rate limited. Retry later.\n");
            }
        }
        _ => {}
    }
    out
}

/// The machine-readable error object written to stderr with --json:
/// `{"error": {"code", "exit_code", "message", ...}}`.
pub fn machine(err: &CliError) -> Option<Value> {
    let code = exit_code(err);
    let mut obj = serde_json::Map::new();
    obj.insert("code".into(), json!(code_name(code)));
    obj.insert("exit_code".into(), json!(code));
    match err {
        CliError::Silent(_) => return None,
        CliError::Interrupted => {
            obj.insert("message".into(), json!("interrupted"));
        }
        CliError::Exit(_, m) => {
            obj.insert("message".into(), json!(m));
        }
        CliError::Api(e) => {
            if let Some(n) = &e.network {
                obj.insert("code".into(), json!("network"));
                obj.insert("message".into(), json!(n));
            } else {
                let msg = if e.message.is_empty() {
                    format!("the server answered HTTP {}", e.status)
                } else {
                    e.message.clone()
                };
                obj.insert("message".into(), json!(msg));
                obj.insert("status".into(), json!(e.status));
                if !e.code.is_empty() {
                    obj.insert("api_code".into(), json!(e.code));
                }
                if !e.errors.is_empty() {
                    obj.insert("errors".into(), json!(e.errors));
                }
                if !e.required_scope.is_empty() {
                    obj.insert("required_scope".into(), json!(e.required_scope));
                }
                if e.retry_after > Duration::ZERO {
                    obj.insert("retry_after_seconds".into(), json!(e.retry_after.as_secs()));
                }
            }
        }
    }
    Some(json!({ "error": Value::Object(obj) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes() {
        for (status, want) in [
            (400, EXIT_GENERAL),
            (401, EXIT_AUTH),
            (403, EXIT_AUTH),
            (404, EXIT_NOT_FOUND),
            (409, EXIT_CONFLICT),
            (422, EXIT_VALIDATION),
            (429, EXIT_RATE_LIMITED),
            (500, EXIT_SERVER),
            (502, EXIT_SERVER),
            (503, EXIT_SERVER),
        ] {
            let e = CliError::from(ApiError {
                status,
                ..Default::default()
            });
            assert_eq!(exit_code(&e), want, "HTTP {status}");
        }
        let net = CliError::from(ApiError {
            network: Some("refused".into()),
            ..Default::default()
        });
        assert_eq!(exit_code(&net), EXIT_SERVER);
        assert_eq!(exit_code(&usage("bad")), EXIT_USAGE);
        assert_eq!(exit_code(&exitf(EXIT_FAILED, "failed")), EXIT_FAILED);
        assert_eq!(exit_code(&CliError::Interrupted), EXIT_INTERRUPTED);
        assert_eq!(exit_code(&general("plain")), EXIT_GENERAL);
    }

    #[test]
    fn machine_errors_are_stable() {
        let e = CliError::from(ApiError {
            status: 422,
            message: "Invalid.".into(),
            errors: [("title".to_string(), vec!["required".to_string()])]
                .into_iter()
                .collect(),
            ..Default::default()
        });
        let v = machine(&e).unwrap();
        assert_eq!(v["error"]["code"], "validation");
        assert_eq!(v["error"]["exit_code"], 5);
        assert_eq!(v["error"]["status"], 422);
        assert_eq!(v["error"]["errors"]["title"][0], "required");
        assert!(machine(&CliError::Silent(1)).is_none());
    }
}
