//! Canned API answers, shaped like the examples in docs/api.md.
#![allow(dead_code)]

pub fn notification_json() -> String {
    [r#"{
  "id": "01jnotif00000000000000000a",
  "status": "queued",
  "schedule": {"mode": "now", "at": null, "time": null, "date": null},
  "recipient_count": null,
  "sent_count": 0,
  "failed_count": 0,
  "received_count": 0,
  "opened_count": 0,
  "clicked_count": 0,
  "error_code": null,
  "created_at": "2026-11-02T09:30:00+00:00",
  "started_at": null,
  "finished_at": null,
  "cancelled_at": null,
  "targeting": {"type": "all"},
  "title": "Order shipped",
  "body": "Your order #1042 is on its way."
}"#
    .to_string()]
    .concat()
}

pub fn notification_list_json() -> String {
    [r#"{
  "data": [
    {
      "id": "01jnotif00000000000000000a",
      "status": "sent",
      "schedule": {"mode": "now", "at": null, "time": null, "date": null},
      "recipient_count": 1234,
      "sent_count": 1200,
      "failed_count": 3,
      "received_count": 900,
      "opened_count": 120,
      "clicked_count": 15,
      "error_code": null,
      "created_at": "2026-11-02T09:30:00+00:00",
      "started_at": "2026-11-02T09:30:01+00:00",
      "finished_at": "2026-11-02T09:31:00+00:00",
      "cancelled_at": null,
      "targeting": {"type": "segment", "name": "Germany on iOS", "count": 2},
      "title": "Order shipped",
      "body": "Your order #1042 is on its way."
    },
    {
      "id": "01jnotif00000000000000000b",
      "status": "scheduled",
      "schedule": {"mode": "local", "at": null, "time": "09:30", "date": null},
      "recipient_count": null,
      "sent_count": 0,
      "failed_count": 0,
      "received_count": 0,
      "opened_count": 0,
      "clicked_count": 0,
      "error_code": null,
      "created_at": "2026-11-01T08:00:00+00:00",
      "started_at": null,
      "finished_at": null,
      "cancelled_at": null,
      "targeting": {"type": "all"},
      "title": "Good morning, this title is quite a bit longer than forty characters",
      "body": null
    }
  ],
  "next_cursor": "01jnotif00000000000000000b"
}"#
    .to_string()]
    .concat()
}

pub fn subscriber_json() -> String {
    [r#"{
  "id": "01jsub0000000000000000000a",
  "platform": "android",
  "app_identifier": "com.acme.app",
  "external_id": "user-42",
  "identity_verified": false,
  "language": "de-DE",
  "country": "DE",
  "timezone": "Europe/Berlin",
  "status": "active",
  "notifications_enabled": true,
  "sdk_version": "1.2.3",
  "app_version": null,
  "os_version": null,
  "device_model": null,
  "last_seen_at": "2026-11-02T09:00:00+00:00",
  "created_at": "2026-11-02T09:30:00+00:00",
  "tags": {"beta": "true", "plan": "pro"}
}"#
    .to_string()]
    .concat()
}

pub fn subscriber_list_json() -> String {
    [
        r#"{"data": ["#.to_string(),
        subscriber_json(),
        r#"], "next_cursor": null}"#.to_string(),
    ]
    .concat()
}

pub fn segment_json() -> String {
    [r#"{
  "id": "01jseg0000000000000000000a",
  "name": "Germany on iOS",
  "definition": {"match": "all", "rules": [{"field": "platform", "op": "eq", "value": "ios"}, {"field": "country", "op": "eq", "value": "DE"}]},
  "created_at": "2026-11-02T09:30:00+00:00",
  "updated_at": "2026-11-02T09:30:00+00:00",
  "estimated_count": 1
}"#.to_string()].concat()
}

pub fn template_json() -> String {
    [r#"{
  "id": "01jtpl0000000000000000000a",
  "name": "Order shipped",
  "title": "Your order shipped",
  "body": "Track it in the app.",
  "image_url": null,
  "data": {"url": "acme://orders"},
  "actions": null,
  "collapse_id": null,
  "thread_id": "orders",
  "ios_interruption_level": null,
  "android_channel_id": null,
  "localized": null,
  "created_at": "2026-11-02T09:30:00+00:00",
  "updated_at": "2026-11-02T09:30:00+00:00"
}"#
    .to_string()]
    .concat()
}

pub fn webhook_json() -> String {
    [r#"{
  "id": "01jhook000000000000000000a",
  "url": "https://hooks.example.com/pushee",
  "description": "CRM sync",
  "enabled": true,
  "events": ["notification.sent", "notification.failed"],
  "disabled_reason": null,
  "disabled_at": null,
  "consecutive_failures": 0,
  "last_attempt_at": null,
  "last_success_at": null,
  "last_status_code": null,
  "previous_secret_expires_at": null,
  "created_at": "2026-12-06T10:00:00+00:00",
  "updated_at": "2026-12-06T10:00:00+00:00"
}"#
    .to_string()]
    .concat()
}

pub fn webhook_with_secret_json() -> String {
    [r#"{"id": "01jhook000000000000000000a", "url": "https://hooks.example.com/pushee", "enabled": true, "events": ["*"], "secret": "whsec_abc"}"#.to_string()].concat()
}

pub fn import_json() -> String {
    [r#"{
  "id": "01jimp0000000000000000000a",
  "status": "queued",
  "platform": "ios",
  "app_identifier": "com.acme.app",
  "file_name": "export.csv",
  "total_rows": 5,
  "processed_rows": 0,
  "imported": 0,
  "existing": 0,
  "reported": 0,
  "opted_out": 0,
  "limit_reached": false,
  "failure": null,
  "failure_message": null,
  "created_at": "2026-11-02T09:30:00+00:00",
  "started_at": null,
  "finished_at": null
}"#
    .to_string()]
    .concat()
}

pub fn journey_json() -> String {
    [r#"{"id": "01jjour000000000000000000a", "name": "Onboarding", "description": null, "status": "active", "trigger": "api", "version": 1, "activated_at": "2026-11-02T09:30:00+00:00", "created_at": "2026-11-02T09:30:00+00:00", "updated_at": "2026-11-02T09:30:00+00:00"}"#.to_string()].concat()
}

pub fn user_json() -> String {
    [r#"{"external_id": "user/42", "identity_verified": false, "aliases": {"crm_id": "C-1009"}, "subscriber_count": 1, "subscribers": ["#.to_string(), subscriber_json(), r#"]}"#.to_string()].concat()
}

pub fn erasure_json() -> String {
    [r#"{"id": "01jeras000000000000000000a", "status": "queued", "deleted": 0, "created_at": "2026-12-07T10:00:00+00:00", "finished_at": null}"#.to_string()].concat()
}

pub fn email_json() -> String {
    [r#"{"id": "01jmail000000000000000000a", "kind": "transactional", "status": "queued", "subject": "Your receipt", "counts": {"recipients": 1, "sent": 0, "failed": 0}, "created_at": "2026-12-01T09:30:00+00:00"}"#.to_string()].concat()
}

pub fn apps_json() -> String {
    [r#"{"data": [
  {"id": "01japp0000000000000000000a", "platform": "ios", "identifier": "com.acme.app", "hasCredentials": true, "credentialsVerifiedAt": "2026-12-01T09:00:00+00:00", "credentialsError": null, "keyId": "ABC123"},
  {"id": "01japp0000000000000000000b", "platform": "android", "identifier": "com.acme.app", "hasCredentials": true, "credentialsVerifiedAt": null, "credentialsError": null}
]}"#.to_string()].concat()
}
