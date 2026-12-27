// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Line, paragraph, colour, tab-stop, and picture layout helpers for [`word_draw`](super).

use crate::model::{Align, ParaStyle, Paragraph, Run, TabStop, style};
use crate::page::{Prim, op, style as ps};
use crate::slide_draw::{RunStyle, text_width};

/// A4 in points.
pub(super) const A4: (f32, f32) = (595.0, 842.0);
/// Slides are laid out on a 4:3 sheet.
pub(super) const SLIDE: (f32, f32) = (720.0, 540.0);
/// Margin of a text page.
pub(super) const MARGIN: f32 = 56.0;
/// Margin of a slide.
pub(super) const SLIDE_MARGIN: f32 = 40.0;
/// Size of body text in points.
pub(super) const BODY: f32 = 11.0;
/// Colour of text and rules the document does not colour.
pub(super) const INK: u32 = 0xFF00_0000;
/// Link colour.
pub(super) const LINK: u32 = 0xFF1A_5A9E;
/// Text the document marks hidden, and text the viewer made up.
pub(super) const DIM: u32 = 0xFF70_7070;
/// Tracked deletion.
pub(super) const DELETED: u32 = 0xFFA8_201A;
/// Tracked insertion.
pub(super) const INSERTED: u32 = 0xFF14_672F;
/// Cell padding in points.
pub(super) const PAD: f32 = 4.0;
/// Placeholder size of a picture in the flow of the text (its real size is not read).
pub(super) const PICTURE: (f32, f32) = (240.0, 150.0);
/// Default table cell border colour.
pub(super) const DEFAULT_TABLE_BORDER: u32 = 0xFF99_9999;
/// Default table header row shading colour.
pub(super) const TABLE_HEADER_FILL: u32 = 0xFFEE_EEEE;
/// Sentinel `Table::border` value meaning an explicit borderless (layout) table.
pub(super) const TABLE_BORDERLESS: u32 = 0x0100_0000;

/// Returns `v` when finite, else `fallback`.
#[inline]
pub(super) fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

// ---------------------------------------------------------------------------------------------
// Display list of one line, relative to the line's top-left corner
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(super) enum Deco {
    Text { x: f32, y: f32, size: f32, width: f32, bits: u8, color: u32, text: String },
    Rect { x: f32, y: f32, w: f32, h: f32, fill: u32, stroke: u32 },
    Line { x1: f32, y1: f32, x2: f32, y2: f32, color: u32, width: f32 },
    Path { ops: Vec<f32>, fill: u32, stroke: u32, width: f32 },
    Image { x: f32, y: f32, w: f32, h: f32, label: String, id: u32 },
}

impl Deco {
    pub(super) fn emit(&self, dx: f32, dy: f32, out: &mut Vec<Prim>) {
        self.clone().emit_owned(dx, dy, out);
    }

    pub(super) fn emit_owned(self, dx: f32, dy: f32, out: &mut Vec<Prim>) {
        match self {
            Self::Text { x, y, size, width, bits, color, text } => out.push(Prim::Text {
                x: finite_or(x + dx, 0.0),
                y: finite_or(y + dy, 0.0),
                size: finite_or(size, BODY).max(1.0),
                angle: 0.0,
                width: finite_or(width, 0.0).max(0.0),
                style: bits,
                color,
                text,
            }),
            Self::Rect { x, y, w, h, fill, stroke } => {
                let (x, y) = (finite_or(x + dx, 0.0), finite_or(y + dy, 0.0));
                let (w, h) = (finite_or(w, 0.0).max(0.0), finite_or(h, 0.0).max(0.0));
                out.push(Prim::Path {
                    ops: vec![
                        op::MOVE,
                        x,
                        y,
                        op::LINE,
                        x + w,
                        y,
                        op::LINE,
                        x + w,
                        y + h,
                        op::LINE,
                        x,
                        y + h,
                        op::CLOSE,
                    ],
                    fill,
                    stroke,
                    width: 0.6,
                    even_odd: false,
                });
            }
            Self::Line { x1, y1, x2, y2, color, width } => out.push(Prim::Path {
                ops: vec![
                    op::MOVE,
                    finite_or(x1 + dx, 0.0),
                    finite_or(y1 + dy, 0.0),
                    op::LINE,
                    finite_or(x2 + dx, 0.0),
                    finite_or(y2 + dy, 0.0),
                ],
                fill: 0,
                stroke: color,
                width: finite_or(width, 0.6).max(0.1),
                even_odd: false,
            }),
            Self::Path { mut ops, fill, stroke, width } => {
                shift_path_ops(&mut ops, dx, dy);
                out.push(Prim::Path {
                    ops,
                    fill,
                    stroke,
                    width: finite_or(width, 0.6).max(0.1),
                    even_odd: false,
                });
            }
            Self::Image { x, y, w, h, label, id } => out.push(Prim::Image {
                m: [
                    finite_or(w, 2.0).max(0.0),
                    0.0,
                    0.0,
                    finite_or(h, 2.0).max(0.0),
                    finite_or(x + dx, 0.0),
                    finite_or(y + dy, 0.0),
                ],
                label,
                id,
            }),
        }
    }
}

fn shift_path_ops(ops: &mut [f32], dx: f32, dy: f32) {
    let mut i = 0usize;
    while let Some(&code) = ops.get(i) {
        if (code - op::MOVE).abs() < 0.01 || (code - op::LINE).abs() < 0.01 {
            if let Some(x) = ops.get_mut(i.saturating_add(1)) {
                *x = finite_or(*x + dx, 0.0);
            }
            if let Some(y) = ops.get_mut(i.saturating_add(2)) {
                *y = finite_or(*y + dy, 0.0);
            }
            i = i.saturating_add(3);
        } else if (code - op::CURVE).abs() < 0.01 {
            for pair in 0..3usize {
                let xi = i.saturating_add(1).saturating_add(pair.saturating_mul(2));
                if let Some(x) = ops.get_mut(xi) {
                    *x = finite_or(*x + dx, 0.0);
                }
                if let Some(y) = ops.get_mut(xi.saturating_add(1)) {
                    *y = finite_or(*y + dy, 0.0);
                }
            }
            i = i.saturating_add(7);
        } else {
            i = i.saturating_add(1);
        }
    }
}

/// One laid-out line: its height and what is drawn in it.
#[derive(Debug, Clone, Default)]
pub(super) struct LineBox {
    pub(super) h: f32,
    pub(super) decos: Vec<Deco>,
}

/// A paragraph laid out for a given width.
#[derive(Debug, Default)]
pub(super) struct ParaBox {
    pub(super) lines: Vec<LineBox>,
    pub(super) before: f32,
    pub(super) after: f32,
    /// Left edge of the text and the border to draw down it or around it, if any.
    pub(super) text_left: f32,
    pub(super) border: u32,
    pub(super) boxed: bool,
}

pub(super) fn boxes_height(boxes: &[ParaBox]) -> f32 {
    boxes.iter().map(|b| b.lines.iter().map(|l| l.h).sum::<f32>() + b.after).sum()
}

// ---------------------------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------------------------

/// A piece of text with the look it is drawn in.
#[derive(Debug, Clone)]
struct Piece {
    text: String,
    width: f32,
    size: f32,
    bits: u8,
    color: u32,
    bg: u32,
    underline: bool,
    strike: bool,
    space: bool,
    /// An explicit line break.
    br: bool,
    /// A tab (its width is set when the line is filled).
    tab: bool,
    /// Never merged with its neighbours: a tab with or without a leader.
    fixed: bool,
    /// Blank space before the text of a piece (a leader is dots right-aligned in its tab).
    gap: f32,
}

impl Piece {
    fn control(size: f32, bits: u8, color: u32, br: bool, tab: bool) -> Self {
        Self {
            text: String::new(),
            width: 0.0,
            size,
            bits,
            color,
            bg: 0,
            underline: false,
            strike: false,
            space: false,
            br,
            tab,
            fixed: tab,
            gap: 0.0,
        }
    }
}

/// The luminance of `0xAARRGGBB`, 0 to 1.
fn luminance(argb: u32) -> f32 {
    let c = |shift: u32| ((argb >> shift) & 0xFF) as f32 / 255.0;
    0.2126 * c(16) + 0.7152 * c(8) + 0.0722 * c(0)
}

/// A colour the document asked for, made safe on a white sheet.
fn readable(argb: u32, fallback: u32) -> u32 {
    if argb == 0 || luminance(argb) > 0.72 { fallback } else { argb }
}

/// A highlight, dropped when the text over it would be unreadable.
fn highlight(bg: u32, text: u32) -> u32 {
    if bg == 0 {
        return 0;
    }
    let (a, b) = (luminance(bg), luminance(text));
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    if (hi + 0.05) / (lo + 0.05) >= 3.0 { bg } else { 0 }
}

pub(super) fn role_size(role: ParaStyle, base: f32) -> (f32, bool) {
    match role {
        ParaStyle::Title => (base * 2.0, true),
        ParaStyle::Subtitle => (base * 1.4, false),
        ParaStyle::Heading1 => (base * 1.8, true),
        ParaStyle::Heading2 => (base * 1.5, true),
        ParaStyle::Heading3 => (base * 1.3, true),
        ParaStyle::Heading4 => (base * 1.15, true),
        ParaStyle::Heading5 | ParaStyle::Heading6 => (base, true),
        ParaStyle::Footnote | ParaStyle::HeaderFooter => (base * 0.8, false),
        ParaStyle::Code => (base * 0.9, false),
        _ => (base, false),
    }
}

fn pieces(p: &Paragraph, base: f32, force_bold: bool) -> Vec<Piece> {
    let (para_size, para_bold) = role_size(p.style, base);
    let mut out = Vec::new();
    for run in &p.runs {
        push_run(run, p.style, para_size, para_bold || force_bold, &mut out);
    }
    out
}

fn push_run(run: &Run, role: ParaStyle, para_size: f32, para_bold: bool, out: &mut Vec<Piece>) {
    let size = if run.scale == 0 {
        para_size
    } else {
        (para_size * f32::from(run.scale) / 100.0).clamp(4.0, 120.0)
    };
    let mono = run.style & style::MONO != 0 || role == ParaStyle::Code;
    let bold = para_bold || run.style & style::BOLD != 0;
    let italic = run.style & style::ITALIC != 0
        || role == ParaStyle::Quote
        || run.style & style::SYNTHETIC != 0;
    let mut color = readable(run.fg, INK);
    let mut underline = run.style & style::UNDERLINE != 0;
    let mut strike = run.style & style::STRIKE != 0;
    if !run.href.is_empty() {
        color = LINK;
        underline = true;
    }
    if run.style & (style::HIDDEN | style::SYNTHETIC) != 0 {
        color = DIM;
    }
    if run.style & style::DELETED != 0 {
        color = DELETED;
        strike = true;
    }
    if run.style & style::INSERTED != 0 {
        color = INSERTED;
        underline = true;
    }
    let shift = if run.style & (style::SUPER | style::SUB) != 0 { 0.65 } else { 1.0 };
    let size = finite_or(size * shift, BODY).clamp(2.0, 120.0);
    let mut bits = 0u8;
    if bold {
        bits |= ps::BOLD;
    }
    if italic {
        bits |= ps::ITALIC;
    }
    if mono {
        bits |= ps::MONO;
    }
    let rs = RunStyle {
        size: f64::from(size),
        bold,
        italic,
        mono,
        serif: false,
        underline,
        strike,
        color,
        shift: 0,
    };
    let bg = highlight(run.bg, color);
    let mut space_w: Option<f32> = None;
    let mut flush = |start: &mut Option<usize>, end: usize, space: bool, out: &mut Vec<Piece>| {
        let Some(from) = start.take() else { return };
        let Some(slice) = run.text.get(from..end) else {
            return;
        };
        if slice.is_empty() {
            return;
        }
        let width = if space && slice == " " {
            *space_w.get_or_insert_with(|| finite_or(text_width(" ", &rs) as f32, 0.0).max(0.0))
        } else {
            finite_or(text_width(slice, &rs) as f32, 0.0).max(0.0)
        };
        out.push(Piece {
            text: slice.to_owned(),
            width,
            size,
            bits,
            color,
            bg,
            underline,
            strike,
            space,
            br: false,
            tab: false,
            fixed: false,
            gap: 0.0,
        });
    };
    let mut start: Option<usize> = None;
    let mut in_space = false;
    for (i, c) in run.text.char_indices() {
        if c == '\n' {
            flush(&mut start, i, in_space, out);
            out.push(Piece::control(size, bits, color, true, false));
            in_space = false;
            continue;
        }
        if c == '\t' {
            // The width of a tab is set when the line is filled, from the tab stops.
            flush(&mut start, i, in_space, out);
            in_space = false;
            out.push(Piece::control(size, bits, color, false, true));
            continue;
        }
        let ws = c == ' ' || c == '\u{a0}';
        if ws != in_space {
            flush(&mut start, i, in_space, out);
            in_space = ws;
        }
        if start.is_none() {
            start = Some(i);
        }
    }
    flush(&mut start, run.text.len(), in_space, out);
}

// ---------------------------------------------------------------------------------------------
// Paragraphs
// ---------------------------------------------------------------------------------------------

/// Where the next tab stop after `rel` (points from the left edge of the column) is, and what
/// kind it is: the paragraph's own stops, then a stop every half inch.
fn next_stop(tabs: &[TabStop], rel: f32) -> (f32, u8, u8) {
    let own =
        tabs.iter().filter(|t| t.kind < 4 && f32::from(t.pos) > rel + 0.5).min_by_key(|t| t.pos);
    match own {
        Some(t) => (f32::from(t.pos), t.kind, t.leader),
        None => (((rel / 36.0).floor() + 1.0) * 36.0, 0, 0),
    }
}

/// The width of the piece of text that follows a tab, up to the next tab or line break; for a
/// decimal stop only the part before the first point or comma.
fn after_tab(rest: &[Piece], decimal: bool) -> f32 {
    let mut w = 0.0f32;
    for p in rest {
        if p.tab || p.br {
            break;
        }
        if decimal && let Some(at) = p.text.find(['.', ',']) {
            let before = p.text.get(..at).map_or(0, |s| s.chars().count());
            let all = p.text.chars().count().max(1);
            w += p.width * before as f32 / all as f32;
            break;
        }
        w += p.width;
    }
    w
}

/// The piece that fills a tab `width` points wide, with its leader if it has one.
fn tab_piece(from: &Piece, width: f32, leader: u8) -> Piece {
    let ch = match leader {
        1 => '.',
        2 => '-',
        3 => '_',
        _ => ' ',
    };
    let width = finite_or(width, 0.0).max(0.0);
    let mut piece =
        Piece { width, ..Piece::control(from.size, from.bits, from.color, false, true) };
    if leader != 0 && width > 3.0 {
        let rs = RunStyle::plain(f64::from(from.size), from.color);
        let mut buf = [0u8; 4];
        let ch_s = ch.encode_utf8(&mut buf);
        let unit = finite_or(text_width(ch_s, &rs) as f32, 0.0);
        if unit > 0.1 {
            let n = (width / unit).floor().clamp(0.0, 2_000.0);
            if n >= 1.0 {
                let count = usize::try_from(n as i32).unwrap_or(0);
                piece.text = std::iter::repeat_n(ch, count).collect();
                piece.gap = (width - n * unit).max(0.0);
            }
        }
    }
    piece
}

/// Lays out one paragraph in the column `[x0, x0 + width]`.
pub(super) fn layout_para(p: &Paragraph, x0: f32, width: f32, base: f32) -> ParaBox {
    layout_para_styled(p, x0, width, base, false)
}

pub(super) fn layout_para_styled(
    p: &Paragraph,
    x0: f32,
    width: f32,
    base: f32,
    force_bold: bool,
) -> ParaBox {
    let width = finite_or(width, 24.0).max(24.0);
    let x0 = finite_or(x0, 0.0);
    let base = finite_or(base, BODY).max(4.0);
    let (size, _) = role_size(p.style, base);
    let spacing =
        if p.line_spacing == 0 { 1.0 } else { (f32::from(p.line_spacing) / 100.0).clamp(0.5, 4.0) };
    let marker_indent = if p.marker.is_empty() { 0.0 } else { 18.0 * f32::from(p.level.max(1)) };
    let indent = f32::from(p.indent_left).max(marker_indent).min(width * 0.6);
    let text_left = x0 + indent;
    let avail = (width - indent).max(24.0);
    let first_shift = (p.indent_first as f32).clamp(-indent, avail * 0.5);
    let (before, after) = match p.style {
        ParaStyle::Title | ParaStyle::Heading1 => (size * 0.5, size * 0.35),
        ParaStyle::Heading2 | ParaStyle::Heading3 | ParaStyle::Heading4 => {
            (size * 0.45, size * 0.3)
        }
        _ => (0.0, size * 0.45),
    };

    let mut iter = pieces(p, base, force_bold).into_iter();
    let mut lines: Vec<LineBox> = Vec::new();
    let mut cur: Vec<Piece> = Vec::new();
    let mut cur_w = 0.0f32;
    let mut first = true;
    let line_limit = |first: bool| if first { avail - first_shift } else { avail };

    let finish = |items: &mut Vec<Piece>, w: &mut f32, last: bool, first: &mut bool| -> LineBox {
        while items.last().is_some_and(|i| i.space) {
            if let Some(i) = items.pop() {
                *w -= i.width;
            }
        }
        let start = text_left + if *first { first_shift } else { 0.0 };
        let line = build_line(items, start, *w, avail, p.align, last, spacing, size);
        *w = 0.0;
        *first = false;
        line
    };

    while let Some(piece) = iter.next() {
        if piece.br {
            lines.push(finish(&mut cur, &mut cur_w, true, &mut first));
            continue;
        }
        if piece.tab {
            let rel = indent + if first { first_shift } else { 0.0 } + cur_w;
            let (pos, kind, leader) = next_stop(&p.tabs, rel);
            let rest = iter.as_slice();
            let raw_w = match kind {
                1 => pos - rel - after_tab(rest, false) / 2.0,
                2 => pos - rel - after_tab(rest, false),
                3 => pos - rel - after_tab(rest, true),
                _ => pos - rel,
            };
            let room = (line_limit(first) - cur_w).max(0.0);
            let tab_w = finite_or(raw_w, 0.0).clamp(0.0, room);
            cur_w += tab_w;
            cur.push(tab_piece(&piece, tab_w, leader));
            continue;
        }
        if piece.space && cur.is_empty() {
            continue;
        }
        if !piece.space && cur_w + piece.width > line_limit(first) && !cur.is_empty() {
            lines.push(finish(&mut cur, &mut cur_w, false, &mut first));
        }
        if piece.width > line_limit(first) && !piece.space {
            // A word wider than the line is cut into pieces that fit.
            for part in cut_word(&piece, line_limit(first)) {
                if cur_w + part.width > line_limit(first) && !cur.is_empty() {
                    lines.push(finish(&mut cur, &mut cur_w, false, &mut first));
                }
                cur_w += part.width;
                cur.push(part);
            }
            continue;
        }
        cur_w += piece.width;
        cur.push(piece);
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(finish(&mut cur, &mut cur_w, true, &mut first));
    }

    // The list marker sits in the margin of the first line.
    if !p.marker.is_empty()
        && let Some(line) = lines.first_mut()
    {
        let st = RunStyle::plain(f64::from(size), INK);
        let w = finite_or(text_width(&p.marker, &st) as f32, 0.0).max(0.0);
        let x = (text_left - w - 4.0).max(x0);
        line.decos.push(Deco::Text {
            x,
            y: size * 0.95,
            size,
            width: w,
            bits: 0,
            color: INK,
            text: p.marker.clone(),
        });
    }

    ParaBox { lines, before, after, text_left, border: p.border, boxed: p.boxed }
}

/// A word split into pieces no wider than `limit`.
fn cut_word(p: &Piece, limit: f32) -> Vec<Piece> {
    let limit = finite_or(limit, 1.0).max(1.0);
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut w = 0.0f32;
    let rs = RunStyle::plain(f64::from(p.size), p.color);
    let make = |text: String, width: f32| Piece { text, width, ..p.clone() };
    let mut buf = [0u8; 4];
    for (i, c) in p.text.char_indices() {
        let cw = finite_or(text_width(c.encode_utf8(&mut buf), &rs) as f32, 0.0).max(0.0);
        if w + cw > limit
            && i > start
            && let Some(slice) = p.text.get(start..i)
        {
            out.push(make(slice.to_owned(), w));
            start = i;
            w = 0.0;
        }
        w += cw;
    }
    if start < p.text.len()
        && let Some(slice) = p.text.get(start..)
    {
        out.push(make(slice.to_owned(), w));
    }
    out
}

#[derive(Clone, Copy)]
struct RunKey {
    size: f32,
    bits: u8,
    color: u32,
    bg: u32,
    underline: bool,
    strike: bool,
}

impl RunKey {
    fn of(p: &Piece) -> Self {
        Self {
            size: p.size,
            bits: p.bits,
            color: p.color,
            bg: p.bg,
            underline: p.underline,
            strike: p.strike,
        }
    }

    fn same(self, p: &Piece) -> bool {
        self.size.to_bits() == p.size.to_bits()
            && self.bits == p.bits
            && self.color == p.color
            && self.bg == p.bg
            && self.underline == p.underline
            && self.strike == p.strike
    }
}

#[allow(clippy::too_many_arguments, reason = "one line needs all of these")]
fn build_line(
    items: &mut Vec<Piece>,
    start: f32,
    width: f32,
    avail: f32,
    align: Align,
    last: bool,
    spacing: f32,
    base_size: f32,
) -> LineBox {
    let mut biggest = 0.0f32;
    let mut spaces = 0usize;
    for i in items.iter() {
        biggest = biggest.max(i.size);
        if i.space {
            spaces += 1;
        }
    }
    let size = if biggest > 0.0 { biggest } else { base_size };
    let h = size * 1.22 * spacing;
    let baseline = size * 0.95 + (h - size * 1.22).max(0.0);
    let free = (avail - width).max(0.0);
    let (mut x, extra) = match align {
        Align::Start => (start, 0.0),
        Align::Center => (start + free / 2.0, 0.0),
        Align::End => (start + free, 0.0),
        Align::Justify if !last && spaces > 0 => (start, free / spaces as f32),
        Align::Justify => (start, 0.0),
    };
    let mut decos: Vec<Deco> = Vec::new();
    // Neighbours with one look are one run of text.
    let mut run: Option<(f32, f32, RunKey, String)> = None;
    let flush = |run: &mut Option<(f32, f32, RunKey, String)>, decos: &mut Vec<Deco>| {
        if let Some((rx, rw, p, text)) = run.take() {
            if p.bg != 0 {
                decos.push(Deco::Rect {
                    x: rx,
                    y: baseline - p.size * 0.9,
                    w: rw,
                    h: p.size * 1.15,
                    fill: p.bg,
                    stroke: 0,
                });
            }
            decos.push(Deco::Text {
                x: rx,
                y: baseline,
                size: p.size,
                width: rw,
                bits: p.bits,
                color: p.color,
                text,
            });
            if p.underline {
                decos.push(Deco::Line {
                    x1: rx,
                    y1: baseline + p.size * 0.12,
                    x2: rx + rw,
                    y2: baseline + p.size * 0.12,
                    color: p.color,
                    width: 0.6,
                });
            }
            if p.strike {
                decos.push(Deco::Line {
                    x1: rx,
                    y1: baseline - p.size * 0.3,
                    x2: rx + rw,
                    y2: baseline - p.size * 0.3,
                    color: p.color,
                    width: 0.6,
                });
            }
        }
    };
    for item in items.drain(..) {
        let w = item.width + if item.space { extra } else { 0.0 };
        if item.fixed {
            flush(&mut run, &mut decos);
            if !item.text.is_empty() {
                decos.push(Deco::Text {
                    x: x + item.gap,
                    y: baseline,
                    size: item.size,
                    width: (w - item.gap).max(0.0),
                    bits: item.bits,
                    color: item.color,
                    text: item.text,
                });
            }
            x += w;
            continue;
        }
        let same = run.as_ref().is_some_and(|(_, _, key, _)| key.same(&item));
        if same {
            if let Some((_, rw, _, text)) = run.as_mut() {
                *rw += w;
                text.push_str(&item.text);
            }
        } else {
            flush(&mut run, &mut decos);
            let key = RunKey::of(&item);
            run = Some((x, w, key, item.text));
        }
        x += w;
    }
    flush(&mut run, &mut decos);
    LineBox { h, decos }
}
