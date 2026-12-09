//! The plain REST resources: subscribers, segments, templates, journeys,
//! users, erasures, webhooks, events, emails, sms and live activities.

use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Map, Value};

use super::{add_query, call, decode, kv_map, opt, p, page_query, read_object_file, rest_call};
use crate::api::Request;
use crate::app::Ctx;
use crate::cli::*;
use crate::error::{exitf, general, usage, Result, EXIT_FAILED};
use crate::output::{date, get, kv, list, nullable, s, str_of, truncate, Rows};

async fn get_flat(c: &Ctx<'_>, prefix: &str, id: &str) -> Result<()> {
    let raw = rest_call(c, Method::GET, &p(&[prefix, id]), vec![], None).await?;
    c.render_flat(&raw)
}

async fn get_object(c: &Ctx<'_>, prefix: &str, id: &str) -> Result<()> {
    let raw = rest_call(c, Method::GET, &p(&[prefix, id]), vec![], None).await?;
    c.render_object(&raw)
}

async fn cancel(c: &Ctx<'_>, what: &str, prefix: &str, id: &str, yes: bool) -> Result<()> {
    c.confirm(yes, &format!("Cancel {what} {id}?"))?;
    let raw = rest_call(c, Method::POST, &p(&[prefix, id, "/cancel"]), vec![], None).await?;
    c.done(&raw, &format!("Cancelled {what} {id}."))
}

async fn delete(c: &Ctx<'_>, what: &str, prefix: &str, id: &str, yes: bool) -> Result<()> {
    c.confirm(yes, &format!("Delete {} {id}?", what.to_lowercase()))?;
    let raw = rest_call(c, Method::DELETE, &p(&[prefix, id]), vec![], None).await?;
    c.done(&raw, &format!("{what} {id} deleted."))
}

/// Applies `--set`/`--remove` pairs: removed keys become null.
fn set_remove(set: &[String], remove: &[String], raw: bool) -> Result<Map<String, Value>> {
    let mut m = kv_map(set, raw)?;
    for k in split_list(remove) {
        m.insert(k, Value::Null);
    }
    Ok(m)
}

fn read_opt_file(c: &Ctx<'_>, file: &Option<String>) -> Result<Map<String, Value>> {
    match opt(file) {
        Some(f) => read_object_file(c, f),
        None => Ok(Map::new()),
    }
}

pub async fn subscribers(c: &Ctx<'_>, cmd: SubscribersCmd) -> Result<()> {
    match cmd {
        SubscribersCmd::List {
            page,
            external_id,
            platform,
            status,
            tag,
            identity_verified,
        } => {
            let mut q = page_query(page.limit, &page.cursor);
            add_query(&mut q, "external_id", &external_id);
            add_query(&mut q, "platform", &platform);
            add_query(&mut q, "status", &status);
            add_query(&mut q, "identity_verified", &identity_verified);
            if let Some(t) = opt(&tag) {
                let (k, v) = t
                    .split_once(':')
                    .ok_or_else(|| usage("--tag must be key:value"))?;
                q.push(("tag_key".into(), k.into()));
                q.push(("tag_value".into(), v.into()));
            }
            let raw = rest_call(c, Method::GET, "/subscribers", q, None).await?;
            c.render_list(
                &raw,
                &[
                    "ID",
                    "PLATFORM",
                    "APP",
                    "EXTERNAL ID",
                    "STATUS",
                    "NOTIFICATIONS",
                    "LAST SEEN",
                    "TAGS",
                ],
                |it| {
                    vec![
                        s(it, "id"),
                        s(it, "platform"),
                        s(it, "app_identifier"),
                        s(it, "external_id"),
                        s(it, "status"),
                        s(it, "notifications_enabled"),
                        date(get(it, "last_seen_at")),
                        truncate(&s(it, "tags"), 40),
                    ]
                },
            )
        }
        SubscribersCmd::Get { id } => get_flat(c, "/subscribers/", &id).await,
        SubscribersCmd::Tag { id, set, remove } => {
            let tags = set_remove(&set, &remove, false)?;
            if tags.is_empty() {
                return Err(usage(
                    "nothing to change: use --set key=value and/or --remove key",
                ));
            }
            let raw = rest_call(
                c,
                Method::PUT,
                &p(&["/subscribers/", &id, "/tags"]),
                vec![],
                Some(json!({"tags": tags})),
            )
            .await?;
            c.render_flat(&raw)
        }
        SubscribersCmd::SetExternalId {
            id,
            external_id,
            clear,
        } => {
            let value = match (clear, external_id) {
                (true, None) => Value::Null,
                (false, Some(e)) => Value::String(e),
                _ => return Err(usage("give an external id or --clear")),
            };
            let raw = rest_call(
                c,
                Method::PUT,
                &p(&["/subscribers/", &id, "/external-id"]),
                vec![],
                Some(json!({"external_id": value})),
            )
            .await?;
            c.render_flat(&raw)
        }
        SubscribersCmd::Delete { id, yes } => {
            delete(c, "Subscriber", "/subscribers/", &id, yes).await
        }
        SubscribersCmd::Lookup {
            external_ids,
            verified_only,
        } => {
            let mut body = json!({"external_ids": external_ids});
            if verified_only {
                body["verified_only"] = Value::Bool(true);
            }
            let raw = rest_call(c, Method::POST, "/subscribers/lookup", vec![], Some(body)).await?;
            c.render(&raw, |v| {
                let mut t = Rows::new(&["EXTERNAL ID", "SUBSCRIBER ID", "VERIFIED"]);
                let mut n = 0;
                for entry in list(v) {
                    if let Some(Value::Array(subs)) = get(&entry, "subscribers") {
                        for sub in subs {
                            t.add(vec![
                                s(&entry, "external_id"),
                                s(sub, "id"),
                                s(sub, "identity_verified"),
                            ]);
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    c.out(&t.render());
                }
                if let Some(Value::Array(missing)) = get(v, "missing") {
                    if !missing.is_empty() {
                        c.info(&format!(
                            "No subscribers for: {}",
                            str_of(get(v, "missing"))
                        ));
                    }
                }
                Ok(String::new())
            })
        }
    }
}

pub async fn segments(c: &Ctx<'_>, cmd: SegmentsCmd) -> Result<()> {
    match cmd {
        SegmentsCmd::List => {
            let raw = rest_call(c, Method::GET, "/segments", vec![], None).await?;
            c.render_list(&raw, &["ID", "NAME", "MATCH", "RULES", "CREATED"], |it| {
                let rules = match get(it, "definition.rules") {
                    Some(Value::Array(a)) => a.len(),
                    _ => 0,
                };
                vec![
                    s(it, "id"),
                    s(it, "name"),
                    s(it, "definition.match"),
                    rules.to_string(),
                    date(get(it, "created_at")),
                ]
            })
        }
        SegmentsCmd::Get { id } => get_object(c, "/segments/", &id).await,
        SegmentsCmd::Create { fields } => segment_write(c, fields, None).await,
        SegmentsCmd::Update { id, fields } => segment_write(c, fields, Some(id)).await,
        SegmentsCmd::Delete { id, yes } => delete(c, "Segment", "/segments/", &id, yes).await,
    }
}

async fn segment_write(c: &Ctx<'_>, f: SegmentFields, id: Option<String>) -> Result<()> {
    let mut body = read_opt_file(c, &f.file)?;
    if let Some(n) = opt(&f.name) {
        body.insert("name".into(), json!(n));
    }
    if let Some(d) = opt(&f.definition_file) {
        body.insert("definition".into(), Value::Object(read_object_file(c, d)?));
    }
    if body.is_empty() {
        return Err(usage("give --name and/or --definition-file (or --file)"));
    }
    let raw = match id {
        Some(id) => {
            rest_call(
                c,
                Method::PATCH,
                &p(&["/segments/", &id]),
                vec![],
                Some(Value::Object(body)),
            )
            .await?
        }
        None => {
            let missing = |k: &str| body.get(k).is_none_or(|v| v.is_null());
            if missing("name") || missing("definition") {
                return Err(usage("--name and --definition-file are required"));
            }
            rest_call(
                c,
                Method::POST,
                "/segments",
                vec![],
                Some(Value::Object(body)),
            )
            .await?
        }
    };
    c.render_object(&raw)
}

pub async fn templates(c: &Ctx<'_>, cmd: TemplatesCmd) -> Result<()> {
    match cmd {
        TemplatesCmd::List => {
            let raw = rest_call(c, Method::GET, "/templates", vec![], None).await?;
            c.render_list(&raw, &["ID", "NAME", "TITLE", "UPDATED"], |it| {
                vec![
                    s(it, "id"),
                    s(it, "name"),
                    truncate(&s(it, "title"), 50),
                    date(get(it, "updated_at")),
                ]
            })
        }
        TemplatesCmd::Get { id } => get_object(c, "/templates/", &id).await,
        TemplatesCmd::Create { fields } => template_write(c, fields, None).await,
        TemplatesCmd::Update { id, fields } => template_write(c, fields, Some(id)).await,
        TemplatesCmd::Delete { id, yes } => delete(c, "Template", "/templates/", &id, yes).await,
    }
}

async fn template_write(c: &Ctx<'_>, f: TemplateFields, id: Option<String>) -> Result<()> {
    let mut payload = read_opt_file(c, &f.file)?;
    for (key, v) in [
        ("name", &f.name),
        ("title", &f.title),
        ("body", &f.body),
        ("image_url", &f.image_url),
    ] {
        if let Some(v) = v {
            payload.insert(key.into(), nullable(v));
        }
    }
    if !f.data.is_empty() {
        payload.insert("data".into(), Value::Object(kv_map(&f.data, false)?));
    }
    if payload.is_empty() {
        return Err(usage("nothing to send: give --file or field flags"));
    }
    let raw = match id {
        Some(id) => {
            rest_call(
                c,
                Method::PATCH,
                &p(&["/templates/", &id]),
                vec![],
                Some(Value::Object(payload)),
            )
            .await?
        }
        None => {
            rest_call(
                c,
                Method::POST,
                "/templates",
                vec![],
                Some(Value::Object(payload)),
            )
            .await?
        }
    };
    c.render_object(&raw)
}

fn journey_target(t: &JourneyTarget) -> Result<Value> {
    match (opt(&t.subscriber_id), opt(&t.external_id)) {
        (Some(sub), None) => Ok(json!({"subscriber_id": sub})),
        (None, Some(ext)) => Ok(json!({"external_id": ext})),
        _ => Err(usage(
            "give exactly one of --subscriber-id and --external-id",
        )),
    }
}

pub async fn journeys(c: &Ctx<'_>, cmd: JourneysCmd) -> Result<()> {
    match cmd {
        JourneysCmd::List { page, status } => {
            let mut q = page_query(page.limit, &page.cursor);
            add_query(&mut q, "status", &status);
            let raw = rest_call(c, Method::GET, "/journeys", q, None).await?;
            c.render_list(
                &raw,
                &["ID", "NAME", "STATUS", "TRIGGER", "VERSION", "UPDATED"],
                |it| {
                    vec![
                        s(it, "id"),
                        s(it, "name"),
                        s(it, "status"),
                        s(it, "trigger"),
                        s(it, "version"),
                        date(get(it, "updated_at")),
                    ]
                },
            )
        }
        JourneysCmd::Get { id } => get_object(c, "/journeys/", &id).await,
        JourneysCmd::Stats { id } => {
            let raw = rest_call(
                c,
                Method::GET,
                &p(&["/journeys/", &id, "/stats"]),
                vec![],
                None,
            )
            .await?;
            c.render_flat(&raw)
        }
        JourneysCmd::Enroll { id, target } => {
            let body = journey_target(&target)?;
            let raw = rest_call(
                c,
                Method::POST,
                &p(&["/journeys/", &id, "/enroll"]),
                vec![],
                Some(body),
            )
            .await?;
            c.render_list(
                &raw,
                &["SUBSCRIBER ID", "ENROLLED", "ENROLLMENT ID", "REASON"],
                |it| {
                    vec![
                        s(it, "subscriber_id"),
                        s(it, "enrolled"),
                        s(it, "enrollment_id"),
                        s(it, "reason"),
                    ]
                },
            )
        }
        JourneysCmd::Exit { id, target } => {
            let body = journey_target(&target)?;
            let raw = rest_call(
                c,
                Method::POST,
                &p(&["/journeys/", &id, "/exit"]),
                vec![],
                Some(body),
            )
            .await?;
            c.render(&raw, |v| {
                Ok(format!("Ended {} enrollment(s).\n", s(v, "exited")))
            })
        }
    }
}

pub async fn users(c: &Ctx<'_>, cmd: UsersCmd) -> Result<()> {
    match cmd {
        UsersCmd::Get { external_id } => {
            let raw =
                rest_call(c, Method::GET, &p(&["/users/", &external_id]), vec![], None).await?;
            c.render(&raw, |v| {
                let mut out = kv(&[
                    ("external_id".into(), s(v, "external_id")),
                    ("identity_verified".into(), s(v, "identity_verified")),
                    ("aliases".into(), s(v, "aliases")),
                    ("subscriber_count".into(), s(v, "subscriber_count")),
                ]);
                if let Some(Value::Array(subs)) = get(v, "subscribers") {
                    if !subs.is_empty() {
                        out.push('\n');
                        let mut t =
                            Rows::new(&["SUBSCRIBER ID", "PLATFORM", "APP", "STATUS", "LAST SEEN"]);
                        for sub in subs {
                            t.add(vec![
                                s(sub, "id"),
                                s(sub, "platform"),
                                s(sub, "app_identifier"),
                                s(sub, "status"),
                                date(get(sub, "last_seen_at")),
                            ]);
                        }
                        out.push_str(&t.render());
                    }
                }
                Ok(out)
            })
        }
        UsersCmd::Aliases {
            external_id,
            set,
            remove,
        } => {
            let aliases = set_remove(&set, &remove, true)?;
            if aliases.is_empty() {
                return Err(usage(
                    "nothing to change: use --set label=value and/or --remove label",
                ));
            }
            let raw = rest_call(
                c,
                Method::PUT,
                &p(&["/users/", &external_id, "/aliases"]),
                vec![],
                Some(json!({"aliases": aliases})),
            )
            .await?;
            c.render_flat(&raw)
        }
        UsersCmd::Export { external_id, out } => {
            let raw = rest_call(
                c,
                Method::GET,
                &p(&["/users/", &external_id, "/export"]),
                vec![],
                None,
            )
            .await?;
            if let Some(path) = opt(&out) {
                write_private(path, &raw)?;
                c.info(&format!("Wrote {path}."));
                return Ok(());
            }
            c.render_raw(&raw)
        }
        UsersCmd::Delete {
            external_id,
            yes,
            wait,
        } => {
            c.confirm(
                yes,
                &format!("Erase user {external_id:?} with all devices, events and aliases?"),
            )?;
            let client = c.rest()?;
            let raw = call(
                &client,
                Method::DELETE,
                &p(&["/users/", &external_id]),
                vec![],
                None,
            )
            .await?;
            let id = s(&decode(&raw), "id");
            if !wait {
                return c.render(&raw, |v| {
                    c.out(&format!("Erasure {id} {}.\n", s(v, "status")));
                    c.info(&format!("Check it with `pushee erasures get {id}`."));
                    Ok(String::new())
                });
            }
            loop {
                let resp = client.send(Request::get(p(&["/erasures/", &id]))).await?;
                let st = s(&decode(&resp.body), "status");
                if st == "completed" || st == "failed" {
                    c.render_object(&resp.body)?;
                    if st == "failed" {
                        return Err(exitf(EXIT_FAILED, format!("erasure {id} failed")));
                    }
                    return Ok(());
                }
                c.sleep(Duration::from_secs(2)).await?;
            }
        }
    }
}

/// Writes a file readable only by the user.
pub fn write_private(path: &str, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).map_err(|e| general(format!("open {path}: {e}")))?;
    crate::config::set_mode(std::path::Path::new(path), 0o600);
    Ok(())
}

pub async fn erasures(c: &Ctx<'_>, cmd: ErasuresCmd) -> Result<()> {
    match cmd {
        ErasuresCmd::Get { id } => get_object(c, "/erasures/", &id).await,
    }
}

async fn render_with_secret(c: &Ctx<'_>, raw: &[u8], what: &str) -> Result<()> {
    c.render(raw, |v| {
        Ok(format!(
            "{what} {}.\nSigning secret (shown only once, store it now): {}\n",
            s(v, "id"),
            s(v, "secret")
        ))
    })
}

pub async fn webhooks(c: &Ctx<'_>, cmd: WebhooksCmd) -> Result<()> {
    match cmd {
        WebhooksCmd::List => {
            let raw = rest_call(c, Method::GET, "/webhooks", vec![], None).await?;
            c.render_list(
                &raw,
                &["ID", "URL", "ENABLED", "EVENTS", "LAST STATUS", "FAILURES"],
                |it| {
                    vec![
                        s(it, "id"),
                        s(it, "url"),
                        s(it, "enabled"),
                        truncate(&s(it, "events"), 40),
                        s(it, "last_status_code"),
                        s(it, "consecutive_failures"),
                    ]
                },
            )
        }
        WebhooksCmd::Get { id } => get_object(c, "/webhooks/", &id).await,
        WebhooksCmd::Create {
            url,
            events,
            description,
            disabled,
        } => {
            let events = split_list(&events);
            let url = match opt(&url) {
                Some(u) if !events.is_empty() => u.to_string(),
                _ => return Err(usage("--url and --events are required")),
            };
            let mut body = json!({"url": url, "events": events});
            if let Some(d) = opt(&description) {
                body["description"] = json!(d);
            }
            if disabled {
                body["enabled"] = Value::Bool(false);
            }
            let raw = rest_call(c, Method::POST, "/webhooks", vec![], Some(body)).await?;
            render_with_secret(c, &raw, "Created webhook endpoint").await
        }
        WebhooksCmd::Update {
            id,
            url,
            events,
            description,
            enable,
            disable,
        } => {
            let mut body = Map::new();
            if let Some(u) = url {
                body.insert("url".into(), json!(u));
            }
            if !events.is_empty() {
                body.insert("events".into(), json!(split_list(&events)));
            }
            if let Some(d) = description {
                body.insert("description".into(), nullable(&d));
            }
            if enable && disable {
                return Err(usage("--enable and --disable cannot be combined"));
            }
            if enable {
                body.insert("enabled".into(), Value::Bool(true));
            }
            if disable {
                body.insert("enabled".into(), Value::Bool(false));
            }
            if body.is_empty() {
                return Err(usage("nothing to change"));
            }
            let raw = rest_call(
                c,
                Method::PATCH,
                &p(&["/webhooks/", &id]),
                vec![],
                Some(Value::Object(body)),
            )
            .await?;
            c.render_object(&raw)
        }
        WebhooksCmd::Delete { id, yes } => {
            delete(c, "Webhook endpoint", "/webhooks/", &id, yes).await
        }
        WebhooksCmd::RotateSecret {
            id,
            grace_period_hours,
        } => {
            let mut body = Map::new();
            if let Some(g) = grace_period_hours.filter(|g| *g >= 0) {
                body.insert("grace_period_hours".into(), json!(g));
            }
            let raw = rest_call(
                c,
                Method::POST,
                &p(&["/webhooks/", &id, "/rotate-secret"]),
                vec![],
                Some(Value::Object(body)),
            )
            .await?;
            render_with_secret(c, &raw, "Rotated the secret of webhook endpoint").await
        }
        WebhooksCmd::Test { id } => {
            let raw = rest_call(
                c,
                Method::POST,
                &p(&["/webhooks/", &id, "/test"]),
                vec![],
                None,
            )
            .await?;
            c.render(&raw, |v| {
                Ok(format!(
                    "Queued test event {} (delivery {}).\n",
                    s(v, "event_id"),
                    s(v, "delivery_id")
                ))
            })
        }
        WebhooksCmd::Listen {
            events,
            forward_to,
            print_body,
        } => {
            super::listen::run(
                c,
                split_list(&events),
                opt(&forward_to).map(String::from),
                print_body,
            )
            .await
        }
    }
}

pub async fn events(c: &Ctx<'_>, cmd: EventsCmd) -> Result<()> {
    let EventsCmd::Track {
        name,
        subscriber_id,
        external_id,
        properties,
        value,
        notification,
    } = cmd;
    let (sub, ext) = (opt(&subscriber_id), opt(&external_id));
    if sub.is_some() == ext.is_some() {
        return Err(usage(
            "give exactly one of --subscriber-id and --external-id",
        ));
    }
    let mut ev = Map::new();
    ev.insert("name".into(), json!(name));
    if let Some(s) = sub {
        ev.insert("subscriber_id".into(), json!(s));
    }
    if let Some(e) = ext {
        ev.insert("external_id".into(), json!(e));
    }
    if let Some(props) = opt(&properties) {
        let m: Map<String, Value> = serde_json::from_str(props)
            .map_err(|e| usage(format!("--properties must be a JSON object: {e}")))?;
        ev.insert("properties".into(), Value::Object(m));
    }
    if let Some(v) = opt(&value) {
        let n: serde_json::Number = v.parse().map_err(|_| usage("--value must be a number"))?;
        ev.insert("value".into(), Value::Number(n));
    }
    if let Some(n) = opt(&notification) {
        ev.insert("notification".into(), json!(n));
    }
    let raw = rest_call(
        c,
        Method::POST,
        "/events",
        vec![],
        Some(json!({"events": [ev]})),
    )
    .await?;
    c.render(&raw, |v| {
        Ok(format!("Recorded {} event(s).\n", s(v, "recorded")))
    })
}

pub async fn emails(c: &Ctx<'_>, cmd: EmailsCmd) -> Result<()> {
    match cmd {
        EmailsCmd::List { page, status, kind } => {
            let mut q = page_query(page.limit, &page.cursor);
            add_query(&mut q, "status", &status);
            add_query(&mut q, "kind", &kind);
            let raw = rest_call(c, Method::GET, "/emails", q, None).await?;
            c.render_list(
                &raw,
                &[
                    "ID",
                    "KIND",
                    "STATUS",
                    "SUBJECT",
                    "RECIPIENTS",
                    "SENT",
                    "FAILED",
                    "CREATED",
                ],
                |it| {
                    vec![
                        s(it, "id"),
                        s(it, "kind"),
                        s(it, "status"),
                        truncate(&s(it, "subject"), 40),
                        s(it, "counts.recipients"),
                        s(it, "counts.sent"),
                        s(it, "counts.failed"),
                        date(get(it, "created_at")),
                    ]
                },
            )
        }
        EmailsCmd::Get { id } => get_flat(c, "/emails/", &id).await,
        EmailsCmd::Cancel { id, yes } => cancel(c, "email", "/emails/", &id, yes).await,
    }
}

pub async fn sms(c: &Ctx<'_>, cmd: SmsCmd) -> Result<()> {
    match cmd {
        SmsCmd::Get { id } => get_flat(c, "/sms/", &id).await,
        SmsCmd::Messages { id, status, cursor } => {
            let mut q = page_query(0, &cursor);
            add_query(&mut q, "status", &status);
            let raw = rest_call(c, Method::GET, &p(&["/sms/", &id, "/messages"]), q, None).await?;
            c.render_list(
                &raw,
                &[
                    "ID",
                    "TO",
                    "STATUS",
                    "ATTEMPTS",
                    "ERROR",
                    "SENT",
                    "DELIVERED",
                ],
                |it| {
                    vec![
                        s(it, "id"),
                        s(it, "to"),
                        s(it, "status"),
                        s(it, "attempts"),
                        s(it, "error_code"),
                        date(get(it, "sent_at")),
                        date(get(it, "delivered_at")),
                    ]
                },
            )
        }
        SmsCmd::Cancel { id, yes } => cancel(c, "SMS send", "/sms/", &id, yes).await,
    }
}

pub async fn live_activities(c: &Ctx<'_>, cmd: LiveActivitiesCmd) -> Result<()> {
    match cmd {
        LiveActivitiesCmd::Get { id } => get_flat(c, "/live-activities/", &id).await,
        LiveActivitiesCmd::GetUpdate { id } => get_flat(c, "/live-activity-updates/", &id).await,
    }
}
