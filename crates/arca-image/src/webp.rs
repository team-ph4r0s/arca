//! WebP (`RIFF....WEBP`) reader: container parsing, byte accounting, metadata extraction (`EXIF`,
//! `XMP `, `ICCP`), `ANMF` animation frame counting and first-frame composition, `ALPH` header
//! validation, full `VP8L` lossless decoding (RFC 9649), and `VP8 ` lossy keyframe header
//! inspection.
//!
//! Lossy `VP8 ` pixel decoding requires the exact RFC 6386 empirical probability and quantization
//! lookup tables; until those verified tables are vendored, lossy files are fully inspected for
//! dimensions, flags, metadata and unaccounted bytes, while pixel decoding returns
//! [`DecodeError::Unsupported`].

use crate::bytes::{Cursor, to_usize};
use crate::scale::Downscaler;
use crate::{DecodeError, Facts, ImageFormat, Limits, Raw, exif, flag};

const MAX_CHUNKS: usize = 4096;
const MAX_FRAMES: u32 = 1000;
const MAX_HUFF_GROUPS: usize = 4096;
const MAX_HUFF_BITS: usize = 15;
const MAX_TRANSFORMS: usize = 4;
const PRIMARY_BITS: usize = 8;
const PRIMARY_SIZE: usize = 1 << PRIMARY_BITS;
const LINK_BIT: u32 = 1 << 31;
const INVALID_ENTRY: u32 = 0xFFFF_FFFF;
const VP8_START_CODE: [u8; 3] = [0x9D, 0x01, 0x2A];
const COLOR_CACHE_MULT: u32 = 0x1E35_A7BD;

const CODE_LEN_ORDER: [usize; 19] =
    [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// RFC 9649 2D distance map (`kCodeToPlane`): `y = v >> 4`, `x = 8 - (v & 0xF)`.
const CODE_TO_PLANE: [u8; 120] = [
    0x18, 0x07, 0x17, 0x19, 0x28, 0x06, 0x27, 0x29, 0x16, 0x1A, 0x26, 0x2A, 0x38, 0x05, 0x37, 0x39,
    0x15, 0x1B, 0x36, 0x3A, 0x25, 0x2B, 0x48, 0x04, 0x47, 0x49, 0x14, 0x1C, 0x35, 0x3B, 0x46, 0x4A,
    0x24, 0x2C, 0x58, 0x45, 0x4B, 0x34, 0x3C, 0x03, 0x57, 0x59, 0x13, 0x1D, 0x56, 0x5A, 0x23, 0x2D,
    0x44, 0x4C, 0x55, 0x5B, 0x33, 0x3D, 0x68, 0x02, 0x67, 0x69, 0x12, 0x1E, 0x66, 0x6A, 0x22, 0x2E,
    0x54, 0x5C, 0x43, 0x4D, 0x65, 0x6B, 0x32, 0x3E, 0x78, 0x01, 0x77, 0x79, 0x53, 0x5D, 0x11, 0x1F,
    0x64, 0x6C, 0x42, 0x4E, 0x76, 0x7A, 0x21, 0x2F, 0x75, 0x7B, 0x31, 0x3F, 0x63, 0x6D, 0x52, 0x5E,
    0x00, 0x74, 0x7C, 0x41, 0x4F, 0x10, 0x20, 0x62, 0x6E, 0x30, 0x73, 0x7D, 0x51, 0x5F, 0x40, 0x72,
    0x7E, 0x61, 0x6F, 0x50, 0x71, 0x7F, 0x60, 0x70,
];

fn bad(msg: &str) -> DecodeError {
    DecodeError::Malformed(format!("WebP: {msg}"))
}

/// Whether `data` begins with a `RIFF....WEBP` header.
pub(crate) fn looks_like_webp(data: &[u8]) -> bool {
    data.len() >= 12 && data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP")
}

fn check_dims(w: u32, h: u32, limits: &Limits) -> Result<(), DecodeError> {
    if w == 0 || h == 0 {
        return Err(bad("image has zero width or height"));
    }
    if w > limits.max_side || h > limits.max_side {
        return Err(DecodeError::TooLarge(format!(
            "WebP: side {w}x{h} exceeds limit {}",
            limits.max_side
        )));
    }
    let pixels = u64::from(w) * u64::from(h);
    if pixels > limits.max_buffered_pixels {
        return Err(DecodeError::TooLarge(format!(
            "WebP: {pixels} pixels exceeds limit {}",
            limits.max_buffered_pixels
        )));
    }
    Ok(())
}

fn u24_le(s: &[u8]) -> Option<u32> {
    Some(u32::from(*s.first()?) | (u32::from(*s.get(1)?) << 8) | (u32::from(*s.get(2)?) << 16))
}

struct Chunk<'a> {
    fourcc: [u8; 4],
    payload: &'a [u8],
    pad_nonzero: bool,
}

/// Walks RIFF chunks inside `container`. Returns `(chunks, truncated, leftover_bytes)`.
fn walk_riff<'a>(container: &'a [u8]) -> (Vec<Chunk<'a>>, bool, u64) {
    let mut c = Cursor::new(container);
    let mut chunks = Vec::new();
    let mut truncated = false;
    for _ in 0..MAX_CHUNKS {
        if c.remaining() < 8 {
            break;
        }
        let Some(tag) = c.take(4) else { break };
        let Some(len) = c.u32_le() else { break };
        let fourcc = [
            tag.first().copied().unwrap_or(0),
            tag.get(1).copied().unwrap_or(0),
            tag.get(2).copied().unwrap_or(0),
            tag.get(3).copied().unwrap_or(0),
        ];
        let len_usize = to_usize(len);
        let Some(payload) = c.take(len_usize) else {
            truncated = true;
            break;
        };
        let mut pad_nonzero = false;
        if len_usize % 2 == 1 {
            match c.u8() {
                Some(b) => pad_nonzero = b != 0,
                None => truncated = true,
            }
        }
        chunks.push(Chunk { fourcc, payload, pad_nonzero });
        if truncated {
            break;
        }
    }
    let leftover = if truncated { 0 } else { u64::try_from(c.remaining()).unwrap_or(0) };
    (chunks, truncated, leftover)
}

#[derive(Clone, Copy)]
struct FramePayload<'a> {
    kind: FrameKind,
    data: &'a [u8],
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    has_alph: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Vp8l,
    Vp8,
}

fn parse_vp8l_header(data: &[u8]) -> Result<(u32, u32, bool), DecodeError> {
    let mut c = Cursor::new(data);
    let sig = c.u8().ok_or_else(|| bad("VP8L header truncated"))?;
    if sig != 0x2F {
        return Err(bad("invalid VP8L signature"));
    }
    let bits = c.u32_le().ok_or_else(|| bad("VP8L header truncated"))?;
    let width = (bits & 0x3FFF) + 1;
    let height = ((bits >> 14) & 0x3FFF) + 1;
    let alpha = ((bits >> 28) & 1) != 0;
    let version = (bits >> 29) & 7;
    if version != 0 {
        return Err(DecodeError::Unsupported("WebP: unsupported VP8L version".into()));
    }
    Ok((width, height, alpha))
}

fn parse_vp8_header(data: &[u8]) -> Result<(u32, u32), DecodeError> {
    let mut c = Cursor::new(data);
    let b0 = u32::from(c.u8().ok_or_else(|| bad("VP8 frame tag truncated"))?);
    let b1 = u32::from(c.u8().ok_or_else(|| bad("VP8 frame tag truncated"))?);
    let b2 = u32::from(c.u8().ok_or_else(|| bad("VP8 frame tag truncated"))?);
    let tag = b0 | (b1 << 8) | (b2 << 16);
    if (tag & 1) != 0 {
        return Err(bad("VP8 chunk is not a keyframe"));
    }
    let version = (tag >> 1) & 7;
    if version > 3 {
        return Err(DecodeError::Unsupported("WebP: unsupported VP8 version".into()));
    }
    let start = c.take(3).ok_or_else(|| bad("VP8 start code missing"))?;
    if start != VP8_START_CODE {
        return Err(bad("invalid VP8 keyframe start code"));
    }
    let w_raw = c.u16_le().ok_or_else(|| bad("VP8 width missing"))?;
    let h_raw = c.u16_le().ok_or_else(|| bad("VP8 height missing"))?;
    let width = u32::from(w_raw & 0x3FFF);
    let height = u32::from(h_raw & 0x3FFF);
    if width == 0 || height == 0 {
        return Err(bad("VP8 frame has zero dimensions"));
    }
    Ok((width, height))
}

fn validate_alph_header(data: &[u8]) -> Result<(), DecodeError> {
    let hdr = *data.first().ok_or_else(|| bad("empty ALPH chunk"))?;
    let compression = hdr & 0x03;
    if compression > 1 {
        return Err(bad("invalid ALPH compression method"));
    }
    let preproc = (hdr >> 4) & 0x03;
    if preproc > 1 {
        return Err(bad("invalid ALPH preprocessing method"));
    }
    Ok(())
}

fn record_meta(facts: &mut Facts, ch: &Chunk<'_>) {
    let len = u64::try_from(ch.payload.len()).unwrap_or(0);
    match &ch.fourcc {
        b"ICCP" => {
            facts.flags |= flag::ICC_PROFILE;
            facts.metadata_bytes = facts.metadata_bytes.saturating_add(len);
        }
        b"XMP " => {
            facts.flags |= flag::XMP;
            facts.metadata_bytes = facts.metadata_bytes.saturating_add(len);
        }
        b"EXIF" => {
            facts.metadata_bytes = facts.metadata_bytes.saturating_add(len);
            let tiff = ch.payload.strip_prefix(b"Exif\0\0").unwrap_or(ch.payload);
            if let Some(ex) = exif::parse(tiff) {
                exif::merge_into(&mut facts.exif, ex);
            }
        }
        _ => {}
    }
}

fn add_unknown(facts: &mut Facts, ch: &Chunk<'_>) {
    let len = u64::try_from(ch.payload.len()).unwrap_or(0);
    let pad = u64::from(ch.payload.len() & 1 != 0);
    facts.unaccounted = facts.unaccounted.saturating_add(len.saturating_add(8).saturating_add(pad));
}

fn inspect_anmf<'a>(
    payload: &'a [u8],
    is_first: bool,
    facts: &mut Facts,
    limits: &Limits,
) -> Result<Option<FramePayload<'a>>, DecodeError> {
    if payload.len() < 16 {
        facts.flags |= flag::DAMAGED;
        return Ok(None);
    }
    let x = payload.get(0..3).and_then(u24_le).unwrap_or(0).saturating_mul(2);
    let y = payload.get(3..6).and_then(u24_le).unwrap_or(0).saturating_mul(2);
    let w = payload.get(6..9).and_then(u24_le).unwrap_or(0).saturating_add(1);
    let h = payload.get(9..12).and_then(u24_le).unwrap_or(0).saturating_add(1);
    check_dims(w, h, limits)?;
    let (sub, trunc, left) = walk_riff(payload.get(16..).unwrap_or(&[]));
    if trunc {
        facts.flags |= flag::DAMAGED;
    }
    facts.unaccounted = facts.unaccounted.saturating_add(left);
    let mut first_frame = None;
    let mut has_alph = false;
    for sc in &sub {
        if sc.pad_nonzero {
            facts.unaccounted = facts.unaccounted.saturating_add(1);
        }
        match &sc.fourcc {
            b"ALPH" => {
                validate_alph_header(sc.payload)?;
                has_alph = true;
                facts.flags |= flag::HAS_ALPHA;
            }
            b"VP8L" if is_first && first_frame.is_none() => {
                let (fw, fh, a) = parse_vp8l_header(sc.payload)?;
                check_dims(fw, fh, limits)?;
                if a {
                    facts.flags |= flag::HAS_ALPHA;
                }
                first_frame = Some(FramePayload {
                    kind: FrameKind::Vp8l,
                    data: sc.payload,
                    x,
                    y,
                    w: fw,
                    h: fh,
                    has_alph,
                });
            }
            b"VP8 " if is_first && first_frame.is_none() => {
                let (fw, fh) = parse_vp8_header(sc.payload)?;
                check_dims(fw, fh, limits)?;
                first_frame = Some(FramePayload {
                    kind: FrameKind::Vp8,
                    data: sc.payload,
                    x,
                    y,
                    w: fw,
                    h: fh,
                    has_alph,
                });
            }
            b"VP8L" | b"VP8 " => {}
            b"ICCP" | b"XMP " | b"EXIF" => record_meta(facts, sc),
            _ => add_unknown(facts, sc),
        }
    }
    Ok(first_frame)
}

/// Decodes (or inspects, when `want_pixels` is `false`) a WebP file.
pub(crate) fn decode(data: &[u8], limits: &Limits, want_pixels: bool) -> Result<Raw, DecodeError> {
    if data.len() > limits.max_input {
        return Err(DecodeError::TooLarge("WebP: file exceeds input limit".into()));
    }
    if !looks_like_webp(data) {
        return Err(bad("not a RIFF WEBP file"));
    }
    let mut c = Cursor::at(data, 4);
    let riff_size = to_usize(c.u32_le().ok_or_else(|| bad("RIFF size missing"))?);
    if riff_size < 4 {
        return Err(bad("RIFF size too small"));
    }
    let declared_end = 8usize.checked_add(riff_size).ok_or_else(|| bad("RIFF size overflow"))?;
    let mut facts = Facts::new(ImageFormat::Webp);
    let container_end = if declared_end > data.len() {
        facts.flags |= flag::DAMAGED;
        data.len()
    } else {
        facts.trailing = u64::try_from(data.len() - declared_end).unwrap_or(0);
        declared_end
    };
    let (chunks, trunc, leftover) = walk_riff(data.get(12..container_end).unwrap_or(&[]));
    if trunc {
        facts.flags |= flag::DAMAGED;
    }
    facts.unaccounted = facts.unaccounted.saturating_add(leftover);

    let mut canvas: Option<(u32, u32)> = None;
    let mut frame: Option<FramePayload<'_>> = None;
    let mut anmf_count = 0u32;
    let mut saw_alph = false;
    let mut saw_vp8x = false;

    for ch in &chunks {
        if ch.pad_nonzero {
            facts.unaccounted = facts.unaccounted.saturating_add(1);
        }
        match &ch.fourcc {
            b"VP8X" if !saw_vp8x => {
                saw_vp8x = true;
                if ch.payload.len() < 10 {
                    return Err(bad("VP8X chunk truncated"));
                }
                if ch.payload.len() > 10 {
                    facts.unaccounted = facts
                        .unaccounted
                        .saturating_add(u64::try_from(ch.payload.len() - 10).unwrap_or(0));
                }
                let fl = ch.payload.first().copied().unwrap_or(0);
                if (fl & 0x02) != 0 {
                    facts.flags |= flag::ANIMATED;
                }
                if (fl & 0x04) != 0 {
                    facts.flags |= flag::XMP;
                }
                if (fl & 0x10) != 0 {
                    facts.flags |= flag::HAS_ALPHA;
                }
                if (fl & 0x20) != 0 {
                    facts.flags |= flag::ICC_PROFILE;
                }
                let cw = ch.payload.get(4..7).and_then(u24_le).unwrap_or(0).saturating_add(1);
                let ch_h = ch.payload.get(7..10).and_then(u24_le).unwrap_or(0).saturating_add(1);
                check_dims(cw, ch_h, limits)?;
                canvas = Some((cw, ch_h));
            }
            b"ANIM" => {
                facts.flags |= flag::ANIMATED;
                if ch.payload.len() > 6 {
                    facts.unaccounted = facts
                        .unaccounted
                        .saturating_add(u64::try_from(ch.payload.len() - 6).unwrap_or(0));
                }
            }
            b"ANMF" => {
                if anmf_count < MAX_FRAMES {
                    anmf_count += 1;
                }
                if anmf_count > 1 {
                    facts.flags |= flag::ANIMATED;
                }
                if let Some(fp) = inspect_anmf(ch.payload, anmf_count == 1, &mut facts, limits)?
                    && frame.is_none()
                {
                    frame = Some(fp);
                }
            }
            b"ALPH" => {
                validate_alph_header(ch.payload)?;
                saw_alph = true;
                facts.flags |= flag::HAS_ALPHA;
            }
            b"VP8L" if frame.is_none() => {
                let (w, h, a) = parse_vp8l_header(ch.payload)?;
                check_dims(w, h, limits)?;
                if a {
                    facts.flags |= flag::HAS_ALPHA;
                }
                frame = Some(FramePayload {
                    kind: FrameKind::Vp8l,
                    data: ch.payload,
                    x: 0,
                    y: 0,
                    w,
                    h,
                    has_alph: saw_alph,
                });
            }
            b"VP8 " if frame.is_none() => {
                let (w, h) = parse_vp8_header(ch.payload)?;
                check_dims(w, h, limits)?;
                frame = Some(FramePayload {
                    kind: FrameKind::Vp8,
                    data: ch.payload,
                    x: 0,
                    y: 0,
                    w,
                    h,
                    has_alph: saw_alph,
                });
            }
            b"ICCP" | b"XMP " | b"EXIF" => record_meta(&mut facts, ch),
            _ => add_unknown(&mut facts, ch),
        }
    }

    let fp = frame.ok_or_else(|| bad("missing VP8L/VP8 image chunk"))?;
    let (out_w, out_h) = canvas.unwrap_or((fp.w, fp.h));
    check_dims(out_w, out_h, limits)?;
    facts.width = out_w;
    facts.height = out_h;
    if anmf_count > 0 {
        facts.frames = anmf_count;
    }
    if canvas.is_some() && anmf_count == 0 && (fp.w != out_w || fp.h != out_h) {
        facts.flags |= flag::DAMAGED;
    }
    if !want_pixels {
        return Ok(Raw { facts, pixels: None });
    }
    match fp.kind {
        FrameKind::Vp8 => Err(DecodeError::Unsupported(
            "WebP: lossy VP8 pixel decoding is not yet available (RFC 6386 tables pending)".into(),
        )),
        FrameKind::Vp8l => {
            let body = fp.data.get(5..).unwrap_or(&[]);
            let mut br = BitReader::new(body);
            let (pixels, damaged) = decode_vp8l_image(&mut br, fp.w, fp.h, true, limits)?;
            if damaged {
                facts.flags |= flag::DAMAGED;
            }
            let _ = fp.has_alph;
            let ds =
                emit_canvas(out_w, out_h, fp.x, fp.y, fp.w, fp.h, &pixels, &mut facts, limits)?;
            Ok(Raw { facts, pixels: Some(ds) })
        }
    }
}

#[allow(clippy::too_many_arguments, reason = "canvas placement helper keeps decode concise")]
fn emit_canvas(
    canvas_w: u32,
    canvas_h: u32,
    fx: u32,
    fy: u32,
    fw: u32,
    fh: u32,
    frame: &[u32],
    facts: &mut Facts,
    limits: &Limits,
) -> Result<(u32, u32, Vec<u8>), DecodeError> {
    let cw = to_usize(canvas_w);
    let ch = to_usize(canvas_h);
    let ox = to_usize(fx);
    let oy = to_usize(fy);
    let w = to_usize(fw);
    let h = to_usize(fh);
    if ox.saturating_add(w) > cw || oy.saturating_add(h) > ch {
        facts.flags |= flag::DAMAGED;
    }
    let mut ds = Downscaler::new(canvas_w, canvas_h, limits.max_out_side)?;
    let mut row = vec![0u8; cw.checked_mul(4).ok_or_else(|| bad("row overflow"))?];
    for y in 0..ch {
        if y >= oy && y < oy.saturating_add(h) {
            row.fill(0);
            let sy = y - oy;
            let src_start = sy.saturating_mul(w);
            let max_cols = cw.saturating_sub(ox).min(w);
            for x in 0..max_cols {
                let px = frame.get(src_start.saturating_add(x)).copied().unwrap_or(0);
                let [b, g, r, a] = px.to_le_bytes();
                let dst = ox.saturating_add(x).saturating_mul(4);
                if let Some(cell) = row.get_mut(dst..dst + 4) {
                    cell.copy_from_slice(&[r, g, b, a]);
                }
            }
        } else {
            row.fill(0);
        }
        ds.push(&row);
    }
    Ok(ds.finish())
}

// ---------------------------------------------------------------------------
// LSB-first bit reader & canonical Huffman prefix codes (VP8L / RFC 9649)
// ---------------------------------------------------------------------------

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    val: u64,
    nbits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, val: 0, nbits: 0 }
    }

    fn fill(&mut self) {
        while self.nbits <= 56 {
            let Some(&b) = self.data.get(self.pos) else {
                break;
            };
            self.val |= u64::from(b) << self.nbits;
            self.nbits += 8;
            self.pos += 1;
        }
    }

    fn peek(&mut self, n: u32) -> u32 {
        if self.nbits < n {
            self.fill();
        }
        let mask = (1u64 << n) - 1;
        u32::try_from(self.val & mask).unwrap_or(0)
    }

    fn drop_bits(&mut self, n: u32) -> Result<(), DecodeError> {
        if n > self.nbits {
            return Err(bad("unexpected end of VP8L bitstream"));
        }
        self.val >>= n;
        self.nbits -= n;
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, DecodeError> {
        if n == 0 {
            return Ok(0);
        }
        if self.nbits < n {
            self.fill();
        }
        if self.nbits < n {
            return Err(bad("unexpected end of VP8L bitstream"));
        }
        let mask = (1u64 << n) - 1;
        let out = u32::try_from(self.val & mask).unwrap_or(0);
        self.val >>= n;
        self.nbits -= n;
        Ok(out)
    }
}

enum PrefixCode {
    Single(u32),
    Table { primary: Vec<u32>, secondary: Vec<u32> },
}

impl PrefixCode {
    fn from_lengths(lengths: &[u8]) -> Result<Self, DecodeError> {
        let mut counts = [0u32; MAX_HUFF_BITS + 1];
        let mut max_len = 0usize;
        let mut nonzero = 0u32;
        let mut last_sym = 0u32;
        for (i, &l) in lengths.iter().enumerate() {
            let lu = usize::from(l);
            if lu > MAX_HUFF_BITS {
                return Err(bad("Huffman code length exceeds 15"));
            }
            if lu > 0 {
                if let Some(slot) = counts.get_mut(lu) {
                    *slot += 1;
                }
                max_len = max_len.max(lu);
                nonzero += 1;
                last_sym = u32::try_from(i).unwrap_or(0);
            }
        }
        if nonzero == 0 {
            return Err(bad("empty Huffman table"));
        }
        if nonzero == 1 {
            return Ok(Self::Single(last_sym));
        }
        let mut next_code = [0u32; MAX_HUFF_BITS + 1];
        let mut code = 0u32;
        for bits in 1..=max_len {
            let prev = counts.get(bits - 1).copied().unwrap_or(0);
            code = (code + prev) << 1;
            if let Some(slot) = next_code.get_mut(bits) {
                *slot = code;
            }
        }
        let final_c = code.saturating_add(counts.get(max_len).copied().unwrap_or(0));
        if final_c > (1u32 << max_len) {
            return Err(bad("oversubscribed Huffman table"));
        }

        let mut primary = vec![INVALID_ENTRY; PRIMARY_SIZE];
        let mut secondary: Vec<u32> = Vec::new();
        let mut sec_offset = vec![0usize; PRIMARY_SIZE];
        let mut sec_bits = vec![0u8; PRIMARY_SIZE];

        // First pass: measure max overflow length per primary bucket.
        let mut codes_saved: Vec<(u32, u8, u32)> = Vec::new();
        for (sym_i, &l) in lengths.iter().enumerate() {
            if l == 0 {
                continue;
            }
            let lu = usize::from(l);
            let sym = u32::try_from(sym_i).unwrap_or(0);
            let Some(slot) = next_code.get_mut(lu) else {
                continue;
            };
            let c = *slot;
            *slot += 1;
            let rev = c.reverse_bits() >> (32 - u32::from(l));
            if lu > PRIMARY_BITS {
                let bucket = to_usize(rev & u32::try_from(PRIMARY_SIZE - 1).unwrap_or(0));
                if let Some(sb) = sec_bits.get_mut(bucket) {
                    *sb = (*sb).max(l - u8::try_from(PRIMARY_BITS).unwrap_or(8));
                }
            }
            codes_saved.push((sym, l, rev));
        }

        for bucket in 0..PRIMARY_SIZE {
            let sb = sec_bits.get(bucket).copied().unwrap_or(0);
            if sb > 0 {
                let off = secondary.len();
                let sz = 1usize << usize::from(sb);
                secondary.resize(off + sz, INVALID_ENTRY);
                if let Some(o) = sec_offset.get_mut(bucket) {
                    *o = off;
                }
                let entry = LINK_BIT | (u32::from(sb) << 24) | u32::try_from(off).unwrap_or(0);
                if let Some(p) = primary.get_mut(bucket) {
                    *p = entry;
                }
            }
        }

        for (sym, l, rev) in codes_saved {
            let lu = usize::from(l);
            if lu <= PRIMARY_BITS {
                let step = 1usize << lu;
                let entry = (u32::from(l) << 24) | sym;
                let mut idx = to_usize(rev);
                while idx < PRIMARY_SIZE {
                    if let Some(p) = primary.get_mut(idx) {
                        *p = entry;
                    }
                    idx += step;
                }
            } else {
                let bucket = to_usize(rev & u32::try_from(PRIMARY_SIZE - 1).unwrap_or(0));
                let sb = sec_bits.get(bucket).copied().unwrap_or(0);
                let off = sec_offset.get(bucket).copied().unwrap_or(0);
                let sub_len = lu - PRIMARY_BITS;
                let sub_size = 1usize << usize::from(sb);
                let step = 1usize << sub_len;
                let entry = (u32::from(l) << 24) | sym;
                let mut sub_idx = to_usize(rev >> PRIMARY_BITS);
                while sub_idx < sub_size {
                    if let Some(s) = secondary.get_mut(off + sub_idx) {
                        *s = entry;
                    }
                    sub_idx += step;
                }
            }
        }
        Ok(Self::Table { primary, secondary })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u32, DecodeError> {
        match self {
            Self::Single(sym) => Ok(*sym),
            Self::Table { primary, secondary } => {
                let p_bits = br.peek(u32::try_from(PRIMARY_BITS).unwrap_or(8));
                let entry = primary.get(to_usize(p_bits)).copied().unwrap_or(INVALID_ENTRY);
                if entry == INVALID_ENTRY {
                    return Err(bad("invalid Huffman code"));
                }
                if (entry & LINK_BIT) == 0 {
                    let len = entry >> 24;
                    br.drop_bits(len)?;
                    return Ok(entry & 0x00FF_FFFF);
                }
                let sb = (entry >> 24) & 0x7F;
                let off = to_usize(entry & 0x00FF_FFFF);
                let full = br.peek(u32::try_from(PRIMARY_BITS).unwrap_or(8) + sb);
                let sub_idx = to_usize(full >> PRIMARY_BITS);
                let sub = secondary.get(off + sub_idx).copied().unwrap_or(INVALID_ENTRY);
                if sub == INVALID_ENTRY {
                    return Err(bad("invalid Huffman code"));
                }
                br.drop_bits(sub >> 24)?;
                Ok(sub & 0x00FF_FFFF)
            }
        }
    }
}

fn read_prefix_code(br: &mut BitReader<'_>, alpha_size: usize) -> Result<PrefixCode, DecodeError> {
    if br.read_bits(1)? == 1 {
        let num_syms = br.read_bits(1)? + 1;
        let first_8 = br.read_bits(1)?;
        let sym0 = br.read_bits(if first_8 == 1 { 8 } else { 1 })?;
        if to_usize(sym0) >= alpha_size {
            return Err(bad("simple Huffman symbol out of range"));
        }
        if num_syms == 1 {
            return Ok(PrefixCode::Single(sym0));
        }
        let sym1 = br.read_bits(8)?;
        if to_usize(sym1) >= alpha_size {
            return Err(bad("simple Huffman symbol out of range"));
        }
        let max_s = to_usize(sym0.max(sym1)) + 1;
        let mut lens = vec![0u8; max_s];
        if let Some(s0) = lens.get_mut(to_usize(sym0)) {
            *s0 = 1;
        }
        if let Some(s1) = lens.get_mut(to_usize(sym1)) {
            *s1 = 1;
        }
        return PrefixCode::from_lengths(&lens);
    }

    let num_cl = to_usize(br.read_bits(4)? + 4);
    if num_cl > CODE_LEN_ORDER.len() {
        return Err(bad("too many code length codes"));
    }
    let mut cl_lens = [0u8; 19];
    for &idx in CODE_LEN_ORDER.iter().take(num_cl) {
        let v = u8::try_from(br.read_bits(3)?).unwrap_or(0);
        if let Some(slot) = cl_lens.get_mut(idx) {
            *slot = v;
        }
    }
    let cl_tree = PrefixCode::from_lengths(&cl_lens)?;
    let max_symbol = if br.read_bits(1)? == 0 {
        alpha_size
    } else {
        let nbits = 2 + 2 * br.read_bits(3)?;
        let ms = to_usize(br.read_bits(nbits)?) + 2;
        if ms > alpha_size {
            return Err(bad("Huffman max_symbol exceeds alphabet"));
        }
        ms
    };
    let mut lens = vec![0u8; alpha_size];
    let mut sym = 0usize;
    let mut left = max_symbol;
    let mut prev = 8u8;
    while sym < alpha_size && left > 0 {
        left -= 1;
        let cl = cl_tree.decode(br)?;
        match cl {
            0..=15 => {
                let v = u8::try_from(cl).unwrap_or(0);
                if let Some(slot) = lens.get_mut(sym) {
                    *slot = v;
                }
                sym += 1;
                if v != 0 {
                    prev = v;
                }
            }
            16 => {
                let rep = to_usize(br.read_bits(2)? + 3);
                if sym.saturating_add(rep) > alpha_size {
                    return Err(bad("Huffman repeat exceeds alphabet"));
                }
                for _ in 0..rep {
                    if let Some(slot) = lens.get_mut(sym) {
                        *slot = prev;
                    }
                    sym += 1;
                }
            }
            17 => {
                let rep = to_usize(br.read_bits(3)? + 3);
                if sym.saturating_add(rep) > alpha_size {
                    return Err(bad("Huffman zero repeat exceeds alphabet"));
                }
                sym += rep;
            }
            18 => {
                let rep = to_usize(br.read_bits(7)? + 11);
                if sym.saturating_add(rep) > alpha_size {
                    return Err(bad("Huffman zero repeat exceeds alphabet"));
                }
                sym += rep;
            }
            _ => return Err(bad("invalid code length symbol")),
        }
    }
    PrefixCode::from_lengths(&lens)
}

// ---------------------------------------------------------------------------
// VP8L transforms & image decoder
// ---------------------------------------------------------------------------

enum Transform {
    Predictor { bits: u8, width: usize, data: Vec<u32> },
    Color { bits: u8, width: usize, data: Vec<u32> },
    SubtractGreen,
    ColorIndexing { palette: Vec<u32>, width_bits: u8, orig_width: usize },
}

fn avg2(a: u32, b: u32) -> u32 {
    (a & b).wrapping_add(((a ^ b) & 0xFEFE_FEFE) >> 1)
}

fn add_argb(a: u32, b: u32) -> u32 {
    let [ab, ag, ar, aa] = a.to_le_bytes();
    let [bb, bg, br, ba] = b.to_le_bytes();
    u32::from_le_bytes([
        ab.wrapping_add(bb),
        ag.wrapping_add(bg),
        ar.wrapping_add(br),
        aa.wrapping_add(ba),
    ])
}

fn clamp_u8(v: i32) -> u8 {
    u8::try_from(v.clamp(0, 255)).unwrap_or(0)
}

fn predict_pixel(mode: u32, left: u32, top: u32, tl: u32, tr: u32) -> u32 {
    match mode {
        0 => 0xFF00_0000,
        1 => left,
        2 => top,
        3 => tr,
        4 => tl,
        5 => avg2(avg2(left, tr), top),
        6 => avg2(left, tl),
        7 => avg2(left, top),
        8 => avg2(tl, top),
        9 => avg2(top, tr),
        10 => avg2(avg2(left, tl), avg2(top, tr)),
        11 => {
            let [lb, lg, lr, la] = left.to_le_bytes();
            let [tb, tg, tr_c, ta] = top.to_le_bytes();
            let [cb, cg, cr, ca] = tl.to_le_bytes();
            let dist = |x: u8, y: u8| (i32::from(x) - i32::from(y)).abs();
            let pl = dist(tb, cb) + dist(tg, cg) + dist(tr_c, cr) + dist(ta, ca);
            let pt = dist(lb, cb) + dist(lg, cg) + dist(lr, cr) + dist(la, ca);
            if pt <= pl { top } else { left }
        }
        12 => {
            let [lb, lg, lr, la] = left.to_le_bytes();
            let [tb, tg, tr_c, ta] = top.to_le_bytes();
            let [cb, cg, cr, ca] = tl.to_le_bytes();
            let f = |a: u8, b: u8, c: u8| clamp_u8(i32::from(a) + i32::from(b) - i32::from(c));
            u32::from_le_bytes([f(lb, tb, cb), f(lg, tg, cg), f(lr, tr_c, cr), f(la, ta, ca)])
        }
        13 => {
            let [ab, ag, ar, aa] = avg2(left, top).to_le_bytes();
            let [cb, cg, cr, ca] = tl.to_le_bytes();
            let f = |a: u8, c: u8| {
                let ai = i32::from(a);
                let ci = i32::from(c);
                clamp_u8(ai + (ai - ci) / 2)
            };
            u32::from_le_bytes([f(ab, cb), f(ag, cg), f(ar, cr), f(aa, ca)])
        }
        _ => 0xFF00_0000,
    }
}

fn color_delta(t: u8, c: u8) -> u8 {
    let prod = i32::from(i8::from_le_bytes([t])) * i32::from(i8::from_le_bytes([c]));
    (prod >> 5).to_le_bytes().first().copied().unwrap_or(0)
}

fn invert_transforms(
    transforms: &[Transform],
    mut pixels: Vec<u32>,
    mut w: usize,
    h: usize,
) -> Result<(Vec<u32>, usize), DecodeError> {
    for t in transforms.iter().rev() {
        match t {
            Transform::SubtractGreen => {
                for px in &mut pixels {
                    let [b, g, r, a] = px.to_le_bytes();
                    *px = u32::from_le_bytes([b.wrapping_add(g), g, r.wrapping_add(g), a]);
                }
            }
            Transform::Color { bits, width: tw, data } => {
                let b = usize::from(*bits);
                for y in 0..h {
                    let ty = (y >> b).saturating_mul(*tw);
                    for x in 0..w {
                        let ce = data.get(ty.saturating_add(x >> b)).copied().unwrap_or(0);
                        let [g2r, g2b, r2b, _] = ce.to_le_bytes();
                        let idx = y.saturating_mul(w).saturating_add(x);
                        if let Some(px) = pixels.get_mut(idx) {
                            let [bl, g, r, a] = px.to_le_bytes();
                            let nr = r.wrapping_add(color_delta(g2r, g));
                            let nb = bl
                                .wrapping_add(color_delta(g2b, g))
                                .wrapping_add(color_delta(r2b, nr));
                            *px = u32::from_le_bytes([nb, g, nr, a]);
                        }
                    }
                }
            }
            Transform::Predictor { bits, width: tw, data } => {
                let b = usize::from(*bits);
                for y in 0..h {
                    let ty = (y >> b).saturating_mul(*tw);
                    let row_off = y.saturating_mul(w);
                    for x in 0..w {
                        let idx = row_off.saturating_add(x);
                        let pred = if x == 0 && y == 0 {
                            0xFF00_0000
                        } else if y == 0 {
                            pixels.get(idx - 1).copied().unwrap_or(0)
                        } else if x == 0 {
                            pixels.get(idx - w).copied().unwrap_or(0)
                        } else {
                            let mode_px = data.get(ty.saturating_add(x >> b)).copied().unwrap_or(0);
                            let mode = (mode_px >> 8) & 0xFF;
                            let left = pixels.get(idx - 1).copied().unwrap_or(0);
                            let top = pixels.get(idx - w).copied().unwrap_or(0);
                            let tl = pixels.get(idx - w - 1).copied().unwrap_or(0);
                            let tr = pixels.get(idx - w + 1).copied().unwrap_or(0);
                            predict_pixel(mode, left, top, tl, tr)
                        };
                        if let Some(px) = pixels.get_mut(idx) {
                            *px = add_argb(*px, pred);
                        }
                    }
                }
            }
            Transform::ColorIndexing { palette, width_bits, orig_width } => {
                let wb = usize::from(*width_bits);
                let out_len = orig_width.checked_mul(h).ok_or_else(|| bad("palette overflow"))?;
                let mut out = Vec::new();
                out.try_reserve_exact(out_len)
                    .map_err(|_| DecodeError::TooLarge("WebP: out of memory".into()))?;
                if wb == 0 {
                    for &p in &pixels {
                        let idx = to_usize((p >> 8) & 0xFF);
                        out.push(palette.get(idx).copied().unwrap_or(0));
                    }
                } else {
                    let bpp = 8usize >> wb;
                    let mask = (1u8 << bpp) - 1;
                    let ppb = 1usize << wb;
                    for y in 0..h {
                        let row_off = y.saturating_mul(w);
                        for x in 0..*orig_width {
                            let p =
                                pixels.get(row_off.saturating_add(x >> wb)).copied().unwrap_or(0);
                            let g = p.to_le_bytes().get(1).copied().unwrap_or(0);
                            let shift = (x & (ppb - 1)) * bpp;
                            let idx = usize::from((g >> shift) & mask);
                            out.push(palette.get(idx).copied().unwrap_or(0));
                        }
                    }
                }
                pixels = out;
                w = *orig_width;
            }
        }
    }
    Ok((pixels, w))
}

fn extra_code(br: &mut BitReader<'_>, sym: u32) -> Result<u32, DecodeError> {
    if sym < 4 {
        return Ok(sym + 1);
    }
    let extra = (sym - 2) >> 1;
    let offset = (2 + (sym & 1)) << extra;
    let bits = br.read_bits(extra)?;
    offset.checked_add(bits).and_then(|v| v.checked_add(1)).ok_or_else(|| bad("LZ77 overflow"))
}

fn map_distance(code: u32, width: usize) -> usize {
    if code == 0 {
        return 1;
    }
    if code > 120 {
        return to_usize(code - 120);
    }
    let v = CODE_TO_PLANE.get(to_usize(code - 1)).copied().unwrap_or(0x18);
    let yoff = i64::from(v >> 4);
    let xoff = 8 - i64::from(v & 0xF);
    let w = i64::try_from(width).unwrap_or(0);
    let d = xoff.saturating_add(yoff.saturating_mul(w));
    if d < 1 { 1 } else { usize::try_from(d).unwrap_or(1) }
}

fn cache_insert(cache: &mut [u32], bits: u32, argb: u32) {
    if bits == 0 {
        return;
    }
    let idx = to_usize(COLOR_CACHE_MULT.wrapping_mul(argb) >> (32 - bits));
    if let Some(slot) = cache.get_mut(idx) {
        *slot = argb;
    }
}

struct HuffGroup {
    trees: [PrefixCode; 5],
}

fn read_huff_group(br: &mut BitReader<'_>, cache_size: usize) -> Result<HuffGroup, DecodeError> {
    Ok(HuffGroup {
        trees: [
            read_prefix_code(br, 256 + 24 + cache_size)?,
            read_prefix_code(br, 256)?,
            read_prefix_code(br, 256)?,
            read_prefix_code(br, 256)?,
            read_prefix_code(br, 40)?,
        ],
    })
}

fn decode_vp8l_image(
    br: &mut BitReader<'_>,
    width: u32,
    height: u32,
    is_main: bool,
    limits: &Limits,
) -> Result<(Vec<u32>, bool), DecodeError> {
    check_dims(width, height, limits)?;
    let mut cur_w = to_usize(width);
    let cur_h = to_usize(height);
    let mut transforms = Vec::new();
    let mut seen_mask = 0u8;

    if is_main {
        while br.read_bits(1)? == 1 {
            if transforms.len() >= MAX_TRANSFORMS {
                return Err(bad("too many VP8L transforms"));
            }
            let kind = br.read_bits(2)?;
            let bit = 1u8 << kind;
            if (seen_mask & bit) != 0 {
                return Err(bad("duplicate VP8L transform"));
            }
            seen_mask |= bit;
            match kind {
                0 | 1 => {
                    let sbits = br.read_bits(3)? + 2;
                    let tw = u32::try_from(cur_w.div_ceil(1usize << sbits)).unwrap_or(0);
                    let th = u32::try_from(cur_h.div_ceil(1usize << sbits)).unwrap_or(0);
                    let (tdata, _) = decode_vp8l_image(br, tw, th, false, limits)?;
                    if kind == 0 {
                        if tdata.iter().any(|&p| ((p >> 8) & 0xFF) > 13) {
                            return Err(bad("invalid VP8L predictor mode"));
                        }
                        transforms.push(Transform::Predictor {
                            bits: u8::try_from(sbits).unwrap_or(2),
                            width: to_usize(tw),
                            data: tdata,
                        });
                    } else {
                        transforms.push(Transform::Color {
                            bits: u8::try_from(sbits).unwrap_or(2),
                            width: to_usize(tw),
                            data: tdata,
                        });
                    }
                }
                2 => transforms.push(Transform::SubtractGreen),
                3 => {
                    let pal_len = br.read_bits(8)? + 1;
                    let (mut palette, _) = decode_vp8l_image(br, pal_len, 1, false, limits)?;
                    for i in 1..palette.len() {
                        let prev = palette.get(i - 1).copied().unwrap_or(0);
                        if let Some(cur) = palette.get_mut(i) {
                            *cur = add_argb(*cur, prev);
                        }
                    }
                    let wb: u8 = if pal_len <= 2 {
                        3
                    } else if pal_len <= 4 {
                        2
                    } else if pal_len <= 16 {
                        1
                    } else {
                        0
                    };
                    let orig_width = cur_w;
                    cur_w = cur_w.div_ceil(1usize << usize::from(wb));
                    transforms.push(Transform::ColorIndexing {
                        palette,
                        width_bits: wb,
                        orig_width,
                    });
                }
                _ => return Err(bad("invalid VP8L transform kind")),
            }
        }
    }

    let cache_bits = if br.read_bits(1)? == 1 {
        let b = br.read_bits(4)?;
        if !(1..=11).contains(&b) {
            return Err(bad("invalid VP8L color cache bits"));
        }
        b
    } else {
        0
    };
    let cache_size = if cache_bits > 0 { 1usize << cache_bits } else { 0 };
    let mut cache = vec![0u32; cache_size];

    let (huff_bits, meta_w, meta_data) = if is_main && br.read_bits(1)? == 1 {
        let hb = br.read_bits(3)? + 2;
        let mw = u32::try_from(cur_w.div_ceil(1usize << hb)).unwrap_or(0);
        let mh = u32::try_from(cur_h.div_ceil(1usize << hb)).unwrap_or(0);
        let (md, _) = decode_vp8l_image(br, mw, mh, false, limits)?;
        (hb, to_usize(mw), md)
    } else {
        (0, 0, Vec::new())
    };
    let num_groups = if meta_data.is_empty() {
        1usize
    } else {
        let max_g = meta_data.iter().map(|&p| to_usize((p >> 8) & 0xFFFF)).max().unwrap_or(0);
        max_g.saturating_add(1)
    };
    if num_groups > MAX_HUFF_GROUPS {
        return Err(DecodeError::TooLarge("WebP: too many Huffman groups".into()));
    }
    let mut groups = Vec::new();
    groups
        .try_reserve_exact(num_groups)
        .map_err(|_| DecodeError::TooLarge("WebP: out of memory".into()))?;
    for _ in 0..num_groups {
        groups.push(read_huff_group(br, cache_size)?);
    }

    let total = cur_w.checked_mul(cur_h).ok_or_else(|| bad("pixel count overflow"))?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(total)
        .map_err(|_| DecodeError::TooLarge("WebP: out of memory".into()))?;
    let mut damaged = false;
    let mut pos = 0usize;
    while pos < total {
        let gidx = if meta_data.is_empty() {
            0
        } else {
            let x = pos % cur_w;
            let y = pos / cur_w;
            let m = meta_data
                .get((y >> huff_bits).saturating_mul(meta_w).saturating_add(x >> huff_bits))
                .copied()
                .unwrap_or(0);
            to_usize((m >> 8) & 0xFFFF)
        };
        let Some(grp) = groups.get(gidx) else {
            damaged = true;
            break;
        };
        let [t_g, t_r, t_b, t_a, t_d] = &grp.trees;
        let sym = match t_g.decode(br) {
            Ok(s) => s,
            Err(_) if pos > 0 => {
                damaged = true;
                break;
            }
            Err(e) => return Err(e),
        };
        if sym < 256 {
            let g = u8::try_from(sym).unwrap_or(0);
            let (Ok(rv), Ok(bv), Ok(av)) = (t_r.decode(br), t_b.decode(br), t_a.decode(br)) else {
                if pos > 0 {
                    damaged = true;
                    break;
                }
                return Err(bad("unexpected end of VP8L bitstream"));
            };
            let r = u8::try_from(rv).unwrap_or(0);
            let b = u8::try_from(bv).unwrap_or(0);
            let a = u8::try_from(av).unwrap_or(0);
            let px = u32::from_le_bytes([b, g, r, a]);
            pixels.push(px);
            cache_insert(&mut cache, cache_bits, px);
            pos += 1;
        } else if sym < 280 {
            let len = to_usize(extra_code(br, sym - 256)?);
            let dsym = t_d.decode(br)?;
            let dcode = extra_code(br, dsym)?;
            let dist = map_distance(dcode, cur_w);
            if dist == 0 || dist > pos {
                return Err(bad("LZ77 distance before start of image"));
            }
            let copy_len = if pos.saturating_add(len) > total {
                damaged = true;
                total - pos
            } else {
                len
            };
            for _ in 0..copy_len {
                let px = pixels.get(pos - dist).copied().unwrap_or(0);
                pixels.push(px);
                cache_insert(&mut cache, cache_bits, px);
                pos += 1;
            }
        } else {
            let cidx = to_usize(sym - 280);
            let Some(&px) = cache.get(cidx) else {
                return Err(bad("color cache index out of range"));
            };
            pixels.push(px);
            cache_insert(&mut cache, cache_bits, px);
            pos += 1;
        }
    }
    pixels.resize(total, 0);
    let (out, _) = invert_transforms(&transforms, pixels, cur_w, cur_h)?;
    Ok((out, damaged))
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, reason = "test-only bit writer and fixture builders")]
mod tests {
    use super::*;
    use crate::exif::tests::{V, build as build_exif};

    struct BitWriter {
        out: Vec<u8>,
        acc: u64,
        nbits: u32,
    }

    impl BitWriter {
        fn new() -> Self {
            Self { out: Vec::new(), acc: 0, nbits: 0 }
        }
        fn write(&mut self, val: u32, n: u32) {
            self.acc |= u64::from(val & ((1u32 << n) - 1)) << self.nbits;
            self.nbits += n;
            while self.nbits >= 8 {
                self.out.push((self.acc & 0xFF) as u8);
                self.acc >>= 8;
                self.nbits -= 8;
            }
        }
        fn finish(mut self) -> Vec<u8> {
            if self.nbits > 0 {
                self.out.push((self.acc & 0xFF) as u8);
            }
            self.out
        }
    }

    fn write_simple1(bw: &mut BitWriter, sym: u8) {
        bw.write(1, 1); // simple
        bw.write(0, 1); // 1 symbol
        bw.write(1, 1); // 8-bit symbol
        bw.write(u32::from(sym), 8);
    }

    fn write_simple2(bw: &mut BitWriter, s0: u8, s1: u8) {
        bw.write(1, 1); // simple
        bw.write(1, 1); // 2 symbols
        bw.write(1, 1); // 8-bit first symbol
        bw.write(u32::from(s0), 8);
        bw.write(u32::from(s1), 8);
    }

    fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(tag);
        out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for c in chunks {
            body.extend_from_slice(c);
        }
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn vp8l_header(w: u32, h: u32, alpha: bool) -> Vec<u8> {
        let bits = (w - 1) | ((h - 1) << 14) | (u32::from(alpha) << 28);
        let mut v = vec![0x2F];
        v.extend_from_slice(&bits.to_le_bytes());
        v
    }

    fn make_solid_vp8l(w: u32, h: u32, rgba: [u8; 4], sub_green: bool) -> Vec<u8> {
        let mut bw = BitWriter::new();
        if sub_green {
            bw.write(1, 1); // has transform
            bw.write(2, 2); // subtract green
        }
        bw.write(0, 1); // no more transforms
        bw.write(0, 1); // no color cache
        bw.write(0, 1); // no meta huffman
        let [r, g, b, a] = if sub_green {
            [rgba[0].wrapping_sub(rgba[1]), rgba[1], rgba[2].wrapping_sub(rgba[1]), rgba[3]]
        } else {
            rgba
        };
        write_simple1(&mut bw, g);
        write_simple1(&mut bw, r);
        write_simple1(&mut bw, b);
        write_simple1(&mut bw, a);
        write_simple1(&mut bw, 0);
        let mut data = vp8l_header(w, h, rgba[3] < 255);
        data.extend_from_slice(&bw.finish());
        data
    }

    fn vp8x(w: u32, h: u32, flags: u8) -> Vec<u8> {
        let mut p = vec![flags, 0, 0, 0];
        let cw = w - 1;
        let ch = h - 1;
        p.extend_from_slice(&[cw as u8, (cw >> 8) as u8, (cw >> 16) as u8]);
        p.extend_from_slice(&[ch as u8, (ch >> 8) as u8, (ch >> 16) as u8]);
        p
    }

    fn lim() -> Limits {
        Limits::default()
    }

    #[test]
    fn sniff_matches_riff_webp() {
        assert!(looks_like_webp(b"RIFF\x04\x00\x00\x00WEBP"));
        assert!(!looks_like_webp(b"RIFF\x04\x00\x00\x00WAVE"));
        assert!(!looks_like_webp(b"RIFF\x04"));
    }

    #[test]
    fn vp8l_solid_and_subtract_green() {
        let file = riff(&[chunk(b"VP8L", &make_solid_vp8l(2, 2, [20, 100, 200, 180], true))]);
        let r = decode(&file, &lim(), true).unwrap();
        assert_eq!((r.facts.width, r.facts.height), (2, 2));
        assert!(r.facts.has(flag::HAS_ALPHA));
        let (w, h, px) = r.pixels.unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(px, [20, 100, 200, 180].repeat(4));
    }

    #[test]
    fn vp8l_two_symbol_palette_roundtrip() {
        let mut bw = BitWriter::new();
        bw.write(1, 1); // transform
        bw.write(3, 2); // color indexing
        bw.write(1, 8); // 2 colors (pal_len - 1 = 1)
        // Palette subimage (2x1): no cache, simple1(G=0) etc. Wait: use simple2 on R and G!
        // Store color 0 = (R=10,G=0,B=0,A=255), delta color 1 = (R=20,G=0,B=0,A=0) => (30,0,0,255)
        bw.write(0, 1); // palette no cache
        write_simple1(&mut bw, 0); // G = 0
        write_simple2(&mut bw, 10, 20); // R (canonical: 10->0, 20->1)
        write_simple1(&mut bw, 0); // B = 0
        write_simple2(&mut bw, 0, 255); // A (canonical: 0->0, 255->1)
        write_simple1(&mut bw, 0); // dist
        bw.write(0, 1); // px0 R = 10
        bw.write(1, 1); // px0 A = 255 -> (10,0,0,255)
        bw.write(1, 1); // px1 R = 20
        bw.write(0, 1); // px1 A = 0 -> delta (20,0,0,0) => (30,0,0,255)
        // End transforms
        bw.write(0, 1);
        bw.write(0, 1); // no cache
        bw.write(0, 1); // no meta
        // Packed width for 4x1 with 2 colors (width_bits=3): 1 pixel. G holds bits 0b0010 (px1=1).
        write_simple1(&mut bw, 0b0010);
        write_simple1(&mut bw, 0);
        write_simple1(&mut bw, 0);
        write_simple1(&mut bw, 255);
        write_simple1(&mut bw, 0);
        let mut data = vp8l_header(4, 1, false);
        data.extend_from_slice(&bw.finish());
        let r = decode(&riff(&[chunk(b"VP8L", &data)]), &lim(), true).unwrap();
        let (_, _, px) = r.pixels.unwrap();
        assert_eq!(&px[0..4], &[10, 0, 0, 255]);
        assert_eq!(&px[4..8], &[30, 0, 0, 255]);
        assert_eq!(&px[8..12], &[10, 0, 0, 255]);
        assert_eq!(&px[12..16], &[10, 0, 0, 255]);
    }

    #[test]
    fn vp8x_metadata_exif_unknown_and_trailing_accounting() {
        let tiff = build_exif(
            &[(0x0112, V::Short(6)), (0x010F, V::Ascii("Cam"))],
            &[],
            &[
                (1, V::Ascii("N")),
                (2, V::Rationals(&[(55, 1), (0, 1), (0, 1)])),
                (3, V::Ascii("E")),
                (4, V::Rationals(&[(37, 1), (0, 1), (0, 1)])),
            ],
            false,
        );
        let mut exif_payload = b"Exif\0\0".to_vec();
        exif_payload.extend_from_slice(&tiff);
        let mut file = riff(&[
            chunk(b"VP8X", &vp8x(2, 2, 0x2C)),
            chunk(b"ICCP", &[1, 2, 3]),
            chunk(b"XMP ", b"<x/>"),
            chunk(b"EXIF", &exif_payload),
            chunk(b"JUNK", b"ab"),
            chunk(b"VP8L", &make_solid_vp8l(2, 2, [1, 2, 3, 255], false)),
        ]);
        file.extend_from_slice(b"TAIL!");
        let r = decode(&file, &lim(), false).unwrap();
        assert!(r.facts.has(flag::ICC_PROFILE | flag::XMP));
        assert_eq!(r.facts.metadata_bytes, 3 + 4 + u64::try_from(exif_payload.len()).unwrap());
        assert_eq!(r.facts.unaccounted, 10);
        assert_eq!(r.facts.trailing, 5);
        let ex = r.facts.exif.unwrap();
        assert_eq!(ex.orientation, 6);
        assert!(ex.gps && ex.has_position);
    }

    #[test]
    fn animated_anmf_composites_first_frame() {
        let f1 = {
            let mut p = vec![1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 2]; // x=2,y=2,w=1,h=1
            p.extend_from_slice(&chunk(b"VP8L", &make_solid_vp8l(1, 1, [9, 8, 7, 255], false)));
            p
        };
        let f2 = vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 2];
        let file = riff(&[
            chunk(b"VP8X", &vp8x(4, 4, 0x02)),
            chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]),
            chunk(b"ANMF", &f1),
            chunk(b"ANMF", &f2),
        ]);
        let r = decode(&file, &lim(), true).unwrap();
        assert!(r.facts.has(flag::ANIMATED));
        assert_eq!(r.facts.frames, 2);
        let (w, h, px) = r.pixels.unwrap();
        assert_eq!((w, h), (4, 4));
        assert_eq!(&px[0..4], &[0, 0, 0, 0]);
        let at = (2 * 4 + 2) * 4;
        assert_eq!(&px[at..at + 4], &[9, 8, 7, 255]);
    }

    #[test]
    fn vp8_lossy_inspect_succeeds_and_decode_returns_unsupported() {
        let mut vp8 = vec![0x00, 0x00, 0x00, 0x9D, 0x01, 0x2A];
        vp8.extend_from_slice(&16u16.to_le_bytes());
        vp8.extend_from_slice(&12u16.to_le_bytes());
        let file = riff(&[chunk(b"VP8 ", &vp8)]);
        let insp = decode(&file, &lim(), false).unwrap();
        assert_eq!((insp.facts.width, insp.facts.height), (16, 12));
        assert!(matches!(decode(&file, &lim(), true), Err(DecodeError::Unsupported(_))));
    }

    #[test]
    fn vp8l_lz77_cache_transforms_and_secondary_huffman() {
        assert_eq!(map_distance(1, 8), 8); // (0, 1) = top
        assert_eq!(map_distance(2, 8), 1); // (1, 0) = left
        assert_eq!(map_distance(3, 8), 9); // (1, 1) = top-left
        assert_eq!(map_distance(4, 8), 7); // (-1, 1) = top-right
        assert_eq!(map_distance(121, 8), 1); // >120 linear
        assert_eq!(predict_pixel(11, 0xFF00_000A, 0xFF00_0064, 0xFF00_000A, 0), 0xFF00_0064);
        assert_eq!(predict_pixel(12, 0xFF00_00C8, 0xFF00_00C8, 0xFF00_0000, 0), 0xFF00_00FF);
        assert_eq!(avg2(0xFFFF_0100, 0xFFFF_02FE), 0xFFFF_017F);
        let px = u32::from_le_bytes([30, 20, 10, 255]);
        let hash = COLOR_CACHE_MULT.wrapping_mul(px) >> 31;
        let mut cache = [0u32; 2];
        cache_insert(&mut cache, 1, px);
        assert_eq!(cache[usize::try_from(hash).unwrap()], px);
        // Verify secondary Huffman lookup (code length 10 > PRIMARY_BITS=8).
        let mut lens = vec![0u8; 11];
        for (i, l) in lens.iter_mut().enumerate().take(9) {
            *l = u8::try_from(i + 1).unwrap();
        }
        lens[9] = 10;
        lens[10] = 10;
        let tree = PrefixCode::from_lengths(&lens).unwrap();
        // Canonical code for sym 9: 0b1111_1111_10 (MSB), LSB-first = 0b01_1111_1111 = 0x1FF.
        let mut br = BitReader::new(&[0xFF, 0x01]);
        assert_eq!(tree.decode(&mut br).unwrap(), 9);
        // Canonical code for sym 10: 0b1111_1111_11 (MSB), LSB-first = 0x3FF.
        let mut br2 = BitReader::new(&[0xFF, 0x03]);
        assert_eq!(tree.decode(&mut br2).unwrap(), 10);
    }

    #[test]
    fn limits_and_hostile_inputs_never_panic() {
        let flood = riff(&[chunk(b"VP8X", &vp8x(30_000, 30_000, 0))]);
        assert!(matches!(decode(&flood, &lim(), false), Err(DecodeError::TooLarge(_))));
        let valid = riff(&[chunk(b"VP8L", &make_solid_vp8l(2, 2, [5, 6, 7, 255], false))]);
        for cut in 0..=valid.len() {
            let _ = decode(&valid[..cut], &lim(), true);
        }
    }
}
