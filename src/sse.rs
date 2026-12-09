//! Parses text/event-stream (Server-Sent Events) incrementally.

/// One dispatched event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// "message" when the stream sent no event field.
    pub kind: String,
    pub id: String,
    pub data: String,
}

/// Feed bytes with `push`; complete events come out. A partial event at the
/// end of the stream is never returned, as the spec requires.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    kind: String,
    data: String,
    has_data: bool,
    id: Option<String>,
    /// The last id seen (kept across events).
    pub last_event_id: String,
    /// The last reconnection time sent by the server, in milliseconds (0 if none).
    pub retry: u64,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.buf.extend_from_slice(chunk);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = String::from_utf8_lossy(&line).into_owned();
            if let Some(ev) = self.line(&line) {
                out.push(ev);
            }
        }
        out
    }

    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            if let Some(id) = self.id.take() {
                self.last_event_id = id;
            }
            if !self.has_data && self.kind.is_empty() {
                return None;
            }
            let kind = if self.kind.is_empty() {
                "message".to_string()
            } else {
                std::mem::take(&mut self.kind)
            };
            let ev = Event {
                kind,
                id: self.last_event_id.clone(),
                data: std::mem::take(&mut self.data),
            };
            self.kind.clear();
            self.has_data = false;
            return Some(ev);
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.kind = value.to_string(),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            "id" => {
                if !value.contains('\0') {
                    self.id = Some(value.to_string());
                }
            }
            "retry" => {
                if let Ok(n) = value.parse::<u64>() {
                    self.retry = n;
                }
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, id: &str, data: &str) -> Event {
        Event {
            kind: kind.into(),
            id: id.into(),
            data: data.into(),
        }
    }

    #[test]
    fn reader() {
        let stream = "retry: 1000\n\n: keepalive\n\nevent: webhook\nid: 1\ndata: {\"a\":1}\n\nevent: webhook\r\nid: 2\r\ndata: line one\r\ndata:line two\r\n\r\ndata: no type\n\nevent: reconnect\ndata: {}\n\nevent: webhook\nid: 3\ndata: partial";
        let mut p = Parser::new();
        // Feed in small chunks to exercise the buffering.
        let mut got = vec![];
        for chunk in stream.as_bytes().chunks(7) {
            got.extend(p.push(chunk));
        }
        assert_eq!(
            got,
            vec![
                ev("webhook", "1", r#"{"a":1}"#),
                ev("webhook", "2", "line one\nline two"),
                ev("message", "2", "no type"),
                ev("reconnect", "2", "{}"),
            ]
        );
        assert_eq!(p.retry, 1000);
        assert_eq!(p.last_event_id, "2", "a partial event must not count");
    }

    #[test]
    fn large_data() {
        let big = "x".repeat(300_000);
        let mut p = Parser::new();
        let got = p.push(format!("event: webhook\nid: 9\ndata: {big}\n\n").as_bytes());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data, big);
    }
}
