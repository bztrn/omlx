// SPDX-License-Identifier: Apache-2.0
//! Incremental payload scan that decides where a suppressed envelope ends.

use super::{CDATA_CLOSE, CDATA_OPEN, JsonState, ToolCallStreamFilter, find_from};
use crate::py::text::{char_len, char_prefix, is_space};
use crate::tools::spans::{XML_FUNCTION_CLOSE, XML_FUNCTION_OPEN, XmlFunctionBoundary, skip_ws};

impl ToolCallStreamFilter {
    pub(super) fn reset_json_scan(&mut self) {
        self.naked_boundary = XmlFunctionBoundary::new(None);
        self.naked_scan_off = 0;
        self.json_state = JsonState::Undecided;
        self.json_depth = 0;
        self.json_in_string = false;
        self.json_escaped = false;
        self.json_scan_off = 0;
        self.json_complete_off = 0;
        self.attr_func_in_cdata = false;
        self.xml_close_off = None;
        self.payload_head.clear();
    }

    pub(super) fn shift_json_scan(&mut self, dropped: usize) {
        self.naked_scan_off = self.naked_scan_off.saturating_sub(dropped);
        self.json_scan_off = self.json_scan_off.saturating_sub(dropped);
        self.json_complete_off = self.json_complete_off.saturating_sub(dropped);
        self.xml_close_off = self.xml_close_off.map(|off| off.saturating_sub(dropped));
    }

    fn advance_json_scan(&mut self, buffer: &str) {
        let b = buffer.as_bytes();
        let n = b.len();
        let mut i = self.json_scan_off;
        let is_ws = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');

        if self.json_state == JsonState::Undecided {
            let mut head_chunk = None;
            if !self.payload_head.is_empty() {
                head_chunk = Some(buffer.get(i..).unwrap_or(""));
            } else {
                while i < n && is_ws(b[i]) {
                    i += 1;
                }
                if i >= n {
                    self.json_scan_off = i;
                    return;
                }
                match b[i] {
                    b'{' => self.json_state = JsonState::Scanning,
                    b'[' => {
                        self.json_state = JsonState::ArrayHead;
                        self.json_depth = 1;
                        i += 1;
                    }
                    _ => head_chunk = Some(buffer.get(i..).unwrap_or("")),
                }
            }
            if let Some(chunk) = head_chunk {
                let open_len = char_len(XML_FUNCTION_OPEN);
                let joined = format!("{}{}", self.payload_head, char_prefix(chunk, open_len));
                self.payload_head = char_prefix(&joined, open_len).to_string();
                self.json_scan_off = n;
                let head = self.payload_head.as_str();
                self.json_state = if char_len(head) < open_len {
                    if XML_FUNCTION_OPEN.starts_with(head) {
                        return;
                    }
                    JsonState::NotJson
                } else if head == XML_FUNCTION_OPEN {
                    JsonState::Xml
                } else if head.starts_with("<function") && head.chars().last().is_some_and(is_space)
                {
                    JsonState::AttrXml
                } else {
                    JsonState::NotJson
                };
            }
        }

        if self.json_state == JsonState::ArrayHead {
            while i < n && is_ws(b[i]) {
                i += 1;
            }
            if i >= n {
                self.json_scan_off = i;
                return;
            }
            self.json_state = if b[i] == b'{' {
                JsonState::Scanning
            } else {
                JsonState::NotJson
            };
        }

        if self.json_state != JsonState::Scanning {
            self.json_scan_off = n;
            return;
        }

        // Only ASCII bytes are significant, so scanning bytes equals scanning chars.
        while i < n {
            let ch = b[i];
            if self.json_in_string {
                if self.json_escaped {
                    self.json_escaped = false;
                } else if ch == b'\\' {
                    self.json_escaped = true;
                } else if ch == b'"' {
                    self.json_in_string = false;
                }
            } else if ch == b'"' {
                self.json_in_string = true;
            } else if ch == b'{' || ch == b'[' {
                self.json_depth += 1;
            } else if ch == b'}' || ch == b']' {
                self.json_depth -= 1;
                if self.json_depth == 0 {
                    self.json_state = JsonState::Complete;
                    self.json_complete_off = i + 1;
                    i += 1;
                    break;
                }
            }
            i += 1;
        }
        self.json_scan_off = i;
    }

    fn find_attr_function_suppression_end(&mut self, buffer: &str, close: &str) -> Option<usize> {
        let mut cursor = 0;
        while cursor < buffer.len() {
            if self.attr_func_in_cdata {
                let cdata_end = find_from(buffer, CDATA_CLOSE, cursor)?;
                self.attr_func_in_cdata = false;
                cursor = cdata_end + CDATA_CLOSE.len();
                continue;
            }
            let cdata_start = find_from(buffer, CDATA_OPEN, cursor);
            let close_tag = find_from(buffer, close, cursor);
            match (cdata_start, close_tag) {
                (Some(cdata), Some(tag)) if cdata < tag => {}
                (_, Some(tag)) => return Some(tag),
                (None, None) => return None,
                (Some(_), None) => {}
            }
            self.attr_func_in_cdata = true;
            cursor = cdata_start.map_or(cursor, |c| c + CDATA_OPEN.len());
        }
        None
    }

    pub(super) fn find_suppression_end(&mut self, buffer: &str) -> Option<usize> {
        let marker = self.suppressing_until.clone().filter(|m| !m.is_empty())?;

        if self.pending_start_marker.as_deref() == Some(XML_FUNCTION_OPEN) {
            let end = self.naked_boundary.feed(buffer, self.naked_scan_off);
            self.naked_scan_off = end.unwrap_or(buffer.len());
            return end.map(|e| e - XML_FUNCTION_CLOSE.len());
        }

        if marker == "</function>" || marker == "</invoke>" {
            return self.find_attr_function_suppression_end(buffer, &marker);
        }

        let scan_xml = matches!(self.json_state, JsonState::Undecided | JsonState::Xml);
        self.advance_json_scan(buffer);
        if self.json_state == JsonState::AttrXml {
            return self.find_attr_function_suppression_end(buffer, &marker);
        }

        if scan_xml && matches!(self.json_state, JsonState::Undecided | JsonState::Xml) {
            let end = self.xml_envelope_end(buffer, &marker);
            if self.json_state == JsonState::Xml {
                return end;
            }
        }

        match self.json_state {
            JsonState::NotJson => buffer.find(&marker),
            JsonState::Complete => find_from(buffer, &marker, self.json_complete_off),
            _ => None,
        }
    }

    fn xml_envelope_end(&mut self, buffer: &str, marker: &str) -> Option<usize> {
        loop {
            let close_off = match self.xml_close_off {
                Some(off) => off,
                None => {
                    let Some(end) = self.naked_boundary.feed(buffer, self.naked_scan_off) else {
                        self.naked_scan_off = buffer.len();
                        return None;
                    };
                    self.naked_scan_off = end;
                    self.xml_close_off = Some(end);
                    end
                }
            };
            let after = skip_ws(buffer, close_off);
            let rest = buffer.get(after..).unwrap_or("");
            if rest.starts_with(marker) {
                return Some(after);
            }
            if marker.starts_with(rest) {
                return None;
            }
            self.xml_close_off = None;
        }
    }
}
