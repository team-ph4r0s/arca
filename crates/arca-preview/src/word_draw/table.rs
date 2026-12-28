// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Table layout and drawing for [`word_draw`](super).

use std::collections::HashMap;

use crate::model::{Cell, IMAGE_NONE, ImageInfo, Paragraph, Row, Run, Table, style};
use crate::page::op;

use super::Pager;
use super::layout::{
    DEFAULT_TABLE_BORDER, Deco, PAD, PICTURE, ParaBox, TABLE_BORDERLESS, TABLE_HEADER_FILL,
    finite_or, layout_para_styled,
};

/// Inline image marker emitted inside table cell paragraphs by the DOCX/DOC parsers.
const CELL_IMAGE_MARKER: char = '▣';

/// Upper bound on columns laid out for a single table.
const MAX_TABLE_COLS: usize = 256;
/// Vertical gap emitted after a table, in points.
const TABLE_AFTER: f32 = 6.0;
/// Maximum placeholder width for an inline image inside a table cell.
const CELL_IMG_MAX_W: f32 = 120.0;
/// Aspect ratio (height / width) for a cell image placeholder.
const CELL_IMG_ASPECT: f32 = 0.625;
/// Small vertical gap between stacked cell items.
const CELL_ITEM_GAP: f32 = 2.0;

enum CellItem {
    Para(ParaBox),
    Image { x: f32, w: f32, h: f32, label: String },
}

struct LaidCell {
    cx: f32,
    cw: f32,
    start_col: usize,
    end_col: usize,
    items: Vec<CellItem>,
    fill: u32,
    vmerge: u8,
}

/// The display label for an image placeholder.
pub(super) fn picture_label(info: &ImageInfo) -> String {
    if info.alt.is_empty() { info.media.clone() } else { info.alt.clone() }
}

/// The size a picture is drawn at: what the document says, else what its header says
/// (pixels at 96 per inch), else a placeholder; never wider than `width` or taller than `room`.
pub(super) fn picture_size(
    info: &ImageInfo,
    width: f32,
    room: f32,
    natural: &HashMap<u32, (u32, u32)>,
) -> (f32, f32) {
    let (mut w, mut h) = if info.width > 0 && info.height > 0 {
        (f32::from(info.width), f32::from(info.height))
    } else if let Some(&(pw, ph)) = natural.get(&info.id) {
        (pw as f32 * 0.75, ph as f32 * 0.75)
    } else {
        PICTURE
    };
    if !w.is_finite() || w <= 0.0 {
        w = PICTURE.0;
    }
    if !h.is_finite() || h <= 0.0 {
        h = PICTURE.1;
    }
    let max_w = finite_or(width, PICTURE.0).max(2.0);
    let max_h = finite_or(room, PICTURE.1).max(2.0);
    if w > max_w {
        h *= max_w / w;
        w = max_w;
    }
    if h > max_h {
        w *= max_h / h;
        h = max_h;
    }
    (finite_or(w, 2.0).max(2.0), finite_or(h, 2.0).max(2.0))
}

/// Builds an image placeholder decoration.
pub(super) fn image_deco(x: f32, y: f32, w: f32, h: f32, label: String, id: u32) -> Deco {
    Deco::Image {
        x: finite_or(x, 0.0),
        y: finite_or(y, 0.0),
        w: finite_or(w, 2.0).max(2.0),
        h: finite_or(h, 2.0).max(2.0),
        label,
        id,
    }
}

/// Detects an inline image placeholder run stored inside a table cell paragraph
/// (DOCX/DOC parsers emit `"▣ <alt>"` or `"▣"` in italic style).
fn parse_cell_image_run(run: &Run) -> Option<String> {
    let rest = run.text.strip_prefix(CELL_IMAGE_MARKER)?;
    let trimmed = rest.trim();
    if run.style & style::ITALIC != 0 || trimmed.is_empty() {
        Some(if trimmed.is_empty() { "image".to_owned() } else { trimmed.to_owned() })
    } else {
        None
    }
}

/// Resolves the border colour for a table: `None` when explicitly borderless.
pub(super) fn resolve_border_color(border: u32) -> Option<u32> {
    if border == TABLE_BORDERLESS {
        None
    } else if border == 0 {
        Some(DEFAULT_TABLE_BORDER)
    } else if (border >> 24) != 0 {
        Some(border)
    } else {
        Some(0xFF00_0000 | border)
    }
}

/// Resolves the number of grid columns in `t`, bounded to `1..=MAX_TABLE_COLS`.
fn table_cols(t: &Table) -> usize {
    let from_rows = t
        .rows
        .iter()
        .map(|r| {
            r.cells.iter().fold(0usize, |acc, c| acc.saturating_add(usize::from(c.span.max(1))))
        })
        .max()
        .unwrap_or(1);
    from_rows.clamp(1, MAX_TABLE_COLS)
}

/// Computes column widths in points from `Table::col_widths` (tenths of a point).
///
/// Falls back to equal division when `col_widths` is empty or all zero, fills missing or zero
/// entries proportionally from remaining space (or the positive average), and scales all widths
/// down proportionally when their sum exceeds `total_width`.
pub(super) fn resolve_col_widths(t: &Table, total_width: f32) -> Vec<f32> {
    let cols = table_cols(t);
    let max_w = finite_or(total_width, 1.0).max(1.0);
    let mut raw = vec![0.0f32; cols];
    let mut pos_sum = 0.0f32;
    let mut pos_count = 0usize;
    for (slot, &w) in raw.iter_mut().zip(t.col_widths.iter().take(cols)) {
        if w > 0 {
            let pt = f32::from(w) / 10.0;
            *slot = pt;
            pos_sum += pt;
            pos_count = pos_count.saturating_add(1);
        }
    }
    if pos_count == 0 {
        return vec![max_w / cols as f32; cols];
    }
    let zero_count = cols.saturating_sub(pos_count);
    if zero_count > 0 {
        let fill_w = if pos_sum < max_w {
            (max_w - pos_sum) / zero_count as f32
        } else {
            pos_sum / pos_count as f32
        };
        for slot in &mut raw {
            if *slot <= 0.0 {
                *slot = fill_w;
            }
        }
    }
    let sum: f32 = raw.iter().copied().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return vec![max_w / cols as f32; cols];
    }
    if sum > max_w {
        let scale = max_w / sum;
        for slot in &mut raw {
            *slot = finite_or(*slot * scale, 0.0).max(0.0);
        }
    }
    raw
}

/// Cumulative x-coordinates for column boundaries (`len == col_widths.len() + 1`).
fn col_edges(x0: f32, widths: &[f32]) -> Vec<f32> {
    let mut edges = Vec::with_capacity(widths.len().saturating_add(1));
    let mut x = finite_or(x0, 0.0);
    edges.push(x);
    for &w in widths {
        x += finite_or(w, 0.0).max(0.0);
        edges.push(x);
    }
    edges
}

/// Returns whether `next_row` has a vertical-merge continuation cell (`vmerge == 2`) covering
/// any column in `start_col..end_col`.
fn next_row_continues_vmerge(next_row: Option<&Row>, start_col: usize, end_col: usize) -> bool {
    let Some(row) = next_row else { return false };
    let mut col = 0usize;
    for cell in &row.cells {
        let span = usize::from(cell.span.max(1));
        let c_end = col.saturating_add(span);
        if cell.vmerge == 2 && col < end_col && c_end > start_col {
            return true;
        }
        col = c_end;
        if col >= end_col {
            break;
        }
    }
    false
}

/// Lays out all paragraphs and inline image placeholders inside one cell.
fn layout_cell(cell: &Cell, cx: f32, cw_inner: f32, base: f32) -> (Vec<CellItem>, f32) {
    let mut items = Vec::new();
    let mut h = 0.0f32;
    for p in &cell.paras {
        let mut text_runs = Vec::new();
        let mut img_labels = Vec::new();
        for run in &p.runs {
            if let Some(label) = parse_cell_image_run(run) {
                img_labels.push(label);
            } else {
                text_runs.push(run.clone());
            }
        }
        if !text_runs.is_empty() || img_labels.is_empty() {
            let para = if img_labels.is_empty() {
                p.clone()
            } else {
                Paragraph { runs: text_runs, ..p.clone() }
            };
            let b = layout_para_styled(&para, cx + PAD, cw_inner, base, cell.header);
            let bh: f32 = b.lines.iter().map(|l| l.h).sum::<f32>() + b.after;
            h += bh;
            items.push(CellItem::Para(b));
        }
        for label in img_labels {
            let w = cw_inner.clamp(16.0, CELL_IMG_MAX_W);
            let ih = (w * CELL_IMG_ASPECT).clamp(14.0, 75.0);
            h += ih + CELL_ITEM_GAP;
            items.push(CellItem::Image { x: cx + PAD, w, h: ih, label });
        }
    }
    (items, h + 2.0 * PAD)
}

/// Emits cell fill and border primitives respecting `vmerge` and table border style.
#[allow(clippy::too_many_arguments, reason = "cell box needs geometry and border flags")]
fn emit_cell_chrome(
    pager: &mut Pager,
    dx: f32,
    cx: f32,
    top: f32,
    cw: f32,
    height: f32,
    fill: u32,
    border: Option<u32>,
    draw_top: bool,
    draw_bottom: bool,
) {
    let Some(bc) = border else {
        if fill != 0 {
            pager.emit_deco(
                Deco::Rect { x: cx, y: 0.0, w: cw, h: height, fill, stroke: 0 },
                dx,
                top,
            );
        }
        return;
    };
    if draw_top && draw_bottom {
        pager.emit_deco(Deco::Rect { x: cx, y: 0.0, w: cw, h: height, fill, stroke: bc }, dx, top);
        return;
    }
    if fill != 0 {
        pager.emit_deco(Deco::Rect { x: cx, y: 0.0, w: cw, h: height, fill, stroke: 0 }, dx, top);
    }
    let (x0, x1, y0, y1) = (cx, cx + cw, 0.0, height);
    let mut ops = Vec::with_capacity(24);
    // Always draw left and right vertical edges.
    ops.extend_from_slice(&[op::MOVE, x0, y0, op::LINE, x0, y1]);
    ops.extend_from_slice(&[op::MOVE, x1, y0, op::LINE, x1, y1]);
    if draw_top {
        ops.extend_from_slice(&[op::MOVE, x0, y0, op::LINE, x1, y0]);
    }
    if draw_bottom {
        ops.extend_from_slice(&[op::MOVE, x0, y1, op::LINE, x1, y1]);
    }
    pager.emit_deco(Deco::Path { ops, fill: 0, stroke: bc, width: 0.6 }, dx, top);
}

impl Pager {
    pub(super) fn put_table(&mut self, t: &Table, x0: f32, width: f32, base: f32) {
        let widths = resolve_col_widths(t, width);
        let cols = widths.len();
        let edges = col_edges(x0, &widths);
        let border = resolve_border_color(t.border);

        for (row_idx, row) in t.rows.iter().enumerate() {
            if self.full() {
                return;
            }
            let next_row = t.rows.get(row_idx.saturating_add(1));
            let mut laid: Vec<LaidCell> = Vec::with_capacity(row.cells.len());
            let mut col = 0usize;
            let mut height = 0.0f32;
            for cell in &row.cells {
                if col >= cols {
                    break;
                }
                let span = usize::from(cell.span.max(1));
                let start_col = col;
                let end_col = col.saturating_add(span).min(cols);
                let cx = edges.get(start_col).copied().unwrap_or(x0);
                let cx_end = edges.get(end_col).copied().unwrap_or(cx);
                let cw = (cx_end - cx).max(0.0);
                let cw_inner = (cw - 2.0 * PAD).max(16.0);
                let (items, ch) = layout_cell(cell, cx, cw_inner, base);
                height = height.max(ch);
                let fill = if (cell.fill >> 24) != 0 {
                    cell.fill
                } else if cell.header {
                    TABLE_HEADER_FILL
                } else {
                    0
                };
                laid.push(LaidCell {
                    cx,
                    cw,
                    start_col,
                    end_col,
                    items,
                    fill,
                    vmerge: cell.vmerge,
                });
                col = end_col;
            }

            let mut broke_before = false;
            if self.y + height > self.bottom() && self.y > self.top() {
                self.page_break();
                if self.full() {
                    return;
                }
                broke_before = true;
            }
            let top = self.y;
            let dx = self.dx();
            for cell in laid {
                if self.full() {
                    return;
                }
                let draw_top = cell.vmerge != 2 || broke_before || row_idx == 0;
                let draw_bottom =
                    !next_row_continues_vmerge(next_row, cell.start_col, cell.end_col);
                emit_cell_chrome(
                    self,
                    dx,
                    cell.cx,
                    top,
                    cell.cw,
                    height,
                    cell.fill,
                    border,
                    draw_top,
                    draw_bottom,
                );
                let mut y = top + PAD;
                for item in cell.items {
                    if self.full() {
                        return;
                    }
                    match item {
                        CellItem::Para(b) => {
                            for line in b.lines {
                                for d in line.decos {
                                    self.emit_deco(d, dx, y);
                                }
                                y += line.h;
                            }
                            y += b.after;
                        }
                        CellItem::Image { x, w, h, label } => {
                            self.emit_deco(image_deco(x, 0.0, w, h, label, IMAGE_NONE), dx, y);
                            y += h + CELL_ITEM_GAP;
                        }
                    }
                }
            }
            self.y = top + height;
        }
        self.y += TABLE_AFTER;
    }
}
