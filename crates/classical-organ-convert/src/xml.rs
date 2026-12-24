// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded, pure-Rust XML tree reader for Hauptwerk `.Organ_Hauptwerk_xml` documents.
//!
//! Enforces size, nesting depth, and node-count limits so untrusted input cannot exhaust memory or
//! stack space.

/// Maximum XML input size (16 MiB).
pub const MAX_XML_BYTES: usize = 16 << 20;
const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 500_000;

#[derive(Clone, Debug)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name).map(|c| c.text.trim()).filter(|s| !s.is_empty())
    }
}

pub fn parse(input: &str) -> Result<Element, String> {
    if input.len() > MAX_XML_BYTES {
        return Err(format!("XML document exceeds {} MiB", MAX_XML_BYTES >> 20));
    }
    let src = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut p = Parser { s: src.as_bytes(), pos: 0, nodes: 0 };
    p.skip_prolog()?;
    p.parse_element(0)
}

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a [u8] {
        &self.s[self.pos..]
    }

    fn starts_with(&self, pat: &[u8]) -> bool {
        self.rest().starts_with(pat)
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.s.get(self.pos) {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn skip_prolog(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws();
            if self.starts_with(b"<?") {
                self.advance_past(b"?>", "unterminated XML processing instruction")?;
            } else if self.starts_with(b"<!--") {
                self.advance_past(b"-->", "unterminated XML comment")?;
            } else if self.starts_with(b"<!DOCTYPE") || self.starts_with(b"<!doctype") {
                self.advance_past(b">", "unterminated DOCTYPE")?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn advance_past(&mut self, needle: &[u8], err: &str) -> Result<(), String> {
        let hay = self.rest();
        let found = hay.windows(needle.len()).position(|w| w == needle).ok_or_else(|| err.to_owned())?;
        self.pos += found + needle.len();
        Ok(())
    }

    fn parse_name(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(&b) = self.s.get(self.pos) {
            if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("expected XML name at byte {}", self.pos));
        }
        Ok(String::from_utf8_lossy(&self.s[start..self.pos]).into_owned())
    }

    fn parse_attr_value(&mut self) -> Result<String, String> {
        let quote = *self.s.get(self.pos).ok_or("unexpected EOF in attribute")?;
        if quote != b'"' && quote != b'\'' {
            return Err(format!("expected quote for attribute at byte {}", self.pos));
        }
        self.pos += 1;
        let start = self.pos;
        while let Some(&b) = self.s.get(self.pos) {
            if b == quote {
                let raw = std::str::from_utf8(&self.s[start..self.pos]).map_err(|_| "invalid UTF-8 in attribute")?;
                self.pos += 1;
                return Ok(unescape(raw));
            }
            self.pos += 1;
        }
        Err("unterminated attribute value".into())
    }

    fn parse_element(&mut self, depth: usize) -> Result<Element, String> {
        if depth > MAX_DEPTH {
            return Err("XML nesting depth limit exceeded".into());
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err("XML node count limit exceeded".into());
        }
        if !self.starts_with(b"<") || self.starts_with(b"</") {
            return Err(format!("expected '<' at byte {}", self.pos));
        }
        self.pos += 1;
        let name = self.parse_name()?;
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            if self.starts_with(b"/>") {
                self.pos += 2;
                return Ok(Element { name, attrs, children: Vec::new(), text: String::new() });
            }
            if self.starts_with(b">") {
                self.pos += 1;
                break;
            }
            let k = self.parse_name()?;
            self.skip_ws();
            if !self.starts_with(b"=") {
                return Err(format!("expected '=' after attribute '{k}'"));
            }
            self.pos += 1;
            self.skip_ws();
            let v = self.parse_attr_value()?;
            attrs.push((k, v));
        }

        let mut children = Vec::new();
        let mut text = String::new();
        loop {
            if self.pos >= self.s.len() {
                return Err(format!("unclosed element <{name}>"));
            }
            if self.starts_with(b"</") {
                self.pos += 2;
                let end_name = self.parse_name()?;
                self.skip_ws();
                if !self.starts_with(b">") {
                    return Err(format!("expected '>' closing </{end_name}>"));
                }
                self.pos += 1;
                if end_name != name {
                    return Err(format!("mismatched closing tag </{end_name}> for <{name}>"));
                }
                return Ok(Element { name, attrs, children, text });
            }
            if self.starts_with(b"<!--") {
                self.advance_past(b"-->", "unterminated XML comment")?;
            } else if self.starts_with(b"<![CDATA[") {
                self.pos += 9;
                let start = self.pos;
                self.advance_past(b"]]>", "unterminated CDATA")?;
                let slice = &self.s[start..self.pos - 3];
                text.push_str(std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 in CDATA")?);
            } else if self.starts_with(b"<?") {
                self.advance_past(b"?>", "unterminated processing instruction")?;
            } else if self.starts_with(b"<") {
                children.push(self.parse_element(depth + 1)?);
            } else {
                let start = self.pos;
                while let Some(&b) = self.s.get(self.pos) {
                    if b == b'<' {
                        break;
                    }
                    self.pos += 1;
                }
                let raw = std::str::from_utf8(&self.s[start..self.pos]).map_err(|_| "invalid UTF-8 in text")?;
                text.push_str(&unescape(raw));
            }
        }
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            let ch = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(c) = ch {
                out.push(c);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}
