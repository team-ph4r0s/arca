// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! RFC 5322 / MIME multipart e-mail scanner (`.eml`, `.mht`).
//!
//! Recognises messages strictly from content headers, unfolds and decodes
//! RFC 2047 encoded words, records forensic metadata and header anomalies,
//! walks MIME multipart trees within strict depth/part/byte budgets, scans
//! HTML/text parts for active content and remote trackers, inventories
//! attachments and recursively inspects nested documents and `message/rfc822`
//! messages. Nothing is ever executed or fetched.

use arca_container::text::{CodePage, decode_codepage, display_safe};

use crate::format::Magic;
use crate::report::{EmbeddedKind, EmbeddedObject, MetaKey, RefKind, Severity, ThreatKind};
use crate::{Abort, Ctx, formulas, has_bidi, memfind_ci, ole, ooxml, url};

/// Bytes examined by [`looks_like_eml`] when validating the header block.
const MAX_DETECT_HEADER_BYTES: usize = 16 << 10;
/// Maximum raw header block size parsed for a single message or MIME part.
const MAX_PARSE_HEADER_BYTES: usize = 256 << 10;
/// Maximum number of header fields parsed for a single message or MIME part.
const MAX_HEADERS: usize = 512;
/// Maximum MIME nesting depth walked recursively.
const MAX_DEPTH: usize = 6;
/// Maximum total MIME parts examined across a single message.
const MAX_PARTS: usize = 256;
/// Maximum RFC 2047 encoded words decoded in one header value.
const MAX_ENCODED_WORDS: usize = 64;
/// Maximum decoded byte size accepted for a single MIME part.
const MAX_PART_DECODED_BYTES: usize = 16 << 20;
/// Maximum external URLs recorded from a single text or HTML part.
const MAX_URLS_PER_PART: usize = 256;
/// Maximum length accepted for a MIME multipart boundary token.
const MAX_BOUNDARY_LEN: usize = 200;
/// Maximum `Received` hop entries summarized in metadata.
const MAX_RECEIVED_SUMMARY: usize = 16;

/// Strong RFC 5322 / MIME mail header names (lowercased ASCII).
const STRONG_HEADERS: &[&str] = &[
    "from",
    "to",
    "cc",
    "subject",
    "date",
    "message-id",
    "received",
    "return-path",
    "content-type",
    "reply-to",
];

/// HTML event-handler attributes flagged in `text/html` parts.
const HTML_EVENT_HANDLERS: &[&str] = &[
    "onafterprint",
    "onanimationstart",
    "onauxclick",
    "onbeforeunload",
    "onblur",
    "onchange",
    "onclick",
    "oncontextmenu",
    "oncopy",
    "oncut",
    "ondblclick",
    "ondrag",
    "ondrop",
    "onerror",
    "onfocus",
    "onfocusin",
    "onfocusout",
    "onhashchange",
    "oninput",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onmessage",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onpageshow",
    "onpaste",
    "onpointerdown",
    "onresize",
    "onscroll",
    "onstorage",
    "onsubmit",
    "ontoggle",
    "ontransitionend",
    "onunload",
    "onwheel",
];

/// Mutable walk counters shared across recursive MIME parts.
#[derive(Default)]
struct WalkState {
    parts: usize,
    limit_reported: bool,
}

impl WalkState {
    fn take_part(&mut self, ctx: &mut Ctx<'_>, loc: &str) -> bool {
        if self.parts >= MAX_PARTS {
            if !self.limit_reported {
                self.limit_reported = true;
                ctx.report.add(
                    ThreatKind::ScanLimitReached,
                    loc,
                    format!("MIME part limit ({MAX_PARTS}) reached; remaining parts not inspected"),
                );
            }
            return false;
        }
        self.parts = self.parts.saturating_add(1);
        true
    }
}

/// Content-only detection of RFC 5322 / MIME e-mail messages (CRLF or LF).
///
/// Requires syntactically valid header lines in the leading header block
/// (up to 16 KiB or the first blank line) and either `MIME-Version:` or at
/// least two strong mail headers including `From:` or `Received:`.
#[must_use]
pub(crate) fn looks_like_eml(bytes: &[u8]) -> bool {
    let bytes = strip_utf8_bom(bytes);
    if bytes.is_empty() {
        return false;
    }
    let head = bytes.get(..bytes.len().min(MAX_DETECT_HEADER_BYTES)).unwrap_or(bytes);
    if head.first() == Some(&b'<') || head.contains(&0) {
        return false;
    }
    let (header_block, found_blank) = slice_header_block(head);
    // If we hit the 16 KiB cap mid-header without a blank line, ignore the partial last line.
    let inspect = if !found_blank && bytes.len() > MAX_DETECT_HEADER_BYTES {
        match header_block.iter().rposition(|&b| b == b'\n') {
            Some(pos) => header_block.get(..=pos).unwrap_or(header_block),
            None => return false,
        }
    } else {
        header_block
    };
    if inspect.is_empty() {
        return false;
    }

    let mut saw_header = false;
    let mut has_mime_version = false;
    let mut has_from = false;
    let mut has_received = false;
    let mut has_snapshot_loc = false;
    let mut strong_count = 0usize;

    for raw_line in inspect.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        if matches!(line.first(), Some(b' ' | b'\t')) {
            if !saw_header {
                return false;
            }
            continue;
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            return false;
        };
        let Some(name_bytes) = line.get(..colon) else {
            return false;
        };
        if name_bytes.is_empty()
            || !name_bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return false;
        }
        saw_header = true;
        let name = String::from_utf8_lossy(name_bytes).to_ascii_lowercase();
        if name == "mime-version" {
            has_mime_version = true;
        } else if name == "snapshot-content-location" {
            has_snapshot_loc = true;
        } else {
            if name == "from" {
                has_from = true;
            }
            if name == "received" {
                has_received = true;
            }
            if STRONG_HEADERS.contains(&name.as_str()) {
                strong_count = strong_count.saturating_add(1);
            }
        }
    }

    // Saved web pages (MHTML) carry `MIME-Version` + `Snapshot-Content-Location` without mail headers.
    if has_snapshot_loc && !(has_from || has_received) {
        return false;
    }
    has_mime_version || (strong_count >= 2 && (has_from || has_received))
}

/// Scans an RFC 5322 / MIME e-mail message.
pub(crate) fn scan(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) -> Result<(), Abort> {
    let mut state = WalkState::default();
    scan_message(ctx, data, loc, 0, &mut state)
}

fn scan_message(
    ctx: &mut Ctx<'_>,
    data: &[u8],
    loc: &str,
    depth: usize,
    state: &mut WalkState,
) -> Result<(), Abort> {
    if depth > MAX_DEPTH {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            format!("MIME nesting depth ({MAX_DEPTH}) exceeded; message not inspected"),
        );
        return Ok(());
    }
    if !state.take_part(ctx, loc) {
        return Ok(());
    }
    let data = strip_utf8_bom(data);
    let (raw_headers, body) = split_headers_body(data);
    let (headers, truncated) = parse_headers(raw_headers);
    if truncated {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            "message header block exceeded parser limit and was truncated",
        );
    }

    record_message_metadata(ctx, &headers, loc);
    check_header_anomalies(ctx, &headers, loc);
    scan_part_body(ctx, &headers, body, loc, depth, state, false)
}

fn scan_part_body(
    ctx: &mut Ctx<'_>,
    headers: &[(String, String)],
    raw_body: &[u8],
    loc: &str,
    depth: usize,
    state: &mut WalkState,
    is_child_part: bool,
) -> Result<(), Abort> {
    let ct_raw = header_value(headers, "content-type").unwrap_or("text/plain");
    let (media_type, ct_params) = parse_header_params(ct_raw);
    let disp_raw = header_value(headers, "content-disposition").unwrap_or("");
    let (disposition, disp_params) = parse_header_params(disp_raw);

    let file_name = param_filename(&disp_params)
        .or_else(|| param_filename(&ct_params))
        .map(|s| decode_rfc2047(&s));
    let charset = param_value(&ct_params, "charset").unwrap_or("utf-8");

    if let Some(ref name) = file_name
        && has_bidi(name)
    {
        ctx.report.add(
            ThreatKind::BidiOverride,
            loc,
            format!(
                "attachment filename contains bidirectional override characters: {}",
                display_safe(name, 120)
            ),
        );
    }

    if media_type.starts_with("multipart/") {
        if depth >= MAX_DEPTH {
            ctx.report.add(
                ThreatKind::ScanLimitReached,
                loc,
                format!("MIME nesting depth ({MAX_DEPTH}) exceeded; multipart body not inspected"),
            );
            return Ok(());
        }
        let Some(boundary) = param_value(&ct_params, "boundary") else {
            ctx.report.add(
                ThreatKind::MalformedContainer,
                loc,
                format!("{media_type} part is missing a boundary parameter"),
            );
            return Ok(());
        };
        if boundary.is_empty() || boundary.len() > MAX_BOUNDARY_LEN {
            ctx.report.add(
                ThreatKind::MalformedContainer,
                loc,
                "MIME multipart boundary is empty or exceeds length limit",
            );
            return Ok(());
        }
        let (parts, closed) = split_multipart(raw_body, boundary);
        if parts.is_empty() {
            ctx.report.add(
                ThreatKind::MalformedContainer,
                loc,
                "MIME multipart body contains no valid parts",
            );
            return Ok(());
        }
        if !closed {
            ctx.report.add_with(
                ThreatKind::MalformedContainer,
                Severity::Low,
                loc,
                "MIME multipart closing boundary is missing",
            );
        }
        for (idx, part_bytes) in parts.iter().enumerate() {
            let part_loc = Ctx::join(loc, &format!("part-{}", idx.saturating_add(1)));
            if !state.take_part(ctx, &part_loc) {
                break;
            }
            ctx.report.stats.parts_scanned = ctx.report.stats.parts_scanned.saturating_add(1);
            let (p_raw_headers, p_body) = split_headers_body(part_bytes);
            let (p_headers, p_trunc) = parse_headers(p_raw_headers);
            if p_trunc {
                ctx.report.add(
                    ThreatKind::ScanLimitReached,
                    &part_loc,
                    "MIME part header block exceeded parser limit and was truncated",
                );
            }
            scan_part_body(
                ctx,
                &p_headers,
                p_body,
                &part_loc,
                depth.saturating_add(1),
                state,
                true,
            )?;
        }
        return Ok(());
    }

    let encoding = header_value(headers, "content-transfer-encoding")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let decoded_owned = decode_transfer_body(ctx, raw_body, &encoding, loc);
    let Some(decoded) = decoded_owned else {
        return Ok(());
    };

    let is_message_rfc822 = media_type == "message/rfc822";
    let is_attachment = disposition.eq_ignore_ascii_case("attachment")
        || file_name.is_some()
        || (is_child_part && !media_type.starts_with("text/") && !is_message_rfc822);

    if is_message_rfc822 {
        let name = file_name.as_deref().unwrap_or("message.eml");
        push_embedded(ctx, loc, EmbeddedKind::Document, &media_type, name, &decoded);
        ctx.report.add(
            ThreatKind::EmbeddedDocument,
            loc,
            "nested message/rfc822 e-mail (scanned recursively)",
        );
        return scan_message(ctx, &decoded, loc, depth.saturating_add(1), state);
    }

    if is_attachment {
        let name = file_name.as_deref().unwrap_or("");
        scan_attachment(ctx, &decoded, &media_type, name, loc)?;
        // Also scan inline/attached text or HTML bodies directly so markup/script traps are caught.
        if media_type == "text/html" || media_type == "application/xhtml+xml" {
            let text = decode_charset(&decoded, charset);
            scan_html_part(ctx, &text, loc);
        } else if media_type.starts_with("text/") {
            let text = decode_charset(&decoded, charset);
            scan_plain_part(ctx, &text, loc);
        }
        return Ok(());
    }

    if media_type == "text/html" || media_type == "application/xhtml+xml" {
        let text = decode_charset(&decoded, charset);
        scan_html_part(ctx, &text, loc);
    } else if media_type.starts_with("text/") {
        let text = decode_charset(&decoded, charset);
        scan_plain_part(ctx, &text, loc);
    } else {
        let name = file_name.as_deref().unwrap_or("");
        scan_attachment(ctx, &decoded, &media_type, name, loc)?;
    }
    Ok(())
}

fn scan_attachment(
    ctx: &mut Ctx<'_>,
    decoded: &[u8],
    media_type: &str,
    file_name: &str,
    loc: &str,
) -> Result<(), Abort> {
    let magic = crate::format::sniff(decoded);
    let ext = file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let dangerous_ext = !ext.is_empty() && ole::is_dangerous_extension(&ext);

    let embedded_kind = match magic {
        Magic::Executable(_) => EmbeddedKind::Executable,
        Magic::Zip | Magic::Ole2 | Magic::Pdf | Magic::Rtf | Magic::Jet(_) => {
            EmbeddedKind::Document
        }
        _ if dangerous_ext => EmbeddedKind::Executable,
        _ => EmbeddedKind::Other,
    };
    push_embedded(ctx, loc, embedded_kind, media_type, file_name, decoded);

    if dangerous_ext {
        ctx.report.add(
            ThreatKind::EmbeddedExecutable,
            loc,
            format!(
                "attachment carries dangerous extension .{ext}: {}",
                display_safe(file_name, 120)
            ),
        );
    }

    match magic {
        Magic::Empty => {}
        Magic::Executable(_) => {
            if !dangerous_ext {
                ctx.report.add(
                    ThreatKind::EmbeddedExecutable,
                    loc,
                    format!(
                        "executable content disguised as {} attachment ({})",
                        display_safe(media_type, 64),
                        display_safe(file_name, 120)
                    ),
                );
            }
            if !ext.is_empty() && !dangerous_ext {
                ctx.report.add(
                    ThreatKind::ContentTypeMismatch,
                    loc,
                    format!("attachment .{ext} contains executable magic bytes"),
                );
            }
        }
        Magic::Zip | Magic::Ole2 | Magic::Pdf | Magic::Rtf | Magic::Jet(_) => {
            let fmt = ctx.scan_nested(decoded, loc)?;
            ctx.report.add(
                ThreatKind::EmbeddedDocument,
                loc,
                format!("embedded {fmt:?} attachment (scanned recursively)"),
            );
        }
        Magic::Image(_) | Magic::Media | Magic::Text => {
            let _ = ctx.scan_nested(decoded, loc)?;
        }
        Magic::Unknown => {
            if !media_type.starts_with("text/") && !dangerous_ext {
                ctx.report.add(
                    ThreatKind::ScanLimitReached,
                    loc,
                    format!(
                        "attachment {} ({}) is of a kind the scanner cannot read; it was not inspected",
                        display_safe(file_name, 120),
                        display_safe(media_type, 64)
                    ),
                );
            }
        }
    }
    Ok(())
}

fn push_embedded(
    ctx: &mut Ctx<'_>,
    loc: &str,
    kind: EmbeddedKind,
    media_type: &str,
    file_name: &str,
    data: &[u8],
) {
    ctx.report.embedded.push(EmbeddedObject {
        location: loc.to_owned(),
        kind,
        class_name: display_safe(media_type, 128),
        clsid: String::new(),
        file_name: display_safe(file_name, 260),
        size: u64::try_from(data.len()).unwrap_or(u64::MAX),
        sha256: arca_digest::sha256(data).to_string(),
    });
}

fn decode_transfer_body(
    ctx: &mut Ctx<'_>,
    raw: &[u8],
    encoding: &str,
    loc: &str,
) -> Option<Vec<u8>> {
    let remaining = usize::try_from(ctx.budget.remaining()).unwrap_or(MAX_PART_DECODED_BYTES);
    let max_out = remaining.min(MAX_PART_DECODED_BYTES);
    let (decoded, truncated) = match encoding {
        "base64" => decode_base64(raw, max_out),
        "quoted-printable" => decode_quoted_printable(raw, max_out),
        "" | "7bit" | "8bit" | "binary" => {
            let take = raw.len().min(max_out);
            let slice = raw.get(..take).unwrap_or(&[]);
            (slice.to_vec(), raw.len() > take)
        }
        other => {
            ctx.report.add(
                ThreatKind::ScanLimitReached,
                loc,
                format!("unsupported Content-Transfer-Encoding: {}", display_safe(other, 64)),
            );
            return None;
        }
    };
    if truncated {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            "decoded MIME part exceeded size budget and was truncated",
        );
    }
    let produced = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
    let consumed = u64::try_from(raw.len()).unwrap_or(u64::MAX);
    if ctx.budget.charge(produced, consumed).is_err() {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            "shared decompression/decoding budget exceeded while reading MIME part",
        );
        return None;
    }
    ctx.report.stats.bytes_inflated = ctx.report.stats.bytes_inflated.saturating_add(produced);
    Some(decoded)
}

fn record_message_metadata(ctx: &mut Ctx<'_>, headers: &[(String, String)], loc: &str) {
    if let Some(from) = header_value(headers, "from") {
        let val = decode_rfc2047(from);
        ctx.report.meta(MetaKey::Author, "", &val, loc);
    }
    if let Some(subject) = header_value(headers, "subject") {
        let val = decode_rfc2047(subject);
        ctx.report.meta(MetaKey::Title, "", &val, loc);
    }
    if let Some(date) = header_value(headers, "date") {
        ctx.report.meta(MetaKey::Created, "", date, loc);
    }
    for (header, meta_name) in
        [("to", "To"), ("cc", "Cc"), ("reply-to", "Reply-To"), ("message-id", "Message-ID")]
    {
        if let Some(val) = header_value(headers, header) {
            let decoded = decode_rfc2047(val);
            ctx.report.meta(MetaKey::CustomProperty, meta_name, &decoded, loc);
        }
    }
    for header in ["x-mailer", "user-agent"] {
        if let Some(val) = header_value(headers, header) {
            let decoded = decode_rfc2047(val);
            ctx.report.meta(MetaKey::Application, "", &decoded, loc);
        }
    }
    let received: Vec<&str> = header_values(headers, "received").collect();
    if !received.is_empty() {
        let summary = summarize_received(&received);
        ctx.report.meta(MetaKey::CustomProperty, "Received-Hops", &summary, loc);
    }
    let auth_results: Vec<&str> = header_values(headers, "authentication-results").collect();
    if !auth_results.is_empty() {
        let summary = summarize_auth_results(&auth_results);
        if !summary.is_empty() {
            ctx.report.meta(MetaKey::CustomProperty, "Authentication-Results", &summary, loc);
        }
    }
}

fn check_header_anomalies(ctx: &mut Ctx<'_>, headers: &[(String, String)], loc: &str) {
    for field in ["subject", "from", "to", "cc", "reply-to"] {
        if let Some(raw) = header_value(headers, field) {
            let decoded = decode_rfc2047(raw);
            if has_bidi(&decoded) {
                ctx.report.add(
                    ThreatKind::BidiOverride,
                    loc,
                    format!("{field} header contains bidirectional override characters"),
                );
            }
        }
    }

    if let (Some(from_raw), Some(reply_raw)) =
        (header_value(headers, "from"), header_value(headers, "reply-to"))
    {
        let from_domain = extract_email_domain(&decode_rfc2047(from_raw));
        let reply_domain = extract_email_domain(&decode_rfc2047(reply_raw));
        if let (Some(fd), Some(rd)) = (from_domain, reply_domain)
            && fd != rd
        {
            ctx.report.add_with(
                ThreatKind::AuthorMetadata,
                Severity::Medium,
                loc,
                format!(
                    "Reply-To domain ({}) differs from From domain ({})",
                    display_safe(&rd, 128),
                    display_safe(&fd, 128)
                ),
            );
        }
    }

    let received_count = header_values(headers, "received").count();
    if received_count > 0 {
        let ips = collect_received_ips(headers);
        let detail = if ips.is_empty() {
            format!("{received_count} Received routing header(s) reveal mail relay trail")
        } else {
            format!(
                "{received_count} Received routing header(s) reveal relay IP/host trail: {}",
                display_safe(&ips.join(", "), 240)
            )
        };
        ctx.report.add_with(ThreatKind::PersonalIdentifier, Severity::Low, loc, detail);
    }
}

fn summarize_received(received: &[&str]) -> String {
    let mut hops = Vec::new();
    for entry in received.iter().take(MAX_RECEIVED_SUMMARY) {
        if let Some(from_idx) = memfind_ci(entry.as_bytes(), b"from ") {
            let rest = entry.get(from_idx + 5..).unwrap_or("");
            let token = rest.split_whitespace().next().unwrap_or("");
            if !token.is_empty() {
                hops.push(token);
            }
        }
    }
    if hops.is_empty() {
        format!("{} hop(s)", received.len())
    } else {
        format!("{} hop(s): {}", received.len(), hops.join(" -> "))
    }
}

fn collect_received_ips(headers: &[(String, String)]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for entry in header_values(headers, "received").take(MAX_RECEIVED_SUMMARY) {
        for token in entry.split(|c: char| {
            c.is_ascii_whitespace() || matches!(c, '[' | ']' | '(' | ')' | ',' | ';')
        }) {
            if looks_like_ip(token) && !found.iter().any(|s| s == token) {
                found.push(token.to_owned());
                if found.len() >= 8 {
                    return found;
                }
            }
        }
    }
    found
}

fn looks_like_ip(token: &str) -> bool {
    if token.split('.').count() == 4
        && token.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u8>().is_ok()
        })
    {
        return true;
    }
    // Minimal IPv6 check: contains at least two ':' and only hex digits / ':' / '.'.
    let colons = token.bytes().filter(|&b| b == b':').count();
    colons >= 2
        && token.len() <= 45
        && token.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
}

fn summarize_auth_results(entries: &[&str]) -> String {
    let mut verdicts = Vec::new();
    for entry in entries.iter().take(8) {
        for part in entry.split(';') {
            let trimmed = part.trim();
            let lower = trimmed.to_ascii_lowercase();
            for mech in ["spf=", "dkim=", "dmarc="] {
                if let Some(pos) = lower.find(mech)
                    && let Some(slice) = trimmed.get(pos..)
                {
                    let tok = slice.split_whitespace().next().unwrap_or("");
                    if !tok.is_empty() && verdicts.len() < 12 {
                        verdicts.push(tok.to_owned());
                    }
                }
            }
        }
    }
    verdicts.join("; ")
}

fn extract_email_domain(header: &str) -> Option<String> {
    let candidate = if let (Some(lt), Some(gt)) = (header.rfind('<'), header.rfind('>'))
        && lt < gt
    {
        header.get(lt + 1..gt).unwrap_or(header)
    } else {
        header
    };
    let at = candidate.rfind('@')?;
    let after = candidate.get(at + 1..)?;
    let domain: String = after
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        .collect();
    if domain.is_empty() || !domain.contains('.') {
        None
    } else {
        Some(domain.to_ascii_lowercase())
    }
}

/// Scans an HTML MIME part for active content, forms, event handlers, script URIs,
/// and external references (tracking images, stylesheets, frames, hyperlinks).
fn scan_html_part(ctx: &mut Ctx<'_>, text: &str, loc: &str) {
    const TAGS: &[(&[u8], &str)] = &[
        (b"script", "<script> element"),
        (b"iframe", "<iframe> element"),
        (b"frame", "<frame> element"),
        (b"object", "<object> element"),
        (b"embed", "<embed> element"),
        (b"applet", "<applet> element"),
        (b"form", "<form> element"),
        (b"hta:application", "HTA application declaration"),
    ];
    if has_bidi(text) {
        ctx.report.add(
            ThreatKind::BidiOverride,
            loc,
            "HTML body contains bidirectional override characters",
        );
    }
    let bytes = text.as_bytes();
    let mut seen: Vec<&'static str> = Vec::new();
    let mut note = |what: &'static str| {
        if !seen.contains(&what) {
            seen.push(what);
        }
    };
    let mut in_tag = false;
    let mut tag_quote: Option<u8> = None;
    let mut refs_recorded = 0usize;
    let mut i = 0usize;

    while let Some(&b) = bytes.get(i) {
        if in_tag {
            match (tag_quote, b) {
                (Some(q), c) if c == q => tag_quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => tag_quote = Some(b),
                (None, b'>') => in_tag = false,
                _ => {}
            }
        }
        match b {
            b'<' => {
                let rest = bytes.get(i + 1..).unwrap_or(&[]);
                if tag_quote.is_none() && rest.first().is_some_and(u8::is_ascii_alphabetic) {
                    in_tag = true;
                }
                for (name, what) in TAGS {
                    if starts_with_ci(rest, name) && name_ends(rest.get(name.len())) {
                        note(what);
                    }
                }
                let is_tag =
                    |name: &[u8]| starts_with_ci(rest, name) && name_ends(rest.get(name.len()));
                if is_tag(b"meta")
                    || is_tag(b"img")
                    || is_tag(b"link")
                    || is_tag(b"iframe")
                    || is_tag(b"form")
                    || is_tag(b"a")
                {
                    let tag_end = rest
                        .iter()
                        .take(4096)
                        .position(|&c| c == b'>')
                        .unwrap_or(rest.len().min(4096));
                    let tag_bytes = rest.get(..tag_end).unwrap_or(&[]);
                    let tag = String::from_utf8_lossy(tag_bytes);
                    if is_tag(b"meta") && memfind_ci(tag_bytes, b"refresh").is_some() {
                        note("meta refresh redirect");
                    }
                    if refs_recorded < MAX_URLS_PER_PART {
                        let attr_target = if is_tag(b"img") {
                            html_attr(&tag, "src").map(|v| (v, RefKind::Image, true))
                        } else if is_tag(b"link") {
                            html_attr(&tag, "href").map(|v| (v, RefKind::Stylesheet, true))
                        } else if is_tag(b"iframe") {
                            html_attr(&tag, "src").map(|v| (v, RefKind::Frame, true))
                        } else if is_tag(b"form") {
                            html_attr(&tag, "action").map(|v| (v, RefKind::Other, false))
                        } else if is_tag(b"a") {
                            html_attr(&tag, "href").map(|v| (v, RefKind::Hyperlink, false))
                        } else {
                            None
                        };
                        if let Some((target, kind, auto_load)) = attr_target
                            && url::leaves_package(&target)
                        {
                            refs_recorded = refs_recorded.saturating_add(1);
                            ooxml::record_external(ctx, &target, kind, auto_load, loc);
                        }
                    }
                }
            }
            b'=' if in_tag && tag_quote.is_none() => {
                let mut end = i;
                while end > 0 && bytes.get(end - 1).is_some_and(|c| c.is_ascii_whitespace()) {
                    end -= 1;
                }
                let mut start = end;
                while start > 0 && bytes.get(start - 1).is_some_and(u8::is_ascii_alphabetic) {
                    start -= 1;
                }
                let ident = bytes.get(start..end).unwrap_or(&[]);
                let boundary = start == 0
                    || bytes.get(start - 1).is_some_and(|c| {
                        c.is_ascii_whitespace() || matches!(c, b'"' | b'\'' | b'/')
                    });
                if boundary
                    && HTML_EVENT_HANDLERS.iter().any(|h| ident.eq_ignore_ascii_case(h.as_bytes()))
                {
                    note("event handler attribute (on...=)");
                }
            }
            b':' => {
                let mut word = String::new();
                let mut j = i;
                while j > 0 && word.len() < 10 {
                    j -= 1;
                    match bytes.get(j) {
                        Some(c) if c.is_ascii_alphabetic() => {
                            word.insert(0, char::from(c.to_ascii_lowercase()));
                        }
                        Some(b'\t' | b'\n' | b'\r' | 0) => {}
                        _ => break,
                    }
                }
                if word.ends_with("javascript") {
                    note("javascript: URL");
                } else if word.ends_with("vbscript") {
                    note("vbscript: URL");
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }

    for what in seen {
        ctx.report.add(ThreatKind::HtmlActiveContent, loc, what);
    }
}

fn scan_plain_part(ctx: &mut Ctx<'_>, text: &str, loc: &str) {
    if has_bidi(text) {
        ctx.report.add(
            ThreatKind::BidiOverride,
            loc,
            "plain-text body contains bidirectional override characters",
        );
    }
    let mut urls = 0usize;
    let mut script_seen = false;
    let mut formula_seen = false;

    for line in text.lines().take(100_000) {
        let trimmed = line.trim();
        if !formula_seen
            && matches!(trimmed.chars().next(), Some('=' | '+' | '-' | '@'))
            && formulas::may_contain_risk(trimmed)
        {
            formula_seen = true;
            formulas::report(ctx, trimmed.trim_start_matches('='), loc);
        }
        if !script_seen {
            let lower = trimmed.to_ascii_lowercase();
            if lower.contains("<script")
                || lower.contains("powershell ")
                || lower.contains("wscript.shell")
                || lower.contains("cmd.exe /c")
            {
                script_seen = true;
                ctx.report.add(
                    ThreatKind::HtmlActiveContent,
                    loc,
                    "plain-text body contains script or command-execution marker",
                );
            }
        }
        if urls < MAX_URLS_PER_PART {
            for token in line.split_whitespace() {
                let clean = token.trim_matches(|c: char| {
                    matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';')
                });
                let lower = clean.to_ascii_lowercase();
                if lower.starts_with("http://")
                    || lower.starts_with("https://")
                    || lower.starts_with("ftp://")
                    || lower.starts_with("file://")
                    || lower.starts_with("javascript:")
                    || lower.starts_with("vbscript:")
                    || lower.starts_with("ms-msdt:")
                    || lower.starts_with("search-ms:")
                    || clean.starts_with("\\\\")
                {
                    urls = urls.saturating_add(1);
                    ooxml::record_external(ctx, clean, RefKind::Hyperlink, false, loc);
                    if urls >= MAX_URLS_PER_PART {
                        break;
                    }
                }
            }
        }
    }
}

fn starts_with_ci(hay: &[u8], needle_lower: &[u8]) -> bool {
    hay.get(..needle_lower.len()).is_some_and(|prefix| {
        prefix.iter().zip(needle_lower).all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

fn name_ends(next: Option<&u8>) -> bool {
    next.is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'-' && *b != b'_')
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

fn slice_header_block(bytes: &[u8]) -> (&[u8], bool) {
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'\r'
            && bytes.get(i + 1) == Some(&b'\n')
            && bytes.get(i + 2) == Some(&b'\r')
            && bytes.get(i + 3) == Some(&b'\n')
        {
            return (bytes.get(..i).unwrap_or(bytes), true);
        }
        if b == b'\n' && bytes.get(i + 1) == Some(&b'\n') {
            return (bytes.get(..i).unwrap_or(bytes), true);
        }
        i = i.saturating_add(1);
    }
    (bytes, false)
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
    let mut truncated = raw.len() > MAX_PARSE_HEADER_BYTES;
    let bounded = raw.get(..raw.len().min(MAX_PARSE_HEADER_BYTES)).unwrap_or(raw);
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

fn header_values<'a>(
    headers: &'a [(String, String)],
    name: &'a str,
) -> impl Iterator<Item = &'a str> {
    headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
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
        let val = unquote_param(v.trim());
        params.push((key, val));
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

/// Decodes RFC 2047 encoded words (`=?charset?B?...?=` and `=?charset?Q?...?=`).
fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut decoded_count = 0usize;
    let mut prev_was_encoded = false;

    while let Some(start) = rest.find("=?") {
        if decoded_count >= MAX_ENCODED_WORDS {
            break;
        }
        let prefix = rest.get(..start).unwrap_or("");
        if !(prev_was_encoded && prefix.chars().all(|c| c == ' ' || c == '\t')) {
            out.push_str(prefix);
        }
        let after_start = rest.get(start + 2..).unwrap_or("");
        if let Some((decoded, consumed)) = parse_one_encoded_word(after_start) {
            out.push_str(&decoded);
            rest = after_start.get(consumed..).unwrap_or("");
            decoded_count = decoded_count.saturating_add(1);
            prev_was_encoded = true;
        } else {
            out.push_str("=?");
            rest = after_start;
            prev_was_encoded = false;
        }
    }
    out.push_str(rest);
    out
}

fn parse_one_encoded_word(after_prefix: &str) -> Option<(String, usize)> {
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
                    truncated = true;
                    return (out, truncated);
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

/// Splits a MIME multipart body by `--{boundary}` lines.
///
/// Returns `(parts, found_closing_boundary)`.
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
    use crate::ScanPolicy;
    use crate::format::FileFormat;
    use crate::report::{ReportBuilder, Verdict};
    use arca_container::InflateBudget;

    fn run_scan(data: &[u8]) -> crate::XRayReport {
        let policy = ScanPolicy::default();
        let mut ctx = Ctx {
            policy: &policy,
            budget: InflateBudget::new(policy.inflate_budget, policy.aggregate_ratio, 16 << 20)
                .with_original_input(u64::try_from(data.len()).unwrap_or(u64::MAX)),
            report: ReportBuilder::new(policy.max_findings),
            depth: 0,
            top_format: FileFormat::Unknown,
            attr_collisions: true,
        };
        let _ = scan(&mut ctx, data, "mail.eml");
        let (findings, rb) = ctx.report.into_parts();
        crate::XRayReport {
            format: FileFormat::Html,
            verdict: Verdict::Clean,
            rejection: String::new(),
            sha256: String::new(),
            findings,
            macros: rb.macros,
            external_refs: rb.external_refs,
            metadata: rb.metadata,
            embedded: rb.embedded,
            stats: rb.stats,
        }
    }

    #[test]
    fn detection_accepts_rfc5322_crlf_and_lf() {
        let crlf = b"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: Hi\r\n\r\nBody";
        let lf = b"Received: from mx.example.com\nDate: Mon, 1 Jan 2026 00:00:00 +0000\n\nBody";
        let mime = b"MIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nHello";
        assert!(looks_like_eml(crlf));
        assert!(looks_like_eml(lf));
        assert!(looks_like_eml(mime));
    }

    #[test]
    fn detection_rejects_html_plain_text_and_config() {
        assert!(!looks_like_eml(b"<!DOCTYPE html><html><body>hi</body></html>"));
        assert!(!looks_like_eml(b"Hello world\nThis is a plain text note.\n"));
        assert!(!looks_like_eml(b"host: localhost\nport: 8080\nfrom: db\n"));
        assert!(!looks_like_eml(b"To: alice@example.com\nSubject: memo\n\nbody"));
        assert!(!looks_like_eml(b""));
    }

    #[test]
    fn decodes_rfc2047_and_records_metadata_and_anomalies() {
        let msg = concat!(
            "From: Alice <alice@bank.example>\r\n",
            "Reply-To: Support <phish@evil.example>\r\n",
            "To: bob@corp.example\r\n",
            "Subject: =?UTF-8?B?0J/RgNC40LLQtdGC?= =?UTF-8?Q?_test=20?=\u{202E}alert\r\n",
            "Date: Tue, 2 Jan 2026 12:00:00 +0000\r\n",
            "Received: from relay.example ([203.0.113.10]) by mx.corp.example\r\n",
            "Authentication-Results: mx.corp.example; spf=pass; dkim=fail\r\n",
            "X-Mailer: TestMail 1.0\r\n",
            "\r\n",
            "Visit https://example.org/info"
        );
        let r = run_scan(msg.as_bytes());
        assert_eq!(r.meta(MetaKey::Author), Some("Alice <alice@bank.example>"));
        assert!(r.meta(MetaKey::Title).is_some_and(|t| t.contains("Привет") && t.contains("test")));
        assert_eq!(r.meta(MetaKey::Created), Some("Tue, 2 Jan 2026 12:00:00 +0000"));
        assert!(
            r.metadata
                .iter()
                .any(|m| m.name == "Authentication-Results" && m.value.contains("spf=pass"))
        );
        assert!(r.has(ThreatKind::BidiOverride));
        assert!(r.has(ThreatKind::PersonalIdentifier));
        assert!(r.findings.iter().any(|f| f.detail.contains("Reply-To domain")));
        assert!(r.external_refs.iter().any(|e| e.target == "https://example.org/info"));
    }

    #[test]
    fn scans_html_active_content_and_trackers() {
        let msg = concat!(
            "From: a@example.com\r\n",
            "To: b@example.com\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<html><body><script>alert(1)</script>",
            "<img src=\"https://track.example/pixel.gif\" onerror=\"x()\">",
            "<form action=\"https://phish.example/submit\"></form>",
            "<a href=\"javascript:void(0)\">click</a></body></html>"
        );
        let r = run_scan(msg.as_bytes());
        assert!(r.has(ThreatKind::HtmlActiveContent));
        assert!(r.external_refs.iter().any(|e| e.target.contains("pixel.gif") && e.auto_load));
        assert!(r.external_refs.iter().any(|e| e.target.contains("phish.example/submit")));
        assert!(r.has(ThreatKind::DangerousProtocolUri));
    }

    #[test]
    fn scans_multipart_executable_attachment_and_nested_eml() {
        let msg = concat!(
            "From: a@example.com\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"bnd\"\r\n",
            "\r\n",
            "--bnd\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "=D0=9F=D1=80=D0=B8=D0=B2=D0=B5=D1=82\r\n",
            "--bnd\r\n",
            "Content-Type: application/octet-stream; name=\"run.exe\"\r\n",
            "Content-Disposition: attachment; filename=\"run.exe\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "TVqQ\r\n",
            "--bnd\r\n",
            "Content-Type: message/rfc822\r\n",
            "\r\n",
            "From: inner@example.com\r\n",
            "Subject: Nested\r\n",
            "Content-Type: text/html\r\n",
            "\r\n",
            "<iframe src=\"https://evil.example/frame\"></iframe>\r\n",
            "--bnd--\r\n"
        );
        let r = run_scan(msg.as_bytes());
        assert!(r.has(ThreatKind::EmbeddedExecutable));
        assert!(r.has(ThreatKind::EmbeddedDocument));
        assert!(r.has(ThreatKind::HtmlActiveContent));
        assert!(
            r.embedded
                .iter()
                .any(|e| e.file_name == "run.exe" && e.kind == EmbeddedKind::Executable)
        );
        assert!(r.external_refs.iter().any(|e| e.target == "https://evil.example/frame"));
    }

    #[test]
    fn windows_1251_rfc2047_word_decodes_cleanly() {
        // "Привет" in windows-1251 base64: z/Do4uXy
        let decoded = decode_rfc2047("=?windows-1251?B?z/Do4uXy?=");
        assert_eq!(decoded, "Привет");
    }
}
