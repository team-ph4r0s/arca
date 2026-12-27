// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! The page view of text documents (DOCX, ODT, RTF, DOC) and of binary presentations (PPT).
//!
//! These formats are read into the common [`Preview`](crate::model::Preview) first; this module
//! lays that text out on pages: the document's own page setup (or A4 sheets) for documents, 4:3
//! slides for presentations. It is a layout of the *reading view*, so it shows what the viewer
//! found in the file (colours, sizes, indents, line spacing, rules down the margin, tables,
//! footnotes, running headers and footers) and marks the page approximate for the person.
//!
//! The output is the same inert drawing as every other page ([`PageModel`]): text runs with a
//! position and a width, rectangles and lines, and pictures as placeholders. Nothing is decoded
//! and nothing is loaded.
//!
//! Colours the document gives to text are used only where they stay readable on a white sheet:
//! white or nearly white text is drawn in the viewer's own colour, so a colour can decorate text
//! but never hide it.

#![allow(
    clippy::cast_possible_truncation,
    reason = "text widths are measured in f64 and drawn in f32 points"
)]

mod layout;
mod table;

use std::collections::HashMap;

use crate::model::{
    Block, IMAGE_NONE, ImageInfo, PageSetup, ParaStyle, Paragraph, Preview, Section, SectionKind,
};
use crate::page::{MAX_PRIMS, PageModel, Prim};
use crate::slide_draw::{RunStyle, text_width};
use crate::{PreviewError, PreviewPolicy};

use layout::{
    A4, BODY, DIM, Deco, MARGIN, ParaBox, SLIDE, SLIDE_MARGIN, boxes_height, finite_or, layout_para,
};
#[cfg(test)]
use layout::{DEFAULT_TABLE_BORDER, INK, TABLE_BORDERLESS};
use table::{image_deco, picture_label, picture_size};

/// Pages laid out for one document.
/// Pages paired with their own sheet size `(width, height)`.
type PageList = Vec<(Vec<Prim>, (f32, f32))>;

const MAX_PAGES: usize = 2_000;
/// Maximum number of footnote paragraphs placed at the bottom of pages.
const MAX_FOOTNOTES: usize = 256;
/// Maximum fraction of body height reserved for footnotes on one page.
const MAX_FOOTNOTE_RATIO: f32 = 0.35;
/// Vertical space above the footnote separator rule and between rule and footnote text.
const FOOTNOTE_RULE_PAD: f32 = 8.0;
/// Maximum natural-size picture lookups per document.
const MAX_NATURAL_LOOKUPS: usize = 512;

/// A header or footer laid out once for the width of the text area.
#[derive(Debug, Default)]
struct Running {
    header: Vec<ParaBox>,
    footer: Vec<ParaBox>,
}

/// A footnote waiting to be attached to the page that references it.
struct FootnoteEntry {
    marker: String,
    para: Paragraph,
    placed: bool,
}

impl FootnoteEntry {
    fn matches_text(&self, text: &str) -> bool {
        if self.marker.is_empty() {
            return false;
        }
        if self.marker.starts_with('[') && self.marker.ends_with(']') {
            text.contains(self.marker.as_str())
        } else {
            let needle = format!("[{}]", self.marker);
            text.contains(needle.as_str())
        }
    }
}

struct Pager {
    size: (f32, f32),
    /// Margins: left, right, top, bottom.
    m: [f32; 4],
    /// Number of text columns, the gap between them and the one being filled.
    cols: usize,
    gap: f32,
    col: usize,
    /// Closed pages paired with their own sheet size `(width, height)`.
    pages: Vec<(Vec<Prim>, (f32, f32))>,
    cur: Vec<Prim>,
    y: f32,
    truncated: bool,
    /// Only one page may be made (a slide): whatever does not fit is dropped.
    single: bool,
    overflow: bool,
    /// Running header and footer, and whether pages are numbered.
    running: Running,
    numbered: bool,
    /// Footnotes laid out on the current page and height reserved above the bottom margin.
    page_footnotes: Vec<ParaBox>,
    footnote_reserved: f32,
    /// Footnotes that did not fit on the referencing page, carried onto the next page.
    overflow_footnotes: Vec<ParaBox>,
    /// Unplaced footnote entries collected from `SectionKind::Notes`.
    footnotes: Vec<FootnoteEntry>,
    /// Pixel sizes of pictures whose size the document did not give, by picture id.
    natural: HashMap<u32, (u32, u32)>,
}

impl Pager {
    fn new(size: (f32, f32), margin: f32, single: bool) -> Self {
        Self {
            size,
            m: [margin; 4],
            cols: 1,
            gap: 0.0,
            col: 0,
            pages: Vec::new(),
            cur: Vec::new(),
            y: margin,
            truncated: false,
            single,
            overflow: false,
            running: Running::default(),
            numbered: false,
            page_footnotes: Vec::new(),
            footnote_reserved: 0.0,
            overflow_footnotes: Vec::new(),
            footnotes: Vec::new(),
            natural: HashMap::new(),
        }
    }

    /// A pager for the page the document describes (A4 and the viewer's margins where it says
    /// nothing).
    fn for_page(setup: &PageSetup, base: f32) -> Self {
        let mut p = Self::new(A4, MARGIN, false);
        p.apply_page_setup(setup, base);
        p
    }

    /// Applies `setup` (sheet size, orientation, margins, columns, running header/footer) for the
    /// section starting on the current page.
    fn apply_page_setup(&mut self, setup: &PageSetup, base: f32) {
        let sane = |v: u16, lo: f32, hi: f32| {
            let v = f32::from(v);
            if v >= lo && v <= hi { Some(v) } else { None }
        };
        let size = match (sane(setup.width, 200.0, 2000.0), sane(setup.height, 200.0, 2000.0)) {
            (Some(w), Some(h)) => (w, h),
            _ => A4,
        };
        let any_margin = setup.left | setup.right | setup.top | setup.bottom != 0;
        let margin = |v: u16, dim: f32| {
            if any_margin { f32::from(v).clamp(14.0, dim * 0.35) } else { MARGIN }
        };
        self.size = size;
        self.m = [
            margin(setup.left, size.0),
            margin(setup.right, size.0),
            margin(setup.top, size.1),
            margin(setup.bottom, size.1),
        ];
        self.numbered = true;
        let text_w = (size.0 - self.m[0] - self.m[1]).max(24.0);
        let cols = usize::from(setup.columns.clamp(1, 6));
        let gap = if setup.gap > 0 { f32::from(setup.gap).min(80.0) } else { 18.0 };
        if cols > 1 && (text_w - gap * (cols as f32 - 1.0)) / cols as f32 >= 80.0 {
            self.cols = cols;
            self.gap = gap;
        } else {
            self.cols = 1;
            self.gap = 0.0;
        }
        self.col = 0;
        let lay = |paras: &[Paragraph]| -> Vec<ParaBox> {
            paras.iter().take(6).map(|q| layout_para(q, self.m[0], text_w, base)).collect()
        };
        let header = lay(&setup.header);
        let footer = lay(&setup.footer);
        // Ensure tall running headers/footers never overlap body text.
        if !header.is_empty() {
            let need = boxes_height(&header) + 8.0;
            if need > self.m[2] {
                self.m[2] = need.min(size.1 * 0.35);
            }
        }
        if !footer.is_empty() {
            let need = boxes_height(&footer) + 8.0;
            if need > self.m[3] {
                self.m[3] = need.min(size.1 * 0.35);
            }
        }
        self.running = Running { header, footer };
        self.y = self.m[2];
    }

    fn top(&self) -> f32 {
        self.m[2]
    }

    fn bottom(&self) -> f32 {
        (self.size.1 - self.m[3] - self.footnote_reserved).max(self.top() + 1.0)
    }

    /// The width of a column.
    fn col_width(&self) -> f32 {
        let text = (self.size.0 - self.m[0] - self.m[1]).max(24.0);
        let cols = self.cols.max(1) as f32;
        ((text - self.gap * (cols - 1.0)) / cols).max(24.0)
    }

    /// How far the column being filled lies right of the first one.
    fn dx(&self) -> f32 {
        self.col as f32 * (self.col_width() + self.gap)
    }

    /// Emits a decoration into the current page, enforcing the per-page [`MAX_PRIMS`] limit.
    fn emit_deco(&mut self, deco: Deco, dx: f32, dy: f32) {
        if self.cur.len() >= MAX_PRIMS {
            self.truncated = true;
            return;
        }
        deco.emit_owned(dx, dy, &mut self.cur);
    }

    fn emit_deco_ref(&mut self, deco: &Deco, dx: f32, dy: f32) {
        if self.cur.len() >= MAX_PRIMS {
            self.truncated = true;
            return;
        }
        deco.emit(dx, dy, &mut self.cur);
    }

    /// Returns whether the current page has content emitted on it.
    fn has_content(&self) -> bool {
        self.y > self.top() || self.col > 0 || !self.cur.is_empty()
    }

    /// Maximum vertical space available for footnotes on the current page.
    fn max_footnote_zone(&self) -> f32 {
        ((self.size.1 - self.m[2] - self.m[3]) * MAX_FOOTNOTE_RATIO).max(0.0)
    }

    /// Queues a footnote box onto the current page's footnote zone or defers it to the next page.
    fn place_footnote_box(&mut self, fbox: ParaBox) {
        let pad = if self.page_footnotes.is_empty() { FOOTNOTE_RULE_PAD } else { 0.0 };
        let fh = boxes_height(std::slice::from_ref(&fbox)) + pad;
        let max_zone = self.max_footnote_zone();
        if self.footnote_reserved + fh <= max_zone && self.y <= self.bottom() - fh {
            self.footnote_reserved += fh;
            self.page_footnotes.push(fbox);
        } else {
            self.overflow_footnotes.push(fbox);
        }
    }

    /// Pulls deferred footnotes onto the fresh current page.
    fn drain_overflow_footnotes(&mut self) {
        let mut pending = std::mem::take(&mut self.overflow_footnotes);
        let mut still = Vec::new();
        for fbox in pending.drain(..) {
            let pad = if self.page_footnotes.is_empty() { FOOTNOTE_RULE_PAD } else { 0.0 };
            let fh = boxes_height(std::slice::from_ref(&fbox)) + pad;
            let max_zone = self.max_footnote_zone();
            if self.footnote_reserved + fh <= max_zone {
                self.footnote_reserved += fh;
                self.page_footnotes.push(fbox);
            } else {
                still.push(fbox);
            }
        }
        self.overflow_footnotes = still;
    }

    /// Attaches any unplaced footnotes referenced by `p`.
    fn match_footnotes(&mut self, p: &Paragraph, base: f32) {
        if self.footnotes.is_empty() || self.single {
            return;
        }
        let text_w = (self.size.0 - self.m[0] - self.m[1]).max(24.0);
        let joined = p.text();
        let mut to_place = Vec::new();
        for entry in &mut self.footnotes {
            if !entry.placed && entry.matches_text(&joined) {
                entry.placed = true;
                to_place.push(entry.para.clone());
            }
        }
        for fp in to_place {
            let fbox = layout_para(&fp, self.m[0], text_w, base);
            self.place_footnote_box(fbox);
        }
    }

    /// Places any remaining footnotes that were not matched inline (or overflowed earlier pages).
    fn flush_remaining_footnotes(&mut self, base: f32) {
        if self.single {
            return;
        }
        let text_w = (self.size.0 - self.m[0] - self.m[1]).max(24.0);
        let remaining: Vec<Paragraph> = self
            .footnotes
            .iter_mut()
            .filter(|e| !e.placed)
            .map(|e| {
                e.placed = true;
                e.para.clone()
            })
            .collect();
        for fp in remaining {
            let fbox = layout_para(&fp, self.m[0], text_w, base);
            self.place_footnote_box(fbox);
        }
        let mut guard = 0usize;
        while !self.overflow_footnotes.is_empty() && !self.full() && guard < MAX_FOOTNOTES {
            guard = guard.saturating_add(1);
            self.col = self.cols.saturating_sub(1);
            self.page_break();
        }
    }

    fn emit_running_boxes(&mut self, boxes: &[ParaBox], mut y: f32, limit: f32) {
        let start = y;
        for b in boxes {
            for line in &b.lines {
                if y + line.h > limit && y > start {
                    break;
                }
                for d in &line.decos {
                    self.emit_deco_ref(d, 0.0, y);
                }
                y += line.h;
            }
            y += b.after;
        }
    }

    /// Draws the running header, footnotes, footer and page number on the page being closed.
    fn seal(&mut self) {
        if self.single {
            return;
        }
        let number = self.pages.len().saturating_add(1);
        let (left, right) = (self.m[0], self.size.0 - self.m[1]);
        let text_w = (right - left).max(24.0);

        // Running header (kept strictly above the top body margin).
        let head_h = boxes_height(&self.running.header);
        let head_limit = (self.m[2] - 2.0).max(0.0);
        let hy = ((self.m[2] - head_h) / 2.0).max(6.0);
        let head_boxes = std::mem::take(&mut self.running.header);
        self.emit_running_boxes(&head_boxes, hy, head_limit);
        self.running.header = head_boxes;

        // Footnotes (strictly between body bottom and footer margin).
        if !self.page_footnotes.is_empty() {
            let fn_top = (self.size.1 - self.m[3] - self.footnote_reserved).max(self.top());
            let fn_limit = (self.size.1 - self.m[3] - 1.0).max(fn_top);
            let rule_w = (text_w * 0.35).min(144.0);
            self.emit_deco(
                Deco::Line {
                    x1: left,
                    y1: fn_top + 4.0,
                    x2: left + rule_w,
                    y2: fn_top + 4.0,
                    color: DIM,
                    width: 0.5,
                },
                0.0,
                0.0,
            );
            let fn_boxes = std::mem::take(&mut self.page_footnotes);
            self.emit_running_boxes(&fn_boxes, fn_top + FOOTNOTE_RULE_PAD, fn_limit);
        }

        // Running footer (kept strictly inside the bottom margin).
        let foot_h = boxes_height(&self.running.footer);
        let zone_top = self.size.1 - self.m[3];
        let foot_top = (zone_top + 2.0).min(self.size.1);
        let first_line = if foot_h + 4.0 < self.m[3] {
            zone_top + ((self.m[3] - foot_h) / 2.0).max(2.0)
        } else {
            foot_top
        };
        let foot_boxes = std::mem::take(&mut self.running.footer);
        self.emit_running_boxes(&foot_boxes, first_line, self.size.1 - 1.0);
        self.running.footer = foot_boxes;

        // Page number.
        if self.numbered && self.cur.len() < MAX_PRIMS {
            let label = number.to_string();
            let st = RunStyle::plain(9.0, DIM);
            let w = finite_or(text_width(&label, &st) as f32, 0.0).max(0.0);
            let (x, ny) = if self.running.footer.is_empty() {
                ((left + right - w) / 2.0, zone_top + (self.m[3] / 2.0 - 4.0).max(2.0))
            } else {
                (right - w, first_line)
            };
            self.cur.push(Prim::Text {
                x: finite_or(x, 0.0),
                y: finite_or(ny + 9.0 * 0.95, 0.0),
                size: 9.0,
                angle: 0.0,
                width: w,
                style: 0,
                color: DIM,
                text: label,
            });
        }
    }

    /// Moves to the next column, or to the next page after the last column.
    fn page_break(&mut self) {
        if self.single {
            self.overflow = true;
            return;
        }
        if self.col.saturating_add(1) < self.cols {
            self.col = self.col.saturating_add(1);
            self.y = self.top();
            return;
        }
        if self.pages.len() >= MAX_PAGES {
            self.truncated = true;
            return;
        }
        self.seal();
        self.pages.push((std::mem::take(&mut self.cur), self.size));
        self.col = 0;
        self.footnote_reserved = 0.0;
        self.page_footnotes.clear();
        self.y = self.top();
        self.drain_overflow_footnotes();
    }

    fn full(&self) -> bool {
        self.truncated || self.overflow
    }

    /// Puts a paragraph on the page(s), a line at a time.
    fn put_para(&mut self, mut b: ParaBox, x0: f32, width: f32) {
        if self.y > self.top() {
            self.y += b.before;
        }
        let mut seg_top = self.y;
        let mut seg_open = false;
        let lines = std::mem::take(&mut b.lines);
        for line in lines {
            if self.full() {
                return;
            }
            if self.y + line.h > self.bottom() && self.y > self.top() {
                self.close_border(&b, x0, width, seg_top);
                self.page_break();
                if self.full() {
                    return;
                }
                seg_top = self.y;
            }
            seg_open = true;
            let dx = self.dx();
            let line_y = self.y;
            for d in line.decos {
                self.emit_deco(d, dx, line_y);
            }
            self.y += line.h;
        }
        if seg_open {
            self.close_border(&b, x0, width, seg_top);
        }
        self.y += b.after;
    }

    /// The rule down the margin of a paragraph, or the frame around it, for the part on this page.
    fn close_border(&mut self, b: &ParaBox, x0: f32, width: f32, top: f32) {
        if b.border == 0 || self.y <= top {
            return;
        }
        let dx = self.dx();
        if b.boxed {
            self.emit_deco(
                Deco::Rect {
                    x: x0 - 2.0,
                    y: top - 1.0,
                    w: width + 4.0,
                    h: self.y - top + 2.0,
                    fill: 0,
                    stroke: b.border,
                },
                dx,
                0.0,
            );
        } else {
            self.emit_deco(
                Deco::Rect {
                    x: b.text_left - 7.0,
                    y: top,
                    w: 2.0,
                    h: self.y - top,
                    fill: b.border,
                    stroke: 0,
                },
                dx,
                0.0,
            );
        }
    }

    fn put_picture(&mut self, info: &ImageInfo, x0: f32, width: f32) {
        let room = (self.bottom() - self.top()).max(40.0);
        let (w, h) = picture_size(info, width, room, &self.natural);
        if self.y + h > self.bottom() && self.y > self.top() {
            self.page_break();
        }
        if self.full() {
            return;
        }
        let dx = self.dx();
        let y = self.y;
        self.emit_deco(image_deco(x0, 0.0, w, h, picture_label(info), info.id), dx, y);
        self.y += h + 6.0;
    }

    fn blocks(&mut self, blocks: &[Block], base: f32) {
        let x0 = self.m[0];
        let width = self.col_width();
        for block in blocks {
            if self.full() {
                return;
            }
            match block {
                Block::Para(p) => {
                    let b = layout_para(p, x0, width, base);
                    self.put_para(b, x0, width);
                    self.match_footnotes(p, base);
                }
                Block::Table(t) => self.put_table(t, x0, width, base),
                Block::Grid(g) => {
                    // A spreadsheet grid inside a text document: its size is said, not drawn.
                    let note = Paragraph::plain(&format!("[table {} x {}]", g.rows.len(), g.cols));
                    let b = layout_para(&note, x0, width, base);
                    self.put_para(b, x0, width);
                }
                Block::Image(info) => self.put_picture(info, x0, width),
                Block::Rule => {
                    if self.y > self.top() || self.col > 0 {
                        // A page break ends the column too.
                        self.col = self.cols.saturating_sub(1);
                        self.page_break();
                    }
                }
            }
        }
    }

    fn finish(mut self) -> (PageList, bool) {
        self.seal();
        self.pages.push((std::mem::take(&mut self.cur), self.size));
        (self.pages, self.truncated)
    }
}

/// Collects footnote paragraphs from `SectionKind::Notes` sections.
fn collect_footnotes(p: &Preview) -> Vec<FootnoteEntry> {
    let mut out = Vec::new();
    for section in p.sections.iter().filter(|s| s.kind == SectionKind::Notes) {
        for block in &section.blocks {
            if out.len() >= MAX_FOOTNOTES {
                return out;
            }
            if let Block::Para(para) = block
                && para.style == ParaStyle::Footnote
            {
                out.push(FootnoteEntry {
                    marker: para.marker.trim().to_owned(),
                    para: para.clone(),
                    placed: false,
                });
            }
        }
    }
    out
}

/// The text pages of a document: every body section, each laid out on its own [`PageSetup`]
/// when present. Returns the pages (paired with their sheet size) and whether they were cut.
fn text_pages(p: &Preview, natural: HashMap<u32, (u32, u32)>) -> (PageList, bool) {
    let default_setup = PageSetup::default();
    let mut body_sections = p.sections.iter().filter(|s| s.kind == SectionKind::Body);
    let Some(first) = body_sections.next() else {
        let mut pager = Pager::for_page(&default_setup, BODY);
        pager.natural = natural;
        pager.footnotes = collect_footnotes(p);
        pager.flush_remaining_footnotes(BODY);
        return pager.finish();
    };
    let mut pager = Pager::for_page(&first.page, BODY);
    pager.natural = natural;
    pager.footnotes = collect_footnotes(p);
    pager.blocks(&first.blocks, BODY);

    for section in body_sections {
        if pager.full() {
            break;
        }
        if pager.has_content() {
            pager.col = pager.cols.saturating_sub(1);
            pager.page_break();
            if pager.full() {
                break;
            }
        }
        if !section.page.is_empty() {
            pager.apply_page_setup(&section.page, BODY);
        }
        pager.blocks(&section.blocks, BODY);
    }

    if !pager.full() {
        pager.flush_remaining_footnotes(BODY);
    }
    pager.finish()
}

/// One slide as one page; the text shrinks until it fits.
fn slide_page(section: &Section) -> (Vec<Prim>, bool) {
    let mut base = 20.0f32;
    let mut result: Option<Vec<Prim>> = None;
    let mut overflow = false;
    let first_is_title = matches!(
        section.blocks.first(),
        Some(Block::Para(p)) if matches!(p.style, ParaStyle::Title | ParaStyle::Heading1)
    );
    let synthetic_title = (!first_is_title && !section.name.trim().is_empty()).then(|| {
        let mut t = Paragraph::plain(section.name.trim());
        t.style = ParaStyle::Title;
        t
    });
    for _ in 0..8 {
        let mut pager = Pager::new(SLIDE, SLIDE_MARGIN, true);
        if let Some(title) = &synthetic_title {
            let w = pager.col_width();
            let b = layout_para(title, SLIDE_MARGIN, w, base);
            pager.put_para(b, SLIDE_MARGIN, w);
        }
        if !pager.full() {
            pager.blocks(&section.blocks, base);
        }
        overflow = pager.overflow;
        let (mut pages, _) = pager.finish();
        let prims = if pages.is_empty() { Vec::new() } else { pages.remove(0).0 };
        result = Some(prims);
        if !overflow || base <= 8.0 {
            break;
        }
        base *= 0.85;
    }
    let mut prims = result.unwrap_or_default();
    if prims.len() < MAX_PRIMS {
        // The edge of the slide.
        Deco::Rect {
            x: 6.0,
            y: 6.0,
            w: SLIDE.0 - 12.0,
            h: SLIDE.1 - 12.0,
            fill: 0,
            stroke: 0xFFBB_BBBB,
        }
        .emit_owned(0.0, 0.0, &mut prims);
    }
    (prims, overflow)
}

fn model(
    width: f32,
    height: f32,
    index: usize,
    pages: usize,
    prims: Vec<Prim>,
    cut: bool,
) -> PageModel {
    PageModel {
        width,
        height,
        index: u32::try_from(index).unwrap_or(u32::MAX),
        pages: u32::try_from(pages).unwrap_or(u32::MAX),
        prims,
        truncated: cut,
        approximate: true,
    }
}

/// Page `index` (from 0) of a text document, laid out from its reading view.
///
/// # Errors
/// Whatever the preview reports; [`PreviewError::Malformed`] for a page that does not exist.
pub(crate) fn render_text_page(
    data: &[u8],
    index: usize,
    policy: &PreviewPolicy,
) -> Result<PageModel, PreviewError> {
    let preview = crate::preview(data, policy)?;
    // Pictures whose size the document did not give are sized by their own headers.
    let mut ids: Vec<u32> = Vec::new();
    for s in preview.sections.iter().filter(|s| s.kind == SectionKind::Body) {
        for b in &s.blocks {
            if let Block::Image(i) = b
                && (i.width == 0 || i.height == 0)
                && i.id != IMAGE_NONE
                && ids.len() < MAX_NATURAL_LOOKUPS
            {
                ids.push(i.id);
            }
        }
    }
    let natural: HashMap<u32, (u32, u32)> = if ids.is_empty() {
        HashMap::new()
    } else {
        crate::picture::natural_sizes(data, &ids, policy)
            .into_iter()
            .map(|(id, w, h)| (id, (w, h)))
            .collect()
    };
    let (mut pages, cut) = text_pages(&preview, natural);
    let count = pages.len();
    if index >= count {
        return Err(PreviewError::Malformed("the document has no such page".into()));
    }
    let (prims, size) = pages.swap_remove(index);
    Ok(model(size.0, size.1, index, count, prims, cut))
}

/// Slide `index` (from 0) of a binary presentation, laid out from its reading view.
///
/// # Errors
/// Whatever the preview reports; [`PreviewError::Malformed`] for a slide that does not exist.
pub(crate) fn render_slide_page(
    data: &[u8],
    index: usize,
    policy: &PreviewPolicy,
) -> Result<PageModel, PreviewError> {
    let preview = crate::preview(data, policy)?;
    let slides: Vec<&Section> =
        preview.sections.iter().filter(|s| s.kind == SectionKind::Slide).collect();
    let Some(section) = slides.get(index) else {
        return Err(PreviewError::Malformed("the document has no such page".into()));
    };
    let (prims, cut) = slide_page(section);
    Ok(model(SLIDE.0, SLIDE.1, index, slides.len(), prims, cut))
}

#[cfg(test)]
mod tests;
