//! Safe structural inspector for binary media containers and MMS PDUs.

use arca_container::bytes::u32_le;

fn u32_be(data: &[u8], off: usize) -> Option<u32> {
    let slice = data.get(off..off.checked_add(4)?)?;
    <[u8; 4]>::try_from(slice).ok().map(u32::from_be_bytes)
}

fn u64_be(data: &[u8], off: usize) -> Option<u64> {
    let slice = data.get(off..off.checked_add(8)?)?;
    <[u8; 8]>::try_from(slice).ok().map(u64::from_be_bytes)
}

use crate::report::ThreatKind;
use crate::{Abort, Ctx, memfind_ci};

const MAX_BOXES: usize = 8_192;
const MAX_DEPTH: usize = 16;
const MAX_META_SCAN: usize = 64 << 10;
const MAX_AMR_FRAMES: usize = 200_000;

const ISOBMFF_BRANDS: &[[u8; 4]] = &[
    *b"heic", *b"heix", *b"hevc", *b"mif1", *b"msf1", *b"avif", *b"avis", *b"mp41", *b"mp42",
    *b"isom", *b"3gp4", *b"3gp5", *b"3gp6", *b"3g2a", *b"M4A ", *b"M4V ", *b"qt  ",
];
const AMR_NB: &[&[u8]] = &[b"#!AMR\n", b"#!AMR\r\n", b"#!AMR_MC1.0\n", b"#!AMR_MC1.0\r\n"];
const AMR_WB: &[&[u8]] =
    &[b"#!AMR-WB\n", b"#!AMR-WB\r\n", b"#!AMR-WB_MC1.0\n", b"#!AMR-WB_MC1.0\r\n"];
const XMP_UUID: [u8; 16] = [
    0xBE, 0x7A, 0xCF, 0xCB, 0x97, 0xA9, 0x42, 0xE8, 0x9C, 0x71, 0x99, 0x94, 0x91, 0xE3, 0xAF, 0xAC,
];
const MARKERS: &[(&[u8], ThreatKind, &str)] = &[
    (b"<script", ThreatKind::EmbeddedScript, "script tag in media metadata"),
    (b"javascript:", ThreatKind::EmbeddedScript, "javascript: URI in media metadata"),
    (b"http://", ThreatKind::ExternalResource, "HTTP URL in media metadata"),
    (b"https://", ThreatKind::ExternalResource, "HTTPS URL in media metadata"),
    (b"smb://", ThreatKind::ExternalResource, "SMB URL in media metadata"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaKind {
    Isobmff,
    Amr,
    Wav,
    Ogg,
    Mp3,
    Matroska,
    WapMms,
}

fn bad(ctx: &mut Ctx<'_>, loc: &str, msg: &str) {
    ctx.report.add(ThreatKind::MalformedContainer, loc, msg);
}

fn amr_info(data: &[u8]) -> Option<(usize, bool, bool)> {
    for (list, wb) in [(AMR_NB, false), (AMR_WB, true)] {
        if let Some(h) = list.iter().find(|h| data.starts_with(h)) {
            return Some((h.len(), wb, h.windows(3).any(|w| w == b"_MC")));
        }
    }
    None
}

/// `true` if `data` begins with an AMR/AMR-WB (single- or multi-channel) file header.
#[must_use]
pub(crate) fn is_amr_header(data: &[u8]) -> bool {
    amr_info(data).is_some()
}

fn detect(data: &[u8]) -> Option<MediaKind> {
    if data.get(4..8) == Some(b"ftyp")
        && data.get(8..12).is_some_and(|b| ISOBMFF_BRANDS.iter().any(|k| k.as_slice() == b))
    {
        return Some(MediaKind::Isobmff);
    }
    if is_amr_header(data) {
        return Some(MediaKind::Amr);
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        return Some(MediaKind::Wav);
    }
    if data.starts_with(b"OggS") {
        return Some(MediaKind::Ogg);
    }
    if data.starts_with(b"ID3") {
        return Some(MediaKind::Mp3);
    }
    if data.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some(MediaKind::Matroska);
    }
    if data.first() == Some(&0x8C) && matches!(data.get(1), Some(0x80..=0x84)) {
        return Some(MediaKind::WapMms);
    }
    None
}

/// `true` if `data` matches a supported binary media container or WAP MMS PDU header.
#[must_use]
pub(crate) fn sniff_media(data: &[u8]) -> bool {
    detect(data).is_some()
}

/// Inspects a binary media container or WAP MMS PDU without decoding media streams.
pub(crate) fn scan(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) -> Result<(), Abort> {
    match detect(data) {
        Some(MediaKind::Isobmff) => scan_isobmff(ctx, data, loc),
        Some(MediaKind::Amr) => scan_amr(ctx, data, loc),
        Some(MediaKind::Wav) => scan_wav(ctx, data, loc),
        Some(MediaKind::Ogg) => scan_ogg(ctx, data, loc),
        Some(MediaKind::Mp3) => scan_mp3(ctx, data, loc),
        Some(MediaKind::Matroska) => scan_ebml(ctx, data, loc),
        Some(MediaKind::WapMms) => scan_markers(ctx, data, loc),
        None => {}
    }
    Ok(())
}

fn scan_markers(ctx: &mut Ctx<'_>, raw: &[u8], loc: &str) {
    let slice = raw.get(..raw.len().min(MAX_META_SCAN)).unwrap_or(raw);
    for &(needle, kind, desc) in MARKERS {
        if memfind_ci(slice, needle).is_some() {
            ctx.report.add(kind, loc, desc);
        }
    }
}

fn report_tail(ctx: &mut Ctx<'_>, data: &[u8], pos: usize, loc: &str, after: &str) {
    let n = data.len().saturating_sub(pos);
    if n == 0 {
        return;
    }
    let tail = data.get(pos..).unwrap_or(&[]);
    let what = if tail.starts_with(b"PK\x03\x04") || tail.starts_with(b"PK\x05\x06") {
        Some("a ZIP archive")
    } else if tail.starts_with(b"%PDF-") {
        Some("a PDF document")
    } else if tail.starts_with(b"MZ") {
        Some("a Windows executable")
    } else if tail.starts_with(b"\x7FELF") {
        Some("an ELF executable")
    } else if tail.starts_with(b"dex\n") || tail.starts_with(b"dey\n") {
        Some("an Android Dalvik executable")
    } else if tail.starts_with(b"#!") && !is_amr_header(tail) {
        Some("a script")
    } else {
        None
    };
    if let Some(kind) = what {
        ctx.report.add(
            ThreatKind::PolyglotFile,
            loc,
            format!("{n} bytes after {after} are {kind}"),
        );
    } else {
        crate::report_trailing(ctx, data, n, loc, after);
    }
}

fn is_fourcc(bytes: &[u8]) -> bool {
    bytes.len() == 4 && bytes.iter().all(|b| (0x20..=0x7E).contains(b) || *b == 0xA9)
}

fn scan_isobmff(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) {
    if data.len() < 16 {
        return bad(ctx, loc, "truncated ISOBMFF ftyp header");
    }
    let mut boxes = 0usize;
    let end = walk_boxes(ctx, data, 0, data.len(), 0, loc, &mut boxes);
    if end < data.len() {
        report_tail(ctx, data, end, loc, "the ISOBMFF container");
    }
}

fn walk_boxes(
    ctx: &mut Ctx<'_>,
    data: &[u8],
    mut pos: usize,
    limit: usize,
    depth: usize,
    loc: &str,
    boxes: &mut usize,
) -> usize {
    while pos < limit {
        if !check_step(ctx, boxes, depth, loc, "ISOBMFF box") {
            return limit;
        }
        let rem = limit.saturating_sub(pos);
        if rem < 8 {
            return pos;
        }
        let (Some(size32), Some(kind_s)) = (u32_be(data, pos), data.get(pos + 4..pos + 8)) else {
            break;
        };
        if depth == 0 && !is_fourcc(kind_s) {
            return pos;
        }
        let (box_len, mut hdr_len) = match size32 {
            0 => (rem, 8usize),
            1 => {
                let Some(len) = u64_be(data, pos.saturating_add(8))
                    .and_then(|v| usize::try_from(v).ok())
                    .filter(|&v| v >= 16)
                else {
                    bad(ctx, loc, "invalid or truncated 64-bit ISOBMFF box size");
                    return limit;
                };
                (len, 16usize)
            }
            n if n < 8 => {
                bad(ctx, loc, "invalid ISOBMFF box size");
                return limit;
            }
            n => (n as usize, 8usize),
        };
        let Some(box_end) = pos.checked_add(box_len).filter(|&e| e <= limit) else {
            bad(ctx, loc, "truncated or overflowing ISOBMFF box");
            return limit;
        };
        let xmp_uuid = if kind_s == b"uuid" {
            if box_len < hdr_len.saturating_add(16) {
                bad(ctx, loc, "truncated ISOBMFF uuid box");
                return limit;
            }
            let hit = data.get(pos + hdr_len..pos + hdr_len + 16) == Some(XMP_UUID.as_slice());
            hdr_len += 16;
            hit
        } else {
            false
        };
        let payload_start = pos.saturating_add(hdr_len);
        let payload = data.get(payload_start..box_end).unwrap_or(&[]);
        match kind_s {
            b"\xA9xyz" | b"loci" => {
                ctx.report.add(
                    ThreatKind::ImageGpsLocation,
                    loc,
                    "GPS metadata in media container",
                );
                scan_markers(ctx, payload, loc);
            }
            b"XMP_" | b"Exif" => {
                ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "XMP/Exif metadata in media");
                scan_markers(ctx, payload, loc);
            }
            b"uuid" if xmp_uuid => {
                ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "XMP UUID metadata in media");
                scan_markers(ctx, payload, loc);
            }
            b"meta" | b"udta" => {
                ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "meta/udta box in media");
                scan_markers(ctx, payload, loc);
                // ISO FullBox `meta` carries a 4-byte version/flags header; QuickTime omits it.
                let skip = if kind_s == b"meta"
                    && payload.get(8..12).is_some_and(is_fourcc)
                    && !payload.get(4..8).is_some_and(is_fourcc)
                {
                    4
                } else {
                    0
                };
                walk_boxes(ctx, data, payload_start + skip, box_end, depth + 1, loc, boxes);
            }
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"ilst" | b"edts" | b"dinf"
            | b"mvex" | b"moof" | b"traf" => {
                walk_boxes(ctx, data, payload_start, box_end, depth + 1, loc, boxes);
            }
            _ => {}
        }
        pos = box_end;
    }
    pos
}

fn scan_amr(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) {
    const NB_SZ: [usize; 16] = [12, 13, 15, 17, 19, 20, 26, 31, 5, 0, 0, 0, 0, 0, 0, 0];
    const WB_SZ: [usize; 16] = [17, 23, 32, 36, 40, 46, 50, 58, 60, 5, 0, 0, 0, 0, 0, 0];
    let Some((hdr_len, wb, multi)) = amr_info(data) else { return };
    let mut pos = hdr_len;
    if multi {
        match pos.checked_add(4).filter(|&n| n <= data.len()) {
            Some(n) => pos = n,
            None => return bad(ctx, loc, "truncated AMR channel header"),
        }
    }
    let sizes = if wb { &WB_SZ } else { &NB_SZ };
    let mut frames = 0usize;
    while let Some(&b) = data.get(pos) {
        frames = frames.saturating_add(1);
        if frames > MAX_AMR_FRAMES {
            ctx.report.add(ThreatKind::ScanLimitReached, loc, "AMR frame count limit reached");
            return;
        }
        let ft = ((b >> 3) & 0x0F) as usize;
        let reserved = if wb { (10..=13).contains(&ft) } else { (9..=14).contains(&ft) };
        if reserved {
            return report_tail(ctx, data, pos, loc, "the AMR audio stream");
        }
        let flen = 1usize.saturating_add(sizes.get(ft).copied().unwrap_or(0));
        match pos.checked_add(flen).filter(|&n| n <= data.len()) {
            Some(n) => pos = n,
            None => return bad(ctx, loc, "truncated AMR frame"),
        }
    }
}

fn scan_wav(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) {
    let Some(riff_size) = u32_le(data, 4) else {
        return bad(ctx, loc, "truncated RIFF/WAVE header");
    };
    let declared = (riff_size as usize).saturating_add(8);
    if riff_size < 4 || declared > data.len() {
        return bad(ctx, loc, "invalid or truncated WAVE length");
    }
    let mut chunks = 0usize;
    walk_riff(ctx, data, 12, declared, 0, loc, &mut chunks);
    if declared < data.len() {
        report_tail(ctx, data, declared, loc, "the WAVE container");
    }
}

fn walk_riff(
    ctx: &mut Ctx<'_>,
    data: &[u8],
    mut pos: usize,
    limit: usize,
    depth: usize,
    loc: &str,
    chunks: &mut usize,
) {
    while pos < limit {
        if !check_step(ctx, chunks, depth, loc, "WAVE chunk") {
            return;
        }
        let (Some(fourcc), Some(size)) = (data.get(pos..pos + 4), u32_le(data, pos + 4)) else {
            return bad(ctx, loc, "truncated WAVE chunk header");
        };
        let body_start = pos.saturating_add(8);
        let Some(body_end) = body_start.checked_add(size as usize).filter(|&e| e <= limit) else {
            return bad(ctx, loc, "truncated or overflowing WAVE chunk");
        };
        let body = data.get(body_start..body_end).unwrap_or(&[]);
        match fourcc {
            b"LIST" if body.len() >= 4 => {
                if body.get(..4) == Some(b"INFO") {
                    ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "WAVE LIST/INFO metadata");
                }
                walk_riff(ctx, data, body_start + 4, body_end, depth + 1, loc, chunks);
            }
            b"id3 " | b"ID3 " | b"bext" | b"iXML" | b"_PMX" => {
                ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "WAVE metadata chunk");
                scan_markers(ctx, body, loc);
            }
            _ if depth > 0 => scan_markers(ctx, body, loc),
            _ => {}
        }
        pos = body_end.saturating_add(usize::from((size & 1) != 0)).min(limit);
    }
}

fn scan_ogg(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) {
    let (mut pos, mut pages, mut scanned) = (0usize, 0usize, 0usize);
    while pos < data.len() {
        pages = pages.saturating_add(1);
        if pages > MAX_BOXES {
            ctx.report.add(ThreatKind::ScanLimitReached, loc, "OGG page count limit reached");
            return;
        }
        if data.get(pos..pos + 4) != Some(b"OggS") {
            return if pos == 0 {
                bad(ctx, loc, "invalid OGG capture pattern")
            } else {
                report_tail(ctx, data, pos, loc, "the OGG stream")
            };
        }
        let (Some(&ver), Some(&nseg)) = (data.get(pos + 4), data.get(pos + 26)) else {
            return bad(ctx, loc, "truncated OGG page header");
        };
        if ver != 0 {
            return bad(ctx, loc, "unsupported OGG page version");
        }
        let seg_start = pos.saturating_add(27);
        let seg_end = seg_start.saturating_add(nseg as usize);
        let Some(table) = data.get(seg_start..seg_end) else {
            return bad(ctx, loc, "truncated OGG segment table");
        };
        let body_len: usize = table.iter().map(|&b| b as usize).sum();
        let Some(page_end) = seg_end.checked_add(body_len).filter(|&e| e <= data.len()) else {
            return bad(ctx, loc, "truncated or overflowing OGG page");
        };
        if scanned < MAX_META_SCAN
            && let Some(chunk) =
                data.get(seg_end..seg_end.saturating_add(body_len.min(MAX_META_SCAN - scanned)))
        {
            scan_markers(ctx, chunk, loc);
            scanned = scanned.saturating_add(chunk.len());
        }
        pos = page_end;
    }
}

fn scan_mp3(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) {
    let Some(&[_, _, _, _, _, flags, a, b, c, d]) = data.get(..10) else {
        return bad(ctx, loc, "truncated ID3v2 header");
    };
    if (a | b | c | d) & 0x80 != 0 {
        return bad(ctx, loc, "invalid ID3v2 synchsafe size");
    }
    let size =
        (usize::from(a) << 21) | (usize::from(b) << 14) | (usize::from(c) << 7) | usize::from(d);
    let tag_end =
        10usize.saturating_add(size).saturating_add(if flags & 0x10 != 0 { 10 } else { 0 });
    if tag_end > data.len() {
        return bad(ctx, loc, "truncated ID3v2 tag");
    }
    ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "MP3 container includes ID3v2 metadata");
    if let Some(tag) = data.get(10..tag_end) {
        scan_markers(ctx, tag, loc);
    }
}

fn check_step(ctx: &mut Ctx<'_>, n: &mut usize, depth: usize, loc: &str, what: &str) -> bool {
    if depth > MAX_DEPTH {
        bad(ctx, loc, &format!("{what} nesting depth exceeded"));
        return false;
    }
    *n = n.saturating_add(1);
    if *n > MAX_BOXES {
        ctx.report.add(ThreatKind::ScanLimitReached, loc, format!("{what} limit reached"));
        return false;
    }
    true
}

fn read_vint(data: &[u8], pos: usize, mask: bool) -> Option<(u64, usize, bool)> {
    let &first = data.get(pos)?;
    if first == 0 {
        return None;
    }
    let width = (first.leading_zeros() as usize).saturating_add(1);
    if width > 8 || pos.checked_add(width)? > data.len() {
        return None;
    }
    let data_mask = if width == 8 { 0 } else { 0xFFu8 >> width };
    let top = first & data_mask;
    let mut val = u64::from(if mask { top } else { first });
    let mut all_ones = mask && top == data_mask;
    for i in 1..width {
        let &b = data.get(pos + i)?;
        val = (val << 8) | u64::from(b);
        all_ones &= b == 0xFF;
    }
    Some((val, width, all_ones))
}

fn scan_ebml(ctx: &mut Ctx<'_>, data: &[u8], loc: &str) {
    let mut elems = 0usize;
    let end = walk_ebml(ctx, data, 0, data.len(), 0, loc, &mut elems);
    if end < data.len() {
        report_tail(ctx, data, end, loc, "the Matroska/WebM container");
    }
}

fn walk_ebml(
    ctx: &mut Ctx<'_>,
    data: &[u8],
    mut pos: usize,
    limit: usize,
    depth: usize,
    loc: &str,
    elems: &mut usize,
) -> usize {
    while pos < limit {
        if !check_step(ctx, elems, depth, loc, "EBML element") {
            return limit;
        }
        let Some((id, id_len, _)) = read_vint(data, pos, false) else {
            if depth == 0 && pos > 0 {
                return pos;
            }
            bad(ctx, loc, "invalid EBML element ID");
            return limit;
        };
        let Some((size, sz_len, unknown)) = read_vint(data, pos.saturating_add(id_len), true)
        else {
            bad(ctx, loc, "invalid EBML element size");
            return limit;
        };
        let body_start = pos.saturating_add(id_len).saturating_add(sz_len);
        let body_end = if unknown {
            limit
        } else {
            let Some(end) = usize::try_from(size)
                .ok()
                .and_then(|l| body_start.checked_add(l))
                .filter(|&e| e <= limit)
            else {
                bad(ctx, loc, "truncated or overflowing EBML element");
                return limit;
            };
            end
        };
        match id {
            0x1853_8067 => {
                walk_ebml(ctx, data, body_start, body_end, depth + 1, loc, elems);
            }
            0x1254_C367 => {
                ctx.report.add(ThreatKind::ImageHiddenMetadata, loc, "Matroska/WebM Tags metadata");
                if let Some(body) = data.get(body_start..body_end) {
                    scan_markers(ctx, body, loc);
                }
            }
            0x1941_A469 => ctx.report.add(
                ThreatKind::ScanLimitReached,
                loc,
                "Matroska/WebM Attachments not inspected",
            ),
            _ => {}
        }
        pos = body_end;
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileFormat, scan_default};

    fn make_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let len = u32::try_from(body.len() + 8).unwrap_or(0);
        let mut out = len.to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn stored_zip(name: &str, body: &[u8]) -> Vec<u8> {
        let (nb, bl, mut out) =
            (name.as_bytes(), u32::try_from(body.len()).unwrap_or(0), Vec::new());
        out.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&bl.to_le_bytes());
        out.extend_from_slice(&bl.to_le_bytes());
        out.extend_from_slice(&u16::try_from(nb.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(nb);
        out.extend_from_slice(body);
        let cd_off = u32::try_from(out.len()).unwrap_or(0);
        out.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&bl.to_le_bytes());
        out.extend_from_slice(&bl.to_le_bytes());
        out.extend_from_slice(&u16::try_from(nb.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(nb);
        let cd_sz = u32::try_from(out.len()).unwrap_or(0) - cd_off;
        out.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06, 0, 0, 0, 0, 1, 0, 1, 0]);
        out.extend_from_slice(&cd_sz.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    #[test]
    fn valid_amr_and_mp4_are_accepted() {
        for hdr in [b"#!AMR\n".as_slice(), b"#!AMR-WB\n", b"#!AMR\r\n", b"#!AMR-WB\r\n"] {
            let mut amr = hdr.to_vec();
            amr.push(0x78); // FT=15 NO_DATA
            let r = scan_default(&amr);
            assert_eq!(r.format, FileFormat::MediaContainer);
            assert!(!r.has(ThreatKind::DisguisedExecutable));
            assert!(!r.has(ThreatKind::MalformedContainer));
        }
        let r = scan_default(&make_box(b"ftyp", b"isom\0\0\0\x02isommp42"));
        assert_eq!(r.format, FileFormat::MediaContainer);
        assert!(!r.has(ThreatKind::MalformedContainer));
    }

    #[test]
    fn truncated_isobmff_polyglot_gps_and_markers() {
        let mut trunc = 64u32.to_be_bytes().to_vec();
        trunc.extend_from_slice(b"ftypisom\0\0\0\x02");
        assert!(scan_default(&trunc).has(ThreatKind::MalformedContainer));

        let mut poly = make_box(b"ftyp", b"mp42\0\0\0\0mp42");
        poly.extend_from_slice(b"%PDF-1.7\n");
        assert!(scan_default(&poly).has(ThreatKind::PolyglotFile));

        let mut moov_body = make_box(b"udta", &make_box(b"\xA9xyz", b"\0\x0A+55.7+37.6"));
        moov_body.extend_from_slice(&make_box(b"XMP_", b"https://example.invalid <script>"));
        let mut mp4 = make_box(b"ftyp", b"isom\0\0\0\x02isom");
        mp4.extend_from_slice(&make_box(b"moov", &moov_body));
        let r = scan_default(&mp4);
        assert!(r.has(ThreatKind::ImageGpsLocation));
        assert!(r.has(ThreatKind::ImageHiddenMetadata));
        assert!(r.has(ThreatKind::ExternalResource));
        assert!(r.has(ThreatKind::EmbeddedScript));
    }

    #[test]
    fn dex_and_apk_in_zip_are_rejected_as_disguised_executable() {
        let r = scan_default(b"dex\n035\0");
        assert!(r.has(ThreatKind::DisguisedExecutable));
        let r = scan_default(&stored_zip("classes2.dex", b"dex\n035\0"));
        assert!(r.has(ThreatKind::DisguisedExecutable));
        let r = scan_default(&stored_zip("AndroidManifest.xml", b"xml"));
        assert!(r.has(ThreatKind::DisguisedExecutable));
    }

    #[test]
    fn wav_mp3_and_wap_mms_are_detected() {
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        assert_eq!(scan_default(&wav).format, FileFormat::MediaContainer);

        let mut mp3 = b"ID3\x03\x00\x00\x00\x00\x00\x05".to_vec();
        mp3.extend_from_slice(b"hello");
        assert_eq!(scan_default(&mp3).format, FileFormat::MediaContainer);

        let r = scan_default(b"\x8C\x84\x98id\x00https://example.invalid/mms");
        assert_eq!(r.format, FileFormat::MediaContainer);
        assert!(r.has(ThreatKind::ExternalResource));
    }
}
