// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! RFC 5322 / MIME multipart e-mail preview (`.eml`, `.mht`).
//!
//! Emits a read-only, sanitised view of a message:
//!
//! * a summary header block (`From`, `To`, `Cc`, `Reply-To`, `Date`, `Subject`, `Message-ID`);
//! * the body — preferring `text/plain` inside `multipart/alternative` (noting when an HTML
//!   alternative exists and collecting display-only links without rendering markup), falling
//!   back to HTML stripped of tags, `<script>`, `<style>`, `<head>` and comments;
//! * nested `message/rfc822` headers inline (within depth and count limits);
//! * a table of attachments (`Name`, `Type`, `Size`) without opening or executing them.

use arca_container::text::{CodePage, decode_codepage};

use crate::PreviewError;
use crate::model::{Block, Cell, NoticeKind, ParaStyle, Row, SectionKind, Table, style};
use crate::sink::{ParaBuilder, SectionId, Sink};

/// Maximum raw header block size parsed per message or MIME part.
const MAX_HEADER_BYTES: usize = 256 << 10;
/// Maximum number of header fields parsed per message or MIME part.
const MAX_HEADERS: usize = 512;
/// Maximum RFC 2047 encoded words decoded in a single header value.
const MAX_ENCODED_WORDS: usize = 64;
/// Maximum MIME multipart nesting depth.
const MAX_DEPTH: usize = 6;
/// Maximum MIME parts walked across a message.
const MAX_PARTS: usize = 256;
/// Maximum attachments listed in the summary table.
const MAX_ATTACHMENTS: usize = 512;
/// Maximum display-only links collected from HTML parts.
const MAX_LINKS: usize = 512;
/// Maximum decoded byte size accepted for a single MIME part.
const MAX_PART_DECODED_BYTES: usize = 16 << 20;
/// Maximum cumulative decoded bytes across all MIME parts in one preview.
const MAX_DECODED_TOTAL: usize = 32 << 20;
/// Maximum HTML/plain body bytes converted to paragraphs.
const MAX_BODY_BYTES: usize = 8 << 20;
/// Maximum nested `message/rfc822` messages rendered inline.
const MAX_NESTED_MESSAGES: usize = 16;
/// Maximum length accepted for a MIME multipart boundary token.
const MAX_BOUNDARY_LEN: usize = 200;

/// Parsed `(lowercase name, unfolded value)` header fields.
type Headers = Vec<(String, String)>;

/// One attachment row kept for the summary table.
struct AttachmentInfo {
    name: String,
    media_type: String,
    size: u64,
}

/// Shared extraction budget across recursive MIME parts.
#[derive(Default)]
struct State {
    parts: usize,
    decoded_total: usize,
    nested_messages: usize,
    attachments: Vec<AttachmentInfo>,
    links: Vec<String>,
    attachments_truncated: bool,
    links_truncated: bool,
}

impl State {
    fn take_part(&mut self, sink: &mut Sink<'_>) -> bool {
        if self.parts >= MAX_PARTS {
            sink.truncated("MIME parts");
            return false;
        }
        self.parts = self.parts.saturating_add(1);
        true
    }

    fn remaining_decode(&self) -> usize {
        MAX_DECODED_TOTAL.saturating_sub(self.decoded_total)
    }

    fn record_decoded(&mut self, bytes: usize) {
        self.decoded_total = self.decoded_total.saturating_add(bytes);
    }

    fn add_attachment(&mut self, info: AttachmentInfo) {
        if self.attachments.len() >= MAX_ATTACHMENTS {
            self.attachments_truncated = true;
            return;
        }
        self.attachments.push(info);
    }

    fn add_link(&mut self, href: String) {
        if href.is_empty() || self.links.iter().any(|l| l == &href) {
            return;
        }
        if self.links.len() >= MAX_LINKS {
            self.links_truncated = true;
            return;
        }
        self.links.push(href);
    }
}

/// Extracts an RFC 5322 / MIME e-mail message into `sink`.
pub(crate) fn extract(data: &[u8], sink: &mut Sink<'_>) -> Result<(), PreviewError> {
    let data = strip_utf8_bom(data);
    if data.is_empty() {
        return Err(PreviewError::Malformed("empty e-mail message".to_owned()));
    }
    let Some(sec) = sink.open_section(SectionKind::Body, "", false) else {
        return Ok(());
    };
    let mut state = State::default();
    render_message(data, 0, &mut state, sink, sec);

    if state.attachments_truncated {
        sink.truncated("attachments list");
    }
    if state.links_truncated {
        sink.truncated("links list");
    }
    if !state.attachments.is_empty()
        && let Some(asec) = sink.open_section(SectionKind::Notes, "Attachments", false)
    {
        let mut rows = Vec::with_capacity(state.attachments.len().saturating_add(1));
        rows.push(Row {
            cells: vec![
                text_cell("Name", true, style::BOLD),
                text_cell("Type", true, style::BOLD),
                text_cell("Size", true, style::BOLD),
            ],
        });
        for att in &state.attachments {
            let name = if att.name.is_empty() { "(unnamed)" } else { att.name.as_str() };
            let mtype = if att.media_type.is_empty() {
                "application/octet-stream"
            } else {
                att.media_type.as_str()
            };
            rows.push(Row {
                cells: vec![
                    text_cell(name, false, 0),
                    text_cell(mtype, false, style::MONO),
                    text_cell(&format_size(att.size), false, 0),
                ],
            });
        }
        sink.push(asec, Block::Table(Table { rows, col_widths: Vec::new(), border: 0 }));
        sink.note(NoticeKind::Unsupported, "attachments are listed, not opened");
    }
    if !state.links.is_empty()
        && let Some(lsec) = sink.open_section(SectionKind::Notes, "Links", false)
    {
        for href in &state.links {
            let mut b = ParaBuilder::new();
            b.text(href, 0, href);
            if !sink.para(lsec, b.take(ParaStyle::Body)) {
                break;
            }
        }
    }
    Ok(())
}

fn render_message(
    data: &[u8],
    depth: usize,
    state: &mut State,
    sink: &mut Sink<'_>,
    sec: SectionId,
) {
    if depth > MAX_DEPTH {
        sink.truncated("MIME nesting depth");
        return;
    }
    if !state.take_part(sink) || sink.is_full() {
        return;
    }
    let data = strip_utf8_bom(data);
    let (raw_headers, body) = split_headers_body(data);
    let (headers, truncated) = parse_headers(raw_headers);
    if truncated {
        sink.truncated("message headers");
    }

    let subject = header_value(&headers, "subject").map(decode_rfc2047).unwrap_or_default();
    if depth == 0 && !subject.is_empty() {
        let mut b = ParaBuilder::new();
        b.text(&subject, 0, "");
        sink.para(sec, b.take(ParaStyle::Title));
    } else if depth > 0 {
        let mut b = ParaBuilder::new();
        if subject.is_empty() {
            b.text("Attached message", style::BOLD, "");
        } else {
            b.text(&format!("Attached message: {subject}"), style::BOLD, "");
        }
        sink.para(sec, b.take(ParaStyle::Heading3));
    }

    emit_header_table(&headers, sink, sec);
    sink.push(sec, Block::Rule);

    render_part(&headers, body, depth, state, sink, sec, false);
}

fn emit_header_table(headers: &[(String, String)], sink: &mut Sink<'_>, sec: SectionId) {
    const FIELDS: &[(&str, &str)] = &[
        ("from", "From"),
        ("to", "To"),
        ("cc", "Cc"),
        ("reply-to", "Reply-To"),
        ("date", "Date"),
        ("subject", "Subject"),
        ("message-id", "Message-ID"),
    ];
    let mut rows = Vec::new();
    for (key, label) in FIELDS {
        if let Some(raw) = header_value(headers, key) {
            let val = decode_rfc2047(raw);
            if !val.trim().is_empty() {
                rows.push(Row {
                    cells: vec![text_cell(label, true, style::BOLD), text_cell(&val, false, 0)],
                });
            }
        }
    }
    if !rows.is_empty() {
        sink.push(sec, Block::Table(Table { rows, col_widths: Vec::new(), border: 0 }));
    }
}

fn render_part(
    headers: &[(String, String)],
    raw_body: &[u8],
    depth: usize,
    state: &mut State,
    sink: &mut Sink<'_>,
    sec: SectionId,
    is_child_part: bool,
) {
    if sink.is_full() {
        return;
    }
    let ct_raw = header_value(headers, "content-type").unwrap_or("text/plain");
    let (media_type, ct_params) = parse_header_params(ct_raw);
    let disp_raw = header_value(headers, "content-disposition").unwrap_or("");
    let (disposition, disp_params) = parse_header_params(disp_raw);
    let file_name = param_filename(&disp_params)
        .or_else(|| param_filename(&ct_params))
        .map(|s| decode_rfc2047(&s));
    let charset = param_value(&ct_params, "charset").unwrap_or("utf-8");

    if media_type.starts_with("multipart/") {
        if depth >= MAX_DEPTH {
            sink.truncated("MIME nesting depth");
            return;
        }
        let Some(boundary) = param_value(&ct_params, "boundary") else {
            sink.skipped("multipart part without boundary");
            return;
        };
        if boundary.is_empty() || boundary.len() > MAX_BOUNDARY_LEN {
            sink.skipped("multipart part with invalid boundary");
            return;
        }
        let (parts, closed) = split_multipart(raw_body, boundary);
        if parts.is_empty() {
            sink.skipped("empty or malformed multipart body");
            return;
        }
        if !closed {
            sink.note(NoticeKind::BestEffort, "multipart closing boundary is missing");
        }
        if media_type == "multipart/alternative" {
            render_alternative(&parts, depth.saturating_add(1), state, sink, sec);
        } else {
            for part_bytes in parts {
                if !state.take_part(sink) || sink.is_full() {
                    break;
                }
                let (p_raw_headers, p_body) = split_headers_body(part_bytes);
                let (p_headers, p_trunc) = parse_headers(p_raw_headers);
                if p_trunc {
                    sink.truncated("MIME part headers");
                }
                render_part(&p_headers, p_body, depth.saturating_add(1), state, sink, sec, true);
            }
        }
        return;
    }

    let encoding = header_value(headers, "content-transfer-encoding")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let Some(decoded) = decode_part_body(raw_body, &encoding, state, sink) else {
        return;
    };

    if media_type == "message/rfc822" {
        let name = file_name.unwrap_or_else(|| "message.eml".to_owned());
        state.add_attachment(AttachmentInfo {
            name,
            media_type,
            size: u64::try_from(decoded.len()).unwrap_or(u64::MAX),
        });
        if depth >= MAX_DEPTH || state.nested_messages >= MAX_NESTED_MESSAGES {
            sink.truncated("nested message/rfc822 messages");
            return;
        }
        state.nested_messages = state.nested_messages.saturating_add(1);
        sink.push(sec, Block::Rule);
        render_message(&decoded, depth.saturating_add(1), state, sink, sec);
        return;
    }

    let is_attachment = disposition.eq_ignore_ascii_case("attachment")
        || file_name.is_some()
        || (is_child_part && !media_type.starts_with("text/"));
    if is_attachment {
        state.add_attachment(AttachmentInfo {
            name: file_name.unwrap_or_default(),
            media_type,
            size: u64::try_from(decoded.len()).unwrap_or(u64::MAX),
        });
        return;
    }

    if media_type == "text/html" || media_type == "application/xhtml+xml" {
        let html = decode_charset(&decoded, charset);
        let plain = html_to_plain(&html, state);
        emit_plain_lines(&plain, sink, sec);
    } else if media_type.starts_with("text/") {
        let text = decode_charset(&decoded, charset);
        emit_plain_lines(&text, sink, sec);
    } else {
        state.add_attachment(AttachmentInfo {
            name: file_name.unwrap_or_default(),
            media_type,
            size: u64::try_from(decoded.len()).unwrap_or(u64::MAX),
        });
    }
}

fn render_alternative(
    parts: &[&[u8]],
    depth: usize,
    state: &mut State,
    sink: &mut Sink<'_>,
    sec: SectionId,
) {
    let mut plain_text: Option<String> = None;
    let mut html_text_plain: Option<String> = None;
    let mut others: Vec<(Headers, &[u8])> = Vec::new();

    for part_bytes in parts {
        if !state.take_part(sink) || sink.is_full() {
            break;
        }
        let (p_raw_headers, p_body) = split_headers_body(part_bytes);
        let (p_headers, p_trunc) = parse_headers(p_raw_headers);
        if p_trunc {
            sink.truncated("MIME part headers");
        }
        let ct_raw = header_value(&p_headers, "content-type").unwrap_or("text/plain");
        let (media_type, ct_params) = parse_header_params(ct_raw);
        let charset = param_value(&ct_params, "charset").unwrap_or("utf-8");
        let encoding = header_value(&p_headers, "content-transfer-encoding")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        if media_type == "text/plain" && plain_text.is_none() {
            if let Some(decoded) = decode_part_body(p_body, &encoding, state, sink) {
                plain_text = Some(decode_charset(&decoded, charset));
            }
        } else if (media_type == "text/html" || media_type == "application/xhtml+xml")
            && html_text_plain.is_none()
        {
            if let Some(decoded) = decode_part_body(p_body, &encoding, state, sink) {
                let html = decode_charset(&decoded, charset);
                html_text_plain = Some(html_to_plain(&html, state));
            }
        } else {
            others.push((p_headers, p_body));
        }
    }

    match (plain_text, html_text_plain) {
        (Some(plain), Some(html_as_plain)) => {
            emit_plain_lines(&plain, sink, sec);
            if normalize_ws(&plain) != normalize_ws(&html_as_plain) {
                sink.note(
                    NoticeKind::Unsupported,
                    "HTML alternative exists; plain-text version shown",
                );
            }
        }
        (Some(plain), None) => emit_plain_lines(&plain, sink, sec),
        (None, Some(html_as_plain)) => emit_plain_lines(&html_as_plain, sink, sec),
        (None, None) => {}
    }

    for (p_headers, p_body) in others {
        render_part(&p_headers, p_body, depth, state, sink, sec, true);
    }
}

fn emit_plain_lines(text: &str, sink: &mut Sink<'_>, sec: SectionId) {
    let normalized = text.replace("\r\n", "\n");
    for line in normalized.split('\n') {
        let mut b = ParaBuilder::new();
        b.text(line, 0, "");
        if !sink.para(sec, b.take(ParaStyle::Body)) {
            break;
        }
    }
}

fn decode_part_body(
    raw: &[u8],
    encoding: &str,
    state: &mut State,
    sink: &mut Sink<'_>,
) -> Option<Vec<u8>> {
    let max_out = state.remaining_decode().min(MAX_PART_DECODED_BYTES);
    if max_out == 0 {
        sink.truncated("decoded MIME bytes");
        return None;
    }
    let (decoded, truncated) = match encoding {
        "base64" => decode_base64(raw, max_out),
        "quoted-printable" => decode_quoted_printable(raw, max_out),
        "" | "7bit" | "8bit" | "binary" => {
            let take = raw.len().min(max_out);
            (raw.get(..take).unwrap_or(&[]).to_vec(), raw.len() > take)
        }
        other => {
            sink.skipped(&format!("encoding {other}"));
            return None;
        }
    };
    if truncated {
        sink.truncated("decoded MIME part size");
    }
    state.record_decoded(decoded.len());
    Some(decoded)
}

fn text_cell(text: &str, header: bool, run_style: u16) -> Cell {
    let mut b = ParaBuilder::new();
    b.text(text, run_style, "");
    Cell { span: 1, header, paras: vec![b.take(ParaStyle::Body)], fill: 0, vmerge: 0 }
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        let tenths = bytes.saturating_mul(10).saturating_div(1024);
        format!("{}.{} KB", tenths.saturating_div(10), tenths % 10)
    } else {
        let tenths = bytes.saturating_mul(10).saturating_div(1024 * 1024);
        format!("{}.{} MB", tenths.saturating_div(10), tenths % 10)
    }
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// Converts HTML to inert plain text: drops `<script>`, `<style>`, `<head>`,
/// comments, and tags; decodes basic entities; collects display-only `<a href>`.
fn html_to_plain(html: &str, state: &mut State) -> String {
    let mut out = String::new();
    let mut chars = html.char_indices().peekable();
    let mut skip_until: Option<&'static str> = None;
    let mut pending_space = false;

    while let Some((i, c)) = chars.next() {
        if let Some(end) = skip_until {
            if c == '<'
                && html.get(i + 1..).is_some_and(|r| {
                    r.as_bytes()
                        .get(..end.len())
                        .is_some_and(|b| b.eq_ignore_ascii_case(end.as_bytes()))
                })
            {
                skip_until = None;
                for (_, k) in chars.by_ref() {
                    if k == '>' {
                        break;
                    }
                }
            }
            continue;
        }
        match c {
            '<' => {
                if html.get(i..).is_some_and(|r| r.starts_with("<!--")) {
                    let end =
                        html.get(i + 4..).and_then(|r| r.find("-->")).map_or(html.len(), |p| {
                            i.saturating_add(4).saturating_add(p).saturating_add(3)
                        });
                    while chars.peek().is_some_and(|&(j, _)| j < end) {
                        chars.next();
                    }
                    continue;
                }
                let end = html
                    .get(i + 1..)
                    .and_then(|r| r.find('>'))
                    .map_or(html.len(), |p| i.saturating_add(1).saturating_add(p));
                let inside = html.get(i + 1..end).unwrap_or("");
                while chars.peek().is_some_and(|&(j, _)| j <= end) {
                    chars.next();
                }
                let is_close = inside.trim_start().starts_with('/');
                let name: String = inside
                    .trim_start_matches(['/', ' ', '\t', '\r', '\n'])
                    .chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect::<String>()
                    .to_ascii_lowercase();
                match name.as_str() {
                    "script" if !is_close => skip_until = Some("/script"),
                    "style" if !is_close => skip_until = Some("/style"),
                    "head" if !is_close => skip_until = Some("/head"),
                    "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                    | "table" | "blockquote" | "pre" | "hr" => {
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        pending_space = false;
                    }
                    "td" | "th" if !is_close => pending_space = true,
                    "a" if !is_close => {
                        if let Some(h) = html_attr(inside, "href") {
                            let target = unescape_html(h.trim());
                            state.add_link(target);
                        }
                    }
                    _ => {}
                }
            }
            '&' => {
                let tail = html.get(i + 1..).unwrap_or("");
                let semi = tail.char_indices().take(10).find(|&(_, k)| k == ';').map(|(p, _)| p);
                if let Some(p) = semi
                    && let Some(ch) = tail.get(..p).and_then(html_entity)
                {
                    if pending_space && !out.is_empty() && !out.ends_with(['\n', ' ']) {
                        out.push(' ');
                    }
                    pending_space = false;
                    out.push(ch);
                    let skip_to = i.saturating_add(p).saturating_add(1);
                    while chars.peek().is_some_and(|&(j, _)| j <= skip_to) {
                        chars.next();
                    }
                } else {
                    if pending_space && !out.is_empty() && !out.ends_with(['\n', ' ']) {
                        out.push(' ');
                    }
                    pending_space = false;
                    out.push('&');
                }
            }
            ch if ch.is_whitespace() => pending_space = true,
            ch => {
                if pending_space && !out.is_empty() && !out.ends_with(['\n', ' ']) {
                    out.push(' ');
                }
                pending_space = false;
                out.push(ch);
            }
        }
        if out.len() >= MAX_BODY_BYTES {
            break;
        }
    }
    out
}

fn html_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{A0}'),
        "copy" => Some('©'),
        "reg" => Some('®'),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        "hellip" => Some('…'),
        "laquo" => Some('«'),
        "raquo" => Some('»'),
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

fn unescape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(rest.get(..at).unwrap_or(""));
        let tail = rest.get(at + 1..).unwrap_or("");
        let semi = tail.char_indices().take(10).find(|&(_, k)| k == ';').map(|(p, _)| p);
        match semi.and_then(|p| tail.get(..p).and_then(html_entity).map(|c| (p, c))) {
            Some((p, c)) => {
                out.push(c);
                rest = tail.get(p + 1..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn html_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower.get(from..)?.find(name) {
        let at = from.saturating_add(rel);
        let before_ok = lower
            .get(..at)
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| c.is_ascii_whitespace() || c == '"' || c == '\'' || c == '/');
        let after = tag.get(at.saturating_add(name.len())..)?.trim_start();
        if before_ok && let Some(val) = after.strip_prefix('=') {
            let val = val.trim_start();
            return match val.chars().next() {
                Some(q @ ('"' | '\'')) => val.get(1..)?.split(q).next().map(str::to_owned),
                _ => val
                    .split(|c: char| c.is_ascii_whitespace() || c == '>')
                    .next()
                    .map(str::to_owned),
            };
        }
        from = at.saturating_add(name.len());
    }
    None
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

fn split_headers_body(bytes: &[u8]) -> (&[u8], &[u8]) {
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'\r'
            && bytes.get(i + 1) == Some(&b'\n')
            && bytes.get(i + 2) == Some(&b'\r')
            && bytes.get(i + 3) == Some(&b'\n')
        {
            return (bytes.get(..i).unwrap_or(&[]), bytes.get(i + 4..).unwrap_or(&[]));
        }
        if b == b'\n' && bytes.get(i + 1) == Some(&b'\n') {
            return (bytes.get(..i).unwrap_or(&[]), bytes.get(i + 2..).unwrap_or(&[]));
        }
        i = i.saturating_add(1);
    }
    (bytes, &[])
}

fn parse_headers(raw: &[u8]) -> (Vec<(String, String)>, bool) {
    let mut truncated = raw.len() > MAX_HEADER_BYTES;
    let bounded = raw.get(..raw.len().min(MAX_HEADER_BYTES)).unwrap_or(raw);
    let mut headers: Vec<(String, String)> = Vec::new();
    for raw_line in bounded.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        if matches!(line.first(), Some(b' ' | b'\t')) {
            if let Some((_, val)) = headers.last_mut() {
                let cont = String::from_utf8_lossy(line);
                let trimmed = cont.trim_start();
                if !trimmed.is_empty() {
                    if !val.is_empty() {
                        val.push(' ');
                    }
                    val.push_str(trimmed);
                }
            }
            continue;
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        if headers.len() >= MAX_HEADERS {
            truncated = true;
            break;
        }
        let name =
            String::from_utf8_lossy(line.get(..colon).unwrap_or(&[])).trim().to_ascii_lowercase();
        let val = String::from_utf8_lossy(line.get(colon + 1..).unwrap_or(&[])).trim().to_owned();
        headers.push((name, val));
    }
    (headers, truncated)
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn parse_header_params(value: &str) -> (String, Vec<(String, String)>) {
    let mut parts = split_header_semicolons(value);
    let main = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let mut params = Vec::new();
    for seg in parts {
        let Some((k, v)) = seg.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        params.push((key, unquote_param(v.trim())));
    }
    (main, params)
}

fn split_header_semicolons(input: &str) -> impl Iterator<Item = &str> {
    let mut start = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut items = Vec::new();
    for (i, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                if let Some(s) = input.get(start..i) {
                    items.push(s);
                }
                start = i.saturating_add(1);
            }
            _ => {}
        }
    }
    if let Some(s) = input.get(start..) {
        items.push(s);
    }
    items.into_iter()
}

fn unquote_param(raw: &str) -> String {
    let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return raw.to_owned();
    };
    let mut out = String::with_capacity(inner.len());
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            out.push(ch);
        }
    }
    out
}

fn param_value<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

fn param_filename(params: &[(String, String)]) -> Option<String> {
    for key in ["filename*", "name*"] {
        if let Some(val) = param_value(params, key) {
            return Some(decode_rfc2231(val));
        }
    }
    for key in ["filename", "name"] {
        if let Some(val) = param_value(params, key) {
            return Some(val.to_owned());
        }
    }
    None
}

fn decode_rfc2231(value: &str) -> String {
    let (charset, rest) = if let Some((cs, after_cs)) = value.split_once('\'') {
        let (_, encoded) = after_cs.split_once('\'').unwrap_or(("", after_cs));
        (cs, encoded)
    } else {
        ("utf-8", value)
    };
    let bytes = percent_decode_bytes(rest);
    decode_charset(&bytes, charset)
}

fn percent_decode_bytes(input: &str) -> Vec<u8> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0usize;
    while let Some(&b) = raw.get(i) {
        if b == b'%'
            && let (Some(&hi), Some(&lo)) = (raw.get(i + 1), raw.get(i + 2))
            && let (Some(h), Some(l)) = (hex_val(hi), hex_val(lo))
        {
            out.push((h << 4) | l);
            i = i.saturating_add(3);
            continue;
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    out
}

fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut count = 0usize;
    let mut prev_encoded = false;

    while let Some(start) = rest.find("=?") {
        if count >= MAX_ENCODED_WORDS {
            break;
        }
        let prefix = rest.get(..start).unwrap_or("");
        if !(prev_encoded && prefix.chars().all(|c| c == ' ' || c == '\t')) {
            out.push_str(prefix);
        }
        let after = rest.get(start + 2..).unwrap_or("");
        if let Some((decoded, consumed)) = parse_encoded_word(after) {
            out.push_str(&decoded);
            rest = after.get(consumed..).unwrap_or("");
            count = count.saturating_add(1);
            prev_encoded = true;
        } else {
            out.push_str("=?");
            rest = after;
            prev_encoded = false;
        }
    }
    out.push_str(rest);
    out
}

fn parse_encoded_word(after_prefix: &str) -> Option<(String, usize)> {
    let q1 = after_prefix.find('?')?;
    let charset = after_prefix.get(..q1)?;
    if charset.is_empty() || charset.len() > 64 {
        return None;
    }
    let after_q1 = after_prefix.get(q1 + 1..)?;
    let q2 = after_q1.find('?')?;
    let enc = after_q1.get(..q2)?;
    let after_q2 = after_q1.get(q2 + 1..)?;
    let end = after_q2.find("?=")?;
    let payload = after_q2.get(..end)?;
    let bytes = if enc.eq_ignore_ascii_case("b") {
        let (b, _) = decode_base64(payload.as_bytes(), MAX_PART_DECODED_BYTES);
        b
    } else if enc.eq_ignore_ascii_case("q") {
        decode_q_encoding(payload.as_bytes())
    } else {
        return None;
    };
    let consumed = q1
        .saturating_add(1)
        .saturating_add(q2)
        .saturating_add(1)
        .saturating_add(end)
        .saturating_add(2);
    Some((decode_charset(&bytes, charset), consumed))
}

fn decode_q_encoding(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while let Some(&b) = input.get(i) {
        if b == b'_' {
            out.push(b' ');
            i = i.saturating_add(1);
        } else if b == b'='
            && let (Some(&hi), Some(&lo)) = (input.get(i + 1), input.get(i + 2))
            && let (Some(h), Some(l)) = (hex_val(hi), hex_val(lo))
        {
            out.push((h << 4) | l);
            i = i.saturating_add(3);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    out
}

fn decode_quoted_printable(input: &[u8], max_out: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(input.len().min(max_out));
    let mut i = 0usize;
    let mut truncated = false;
    while let Some(&b) = input.get(i) {
        if out.len() >= max_out {
            truncated = true;
            break;
        }
        if b == b'=' {
            if input.get(i + 1) == Some(&b'\r') && input.get(i + 2) == Some(&b'\n') {
                i = i.saturating_add(3);
                continue;
            }
            if input.get(i + 1) == Some(&b'\n') {
                i = i.saturating_add(2);
                continue;
            }
            if let (Some(&hi), Some(&lo)) = (input.get(i + 1), input.get(i + 2))
                && let (Some(h), Some(l)) = (hex_val(hi), hex_val(lo))
            {
                out.push((h << 4) | l);
                i = i.saturating_add(3);
                continue;
            }
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    (out, truncated)
}

fn decode_base64(input: &[u8], max_out: usize) -> (Vec<u8>, bool) {
    let est = input.len().saturating_div(4).saturating_mul(3).min(max_out);
    let mut out = Vec::with_capacity(est);
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    let mut truncated = false;

    for &b in input {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let Some(v) = b64_val(b) else {
            continue;
        };
        if let Some(slot) = buf.get_mut(len) {
            *slot = v;
        }
        len = len.saturating_add(1);
        if len == 4 {
            let b0 =
                (buf.first().copied().unwrap_or(0) << 2) | (buf.get(1).copied().unwrap_or(0) >> 4);
            let b1 =
                (buf.get(1).copied().unwrap_or(0) << 4) | (buf.get(2).copied().unwrap_or(0) >> 2);
            let b2 = (buf.get(2).copied().unwrap_or(0) << 6) | buf.get(3).copied().unwrap_or(0);
            for byte in [b0, b1, b2] {
                if out.len() >= max_out {
                    return (out, true);
                }
                out.push(byte);
            }
            len = 0;
        }
    }
    if len >= 2 {
        let b0 = (buf.first().copied().unwrap_or(0) << 2) | (buf.get(1).copied().unwrap_or(0) >> 4);
        if out.len() < max_out {
            out.push(b0);
        } else {
            truncated = true;
        }
    }
    if len >= 3 {
        let b1 = (buf.get(1).copied().unwrap_or(0) << 4) | (buf.get(2).copied().unwrap_or(0) >> 2);
        if out.len() < max_out {
            out.push(b1);
        } else {
            truncated = true;
        }
    }
    (out, truncated)
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let norm = charset.trim().trim_matches('"').to_ascii_lowercase();
    let cp_id = match norm.as_str() {
        "" | "utf-8" | "utf8" | "us-ascii" | "ascii" => 65001,
        "utf-16le" | "utf16le" => 1200,
        "windows-1250" | "cp1250" => 1250,
        "windows-1251" | "cp1251" => 1251,
        "windows-1252" | "cp1252" => 1252,
        "windows-1253" | "cp1253" => 1253,
        "windows-1254" | "cp1254" => 1254,
        "windows-1255" | "cp1255" => 1255,
        "windows-1256" | "cp1256" => 1256,
        "windows-1257" | "cp1257" => 1257,
        "windows-1258" | "cp1258" => 1258,
        "iso-8859-1" | "latin1" | "latin-1" => 28591,
        "iso-8859-2" | "latin2" | "latin-2" => 28592,
        "iso-8859-5" => 28595,
        "iso-8859-6" => 28596,
        "iso-8859-7" => 28597,
        "iso-8859-8" => 28598,
        "iso-8859-9" => 28599,
        "iso-8859-15" | "latin9" | "latin-9" => 28605,
        "koi8-r" | "koi8r" => 20866,
        "koi8-u" | "koi8u" => 21866,
        "cp866" | "ibm866" | "866" => 866,
        _ => return String::from_utf8_lossy(bytes).into_owned(),
    };
    decode_codepage(bytes, CodePage::from_id(cp_id))
}

fn split_multipart<'a>(body: &'a [u8], boundary: &str) -> (Vec<&'a [u8]>, bool) {
    let delim = format!("--{boundary}");
    let delim_bytes = delim.as_bytes();
    let mut parts: Vec<&'a [u8]> = Vec::new();
    let mut cur_start: Option<usize> = None;
    let mut closed = false;
    let mut pos = 0usize;

    while pos <= body.len() {
        let rest = body.get(pos..).unwrap_or(&[]);
        if rest.is_empty() {
            break;
        }
        let line_len =
            rest.iter().position(|&b| b == b'\n').map_or(rest.len(), |p| p.saturating_add(1));
        let line_with_nl = rest.get(..line_len).unwrap_or(&[]);
        let no_nl = line_with_nl.strip_suffix(b"\n").unwrap_or(line_with_nl);
        let line = no_nl.strip_suffix(b"\r").unwrap_or(no_nl);

        if let Some(after) = line.strip_prefix(delim_bytes) {
            let is_close =
                after.strip_prefix(b"--").is_some_and(|t| t.iter().all(u8::is_ascii_whitespace));
            let is_sep = after.iter().all(u8::is_ascii_whitespace);
            if is_close || is_sep {
                if let Some(start) = cur_start {
                    let mut end = pos;
                    if end >= start.saturating_add(2) && body.get(end - 2..end) == Some(b"\r\n") {
                        end -= 2;
                    } else if end >= start.saturating_add(1)
                        && body.get(end - 1..end) == Some(b"\n")
                    {
                        end -= 1;
                    }
                    if let Some(slice) = body.get(start..end) {
                        parts.push(slice);
                    }
                }
                if is_close {
                    closed = true;
                    break;
                }
                cur_start = Some(pos.saturating_add(line_len));
            }
        }
        pos = pos.saturating_add(line_len);
    }

    if !closed
        && let Some(start) = cur_start
        && let Some(slice) = body.get(start..)
        && !slice.is_empty()
    {
        parts.push(slice);
    }
    (parts, closed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PreviewPolicy;
    use crate::model::{FileFormat, Preview};

    fn render(data: &[u8]) -> Result<Preview, PreviewError> {
        let policy = PreviewPolicy::default();
        let mut sink = Sink::new(&policy);
        extract(data, &mut sink)?;
        Ok(sink.finish(FileFormat::PlainText))
    }

    fn all_text(p: &Preview) -> String {
        let mut out = String::new();
        for s in &p.sections {
            for b in &s.blocks {
                match b {
                    Block::Para(para) => {
                        out.push_str(&para.text());
                        out.push('\n');
                    }
                    Block::Table(tbl) => {
                        for row in &tbl.rows {
                            for cell in &row.cells {
                                for para in &cell.paras {
                                    out.push_str(&para.text());
                                    out.push(' ');
                                }
                            }
                            out.push('\n');
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }

    #[test]
    fn multipart_mixed_with_base64_attachment_and_qp_cyrillic() -> Result<(), PreviewError> {
        let msg = concat!(
            "From: Alice <alice@example.com>\r\n",
            "To: Bob <bob@example.com>\r\n",
            "Subject: =?UTF-8?B?0J/RgNC40LLQtdGC?= =?UTF-8?Q?_2026?=\r\n",
            "Date: Wed, 3 Jan 2026 10:00:00 +0000\r\n",
            "Message-ID: <1@example.com>\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"mix\"\r\n",
            "\r\n",
            "--mix\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "=D0=9F=D1=80=D0=B8=D0=B2=D0=B5=D1=82, =D0=BC=D0=B8=D1=80!\r\n",
            "--mix\r\n",
            "Content-Type: application/pdf; name=\"report.pdf\"\r\n",
            "Content-Disposition: attachment; filename=\"report.pdf\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "JVBERi0xLjQK\r\n",
            "--mix--\r\n"
        );
        let p = render(msg.as_bytes())?;
        let txt = all_text(&p);
        assert!(txt.contains("Привет 2026"), "{txt}");
        assert!(txt.contains("Привет, мир!"), "{txt}");
        assert!(txt.contains("Alice <alice@example.com>"), "{txt}");
        assert!(txt.contains("report.pdf"), "{txt}");
        assert!(txt.contains("application/pdf"), "{txt}");
        assert!(txt.contains("9 B"), "{txt}");
        assert!(p.sections.iter().any(|s| s.name == "Attachments"));
        Ok(())
    }

    #[test]
    fn alternative_prefers_plain_and_notes_html() -> Result<(), PreviewError> {
        let msg = concat!(
            "From: a@example.com\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/alternative; boundary=\"alt\"\r\n",
            "\r\n",
            "--alt\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "Plain message body\r\n",
            "--alt\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<html><body><p>HTML body</p><a href=\"https://example.org\">link</a></body></html>\r\n",
            "--alt--\r\n"
        );
        let p = render(msg.as_bytes())?;
        let txt = all_text(&p);
        assert!(txt.contains("Plain message body"), "{txt}");
        assert!(!txt.contains("HTML body"), "{txt}");
        assert!(p.notices.iter().any(|n| n.detail.contains("HTML alternative")));
        assert!(p.sections.iter().any(|s| s.name == "Links"));
        Ok(())
    }

    #[test]
    fn html_only_fallback_strips_scripts_and_tags() -> Result<(), PreviewError> {
        let msg = concat!(
            "From: a@example.com\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<html><head><title>Hidden</title></head>",
            "<body><style>body{color:red}</style><script>alert(1)</script>",
            "<p>Hello &amp; <b>welcome</b>!</p>",
            "<a href=\"https://safe.example/doc\">open</a></body></html>"
        );
        let p = render(msg.as_bytes())?;
        let txt = all_text(&p);
        assert!(txt.contains("Hello & welcome!"), "{txt}");
        assert!(!txt.contains("alert(1)"), "{txt}");
        assert!(!txt.contains("color:red"), "{txt}");
        assert!(!txt.contains("<p>"), "{txt}");
        assert!(!txt.contains("Hidden"), "{txt}");
        assert!(txt.contains("https://safe.example/doc"), "{txt}");
        Ok(())
    }

    #[test]
    fn decodes_koi8r_and_windows1251_and_latin1() -> Result<(), PreviewError> {
        let mut msg = b"From: a@example.com\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=koi8-r\r\n\r\n".to_vec();
        msg.extend_from_slice(&[0xF0, 0xD2, 0xC9, 0xD7, 0xC5, 0xD4]);
        let p = render(&msg)?;
        assert!(all_text(&p).contains("Привет"));

        let win = b"From: a@example.com\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=windows-1251\r\n\r\n\xCF\xF0\xE8\xE2\xE5\xF2";
        let pw = render(win)?;
        assert!(all_text(&pw).contains("Привет"));

        let latin = b"From: a@example.com\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=iso-8859-1\r\n\r\ncaf\xE9";
        let p2 = render(latin)?;
        assert!(all_text(&p2).contains("café"));
        Ok(())
    }

    #[test]
    fn depth_limit_and_malformed_boundaries_never_fail() -> Result<(), PreviewError> {
        let mut deep = String::from("Plain leaf");
        for i in 0..10 {
            let b = format!("b{i}");
            deep = format!(
                "Content-Type: multipart/mixed; boundary=\"{b}\"\r\n\r\n--{b}\r\n{deep}\r\n--{b}--\r\n"
            );
        }
        let p = render(deep.as_bytes())?;
        assert!(p.stats.truncated);

        let bad = b"From: a@example.com\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"x\"\r\n\r\nno boundaries here";
        let p2 = render(bad)?;
        assert!(p2.notices.iter().any(|n| n.kind == NoticeKind::Skipped));
        Ok(())
    }

    #[test]
    fn nested_rfc822_message_renders_headers_inline() -> Result<(), PreviewError> {
        let msg = concat!(
            "From: outer@example.com\r\n",
            "Subject: Outer\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"m\"\r\n",
            "\r\n",
            "--m\r\n",
            "Content-Type: message/rfc822\r\n",
            "\r\n",
            "From: inner@example.com\r\n",
            "Subject: Inner subject\r\n",
            "\r\n",
            "Inner body text\r\n",
            "--m--\r\n"
        );
        let p = render(msg.as_bytes())?;
        let txt = all_text(&p);
        assert!(txt.contains("Attached message: Inner subject"), "{txt}");
        assert!(txt.contains("inner@example.com"), "{txt}");
        assert!(txt.contains("Inner body text"), "{txt}");
        Ok(())
    }
}
