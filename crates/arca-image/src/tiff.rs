//! TIFF 6.0 decoder (LE/BE, strips and tiles). Supports uncompressed, PackBits, Deflate (zlib or
//! raw), and MSB-first LZW (Predictor 1/2). Decodes page 0, counts all pages, and surfaces
//! Orientation/XMP/ICC/EXIF/GPS metadata in `Facts` without emitting metadata as pixels.

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

use crate::bytes::to_usize;
use crate::scale::Downscaler;
use crate::{DecodeError, Facts, ImageFormat, Limits, Raw, exif, flag};

const MAX_IFDS: usize = 64;
const MAX_ENTRIES: usize = 1024;
const MAX_SPANS: usize = 16_384;
const MAX_CHUNKS: usize = 65_536;
const MAX_SPP: usize = 16;
const MAX_STRIP_BYTES: usize = 128 << 20;
const INIT_ALLOC_CAP: usize = 1 << 20;
const LZW_CLEAR: u16 = 256;
const LZW_EOI: u16 = 257;
const LZW_MAX_CODES: usize = 4096;

const TAG_SUBFILE: u16 = 254;
const TAG_WIDTH: u16 = 256;
const TAG_LENGTH: u16 = 257;
const TAG_BPS: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_FILL_ORDER: u16 = 266;
const TAG_DESC: u16 = 270;
const TAG_MAKE: u16 = 271;
const TAG_MODEL: u16 = 272;
const TAG_STRIP_OFFS: u16 = 273;
const TAG_SPP: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_COUNTS: u16 = 279;
const TAG_PLANAR: u16 = 284;
const TAG_SOFTWARE: u16 = 305;
const TAG_DATETIME: u16 = 306;
const TAG_ARTIST: u16 = 315;
const TAG_HOST: u16 = 316;
const TAG_PREDICTOR: u16 = 317;
const TAG_COLOR_MAP: u16 = 320;
const TAG_TILE_W: u16 = 322;
const TAG_TILE_H: u16 = 323;
const TAG_TILE_OFFS: u16 = 324;
const TAG_TILE_COUNTS: u16 = 325;
const TAG_EXTRA_SAMPLES: u16 = 338;
const TAG_XMP: u16 = 700;
const TAG_COPYRIGHT: u16 = 33432;
const TAG_EXIF_IFD: u16 = 34665;
const TAG_ICC: u16 = 34675;
const TAG_GPS_IFD: u16 = 34853;

fn bad(m: &str) -> DecodeError {
    DecodeError::Malformed(format!("TIFF: {m}"))
}
fn unsup(m: &str) -> DecodeError {
    DecodeError::Unsupported(format!("TIFF: {m}"))
}
fn large(m: &str) -> DecodeError {
    DecodeError::TooLarge(format!("TIFF: {m}"))
}

/// Whether `data` starts with a classic TIFF 6.0 header (`II*\0` or `MM\0*`).
pub(crate) fn looks_like_tiff(data: &[u8]) -> bool {
    data.starts_with(b"II\x2A\x00") || data.starts_with(b"MM\x00\x2A")
}

#[derive(Debug, Clone, Copy)]
struct Order {
    little: bool,
}

impl Order {
    fn parse(data: &[u8]) -> Result<Self, DecodeError> {
        match data.get(..4) {
            Some(b"II\x2A\x00") => Ok(Self { little: true }),
            Some(b"MM\x00\x2A") => Ok(Self { little: false }),
            _ => Err(bad("invalid byte order or magic")),
        }
    }
    fn u16(self, d: &[u8], at: usize) -> Option<u16> {
        let b = d.get(at..at.checked_add(2)?)?;
        let p = [*b.first()?, *b.get(1)?];
        Some(if self.little { u16::from_le_bytes(p) } else { u16::from_be_bytes(p) })
    }
    fn u32(self, d: &[u8], at: usize) -> Option<u32> {
        let b = d.get(at..at.checked_add(4)?)?;
        let q = [*b.first()?, *b.get(1)?, *b.get(2)?, *b.get(3)?];
        Some(if self.little { u32::from_le_bytes(q) } else { u32::from_be_bytes(q) })
    }
    fn put_u16(self, dst: &mut [u8], val: u16) {
        let [b0, b1] = if self.little { val.to_le_bytes() } else { val.to_be_bytes() };
        if let [d0, d1, ..] = dst {
            *d0 = b0;
            *d1 = b1;
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    tag: u16,
    typ: u16,
    count: usize,
    size: usize,
    at: usize,
    inline: bool,
}

fn type_size(typ: u16) -> usize {
    match typ {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 | 16..=18 => 8,
        _ => 0,
    }
}

struct Ifd {
    entries: Vec<Entry>,
    next: usize,
    table_end: usize,
    truncated: bool,
}

fn parse_ifd(data: &[u8], o: Order, off: usize) -> Result<Ifd, DecodeError> {
    if off < 8 || off >= data.len() {
        return Err(bad("IFD offset out of bounds"));
    }
    let raw_n = usize::from(o.u16(data, off).ok_or_else(|| bad("truncated IFD count"))?);
    let count = raw_n.min(MAX_ENTRIES);
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let eo = off.checked_add(2 + i * 12).ok_or_else(|| bad("IFD offset overflow"))?;
        let (Some(tag), Some(typ), Some(rn)) =
            (o.u16(data, eo), o.u16(data, eo + 2), o.u32(data, eo + 4))
        else {
            return Ok(Ifd { entries, next: 0, table_end: eo.min(data.len()), truncated: true });
        };
        let n = to_usize(rn);
        let Some(size) = type_size(typ).checked_mul(n) else {
            continue;
        };
        let inline = size <= 4;
        let at = if inline {
            eo + 8
        } else {
            match o.u32(data, eo + 8) {
                Some(p) => to_usize(p),
                None => continue,
            }
        };
        if at.checked_add(size).is_some_and(|end| end <= data.len()) {
            entries.push(Entry { tag, typ, count: n, size, at, inline });
        }
    }
    let next_off = off.saturating_add(2).saturating_add(raw_n.saturating_mul(12));
    let next = o.u32(data, next_off).map_or(0, to_usize);
    Ok(Ifd {
        entries,
        next,
        table_end: next_off.saturating_add(4).min(data.len()),
        truncated: raw_n > MAX_ENTRIES,
    })
}

fn find(entries: &[Entry], tag: u16) -> Option<&Entry> {
    entries.iter().find(|e| e.tag == tag)
}
fn read_u32(d: &[u8], o: Order, e: &Entry) -> Option<u32> {
    (e.count >= 1).then(|| match e.typ {
        3 => o.u16(d, e.at).map(u32::from),
        4 | 13 => o.u32(d, e.at),
        _ => None,
    })?
}
fn read_u32_vec(d: &[u8], o: Order, e: &Entry) -> Vec<u32> {
    let mut out = Vec::with_capacity(e.count.min(MAX_CHUNKS));
    for i in 0..e.count.min(MAX_CHUNKS) {
        let v = match e.typ {
            3 => e.at.checked_add(i * 2).and_then(|p| o.u16(d, p)).map(u32::from),
            4 | 13 => e.at.checked_add(i * 4).and_then(|p| o.u32(d, p)),
            _ => None,
        };
        match v {
            Some(x) => out.push(x),
            None => break,
        }
    }
    out
}
fn read_u16_vec(d: &[u8], o: Order, e: &Entry, cap: usize) -> Vec<u16> {
    let mut out = Vec::with_capacity(e.count.min(cap));
    for i in 0..e.count.min(cap) {
        let v = match e.typ {
            3 => e.at.checked_add(i * 2).and_then(|p| o.u16(d, p)),
            1 => e.at.checked_add(i).and_then(|p| d.get(p)).map(|&b| u16::from(b)),
            _ => None,
        };
        match v {
            Some(x) => out.push(x),
            None => break,
        }
    }
    out
}

fn push_span(spans: &mut Vec<(usize, usize)>, s: usize, e: usize, len: usize) {
    let end = e.min(len);
    if spans.len() < MAX_SPANS && s < end {
        spans.push((s, end));
    }
}
fn is_meta_tag(tag: u16) -> bool {
    matches!(
        tag,
        TAG_DESC
            | TAG_MAKE
            | TAG_MODEL
            | TAG_SOFTWARE
            | TAG_DATETIME
            | TAG_ARTIST
            | TAG_HOST
            | TAG_XMP
            | TAG_COPYRIGHT
            | TAG_ICC
            | 0x9C9B..=0x9C9F
    )
}
fn account_ifd(d: &[u8], o: Order, ifd: &Ifd, spans: &mut Vec<(usize, usize)>, facts: &mut Facts) {
    for e in &ifd.entries {
        if !e.inline {
            push_span(spans, e.at, e.at.saturating_add(e.size), d.len());
        }
        if e.tag == TAG_XMP {
            facts.flags |= flag::XMP;
        }
        if e.tag == TAG_ICC {
            facts.flags |= flag::ICC_PROFILE;
        }
        if is_meta_tag(e.tag) {
            facts.metadata_bytes =
                facts.metadata_bytes.saturating_add(u64::try_from(e.size).unwrap_or(0));
        }
        if matches!(e.tag, TAG_EXIF_IFD | TAG_GPS_IFD)
            && let Some(sub_off) = read_u32(d, o, e).map(to_usize)
            && let Ok(sub) = parse_ifd(d, o, sub_off)
        {
            push_span(spans, sub_off, sub.table_end, d.len());
            facts.metadata_bytes = facts
                .metadata_bytes
                .saturating_add(u64::try_from(sub.table_end.saturating_sub(sub_off)).unwrap_or(0));
            for se in &sub.entries {
                if !se.inline {
                    push_span(spans, se.at, se.at.saturating_add(se.size), d.len());
                    facts.metadata_bytes =
                        facts.metadata_bytes.saturating_add(u64::try_from(se.size).unwrap_or(0));
                }
            }
        }
    }
}
fn record_chunks(
    d: &[u8],
    o: Order,
    entries: &[Entry],
    ot: u16,
    ct: u16,
    spans: &mut Vec<(usize, usize)>,
) {
    if let (Some(oe), Some(ce)) = (find(entries, ot), find(entries, ct)) {
        for (off, cnt) in read_u32_vec(d, o, oe).iter().zip(read_u32_vec(d, o, ce).iter()) {
            let s = to_usize(*off);
            push_span(spans, s, s.saturating_add(to_usize(*cnt)), d.len());
        }
    }
}
fn finalize_spans(spans: &mut [(usize, usize)], len: usize, facts: &mut Facts) {
    spans.sort_unstable();
    let (mut cur_end, mut gap) = (0usize, 0u64);
    for &(s, e) in spans.iter() {
        if s > cur_end {
            gap = gap.saturating_add(u64::try_from(s - cur_end).unwrap_or(0));
        }
        if e > cur_end {
            cur_end = e;
        }
    }
    facts.unaccounted = gap;
    facts.trailing = u64::try_from(len.saturating_sub(cur_end)).unwrap_or(0);
}

#[derive(Clone, Copy)]
enum Alpha {
    None,
    Straight,
    Assoc,
}

struct Spec {
    w: u32,
    h: u32,
    spp: usize,
    bps: usize,
    comp: u32,
    photo: u32,
    pred: u32,
    lsb: bool,
    alpha: Alpha,
    row_bytes: usize,
    palette: Vec<[u8; 3]>,
}

fn parse_palette(
    d: &[u8],
    o: Order,
    entries: &[Entry],
    bps: usize,
) -> Result<Vec<[u8; 3]>, DecodeError> {
    let n = 1usize.checked_shl(u32::try_from(bps).unwrap_or(0)).unwrap_or(0);
    if n == 0 || n > 256 {
        return Err(unsup("palette depth not supported"));
    }
    let e = find(entries, TAG_COLOR_MAP).ok_or_else(|| bad("palette missing ColorMap"))?;
    let raw = read_u16_vec(d, o, e, n * 3);
    if raw.len() < n * 3 {
        return Err(bad("ColorMap too short"));
    }
    Ok((0..n)
        .map(|i| {
            [
                u8::try_from(raw.get(i).copied().unwrap_or(0) >> 8).unwrap_or(0),
                u8::try_from(raw.get(n + i).copied().unwrap_or(0) >> 8).unwrap_or(0),
                u8::try_from(raw.get(n * 2 + i).copied().unwrap_or(0) >> 8).unwrap_or(0),
            ]
        })
        .collect())
}

fn build_spec(d: &[u8], o: Order, entries: &[Entry], limits: &Limits) -> Result<Spec, DecodeError> {
    let get = |t: u16| find(entries, t).and_then(|e| read_u32(d, o, e));
    let w = get(TAG_WIDTH).ok_or_else(|| bad("missing ImageWidth"))?;
    let h = get(TAG_LENGTH).ok_or_else(|| bad("missing ImageLength"))?;
    if w == 0 || h == 0 {
        return Err(bad("zero dimensions"));
    }
    if w > limits.max_side || h > limits.max_side {
        return Err(large("dimensions exceed limit"));
    }
    let px = u64::from(w).checked_mul(u64::from(h)).ok_or_else(|| large("pixel count overflow"))?;
    if px > limits.max_stream_pixels {
        return Err(large("pixel count exceeds limit"));
    }
    let spp = usize::try_from(get(TAG_SPP).unwrap_or(1)).unwrap_or(0);
    if spp == 0 || spp > MAX_SPP {
        return Err(unsup("unsupported SamplesPerPixel"));
    }
    let bps_v =
        find(entries, TAG_BPS).map_or_else(|| vec![1u16], |e| read_u16_vec(d, o, e, MAX_SPP));
    let bps = usize::from(bps_v.first().copied().unwrap_or(1));
    if !matches!(bps, 1 | 8 | 16) || bps_v.iter().any(|&v| usize::from(v) != bps) {
        return Err(unsup("unsupported BitsPerSample"));
    }
    if get(TAG_PLANAR).unwrap_or(1) != 1 {
        return Err(unsup("planar configuration unsupported"));
    }
    let comp = get(TAG_COMPRESSION).unwrap_or(1);
    if !matches!(comp, 1 | 5 | 8 | 32946 | 32773) {
        return Err(unsup("unsupported compression"));
    }
    let photo = get(TAG_PHOTOMETRIC).ok_or_else(|| bad("missing PhotometricInterpretation"))?;
    if !matches!(photo, 0 | 1 | 2 | 3 | 5) {
        return Err(unsup("unsupported PhotometricInterpretation"));
    }
    let pred = get(TAG_PREDICTOR).unwrap_or(1);
    if !matches!(pred, 1 | 2) {
        return Err(unsup("unsupported Predictor"));
    }
    let lsb = get(TAG_FILL_ORDER).unwrap_or(1) == 2;
    let extra =
        find(entries, TAG_EXTRA_SAMPLES).map_or_else(Vec::new, |e| read_u16_vec(d, o, e, MAX_SPP));
    let alpha = match extra.first().copied() {
        Some(1) => Alpha::Assoc,
        Some(2) => Alpha::Straight,
        Some(_) => Alpha::None,
        None if photo == 2 && spp == 4 => Alpha::Straight,
        None => Alpha::None,
    };
    match photo {
        2 if spp < 3 => return Err(bad("RGB image needs >= 3 samples")),
        3 if spp != 1 => return Err(bad("palette image needs 1 sample")),
        5 if spp < 4 => return Err(bad("CMYK image needs >= 4 samples")),
        _ => {}
    }
    let palette = if photo == 3 { parse_palette(d, o, entries, bps)? } else { Vec::new() };
    let row_bytes = to_usize(w)
        .checked_mul(spp)
        .and_then(|v| v.checked_mul(bps))
        .ok_or_else(|| large("row stride overflow"))?
        .div_ceil(8);
    Ok(Spec { w, h, spp, bps, comp, photo, pred, lsb, alpha, row_bytes, palette })
}

fn decompress_packbits(src: &[u8], max_out: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(src.len().min(max_out).min(INIT_ALLOC_CAP));
    let mut pos = 0usize;
    while pos < src.len() && out.len() < max_out {
        let Some(&ctrl) = src.get(pos) else { break };
        pos += 1;
        if ctrl <= 127 {
            let n = usize::from(ctrl) + 1;
            let take = n.min(max_out - out.len());
            let Some(chunk) = src.get(pos..pos.saturating_add(n)) else {
                if let Some(rest) = src.get(pos..) {
                    out.extend_from_slice(rest.get(..rest.len().min(take)).unwrap_or(&[]));
                }
                return (out, true);
            };
            out.extend_from_slice(chunk.get(..take).unwrap_or(&[]));
            pos += n;
        } else if ctrl >= 129 {
            let count = 257usize.saturating_sub(usize::from(ctrl));
            let Some(&val) = src.get(pos) else {
                return (out, true);
            };
            pos += 1;
            out.resize(out.len() + count.min(max_out - out.len()), val);
        }
    }
    let short = out.len() < max_out;
    (out, short)
}

fn inflate_once(src: &[u8], max_out: usize, zlib: bool) -> (Vec<u8>, bool) {
    let flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
        | inflate_flags::TINFL_FLAG_IGNORE_ADLER32
        | if zlib { inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER } else { 0 };
    let init = src.len().saturating_mul(3).max(4096).min(max_out).min(INIT_ALLOC_CAP);
    let mut out = Vec::new();
    if out.try_reserve_exact(init).is_err() {
        return (out, true);
    }
    out.resize(init, 0);
    let mut state = Box::<DecompressorOxide>::default();
    let (mut rest, mut produced) = (src, 0usize);
    let damaged = loop {
        let (status, used, wrote) = decompress(&mut state, rest, &mut out, produced, flags);
        produced = produced.saturating_add(wrote).min(out.len());
        rest = rest.get(used..).unwrap_or(&[]);
        match status {
            TINFLStatus::Done => break false,
            TINFLStatus::HasMoreOutput if out.len() < max_out => {
                let target = out.len().saturating_mul(2).min(max_out);
                if out.try_reserve_exact(target - out.len()).is_err() {
                    break true;
                }
                out.resize(target, 0);
            }
            _ => break true,
        }
    };
    out.truncate(produced);
    (out, damaged)
}

fn decompress_deflate(src: &[u8], max_out: usize) -> (Vec<u8>, bool) {
    let zlib_ok = matches!((src.first(), src.get(1)),
        (Some(&cmf), Some(&flg)) if cmf & 0x0F == 8 && (u16::from(cmf) * 256 + u16::from(flg)) % 31 == 0);
    if zlib_ok {
        let (out, damaged) = inflate_once(src, max_out, true);
        if !damaged || !out.is_empty() {
            return (out, damaged);
        }
    }
    inflate_once(src, max_out, false)
}

struct LzwTable {
    prefix: Vec<u16>,
    suffix: Vec<u8>,
    first: Vec<u8>,
    len: Vec<u16>,
    next: usize,
    width: u32,
}

impl LzwTable {
    fn new() -> Self {
        let (prefix, mut suffix, mut first, mut len) = (
            vec![0u16; LZW_MAX_CODES],
            vec![0u8; LZW_MAX_CODES],
            vec![0u8; LZW_MAX_CODES],
            vec![0u16; LZW_MAX_CODES],
        );
        for i in 0..256u16 {
            let (idx, b) = (usize::from(i), u8::try_from(i).unwrap_or(0));
            if let (Some(s), Some(f), Some(l)) =
                (suffix.get_mut(idx), first.get_mut(idx), len.get_mut(idx))
            {
                (*s, *f, *l) = (b, b, 1);
            }
        }
        Self { prefix, suffix, first, len, next: 258, width: 9 }
    }
    fn reset(&mut self) {
        self.next = 258;
        self.width = 9;
    }
    fn push(&mut self, prev: u16, byte: u8) {
        if self.next >= LZW_MAX_CODES {
            return;
        }
        let pi = usize::from(prev);
        let (fb, pl) =
            (self.first.get(pi).copied().unwrap_or(0), self.len.get(pi).copied().unwrap_or(0));
        let ni = self.next;
        if let (Some(p), Some(s), Some(f), Some(l)) = (
            self.prefix.get_mut(ni),
            self.suffix.get_mut(ni),
            self.first.get_mut(ni),
            self.len.get_mut(ni),
        ) {
            (*p, *s, *f, *l) = (prev, byte, fb, pl.saturating_add(1));
            self.next += 1;
        }
        // TIFF 6.0 LZW early change: bump width one code earlier than GIF.
        if self.width < 12 && self.next == (1usize << self.width) - 1 {
            self.width += 1;
        }
    }
    fn emit(&self, mut cur: u16, out: &mut Vec<u8>, scratch: &mut Vec<u8>, max_out: usize) {
        let count = usize::from(self.len.get(usize::from(cur)).copied().unwrap_or(0));
        scratch.clear();
        for _ in 0..count {
            let idx = usize::from(cur);
            scratch.push(self.suffix.get(idx).copied().unwrap_or(0));
            cur = self.prefix.get(idx).copied().unwrap_or(0);
        }
        for &b in scratch.iter().rev().take(max_out.saturating_sub(out.len())) {
            out.push(b);
        }
    }
}

fn decompress_lzw(src: &[u8], max_out: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(src.len().saturating_mul(2).min(max_out).min(INIT_ALLOC_CAP));
    let mut scratch = Vec::with_capacity(256);
    let mut tbl = LzwTable::new();
    let (mut pos, mut buf, mut bits) = (0usize, 0u64, 0u32);
    let (mut prev, mut eoi) = (None::<u16>, false);
    while out.len() < max_out {
        while bits < tbl.width {
            let Some(&b) = src.get(pos) else {
                let short = !eoi && out.len() < max_out;
                return (out, short);
            };
            pos += 1;
            buf = (buf << 8) | u64::from(b);
            bits += 8;
        }
        bits -= tbl.width;
        let Ok(code) = u16::try_from(buf >> bits) else {
            return (out, true);
        };
        buf = if bits == 0 { 0 } else { buf & ((1u64 << bits) - 1) };
        if code == LZW_CLEAR {
            tbl.reset();
            prev = None;
            continue;
        }
        if code == LZW_EOI {
            eoi = true;
            break;
        }
        let ci = usize::from(code);
        let Some(p) = prev else {
            if ci >= tbl.next {
                return (out, true);
            }
            tbl.emit(code, &mut out, &mut scratch, max_out);
            prev = Some(code);
            continue;
        };
        if ci < tbl.next {
            tbl.emit(code, &mut out, &mut scratch, max_out);
            tbl.push(p, tbl.first.get(ci).copied().unwrap_or(0));
        } else if ci == tbl.next && tbl.next < LZW_MAX_CODES {
            tbl.push(p, tbl.first.get(usize::from(p)).copied().unwrap_or(0));
            tbl.emit(code, &mut out, &mut scratch, max_out);
        } else {
            return (out, true);
        }
        prev = Some(code);
    }
    let short = !eoi && out.len() < max_out;
    (out, short)
}

fn decompress_block(src: &[u8], comp: u32, max_out: usize) -> (Vec<u8>, bool) {
    match comp {
        1 => (src.get(..src.len().min(max_out)).unwrap_or(&[]).to_vec(), src.len() < max_out),
        5 => decompress_lzw(src, max_out),
        8 | 32946 => decompress_deflate(src, max_out),
        32773 => decompress_packbits(src, max_out),
        _ => (Vec::new(), true),
    }
}

fn apply_predictor(buf: &mut [u8], spec: &Spec, width_px: usize, o: Order) {
    if spec.pred != 2 || spec.row_bytes == 0 {
        return;
    }
    let samples = width_px.saturating_mul(spec.spp);
    for row in buf.chunks_exact_mut(spec.row_bytes) {
        if spec.bps == 8 {
            for i in spec.spp..samples.min(row.len()) {
                let pv = row.get(i - spec.spp).copied().unwrap_or(0);
                if let Some(cv) = row.get_mut(i) {
                    *cv = cv.wrapping_add(pv);
                }
            }
        } else if spec.bps == 16 {
            for s in spec.spp..samples {
                let (po, co) = ((s - spec.spp) * 2, s * 2);
                let (Some(pv), Some(cv)) = (o.u16(row, po), o.u16(row, co)) else {
                    break;
                };
                if let Some(dst) = row.get_mut(co..co + 2) {
                    o.put_u16(dst, cv.wrapping_add(pv));
                }
            }
        }
    }
}

fn sample_u8(row: &[u8], idx: usize, spec: &Spec, o: Order) -> u8 {
    match spec.bps {
        1 => {
            let b = row.get(idx / 8).copied().unwrap_or(0);
            let bit = u32::try_from(idx % 8).unwrap_or(0);
            (b >> if spec.lsb { bit } else { 7 - bit }) & 1
        }
        8 => row.get(idx).copied().unwrap_or(0),
        16 => o.u16(row, idx.saturating_mul(2)).map_or(0, |v| u8::try_from(v >> 8).unwrap_or(0)),
        _ => 0,
    }
}

fn unpremul(c: u8, a: u8) -> u8 {
    if a == 0 {
        0
    } else {
        u8::try_from(((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255))
            .unwrap_or(255)
    }
}

fn row_to_rgba(row: &[u8], dst: &mut [u8], w_px: usize, spec: &Spec, o: Order) {
    let blend = |[r, g, b]: [u8; 3], a: u8| match spec.alpha {
        Alpha::None => [r, g, b, 255],
        Alpha::Straight => [r, g, b, a],
        Alpha::Assoc => [unpremul(r, a), unpremul(g, a), unpremul(b, a), a],
    };
    for x in 0..w_px {
        let base = x * spec.spp;
        let px = match spec.photo {
            0 | 1 => {
                let raw = sample_u8(row, base, spec, o);
                let g = if spec.bps == 1 {
                    if (raw == 0) == (spec.photo == 0) { 255 } else { 0 }
                } else if spec.photo == 0 {
                    255 - raw
                } else {
                    raw
                };
                blend(
                    [g, g, g],
                    if spec.spp >= 2 { sample_u8(row, base + 1, spec, o) } else { 255 },
                )
            }
            2 => blend(
                [
                    sample_u8(row, base, spec, o),
                    sample_u8(row, base + 1, spec, o),
                    sample_u8(row, base + 2, spec, o),
                ],
                if spec.spp >= 4 { sample_u8(row, base + 3, spec, o) } else { 255 },
            ),
            3 => {
                let [r, g, b] = spec
                    .palette
                    .get(usize::from(sample_u8(row, base, spec, o)))
                    .copied()
                    .unwrap_or([0, 0, 0]);
                [r, g, b, 255]
            }
            5 => {
                let k = u32::from(255 - sample_u8(row, base + 3, spec, o));
                let ch = |i: usize| {
                    u8::try_from(u32::from(255 - sample_u8(row, base + i, spec, o)) * k / 255)
                        .unwrap_or(0)
                };
                blend(
                    [ch(0), ch(1), ch(2)],
                    if spec.spp >= 5 { sample_u8(row, base + 4, spec, o) } else { 255 },
                )
            }
            _ => [0, 0, 0, 255],
        };
        if let Some(cell) = dst.get_mut(x * 4..x * 4 + 4) {
            cell.copy_from_slice(&px);
        }
    }
}

fn decode_strips(
    d: &[u8],
    o: Order,
    entries: &[Entry],
    spec: &Spec,
    ds: &mut Downscaler,
) -> Result<bool, DecodeError> {
    let offs = find(entries, TAG_STRIP_OFFS)
        .map(|e| read_u32_vec(d, o, e))
        .ok_or_else(|| bad("missing StripOffsets"))?;
    let cnts = find(entries, TAG_STRIP_COUNTS)
        .map(|e| read_u32_vec(d, o, e))
        .ok_or_else(|| bad("missing StripByteCounts"))?;
    let rps = find(entries, TAG_ROWS_PER_STRIP)
        .and_then(|e| read_u32(d, o, e))
        .unwrap_or(spec.h)
        .max(1)
        .min(spec.h);
    let num = to_usize(spec.h.div_ceil(rps));
    let mut damaged = offs.len() < num || cnts.len() < num;
    let (w_px, mut rows_left) = (to_usize(spec.w), to_usize(spec.h));
    let mut rgba = vec![0u8; w_px.saturating_mul(4)];
    for i in 0..num {
        let srows = to_usize(rps).min(rows_left);
        if srows == 0 {
            break;
        }
        rows_left -= srows;
        let expected = spec.row_bytes.checked_mul(srows).ok_or_else(|| large("strip overflow"))?;
        if expected > MAX_STRIP_BYTES {
            return Err(large("strip exceeds limit"));
        }
        let (Some(&off), Some(&cnt)) = (offs.get(i), cnts.get(i)) else {
            damaged = true;
            break;
        };
        let (s, e) = (to_usize(off), to_usize(off).saturating_add(to_usize(cnt)));
        if e > d.len() {
            damaged = true;
        }
        let (mut buf, bad_s) =
            decompress_block(d.get(s..e.min(d.len())).unwrap_or(&[]), spec.comp, expected);
        damaged |= bad_s;
        buf.resize(expected, 0);
        apply_predictor(&mut buf, spec, w_px, o);
        for row in buf.chunks_exact(spec.row_bytes).take(srows) {
            row_to_rgba(row, &mut rgba, w_px, spec, o);
            ds.push(&rgba);
        }
    }
    Ok(damaged)
}

fn decode_tiles(
    d: &[u8],
    o: Order,
    entries: &[Entry],
    spec: &Spec,
    lim: &Limits,
    ds: &mut Downscaler,
) -> Result<bool, DecodeError> {
    let tw32 = find(entries, TAG_TILE_W)
        .and_then(|e| read_u32(d, o, e))
        .ok_or_else(|| bad("missing TileWidth"))?;
    let th32 = find(entries, TAG_TILE_H)
        .and_then(|e| read_u32(d, o, e))
        .ok_or_else(|| bad("missing TileLength"))?;
    if tw32 == 0 || th32 == 0 || tw32 > lim.max_side || th32 > lim.max_side {
        return Err(large("invalid tile size"));
    }
    if u64::from(spec.w).saturating_mul(u64::from(th32)) > lim.max_buffered_pixels {
        return Err(large("tiled band exceeds limit"));
    }
    let offs = find(entries, TAG_TILE_OFFS)
        .map(|e| read_u32_vec(d, o, e))
        .ok_or_else(|| bad("missing TileOffsets"))?;
    let cnts = find(entries, TAG_TILE_COUNTS)
        .map(|e| read_u32_vec(d, o, e))
        .ok_or_else(|| bad("missing TileByteCounts"))?;
    let (tx_n, ty_n) = (to_usize(spec.w.div_ceil(tw32)), to_usize(spec.h.div_ceil(th32)));
    let total = tx_n.checked_mul(ty_n).ok_or_else(|| large("tile count overflow"))?;
    let mut damaged = offs.len() < total || cnts.len() < total;
    let (tw, th, w_px) = (to_usize(tw32), to_usize(th32), to_usize(spec.w));
    let t_row = tw
        .checked_mul(spec.spp)
        .and_then(|v| v.checked_mul(spec.bps))
        .ok_or_else(|| large("tile row overflow"))?
        .div_ceil(8);
    let expected = t_row.checked_mul(th).ok_or_else(|| large("tile size overflow"))?;
    if expected > MAX_STRIP_BYTES {
        return Err(large("tile exceeds limit"));
    }
    let tspec = Spec {
        w: tw32,
        h: th32,
        spp: spec.spp,
        bps: spec.bps,
        comp: spec.comp,
        photo: spec.photo,
        pred: spec.pred,
        lsb: spec.lsb,
        alpha: spec.alpha,
        row_bytes: t_row,
        palette: spec.palette.clone(),
    };
    let stride = w_px.saturating_mul(4);
    let (mut band, mut t_rgba, mut rows_left) =
        (vec![0u8; stride.saturating_mul(th)], vec![0u8; tw.saturating_mul(4)], to_usize(spec.h));
    for ty in 0..ty_n {
        let brows = th.min(rows_left);
        if brows == 0 {
            break;
        }
        rows_left -= brows;
        band.fill(0);
        for tx in 0..tx_n {
            let Some((&off, &cnt)) = offs.get(ty * tx_n + tx).zip(cnts.get(ty * tx_n + tx)) else {
                damaged = true;
                continue;
            };
            let (s, e) = (to_usize(off), to_usize(off).saturating_add(to_usize(cnt)));
            if e > d.len() {
                damaged = true;
            }
            let (mut buf, bad_t) =
                decompress_block(d.get(s..e.min(d.len())).unwrap_or(&[]), spec.comp, expected);
            damaged |= bad_t;
            buf.resize(expected, 0);
            apply_predictor(&mut buf, &tspec, tw, o);
            let (x_off, copy_px) = (tx * tw, tw.min(w_px.saturating_sub(tx * tw)));
            for (r, row) in buf.chunks_exact(t_row).take(brows).enumerate() {
                row_to_rgba(row, &mut t_rgba, copy_px, &tspec, o);
                let ds_at = r * stride + x_off * 4;
                if let (Some(dst), Some(src)) =
                    (band.get_mut(ds_at..ds_at + copy_px * 4), t_rgba.get(..copy_px * 4))
                {
                    dst.copy_from_slice(src);
                }
            }
        }
        for r in 0..brows {
            if let Some(row) = band.get(r * stride..(r + 1) * stride) {
                ds.push(row);
            }
        }
    }
    Ok(damaged)
}

/// Inspects or decodes a TIFF 6.0 file.
pub(crate) fn decode(data: &[u8], limits: &Limits, want_pixels: bool) -> Result<Raw, DecodeError> {
    if data.len() > limits.max_input {
        return Err(large("input exceeds limit"));
    }
    let order = Order::parse(data)?;
    let ifd0_off = to_usize(order.u32(data, 4).ok_or_else(|| bad("truncated IFD0 offset"))?);
    let mut facts = Facts::new(ImageFormat::Tiff);
    let mut spans = Vec::new();
    push_span(&mut spans, 0, 8, data.len());
    let (mut visited, mut cur, mut ifd0, mut pages, mut ifd1_page) =
        (Vec::with_capacity(MAX_IFDS), ifd0_off, None, 0u32, false);
    while cur != 0 {
        if visited.contains(&cur) {
            return Err(bad("cyclic IFD chain"));
        }
        if visited.len() >= MAX_IFDS {
            facts.flags |= flag::DAMAGED;
            break;
        }
        visited.push(cur);
        let parsed = parse_ifd(data, order, cur)?;
        if parsed.truncated {
            facts.flags |= flag::DAMAGED;
        }
        push_span(&mut spans, cur, parsed.table_end, data.len());
        account_ifd(data, order, &parsed, &mut spans, &mut facts);
        record_chunks(data, order, &parsed.entries, TAG_STRIP_OFFS, TAG_STRIP_COUNTS, &mut spans);
        record_chunks(data, order, &parsed.entries, TAG_TILE_OFFS, TAG_TILE_COUNTS, &mut spans);
        if visited.len() == 2 {
            let subfile = find(&parsed.entries, TAG_SUBFILE)
                .and_then(|e| read_u32(data, order, e))
                .unwrap_or(0);
            ifd1_page = subfile & 1 == 0
                && find(&parsed.entries, 0x0201).is_none()
                && find(&parsed.entries, 0x0202).is_none();
        }
        if find(&parsed.entries, TAG_WIDTH).is_some() && find(&parsed.entries, TAG_LENGTH).is_some()
        {
            pages = pages.saturating_add(1);
        }
        let next = parsed.next;
        if ifd0.is_none() {
            ifd0 = Some(parsed);
        }
        cur = next;
    }
    let first = ifd0.ok_or_else(|| bad("missing IFD0"))?;
    let spec = build_spec(data, order, &first.entries, limits)?;
    facts.width = spec.w;
    facts.height = spec.h;
    facts.bits = u8::try_from(spec.bps).unwrap_or(8);
    facts.frames = pages.max(1);
    if facts.frames > 1 {
        facts.flags |= flag::ANIMATED;
    }
    match spec.photo {
        0 | 1 => facts.flags |= flag::GRAYSCALE,
        3 => facts.flags |= flag::PALETTE,
        5 => facts.flags |= flag::CMYK,
        _ => {}
    }
    if !matches!(spec.alpha, Alpha::None) {
        facts.flags |= flag::HAS_ALPHA;
    }
    if let Some(mut ex) = exif::parse(data) {
        if ifd1_page {
            ex.thumbnail = false;
        }
        if ex != (exif::ExifFacts { orientation: 1, ..exif::ExifFacts::default() }) {
            facts.exif = Some(ex);
        }
    }
    finalize_spans(&mut spans, data.len(), &mut facts);
    if !want_pixels {
        return Ok(Raw { facts, pixels: None });
    }
    let mut ds = Downscaler::new(spec.w, spec.h, limits.max_out_side)?;
    let tiled = find(&first.entries, TAG_TILE_OFFS).is_some()
        && find(&first.entries, TAG_TILE_W).is_some()
        && find(&first.entries, TAG_TILE_H).is_some();
    let damaged = if tiled {
        decode_tiles(data, order, &first.entries, &spec, limits, &mut ds)?
    } else {
        decode_strips(data, order, &first.entries, &spec, &mut ds)?
    };
    if damaged {
        facts.flags |= flag::DAMAGED;
    }
    Ok(Raw { facts, pixels: Some(ds.finish()) })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    enum V<'a> {
        Short(u16),
        Shorts(&'a [u16]),
        Long(u32),
        Ascii(&'a str),
        Bytes(&'a [u8]),
    }

    fn build(little: bool, entries: &[(u16, V<'_>)], payload: &[u8]) -> Vec<u8> {
        let p16 = |o: &mut Vec<u8>, v: u16| {
            o.extend_from_slice(&if little { v.to_le_bytes() } else { v.to_be_bytes() })
        };
        let p32 = |o: &mut Vec<u8>, v: u32| {
            o.extend_from_slice(&if little { v.to_le_bytes() } else { v.to_be_bytes() })
        };
        let mut out = if little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
        p32(&mut out, 8);
        p16(&mut out, entries.len() as u16);
        let table_end = 10 + entries.len() * 12 + 4;
        out.resize(table_end, 0);
        let mut extra = Vec::new();
        for (i, (tag, v)) in entries.iter().enumerate() {
            let (typ, count, raw): (u16, u32, Vec<u8>) = match v {
                V::Short(x) => {
                    (3, 1, if little { x.to_le_bytes() } else { x.to_be_bytes() }.to_vec())
                }
                V::Shorts(xs) => {
                    let mut b = Vec::with_capacity(xs.len() * 2);
                    for x in *xs {
                        p16(&mut b, *x);
                    }
                    (3, xs.len() as u32, b)
                }
                V::Long(x) => {
                    (4, 1, if little { x.to_le_bytes() } else { x.to_be_bytes() }.to_vec())
                }
                V::Ascii(s) => (2, s.len() as u32 + 1, [s.as_bytes(), &[0]].concat()),
                V::Bytes(bs) => (1, bs.len() as u32, bs.to_vec()),
            };
            let mut e = Vec::with_capacity(12);
            p16(&mut e, *tag);
            p16(&mut e, typ);
            p32(&mut e, count);
            if raw.len() <= 4 {
                let mut il = raw;
                il.resize(4, 0);
                e.extend_from_slice(&il);
            } else {
                p32(&mut e, (table_end + extra.len()) as u32);
                extra.extend_from_slice(&raw);
                if extra.len() % 2 == 1 {
                    extra.push(0);
                }
            }
            out[10 + i * 12..10 + (i + 1) * 12].copy_from_slice(&e);
        }
        out.extend_from_slice(&extra);
        let data_off = out.len() as u32;
        out.extend_from_slice(payload);
        for i in 0..entries.len() {
            let slot = 10 + i * 12;
            let tag = if little {
                u16::from_le_bytes([out[slot], out[slot + 1]])
            } else {
                u16::from_be_bytes([out[slot], out[slot + 1]])
            };
            if tag == TAG_STRIP_OFFS {
                out[slot + 8..slot + 12].copy_from_slice(&if little {
                    data_off.to_le_bytes()
                } else {
                    data_off.to_be_bytes()
                });
            }
        }
        out
    }

    fn lzw_encode(data: &[u8]) -> Vec<u8> {
        let mut dict: std::collections::HashMap<Vec<u8>, u16> =
            (0u16..=255).map(|i| (vec![i as u8], i)).collect();
        let (mut next, mut width, mut out, mut buf, mut bits) =
            (258u16, 9u32, Vec::new(), 0u64, 0u32);
        let mut emit = |code: u16, w: u32| {
            buf = (buf << w) | u64::from(code);
            bits += w;
            while bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
            buf = if bits == 0 { 0 } else { buf & ((1u64 << bits) - 1) };
        };
        emit(LZW_CLEAR, width);
        if let Some((&first, rest)) = data.split_first() {
            let mut w = vec![first];
            for &k in rest {
                let mut wk = w.clone();
                wk.push(k);
                if dict.contains_key(&wk) {
                    w = wk;
                } else {
                    emit(dict[&w], width);
                    if next < 4095 {
                        dict.insert(wk, next);
                        next += 1;
                        if width < 12 && usize::from(next) == (1usize << width) {
                            width += 1;
                        }
                    } else {
                        emit(LZW_CLEAR, width);
                        dict = (0u16..=255).map(|i| (vec![i as u8], i)).collect();
                        next = 258;
                        width = 9;
                    }
                    w = vec![k];
                }
            }
            emit(dict[&w], width);
        }
        emit(LZW_EOI, width);
        if bits > 0 {
            out.push((buf << (8 - bits)) as u8);
        }
        out
    }

    #[test]
    fn le_and_be_uncompressed_rgb() {
        let px = [255, 0, 0, 0, 255, 0, 0, 0, 255, 10, 20, 30];
        for little in [true, false] {
            let t = build(
                little,
                &[
                    (TAG_WIDTH, V::Short(2)),
                    (TAG_LENGTH, V::Short(2)),
                    (TAG_BPS, V::Shorts(&[8, 8, 8])),
                    (TAG_COMPRESSION, V::Short(1)),
                    (TAG_PHOTOMETRIC, V::Short(2)),
                    (TAG_STRIP_OFFS, V::Long(0)),
                    (TAG_SPP, V::Short(3)),
                    (TAG_ROWS_PER_STRIP, V::Short(2)),
                    (TAG_STRIP_COUNTS, V::Long(12)),
                ],
                &px,
            );
            assert!(looks_like_tiff(&t));
            let r = decode(&t, &Limits::default(), true).unwrap();
            let (w, h, rgba) = r.pixels.unwrap();
            assert_eq!((w, h), (2, 2));
            assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
            assert_eq!(&rgba[12..16], &[10, 20, 30, 255]);
            assert_eq!((r.facts.unaccounted, r.facts.trailing), (0, 0));
        }
    }

    #[test]
    fn grayscale_1bit_and_8bit() {
        let bw = build(
            true,
            &[
                (TAG_WIDTH, V::Short(4)),
                (TAG_LENGTH, V::Short(1)),
                (TAG_BPS, V::Short(1)),
                (TAG_PHOTOMETRIC, V::Short(0)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_STRIP_COUNTS, V::Long(1)),
            ],
            &[0b1010_0000],
        );
        let r = decode(&bw, &Limits::default(), true).unwrap();
        let (_, _, rgba) = r.pixels.unwrap();
        assert!(r.facts.has(flag::GRAYSCALE));
        assert_eq!(&rgba[..8], &[0, 0, 0, 255, 255, 255, 255, 255]);

        let g8 = build(
            true,
            &[
                (TAG_WIDTH, V::Short(2)),
                (TAG_LENGTH, V::Short(1)),
                (TAG_BPS, V::Short(8)),
                (TAG_PHOTOMETRIC, V::Short(1)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_STRIP_COUNTS, V::Long(2)),
            ],
            &[12, 200],
        );
        let (_, _, rgba) = decode(&g8, &Limits::default(), true).unwrap().pixels.unwrap();
        assert_eq!(&rgba[..8], &[12, 12, 12, 255, 200, 200, 200, 255]);
    }

    #[test]
    fn palette_8bit_and_packbits() {
        let mut cmap = vec![0u16; 256 * 3];
        cmap[1] = 0xFF00;
        cmap[256 + 1] = 0x8000;
        cmap[512 + 1] = 0x0000;
        let pb = [0xFDu8, 0x01]; // repeat index 1 four times
        let t = build(
            true,
            &[
                (TAG_WIDTH, V::Short(4)),
                (TAG_LENGTH, V::Short(1)),
                (TAG_BPS, V::Short(8)),
                (TAG_COMPRESSION, V::Short(32773)),
                (TAG_PHOTOMETRIC, V::Short(3)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_STRIP_COUNTS, V::Long(2)),
                (TAG_COLOR_MAP, V::Shorts(&cmap)),
            ],
            &pb,
        );
        let r = decode(&t, &Limits::default(), true).unwrap();
        assert!(r.facts.has(flag::PALETTE));
        assert_eq!(
            &r.pixels.unwrap().2[..16],
            &[0xFF, 0x80, 0, 255, 0xFF, 0x80, 0, 255, 0xFF, 0x80, 0, 255, 0xFF, 0x80, 0, 255]
        );
    }

    #[test]
    fn lzw_with_predictor2_crossing_10bit() {
        let (w, h) = (64u32, 16u32);
        let (mut orig, mut diff) = (Vec::new(), Vec::new());
        for y in 0..h {
            let row: Vec<u8> = (0..w)
                .flat_map(|x| {
                    [
                        ((x * 3 + y * 5) & 255) as u8,
                        ((x * 7 + y * 2) & 255) as u8,
                        ((x + y * 11) & 255) as u8,
                    ]
                })
                .collect();
            orig.extend_from_slice(&row);
            for i in 0..row.len() {
                diff.push(if i < 3 { row[i] } else { row[i].wrapping_sub(row[i - 3]) });
            }
        }
        let lzw = lzw_encode(&diff);
        let t = build(
            true,
            &[
                (TAG_WIDTH, V::Short(w as u16)),
                (TAG_LENGTH, V::Short(h as u16)),
                (TAG_BPS, V::Shorts(&[8, 8, 8])),
                (TAG_COMPRESSION, V::Short(5)),
                (TAG_PHOTOMETRIC, V::Short(2)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_SPP, V::Short(3)),
                (TAG_ROWS_PER_STRIP, V::Short(h as u16)),
                (TAG_STRIP_COUNTS, V::Long(lzw.len() as u32)),
                (TAG_PREDICTOR, V::Short(2)),
            ],
            &lzw,
        );
        let r = decode(&t, &Limits::default(), true).unwrap();
        let (_, _, rgba) = r.pixels.unwrap();
        assert!(!r.facts.has(flag::DAMAGED));
        for (i, c) in rgba.chunks_exact(4).enumerate() {
            assert_eq!(&c[..3], &orig[i * 3..i * 3 + 3]);
            assert_eq!(c[3], 255);
        }
    }

    #[test]
    fn metadata_flags_and_exif() {
        let t = build(
            true,
            &[
                (TAG_WIDTH, V::Short(1)),
                (TAG_LENGTH, V::Short(1)),
                (TAG_BPS, V::Short(8)),
                (TAG_PHOTOMETRIC, V::Short(1)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_STRIP_COUNTS, V::Long(1)),
                (TAG_MAKE, V::Ascii("Acme")),
                (274, V::Short(6)),
                (TAG_XMP, V::Bytes(b"<xmp/>")),
                (TAG_ICC, V::Bytes(b"icc-bytes")),
            ],
            &[128],
        );
        let r = decode(&t, &Limits::default(), false).unwrap();
        assert!(
            r.facts.has(flag::XMP) && r.facts.has(flag::ICC_PROFILE) && r.facts.metadata_bytes > 0
        );
        let ex = r.facts.exif.unwrap();
        assert_eq!((ex.make.as_str(), ex.orientation), ("Acme", 6));
        assert!(r.pixels.is_none());
    }

    #[test]
    fn multipage_cycles_floods_and_truncated() {
        let mut t = build(
            true,
            &[
                (TAG_WIDTH, V::Short(1)),
                (TAG_LENGTH, V::Short(1)),
                (TAG_BPS, V::Short(8)),
                (TAG_PHOTOMETRIC, V::Short(1)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_STRIP_COUNTS, V::Long(1)),
            ],
            &[42],
        );
        let ifd1 = t.len() as u32;
        let next_pos = 10 + 6 * 12;
        t[next_pos..next_pos + 4].copy_from_slice(&ifd1.to_le_bytes());
        t.extend_from_slice(&2u16.to_le_bytes());
        t.extend_from_slice(&[
            0x00, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0x01, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0,
            0, 0, 0,
        ]);
        let r = decode(&t, &Limits::default(), true).unwrap();
        assert_eq!(r.facts.frames, 2);
        assert!(r.facts.has(flag::ANIMATED) && r.facts.exif.is_none());
        t[next_pos..next_pos + 4].copy_from_slice(&8u32.to_le_bytes());
        assert!(decode(&t, &Limits::default(), false).is_err());
        let flood = build(
            true,
            &[
                (TAG_WIDTH, V::Long(50_000)),
                (TAG_LENGTH, V::Long(50_000)),
                (TAG_BPS, V::Short(8)),
                (TAG_PHOTOMETRIC, V::Short(1)),
                (TAG_STRIP_OFFS, V::Long(0)),
                (TAG_STRIP_COUNTS, V::Long(1)),
            ],
            &[0],
        );
        assert!(matches!(decode(&flood, &Limits::default(), true), Err(DecodeError::TooLarge(_))));
        assert!(!looks_like_tiff(b"") && decode(b"II*\0", &Limits::default(), true).is_err());
        assert!(decode(b"II*\0\x08\0\0\0", &Limits::default(), true).is_err());
    }
}
