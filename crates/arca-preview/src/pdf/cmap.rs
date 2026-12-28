//! `ToUnicode` and CID CMaps and code-space ranges (Adobe Technical Note #5411).
//!
//! Only the parts needed to turn character codes into text or CIDs are read: `bfchar`, `bfrange`,
//! `cidchar`, `cidrange`, `codespacerange`, and the `CMapName` / `Ordering` metadata hints. The
//! CMap is parsed with the ordinary PDF tokenizer — it is a PostScript-like text that is *never
//! executed*.

use std::collections::HashMap;

use arca_container::text::truncate_utf8;

use super::encoding::glyph_to_string;
use super::lex::{Lexer, Tok};

/// Most mappings kept per CMap.
const MAX_ENTRIES: usize = 1 << 19;
/// Longest metadata hint (`CMapName` or `CIDSystemInfo /Ordering`) kept, in bytes.
const MAX_META_LEN: usize = 64;
/// Longest text one code may map to, in UTF-16 units. Real maps send a code to a letter or to a
/// ligature's few letters; a map of half a million codes to megabyte strings would multiply
/// into every string shown. A longer destination is not a mapping at all.
const MAX_TARGET_UNITS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// `<lo> <hi> <base>`: the code `lo + k` maps to `base` with its trailing Unicode scalar
    /// (UTF-16 surrogate pair or single UTF-16 unit) increased by `k`.
    Base(Vec<u16>),
    /// `<lo> <hi> [<a> <b> ...]`.
    List(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Range {
    lo: u32,
    hi: u32,
    target: Target,
}

/// A parsed CMap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct CMap {
    singles: HashMap<u32, String>,
    ranges: Vec<Range>,
    cid_singles: HashMap<u32, u32>,
    /// Sorted `(lo, hi, start_cid)`.
    cid_ranges: Vec<(u32, u32, u32)>,
    /// `(lo, hi, byte length)`.
    codespaces: Vec<(u32, u32, usize)>,
    cmap_name: Option<String>,
    ordering: Option<String>,
}

fn code_of(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || bytes.len() > 4 {
        return None;
    }
    Some(bytes.iter().fold(0u32, |acc, &b| acc << 8 | u32::from(b)))
}

/// Text of a destination string: UTF-16BE, or a single byte as Latin-1.
fn utf16_units(bytes: &[u8]) -> Vec<u16> {
    if bytes.len() == 1 {
        return bytes.iter().map(|&b| u16::from(b)).collect();
    }
    bytes.chunks(2).map(|c| c.iter().fold(0u16, |acc, &b| acc << 8 | u16::from(b))).collect()
}

fn units_to_string(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// The text of a destination string; empty (no mapping) when it is longer than
/// [`MAX_TARGET_UNITS`].
fn target_text(bytes: &[u8]) -> String {
    if bytes.len() > MAX_TARGET_UNITS * 2 {
        return String::new();
    }
    units_to_string(&utf16_units(bytes))
}

fn cap_meta(s: &str) -> String {
    truncate_utf8(s, MAX_META_LEN).to_owned()
}

const fn is_high_surrogate(u: u16) -> bool {
    matches!(u, 0xD800..=0xDBFF)
}

const fn is_low_surrogate(u: u16) -> bool {
    matches!(u, 0xDC00..=0xDFFF)
}

/// Advances the last Unicode scalar in a UTF-16 base string by `k` without splitting surrogate
/// pairs or wrapping past the Unicode range.
fn increment_utf16_base(units: &[u16], k: u32) -> Option<String> {
    let mut u = units.to_vec();
    if let Some(prefix_len) = u.len().checked_sub(2)
        && let (Some(&hi), Some(&lo)) = (u.get(prefix_len), u.get(prefix_len + 1))
        && is_high_surrogate(hi)
        && is_low_surrogate(lo)
    {
        let hi_part = u32::from(hi.checked_sub(0xD800)?) << 10;
        let lo_part = u32::from(lo.checked_sub(0xDC00)?);
        let cp = 0x10000u32.checked_add(hi_part)?.checked_add(lo_part)?;
        let next = cp.checked_add(k)?;
        let ch = char::from_u32(next)?;
        let mut enc = [0u16; 2];
        let encoded = ch.encode_utf16(&mut enc);
        u.truncate(prefix_len);
        u.extend_from_slice(encoded);
        return Some(units_to_string(&u));
    }
    let last = u.last_mut()?;
    let delta = u16::try_from(k).ok()?;
    *last = last.checked_add(delta)?;
    Some(units_to_string(&u))
}

impl CMap {
    /// Parses a CMap program.
    pub(super) fn parse(data: &[u8]) -> Self {
        Self::parse_with_limit(data, MAX_ENTRIES)
    }

    fn parse_with_limit(data: &[u8], max_entries: usize) -> Self {
        let mut map = Self::default();
        let mut lx = Lexer::new(data, 0);
        let mut entries = 0usize;
        'outer: loop {
            let tok = lx.next_tok();
            match tok {
                Tok::Eof => break,
                Tok::Name(n) if n == "CMapName" => {
                    if map.cmap_name.is_none() {
                        let saved = lx.clone();
                        if let Tok::Name(val) = lx.next_tok() {
                            let s = cap_meta(&val);
                            if !s.is_empty() {
                                map.cmap_name = Some(s);
                            }
                        } else {
                            lx = saved;
                        }
                    }
                }
                Tok::Name(n) if n == "Ordering" => {
                    if map.ordering.is_none() {
                        let saved = lx.clone();
                        let raw = match lx.next_tok() {
                            Tok::Str(b) => Some(String::from_utf8_lossy(&b).into_owned()),
                            Tok::Name(s) => Some(s),
                            _ => None,
                        };
                        if let Some(val) = raw {
                            let s = cap_meta(&val);
                            if !s.is_empty() {
                                map.ordering = Some(s);
                            }
                        } else {
                            lx = saved;
                        }
                    }
                }
                Tok::Kw(b"begincodespacerange") => {
                    while let (Tok::Str(lo), Tok::Str(hi)) = (lx.next_tok(), lx.next_tok()) {
                        if let (Some(l), Some(h)) = (code_of(&lo), code_of(&hi))
                            && map.codespaces.len() < 256
                        {
                            map.codespaces.push((l, h, lo.len()));
                        }
                    }
                }
                Tok::Kw(b"beginbfchar") => {
                    while let Tok::Str(src) = lx.next_tok() {
                        let dst = match lx.next_tok() {
                            Tok::Str(d) => target_text(&d),
                            Tok::Name(n) => glyph_to_string(&n).unwrap_or_default(),
                            _ => break,
                        };
                        entries = entries.saturating_add(1);
                        if entries > max_entries {
                            break 'outer;
                        }
                        if let Some(code) = code_of(&src)
                            && !dst.is_empty()
                        {
                            map.singles.insert(code, dst);
                        }
                    }
                }
                Tok::Kw(b"beginbfrange") => {
                    while let Tok::Str(lo) = lx.next_tok() {
                        let Tok::Str(hi) = lx.next_tok() else { break };
                        let (target, counted) = match lx.next_tok() {
                            Tok::Str(d) if d.len() <= MAX_TARGET_UNITS * 2 => {
                                (Target::Base(utf16_units(&d)), false)
                            }
                            // Too long to be a mapping: the range maps nothing.
                            Tok::Str(_) => (Target::List(Vec::new()), false),
                            Tok::ArrOpen => {
                                let mut list = Vec::new();
                                let mut saw_item = false;
                                loop {
                                    match lx.next_tok() {
                                        Tok::Str(d) => {
                                            saw_item = true;
                                            entries = entries.saturating_add(1);
                                            if entries > max_entries {
                                                break 'outer;
                                            }
                                            list.push(target_text(&d));
                                        }
                                        Tok::Name(n) => {
                                            saw_item = true;
                                            entries = entries.saturating_add(1);
                                            if entries > max_entries {
                                                break 'outer;
                                            }
                                            list.push(glyph_to_string(&n).unwrap_or_default());
                                        }
                                        Tok::ArrClose | Tok::Eof => break,
                                        _ => {}
                                    }
                                }
                                (Target::List(list), saw_item)
                            }
                            _ => break,
                        };
                        if !counted {
                            entries = entries.saturating_add(1);
                            if entries > max_entries {
                                break 'outer;
                            }
                        }
                        if let (Some(l), Some(h)) = (code_of(&lo), code_of(&hi))
                            && l <= h
                        {
                            map.ranges.push(Range { lo: l, hi: h, target });
                        }
                    }
                }
                Tok::Kw(b"begincidchar") => {
                    while let Tok::Str(src) = lx.next_tok() {
                        let Tok::Int(cid) = lx.next_tok() else { break };
                        entries = entries.saturating_add(1);
                        if entries > max_entries {
                            break 'outer;
                        }
                        if let (Some(code), Ok(cid)) = (code_of(&src), u32::try_from(cid)) {
                            map.cid_singles.insert(code, cid);
                        }
                    }
                }
                Tok::Kw(b"begincidrange") => {
                    while let Tok::Str(lo) = lx.next_tok() {
                        let Tok::Str(hi) = lx.next_tok() else { break };
                        let Tok::Int(start_cid) = lx.next_tok() else {
                            break;
                        };
                        entries = entries.saturating_add(1);
                        if entries > max_entries {
                            break 'outer;
                        }
                        if let (Some(l), Some(h), Ok(cid)) =
                            (code_of(&lo), code_of(&hi), u32::try_from(start_cid))
                            && l <= h
                        {
                            map.cid_ranges.push((l, h, cid));
                        }
                    }
                }
                _ => {}
            }
        }
        map.ranges.sort_by_key(|r| r.lo);
        map.cid_ranges.sort_by_key(|r| r.0);
        map
    }

    #[cfg(test)]
    pub(super) fn has_mappings(&self) -> bool {
        !self.singles.is_empty() || !self.ranges.is_empty()
    }

    pub(super) fn has_codespaces(&self) -> bool {
        !self.codespaces.is_empty()
    }

    /// The `/CMapName` hint from the CMap header, if present.
    pub(super) fn name(&self) -> Option<&str> {
        self.cmap_name.as_deref()
    }

    /// The `/CIDSystemInfo /Ordering` hint from the CMap header, if present.
    pub(super) fn ordering(&self) -> Option<&str> {
        self.ordering.as_deref()
    }

    /// Text for `code`, if mapped.
    pub(super) fn lookup(&self, code: u32) -> Option<String> {
        if let Some(s) = self.singles.get(&code) {
            return Some(s.clone());
        }
        // Ranges are sorted by start; those that contain `code` start at or before it.
        let upto = self.ranges.partition_point(|r| r.lo <= code);
        for r in self.ranges.get(..upto)?.iter().rev().take(8) {
            if code > r.hi {
                continue;
            }
            let k = code.checked_sub(r.lo)?;
            match &r.target {
                Target::Base(units) => return increment_utf16_base(units, k),
                Target::List(list) => {
                    return list.get(usize::try_from(k).ok()?).filter(|s| !s.is_empty()).cloned();
                }
            }
        }
        None
    }

    /// CID for character `code` from `begincidchar` / `begincidrange`, if mapped.
    pub(super) fn lookup_cid(&self, code: u32) -> Option<u32> {
        if let Some(&cid) = self.cid_singles.get(&code) {
            return Some(cid);
        }
        let upto = self.cid_ranges.partition_point(|r| r.0 <= code);
        for &(lo, hi, base) in self.cid_ranges.get(..upto)?.iter().rev().take(8) {
            if code > hi {
                continue;
            }
            let offset = code.checked_sub(lo)?;
            return base.checked_add(offset);
        }
        None
    }

    /// Splits `bytes` into character codes `(code, length)`.
    ///
    /// With code-space ranges, a code is the shortest prefix inside any range; bytes that
    /// match nothing are consumed `fallback` at a time (the shortest range length when
    /// there are ranges). Without them every code is `fallback` bytes long.
    pub(super) fn codes(&self, bytes: &[u8], fallback: usize) -> Vec<(u32, usize)> {
        let mut out = Vec::with_capacity(bytes.len() / fallback.max(1));
        let shortest = self.codespaces.iter().map(|c| c.2).min().unwrap_or(fallback).max(1);
        let mut i = 0usize;
        while i < bytes.len() {
            let mut found = None;
            if !self.codespaces.is_empty() {
                for n in 1..=4usize {
                    let Some(chunk) = bytes.get(i..i + n) else {
                        break;
                    };
                    let Some(code) = code_of(chunk) else { break };
                    if self
                        .codespaces
                        .iter()
                        .any(|&(lo, hi, len)| len == n && (lo..=hi).contains(&code))
                    {
                        found = Some((code, n));
                        break;
                    }
                }
            }
            let (code, n) = match found {
                Some(f) => f,
                None => {
                    let n = if self.codespaces.is_empty() { fallback } else { shortest }.max(1);
                    let chunk = bytes.get(i..).unwrap_or(&[]);
                    let chunk = chunk.get(..n.min(chunk.len())).unwrap_or(&[]);
                    (code_of(chunk).unwrap_or(0), chunk.len().max(1))
                }
            };
            out.push((code, n));
            i += n;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r"/CIDInit /ProcSet findresource begin 12 dict begin begincmap
/CMapName /Adobe-Identity-UCS def
1 begincodespacerange <0000> <FFFF> endcodespacerange
3 beginbfchar <0003> <0020> <0024> <0041> <0025> <00660069> endbfchar
2 beginbfrange <0030> <0039> <0030> <0040> <0042> [<0410> <0411> <0412>] endbfrange
endcmap CMapName currentdict /CMap defineresource pop end end";

    #[test]
    fn parses_chars_ranges_and_codespaces() {
        let m = CMap::parse(SAMPLE.as_bytes());
        assert!(m.has_mappings() && m.has_codespaces());
        assert_eq!(m.lookup(3).as_deref(), Some(" "));
        assert_eq!(m.lookup(0x24).as_deref(), Some("A"));
        assert_eq!(m.lookup(0x25).as_deref(), Some("fi"));
        assert_eq!(m.lookup(0x35).as_deref(), Some("5"));
        assert_eq!(m.lookup(0x41).as_deref(), Some("Б"));
        assert_eq!(m.lookup(0x43), None);
        assert_eq!(m.lookup(0x2F), None);
    }

    #[test]
    fn splits_codes_by_codespace() {
        let m = CMap::parse(SAMPLE.as_bytes());
        assert_eq!(m.codes(&[0, 3, 0, 0x24, 7], 2), vec![(3, 2), (0x24, 2), (7, 1)]);
        let mixed = CMap::parse(
            b"2 begincodespacerange <00> <7F> <8140> <9FFC> endcodespacerange".as_slice(),
        );
        assert_eq!(
            mixed.codes(&[0x41, 0x81, 0x40, 0x42], 2),
            vec![(0x41, 1), (0x8140, 2), (0x42, 1)]
        );
        let none = CMap::default();
        assert_eq!(none.codes(&[1, 2, 3], 1), vec![(1, 1), (2, 1), (3, 1)]);
        assert_eq!(none.codes(&[1, 2, 3], 2), vec![(0x102, 2), (3, 1)]);
    }

    #[test]
    fn surrogates_and_overlong_destinations() {
        let m = CMap::parse(
            b"1 beginbfchar <0001> <D83DDE00> endbfchar 1 beginbfchar <0002> <D83D> endbfchar"
                .as_slice(),
        );
        assert_eq!(m.lookup(1).as_deref(), Some("😀"));
        assert_eq!(m.lookup(2).as_deref(), Some("\u{FFFD}"));
    }

    #[test]
    fn ranges_may_not_wrap_or_invert() {
        let m = CMap::parse(b"1 beginbfrange <0010> <0005> <0041> endbfrange 1 beginbfrange <0000> <FFFF> <0041> endbfrange".as_slice());
        assert_eq!(m.lookup(0x10).as_deref(), Some("Q"));
    }

    #[test]
    fn cidchar_cidrange_and_metadata_hints() {
        let src = br"/CIDInit /ProcSet findresource begin 12 dict begin begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 2 >> def
/CMapName /UniGB-UTF16-H def
1 begincodespacerange <0000> <FFFF> endcodespacerange
2 begincidchar <0003> 1 <0010> 42 endcidchar
2 begincidrange <0020> <0025> 100 <0100> <0110> 4294967290 endcidrange
1 begincidrange <0050> <0040> 500 endcidrange
1 begincidrange <0060> <0062> -5 endcidrange
endcmap";
        let m = CMap::parse(src);
        assert_eq!(m.name(), Some("UniGB-UTF16-H"));
        assert_eq!(m.ordering(), Some("GB1"));
        assert_eq!(m.lookup_cid(0x0003), Some(1));
        assert_eq!(m.lookup_cid(0x0010), Some(42));
        assert_eq!(m.lookup_cid(0x0020), Some(100));
        assert_eq!(m.lookup_cid(0x0025), Some(105));
        assert_eq!(m.lookup_cid(0x0026), None);
        // Overflow in start_cid + offset returns None instead of wrapping.
        assert_eq!(m.lookup_cid(0x0105), Some(4_294_967_295));
        assert_eq!(m.lookup_cid(0x0106), None);
        // Inverted and negative CID ranges are skipped.
        assert_eq!(m.lookup_cid(0x0045), None);
        assert_eq!(m.lookup_cid(0x0060), None);
    }

    #[test]
    fn bfrange_increments_utf16_surrogate_pairs() {
        let src = br"4 beginbfrange
<0001> <0003> <D840DC00>
<0010> <0012> <D83DDFFF>
<0020> <0022> <DBFFDFFE>
<0030> <0031> <0041D83DDE00>
endbfrange";
        let m = CMap::parse(src);
        assert_eq!(m.lookup(1).as_deref(), Some("\u{20000}"));
        assert_eq!(m.lookup(2).as_deref(), Some("\u{20001}"));
        assert_eq!(m.lookup(3).as_deref(), Some("\u{20002}"));
        // Crossing low-surrogate boundary advances the high surrogate cleanly.
        assert_eq!(m.lookup(0x10).as_deref(), Some("\u{1F7FF}"));
        assert_eq!(m.lookup(0x11).as_deref(), Some("\u{1F800}"));
        assert_eq!(m.lookup(0x12).as_deref(), Some("\u{1F801}"));
        // Past U+10FFFF fails cleanly instead of producing broken surrogates.
        assert_eq!(m.lookup(0x20).as_deref(), Some("\u{10FFFE}"));
        assert_eq!(m.lookup(0x21).as_deref(), Some("\u{10FFFF}"));
        assert_eq!(m.lookup(0x22), None);
        // Prefix unit before trailing surrogate pair is preserved.
        assert_eq!(m.lookup(0x30).as_deref(), Some("A\u{1F600}"));
        assert_eq!(m.lookup(0x31).as_deref(), Some("A\u{1F601}"));
    }

    #[test]
    fn entry_limit_caps_and_sorts_ranges() {
        let src = br"2 begincidrange <0030> <0035> 30 <0010> <0015> 10 endcidrange
2 begincidchar <0001> 1 <0002> 2 endcidchar";
        let m = CMap::parse_with_limit(src, 3);
        assert_eq!(m.lookup_cid(0x0010), Some(10));
        assert_eq!(m.lookup_cid(0x0030), Some(30));
        assert_eq!(m.lookup_cid(0x0001), Some(1));
        assert_eq!(m.lookup_cid(0x0002), None);

        let arr_src = br"1 beginbfrange <0001> <0004> [<0041> <0042> <0043> <0044>] endbfrange";
        let a = CMap::parse_with_limit(arr_src, 2);
        assert_eq!(a.lookup(1), None);
        assert_eq!(a.lookup(2), None);
    }

    #[test]
    fn malformed_metadata_does_not_eat_keywords() {
        let src = br"/CMapName begincidchar <0001> 7 endcidchar
/Ordering beginbfchar <0002> <0041> endbfchar";
        let m = CMap::parse(src);
        assert_eq!(m.name(), None);
        assert_eq!(m.ordering(), None);
        assert_eq!(m.lookup_cid(1), Some(7));
        assert_eq!(m.lookup(2).as_deref(), Some("A"));
    }

    #[test]
    fn garbage_never_panics() {
        let mut x = 5u32;
        for len in 0..300 {
            let junk: Vec<u8> = (0..len)
                .map(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    *b"<>[] 0123456789ABCDEFbeginbfchar\n"
                        .get(((x >> 16) % 33) as usize)
                        .unwrap_or(&b' ')
                })
                .collect();
            let m = CMap::parse(&junk);
            let _ = m.lookup(1);
            let _ = m.codes(&junk, 2);
        }
    }
}
