//! A Server-Sent Events reader: the provider streams one JSON object per `data:` line, ended by a
//! blank line. Hand-written because the crate has no async runtime.

use std::io::BufRead;

/// One event: its `event:` name when the stream set one, and its joined `data:` lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub data: String,
}

pub struct Sse<R: BufRead> {
    reader: R,
}

impl<R: BufRead> Sse<R> {
    pub fn new(reader: R) -> Self {
        Self { reader }
    }

    /// The next event, `None` at the end of the stream.
    pub fn next_event(&mut self) -> Result<Option<Event>, String> {
        let mut name = String::new();
        let mut data: Vec<String> = Vec::new();
        loop {
            let mut line = String::new();
            let read = self.reader.read_line(&mut line).map_err(|e| format!("reading the stream failed: {e}"))?;
            if read == 0 {
                return Ok(if data.is_empty() && name.is_empty() { None } else { Some(Event { name, data: data.join("\n") }) });
            }
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if data.is_empty() && name.is_empty() {
                    continue;
                }
                return Ok(Some(Event { name, data: data.join("\n") }));
            }
            if let Some(rest) = line.strip_prefix(':') {
                let _ = rest;
                continue;
            }
            if let Some(rest) = line.strip_prefix("event:") {
                name = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            }
            // Other fields (`id:`, `retry:`) are not used by either dialect.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn events_join_data_lines_and_keep_their_name() {
        let stream = "event: text\ndata: {\"a\":1}\ndata: {\"b\":2}\n\ndata: [DONE]\n\n";
        let mut sse = Sse::new(Cursor::new(stream.as_bytes()));
        let first = sse.next_event().expect("read").expect("one event");
        assert_eq!(first.name, "text");
        assert_eq!(first.data, "{\"a\":1}\n{\"b\":2}");
        let second = sse.next_event().expect("read").expect("another");
        assert_eq!(second.name, "");
        assert_eq!(second.data, "[DONE]");
        assert!(sse.next_event().expect("read").is_none());
    }

    #[test]
    fn comments_and_windows_newlines_are_tolerated() {
        let stream = ": keep-alive\r\n\r\ndata: hi\r\n\r\n";
        let mut sse = Sse::new(Cursor::new(stream.as_bytes()));
        let e = sse.next_event().expect("read").expect("one event");
        assert_eq!(e.data, "hi");
    }

    #[test]
    fn an_unterminated_last_event_is_still_delivered() {
        let mut sse = Sse::new(Cursor::new(b"data: last".as_slice()));
        let e = sse.next_event().expect("read").expect("one event");
        assert_eq!(e.data, "last");
        assert!(sse.next_event().expect("read").is_none());
    }
}
