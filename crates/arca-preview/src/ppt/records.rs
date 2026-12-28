//! Binary record framing, edit chain, persist directory, document metadata and Escher shape walk
//! for legacy PowerPoint presentations (`.ppt`, `.pps`, `.pot`).

use std::collections::{BTreeMap, BTreeSet};

use arca_container::bytes::{slice, u16_le, u32_le};
use arca_container::cfb::CompoundFile;

use super::text::{Item, TextList, read_items, read_text_list};
use crate::PreviewError;

/// Revisions followed in the edit chain.
pub(super) const MAX_EDITS: usize = 4_096;
/// Entries of the persist directory.
pub(super) const MAX_PERSIST: usize = 1 << 20;
/// Nesting of containers.
pub(super) const MAX_DEPTH: usize = 24;
/// Records visited per presentation.
pub(super) const MAX_RECORDS: usize = 4 << 20;
/// Slides listed.
pub(super) const MAX_SLIDES: usize = 16_384;
/// Hyperlinks listed.
pub(super) const MAX_LINKS: usize = 4_096;
/// Shapes of a group looked at as the cells of a table.
pub(super) const MAX_TABLE_SHAPES: usize = 4_096;
/// Most Escher BLIP records indexed from the `Pictures` stream.
pub(super) const MAX_BLIPS: usize = 4_096;

pub(super) const RT_DOCUMENT: u16 = 0x03E8;
pub(super) const RT_DOCUMENT_ATOM: u16 = 0x03E9;
pub(super) const RT_SLIDE: u16 = 0x03EE;
pub(super) const RT_SLIDE_ATOM: u16 = 0x03EF;
pub(super) const RT_NOTES: u16 = 0x03F0;
pub(super) const RT_ENVIRONMENT: u16 = 0x03F2;
pub(super) const RT_SLIDE_PERSIST: u16 = 0x03F3;
pub(super) const RT_MAIN_MASTER: u16 = 0x03F8;
pub(super) const RT_SLIDE_SHOW_INFO: u16 = 0x03F9;
pub(super) const RT_EX_OBJ_LIST: u16 = 0x0409;
pub(super) const RT_PP_DRAWING: u16 = 0x040C;
pub(super) const RT_COLOR_SCHEME_ATOM: u16 = 0x07F0;
pub(super) const RT_CSTRING: u16 = 0x0FBA;
pub(super) const RT_EX_EMBED: u16 = 0x0FCC;
pub(super) const RT_EX_HYPERLINK_ATOM: u16 = 0x0FD3;
pub(super) const RT_EX_HYPERLINK: u16 = 0x0FD7;
pub(super) const RT_EX_CONTROL: u16 = 0x0FEE;
pub(super) const RT_LIST_WITH_TEXTS: u16 = 0x0FF0;
pub(super) const RT_USER_EDIT: u16 = 0x0FF5;
pub(super) const RT_EX_OLE_STORAGE: u16 = 0x1011;
pub(super) const RT_PERSIST_DIRECTORY: u16 = 0x1772;

pub(super) const ESC_DG_CONTAINER: u16 = 0xF002;
pub(super) const ESC_SPGR_CONTAINER: u16 = 0xF003;
pub(super) const ESC_SP_CONTAINER: u16 = 0xF004;
pub(super) const ESC_SPGR: u16 = 0xF009;
pub(super) const ESC_SP: u16 = 0xF00A;
pub(super) const ESC_OPT: u16 = 0xF00B;
pub(super) const ESC_CLIENT_TEXTBOX: u16 = 0xF00D;
pub(super) const ESC_CHILD_ANCHOR: u16 = 0xF00F;
pub(super) const ESC_CLIENT_ANCHOR: u16 = 0xF010;

/// `Current User` header token of an unencrypted presentation.
pub(super) const TOKEN_PLAIN: u32 = 0xE391_C05F;
/// `Current User` header token of an encrypted presentation.
pub(super) const TOKEN_ENCRYPTED: u32 = 0xF3D1_C4DF;

pub(super) fn malformed(why: &str) -> PreviewError {
    PreviewError::Malformed(format!("PowerPoint presentation: {why}"))
}

pub(super) fn usz(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

pub(super) fn i32_le(data: &[u8], at: usize) -> Option<i32> {
    u32_le(data, at).map(|v| i32::from_le_bytes(v.to_le_bytes()))
}

pub(super) fn i16_le(data: &[u8], at: usize) -> Option<i32> {
    u16_le(data, at).map(|v| i32::from(i16::from_le_bytes(v.to_le_bytes())))
}

pub(super) fn utf16_string(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .chunks_exact(2)
        .take(4_096)
        .map(|c| {
            u16::from_le_bytes([c.first().copied().unwrap_or(0), c.get(1).copied().unwrap_or(0)])
        })
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// One record: 8-byte header and body.
#[derive(Clone, Copy)]
pub(super) struct Rec<'a> {
    /// `recVer`; `0xF` marks a container.
    pub(super) ver: u8,
    /// `recInstance`.
    pub(super) inst: u16,
    /// `recType`.
    pub(super) typ: u16,
    pub(super) data: &'a [u8],
}

impl<'a> Rec<'a> {
    pub(super) fn children(&self) -> Recs<'a> {
        Recs { buf: self.data, pos: 0 }
    }
}

/// Iterates the records of a buffer; stops at the first header that does not fit.
pub(super) struct Recs<'a> {
    pub(super) buf: &'a [u8],
    pub(super) pos: usize,
}

impl<'a> Iterator for Recs<'a> {
    type Item = Rec<'a>;

    fn next(&mut self) -> Option<Rec<'a>> {
        let head = slice(self.buf, self.pos, 8)?;
        let ver_inst = u16_le(head, 0)?;
        let typ = u16_le(head, 2)?;
        let len = usz(u32_le(head, 4)?);
        let start = self.pos.checked_add(8)?;
        let end = start.checked_add(len)?;
        let data = self.buf.get(start..end)?;
        self.pos = end;
        Some(Rec { ver: u8::try_from(ver_inst & 0xF).unwrap_or(0), inst: ver_inst >> 4, typ, data })
    }
}

/// The record that starts at `offset`.
pub(super) fn record_at(buf: &[u8], offset: usize) -> Option<Rec<'_>> {
    Recs { buf, pos: offset }.next()
}

/// Metadata of one Escher BLIP record found in the `Pictures` stream.
pub(super) struct BlipMeta {
    pub(super) media: &'static str,
    pub(super) bytes: u64,
}

pub(super) fn blip_media(rec_type: u16) -> Option<&'static str> {
    match rec_type {
        0xF01A => Some("emf"),
        0xF01B => Some("wmf"),
        0xF01C => Some("pict"),
        0xF01D | 0xF02A => Some("jpeg"),
        0xF01E => Some("png"),
        0xF01F => Some("bmp"),
        0xF029 => Some("tiff"),
        _ => None,
    }
}

fn scan_picture_blips(data: &[u8], depth: usize, out: &mut Vec<BlipMeta>) {
    if depth > MAX_DEPTH || out.len() >= MAX_BLIPS {
        return;
    }
    for r in (Recs { buf: data, pos: 0 }) {
        if out.len() >= MAX_BLIPS {
            break;
        }
        if let Some(media) = blip_media(r.typ) {
            if !r.data.is_empty() {
                out.push(BlipMeta {
                    media,
                    bytes: u64::try_from(r.data.len()).unwrap_or(u64::MAX),
                });
            }
        } else if r.typ == 0xF007 {
            if let Some(&cb_name) = r.data.get(33) {
                let skip = 36usize.saturating_add(usize::from(cb_name));
                if let Some(inner) = r.data.get(skip..) {
                    scan_picture_blips(inner, depth.saturating_add(1), out);
                }
            }
        } else if r.ver == 0xF {
            scan_picture_blips(r.data, depth.saturating_add(1), out);
        }
    }
}

pub(super) fn collect_picture_blips(cf: &CompoundFile<'_>) -> Vec<BlipMeta> {
    let Some(idx) = cf.find("Pictures") else {
        return Vec::new();
    };
    let Ok(stream) = cf.read_stream(idx) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    scan_picture_blips(&stream, 0, &mut out);
    out
}

/// A shape's text with the shape's flags.
#[derive(Debug, Default)]
pub(super) struct Shape {
    pub(super) hidden: bool,
    pub(super) deleted: bool,
    pub(super) picture: bool,
    /// 1-based picture index (`pib`, property `0x0104`).
    pub(super) pib: u32,
    /// The shape stands for a group (it has no content of its own).
    pub(super) is_group: bool,
    /// Shape type (`msosptRectangle` 1, `msosptLine` 20, `msosptTextBox` 202, …).
    pub(super) kind: u16,
    /// The group the shape is in: 0 for the slide itself, otherwise a number per nested group.
    pub(super) group: u32,
    /// Left, top, right and bottom, in the units of the shape's group.
    pub(super) anchor: Option<[i32; 4]>,
    pub(super) items: Vec<Item>,
}

struct Walk<'a> {
    budget: &'a mut usize,
    groups: u32,
    out: &'a mut Vec<Shape>,
}

/// Reads the shapes of a drawing in document order.
fn walk_drawing(data: &[u8], depth: usize, budget: &mut usize, out: &mut Vec<Shape>) {
    let mut w = Walk { budget, groups: 0, out };
    walk(&mut w, data, depth, 0, false);
}

fn walk(w: &mut Walk<'_>, data: &[u8], depth: usize, group: u32, in_group: bool) {
    if depth > MAX_DEPTH {
        return;
    }
    for r in (Recs { buf: data, pos: 0 }) {
        if *w.budget == 0 {
            return;
        }
        *w.budget -= 1;
        if r.ver != 0xF {
            continue;
        }
        if r.typ == ESC_SP_CONTAINER {
            let mut shape = read_shape(&r);
            shape.group = group;
            w.out.push(shape);
        } else if r.typ == ESC_SPGR_CONTAINER {
            // The first group of a drawing is the slide; the ones inside it are real groups.
            if in_group {
                w.groups = w.groups.saturating_add(1);
                let id = w.groups;
                walk(w, r.data, depth + 1, id, true);
            } else {
                walk(w, r.data, depth + 1, 0, true);
            }
        } else {
            walk(w, r.data, depth + 1, group, in_group);
        }
    }
}

pub(super) fn read_anchor(r: &Rec<'_>) -> Option<[i32; 4]> {
    match (r.typ, r.data.len()) {
        // Inside a group: left, top, right, bottom.
        (ESC_CHILD_ANCHOR, 16) => {
            Some([i32_le(r.data, 0)?, i32_le(r.data, 4)?, i32_le(r.data, 8)?, i32_le(r.data, 12)?])
        }
        // On the slide: top, left, right, bottom, as 16 or 32 bits.
        (ESC_CLIENT_ANCHOR, 8) => {
            let (t, l, rt, b) =
                (i16_le(r.data, 0)?, i16_le(r.data, 2)?, i16_le(r.data, 4)?, i16_le(r.data, 6)?);
            Some([l, t, rt, b])
        }
        (ESC_CLIENT_ANCHOR, 16) => {
            let (t, l, rt, b) =
                (i32_le(r.data, 0)?, i32_le(r.data, 4)?, i32_le(r.data, 8)?, i32_le(r.data, 12)?);
            Some([l, t, rt, b])
        }
        _ => None,
    }
}

fn read_shape(sp: &Rec<'_>) -> Shape {
    let mut shape = Shape::default();
    for r in sp.children() {
        match r.typ {
            ESC_SP => {
                shape.kind = r.inst;
                let flags = u32_le(r.data, 4).unwrap_or(0);
                // fGroup, fDeleted
                shape.is_group = flags & 0x01 != 0;
                shape.deleted |= flags & 0x08 != 0;
            }
            ESC_OPT => {
                let count = usize::from(r.inst).min(r.data.len() / 6);
                for i in 0..count {
                    let at = i * 6;
                    let (Some(opid), Some(op)) = (u16_le(r.data, at), u32_le(r.data, at + 2))
                    else {
                        break;
                    };
                    match opid & 0x3FFF {
                        // Group-shape booleans: fHidden with its "use" bit.
                        0x03BF => shape.hidden |= op & 0x0002_0002 == 0x0002_0002,
                        // pib: the shape shows a picture (1-based BLIP index).
                        0x0104 => {
                            shape.picture = true;
                            shape.pib = op;
                        }
                        _ => {}
                    }
                }
            }
            ESC_CHILD_ANCHOR | ESC_CLIENT_ANCHOR => {
                if let Some(a) = read_anchor(&r) {
                    shape.anchor = Some(a);
                }
            }
            ESC_CLIENT_TEXTBOX => shape.items.extend(read_items(r.children())),
            _ => {}
        }
    }
    shape
}

#[derive(Debug, Default)]
pub(super) struct SlideText {
    pub(super) hidden: bool,
    pub(super) shapes: Vec<Shape>,
}

pub(super) fn read_slide(rec: &Rec<'_>, budget: &mut usize) -> SlideText {
    let mut s = SlideText::default();
    for r in rec.children() {
        match r.typ {
            // fHidden
            RT_SLIDE_SHOW_INFO => s.hidden = u16_le(r.data, 10).is_some_and(|f| f & 0x0004 != 0),
            RT_PP_DRAWING => walk_drawing(r.data, 0, budget, &mut s.shapes),
            _ => {}
        }
    }
    s
}

pub(super) fn read_notes(rec: &Rec<'_>, budget: &mut usize) -> Vec<Shape> {
    let mut shapes = Vec::new();
    for r in rec.children() {
        if r.typ == RT_PP_DRAWING {
            walk_drawing(r.data, 0, budget, &mut shapes);
        }
    }
    shapes
}

// ---------------------------------------------------------------------------------------------
// Edit chain and document planning

pub(super) struct Edits {
    /// Persist id -> offset of the record, newest revision wins.
    pub(super) persist: BTreeMap<u32, usize>,
    /// Persist id of the document container in the newest revision.
    pub(super) doc_ref: u32,
}

pub(super) fn read_edits(
    stream: &[u8],
    current_edit: usize,
) -> Result<Option<Edits>, PreviewError> {
    let mut chain: Vec<(usize, u32)> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut offset = current_edit;
    while chain.len() < MAX_EDITS && seen.insert(offset) {
        let Some(r) = record_at(stream, offset) else {
            break;
        };
        if r.typ != RT_USER_EDIT {
            break;
        }
        // An optional trailing persist id marks a presentation encrypted with a session key.
        if r.data.len() >= 0x20 && u32_le(r.data, 28).unwrap_or(0) != 0 {
            return Err(PreviewError::Encrypted);
        }
        let (Some(last), Some(dir), Some(doc)) =
            (u32_le(r.data, 8), u32_le(r.data, 12), u32_le(r.data, 16))
        else {
            break;
        };
        chain.push((usz(dir), doc));
        if last == 0 {
            break;
        }
        offset = usz(last);
    }
    let Some(&(_, doc_ref)) = chain.first() else {
        return Ok(None);
    };
    let mut persist = BTreeMap::new();
    // Oldest first, so that newer revisions replace older ones.
    for &(dir, _) in chain.iter().rev() {
        let Some(r) = record_at(stream, dir) else {
            continue;
        };
        if r.typ != RT_PERSIST_DIRECTORY {
            continue;
        }
        let mut pos = 0usize;
        while let Some(head) = u32_le(r.data, pos) {
            pos += 4;
            let first = head & 0x000F_FFFF;
            let count = usz(head >> 20);
            for i in 0..count {
                let Some(off) = u32_le(r.data, pos + i * 4) else {
                    break;
                };
                if persist.len() >= MAX_PERSIST {
                    break;
                }
                persist.insert(first.saturating_add(u32::try_from(i).unwrap_or(0)), usz(off));
            }
            pos = pos.saturating_add(count.saturating_mul(4));
        }
    }
    Ok(Some(Edits { persist, doc_ref }))
}

/// Reads `PowerPoint Document` and checks `Current User` for encryption and the newest edit offset.
pub(super) fn open_document_stream(
    cf: &CompoundFile<'_>,
) -> Result<(Vec<u8>, Option<usize>), PreviewError> {
    let idx = cf
        .find("PowerPoint Document")
        .ok_or_else(|| malformed("the PowerPoint Document stream is missing"))?;
    let stream = cf
        .read_stream(idx)
        .map_err(|e| PreviewError::Malformed(format!("PowerPoint presentation: {e}")))?;

    let mut current_edit: Option<usize> = None;
    if let Some(cu) = cf.find("Current User")
        && let Ok(user) = cf.read_stream(cu)
    {
        match u32_le(&user, 12) {
            Some(TOKEN_ENCRYPTED) => return Err(PreviewError::Encrypted),
            Some(TOKEN_PLAIN) => current_edit = u32_le(&user, 16).map(usz),
            _ => {}
        }
    }
    Ok((stream, current_edit))
}

/// Follows the edit chain (if valid) to locate the active `RT_DOCUMENT` container.
pub(super) fn resolve_doc<'a>(
    stream: &'a [u8],
    current_edit: Option<usize>,
) -> Result<(Option<Edits>, Option<Rec<'a>>), PreviewError> {
    let edits = match current_edit {
        Some(off) => read_edits(stream, off)?,
        None => None,
    };
    let from_chain = edits
        .as_ref()
        .and_then(|e| e.persist.get(&e.doc_ref).copied())
        .and_then(|off| record_at(stream, off))
        .filter(|r| r.typ == RT_DOCUMENT);
    Ok(match from_chain {
        Some(r) => (edits, Some(r)),
        None => {
            (None, Recs { buf: stream, pos: 0 }.take(MAX_RECORDS).find(|r| r.typ == RT_DOCUMENT))
        }
    })
}

/// A slide with the notes page and text lists that belong to it.
pub(super) struct Plan<'a> {
    pub(super) offset: usize,
    pub(super) slide: Rec<'a>,
    pub(super) outline: Vec<Item>,
    pub(super) notes: Option<(Rec<'a>, Vec<Item>)>,
}

#[derive(Default)]
pub(super) struct DocInfo {
    pub(super) slide_list: TextList,
    pub(super) notes_list: TextList,
    pub(super) links: Vec<(String, String)>,
    /// Where each hyperlink (by the id that texts refer to it with) leads.
    pub(super) link_targets: BTreeMap<u32, String>,
    pub(super) embedded: bool,
}

/// Slide dimensions `(width, height)` in points from `DocumentAtom` (`0x03E9`), where coordinates
/// are stored in master units (576 per inch = 8 per point).
pub(super) fn document_slide_size(doc: &Rec<'_>) -> Option<(f64, f64)> {
    let atom = doc.children().take(MAX_RECORDS).find(|r| r.typ == RT_DOCUMENT_ATOM)?;
    let w = f64::from(i32_le(atom.data, 0)?) / 8.0;
    let h = f64::from(i32_le(atom.data, 4)?) / 8.0;
    if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 { Some((w, h)) } else { None }
}

pub(super) fn read_document(doc: &Rec<'_>) -> DocInfo {
    let mut info = DocInfo::default();
    for r in doc.children().take(MAX_RECORDS) {
        match r.typ {
            RT_LIST_WITH_TEXTS => match r.inst {
                0 => info.slide_list = read_text_list(&r),
                2 => info.notes_list = read_text_list(&r),
                _ => {}
            },
            RT_EX_OBJ_LIST => {
                for e in r.children().take(MAX_RECORDS) {
                    match e.typ {
                        RT_EX_HYPERLINK => {
                            if info.links.len() >= MAX_LINKS {
                                continue;
                            }
                            let (mut name, mut target, mut location) =
                                (String::new(), String::new(), String::new());
                            let mut id = 0u32;
                            for c in e.children() {
                                if c.typ == RT_EX_HYPERLINK_ATOM {
                                    id = u32_le(c.data, 0).unwrap_or(0);
                                }
                                if c.typ != RT_CSTRING {
                                    continue;
                                }
                                match c.inst {
                                    0 => name = utf16_string(c.data),
                                    1 => target = utf16_string(c.data),
                                    _ => location = utf16_string(c.data),
                                }
                            }
                            if !location.is_empty() && target.is_empty() {
                                target = location;
                            } else if !location.is_empty() {
                                target = format!("{target}#{location}");
                            }
                            if id != 0 && !target.is_empty() {
                                info.link_targets.insert(id, target.clone());
                            }
                            if !target.is_empty() || !name.is_empty() {
                                info.links.push((name, target));
                            }
                        }
                        RT_EX_EMBED | RT_EX_CONTROL | RT_EX_OLE_STORAGE => info.embedded = true,
                        _ => {}
                    }
                }
            }
            RT_EX_OLE_STORAGE | RT_EX_EMBED => info.embedded = true,
            _ => {}
        }
    }
    info
}

/// Slides and notes as the newest revision lists them.
pub(super) fn plan_from_edits<'a>(
    stream: &'a [u8],
    edits: &Edits,
    info: &DocInfo,
) -> Vec<Plan<'a>> {
    let mut out = Vec::new();
    for group in info.slide_list.iter().take(MAX_SLIDES) {
        let Some(&offset) = edits.persist.get(&group.persist) else {
            continue;
        };
        let Some(slide) = record_at(stream, offset).filter(|r| r.typ == RT_SLIDE) else {
            continue;
        };
        let notes_ref = slide
            .children()
            .find(|r| r.typ == RT_SLIDE_ATOM)
            .and_then(|r| u32_le(r.data, 16))
            .unwrap_or(0);
        // `notesIdRef` is the `slideId` of the notes page.
        let notes = (notes_ref != 0)
            .then(|| {
                let g = info.notes_list.iter().find(|g| g.slide_id == notes_ref)?;
                let off = *edits.persist.get(&g.persist)?;
                let rec = record_at(stream, off).filter(|r| r.typ == RT_NOTES)?;
                Some((rec, g.items.clone()))
            })
            .flatten();
        out.push(Plan { offset, slide, outline: group.items.clone(), notes });
    }
    out
}

/// Slides and notes in file order, for files whose edit chain is damaged.
pub(super) fn plan_from_scan<'a>(stream: &'a [u8], info: &DocInfo) -> Vec<Plan<'a>> {
    let mut slides: Vec<(usize, Rec<'a>)> = Vec::new();
    let mut notes: Vec<Rec<'a>> = Vec::new();
    let mut it = Recs { buf: stream, pos: 0 };
    let mut n = 0usize;
    loop {
        let at = it.pos;
        let Some(r) = it.next() else { break };
        n += 1;
        if n > MAX_RECORDS || slides.len() >= MAX_SLIDES {
            break;
        }
        match r.typ {
            RT_SLIDE => slides.push((at, r)),
            RT_NOTES => notes.push(r),
            _ => {}
        }
    }
    let mut notes_iter = notes.into_iter();
    let mut notes_lists = info.notes_list.iter();
    slides
        .into_iter()
        .enumerate()
        .map(|(i, (offset, slide))| {
            let outline = info.slide_list.get(i).map(|g| g.items.clone()).unwrap_or_default();
            let has_notes = slide
                .children()
                .find(|r| r.typ == RT_SLIDE_ATOM)
                .and_then(|r| u32_le(r.data, 16))
                .unwrap_or(0)
                != 0;
            let notes = has_notes
                .then(|| {
                    let rec = notes_iter.next()?;
                    let items = notes_lists.next().map(|g| g.items.clone()).unwrap_or_default();
                    Some((rec, items))
                })
                .flatten();
            Plan { offset, slide, outline, notes }
        })
        .collect()
}

/// EMUs per point (914400 per inch / 72 pt per inch).
pub(super) const EMU_PER_PT: f64 = 12_700.0;
/// Default Office colour scheme used when no `ColorSchemeAtom` is present.
pub(super) const DEFAULT_SCHEME: [u32; 8] = [
    0x00FF_FFFF,
    0x0000_0000,
    0x0080_8080,
    0x0000_0000,
    0x00BB_E0E3,
    0x0033_3399,
    0x0000_9999,
    0x0099_CC00,
];

/// Reads the 8-entry RGB table from a `ColorSchemeAtom` (`0x07F0`).
pub(super) fn read_color_scheme(rec: &Rec<'_>) -> Option<[u32; 8]> {
    let atom = rec.children().take(MAX_RECORDS).find(|r| r.typ == RT_COLOR_SCHEME_ATOM)?;
    if atom.data.len() < 32 {
        return None;
    }
    let mut out = DEFAULT_SCHEME;
    for (i, slot) in out.iter_mut().enumerate() {
        let at = i.saturating_mul(4);
        let r = u32::from(*atom.data.get(at)?);
        let g = u32::from(*atom.data.get(at.saturating_add(1))?);
        let b = u32::from(*atom.data.get(at.saturating_add(2))?);
        *slot = (r << 16) | (g << 8) | b;
    }
    Some(out)
}

/// Visual properties parsed from an Escher `OfficeArtFOPT` (`0xF00B`) record.
#[derive(Debug, Default)]
pub(super) struct OptProps {
    pub(super) rotation_deg: f64,
    pub(super) insets: [Option<f64>; 4],
    pub(super) anchor_text: u32,
    pub(super) pib: Option<u32>,
    pub(super) fill_type: Option<u32>,
    pub(super) fill_color: Option<u32>,
    pub(super) fill_opacity: f64,
    pub(super) filled: Option<bool>,
    pub(super) line_color: Option<u32>,
    pub(super) line_opacity: f64,
    pub(super) line_width_pt: Option<f64>,
    pub(super) line_dash: u32,
    pub(super) stroked: Option<bool>,
    pub(super) hidden: bool,
}

impl OptProps {
    fn from_rec(r: &Rec<'_>) -> Self {
        let mut o = Self { fill_opacity: 1.0, line_opacity: 1.0, ..Self::default() };
        let count = usize::from(r.inst).min(r.data.len() / 6);
        for i in 0..count {
            let at = i.saturating_mul(6);
            let (Some(opid), Some(op)) = (u16_le(r.data, at), u32_le(r.data, at + 2)) else {
                break;
            };
            match opid & 0x3FFF {
                0x0004 => {
                    let deg = f64::from(i32::from_le_bytes(op.to_le_bytes())) / 65_536.0;
                    o.rotation_deg = if deg.is_finite() { deg } else { 0.0 };
                }
                0x0081..=0x0084 => {
                    if let Some(s) = o.insets.get_mut(usize::from((opid & 0x3FFF) - 0x0081)) {
                        *s = Some((f64::from(op) / EMU_PER_PT).max(0.0));
                    }
                }
                0x0087 => o.anchor_text = op,
                0x0104 => o.pib = Some(op),
                0x0180 => o.fill_type = Some(op),
                0x0181 => o.fill_color = Some(op),
                0x0182 => o.fill_opacity = (f64::from(op) / 65_536.0).clamp(0.0, 1.0),
                0x01BF if op & 0x0010_0000 != 0 => o.filled = Some(op & 0x0010 != 0),
                0x01C0 => o.line_color = Some(op),
                0x01C1 => o.line_opacity = (f64::from(op) / 65_536.0).clamp(0.0, 1.0),
                0x01CB => o.line_width_pt = Some((f64::from(op) / EMU_PER_PT).clamp(0.0, 200.0)),
                0x01CE => o.line_dash = op,
                0x01FF if op & 0x0008_0000 != 0 => o.stroked = Some(op & 0x0008 != 0),
                0x03BF => o.hidden |= op & 0x0002_0002 == 0x0002_0002,
                _ => {}
            }
        }
        o
    }
}

/// Geometry and styling container parsed from one Escher `SpContainer` (`0xF004`).
pub(super) struct DrawShape<'a> {
    pub(super) kind: u16,
    pub(super) flags: u32,
    pub(super) opt: OptProps,
    pub(super) spgr: Option<[i32; 4]>,
    pub(super) anchor: Option<[i32; 4]>,
    pub(super) textbox: Option<Rec<'a>>,
}

pub(super) fn parse_draw_shape<'a>(sp: &Rec<'a>) -> DrawShape<'a> {
    let mut s = DrawShape {
        kind: 0,
        flags: 0,
        opt: OptProps { fill_opacity: 1.0, line_opacity: 1.0, ..OptProps::default() },
        spgr: None,
        anchor: None,
        textbox: None,
    };
    for r in sp.children() {
        match r.typ {
            ESC_SP => {
                s.kind = r.inst;
                s.flags = u32_le(r.data, 4).unwrap_or(0);
            }
            ESC_OPT => s.opt = OptProps::from_rec(&r),
            ESC_SPGR if r.data.len() == 16 => {
                if let (Some(l), Some(t), Some(rt), Some(b)) =
                    (i32_le(r.data, 0), i32_le(r.data, 4), i32_le(r.data, 8), i32_le(r.data, 12))
                {
                    s.spgr = Some([l, t, rt, b]);
                }
            }
            ESC_CHILD_ANCHOR | ESC_CLIENT_ANCHOR => {
                if let Some(a) = read_anchor(&r) {
                    s.anchor = Some(a);
                }
            }
            ESC_CLIENT_TEXTBOX => s.textbox = Some(r),
            _ => {}
        }
    }
    s
}

/// Offsets of every slide record in the stream, current or not.
pub(super) fn all_slide_offsets(stream: &[u8]) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let mut it = Recs { buf: stream, pos: 0 };
    let mut n = 0usize;
    loop {
        let at = it.pos;
        let Some(r) = it.next() else { break };
        n += 1;
        if n > MAX_RECORDS {
            break;
        }
        if r.typ == RT_SLIDE {
            out.insert(at);
        }
    }
    out
}
