//! Pure safe-Rust, zero-allocation XML 1.0 pull tokenizer.
//!
//! Designed for both native execution and the `wasmi` Wasm interpreter: uses
//! plain byte-slice scanning with no `memchr` dependency and no heap
//! allocation per event on the hot path.

use core::ops::Range;

use super::XmlError;
use crate::text::display_safe;

/// A parsed start tag or empty-element tag borrowing directly from the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartTag<'a> {
    name: &'a str,
    attrs_raw: &'a str,
}

impl<'a> StartTag<'a> {
    /// Creates a new start tag from validated slices.
    #[inline]
    pub(super) const fn new(name: &'a str, attrs_raw: &'a str) -> Self {
        Self { name, attrs_raw }
    }

    /// Qualified name of the element (e.g. `w:p` or `body`).
    #[inline]
    #[must_use]
    pub const fn name(&self) -> &'a str {
        self.name
    }

    /// Local (unprefixed) name of the element (substring after the last `:`).
    #[inline]
    #[must_use]
    pub fn local_name(&self) -> &'a str {
        super::local_of_name(self.name)
    }

    /// Raw attribute section between the element name and `>` / `/>`.
    #[inline]
    #[must_use]
    pub const fn attributes_raw(&self) -> &'a str {
        self.attrs_raw
    }

    /// Iterates over the raw `(key, raw_escaped_value)` attribute pairs.
    #[inline]
    #[must_use]
    pub fn attributes(&self) -> AttrIter<'a> {
        AttrIter { rest: self.attrs_raw }
    }
}

/// Zero-allocation iterator over raw `(key, raw_escaped_value)` attribute pairs.
#[derive(Debug, Clone)]
pub struct AttrIter<'a> {
    rest: &'a str,
}

impl<'a> Iterator for AttrIter<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.rest.as_bytes();
        let i = skip_ws(bytes, 0);
        if i >= bytes.len() {
            self.rest = "";
            return None;
        }
        let key_start = i;
        let first = *bytes.get(i)?;
        if !is_name_start_byte(first) {
            self.rest = "";
            return None;
        }
        let key_end = scan_name_end(bytes, i + 1);
        let key = self.rest.get(key_start..key_end)?;

        let eq_pos = skip_ws(bytes, key_end);
        if bytes.get(eq_pos) != Some(&b'=') {
            self.rest = "";
            return None;
        }
        let q_pos = skip_ws(bytes, eq_pos + 1);
        let quote = *bytes.get(q_pos)?;
        if !matches!(quote, b'"' | b'\'') {
            self.rest = "";
            return None;
        }
        let val_start = q_pos + 1;
        let val_end = find_byte(bytes, val_start, quote)?;
        let raw_val = self.rest.get(val_start..val_end)?;
        self.rest = self.rest.get(val_end + 1..).unwrap_or("");
        Some((key, raw_val))
    }
}

/// A processing instruction (`<?target content?>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pi<'a> {
    target: &'a str,
    content: &'a str,
}

impl<'a> Pi<'a> {
    /// Processing instruction target name.
    #[inline]
    #[must_use]
    pub const fn target(&self) -> &'a str {
        self.target
    }

    /// Processing instruction data after the target and separating whitespace.
    #[inline]
    #[must_use]
    pub const fn content(&self) -> &'a str {
        self.content
    }
}

/// Zero-copy XML event borrowing directly from the input document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlEvent<'a> {
    /// Opening tag `<name ...>`.
    Start(StartTag<'a>),
    /// Self-closing tag `<name .../>`.
    Empty(StartTag<'a>),
    /// Closing tag `</name>`.
    End(&'a str),
    /// Raw character data (may contain predefined or numeric character references).
    Text(&'a str),
    /// Unescaped contents of a `<![CDATA[...]]>` section.
    CData(&'a str),
    /// Contents of a `<!--...-->` comment.
    Comment(&'a str),
    /// Body of an `<?xml ...?>` declaration.
    Decl(&'a str),
    /// A processing instruction `<?target content?>`.
    PI(Pi<'a>),
    /// A `<!DOCTYPE` declaration (always refused by [`super::SecureXmlReader`]).
    DocType,
    /// End of input.
    Eof,
}

/// Pull tokenizer over a UTF-8 XML document.
pub(super) struct Tokenizer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Tokenizer<'a> {
    #[inline]
    pub(super) const fn new(src: &'a str) -> Self {
        Self { src, bytes: src.as_bytes(), pos: 0 }
    }

    /// Reads the next event together with its exact byte span in `src`.
    pub(super) fn next_event(&mut self) -> Result<(XmlEvent<'a>, Range<usize>), XmlError> {
        let start = self.pos;
        let Some(&first) = self.bytes.get(start) else {
            return Ok((XmlEvent::Eof, start..start));
        };
        if first != b'<' {
            return self.read_text(start);
        }
        let Some(&second) = self.bytes.get(start + 1) else {
            return Err(XmlError::Malformed("unexpected end of input after '<'".into()));
        };
        match second {
            b'/' => self.read_end_tag(start),
            b'?' => self.read_pi_or_decl(start),
            b'!' => self.read_bang(start),
            _ => self.read_start_or_empty_tag(start),
        }
    }

    fn read_text(&mut self, start: usize) -> Result<(XmlEvent<'a>, Range<usize>), XmlError> {
        let bytes = self.bytes;
        let mut i = start;
        while let Some(&b) = bytes.get(i) {
            if b == b'<' {
                break;
            }
            if b == b']' && bytes.get(i + 1) == Some(&b']') && bytes.get(i + 2) == Some(&b'>') {
                return Err(XmlError::Malformed("']]>' is not allowed in character data".into()));
            }
            i += 1;
        }
        self.pos = i;
        let text = slice_str(self.src, start, i)?;
        Ok((XmlEvent::Text(text), start..i))
    }

    fn read_end_tag(&mut self, start: usize) -> Result<(XmlEvent<'a>, Range<usize>), XmlError> {
        let bytes = self.bytes;
        let name_start = start + 2;
        let Some(&first) = bytes.get(name_start) else {
            return Err(XmlError::Malformed("unterminated end tag".into()));
        };
        if !is_name_start_byte(first) {
            return Err(XmlError::Malformed("invalid end tag name".into()));
        }
        let name_end = scan_name_end(bytes, name_start + 1);
        let close = skip_ws(bytes, name_end);
        if bytes.get(close) != Some(&b'>') {
            return Err(XmlError::Malformed("expected '>' to close end tag".into()));
        }
        let end = close + 1;
        self.pos = end;
        let name = slice_str(self.src, name_start, name_end)?;
        Ok((XmlEvent::End(name), start..end))
    }

    fn read_pi_or_decl(&mut self, start: usize) -> Result<(XmlEvent<'a>, Range<usize>), XmlError> {
        let bytes = self.bytes;
        let target_start = start + 2;
        let Some(&first) = bytes.get(target_start) else {
            return Err(XmlError::Malformed("unterminated processing instruction".into()));
        };
        if !is_name_start_byte(first) {
            return Err(XmlError::Malformed("invalid processing instruction target".into()));
        }
        let target_end = scan_name_end(bytes, target_start + 1);
        let target = slice_str(self.src, target_start, target_end)?;
        let after_target = *bytes
            .get(target_end)
            .ok_or_else(|| XmlError::Malformed("unterminated processing instruction".into()))?;
        let is_close = after_target == b'?' && bytes.get(target_end + 1) == Some(&b'>');
        if !is_close && !is_ws(after_target) {
            return Err(XmlError::Malformed(
                "expected whitespace or '?>' after processing instruction target".into(),
            ));
        }
        let close = find_pair(bytes, target_end, b'?', b'>')
            .ok_or_else(|| XmlError::Malformed("unterminated processing instruction".into()))?;
        let end = close + 2;
        self.pos = end;
        if target == "xml" {
            let body = slice_str(self.src, target_end, close)?;
            Ok((XmlEvent::Decl(body), start..end))
        } else {
            let content_start = skip_ws(bytes, target_end);
            let content = if content_start <= close {
                slice_str(self.src, content_start, close)?
            } else {
                ""
            };
            Ok((XmlEvent::PI(Pi { target, content }), start..end))
        }
    }

    fn read_bang(&mut self, start: usize) -> Result<(XmlEvent<'a>, Range<usize>), XmlError> {
        let rest = self.bytes.get(start..).unwrap_or(&[]);
        if rest.starts_with(b"<!--") {
            let body_start = start + 4;
            let close = find_triple(self.bytes, body_start, b'-', b'-', b'>')
                .ok_or_else(|| XmlError::Malformed("unterminated comment".into()))?;
            let end = close + 3;
            self.pos = end;
            let content = slice_str(self.src, body_start, close)?;
            Ok((XmlEvent::Comment(content), start..end))
        } else if rest.starts_with(b"<![CDATA[") {
            let body_start = start + 9;
            let close = find_triple(self.bytes, body_start, b']', b']', b'>')
                .ok_or_else(|| XmlError::Malformed("unterminated CDATA section".into()))?;
            let end = close + 3;
            self.pos = end;
            let content = slice_str(self.src, body_start, close)?;
            Ok((XmlEvent::CData(content), start..end))
        } else if rest.starts_with(b"<!DOCTYPE") {
            let end = (start + 9).min(self.bytes.len());
            self.pos = end;
            Ok((XmlEvent::DocType, start..end))
        } else {
            Err(XmlError::DoctypeForbidden)
        }
    }

    fn read_start_or_empty_tag(
        &mut self,
        start: usize,
    ) -> Result<(XmlEvent<'a>, Range<usize>), XmlError> {
        let bytes = self.bytes;
        let name_start = start + 1;
        let Some(&first) = bytes.get(name_start) else {
            return Err(XmlError::Malformed("unterminated start tag".into()));
        };
        if !is_name_start_byte(first) {
            return Err(XmlError::Malformed("invalid element name".into()));
        }
        let name_end = scan_name_end(bytes, name_start + 1);
        let attrs_start = name_end;
        let mut i = attrs_start;
        let mut quote: Option<u8> = None;

        while let Some(&b) = bytes.get(i) {
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                } else if b == b'<' {
                    return Err(XmlError::Malformed("unescaped '<' in attribute value".into()));
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => {
                    quote = Some(b);
                    i += 1;
                }
                b'>' => {
                    let end = i + 1;
                    self.pos = end;
                    let name = slice_str(self.src, name_start, name_end)?;
                    let attrs_raw = slice_str(self.src, attrs_start, i)?;
                    return Ok((XmlEvent::Start(StartTag::new(name, attrs_raw)), start..end));
                }
                b'/' => {
                    if bytes.get(i + 1) != Some(&b'>') {
                        return Err(XmlError::Malformed(
                            "expected '>' after '/' in empty-element tag".into(),
                        ));
                    }
                    let end = i + 2;
                    self.pos = end;
                    let name = slice_str(self.src, name_start, name_end)?;
                    let attrs_raw = slice_str(self.src, attrs_start, i)?;
                    return Ok((XmlEvent::Empty(StartTag::new(name, attrs_raw)), start..end));
                }
                b'<' => {
                    return Err(XmlError::Malformed("unexpected '<' in start tag".into()));
                }
                _ => {
                    i += 1;
                }
            }
        }
        if quote.is_some() {
            Err(XmlError::Malformed("unclosed attribute quote".into()))
        } else {
            Err(XmlError::Malformed("unclosed start tag".into()))
        }
    }
}

/// Strictly validates the raw attribute slice of a start tag and invokes `on_attr`
/// for each `(key, raw_value)` pair.
pub(super) fn validate_attributes<'a, F>(attrs_raw: &'a str, mut on_attr: F) -> Result<(), XmlError>
where
    F: FnMut(&'a str, &'a str) -> Result<(), XmlError>,
{
    let bytes = attrs_raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ws_end = skip_ws(bytes, i);
        if ws_end >= bytes.len() {
            break;
        }
        // XML 1.0 requires at least one whitespace character before every attribute.
        if ws_end == i {
            return Err(XmlError::Malformed("expected whitespace before attribute".into()));
        }
        i = ws_end;
        let Some(&first) = bytes.get(i) else {
            break;
        };
        if !is_name_start_byte(first) {
            return Err(XmlError::Malformed("invalid attribute name".into()));
        }
        let key_start = i;
        let key_end = scan_name_end(bytes, i + 1);
        let key = slice_str(attrs_raw, key_start, key_end)?;

        let eq_pos = skip_ws(bytes, key_end);
        if bytes.get(eq_pos) != Some(&b'=') {
            return Err(XmlError::Malformed("expected '=' after attribute name".into()));
        }
        let q_pos = skip_ws(bytes, eq_pos + 1);
        let Some(&quote) = bytes.get(q_pos) else {
            return Err(XmlError::Malformed("missing attribute value".into()));
        };
        if !matches!(quote, b'"' | b'\'') {
            return Err(XmlError::Malformed("attribute value must be quoted".into()));
        }
        let val_start = q_pos + 1;
        let val_end = find_byte(bytes, val_start, quote)
            .ok_or_else(|| XmlError::Malformed("unclosed attribute quote".into()))?;
        let raw_val = slice_str(attrs_raw, val_start, val_end)?;
        if raw_val.as_bytes().contains(&b'<') {
            return Err(XmlError::Malformed("unescaped '<' in attribute value".into()));
        }
        on_attr(key, raw_val)?;
        i = val_end + 1;
    }
    Ok(())
}

/// Validates every entity or numeric character reference inside `raw` without allocating.
pub(super) fn validate_entities(raw: &str) -> Result<(), XmlError> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while let Some(amp) = find_byte(bytes, i, b'&') {
        let (_, next_i) = parse_reference(raw, bytes, amp)?;
        i = next_i;
    }
    Ok(())
}

/// Unescapes predefined XML entities and numeric character references from `raw` into `out`.
///
/// # Errors
/// Returns [`XmlError::UndefinedEntity`] or [`XmlError::Malformed`] if `raw` contains an
/// unknown entity name, dangling `&`, or invalid numeric character reference.
pub fn unescape_into(raw: &str, out: &mut String) -> Result<(), XmlError> {
    let bytes = raw.as_bytes();
    let Some(first_amp) = find_byte(bytes, 0, b'&') else {
        out.push_str(raw);
        return Ok(());
    };
    out.push_str(slice_str(raw, 0, first_amp)?);
    let mut i = first_amp;
    while i < bytes.len() {
        if let Some(amp) = find_byte(bytes, i, b'&') {
            out.push_str(slice_str(raw, i, amp)?);
            let (ch, next_i) = parse_reference(raw, bytes, amp)?;
            out.push(ch);
            i = next_i;
        } else {
            out.push_str(slice_str(raw, i, bytes.len())?);
            break;
        }
    }
    Ok(())
}

/// Unescapes and normalizes an XML 1.0 attribute value from `raw` into `out`.
///
/// Literal `\t`, `\n`, `\r`, and `\r\n` sequences become a single ASCII space,
/// while numeric character references (such as `&#10;`) decode to their literal
/// characters.
///
/// # Errors
/// Returns [`XmlError::UndefinedEntity`] or [`XmlError::Malformed`] if `raw` contains an
/// unknown entity name, dangling `&`, or invalid numeric character reference.
pub fn unescape_attr_into(raw: &str, out: &mut String) -> Result<(), XmlError> {
    let bytes = raw.as_bytes();
    if !needs_attr_decode(bytes) {
        out.push_str(raw);
        return Ok(());
    }
    let mut i = 0usize;
    let mut chunk_start = 0usize;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'\t' | b'\n' | b'\r' => {
                out.push_str(slice_str(raw, chunk_start, i)?);
                out.push(' ');
                if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                    i += 2;
                } else {
                    i += 1;
                }
                chunk_start = i;
            }
            b'&' => {
                out.push_str(slice_str(raw, chunk_start, i)?);
                let (ch, next_i) = parse_reference(raw, bytes, i)?;
                out.push(ch);
                i = next_i;
                chunk_start = i;
            }
            _ => {
                i += 1;
            }
        }
    }
    out.push_str(slice_str(raw, chunk_start, bytes.len())?);
    Ok(())
}

/// Returns `true` if `s` consists solely of XML 1.0 whitespace (`S`).
#[inline]
pub(super) fn is_all_xml_ws(s: &str) -> bool {
    s.as_bytes().iter().all(|&b| is_ws(b))
}

#[inline]
fn needs_attr_decode(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| matches!(b, b'&' | b'\t' | b'\n' | b'\r'))
}

/// Parses one `&...;` reference starting at `amp` (where `bytes[amp] == b'&'`).
/// Returns `(decoded_char, index_after_semicolon)`.
fn parse_reference(raw: &str, bytes: &[u8], amp: usize) -> Result<(char, usize), XmlError> {
    let body_start = amp + 1;
    let Some(&first) = bytes.get(body_start) else {
        return Err(XmlError::Malformed("dangling '&' reference".into()));
    };
    if first == b'#' {
        let semi = find_byte(bytes, body_start + 1, b';')
            .ok_or_else(|| XmlError::Malformed("unterminated character reference".into()))?;
        let ch = parse_char_ref(bytes, body_start + 1, semi)?;
        return Ok((ch, semi + 1));
    }
    if first == b';' {
        return Err(XmlError::Malformed("empty entity reference".into()));
    }
    if !is_name_start_byte(first) {
        return Err(XmlError::Malformed("dangling '&' reference".into()));
    }
    let mut i = body_start + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b';' {
            let name = slice_str(raw, body_start, i)?;
            let ch = resolve_predefined(name)
                .ok_or_else(|| XmlError::UndefinedEntity(display_safe(name, 64)))?;
            return Ok((ch, i + 1));
        }
        if !is_name_byte(b) {
            return Err(XmlError::Malformed("dangling '&' reference".into()));
        }
        i += 1;
    }
    Err(XmlError::Malformed("unterminated entity reference".into()))
}

#[inline]
fn resolve_predefined(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

fn parse_char_ref(bytes: &[u8], start: usize, end: usize) -> Result<char, XmlError> {
    let (is_hex, digits_start) =
        if bytes.get(start) == Some(&b'x') { (true, start + 1) } else { (false, start) };
    let num_bytes = bytes
        .get(digits_start..end)
        .ok_or_else(|| XmlError::Malformed("invalid character reference".into()))?;
    if num_bytes.is_empty() {
        return Err(XmlError::Malformed("invalid character reference".into()));
    }
    let base: u32 = if is_hex { 16 } else { 10 };
    let mut val: u32 = 0;
    for &b in num_bytes {
        let digit = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'a'..=b'f' if is_hex => u32::from(b - b'a' + 10),
            b'A'..=b'F' if is_hex => u32::from(b - b'A' + 10),
            _ => return Err(XmlError::Malformed("invalid character reference".into())),
        };
        val = val
            .checked_mul(base)
            .and_then(|v| v.checked_add(digit))
            .filter(|&v| v <= 0x10_FFFF)
            .ok_or_else(|| XmlError::Malformed("invalid character reference".into()))?;
    }
    if !is_xml_char(val) {
        return Err(XmlError::Malformed("invalid character reference".into()));
    }
    char::from_u32(val).ok_or_else(|| XmlError::Malformed("invalid character reference".into()))
}

#[inline]
fn is_xml_char(code: u32) -> bool {
    matches!(code, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

#[inline]
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn is_name_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b':') || b >= 0x80
}

#[inline]
fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b':') || b >= 0x80
}

#[inline]
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while let Some(&b) = bytes.get(i) {
        if !is_ws(b) {
            break;
        }
        i += 1;
    }
    i
}

#[inline]
fn scan_name_end(bytes: &[u8], mut i: usize) -> usize {
    while let Some(&b) = bytes.get(i) {
        if !is_name_byte(b) {
            break;
        }
        i += 1;
    }
    i
}

#[inline]
fn find_byte(bytes: &[u8], mut i: usize, needle: u8) -> Option<usize> {
    while let Some(&b) = bytes.get(i) {
        if b == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline]
fn find_pair(bytes: &[u8], mut i: usize, a: u8, b: u8) -> Option<usize> {
    while let Some(&cur) = bytes.get(i) {
        if cur == a && bytes.get(i + 1) == Some(&b) {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline]
fn find_triple(bytes: &[u8], mut i: usize, a: u8, b: u8, c: u8) -> Option<usize> {
    while let Some(&cur) = bytes.get(i) {
        if cur == a && bytes.get(i + 1) == Some(&b) && bytes.get(i + 2) == Some(&c) {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline]
fn slice_str(src: &str, start: usize, end: usize) -> Result<&str, XmlError> {
    src.get(start..end).ok_or_else(|| XmlError::Malformed("invalid UTF-8 boundary".into()))
}
