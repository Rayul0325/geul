//! A small XML scanner that reports where every tag and text starts and ends, in bytes.
//! It does not resolve DTD entities (HWPX has none) and refuses what it cannot follow.
use crate::error::{Error, Result};
use std::ops::Range;

#[derive(Debug, Clone)]
pub enum Event<'a> {
    Start { name: &'a str, span: Range<usize>, empty: bool },
    End { name: &'a str, span: Range<usize> },
    Text { span: Range<usize> },
    /// Comment, processing instruction or DOCTYPE.
    Other,
}

pub struct Scanner<'a> {
    src: &'a str,
    pos: usize,
}

/// `hp:run` → (`hp:`, `run`)
pub fn split_name(name: &str) -> (&str, &str) {
    match name.find(':') {
        Some(i) => name.split_at(i + 1),
        None => ("", name),
    }
}
pub fn local(name: &str) -> &str {
    split_name(name).1
}

impl<'a> Scanner<'a> {
    pub fn new(src: &'a str) -> Self {
        Scanner { src, pos: 0 }
    }

    pub fn next(&mut self) -> Result<Option<Event<'a>>> {
        let b = self.src.as_bytes();
        let start = self.pos;
        if start >= b.len() {
            return Ok(None);
        }
        if b[start] != b'<' {
            let end = self.src[start..].find('<').map_or(b.len(), |i| start + i);
            self.pos = end;
            return Ok(Some(Event::Text { span: start..end }));
        }
        let rest = &self.src[start..];
        let skip = |until: &str| -> Result<usize> {
            rest.find(until).map(|i| start + i + until.len()).ok_or_else(|| Error::broken("XML이 중간에 끝났습니다"))
        };
        if rest.starts_with("<!--") {
            self.pos = skip("-->")?;
            return Ok(Some(Event::Other));
        }
        if rest.starts_with("<![CDATA[") {
            // Hancom does not write it; editing around it is not worth guessing.
            return Err(Error::broken("CDATA가 든 문서는 다루지 않습니다"));
        }
        if rest.starts_with("<?") {
            self.pos = skip("?>")?;
            return Ok(Some(Event::Other));
        }
        if rest.starts_with("<!") {
            return Err(Error::broken("DOCTYPE이 든 문서는 다루지 않습니다"));
        }
        // A '>' inside a quoted attribute value does not end the tag.
        let mut quote = 0u8;
        let mut end = start + 1;
        loop {
            match b.get(end) {
                None => return Err(Error::broken("XML 표시가 닫히지 않았습니다")),
                Some(&c) if quote != 0 => {
                    if c == quote {
                        quote = 0;
                    }
                }
                Some(&c @ (b'"' | b'\'')) => quote = c,
                Some(b'>') => break,
                Some(_) => {}
            }
            end += 1;
        }
        end += 1;
        self.pos = end;
        let closing = b[start + 1] == b'/';
        let from = start + 1 + closing as usize;
        let len = self.src[from..end].find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>').unwrap_or(0);
        if len == 0 {
            return Err(Error::broken("이름 없는 XML 표시가 있습니다"));
        }
        let name = &self.src[from..from + len];
        Ok(Some(if closing {
            Event::End { name, span: start..end }
        } else {
            Event::Start { name, span: start..end, empty: b[end - 2] == b'/' }
        }))
    }
}

/// Byte range of an attribute's value (between the quotes) inside a start tag at `span`.
pub fn attr_span(src: &str, span: &Range<usize>, want: &str) -> Option<Range<usize>> {
    let tag = &src[span.clone()];
    let b = tag.as_bytes();
    let mut i = tag.find(|c: char| c.is_ascii_whitespace())?;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/' || b[i] == b'>') {
            i += 1;
        }
        let name_start = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = &tag[name_start..i];
        while i < b.len() && b[i] != b'"' && b[i] != b'\'' {
            i += 1;
        }
        let q = *b.get(i)?;
        let v = i + 1;
        i = v + tag[v..].find(q as char)?;
        if local(name) == want {
            return Some(span.start + v..span.start + i);
        }
        i += 1;
    }
    None
}

pub fn attr(src: &str, span: &Range<usize>, want: &str) -> Option<String> {
    attr_span(src, span, want).map(|r| unescape(&src[r]))
}

/// Decode one entity at the start of `s` (which starts with '&'): (char, bytes used).
pub fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.bytes().take(12).position(|b| b == b';')?;
    let c = match &s[1..end] {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        n => {
            let n = n.strip_prefix('#')?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(v)?
        }
    };
    Some((c, end + 1))
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        match (c == '&').then(|| entity(&s[i..])).flatten() {
            Some((e, n)) => {
                out.push(e);
                i += n;
            }
            None => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}
