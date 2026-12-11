// SPDX-License-Identifier: Apache-2.0
//! Incremental parser for `text/event-stream` bodies.

/// One parsed item of an event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseItem {
    /// An event with its name (`message` when the stream gave none) and data.
    Event { event: String, data: String },
    /// A comment line, without the leading colon and one optional space.
    Comment(String),
}

/// Parser that accepts a body in arbitrary chunks. Lines end in LF or CRLF.
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
}

impl SseParser {
    /// A parser at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the next chunk and return the items it completes.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseItem> {
        let mut items = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            let line = String::from_utf8_lossy(&self.line).into_owned();
            self.line.clear();
            self.take_line(&line, &mut items);
        }
        items
    }

    /// True when no partial line and no undispatched event is buffered.
    pub fn is_idle(&self) -> bool {
        self.line.is_empty() && self.event.is_none() && self.data.is_empty()
    }

    fn take_line(&mut self, line: &str, items: &mut Vec<SseItem>) {
        if line.is_empty() {
            let event = self.event.take();
            if !self.data.is_empty() {
                items.push(SseItem::Event {
                    event: event.unwrap_or_else(|| "message".to_owned()),
                    data: self.data.join("\n"),
                });
                self.data.clear();
            }
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "" => items.push(SseItem::Comment(value.to_owned())),
            "event" => self.event = Some(value.to_owned()),
            "data" => self.data.push(value.to_owned()),
            _ => {}
        }
    }
}
