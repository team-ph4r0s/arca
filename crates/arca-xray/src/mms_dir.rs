// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! vCard (RFC 6350 / RFC 2426) and iCalendar (RFC 5545) companion scanners for MMS.

use super::{
    ACTIVE_DATA_MIMES, MAX_BASE64_DECODED, MAX_EMBEDDED_PAYLOADS, MAX_EXTERNAL_REFS,
    MAX_LINE_BYTES, MAX_TOTAL_UNFOLDED_BYTES, MAX_UNFOLDED_LINES, SAFE_DATA_MIMES,
    compact_ascii_lower, contains_script_scheme, decode_base64_bounded, is_script_scheme,
    scan_decoded_payload, strip_utf8_bom,
};
use crate::report::{RefKind, TargetClass, ThreatKind};
use crate::{Abort, Ctx, has_bidi, ooxml, textfmt, url};
use arca_container::text::display_safe;

struct DirUriTarget<'a> {
    raw: &'a str,
    kind: RefKind,
    auto_load: bool,
    allow_other_scheme: bool,
    loc: &'a str,
}

// ---- vCard / iCalendar scanners --------------------------------------------------------------

/// Scans a vCard (RFC 6350 / RFC 2426) contact file.
pub(crate) fn scan_vcard(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) -> Result<(), Abort> {
    scan_directory_object(ctx, data, loc, "vCard")
}

/// Scans an iCalendar (RFC 5545) event/calendar file.
pub(crate) fn scan_icalendar(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) -> Result<(), Abort> {
    scan_directory_object(ctx, data, loc, "iCalendar")
}

struct ContentLine {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

fn scan_directory_object(
    ctx: &mut Ctx<'_>,
    data: &[u8],
    loc: &str,
    label: &str,
) -> Result<(), Abort> {
    let raw = strip_utf8_bom(data);
    let text = String::from_utf8_lossy(raw);
    if has_bidi(&text) {
        ctx.report.add(
            ThreatKind::BidiOverride,
            loc,
            format!("{label} contains bidirectional override characters"),
        );
    }
    let (lines, truncated) = unfold_lines(&text);
    if truncated {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            format!("{label} line/size limit reached; remaining lines not inspected"),
        );
    }
    let mut refs_recorded = 0usize;
    let mut payloads_scanned = 0usize;
    for (idx, logical) in lines.iter().enumerate() {
        let Some(prop) = parse_content_line(logical) else {
            continue;
        };
        let line_loc = format!("{loc}#{}", idx.saturating_add(1));
        if prop.name.starts_with("X-MS-OLK-") {
            ctx.report.add(
                ThreatKind::HtmlActiveContent,
                &line_loc,
                format!("Outlook extension property {} in {label}", display_safe(&prop.name, 64)),
            );
        }
        for (pk, pv) in &prop.params {
            if matches!(pk.as_str(), "ALTREP" | "DIR" | "LINK") {
                inspect_dir_uri(
                    ctx,
                    &DirUriTarget {
                        raw: pv,
                        kind: RefKind::Other,
                        auto_load: true,
                        allow_other_scheme: false,
                        loc: &line_loc,
                    },
                    &mut refs_recorded,
                    &mut payloads_scanned,
                )?;
            } else if contains_script_scheme(&compact_ascii_lower(pv)) {
                ctx.report.add(
                    ThreatKind::DangerousProtocolUri,
                    &line_loc,
                    format!("script URI in {label} {pk} parameter"),
                );
            }
        }
        let encoding = param_val(&prop.params, "ENCODING").unwrap_or("").to_ascii_uppercase();
        let is_b64 = matches!(encoding.as_str(), "B" | "BASE64")
            || has_bare_flag(&prop.params, "BASE64")
            || has_bare_flag(&prop.params, "B");
        let is_qp =
            encoding == "QUOTED-PRINTABLE" || has_bare_flag(&prop.params, "QUOTED-PRINTABLE");
        let is_payload_prop =
            matches!(prop.name.as_str(), "PHOTO" | "LOGO" | "SOUND" | "KEY" | "ATTACH" | "IMAGE");
        if is_payload_prop && is_b64 {
            if payloads_scanned >= MAX_EMBEDDED_PAYLOADS {
                ctx.report.add(
                    ThreatKind::ScanLimitReached,
                    &line_loc,
                    format!(
                        "{label} base64 payload limit reached; remaining payloads not inspected"
                    ),
                );
                continue;
            }
            payloads_scanned = payloads_scanned.saturating_add(1);
            if let Some(decoded) =
                decode_base64_bounded(ctx, prop.value.as_bytes(), MAX_BASE64_DECODED, &line_loc)
            {
                let media_hint = media_type_hint(&prop.params);
                scan_decoded_payload(ctx, &decoded, &media_hint, &line_loc)?;
            }
            continue;
        }
        let decoded_value = if is_qp {
            let bytes = decode_qp_bytes(prop.value.as_bytes());
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            prop.value.clone()
        };
        if is_qp && has_bidi(&decoded_value) {
            ctx.report.add(
                ThreatKind::BidiOverride,
                &line_loc,
                format!("{label} {} field contains bidirectional override characters", prop.name),
            );
        }
        if matches!(prop.name.as_str(), "NOTE" | "DESCRIPTION" | "X-ALT-DESC") {
            let unescaped = unescape_text_value(&decoded_value);
            textfmt::scan_markup(ctx, &unescaped, &line_loc);
        }
        let uri_target = match prop.name.as_str() {
            "PHOTO" | "LOGO" | "IMAGE" => Some((RefKind::Image, true, true)),
            "SOUND" | "KEY" | "ATTACH" => Some((RefKind::Other, true, true)),
            "URL" => Some((RefKind::Hyperlink, false, false)),
            n if n.starts_with("X-") => Some((RefKind::Other, true, false)),
            _ => None,
        };
        if let Some((kind, auto_load, allow_other_scheme)) = uri_target {
            let trimmed = decoded_value.trim();
            if trimmed.is_empty() {
                continue;
            }
            if compact_ascii_lower(trimmed).starts_with("data:") {
                if let Some((mime, decoded)) =
                    decode_data_uri(ctx, trimmed, &line_loc, &mut payloads_scanned)
                {
                    scan_decoded_payload(ctx, &decoded, &mime, &line_loc)?;
                }
            } else {
                inspect_dir_uri(
                    ctx,
                    &DirUriTarget {
                        raw: trimmed,
                        kind,
                        auto_load,
                        allow_other_scheme,
                        loc: &line_loc,
                    },
                    &mut refs_recorded,
                    &mut payloads_scanned,
                )?;
            }
        }
    }
    Ok(())
}

fn inspect_dir_uri(
    ctx: &mut Ctx<'_>,
    target: &DirUriTarget<'_>,
    refs_recorded: &mut usize,
    payloads_scanned: &mut usize,
) -> Result<(), Abort> {
    let (kind, auto_load, allow_other_scheme, loc) =
        (target.kind, target.auto_load, target.allow_other_scheme, target.loc);
    let trimmed = target.raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let compact = compact_ascii_lower(trimmed);
    if compact.starts_with("cid:")
        || compact.starts_with("mailto:")
        || compact.starts_with("tel:")
        || compact.starts_with("sms:")
        || compact.starts_with("geo:")
    {
        return Ok(());
    }
    if compact.starts_with("data:") {
        if let Some((mime, decoded)) = decode_data_uri(ctx, trimmed, loc, payloads_scanned) {
            scan_decoded_payload(ctx, &decoded, &mime, loc)?;
        }
        return Ok(());
    }
    if is_script_scheme(&compact) || compact.starts_with("file:") {
        ctx.report.add(ThreatKind::DangerousProtocolUri, loc, display_safe(trimmed, 256));
        if *refs_recorded < MAX_EXTERNAL_REFS && compact.starts_with("file:") {
            ooxml::record_external(ctx, trimmed, kind, auto_load, loc);
            *refs_recorded = refs_recorded.saturating_add(1);
        }
        return Ok(());
    }
    if *refs_recorded >= MAX_EXTERNAL_REFS {
        return Ok(());
    }
    let class = url::classify(trimmed);
    let report = if allow_other_scheme {
        url::is_network(class)
    } else {
        matches!(class, TargetClass::Web | TargetClass::DangerousProtocol | TargetClass::Unc)
    };
    if report {
        ooxml::record_external(ctx, trimmed, kind, auto_load, loc);
        *refs_recorded = refs_recorded.saturating_add(1);
    }
    Ok(())
}

pub(super) fn decode_data_uri(
    ctx: &mut Ctx<'_>,
    value: &str,
    loc: &str,
    payloads_scanned: &mut usize,
) -> Option<(String, Vec<u8>)> {
    let Some((header, body)) = value.split_once(',') else {
        ctx.report.add(ThreatKind::HtmlActiveContent, loc, "malformed data: URI");
        return None;
    };
    let meta = compact_ascii_lower(header);
    let after = meta.strip_prefix("data:").unwrap_or(&meta);
    let mut parts = after.split(';');
    let mime = parts.next().unwrap_or("");
    let is_b64 = parts.any(|p| p == "base64");
    if ACTIVE_DATA_MIMES.contains(&mime) {
        ctx.report.add(ThreatKind::HtmlActiveContent, loc, format!("active data: URI ({mime})"));
        return None;
    }
    if is_b64 {
        if *payloads_scanned >= MAX_EMBEDDED_PAYLOADS {
            if *payloads_scanned == MAX_EMBEDDED_PAYLOADS {
                *payloads_scanned = payloads_scanned.saturating_add(1);
                ctx.report.add(
                    ThreatKind::ScanLimitReached,
                    loc,
                    "data: URI payload limit reached; remaining payloads not inspected",
                );
            }
            return None;
        }
        *payloads_scanned = payloads_scanned.saturating_add(1);
        return decode_base64_bounded(ctx, body.as_bytes(), MAX_BASE64_DECODED, loc)
            .map(|decoded| (mime.to_owned(), decoded));
    }
    if !mime.is_empty() && !SAFE_DATA_MIMES.contains(&mime) {
        ctx.report.add(
            ThreatKind::HtmlActiveContent,
            loc,
            format!("disallowed data: URI ({mime})"),
        );
    }
    None
}

fn unfold_lines(text: &str) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut total_bytes = 0usize;
    let mut truncated = false;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(cont) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t'))
            && let Some(prev) = out.last_mut()
        {
            if prev.len().saturating_add(cont.len()) > MAX_LINE_BYTES
                || total_bytes.saturating_add(cont.len()) > MAX_TOTAL_UNFOLDED_BYTES
            {
                truncated = true;
                break;
            }
            prev.push_str(cont);
            total_bytes = total_bytes.saturating_add(cont.len());
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if out.len() >= MAX_UNFOLDED_LINES
            || line.len() > MAX_LINE_BYTES
            || total_bytes.saturating_add(line.len()) > MAX_TOTAL_UNFOLDED_BYTES
        {
            truncated = true;
            break;
        }
        total_bytes = total_bytes.saturating_add(line.len());
        out.push(line.to_owned());
    }
    (out, truncated)
}

fn parse_content_line(line: &str) -> Option<ContentLine> {
    let mut in_quotes = false;
    let mut colon = None;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let idx = colon?;
    let head = line.get(..idx)?;
    let value = line.get(idx + 1..)?.to_owned();
    let mut segs = split_unquoted_semicolons(head).into_iter();
    let raw_name = segs.next()?.trim();
    let name = raw_name.rsplit_once('.').map_or(raw_name, |(_, n)| n).to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let mut params = Vec::new();
    for seg in segs {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        if let Some((k, v)) = s.split_once('=') {
            let key = k.trim().to_ascii_uppercase();
            let val = v.trim().trim_matches('"').to_owned();
            params.push((key, val));
        } else {
            params.push((s.to_ascii_uppercase(), String::new()));
        }
    }
    Some(ContentLine { name, params, value })
}

fn split_unquoted_semicolons(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    for (i, ch) in s.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                if let Some(part) = s.get(start..i) {
                    out.push(part);
                }
                start = i.saturating_add(1);
            }
            _ => {}
        }
    }
    if let Some(last) = s.get(start..) {
        out.push(last);
    }
    out
}

fn param_val<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

fn has_bare_flag(params: &[(String, String)], flag: &str) -> bool {
    params.iter().any(|(k, v)| v.is_empty() && k.eq_ignore_ascii_case(flag))
}

fn media_type_hint(params: &[(String, String)]) -> String {
    for key in ["FMTTYPE", "MEDIATYPE", "TYPE"] {
        if let Some(v) = param_val(params, key)
            && !v.is_empty()
        {
            return v.to_ascii_lowercase();
        }
    }
    String::new()
}

fn unescape_text_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn decode_qp_bytes(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while let Some(&b) = input.get(i) {
        if b == b'='
            && let (Some(&hi), Some(&lo)) = (input.get(i + 1), input.get(i + 2))
            && let (Some(h), Some(l)) = (hex_nibble(hi), hex_nibble(lo))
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

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
