//! Embedded picture extraction for legacy OLE2 Office files (`.doc`, `.xls`, `.ppt`, `.msg`).
//!
//! All parsing is pure safe Rust with checked arithmetic, bounded recursion depth, bounded record
//! counts, and bounded buffer sizes. Extracted raster bytes are returned for decoding through
//! `arca_image::decode`; vector metafiles (`EMF`, `WMF`, `PICT`) are counted to preserve stable
//! 1-based ordinals but reported as unsupported.

use arca_container::bytes::{slice, u16_le, u32_le};
use arca_container::cfb::{CompoundFile, EntryKind};

use super::PictureError;
use crate::model::FileFormat;

/// Maximum nesting depth when descending into Escher container or `FBSE` records.
const MAX_ESCHER_DEPTH: usize = 16;
/// Maximum number of BLIP records or `.msg` image attachments enumerated.
const MAX_BLIPS: usize = 4_096;
/// Maximum byte size of a single extracted picture payload (matches `arca_image::Limits`).
const MAX_BLIP_BYTES: usize = 64 << 20;
/// Maximum byte size of an OLE2 stream scanned for BLIP records.
const MAX_SCAN_STREAM_BYTES: usize = 64 << 20;
/// Maximum number of BIFF8 records scanned in a `Workbook` / `Book` stream.
const MAX_BIFF_RECORDS: usize = 1 << 20;
/// Maximum number of consecutive `CONTINUE` records appended to one `MsoDrawingGroup`.
const MAX_CONTINUE_RECORDS: usize = 65_536;
/// Maximum reassembled byte size of `MsoDrawingGroup` (`0x00EB`) + `CONTINUE` (`0x003C`).
const MAX_DRAWING_GROUP_BYTES: usize = 64 << 20;
/// Maximum number of Escher records visited during one scan.
const MAX_ESCHER_RECORDS: usize = 1 << 18;
/// Fixed header length of `OfficeArtFBSE` (`0xF007`) before the optional `cbName` bytes.
const FBSE_FIXED_LEN: usize = 36;
/// Length of a BMP file header (`BITMAPFILEHEADER`).
const BMP_FILE_HEADER_LEN: usize = 14;

// Escher / OfficeArt record types ([MS-ODRAW]).
const RT_DGG_CONTAINER: u16 = 0xF000;
const RT_BSTORE_CONTAINER: u16 = 0xF001;
const RT_DG_CONTAINER: u16 = 0xF002;
const RT_SPGR_CONTAINER: u16 = 0xF003;
const RT_SP_CONTAINER: u16 = 0xF004;
const RT_SOLVER_CONTAINER: u16 = 0xF005;
const RT_FBSE: u16 = 0xF007;
const RT_BLIP_EMF: u16 = 0xF01A;
const RT_BLIP_WMF: u16 = 0xF01B;
const RT_BLIP_PICT: u16 = 0xF01C;
const RT_BLIP_JPEG: u16 = 0xF01D;
const RT_BLIP_PNG: u16 = 0xF01E;
const RT_BLIP_DIB: u16 = 0xF01F;
const RT_BLIP_TIFF: u16 = 0xF029;
const RT_BLIP_JPEG2: u16 = 0xF02A;

// BIFF8 record identifiers ([MS-XLS]).
const BIFF_CONTINUE: u16 = 0x003C;
const BIFF_MSO_DRAWING_GROUP: u16 = 0x00EB;

/// Storage prefix and binary data stream name for Outlook `.msg` attachments.
const MSG_ATTACH_PREFIX: &str = "__attach_version1.0_#";
const MSG_ATTACH_DATA_BIN: &str = "__substg1.0_37010102";

/// Kind of Escher BLIP record found in a legacy Office stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlipKind {
    Emf,
    Wmf,
    Pict,
    Jpeg,
    Png,
    Dib,
    Tiff,
}

impl BlipKind {
    const fn name(self) -> &'static str {
        match self {
            Self::Emf => "EMF",
            Self::Wmf => "WMF",
            Self::Pict => "PICT",
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Dib => "DIB",
            Self::Tiff => "TIFF",
        }
    }

    const fn is_metafile(self) -> bool {
        matches!(self, Self::Emf | Self::Wmf | Self::Pict)
    }
}

/// Extracted payload for one picture inside an OLE2 document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OlePicture {
    /// Raster image bytes ready for `arca_image::decode` (`DIB` carries a 14-byte BMP header).
    Raster(Vec<u8>),
    /// Vector metafile BLIP (`EMF`, `WMF`, `PICT`): counted in ordinals, not decoded.
    UnsupportedMetafile(BlipKind),
}

struct EscherRec<'a> {
    ver: u8,
    inst: u16,
    rec_type: u16,
    body: &'a [u8],
    end: usize,
}

struct ScanState {
    target_id: u32,
    count: usize,
    visited: usize,
    found: Option<Result<OlePicture, PictureError>>,
}

impl ScanState {
    fn new(target_id: u32) -> Self {
        Self { target_id, count: 0, visited: 0, found: None }
    }

    fn done(&self) -> bool {
        self.found.is_some() || self.count >= MAX_BLIPS || self.visited >= MAX_ESCHER_RECORDS
    }

    fn record_blip(&mut self, rec_type: u16, inst: u16, body: &[u8]) {
        if self.count >= MAX_BLIPS {
            return;
        }
        self.count = self.count.saturating_add(1);
        if u32::try_from(self.count).ok() == Some(self.target_id) {
            self.found = Some(decode_blip_payload(rec_type, inst, body));
        }
    }

    fn into_result(self) -> (usize, Result<OlePicture, PictureError>) {
        let res = self.found.unwrap_or(Err(PictureError::Missing));
        (self.count, res)
    }
}

const fn blip_kind(rec_type: u16) -> Option<BlipKind> {
    match rec_type {
        RT_BLIP_EMF => Some(BlipKind::Emf),
        RT_BLIP_WMF => Some(BlipKind::Wmf),
        RT_BLIP_PICT => Some(BlipKind::Pict),
        RT_BLIP_JPEG | RT_BLIP_JPEG2 => Some(BlipKind::Jpeg),
        RT_BLIP_PNG => Some(BlipKind::Png),
        RT_BLIP_DIB => Some(BlipKind::Dib),
        RT_BLIP_TIFF => Some(BlipKind::Tiff),
        _ => None,
    }
}

const fn is_container_type(rec_type: u16) -> bool {
    matches!(
        rec_type,
        RT_DGG_CONTAINER
            | RT_BSTORE_CONTAINER
            | RT_DG_CONTAINER
            | RT_SPGR_CONTAINER
            | RT_SP_CONTAINER
            | RT_SOLVER_CONTAINER
    )
}

const fn is_container(ver: u8, rec_type: u16) -> bool {
    rec_type != RT_FBSE
        && blip_kind(rec_type).is_none()
        && (is_container_type(rec_type) || ver == 0xF)
}

const fn has_two_uids(rec_type: u16, inst: u16) -> bool {
    match rec_type {
        RT_BLIP_EMF => inst == 0x3D5,
        RT_BLIP_WMF => inst == 0x217,
        RT_BLIP_PICT => inst == 0x543,
        RT_BLIP_JPEG | RT_BLIP_JPEG2 => matches!(inst, 0x46B | 0x6E3),
        RT_BLIP_PNG => inst == 0x6E1,
        RT_BLIP_DIB => inst == 0x7A9,
        RT_BLIP_TIFF => inst == 0x6E5,
        _ => false,
    }
}

const fn known_blip_inst(rec_type: u16, inst: u16) -> bool {
    match rec_type {
        RT_BLIP_EMF => matches!(inst, 0x3D4 | 0x3D5),
        RT_BLIP_WMF => matches!(inst, 0x216 | 0x217),
        RT_BLIP_PICT => matches!(inst, 0x542 | 0x543),
        RT_BLIP_JPEG | RT_BLIP_JPEG2 => matches!(inst, 0x46A | 0x46B | 0x6E2 | 0x6E3),
        RT_BLIP_PNG => matches!(inst, 0x6E0 | 0x6E1),
        RT_BLIP_DIB => matches!(inst, 0x7A8 | 0x7A9),
        RT_BLIP_TIFF => matches!(inst, 0x6E4 | 0x6E5),
        _ => false,
    }
}

fn parse_header(data: &[u8], pos: usize) -> Option<EscherRec<'_>> {
    let head = slice(data, pos, 8)?;
    let ver_inst = u16_le(head, 0)?;
    let rec_type = u16_le(head, 2)?;
    let rec_len = usize::try_from(u32_le(head, 4)?).ok()?;
    let body_start = pos.checked_add(8)?;
    let end = body_start.checked_add(rec_len)?;
    let body = data.get(body_start..end)?;
    Some(EscherRec {
        ver: u8::try_from(ver_inst & 0x000F).unwrap_or(0),
        inst: ver_inst >> 4,
        rec_type,
        body,
        end,
    })
}

fn fbse_embedded_slice(body: &[u8]) -> Option<&[u8]> {
    if body.len() < FBSE_FIXED_LEN {
        return None;
    }
    let size = u32_le(body, 20)?;
    if size == 0 {
        return None;
    }
    let cb_name = usize::from(*body.get(33)?);
    let blip_start = FBSE_FIXED_LEN.checked_add(cb_name)?;
    let tail = body.get(blip_start..)?;
    (!tail.is_empty()).then_some(tail)
}

fn body_starts_like_escher(body: &[u8]) -> bool {
    let Some(first) = parse_header(body, 0) else {
        return false;
    };
    (0xF000..=0xF1FF).contains(&first.rec_type)
}

fn walk_escher(data: &[u8], depth: usize, state: &mut ScanState) {
    if depth > MAX_ESCHER_DEPTH || state.done() {
        return;
    }
    let mut pos = 0usize;
    while pos < data.len() && !state.done() {
        let Some(rec) = parse_header(data, pos) else {
            break;
        };
        state.visited = state.visited.saturating_add(1);
        pos = rec.end;
        if blip_kind(rec.rec_type).is_some() {
            state.record_blip(rec.rec_type, rec.inst, rec.body);
        } else if rec.rec_type == RT_FBSE {
            if let Some(embedded) = fbse_embedded_slice(rec.body) {
                walk_escher(embedded, depth.saturating_add(1), state);
            }
        } else if is_container(rec.ver, rec.rec_type) {
            walk_escher(rec.body, depth.saturating_add(1), state);
        }
    }
}

/// Converts a headerless Windows DIB into a BMP byte stream by prepending a 14-byte
/// `BITMAPFILEHEADER`. Returns `dib` unchanged if it already begins with `BM`.
pub(crate) fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() > MAX_BLIP_BYTES {
        return None;
    }
    if dib.starts_with(b"BM") {
        return Some(dib.to_vec());
    }
    let dib_size = u32_le(dib, 0)?;
    if !matches!(dib_size, 12 | 40 | 52 | 56 | 64 | 108 | 124) {
        return None;
    }
    if dib.len() < usize::try_from(dib_size).ok()? {
        return None;
    }
    let (palette_bytes, mask_bytes) = if dib_size == 12 {
        let bpp = u16_le(dib, 10)?;
        let pal = if (1..=8).contains(&bpp) { (1u32 << bpp).checked_mul(3)? } else { 0 };
        (pal, 0u32)
    } else {
        let bpp = u16_le(dib, 14)?;
        let compression = u32_le(dib, 16)?;
        let clr_used = u32_le(dib, 32)?;
        let pal = if (1..=8).contains(&bpp) {
            let max_entries = 1u32 << bpp;
            let entries = if clr_used > 0 { clr_used.min(max_entries) } else { max_entries };
            entries.checked_mul(4)?
        } else {
            0
        };
        let masks = if (bpp == 16 || bpp == 32) && dib_size < 52 {
            match compression {
                3 => 12,
                6 => 16,
                _ => 0,
            }
        } else {
            0
        };
        (pal, masks)
    };
    let off_bits = u32::try_from(BMP_FILE_HEADER_LEN)
        .ok()?
        .checked_add(dib_size)?
        .checked_add(palette_bytes)?
        .checked_add(mask_bytes)?;
    let total_len = BMP_FILE_HEADER_LEN.checked_add(dib.len())?;
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&u32::try_from(total_len).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&off_bits.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

/// Decodes one Escher BLIP record body into raster bytes or a metafile marker.
pub(crate) fn decode_blip_payload(
    rec_type: u16,
    inst: u16,
    body: &[u8],
) -> Result<OlePicture, PictureError> {
    let kind = blip_kind(rec_type)
        .ok_or_else(|| PictureError::Malformed("unknown Escher BLIP record type".into()))?;
    if kind.is_metafile() {
        return Ok(OlePicture::UnsupportedMetafile(kind));
    }
    let uid_len = if has_two_uids(rec_type, inst) { 32usize } else { 16usize };
    // Raster BLIPs store 1 or 2 16-byte UIDs followed by a 1-byte tag before the image payload.
    let header_len = uid_len.saturating_add(1);
    let raw = body.get(header_len..).filter(|s| !s.is_empty()).ok_or_else(|| {
        PictureError::Malformed(format!("truncated {} BLIP payload", kind.name()))
    })?;
    if raw.len() > MAX_BLIP_BYTES {
        return Err(PictureError::Malformed(format!(
            "{} BLIP ({} bytes) exceeds the {MAX_BLIP_BYTES} byte limit",
            kind.name(),
            raw.len()
        )));
    }
    if kind == BlipKind::Dib {
        let bmp = dib_to_bmp(raw)
            .ok_or_else(|| PictureError::Malformed("invalid DIB BLIP header".into()))?;
        return Ok(OlePicture::Raster(bmp));
    }
    Ok(OlePicture::Raster(raw.to_vec()))
}

/// Extracts the 1-based `id`-th BLIP from a structured Escher stream (`.ppt` `Pictures` or
/// reassembled `.xls` `OfficeArtDggContainer`).
pub(crate) fn extract_escher_blip_by_id(data: &[u8], id: u32) -> Result<OlePicture, PictureError> {
    if id == 0 {
        return Err(PictureError::Missing);
    }
    let mut state = ScanState::new(id);
    walk_escher(data, 0, &mut state);
    state.into_result().1
}

/// Scans a Word `.doc` stream (`Data`, `1Table`, or `0Table`) that may interleave `PICF` headers
/// and other binary data with Escher records. Returns the number of BLIPs seen (up to `id` if
/// found early) and the lookup result for 1-based `id`.
pub(crate) fn find_doc_blip(data: &[u8], id: u32) -> (usize, Result<OlePicture, PictureError>) {
    if id == 0 {
        return (0, Err(PictureError::Missing));
    }
    let mut state = ScanState::new(id);
    let mut pos = 0usize;
    let limit = data.len().saturating_sub(8);
    while pos <= limit && !state.done() {
        // Fast reject: all MS-ODRAW record types considered here have high byte 0xF0.
        if data.get(pos.saturating_add(3)).copied() != Some(0xF0) {
            pos = pos.saturating_add(1);
            continue;
        }
        let Some(rec) = parse_header(data, pos) else {
            pos = pos.saturating_add(1);
            continue;
        };
        if blip_kind(rec.rec_type).is_some()
            && rec.ver == 0
            && known_blip_inst(rec.rec_type, rec.inst)
        {
            state.visited = state.visited.saturating_add(1);
            state.record_blip(rec.rec_type, rec.inst, rec.body);
            pos = rec.end;
        } else if rec.rec_type == RT_FBSE && rec.ver == 0x2 && rec.body.len() >= FBSE_FIXED_LEN {
            state.visited = state.visited.saturating_add(1);
            if let Some(embedded) = fbse_embedded_slice(rec.body) {
                walk_escher(embedded, 1, &mut state);
            }
            pos = rec.end;
        } else if is_container_type(rec.rec_type)
            && rec.ver == 0xF
            && body_starts_like_escher(rec.body)
        {
            state.visited = state.visited.saturating_add(1);
            walk_escher(rec.body, 1, &mut state);
            pos = rec.end;
        } else {
            pos = pos.saturating_add(1);
        }
    }
    state.into_result()
}

/// Reassembles all BIFF8 `MsoDrawingGroup` (`0x00EB`) records concatenated with their immediately
/// following `CONTINUE` (`0x003C`) records from a `Workbook` or `Book` stream.
pub(crate) fn reassemble_biff_drawing_group(workbook: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut records = 0usize;
    while pos < workbook.len() && records < MAX_BIFF_RECORDS {
        let Some(rec_id) = u16_le(workbook, pos) else {
            break;
        };
        let Some(rec_len) = u16_le(workbook, pos.saturating_add(2)).map(usize::from) else {
            break;
        };
        let Some(body_start) = pos.checked_add(4) else {
            break;
        };
        let Some(body) = slice(workbook, body_start, rec_len) else {
            break;
        };
        let Some(next_pos) = body_start.checked_add(rec_len) else {
            break;
        };
        pos = next_pos;
        records = records.saturating_add(1);

        if rec_id != BIFF_MSO_DRAWING_GROUP {
            continue;
        }
        append_capped(&mut out, body);
        let mut cont_count = 0usize;
        while cont_count < MAX_CONTINUE_RECORDS && out.len() < MAX_DRAWING_GROUP_BYTES {
            let Some(next_id) = u16_le(workbook, pos) else {
                break;
            };
            if next_id != BIFF_CONTINUE {
                break;
            }
            let Some(cont_len) = u16_le(workbook, pos.saturating_add(2)).map(usize::from) else {
                break;
            };
            let Some(cont_start) = pos.checked_add(4) else {
                break;
            };
            let Some(cont_body) = slice(workbook, cont_start, cont_len) else {
                break;
            };
            let Some(after_cont) = cont_start.checked_add(cont_len) else {
                break;
            };
            pos = after_cont;
            records = records.saturating_add(1);
            cont_count = cont_count.saturating_add(1);
            append_capped(&mut out, cont_body);
        }
        if out.len() >= MAX_DRAWING_GROUP_BYTES {
            break;
        }
    }
    out
}

fn append_capped(dst: &mut Vec<u8>, src: &[u8]) {
    let remaining = MAX_DRAWING_GROUP_BYTES.saturating_sub(dst.len());
    let take = src.len().min(remaining);
    if let Some(chunk) = src.get(..take) {
        dst.extend_from_slice(chunk);
    }
}

fn read_bounded_stream(
    cf: &CompoundFile<'_>,
    name: &str,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, PictureError> {
    let Some(idx) = cf.find(name) else {
        return Ok(None);
    };
    let Some(entry) = cf.entries().get(idx) else {
        return Ok(None);
    };
    if entry.kind != EntryKind::Stream {
        return Ok(None);
    }
    let size = usize::try_from(entry.size).unwrap_or(usize::MAX);
    if size > max_bytes {
        return Err(PictureError::Malformed(format!(
            "stream {name} ({} bytes) exceeds the {max_bytes} byte limit",
            entry.size
        )));
    }
    cf.read_stream(idx)
        .map(Some)
        .map_err(|e| PictureError::Malformed(format!("compound file stream {name}: {e}")))
}

fn unwrap_ole_picture(res: Result<OlePicture, PictureError>) -> Result<Vec<u8>, PictureError> {
    match res? {
        OlePicture::Raster(bytes) => Ok(bytes),
        OlePicture::UnsupportedMetafile(kind) => Err(PictureError::Unsupported(format!(
            "{} vector metafiles are not shown",
            kind.name()
        ))),
    }
}

fn is_image_attachment(bytes: &[u8]) -> bool {
    arca_image::sniff(bytes).is_some() || arca_image::sniff_unsupported(bytes).is_some()
}

/// Extracts the 1-based `id`-th image attachment (`__substg1.0_37010102`) from an Outlook `.msg`
/// compound file, iterating `__attach_version1.0_#...` storages in sorted name order.
pub(crate) fn extract_msg_image_by_id(
    cf: &CompoundFile<'_>,
    id: u32,
) -> Result<Vec<u8>, PictureError> {
    if id == 0 {
        return Err(PictureError::Missing);
    }
    let mut storages: Vec<(usize, &str)> = cf
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.parent == Some(0)
                && e.kind == EntryKind::Storage
                && e.name.starts_with(MSG_ATTACH_PREFIX)
        })
        .map(|(i, e)| (i, e.name.as_str()))
        .collect();
    storages.sort_by(|a, b| a.1.cmp(b.1));

    let mut ordinal = 0u32;
    for (storage_idx, _) in storages.into_iter().take(MAX_BLIPS) {
        let Some(data_idx) = cf.child(storage_idx, MSG_ATTACH_DATA_BIN) else {
            continue;
        };
        let Some(entry) = cf.entries().get(data_idx) else {
            continue;
        };
        if entry.kind != EntryKind::Stream {
            continue;
        }
        let size = usize::try_from(entry.size).unwrap_or(usize::MAX);
        if size > MAX_BLIP_BYTES {
            return Err(PictureError::Malformed(format!(
                "attachment ({} bytes) exceeds the {MAX_BLIP_BYTES} byte limit",
                entry.size
            )));
        }
        let Ok(bytes) = cf.read_stream(data_idx) else {
            continue;
        };
        if !is_image_attachment(&bytes) {
            continue;
        }
        ordinal = ordinal.saturating_add(1);
        if ordinal == id {
            return Ok(bytes);
        }
    }
    Err(PictureError::Missing)
}

fn extract_doc_picture(cf: &CompoundFile<'_>, id: u32) -> Result<Vec<u8>, PictureError> {
    for stream_name in ["Data", "1Table", "0Table"] {
        let Some(bytes) = read_bounded_stream(cf, stream_name, MAX_SCAN_STREAM_BYTES)? else {
            continue;
        };
        let (found, res) = find_doc_blip(&bytes, id);
        if found > 0 {
            return unwrap_ole_picture(res);
        }
    }
    Err(PictureError::Missing)
}

fn extract_xls_picture(cf: &CompoundFile<'_>, id: u32) -> Result<Vec<u8>, PictureError> {
    let workbook = match read_bounded_stream(cf, "Workbook", MAX_SCAN_STREAM_BYTES)? {
        Some(bytes) => bytes,
        None => {
            read_bounded_stream(cf, "Book", MAX_SCAN_STREAM_BYTES)?.ok_or(PictureError::Missing)?
        }
    };
    let dgg = reassemble_biff_drawing_group(&workbook);
    if dgg.is_empty() {
        return Err(PictureError::Missing);
    }
    unwrap_ole_picture(extract_escher_blip_by_id(&dgg, id))
}

fn extract_ppt_picture(cf: &CompoundFile<'_>, id: u32) -> Result<Vec<u8>, PictureError> {
    let Some(pictures) = read_bounded_stream(cf, "Pictures", MAX_SCAN_STREAM_BYTES)? else {
        return Err(PictureError::Missing);
    };
    unwrap_ole_picture(extract_escher_blip_by_id(&pictures, id))
}

/// Extracts the bytes of 1-based picture `id` from a legacy OLE2 document.
pub(crate) fn extract_ole_picture(
    cf: &CompoundFile<'_>,
    format: FileFormat,
    id: u32,
) -> Result<Vec<u8>, PictureError> {
    if id == 0 {
        return Err(PictureError::Missing);
    }
    match format {
        FileFormat::Doc => extract_doc_picture(cf, id),
        FileFormat::Xls => extract_xls_picture(cf, id),
        FileFormat::Ppt => extract_ppt_picture(cf, id),
        FileFormat::Msg => extract_msg_image_by_id(cf, id),
        _ => Err(PictureError::Unsupported(
            "the pictures of this kind of document are not shown yet".into(),
        )),
    }
}
