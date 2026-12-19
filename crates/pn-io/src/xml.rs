//! A small, allocation-free XML tokenizer: just enough for OPC relationship
//! parts and 3MF model parts. It yields start and end tags with their
//! attributes and skips text, comments, CDATA and processing instructions.
//! DTDs are refused, so there is no entity expansion to attack.

pub(crate) enum Ev<'a> {
    /// `<name ...>` (`empty` is false) or `<name .../>` (`empty` is true).
    Start { name: &'a [u8], empty: bool },
    /// `</name>`
    End { name: &'a [u8] },
}

pub(crate) type Attrs<'a> = Vec<(&'a [u8], &'a [u8])>;

pub(crate) struct Xml<'a> {
    b: &'a [u8],
    pos: usize,
}

fn find(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    let tail = hay.get(from..)?;
    if needle.len() == 1 {
        return tail.iter().position(|&c| c == needle[0]).map(|i| i + from);
    }
    tail.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

impl<'a> Xml<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Result<Xml<'a>, String> {
        if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
            return Err("the XML is UTF-16 encoded; only UTF-8 is supported".to_string());
        }
        let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        Ok(Xml { b, pos: 0 })
    }

    /// The next tag, or `None` at the end of the input. `attrs` is cleared
    /// and refilled for start tags.
    pub(crate) fn next(&mut self, attrs: &mut Attrs<'a>) -> Result<Option<Ev<'a>>, String> {
        let b = self.b;
        loop {
            let Some(lt) = find(b, self.pos, b"<") else {
                self.pos = b.len();
                return Ok(None);
            };
            let rest = &b[lt..];
            if rest.starts_with(b"<!--") {
                let end = find(b, lt + 4, b"-->").ok_or("a comment is not closed")?;
                self.pos = end + 3;
            } else if rest.starts_with(b"<![CDATA[") {
                let end = find(b, lt + 9, b"]]>").ok_or("a CDATA section is not closed")?;
                self.pos = end + 3;
            } else if rest.starts_with(b"<?") {
                let end = find(b, lt + 2, b"?>").ok_or("a processing instruction is not closed")?;
                self.pos = end + 2;
            } else if rest.starts_with(b"<!") {
                return Err("the XML contains a DTD, which is not allowed".to_string());
            } else if rest.starts_with(b"</") {
                let end = find(b, lt + 2, b">").ok_or("an end tag is not closed")?;
                let mut name = &b[lt + 2..end];
                while let Some((last, head)) = name.split_last() {
                    if is_space(*last) {
                        name = head;
                    } else {
                        break;
                    }
                }
                if name.is_empty() {
                    return Err("an end tag has no name".to_string());
                }
                self.pos = end + 1;
                return Ok(Some(Ev::End { name }));
            } else {
                return self.start_tag(lt + 1, attrs).map(Some);
            }
        }
    }

    fn start_tag(&mut self, from: usize, attrs: &mut Attrs<'a>) -> Result<Ev<'a>, String> {
        let b = self.b;
        attrs.clear();
        let truncated = || "the XML ends in the middle of a tag".to_string();
        let mut i = from;
        while i < b.len() && !is_space(b[i]) && b[i] != b'/' && b[i] != b'>' {
            i += 1;
        }
        let name = &b[from..i];
        if name.is_empty() {
            return Err("a tag has no name".to_string());
        }
        loop {
            while i < b.len() && is_space(b[i]) {
                i += 1;
            }
            match b.get(i) {
                None => return Err(truncated()),
                Some(b'>') => {
                    self.pos = i + 1;
                    return Ok(Ev::Start { name, empty: false });
                }
                Some(b'/') => {
                    if b.get(i + 1) != Some(&b'>') {
                        return Err("a tag contains a stray '/'".to_string());
                    }
                    self.pos = i + 2;
                    return Ok(Ev::Start { name, empty: true });
                }
                Some(_) => {}
            }
            let key_start = i;
            while i < b.len() && !is_space(b[i]) && !matches!(b[i], b'=' | b'>' | b'/') {
                i += 1;
            }
            let key = &b[key_start..i];
            while i < b.len() && is_space(b[i]) {
                i += 1;
            }
            if key.is_empty() || b.get(i) != Some(&b'=') {
                return Err("an attribute has no value".to_string());
            }
            i += 1;
            while i < b.len() && is_space(b[i]) {
                i += 1;
            }
            let quote = match b.get(i) {
                Some(&q) if q == b'"' || q == b'\'' => q,
                Some(_) => return Err("an attribute value is not quoted".to_string()),
                None => return Err(truncated()),
            };
            let val_start = i + 1;
            let end = find(b, val_start, &[quote]).ok_or_else(truncated)?;
            attrs.push((key, &b[val_start..end]));
            i = end + 1;
        }
    }
}

/// The part of a qualified name after the namespace prefix.
pub(crate) fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// Decode the five predefined entities and numeric character references.
pub(crate) fn unescape(v: &[u8]) -> String {
    let s = String::from_utf8_lossy(v);
    if !s.contains('&') {
        return s.into_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest: &str = &s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';').filter(|&i| i <= 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let code = if let Some(hex) = ent.strip_prefix("#x").or(ent.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = ent.strip_prefix('#') {
                    dec.parse::<u32>().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32)
            }
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_tags_and_attributes() {
        let src = b"<?xml version=\"1.0\"?><!-- c --><a x='1' y = \"two\"><b:c/></a>";
        let mut x = Xml::new(src).unwrap();
        let mut at = Vec::new();
        match x.next(&mut at).unwrap().unwrap() {
            Ev::Start { name, empty } => {
                assert_eq!(name, b"a");
                assert!(!empty);
                assert_eq!(at, vec![(&b"x"[..], &b"1"[..]), (&b"y"[..], &b"two"[..])]);
            }
            _ => panic!("expected start"),
        }
        match x.next(&mut at).unwrap().unwrap() {
            Ev::Start { name, empty } => {
                assert_eq!(local(name), b"c");
                assert!(empty);
            }
            _ => panic!("expected empty element"),
        }
        assert!(matches!(x.next(&mut at).unwrap().unwrap(), Ev::End { name } if name == b"a"));
        assert!(x.next(&mut at).unwrap().is_none());
    }

    #[test]
    fn malformed_xml_is_an_error() {
        for src in [&b"<a x=1>"[..], b"<a x='1", b"<!DOCTYPE a>", b"<a", b"<!-- x", b"< >"] {
            let mut x = Xml::new(src).unwrap();
            let mut at = Vec::new();
            assert!(x.next(&mut at).is_err(), "{:?}", String::from_utf8_lossy(src));
        }
        assert_eq!(unescape(b"a&amp;b&#x41;&lt;&bogus;"), "a&bA<&bogus;");
    }
}
