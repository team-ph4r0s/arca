//! Text atoms, paragraph/character formatting runs, code page selection and text-block conversion
//! for legacy PowerPoint presentations.

use std::collections::BTreeMap;

use arca_container::bytes::{u16_le, u32_le};
use arca_container::text::{CodePage, decode_codepage};

use super::records::{MAX_RECORDS, MAX_SLIDES, RT_ENVIRONMENT, RT_SLIDE_PERSIST, Rec, Shape, usz};
use crate::model::{Align, Block, ParaStyle, Paragraph, style};
use crate::sink::ParaBuilder;

/// UTF-16 units kept per text.
const MAX_UNITS: usize = 4 << 20;
/// Runs of formatting kept per text.
const MAX_FORMAT_RUNS: usize = 1 << 16;
/// Links inside one text.
const MAX_TEXT_LINKS: usize = 256;

pub(super) const RT_OUTLINE_REF: u16 = 0x0F9E;
pub(super) const RT_TEXT_HEADER: u16 = 0x0F9F;
pub(super) const RT_TEXT_CHARS: u16 = 0x0FA0;
pub(super) const RT_STYLE_TEXT: u16 = 0x0FA1;
pub(super) const RT_TEXT_BYTES: u16 = 0x0FA8;
pub(super) const RT_SLIDE_NUMBER_FIELD: u16 = 0x0FD8;
pub(super) const RT_DATE_FIELD: u16 = 0x0FF7;
pub(super) const RT_GENERIC_DATE_FIELD: u16 = 0x0FF8;
pub(super) const RT_HEADER_FIELD: u16 = 0x0FF9;
pub(super) const RT_FOOTER_FIELD: u16 = 0x0FFA;
pub(super) const RT_RTF_DATE_FIELD: u16 = 0x1015;
pub(super) const RT_INTERACTIVE_INFO: u16 = 0x0FF2;
pub(super) const RT_INTERACTIVE_INFO_ATOM: u16 = 0x0FF3;
pub(super) const RT_TX_INTERACTIVE_INFO: u16 = 0x0FDF;
pub(super) const RT_FONT_COLLECTION: u16 = 0x07D5;
pub(super) const RT_FONT_ENTITY: u16 = 0x0FB7;

/// Paragraph formatting of a run of characters.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PfRun {
    /// Characters covered.
    pub(super) count: usize,
    pub(super) indent: u8,
    /// Explicit bullet setting, if the run overrides the default.
    pub(super) bullet: Option<bool>,
    pub(super) align: Option<u16>,
}

/// Character formatting of a run of characters; `None` where the run does not say.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct CfRun {
    /// Where the run ends (the characters before it, in all runs so far).
    pub(super) end: usize,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) underline: Option<bool>,
    /// Font size in points (`mask & 0x0002_0000`).
    pub(super) font_size_pt: Option<u16>,
    /// Raw `ColorIndexStruct` (`[r, g, b, index]`, `mask & 0x0004_0000`).
    pub(super) color_raw: Option<u32>,
}

/// A link inside a text: the characters `start..end` lead to hyperlink `id`.
#[derive(Debug, Clone, Copy)]
pub(super) struct TextLink {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) id: u32,
}

/// The text of one text box or placeholder.
#[derive(Debug, Clone, Default)]
pub(super) struct TextItem {
    /// `TextHeaderAtom` type: 0 title, 1 body, 2 notes, 4 other, 5 centre body, 6 centre title…
    pub(super) ty: u32,
    pub(super) units: Vec<u16>,
    pub(super) pf: Vec<PfRun>,
    pub(super) cf: Vec<CfRun>,
    pub(super) links: Vec<TextLink>,
    /// Positions of characters that stand for a field (slide number, date, …) and its label.
    pub(super) fields: Vec<(usize, &'static str)>,
    /// For each link (sorted by start): the furthest end of it and the links before it.
    pub(super) link_reach: Vec<usize>,
}

impl TextItem {
    /// Puts links and fields in order and builds the lookup tables [`paragraph_runs`] uses.
    pub(super) fn finish(&mut self) {
        self.links.sort_by_key(|l| l.start);
        self.fields.sort_by_key(|f| f.0);
        let mut reach = 0usize;
        self.link_reach = self
            .links
            .iter()
            .map(|l| {
                reach = reach.max(l.end);
                reach
            })
            .collect();
    }
}

#[derive(Debug, Clone)]
pub(super) enum Item {
    Text(TextItem),
    /// A shape's text lives in the document's text list at this index.
    Ref(usize),
}

/// Reads the paragraph formatting of a `StyleTextPropAtom`: indent level, bullet and alignment.
/// Also says where the character runs that follow begin, if the paragraph runs were read to
/// their end.
pub(super) fn parse_pf(data: &[u8], text_units: usize) -> (Vec<PfRun>, Option<usize>) {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut covered = 0usize;
    let mut complete = true;
    // The paragraph runs cover the text and its terminating paragraph mark.
    while covered <= text_units && out.len() < MAX_FORMAT_RUNS {
        let (Some(count), Some(indent), Some(mask)) = (
            u32_le(data, pos),
            u16_le(data, pos.saturating_add(4)),
            u32_le(data, pos.saturating_add(6)),
        ) else {
            break;
        };
        pos = pos.saturating_add(10);
        let mut run = PfRun {
            count: usz(count),
            indent: u8::try_from(indent.min(8)).unwrap_or(0),
            ..PfRun::default()
        };
        let mut ok = true;
        let mut take = |n: usize, pos: &mut usize| -> Option<usize> {
            let at = *pos;
            *pos = pos.checked_add(n)?;
            if *pos > data.len() {
                ok = false;
                return None;
            }
            Some(at)
        };
        if mask & 0x0F != 0
            && let Some(at) = take(2, &mut pos)
            && mask & 1 != 0
        {
            run.bullet = Some(u16_le(data, at).unwrap_or(0) & 1 != 0);
        }
        for (bit, size) in [(0x0080u32, 2usize), (0x0010, 2), (0x0040, 2), (0x0020, 4)] {
            if mask & bit != 0 {
                take(size, &mut pos);
            }
        }
        if mask & 0x0800 != 0
            && let Some(at) = take(2, &mut pos)
        {
            run.align = u16_le(data, at);
        }
        for bit in [0x1000u32, 0x2000, 0x4000, 0x0100, 0x0400, 0x8000] {
            if mask & bit != 0 {
                take(2, &mut pos);
            }
        }
        if mask & 0x0010_0000 != 0
            && let Some(at) = take(2, &mut pos)
        {
            let stops = usize::from(u16_le(data, at).unwrap_or(0));
            take(stops.saturating_mul(4), &mut pos);
        }
        if mask & 0x0001_0000 != 0 {
            take(2, &mut pos);
        }
        if mask & 0x000E_0000 != 0 {
            take(2, &mut pos);
        }
        if mask & 0x0020_0000 != 0 {
            take(2, &mut pos);
        }
        if !ok {
            complete = false;
            break;
        }
        covered = covered.saturating_add(run.count.max(1));
        out.push(run);
    }
    let complete = complete && covered > text_units;
    (out, complete.then_some(pos))
}

/// Reads the character runs of a `StyleTextPropAtom` from where the paragraph runs end: bold,
/// italic, underline, font size and colour.
pub(super) fn parse_cf(data: &[u8], mut pos: usize, text_units: usize) -> Vec<CfRun> {
    let mut out = Vec::new();
    let mut covered = 0usize;
    while covered <= text_units && out.len() < MAX_FORMAT_RUNS {
        let (Some(count), Some(mask)) = (u32_le(data, pos), u32_le(data, pos.saturating_add(4)))
        else {
            break;
        };
        pos = pos.saturating_add(8);
        let count = usz(count);
        let mut run = CfRun::default();
        if mask & 0x3EB7 != 0 {
            let Some(style_bits) = u16_le(data, pos) else {
                break;
            };
            pos = pos.saturating_add(2);
            let flag = |bit: u32| (mask & bit != 0).then_some(u32::from(style_bits) & bit != 0);
            run.bold = flag(0x1);
            run.italic = flag(0x2);
            run.underline = flag(0x4);
        }
        // Font, old east-asian font, ANSI font, symbol font, size (2 bytes each); colour (4);
        // position (2).
        let mut ok = true;
        for (bit, size) in [
            (0x01_0000u32, 2usize),
            (0x20_0000, 2),
            (0x40_0000, 2),
            (0x80_0000, 2),
            (0x02_0000, 2),
            (0x04_0000, 4),
            (0x08_0000, 2),
        ] {
            if mask & bit == 0 {
                continue;
            }
            let Some(end) = pos.checked_add(size) else {
                ok = false;
                break;
            };
            if end > data.len() {
                ok = false;
                break;
            }
            if bit == 0x02_0000 {
                run.font_size_pt = u16_le(data, pos);
            } else if bit == 0x04_0000 {
                run.color_raw = u32_le(data, pos);
            }
            pos = end;
        }
        if !ok {
            break;
        }
        covered = covered.saturating_add(count.max(1));
        run.end = covered;
        out.push(run);
    }
    out
}

thread_local! {
    /// The Windows code page of the single-byte text (`TextBytesAtom`) of the presentation being
    /// read; set from the fonts of the document.
    static BYTE_TEXT_PAGE: std::cell::Cell<u16> = const { std::cell::Cell::new(1252) };
}

pub(super) fn set_byte_text_page(page: u16) {
    BYTE_TEXT_PAGE.with(|p| p.set(page));
}

fn code_page_of_charset(charset: u8) -> Option<u16> {
    Some(match charset {
        0 => 1252,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

/// The code page of the single-byte text of a presentation: the character set of the first font
/// the document lists that is not plain Western, otherwise Windows-1252.
pub(super) fn document_code_page(doc: &Rec<'_>) -> u16 {
    let page = 1252;
    for env in doc.children().take(MAX_RECORDS).filter(|r| r.typ == RT_ENVIRONMENT) {
        for fonts in env.children().take(MAX_RECORDS).filter(|r| r.typ == RT_FONT_COLLECTION) {
            for font in fonts.children().take(MAX_RECORDS).filter(|r| r.typ == RT_FONT_ENTITY) {
                // 32 UTF-16 units of face name, then the `lfCharSet` byte.
                let found = font.data.get(64).copied().and_then(code_page_of_charset);
                if let Some(p) = found
                    && p != 1252
                {
                    return p;
                }
            }
        }
    }
    page
}

fn byte_text_units(data: &[u8]) -> Vec<u16> {
    let cp = CodePage::from_id(BYTE_TEXT_PAGE.with(std::cell::Cell::get));
    decode_codepage(data.get(..MAX_UNITS).unwrap_or(data), cp)
        .chars()
        .map(|c| u16::try_from(u32::from(c)).unwrap_or(0xFFFD))
        .collect()
}

/// Collects the text atoms of a text box, or of one entry of a text list.
pub(super) fn read_items<'a>(recs: impl Iterator<Item = Rec<'a>>) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut ty: Option<u32> = None;
    let mut pending_link: Option<u32> = None;
    for r in recs {
        match r.typ {
            RT_TEXT_HEADER => ty = u32_le(r.data, 0),
            RT_TEXT_CHARS => {
                let units: Vec<u16> = r
                    .data
                    .chunks_exact(2)
                    .take(MAX_UNITS)
                    .map(|c| {
                        u16::from_le_bytes([
                            c.first().copied().unwrap_or(0),
                            c.get(1).copied().unwrap_or(0),
                        ])
                    })
                    .collect();
                items.push(Item::Text(TextItem {
                    ty: ty.take().unwrap_or(4),
                    units,
                    ..TextItem::default()
                }));
            }
            RT_TEXT_BYTES => {
                let units = byte_text_units(r.data);
                items.push(Item::Text(TextItem {
                    ty: ty.take().unwrap_or(4),
                    units,
                    ..TextItem::default()
                }));
            }
            RT_STYLE_TEXT => {
                if let Some(Item::Text(t)) = items.last_mut()
                    && t.pf.is_empty()
                {
                    let (pf, rest) = parse_pf(r.data, t.units.len());
                    t.pf = pf;
                    if let Some(at) = rest {
                        t.cf = parse_cf(r.data, at, t.units.len());
                    }
                }
            }
            RT_INTERACTIVE_INFO => {
                pending_link = r
                    .children()
                    .find(|c| c.typ == RT_INTERACTIVE_INFO_ATOM)
                    .and_then(|c| u32_le(c.data, 4))
                    .filter(|&id| id != 0);
            }
            RT_TX_INTERACTIVE_INFO => {
                if let Some(id) = pending_link.take()
                    && let Some(Item::Text(t)) = items.last_mut()
                    && let (Some(start), Some(end)) = (u32_le(r.data, 0), u32_le(r.data, 4))
                    && t.links.len() < MAX_TEXT_LINKS
                {
                    t.links.push(TextLink { start: usz(start), end: usz(end), id });
                }
            }
            RT_OUTLINE_REF => {
                if let Some(i) = u32_le(r.data, 0) {
                    items.push(Item::Ref(usz(i)));
                }
            }
            RT_SLIDE_NUMBER_FIELD
            | RT_DATE_FIELD
            | RT_GENERIC_DATE_FIELD
            | RT_HEADER_FIELD
            | RT_FOOTER_FIELD
            | RT_RTF_DATE_FIELD => {
                let label = match r.typ {
                    RT_SLIDE_NUMBER_FIELD => "‹#›",
                    RT_HEADER_FIELD => "‹header›",
                    RT_FOOTER_FIELD => "‹footer›",
                    _ => "‹date›",
                };
                if let Some(Item::Text(t)) = items.last_mut()
                    && let Some(pos) = u32_le(r.data, 0)
                    && t.fields.len() < MAX_FORMAT_RUNS
                {
                    t.fields.push((usz(pos), label));
                }
            }
            _ => {}
        }
    }
    for item in &mut items {
        if let Item::Text(t) = item {
            t.finish();
        }
    }
    items
}

/// One entry of a `SlideListWithTexts`: a slide or notes page and its texts.
#[derive(Debug, Clone, Default)]
pub(super) struct TextGroup {
    /// Persist id of the slide or notes record.
    pub(super) persist: u32,
    /// `slideId`, which `SlideAtom.notesIdRef` refers to.
    pub(super) slide_id: u32,
    pub(super) items: Vec<Item>,
}

pub(super) type TextList = Vec<TextGroup>;

pub(super) fn read_text_list(rec: &Rec<'_>) -> TextList {
    let mut groups: Vec<(u32, u32, Vec<Rec<'_>>)> = Vec::new();
    for r in rec.children().take(MAX_RECORDS) {
        if r.typ == RT_SLIDE_PERSIST {
            if groups.len() >= MAX_SLIDES {
                break;
            }
            groups.push((
                u32_le(r.data, 0).unwrap_or(0),
                u32_le(r.data, 12).unwrap_or(0),
                Vec::new(),
            ));
        } else if let Some(g) = groups.last_mut() {
            g.2.push(r);
        }
    }
    groups
        .into_iter()
        .map(|(persist, slide_id, recs)| TextGroup {
            persist,
            slide_id,
            items: read_items(recs.into_iter()),
        })
        .collect()
}

fn cf_bits(t: &TextItem, pos: usize) -> u16 {
    let i = t.cf.partition_point(|r| r.end <= pos);
    let Some(run) = t.cf.get(i) else { return 0 };
    let mut bits = 0;
    if run.bold == Some(true) {
        bits |= style::BOLD;
    }
    if run.italic == Some(true) {
        bits |= style::ITALIC;
    }
    if run.underline == Some(true) {
        bits |= style::UNDERLINE;
    }
    bits
}

fn paragraph_runs(
    t: &TextItem,
    start: usize,
    end: usize,
    bits: u16,
    links: &BTreeMap<u32, String>,
    b: &mut ParaBuilder,
) -> bool {
    let mut cuts: Vec<usize> = vec![start, end];
    let first = t.cf.partition_point(|r| r.end <= start);
    for r in t.cf.iter().skip(first) {
        if r.end >= end {
            break;
        }
        cuts.push(r.end);
    }
    let mut active: Vec<&TextLink> = Vec::new();
    let upto = t.links.partition_point(|l| l.start < end);
    for i in (0..upto).rev() {
        if t.link_reach.get(i).copied().unwrap_or(0) <= start {
            break;
        }
        if let Some(l) = t.links.get(i)
            && l.end > start
        {
            active.push(l);
        }
    }
    active.reverse();
    for l in &active {
        cuts.extend([l.start, l.end].into_iter().filter(|&p| p > start && p < end));
    }
    let f0 = t.fields.partition_point(|f| f.0 < start);
    let f1 = t.fields.partition_point(|f| f.0 < end);
    for &(p, _) in t.fields.get(f0..f1).unwrap_or_default() {
        cuts.extend([p, p + 1]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut real = false;
    for (&a, &z) in cuts.iter().zip(cuts.iter().skip(1)) {
        if a >= z || a < start || z > end {
            continue;
        }
        if let Ok(i) = t.fields.binary_search_by_key(&a, |f| f.0)
            && let Some((_, label)) = t.fields.get(i)
        {
            b.text(label, bits, "");
            continue;
        }
        let units = t.units.get(a..z).unwrap_or(&[]);
        let text = String::from_utf16_lossy(units).replace('\u{B}', "\n");
        real |= !text.trim().is_empty();
        let href = active
            .iter()
            .find(|l| l.start <= a && a < l.end)
            .and_then(|l| links.get(&l.id))
            .map_or("", String::as_str);
        b.text(&text, bits | cf_bits(t, a), href);
    }
    real
}

/// Appends the paragraphs of a text item.
pub(super) fn text_blocks(
    t: &TextItem,
    bits: u16,
    notes: bool,
    links: &BTreeMap<u32, String>,
    out: &mut Vec<(bool, Block)>,
) {
    let units = &t.units;
    let mut start = 0usize;
    let mut run_idx = 0usize;
    let mut run_end = t.pf.first().map_or(0, |r| r.count.max(1));
    while start <= units.len() {
        let end = units
            .get(start..)
            .and_then(|rest| rest.iter().position(|&u| u == 0x0D))
            .map_or(units.len(), |p| start + p);
        while run_idx < t.pf.len() && start >= run_end {
            run_idx += 1;
            run_end = run_end.saturating_add(t.pf.get(run_idx).map_or(0, |r| r.count.max(1)));
        }
        let pf = t.pf.get(run_idx).copied();
        let mut b = ParaBuilder::new();
        let real = paragraph_runs(t, start, end, bits, links, &mut b);
        start = end.saturating_add(1);
        if !real {
            continue;
        }
        let is_title = !notes && matches!(t.ty, 0 | 6);
        let st = if notes {
            ParaStyle::Note
        } else {
            match t.ty {
                0 | 6 => ParaStyle::Title,
                5 => ParaStyle::Subtitle,
                _ => ParaStyle::Body,
            }
        };
        let mut para: Paragraph = b.take(st);
        if let Some(a) = pf.and_then(|p| p.align) {
            para.align = match a {
                1 => Align::Center,
                2 => Align::End,
                3 => Align::Justify,
                _ => Align::Start,
            };
        }
        let default_bullet = !notes && matches!(t.ty, 1 | 7 | 8);
        if pf.and_then(|p| p.bullet).unwrap_or(default_bullet) && st == ParaStyle::Body {
            para.marker = "•".to_owned();
            para.level = pf.map_or(1, |p| p.indent.saturating_add(1));
        }
        out.push((is_title, Block::Para(para)));
    }
}

/// Style bits that a shape's flags put on all its text.
pub(super) fn shape_bits(shape: Option<&Shape>) -> u16 {
    let mut bits = 0u16;
    if let Some(s) = shape {
        if s.hidden {
            bits |= style::HIDDEN;
        }
        if s.deleted {
            bits |= style::DELETED;
        }
    }
    bits
}
