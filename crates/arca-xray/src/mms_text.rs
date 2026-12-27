// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! MMS companion text scanners: SMIL presentations, vCard contacts and iCalendar events.
//!
//! Recognises formats strictly from content, never from file names or extensions:
//! - SMIL is parsed through [`xmlwalk`] / [`arca_container::xml`] (rejecting `DOCTYPE` and
//!   undefined entities with [`ThreatKind::XmlEntityAttack`]).
//! - vCard (RFC 6350 / RFC 2426) and iCalendar (RFC 5545) unfold continuation lines within
//!   strict caps, inspect URI properties and parameters, scan text fields for markup and bidi
//!   overrides, flag Outlook abuse headers (`X-MS-OLK-*`) and decode bounded base64 payloads
//!   for nested inspection.
//!
//! Nothing found is ever executed or fetched.

use arca_container::text::display_safe;
use arca_container::xml::{self, StartTag};

use crate::format::Magic;
use crate::report::{EmbeddedKind, EmbeddedObject, RefKind, TargetClass, ThreatKind};
use crate::xmlwalk::{self, Ancestors, Visitor};
use crate::{Abort, Ctx, has_bidi, ooxml, url};

const MAX_PROLOG_STEPS: usize = 64;
const MAX_DETECT_BYTES: usize = 16 << 10;
const MAX_UNFOLDED_LINES: usize = 16_384;
const MAX_LINE_BYTES: usize = 6 << 20;
const MAX_TOTAL_UNFOLDED_BYTES: usize = 32 << 20;
const MAX_BASE64_DECODED: usize = 4 << 20;
const MAX_EXTERNAL_REFS: usize = 256;
const MAX_EMBEDDED_PAYLOADS: usize = 64;

const SMIL_ACTIVE_ELEMENTS: &[&str] =
    &["script", "foreignobject", "iframe", "object", "embed", "applet"];
const SMIL_ANIM_ELEMENTS: &[&str] =
    &["animate", "set", "animatetransform", "animatemotion", "animatecolor"];
const ACTIVE_DATA_MIMES: &[&str] = &[
    "text/html",
    "application/xhtml+xml",
    "image/svg+xml",
    "application/javascript",
    "text/javascript",
    "text/xml",
    "application/xml",
    "application/hta",
];
const SAFE_DATA_MIMES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/avif",
    "text/plain",
];

// ---- Content detection -----------------------------------------------------------------------

/// Returns `true` if `text` is an XML document whose root element local name is `smil`
/// (case-insensitive), after skipping an optional BOM, whitespace, processing instructions,
/// comments and a leading `DOCTYPE`.
#[must_use]
pub(crate) fn looks_like_smil(text: &str) -> bool {
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for _ in 0..MAX_PROLOG_STEPS {
        rest = rest.trim_start();
        let Some(after_lt) = rest.strip_prefix('<') else {
            return false;
        };
        if after_lt.starts_with('?') {
            let Some(end) = after_lt.find("?>") else {
                return false;
            };
            rest = after_lt.get(end + 2..).unwrap_or("");
            continue;
        }
        if let Some(comment) = after_lt.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                return false;
            };
            rest = comment.get(end + 3..).unwrap_or("");
            continue;
        }
        if after_lt.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("!doctype")) {
            let Some(next) = skip_doctype(after_lt) else {
                return false;
            };
            rest = next;
            continue;
        }
        if after_lt.starts_with('/') || after_lt.starts_with('!') {
            return false;
        }
        let name_end = after_lt
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(after_lt.len());
        let Some(qname) = after_lt.get(..name_end) else {
            return false;
        };
        if qname.is_empty()
            || !qname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return false;
        }
        return xml::local_of_name(qname).eq_ignore_ascii_case("smil");
    }
    false
}

/// Returns `true` if `bytes` begin with a `BEGIN:VCARD` content line.
#[must_use]
pub(crate) fn looks_like_vcard(bytes: &[u8]) -> bool {
    starts_with_begin_line(bytes, b"BEGIN:VCARD")
}

/// Returns `true` if `bytes` begin with a `BEGIN:VCALENDAR` content line.
#[must_use]
pub(crate) fn looks_like_icalendar(bytes: &[u8]) -> bool {
    starts_with_begin_line(bytes, b"BEGIN:VCALENDAR")
}

fn starts_with_begin_line(bytes: &[u8], marker: &[u8]) -> bool {
    let bytes = strip_utf8_bom(bytes);
    let head = bytes.get(..bytes.len().min(MAX_DETECT_BYTES)).unwrap_or(bytes);
    if head.is_empty() || head.contains(&0) {
        return false;
    }
    for raw in head.split(|&b| b == b'\n') {
        let trimmed = raw.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        return trimmed.eq_ignore_ascii_case(marker);
    }
    false
}

fn skip_doctype(after_lt: &str) -> Option<&str> {
    let bytes = after_lt.as_bytes();
    let mut i = 8usize;
    let mut in_subset = false;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => in_subset = true,
                b']' => in_subset = false,
                b'>' if !in_subset => return after_lt.get(i + 1..),
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    None
}

// ---- SMIL scanner ----------------------------------------------------------------------------

/// Scans an MMS SMIL presentation document.
pub(crate) fn scan_smil(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) -> Result<(), Abort> {
    if let Ok(decoded) = xml::decode_xml_bytes(data, &ctx.policy.xml)
        && has_bidi(&decoded)
    {
        ctx.report.add(
            ThreatKind::BidiOverride,
            loc,
            "SMIL document contains bidirectional override characters",
        );
    }
    let mut visitor = SmilVisitor {
        location: loc.to_owned(),
        refs_recorded: 0,
        payloads_scanned: 0,
        payloads: Vec::new(),
    };
    xmlwalk::walk(ctx, data, loc, &mut visitor)?;
    for (idx, (mime, bytes)) in visitor.payloads.into_iter().enumerate() {
        let payload_loc = Ctx::join(loc, &format!("data-{}", idx.saturating_add(1)));
        scan_decoded_payload(ctx, &bytes, &mime, &payload_loc)?;
    }
    Ok(())
}

struct SmilVisitor {
    location: String,
    refs_recorded: usize,
    payloads_scanned: usize,
    payloads: Vec<(String, Vec<u8>)>,
}

impl SmilVisitor {
    fn inspect_uri(&mut self, ctx: &mut Ctx<'_>, attr: &str, raw: &str, kind: RefKind, auto: bool) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let compact = compact_ascii_lower(trimmed);
        if compact.starts_with("cid:") || trimmed.starts_with('#') {
            return;
        }
        if compact.starts_with("data:") {
            if let Some(item) =
                decode_data_uri(ctx, trimmed, &self.location, &mut self.payloads_scanned)
            {
                self.payloads.push(item);
            }
            return;
        }
        if is_script_scheme(&compact) {
            ctx.report.add(
                ThreatKind::HtmlActiveContent,
                &self.location,
                format!("active script URI in SMIL {attr} attribute"),
            );
            return;
        }
        if self.refs_recorded >= MAX_EXTERNAL_REFS {
            return;
        }
        let class = url::classify(trimmed);
        if compact.starts_with("file:") {
            ctx.report.add(
                ThreatKind::DangerousProtocolUri,
                &self.location,
                display_safe(trimmed, 256),
            );
            ooxml::record_external(ctx, trimmed, kind, auto, &self.location);
            self.refs_recorded = self.refs_recorded.saturating_add(1);
            return;
        }
        if matches!(class, TargetClass::DangerousProtocol | TargetClass::Unc)
            || url::leaves_package(trimmed)
        {
            ooxml::record_external(ctx, trimmed, kind, auto, &self.location);
            self.refs_recorded = self.refs_recorded.saturating_add(1);
        }
    }
}

impl Visitor for SmilVisitor {
    fn start(&mut self, ctx: &mut Ctx<'_>, e: &StartTag<'_>, _empty: bool, _anc: &Ancestors) {
        let local = xml::local_name(e).to_ascii_lowercase();
        if SMIL_ACTIVE_ELEMENTS.contains(&local.as_str()) {
            ctx.report.add(
                ThreatKind::HtmlActiveContent,
                &self.location,
                format!("<{local}> element inside SMIL presentation"),
            );
        }
        let is_anim = SMIL_ANIM_ELEMENTS.contains(&local.as_str());
        let (kind, auto_load) = match local.as_str() {
            "a" | "area" => (RefKind::Hyperlink, false),
            "img" => (RefKind::Image, true),
            _ => (RefKind::Other, true),
        };
        for (k, v) in xml::attrs(e) {
            let (prefix, local_attr) = xml::split_qname(&k);
            let lk = local_attr.to_ascii_lowercase();
            if has_bidi(&v) {
                ctx.report.add(
                    ThreatKind::BidiOverride,
                    &self.location,
                    format!("SMIL attribute {lk} contains bidirectional override characters"),
                );
            }
            if is_on_event_attr(&lk) {
                ctx.report.add(
                    ThreatKind::HtmlActiveContent,
                    &self.location,
                    format!("event handler attribute {lk} in SMIL"),
                );
            }
            if is_anim && lk == "attributename" {
                let target = xml::local_of_name(v.trim()).to_ascii_lowercase();
                if matches!(target.as_str(), "href" | "src" | "action" | "formaction")
                    || is_on_event_attr(&target)
                {
                    ctx.report.add(
                        ThreatKind::HtmlActiveContent,
                        &self.location,
                        format!("SMIL <{local}> targets {target}"),
                    );
                }
            }
            let is_uri_attr =
                matches!(lk.as_str(), "src" | "href" | "action" | "formaction" | "longdesc")
                    || (prefix == Some("xml") && lk == "base");
            if is_uri_attr {
                self.inspect_uri(ctx, &lk, &v, kind, auto_load);
            } else if is_anim && matches!(lk.as_str(), "to" | "from" | "values") {
                for part in v.split(';') {
                    self.inspect_uri(ctx, &lk, part, RefKind::Other, true);
                }
            } else if contains_script_scheme(&compact_ascii_lower(&v)) {
                ctx.report.add(
                    ThreatKind::HtmlActiveContent,
                    &self.location,
                    format!("script URI in SMIL {lk} attribute"),
                );
            }
        }
    }

    fn text(&mut self, ctx: &mut Ctx<'_>, text: &str, _anc: &Ancestors) {
        if has_bidi(text) {
            ctx.report.add(
                ThreatKind::BidiOverride,
                &self.location,
                "SMIL text contains bidirectional override characters",
            );
        }
    }
}

#[path = "mms_dir.rs"]
mod dir;
use dir::decode_data_uri;
pub(crate) use dir::{scan_icalendar, scan_vcard};

// ---- Shared payload & URI helpers ------------------------------------------------------------

fn scan_decoded_payload(
    ctx: &mut Ctx<'_>,
    decoded: &[u8],
    media_hint: &str,
    loc: &str,
) -> Result<(), Abort> {
    if decoded.is_empty() {
        return Ok(());
    }
    let is_dex = decoded.starts_with(b"dex\n") || decoded.starts_with(b"dey\n");
    let magic = crate::format::sniff(decoded);
    let embedded_kind = if is_dex || matches!(magic, Magic::Executable(_)) {
        EmbeddedKind::Executable
    } else if matches!(magic, Magic::Zip | Magic::Ole2 | Magic::Pdf | Magic::Rtf | Magic::Jet(_)) {
        EmbeddedKind::Document
    } else {
        EmbeddedKind::Other
    };
    ctx.report.embedded.push(EmbeddedObject {
        location: loc.to_owned(),
        kind: embedded_kind,
        class_name: display_safe(media_hint, 128),
        clsid: String::new(),
        file_name: String::new(),
        size: u64::try_from(decoded.len()).unwrap_or(u64::MAX),
        sha256: arca_digest::sha256(decoded).to_string(),
    });
    if is_dex {
        ctx.report.add(
            ThreatKind::EmbeddedExecutable,
            loc,
            "Android DEX executable embedded in base64 payload",
        );
        return Ok(());
    }
    let _ = ctx.scan_nested(decoded, loc)?;
    Ok(())
}

fn decode_base64_bounded(
    ctx: &mut Ctx<'_>,
    raw: &[u8],
    max_cap: usize,
    loc: &str,
) -> Option<Vec<u8>> {
    let remaining = usize::try_from(ctx.budget.remaining()).unwrap_or(max_cap);
    let max_out = remaining.min(max_cap);
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0u32;
    let mut truncated = false;
    let mut invalid = false;
    for &b in raw {
        if b == b'=' {
            break;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => {
                invalid = true;
                continue;
            }
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            if out.len() >= max_out {
                truncated = true;
                break;
            }
            if let Ok(byte) = u8::try_from((acc >> bits) & 0xFF) {
                out.push(byte);
            }
        }
    }
    if invalid {
        ctx.report.add(
            ThreatKind::MalformedContainer,
            loc,
            "base64 payload contains invalid characters",
        );
    }
    if truncated {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            "base64 payload exceeded size budget and was truncated",
        );
    }
    let produced = u64::try_from(out.len()).unwrap_or(u64::MAX);
    let consumed = u64::try_from(raw.len()).unwrap_or(u64::MAX);
    if ctx.budget.charge(produced, consumed).is_err() {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            "shared decompression/decoding budget exceeded while reading base64 payload",
        );
        return None;
    }
    ctx.report.stats.bytes_inflated = ctx.report.stats.bytes_inflated.saturating_add(produced);
    Some(out)
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

fn compact_ascii_lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !c.is_ascii_control() && !c.is_ascii_whitespace() {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn is_script_scheme(compact_lower: &str) -> bool {
    compact_lower.starts_with("javascript:")
        || compact_lower.starts_with("vbscript:")
        || compact_lower.starts_with("livescript:")
        || compact_lower.starts_with("mocha:")
}

fn contains_script_scheme(compact_lower: &str) -> bool {
    compact_lower.contains("javascript:") || compact_lower.contains("vbscript:")
}

fn is_on_event_attr(local_lower: &str) -> bool {
    local_lower.len() > 2
        && local_lower.starts_with("on")
        && local_lower.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic)
}

#[cfg(test)]
#[path = "mms_text_tests.rs"]
mod tests;
