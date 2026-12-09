//! Renders API answers as tables, JSON or YAML.
//!
//! JSON from the API is re-indented byte for byte (key order, number text and
//! string escapes stay exactly as the server sent them). YAML keeps the key
//! order and quotes only values a YAML 1.1 reader could misread.

use serde_json::{Map, Value};

/// An output format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Table,
    Json,
    Yaml,
}

/// Validates a --output value.
pub fn parse_format(s: &str) -> Result<Format, String> {
    match s.to_lowercase().as_str() {
        "" | "table" | "text" => Ok(Format::Table),
        "json" => Ok(Format::Json),
        "yaml" | "yml" => Ok(Format::Yaml),
        _ => Err(format!(
            "unknown output format {s:?} (use table, json or yaml)"
        )),
    }
}

/// Parses JSON keeping key order and number text.
pub fn decode(raw: &[u8]) -> Result<Value, serde_json::Error> {
    serde_json::from_slice(raw)
}

fn trim(raw: &[u8]) -> &[u8] {
    let start = raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(raw.len());
    let end = raw
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |e| e + 1);
    &raw[start..end]
}

/// Pretty-prints raw JSON exactly as sent (two-space indent, trailing newline).
pub fn json_pretty(raw: &[u8]) -> Result<String, serde_json::Error> {
    let raw = trim(raw);
    let raw: &[u8] = if raw.is_empty() { b"null" } else { raw };
    // Validate first; the indenter below assumes well-formed input.
    serde_json::from_slice::<serde::de::IgnoredAny>(raw)?;
    let mut out = String::with_capacity(raw.len() * 2);
    let text = String::from_utf8_lossy(raw);
    let chars: Vec<char> = text.chars().collect();
    let mut depth = 0usize;
    let mut i = 0;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' => {
                out.push(c);
                i += 1;
                while i < chars.len() {
                    let d = chars[i];
                    out.push(d);
                    i += 1;
                    if d == '\\' && i < chars.len() {
                        out.push(chars[i]);
                        i += 1;
                    } else if d == '"' {
                        break;
                    }
                }
                continue;
            }
            '{' | '[' => {
                let close = if c == '{' { '}' } else { ']' };
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == close {
                    out.push(c);
                    out.push(close);
                    i = j + 1;
                    continue;
                }
                out.push(c);
                depth += 1;
                newline(&mut out, depth);
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(',');
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
        i += 1;
    }
    out.push('\n');
    Ok(out)
}

/// Serializes a value compactly the way Go's encoding/json does (`<`, `>`, `&`
/// and U+2028/U+2029 escaped).
pub fn to_compact(v: &Value) -> String {
    let s = serde_json::to_string(v).unwrap_or_else(|_| "null".into());
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut escaped = false;
    for c in s.chars() {
        if in_str {
            if escaped {
                escaped = false;
                out.push(c);
                continue;
            }
            match c {
                '\\' => {
                    escaped = true;
                    out.push(c);
                }
                '"' => {
                    in_str = false;
                    out.push(c);
                }
                '<' => out.push_str("\\u003c"),
                '>' => out.push_str("\\u003e"),
                '&' => out.push_str("\\u0026"),
                '\u{2028}' => out.push_str("\\u2028"),
                '\u{2029}' => out.push_str("\\u2029"),
                c => out.push(c),
            }
        } else {
            if c == '"' {
                in_str = true;
            }
            out.push(c);
        }
    }
    out
}

/// Writes a CLI-built value in a machine format.
pub fn encode(format: Format, v: &Value) -> String {
    let raw = to_compact(v);
    match format {
        Format::Yaml => yaml(raw.as_bytes()).unwrap_or_default(),
        _ => json_pretty(raw.as_bytes()).unwrap_or_default(),
    }
}

/// Builds an object with sorted keys (what Go's map encoding produces).
pub fn sorted(pairs: Vec<(&str, Value)>) -> Value {
    let mut pairs = pairs;
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Value::Object(m)
}

/// Builds an object keeping the given key order (Go structs).
pub fn ordered(pairs: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Value::Object(m)
}

/// Recursively sorts object keys.
pub fn sort_keys(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<(String, Value)> = m.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, sort_keys(v)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sort_keys).collect()),
        v => v,
    }
}

/// `"" -> null`, anything else a string.
pub fn nullable(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        Value::String(s.to_string())
    }
}

// ---------------------------------------------------------------- YAML

/// Converts raw JSON to block-style YAML, keeping key order.
pub fn yaml(raw: &[u8]) -> Result<String, serde_json::Error> {
    let raw = trim(raw);
    let raw: &[u8] = if raw.is_empty() { b"null" } else { raw };
    let v: Value = serde_json::from_slice(raw)?;
    let mut out = String::new();
    write_node(&v, 0, false, &mut out);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

fn pad(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}

fn is_block(v: &Value) -> bool {
    match v {
        Value::Object(m) => !m.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => false,
    }
}

fn write_node(v: &Value, indent: usize, inline_first: bool, out: &mut String) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            for (i, (k, val)) in m.iter().enumerate() {
                if i > 0 || !inline_first {
                    pad(out, indent);
                }
                out.push_str(&yaml_string(k));
                out.push(':');
                if is_block(val) {
                    out.push('\n');
                    write_node(val, indent + 2, false, out);
                } else {
                    out.push(' ');
                    out.push_str(&yaml_scalar(val));
                    out.push('\n');
                }
            }
        }
        Value::Array(a) if !a.is_empty() => {
            for (i, item) in a.iter().enumerate() {
                if i > 0 || !inline_first {
                    pad(out, indent);
                }
                out.push_str("- ");
                if is_block(item) {
                    write_node(item, indent + 2, true, out);
                } else {
                    out.push_str(&yaml_scalar(item));
                    out.push('\n');
                }
            }
        }
        v => {
            out.push_str(&yaml_scalar(v));
            out.push('\n');
        }
    }
}

fn yaml_scalar(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => yaml_string(s),
        Value::Object(_) => "{}".into(),
        Value::Array(_) => "[]".into(),
    }
}

/// Reports whether a plain YAML scalar could be read as a non-string.
pub fn ambiguous(v: &str) -> bool {
    if v.is_empty() || v.chars().any(|c| ":#{}[],&*!|>'\"%@`".contains(c)) {
        return true;
    }
    if matches!(
        v.to_lowercase().as_str(),
        "y" | "n" | "yes" | "no" | "on" | "off" | "true" | "false" | "null" | "~"
    ) {
        return true;
    }
    "0123456789+-.".contains(v.chars().next().unwrap_or(' '))
}

fn yaml_string(s: &str) -> String {
    let needs_quotes = ambiguous(s)
        || s.starts_with(' ')
        || s.ends_with(' ')
        || s.starts_with('?')
        || s.chars().any(|c| c.is_control());
    if !needs_quotes {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\x{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------- tables

/// A simple table, rendered like Go's tabwriter (padding 2).
#[derive(Default)]
pub struct Rows {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Rows {
    pub fn new(headers: &[&str]) -> Self {
        Rows {
            headers: headers.iter().map(|s| s.to_string()).collect(),
            rows: vec![],
        }
    }

    pub fn add(&mut self, cells: Vec<String>) {
        self.rows
            .push(cells.into_iter().map(|c| sanitize(&c)).collect());
    }

    pub fn render(&self) -> String {
        let mut lines: Vec<Vec<String>> = vec![];
        if !self.headers.is_empty() {
            lines.push(self.headers.clone());
        }
        lines.extend(self.rows.iter().cloned());
        align(&lines)
    }
}

fn width(s: &str) -> usize {
    s.chars().count()
}

/// Aligns cells: every cell but the last of a line is padded to the column width + 2.
fn align(lines: &[Vec<String>]) -> String {
    let cols = lines.iter().map(|l| l.len()).max().unwrap_or(0);
    let mut widths = vec![0usize; cols];
    for l in lines {
        for (i, c) in l.iter().enumerate() {
            if i + 1 < l.len() {
                widths[i] = widths[i].max(width(c));
            }
        }
    }
    let mut out = String::new();
    for l in lines {
        for (i, c) in l.iter().enumerate() {
            out.push_str(c);
            if i + 1 < l.len() {
                pad(&mut out, widths[i] + 2 - width(c));
            }
        }
        out.push('\n');
    }
    out
}

/// Renders "key:  value" lines for a single object.
pub fn kv(pairs: &[(String, String)]) -> String {
    let lines: Vec<Vec<String>> = pairs
        .iter()
        .map(|(k, v)| vec![format!("{k}:"), sanitize(v)])
        .collect();
    align(&lines)
}

fn sanitize(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

/// The top-level fields of a JSON object, in API order.
pub fn fields(raw: &[u8]) -> Option<Vec<(String, Value)>> {
    match decode(raw).ok()? {
        Value::Object(m) => Some(m.into_iter().collect()),
        _ => None,
    }
}

/// Formats one value for a table cell; nested values as compact JSON.
pub fn raw_string(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) if s.is_empty() => "-".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(true) => "yes".into(),
        Value::Bool(false) => "no".into(),
        v => serde_json::to_string(v).unwrap_or_default(),
    }
}

/// A JSON object as key/value pairs, nested values compact.
pub fn object_pairs(raw: &[u8]) -> Option<Vec<(String, String)>> {
    Some(
        fields(raw)?
            .into_iter()
            .map(|(k, v)| (k, raw_string(&v)))
            .collect(),
    )
}

/// Walks a dotted path through decoded JSON.
pub fn get<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = cur.as_object()?.get(part)?;
    }
    Some(cur)
}

/// Formats a value for a table cell ("-" for null/empty).
pub fn str_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "-".into(),
        Some(Value::String(s)) if s.is_empty() => "-".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(true)) => "yes".into(),
        Some(Value::Bool(false)) => "no".into(),
        Some(Value::Object(m)) => {
            if m.is_empty() {
                return "-".into();
            }
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            keys.iter()
                .map(|k| format!("{k}={}", str_of(m.get(*k))))
                .collect::<Vec<_>>()
                .join(",")
        }
        Some(Value::Array(a)) => {
            if a.is_empty() {
                return "-".into();
            }
            a.iter()
                .map(|x| str_of(Some(x)))
                .collect::<Vec<_>>()
                .join(",")
        }
    }
}

/// `str_of(get(v, path))`.
pub fn s(v: &Value, path: &str) -> String {
    str_of(get(v, path))
}

/// The "data" array of a list answer (or v itself when it is an array).
pub fn list(v: &Value) -> Vec<Value> {
    if let Value::Array(a) = v {
        return a.clone();
    }
    match get(v, "data") {
        Some(Value::Array(a)) => a.clone(),
        _ => vec![],
    }
}

/// Shortens s to n characters with an ellipsis.
pub fn truncate(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if n == 0 || chars.len() <= n {
        return s.to_string();
    }
    if n <= 1 {
        return chars[..n].iter().collect();
    }
    let mut out: String = chars[..n - 1].iter().collect();
    out.push('…');
    out
}

/// Shortens an ISO 8601 timestamp for tables.
pub fn date(v: Option<&Value>) -> String {
    let s = str_of(v);
    let b = s.as_bytes();
    if b.len() >= 16 && b[10] == b'T' && s.is_char_boundary(16) {
        return format!("{} {}", &s[..10], &s[11..16]);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_keeps_order() {
        let got = yaml(br#"{"z": 1, "a": {"k": "x: y", "b": [1, "2", "yes", "-1", "plain text"]}, "n": null, "t": "09:30"}"#).unwrap();
        let want = "z: 1\na:\n  k: \"x: y\"\n  b:\n    - 1\n    - \"2\"\n    - \"yes\"\n    - \"-1\"\n    - plain text\n\"n\": null\nt: \"09:30\"\n";
        assert_eq!(got, want);
    }

    #[test]
    fn yaml_nested_lists_and_empty() {
        let got =
            yaml(br#"{"a": [], "b": {}, "c": [[1, 2], {"x": {}}], "d": "line\nbreak"}"#).unwrap();
        assert_eq!(
            got,
            "a: []\nb: {}\nc:\n  - - 1\n    - 2\n  - x: {}\nd: \"line\\nbreak\"\n"
        );
    }

    #[test]
    fn json_keeps_order_and_escapes() {
        assert_eq!(
            json_pretty(br#"{"z":1,"a":2}"#).unwrap(),
            "{\n  \"z\": 1,\n  \"a\": 2\n}\n"
        );
        assert_eq!(
            json_pretty(br#" {"s":"a\u00e9\"b,:{","n":1.50,"e":[],"o":{} } "#).unwrap(),
            "{\n  \"s\": \"a\\u00e9\\\"b,:{\",\n  \"n\": 1.50,\n  \"e\": [],\n  \"o\": {}\n}\n"
        );
        assert!(json_pretty(b"{").is_err());
        assert_eq!(json_pretty(b"").unwrap(), "null\n");
    }

    #[test]
    fn compact_escapes_like_go() {
        let v = serde_json::json!({"a": "<b>&"});
        assert_eq!(to_compact(&v), r#"{"a":"\u003cb\u003e\u0026"}"#);
    }

    #[test]
    fn rows_and_kv() {
        let mut r = Rows::new(&["ID", "NAME"]);
        r.add(vec!["1".into(), "tab\tand\nnewline".into()]);
        r.add(vec!["200".into(), "x".into()]);
        assert_eq!(r.render(), "ID   NAME\n1    tab and newline\n200  x\n");
        let pairs =
            object_pairs(br#"{"b": true, "a": null, "c": {"x": 1}, "d": 1.50, "e": ""}"#).unwrap();
        let want: Vec<(String, String)> = [
            ("b", "yes"),
            ("a", "-"),
            ("c", r#"{"x":1}"#),
            ("d", "1.50"),
            ("e", "-"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(pairs, want);
    }

    #[test]
    fn helpers() {
        let v = decode(br#"{"a": {"b": [1, 2]}, "m": {"z": "1", "a": true}, "data": [{"x": 1}]}"#)
            .unwrap();
        assert_eq!(s(&v, "a.b"), "1,2");
        assert_eq!(s(&v, "m"), "a=yes,z=1");
        assert_eq!(s(&v, "nope.x"), "-");
        assert_eq!(list(&v).len(), 1);
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(parse_format("YML"), Ok(Format::Yaml));
        assert!(parse_format("xml").is_err());
    }
}
