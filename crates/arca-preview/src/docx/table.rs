//! WordprocessingML table state, column grid widths, borders and cell properties.

use crate::model::{Cell, ParaStyle, Row, Table};
use crate::sink::ParaBuilder;
use crate::xml::Tag;

use super::styles::rgb;

/// Maximum number of column widths kept per table.
pub(super) const MAX_TABLE_COLS: usize = 256;

/// Explicit borderless marker for [`Table::border`].
pub(super) const BORDER_NONE: u32 = 0x0100_0000;

/// Bitmask constants for `<w:tblBorders>` sides.
const SIDE_TOP: u8 = 1;
const SIDE_LEFT: u8 = 1 << 1;
const SIDE_BOTTOM: u8 = 1 << 2;
const SIDE_RIGHT: u8 = 1 << 3;
const SIDE_INSIDE_H: u8 = 1 << 4;
const SIDE_INSIDE_V: u8 = 1 << 5;
const OUTER_SIDES: u8 = SIDE_TOP | SIDE_LEFT | SIDE_BOTTOM | SIDE_RIGHT;

/// Converts OOXML twips (1/20 pt) to tenths of a point (twips / 2), clamped to `u16`.
pub(super) fn twips_tenth_pt(v: i64) -> u16 {
    u16::try_from((v / 2).clamp(0, i64::from(u16::MAX))).unwrap_or(0)
}

/// Collects `<w:tblBorders>` children inside `<w:tblPr>`.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct TableBorders {
    /// Sides explicitly seen with a `w:val` attribute.
    seen: u8,
    /// Sides whose `w:val` is neither `none` nor `nil`.
    visible: u8,
    /// First explicit `0xFFRRGGBB` colour on a visible side (`0` = default / auto).
    color: u32,
}

impl TableBorders {
    fn record(&mut self, tag: &Tag<'_>) {
        let bit = match tag.local() {
            "top" => SIDE_TOP,
            "left" | "start" => SIDE_LEFT,
            "bottom" => SIDE_BOTTOM,
            "right" | "end" => SIDE_RIGHT,
            "insideH" => SIDE_INSIDE_H,
            "insideV" => SIDE_INSIDE_V,
            _ => return,
        };
        let Some(val) = tag.attr("val") else { return };
        self.seen |= bit;
        if !matches!(val.as_ref(), "none" | "nil") {
            self.visible |= bit;
            if self.color == 0 {
                self.color = tag.attr("color").map_or(0, |c| rgb(&c));
            }
        }
    }

    fn resolve(self) -> u32 {
        if self.visible == 0 && (self.seen & OUTER_SIDES) == OUTER_SIDES {
            BORDER_NONE
        } else if self.visible != 0 {
            self.color
        } else {
            0
        }
    }
}

/// Incremental parser state for one `<w:tbl>` element.
#[derive(Debug, Default)]
pub(super) struct TableState {
    pub(super) rows: Vec<Row>,
    pub(super) cells: Vec<Cell>,
    pub(super) cell: Option<Cell>,
    pub(super) header_row: bool,
    col_widths: Vec<u16>,
    borders: TableBorders,
    tbl_pr_depth: u32,
    tbl_grid_depth: u32,
    tbl_borders_depth: u32,
    tc_borders_depth: u32,
}

impl TableState {
    /// Consumes start tags inside `<w:tblPr>` and `<w:tblGrid>`.
    ///
    /// Returns `true` when the tag belongs to table metadata and must not be processed as body
    /// content (preventing `<w:tblPr><w:jc>` or `<w:tblPr><w:shd>` from leaking into paragraphs or
    /// cells).
    pub(super) fn handle_meta_start(&mut self, tag: &Tag<'_>, empty: bool) -> bool {
        match tag.local() {
            "tblPr" => {
                if !empty {
                    self.tbl_pr_depth = self.tbl_pr_depth.saturating_add(1);
                }
                true
            }
            "tblGrid" => {
                if !empty {
                    self.tbl_grid_depth = self.tbl_grid_depth.saturating_add(1);
                }
                true
            }
            "tblBorders" if self.tbl_pr_depth > 0 => {
                if !empty {
                    self.tbl_borders_depth = self.tbl_borders_depth.saturating_add(1);
                }
                true
            }
            _ if self.tbl_borders_depth > 0 => {
                self.borders.record(tag);
                true
            }
            "gridCol" if self.tbl_grid_depth > 0 => {
                self.push_grid_col(tag);
                true
            }
            _ if self.tbl_pr_depth > 0 || self.tbl_grid_depth > 0 => true,
            "tcBorders" if self.cell.is_some() => {
                if !empty {
                    self.tc_borders_depth = self.tc_borders_depth.saturating_add(1);
                }
                false
            }
            _ => false,
        }
    }

    /// Consumes end tags belonging to `<w:tblPr>` and `<w:tblGrid>`.
    ///
    /// Returns `true` when the tag was consumed. Never swallows `tbl` so malformed tables can
    /// still close cleanly.
    pub(super) fn handle_meta_end(&mut self, local: &str) -> bool {
        match local {
            "tblBorders" if self.tbl_borders_depth > 0 => {
                self.tbl_borders_depth = self.tbl_borders_depth.saturating_sub(1);
                true
            }
            "tblPr" if self.tbl_pr_depth > 0 => {
                self.tbl_pr_depth = self.tbl_pr_depth.saturating_sub(1);
                if self.tbl_pr_depth == 0 {
                    self.tbl_borders_depth = 0;
                }
                true
            }
            "tblGrid" if self.tbl_grid_depth > 0 => {
                self.tbl_grid_depth = self.tbl_grid_depth.saturating_sub(1);
                true
            }
            "tcBorders" if self.tc_borders_depth > 0 => {
                self.tc_borders_depth = self.tc_borders_depth.saturating_sub(1);
                false
            }
            _ if self.tbl_pr_depth > 0 || self.tbl_grid_depth > 0 => local != "tbl",
            _ => false,
        }
    }

    fn push_grid_col(&mut self, tag: &Tag<'_>) {
        if self.col_widths.len() >= MAX_TABLE_COLS {
            return;
        }
        let width = tag.attr("w").and_then(|v| v.parse::<i64>().ok()).map_or(0, twips_tenth_pt);
        self.col_widths.push(width);
    }

    pub(super) fn start_row(&mut self) {
        self.cells.clear();
        self.header_row = false;
    }

    pub(super) fn end_row(&mut self) {
        let cells = std::mem::take(&mut self.cells);
        if !cells.is_empty() {
            self.rows.push(Row { cells });
        }
    }

    pub(super) fn start_cell(&mut self) {
        self.tc_borders_depth = 0;
        self.cell = Some(Cell { span: 1, header: self.header_row, ..Cell::default() });
    }

    pub(super) fn end_cell(&mut self) {
        self.tc_borders_depth = 0;
        if let Some(cell) = self.cell.take() {
            self.cells.push(cell);
        }
    }

    pub(super) fn set_grid_span(&mut self, tag: &Tag<'_>) {
        if let Some(c) = self.cell.as_mut() {
            c.span =
                tag.attr("val").and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).clamp(1, 1024);
        }
    }

    /// `w:vMerge w:val="restart"` starts a vertical merge (`1`); a bare `w:vMerge` or
    /// `w:val="continue"` continues it (`2`).
    pub(super) fn set_vmerge(&mut self, tag: &Tag<'_>) {
        if let Some(c) = self.cell.as_mut() {
            c.vmerge = if tag.attr("val").as_deref() == Some("restart") { 1 } else { 2 };
        }
    }

    pub(super) fn set_cell_fill(&mut self, tag: &Tag<'_>) {
        if self.tc_borders_depth == 0
            && let Some(c) = self.cell.as_mut()
        {
            c.fill = tag.attr("fill").map_or(0, |v| rgb(&v));
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Converts a finished top-level table state into the wire model [`Table`].
    pub(super) fn finish(self) -> Table {
        let col_widths =
            if self.col_widths.iter().any(|&w| w != 0) { self.col_widths } else { Vec::new() };
        Table { rows: self.rows, col_widths, border: self.borders.resolve() }
    }

    /// Flattens a nested table into the enclosing outer cell, one paragraph per row.
    pub(super) fn flatten_into(self, outer: &mut Cell) {
        for row in self.rows {
            let mut b = ParaBuilder::new();
            for (i, c) in row.cells.iter().enumerate() {
                if i > 0 {
                    b.text(" │ ", 0, "");
                }
                for (k, p) in c.paras.iter().enumerate() {
                    if k > 0 {
                        b.text(" ", 0, "");
                    }
                    for r in &p.runs {
                        b.text(&r.text, r.style, &r.href);
                    }
                }
            }
            outer.paras.push(b.take(ParaStyle::Body));
        }
    }
}
