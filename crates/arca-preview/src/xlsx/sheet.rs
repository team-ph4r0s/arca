//! Worksheet XML parsing, shared formulas, formula recalculation, and cell comments.

use std::collections::{BTreeMap, HashMap};

use super::read_xml;
use super::styles::Formats;
use crate::PreviewError;
use crate::formula::{self, Book, ErrCode, Val};
use crate::model::CellKind;
use crate::numfmt;
use crate::opc::Package;
use crate::sink::{GridBuilder, Sink};
use crate::xml::{self, Flow, Handler, Tag, XmlError, unescape};

/// Most cells kept for the calculator in a whole workbook.
const MAX_CALC_CELLS: usize = 150_000;
/// Most formulas that are calculated in a workbook; beyond that none are.
pub(super) const MAX_CALC_FORMULAS: usize = 10_000;
/// Longest text kept for the calculator.
const MAX_CALC_TEXT: usize = 4096;
/// Longest shared formula kept to be moved to the cells that share it, and how many are kept.
const MAX_SHARED_FORMULA: usize = 4096;
const MAX_SHARED_MASTERS: usize = 100_000;

/// `AB12` → (zero-based column, one-based row).
pub(super) fn parse_ref(r: &str) -> Option<(u32, u32)> {
    let letters = r.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 || letters > 3 {
        return None;
    }
    let mut col = 0u32;
    for b in r.bytes().take(letters) {
        col = col.checked_mul(26)?.checked_add(u32::from(b.to_ascii_uppercase() - b'A' + 1))?;
    }
    let row: u32 = r.get(letters..)?.parse().ok()?;
    Some((col.checked_sub(1)?, row))
}

/// A `<hyperlink>` of a worksheet as written: the cells, the relationship and the location.
pub(super) struct RawLink {
    pub(super) cells: String,
    pub(super) rid: String,
    pub(super) location: String,
}

/// `A1` or `A1:B2` → (first row, last row, first column, last column); rows one-based.
pub(super) fn link_range(r: &str) -> Option<(u32, u32, u32, u32)> {
    let (a, b) = r.split_once(':').unwrap_or((r, r));
    let (c1, r1) = parse_ref(a.trim())?;
    let (c2, r2) = parse_ref(b.trim())?;
    Some((r1.min(r2), r1.max(r2), c1.min(c2), c1.max(c2)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FormulaKind {
    #[default]
    Normal,
    Shared,
    /// Array and data-table formulas: a spreadsheet calculates them differently.
    Other,
}

pub(super) struct SheetHandler<'a> {
    pub(super) grid: GridBuilder,
    pub(super) links: Vec<RawLink>,
    sst: &'a [String],
    formats: &'a mut Formats,
    date1904: bool,
    /// Every formula is a candidate for calculation, whatever result the file stores.
    recalc_all: bool,
    // Position.
    row: u32,
    next_col: u32,
    col: u32,
    row_ok: bool,
    // Current cell.
    in_cell: bool,
    ctype: String,
    style_idx: usize,
    v: String,
    f: String,
    is: String,
    in_v: bool,
    in_f: bool,
    in_is: bool,
    in_t: bool,
    pub(super) formulas: u64,
    stop: bool,
    max_text: usize,
    // The formula of the current cell.
    f_type: FormulaKind,
    f_si: String,
    /// Only collect what the calculator needs (a second pass over a sheet); no grid is built.
    collect_only: bool,
    // What the calculator needs: every cell's value, formulas that have no stored result.
    raw: BTreeMap<(u32, u32), formula::Cell>,
    raw_complete: bool,
    raw_cap: usize,
    shared: HashMap<String, (u32, u32, String)>,
    /// Shared formulas that could not be kept (too long or too many): the cells that share them
    /// show no formula text.
    pub(super) formulas_unshared: u64,
    /// Style of the cells whose formula has to be calculated.
    pub(super) uncached: BTreeMap<(u32, u32), usize>,
}

impl<'a> SheetHandler<'a> {
    pub(super) fn for_display(
        grid: GridBuilder,
        sst: &'a [String],
        formats: &'a mut Formats,
        flags: (bool, bool),
        max_text: usize,
    ) -> Self {
        Self::new(grid, sst, formats, flags, max_text, false, 0)
    }

    fn for_calc(
        policy: &crate::PreviewPolicy,
        sst: &'a [String],
        formats: &'a mut Formats,
        flags: (bool, bool),
        raw_cap: usize,
    ) -> Self {
        Self::new(
            GridBuilder::new(policy, 0),
            sst,
            formats,
            flags,
            policy.max_cell_bytes,
            true,
            raw_cap,
        )
    }

    fn new(
        grid: GridBuilder,
        sst: &'a [String],
        formats: &'a mut Formats,
        (date1904, recalc_all): (bool, bool),
        max_text: usize,
        collect_only: bool,
        raw_cap: usize,
    ) -> Self {
        Self {
            grid,
            links: Vec::new(),
            sst,
            formats,
            date1904,
            recalc_all,
            row: 0,
            next_col: 0,
            col: 0,
            row_ok: false,
            in_cell: false,
            ctype: String::new(),
            style_idx: 0,
            v: String::new(),
            f: String::new(),
            is: String::new(),
            in_v: false,
            in_f: false,
            in_is: false,
            in_t: false,
            formulas: 0,
            stop: false,
            max_text,
            f_type: FormulaKind::Normal,
            f_si: String::new(),
            collect_only,
            raw: BTreeMap::new(),
            raw_complete: true,
            raw_cap,
            shared: HashMap::new(),
            formulas_unshared: 0,
            uncached: BTreeMap::new(),
        }
    }

    /// The text shown for the formula of the current cell and the text the calculator is given
    /// (empty: it cannot); `None` for a cell without a formula.
    #[inline]
    fn formula_parts(&mut self) -> (String, Option<String>) {
        let own = self.f.trim();
        if !own.is_empty() {
            let own = own.to_owned();
            return match self.f_type {
                FormulaKind::Shared => {
                    // A master too long to be shifted is not kept: every cell that shares it
                    // would pay for lexing it again.
                    if own.len() <= MAX_SHARED_FORMULA && self.shared.len() < MAX_SHARED_MASTERS {
                        self.shared.insert(self.f_si.clone(), (self.row, self.col, own.clone()));
                    } else {
                        self.formulas_unshared = self.formulas_unshared.saturating_add(1);
                    }
                    (own.clone(), Some(own))
                }
                FormulaKind::Other => (own, Some(String::new())),
                FormulaKind::Normal => (own.clone(), Some(own)),
            };
        }
        if self.f_type != FormulaKind::Shared {
            return (String::new(), None);
        }
        // A cell that shares the formula of another, moved to its own place.
        match self.shared.get(&self.f_si) {
            Some((r0, c0, text)) => {
                let moved = formula::shifted(
                    text,
                    i64::from(self.row) - i64::from(*r0),
                    i64::from(self.col) - i64::from(*c0),
                )
                .unwrap_or_default();
                (moved.clone(), Some(moved))
            }
            None => (String::new(), Some(String::new())),
        }
    }

    /// Whether the file stores a result for the current cell.
    #[inline]
    fn has_stored_value(&self) -> bool {
        !self.v.trim().is_empty() || (self.ctype == "inlineStr" && !self.is.is_empty())
    }

    fn finish_cell(&mut self) {
        self.in_cell = false;
        if !self.row_ok {
            return;
        }
        if self.f_type != FormulaKind::Shared && self.f.is_empty() {
            // No formula: by far the most common cell.
            if self.collect_only {
                self.keep_for_calculation(None, false);
            } else {
                let (text, kind) = self.stored_text();
                if !self.grid.cell(self.col, kind, text) {
                    self.stop = true;
                }
            }
            return;
        }
        let (shown, source) = self.formula_parts();
        let stored = self.has_stored_value();
        // To be calculated if the file stores no result, or asks to be recalculated.
        let candidate = source.is_some() && (self.recalc_all || !stored);
        if self.collect_only {
            self.keep_for_calculation(source, candidate);
            return;
        }
        if source.is_some() {
            self.formulas = self.formulas.saturating_add(1);
        }
        if candidate && source.as_deref().is_some_and(|f| !f.is_empty()) {
            self.uncached.insert((self.row, self.col), self.style_idx);
        }
        let (text, kind) = if source.is_some() && !stored && !shown.is_empty() {
            // Shown as its text; replaced by the result if the calculator manages it.
            (format!("={shown}"), CellKind::Formula)
        } else {
            self.stored_text()
        };
        if !self.grid.cell(self.col, kind, text) {
            self.stop = true;
        }
    }

    /// The stored value of the current cell as the author sees it.
    #[inline]
    fn stored_text(&mut self) -> (String, CellKind) {
        let v = self.v.trim();
        match self.ctype.as_str() {
            "s" => match v.parse::<usize>().ok().and_then(|i| self.sst.get(i)) {
                Some(s) => (s.clone(), CellKind::Text),
                None => (String::new(), CellKind::Text),
            },
            "inlineStr" => (self.is.clone(), CellKind::Text),
            "str" => (self.v.clone(), CellKind::Text),
            "b" => (
                (if v == "1" || v.eq_ignore_ascii_case("true") { "TRUE" } else { "FALSE" })
                    .to_owned(),
                CellKind::Bool,
            ),
            "e" => (v.to_owned(), CellKind::Error),
            "d" => (v.to_owned(), CellKind::Date),
            _ => match v.parse::<f64>() {
                Ok(n) if !v.is_empty() => {
                    let date1904 = self.date1904;
                    match self.formats.for_style(self.style_idx) {
                        Some(fmt) => fmt.number(n, date1904),
                        None => (numfmt::general(n), CellKind::Number),
                    }
                }
                _ => (self.v.clone(), CellKind::Text),
            },
        }
    }

    /// The stored value of the current cell in the terms of the calculator.
    fn stored_value(&self) -> Val {
        let v = self.v.trim();
        match self.ctype.as_str() {
            "s" => match v.parse::<usize>().ok().and_then(|i| self.sst.get(i)) {
                Some(s) => Val::Str(s.clone()),
                None => Val::Empty,
            },
            "inlineStr" => Val::Str(self.is.clone()),
            "str" | "d" => Val::Str(self.v.clone()),
            "b" => Val::Bool(v == "1" || v.eq_ignore_ascii_case("true")),
            "e" => Val::Err(ErrCode::from_text(v).unwrap_or(ErrCode::Value)),
            _ => match v.parse::<f64>() {
                Ok(n) if n.is_finite() && !v.is_empty() => Val::Num(n),
                _ if v.is_empty() => Val::Empty,
                _ => Val::Str(self.v.clone()),
            },
        }
    }

    fn keep_for_calculation(&mut self, source: Option<String>, uncached: bool) {
        if !self.raw_complete {
            return;
        }
        let value = if uncached { Val::Empty } else { self.stored_value() };
        let formula = if uncached { source } else { None };
        if value == Val::Empty && formula.is_none() {
            return;
        }
        if matches!(&value, Val::Str(t) if t.len() > MAX_CALC_TEXT) {
            // Not a text the calculator can be trusted with: what refers to it must not be
            // calculated either.
            self.raw_complete = false;
            self.raw.clear();
            return;
        }
        if self.raw.len() >= self.raw_cap {
            self.raw_complete = false;
            self.raw.clear();
            return;
        }
        self.raw.insert((self.row, self.col), formula::Cell { value, formula });
    }
}

impl Handler for SheetHandler<'_> {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        match tag.local() {
            "row" => {
                let r = tag.attr("r").and_then(|v| v.parse::<u32>().ok());
                self.row = r.unwrap_or_else(|| self.row.saturating_add(1));
                self.next_col = 0;
                let hidden = tag.attr("hidden").is_some_and(|v| matches!(&*v, "1" | "true"));
                self.row_ok = self.collect_only || self.grid.row(self.row, hidden);
                if !self.row_ok {
                    self.stop = true;
                }
            }
            "col" if !self.in_cell => {
                // `<col min max hidden>`: one-based, inclusive.
                if tag.attr("hidden").is_some_and(|v| matches!(&*v, "1" | "true")) {
                    let num = |n: &str| tag.attr(n).and_then(|v| v.parse::<u32>().ok());
                    if let (Some(min), Some(max)) = (num("min"), num("max")) {
                        self.grid.hide_columns(min.saturating_sub(1), max.saturating_sub(1));
                    }
                }
            }
            "c" => {
                self.in_cell = true;
                if let Some((col, row)) = tag.attr("r").as_deref().and_then(parse_ref) {
                    self.col = col;
                    if row != self.row && row > 0 && self.row_ok {
                        // A cell that disagrees with its row: keep the row's number.
                    }
                } else {
                    self.col = self.next_col;
                }
                self.next_col = self.col.saturating_add(1);
                self.ctype = tag.attr("t").unwrap_or_default().into_owned();
                self.style_idx = tag.attr("s").and_then(|v| v.parse().ok()).unwrap_or(0);
                self.v.clear();
                self.f.clear();
                self.is.clear();
                self.f_type = FormulaKind::Normal;
                self.f_si.clear();
            }
            "v" if self.in_cell => self.in_v = true,
            "f" if self.in_cell => {
                self.in_f = true;
                self.f_si = tag.attr("si").unwrap_or_default().into_owned();
                self.f_type = match tag.attr("t").as_deref() {
                    Some("shared") => FormulaKind::Shared,
                    Some("array" | "dataTable") => FormulaKind::Other,
                    _ => FormulaKind::Normal,
                };
            }
            "is" if self.in_cell => self.in_is = true,
            "t" if self.in_is => self.in_t = true,
            "rPh" => return Flow::SkipChildren,
            "hyperlink" if self.links.len() < 20_000 => {
                self.links.push(RawLink {
                    cells: tag.attr("ref").unwrap_or_default().into_owned(),
                    rid: tag.attr_rel("id").unwrap_or_default().into_owned(),
                    location: tag.attr("location").unwrap_or_default().into_owned(),
                });
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        match local {
            "c" => self.finish_cell(),
            "v" => self.in_v = false,
            "f" => self.in_f = false,
            "is" => self.in_is = false,
            "t" => self.in_t = false,
            _ => {}
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) -> Result<(), XmlError> {
        let target = if self.in_v {
            &mut self.v
        } else if self.in_f {
            &mut self.f
        } else if self.in_t {
            &mut self.is
        } else {
            return Ok(());
        };
        if target.len() < self.max_text {
            if cdata {
                target.push_str(raw);
            } else {
                target.push_str(&unescape(raw)?);
            }
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.stop
    }
}

// ---------------------------------------------------------------------------
// Formula calculation
// ---------------------------------------------------------------------------

/// A sheet whose grid waits for the results of its formulas.
pub(super) struct Waiting {
    pub(super) sec: crate::sink::SectionId,
    pub(super) sheet: usize,
    pub(super) grid: crate::model::Grid,
    pub(super) styles: BTreeMap<(u32, u32), usize>,
}

/// Reads the sheets once more, this time only for their values, and calculates the formulas that
/// have no stored result. Only done for a workbook that has some: the common one pays nothing.
pub(super) fn calculate(
    pkg: &mut Package<'_>,
    parts: &[(String, String)],
    sink: &Sink<'_>,
    sst: &[String],
    formats: &mut Formats,
    (date1904, recalc_all): (bool, bool),
) -> Result<formula::Outcome, PreviewError> {
    let mut book = Book::new(date1904);
    let mut cells = 0usize;
    for (name, part) in parts {
        let mut sheet = formula::Sheet::new(name, BTreeMap::new(), false);
        if let Some(text) = read_xml(pkg, part)? {
            let mut h = SheetHandler::for_calc(
                sink.policy,
                sst,
                formats,
                (date1904, recalc_all),
                MAX_CALC_CELLS.saturating_sub(cells),
            );
            let ended = xml::drive(&text, pkg.limits(), &mut h);
            cells = cells.saturating_add(h.raw.len());
            // A sheet that could not be read to the end is not a sheet to calculate from.
            sheet = formula::Sheet::new(
                name,
                std::mem::take(&mut h.raw),
                h.raw_complete && ended.is_ok(),
            );
        }
        book.add(sheet);
    }
    Ok(book.calculate())
}

/// Writes the calculated values into the cells that showed a formula; returns how many.
pub(super) fn fill_calculated(
    grid: &mut crate::model::Grid,
    sheet: usize,
    styles: &BTreeMap<(u32, u32), usize>,
    outcome: &formula::Outcome,
    formats: &mut Formats,
    date1904: bool,
) -> u64 {
    let mut done = 0u64;
    for row in &mut grid.rows {
        for cell in &mut row.cells {
            let (Some(value), Some(&style_idx)) = (
                outcome.values.get(&(sheet, row.index, cell.col)),
                styles.get(&(row.index, cell.col)),
            ) else {
                continue;
            };
            let (text, kind) = match value {
                Val::Num(n) => {
                    let text = match formats.for_style(style_idx) {
                        Some(fmt) => fmt.number(*n, date1904).0,
                        None => numfmt::general(*n),
                    };
                    (text, CellKind::Calculated)
                }
                Val::Str(t) => (t.clone(), CellKind::Calculated),
                Val::Bool(b) => {
                    ((if *b { "TRUE" } else { "FALSE" }).to_owned(), CellKind::Calculated)
                }
                Val::Err(e) => (e.text().to_owned(), CellKind::Error),
                Val::Empty => ("0".to_owned(), CellKind::Calculated),
            };
            cell.text = text;
            cell.kind = kind;
            done = done.saturating_add(1);
        }
    }
    done
}

// ---------------------------------------------------------------------------
// Cell comments (legacy notes)
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct CommentsHandler {
    authors: Vec<String>,
    in_author: bool,
    cur_ref: String,
    cur_author: usize,
    in_text: bool,
    in_comment: bool,
    text: String,
    pub(super) out: Vec<(String, String, String)>,
}

impl Handler for CommentsHandler {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        match tag.local() {
            "author" => {
                self.in_author = true;
                self.authors.push(String::new());
            }
            "comment" => {
                self.in_comment = true;
                self.cur_ref = tag.attr("ref").unwrap_or_default().into_owned();
                self.cur_author = tag.attr("authorId").and_then(|v| v.parse().ok()).unwrap_or(0);
                self.text.clear();
            }
            "t" if self.in_comment => self.in_text = true,
            "rPh" => return Flow::SkipChildren,
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        match local {
            "author" => self.in_author = false,
            "t" => self.in_text = false,
            "comment" => {
                self.in_comment = false;
                let author = self.authors.get(self.cur_author).cloned().unwrap_or_default();
                self.out.push((
                    std::mem::take(&mut self.cur_ref),
                    author,
                    std::mem::take(&mut self.text),
                ));
            }
            _ => {}
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) -> Result<(), XmlError> {
        let s = if cdata { std::borrow::Cow::Borrowed(raw) } else { unescape(raw)? };
        if self.in_author {
            if let Some(a) = self.authors.last_mut()
                && a.len() < 256
            {
                a.push_str(&s);
            }
        } else if self.in_text && self.text.len() < 32_768 {
            self.text.push_str(&s);
        }
        Ok(())
    }
}
