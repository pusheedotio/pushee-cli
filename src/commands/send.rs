//! pushee send | test-push

use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::Method;
use serde_json::{json, Map, Value};

use super::{call, decode, kv_map, read_object_file, split_kv};
use crate::api::{Body, Client, Request};
use crate::app::Ctx;
use crate::cli::{split_list, SendArgs};
use crate::error::{usage, Result};
use crate::output::{get, s, sort_keys, str_of, Rows};
use crate::util::parse_duration;

const TARGETING_KEYS: &[&str] = &[
    "all",
    "subscriber_ids",
    "external_ids",
    "segment_id",
    "filters",
];

pub async fn run(c: &Ctx<'_>, a: SendArgs) -> Result<()> {
    let mut payload = match &a.file {
        Some(f) if !f.is_empty() => read_object_file(c, f)?,
        _ => Map::new(),
    };
    // A given flag overrides the file; an empty value clears the field.
    let mut str_field = |key: &str, val: &Option<String>| {
        if let Some(v) = val {
            payload.insert(
                key.into(),
                if v.is_empty() {
                    Value::Null
                } else {
                    Value::String(v.clone())
                },
            );
        }
    };
    str_field("title", &a.title);
    str_field("body", &a.body);
    str_field("image_url", &a.image_url);
    str_field("collapse_id", &a.collapse_id);
    str_field("thread_id", &a.thread_id);
    str_field("android_channel_id", &a.android_channel_id);
    str_field("ios_interruption_level", &a.ios_interruption_level);
    str_field("template_id", &a.template);

    if !a.data.is_empty() {
        let m = kv_map(&a.data, false)?;
        let mut merged = match payload.remove("data") {
            Some(Value::Object(o)) => o,
            _ => Map::new(),
        };
        merged.extend(m);
        payload.insert("data".into(), Value::Object(merged));
    }
    if !a.action.is_empty() {
        let mut list = vec![];
        for act in &a.action {
            let (id, t) = split_kv(act).map_err(|e| usage(format!("--action: {e}")))?;
            list.push(json!({"id": id, "title": t}));
        }
        payload.insert("actions".into(), Value::Array(list));
    }
    if !a.localized_title.is_empty() || !a.localized_body.is_empty() {
        let mut loc = match payload.remove("localized") {
            Some(Value::Object(o)) => o,
            _ => Map::new(),
        };
        for (pairs, field) in [(&a.localized_title, "title"), (&a.localized_body, "body")] {
            for pair in pairs {
                let (lang, text) =
                    split_kv(pair).map_err(|e| usage(format!("--localized-{field}: {e}")))?;
                let variant = loc.entry(lang).or_insert_with(|| json!({}));
                if !variant.is_object() {
                    *variant = json!({});
                }
                variant
                    .as_object_mut()
                    .unwrap()
                    .insert(field.into(), Value::String(text));
            }
        }
        payload.insert("localized".into(), Value::Object(loc));
    }

    // Audience: any audience flag replaces the file's audience.
    let external_ids = split_list(&a.external_ids);
    let subscriber_ids = split_list(&a.subscriber_ids);
    if a.all
        || a.segment.is_some()
        || !a.external_ids.is_empty()
        || !a.subscriber_ids.is_empty()
        || a.filters_file.is_some()
    {
        for k in TARGETING_KEYS {
            payload.remove(*k);
        }
        if a.all {
            payload.insert("all".into(), Value::Bool(true));
        }
        if let Some(seg) = super::opt(&a.segment) {
            payload.insert("segment_id".into(), json!(seg));
        }
        if !external_ids.is_empty() {
            payload.insert("external_ids".into(), json!(external_ids));
        }
        if !subscriber_ids.is_empty() {
            payload.insert("subscriber_ids".into(), json!(subscriber_ids));
        }
        if let Some(f) = super::opt(&a.filters_file) {
            let m = read_object_file(c, f)?;
            payload.insert("filters".into(), Value::Object(m));
        }
    }
    let n = count_targeting(&payload);
    if n != 1 {
        return Err(usage(format!(
            "choose exactly one audience: --all, --segment, --external-ids, --subscriber-ids or --filters-file (got {n})"
        )));
    }

    // Schedule.
    if a.at.is_some() && (a.local_time.is_some() || a.local_date.is_some()) {
        return Err(usage("--at and --local-time cannot be combined"));
    }
    if let Some(at) = &a.at {
        let instant = parse_at(c.now(), at)?;
        payload.insert("schedule".into(), json!({"mode": "at", "at": instant}));
    }
    if a.local_date.is_some() && a.local_time.is_none() {
        return Err(usage("--local-date needs --local-time"));
    }
    if let Some(t) = &a.local_time {
        let mut sch = json!({"mode": "local", "time": t});
        if let Some(d) = super::opt(&a.local_date) {
            sch["date"] = json!(d);
        }
        payload.insert("schedule".into(), sch);
    }
    if let Some(n) = a.throttle_per_minute {
        payload.insert("throttle_per_minute".into(), json!(n));
    }
    if a.ignore_frequency_cap {
        payload.insert("ignore_frequency_cap".into(), Value::Bool(true));
    }
    let missing = |k: &str| payload.get(k).is_none_or(|v| v.is_null());
    if !a.dry_run && missing("title") && missing("template_id") {
        return Err(usage("--title is required (or --template)"));
    }

    let client = c.rest()?;
    if a.dry_run {
        return audience_estimate(c, &client, &payload).await;
    }
    let mut req = Request::new(Method::POST, "/notifications");
    req.body = Body::Json(sort_keys(Value::Object(payload)));
    if let Some(k) = super::opt(&a.idempotency_key) {
        req.headers.push(("Idempotency-Key".into(), k.into()));
    }
    let resp = client.send(req).await?;
    let id = s(&decode(&resp.body), "id");
    if resp
        .headers
        .get("Idempotent-Replayed")
        .and_then(|v| v.to_str().ok())
        == Some("true")
    {
        c.info(&format!(
            "Idempotency key already used with the same request: this is the original notification {id}; nothing was sent again."
        ));
    }
    if a.watch {
        c.info(&format!("Notification {id} created."));
        return super::notifications::watch(c, &client, &id, a.interval, Duration::ZERO).await;
    }
    c.render(&resp.body, |v| {
        let out = format!("Notification {} {}.\n", s(v, "id"), s(v, "status"));
        c.out(&out);
        c.info(&format!(
            "Follow it with `pushee notifications watch {}`.",
            s(v, "id")
        ));
        Ok(String::new())
    })
}

fn count_targeting(payload: &Map<String, Value>) -> usize {
    TARGETING_KEYS
        .iter()
        .filter(|k| match payload.get(**k) {
            None | Some(Value::Null) => false,
            Some(Value::Bool(false)) => **k != "all",
            _ => true,
        })
        .count()
}

/// Accepts RFC 3339 with an offset, or "+<duration>" from now.
pub fn parse_at(now: DateTime<Utc>, s: &str) -> Result<String> {
    if let Some(rest) = s.strip_prefix('+') {
        let d = parse_duration(rest).map_err(|e| usage(format!("--at {s:?}: {e}")))?;
        let t =
            now + chrono::Duration::from_std(d).map_err(|e| usage(format!("--at {s:?}: {e}")))?;
        return Ok(t.to_rfc3339_opts(SecondsFormat::Secs, true));
    }
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true))
        .map_err(|_| {
            usage(format!(
                "--at {s:?} must be RFC 3339 with an offset, e.g. 2026-12-24T09:00:00Z, or +2h"
            ))
        })
}

/// Calls POST /cli/audience with the audience part of the payload.
async fn audience_estimate(
    c: &Ctx<'_>,
    client: &Client,
    payload: &Map<String, Value>,
) -> Result<()> {
    let mut body = Map::new();
    for k in TARGETING_KEYS {
        if let Some(v) = payload.get(*k).filter(|v| !v.is_null()) {
            body.insert(k.to_string(), v.clone());
        }
    }
    let raw = call(
        client,
        Method::POST,
        "/cli/audience",
        vec![],
        Some(Value::Object(body)),
    )
    .await?;
    c.render(&raw, |v| {
        let mut out = format!(
            "Dry run: nothing was sent.\nRecipients: {}\n",
            s(v, "recipients")
        );
        if let Some(Value::Object(bp)) = get(v, "by_platform") {
            if !bp.is_empty() {
                let mut keys: Vec<&String> = bp.keys().collect();
                keys.sort();
                let mut t = Rows::new(&["PLATFORM", "RECIPIENTS"]);
                for k in keys {
                    t.add(vec![k.clone(), str_of(bp.get(k))]);
                }
                out.push_str(&t.render());
            }
        }
        Ok(out)
    })
}

pub async fn test_push(
    c: &Ctx<'_>,
    device: Option<String>,
    title: String,
    body: String,
    no_watch: bool,
    interval: Duration,
) -> Result<()> {
    let device = match device.filter(|d| !d.is_empty()) {
        Some(d) => d,
        None => return Err(usage("--device <subscriber id> is required")),
    };
    let client = c.rest()?;
    let mut payload =
        json!({"title": title, "subscriber_ids": [device], "ignore_frequency_cap": true});
    if !body.is_empty() {
        payload["body"] = json!(body);
    }
    let raw = call(
        &client,
        Method::POST,
        "/notifications",
        vec![],
        Some(payload),
    )
    .await?;
    let id = s(&decode(&raw), "id");
    if no_watch {
        return c.render(&raw, |v| {
            Ok(format!("Notification {id} {}.\n", s(v, "status")))
        });
    }
    c.info(&format!("Test notification {id} created for {device}."));
    super::notifications::watch(c, &client, &id, interval, Duration::from_secs(300)).await
}
