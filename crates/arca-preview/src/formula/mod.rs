// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Spreadsheet formulas, calculated for cells that have no stored result.
//!
//! Files written by libraries (openpyxl, xlsxwriter, …) keep the text of a formula and no result;
//! a spreadsheet application would calculate it when the file is opened. This is a small, strictly
//! read-only calculator for exactly that case. A cell that has a stored result is never
//! recalculated.
//!
//! What it is:
//!
//! * **pure** — a formula can read cells of this workbook and nothing else: no files, network,
//!   clock, random numbers, external workbooks, defined names, add-ins, DDE or macros; a function
//!   that needs any of them (`WEBSERVICE`, `INDIRECT`, `TODAY`, `RAND`, `CALL`, …) is simply not
//!   known and the cell keeps showing its formula;
//! * **bounded** — formula length, nesting, the number of steps (also counting the cells that a
//!   range visits), the length of a chain of dependent cells and the length of produced text are
//!   all capped; going over any of them leaves the cell unevaluated, never wrong;
//! * **honest** — whatever is not understood (arrays, unknown functions, circular references,
//!   dates written as text) is [`E::Fail`]: the cell shows its formula text and nothing that
//!   depends on it is calculated either.
//!
//! Results follow Excel (error propagation, text/number/boolean ordering in comparisons, rounding
//! half away from zero after normalising to 15 significant digits).

use std::collections::{BTreeMap, HashMap, HashSet};

mod eval;
mod funcs_lookup;
mod funcs_math;
mod parse;
#[cfg(test)]
mod tests;

use eval::{Eval, Memo, memo_key};
pub(crate) use parse::shifted;
#[cfg(test)]
use parse::{Tok, column_name, lex};

/// Longest formula (in characters) that is looked at.
const MAX_FORMULA_CHARS: usize = 4096;
/// Longest text a lookup key or a criterion may have (Excel answers `#VALUE!` beyond it); it
/// bounds the cost of wildcard matching, which is the product of pattern and text lengths.
const MAX_KEY_CHARS: usize = 255;
/// Most tokens in one formula.
const MAX_TOKENS: usize = 2048;
/// Deepest nesting of parentheses and function calls.
const MAX_NESTING: u32 = 48;
/// Longest chain of cells that depend on one another (recursion depth of the calculator).
const MAX_CHAIN: u32 = 96;
/// Steps (expression nodes and visited cells) one workbook may cost.
const STEP_LIMIT: u64 = 150_000;
/// Longest text a formula may produce.
const MAX_TEXT_CHARS: usize = 32_767;
/// Last row and column of a sheet.
const MAX_ROW: u32 = 1_048_576;
const MAX_COL: u32 = 16_384;

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// An error value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrCode {
    Null,
    Div0,
    Value,
    Ref,
    Name,
    Num,
    Na,
}

impl ErrCode {
    const ALL: [Self; 7] =
        [Self::Null, Self::Div0, Self::Value, Self::Ref, Self::Name, Self::Num, Self::Na];

    /// The text a spreadsheet shows.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Null => "#NULL!",
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::Na => "#N/A",
        }
    }

    pub(crate) fn from_text(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.text().eq_ignore_ascii_case(s))
    }
}

/// A cell value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Empty,
    Num(f64),
    Str(String),
    Bool(bool),
    Err(ErrCode),
}

/// Why a formula could not be calculated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fail {
    /// Something this calculator does not do (or would do differently from a spreadsheet).
    Unsupported,
    /// A chain of dependent cells longer than [`MAX_CHAIN`].
    Deep,
    /// The step budget is spent.
    Budget,
}

/// Both ways a calculation can end early: with an error *value* (which a formula can catch) or
/// by not being calculable at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum E {
    Err(ErrCode),
    Fail(Fail),
}

impl From<ErrCode> for E {
    fn from(e: ErrCode) -> Self {
        Self::Err(e)
    }
}

impl From<Fail> for E {
    fn from(f: Fail) -> Self {
        Self::Fail(f)
    }
}

type X<T> = Result<T, E>;

const UNSUPPORTED: E = E::Fail(Fail::Unsupported);

/// An error value as early return from a function body.
fn err<T>(e: ErrCode) -> X<T> {
    Err(E::Err(e))
}

// ---------------------------------------------------------------------------
// Workbook model
// ---------------------------------------------------------------------------

/// One cell as the calculator sees it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cell {
    /// The stored value (empty for a cell whose formula has to be calculated).
    pub(crate) value: Val,
    /// The formula to calculate (without `=`); `Some("")` marks one that cannot be.
    pub(crate) formula: Option<String>,
}

/// One sheet: its non-empty cells by (row, column), one-based row and zero-based column.
#[derive(Debug, Default)]
pub(crate) struct Sheet {
    name: String,
    cells: BTreeMap<(u32, u32), Cell>,
    max_row: u32,
    max_col: u32,
    /// All cells of the sheet are here. When not, nothing may refer to it.
    complete: bool,
}

impl Sheet {
    pub(crate) fn new(name: &str, cells: BTreeMap<(u32, u32), Cell>, complete: bool) -> Self {
        let max_row = cells.keys().map(|k| k.0).max().unwrap_or(0);
        let max_col = cells.keys().map(|k| k.1).max().unwrap_or(0);
        Self { name: name.to_owned(), cells, max_row, max_col, complete }
    }
}

/// The sheets of a workbook that were read.
#[derive(Debug, Default)]
pub(crate) struct Book {
    sheets: Vec<Sheet>,
    index: HashMap<String, usize>,
    date1904: bool,
}

/// What came out.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    /// Results by (sheet index, row, column) — only for cells that were calculated.
    pub(crate) values: BTreeMap<(usize, u32, u32), Val>,
    /// Formulas that were looked at and could not be calculated.
    pub(crate) failed: u64,
}

impl Book {
    pub(crate) fn new(date1904: bool) -> Self {
        Self { date1904, ..Self::default() }
    }

    /// Adds a sheet; its index is the order of the calls.
    pub(crate) fn add(&mut self, sheet: Sheet) -> usize {
        let at = self.sheets.len();
        self.index.entry(sheet.name.to_lowercase()).or_insert(at);
        self.sheets.push(sheet);
        at
    }

    fn sheet(&self, i: usize) -> Option<&Sheet> {
        self.sheets.get(i)
    }

    /// Calculates every cell that holds a formula and no stored result.
    pub(crate) fn calculate(&self) -> Outcome {
        let mut ev = Eval::new(self);
        let mut todo: Vec<(usize, u32, u32)> = Vec::new();
        for (si, sh) in self.sheets.iter().enumerate() {
            for (&(r, c), cell) in &sh.cells {
                if cell.formula.is_some() {
                    todo.push((si, r, c));
                }
            }
        }
        // Forward first: most formulas refer to cells above and to the left, so by the time
        // they are asked for their precedents are already known and the recursion stays shallow.
        // Cells that still hit the chain limit get a second go from the other end.
        let mut deep: Vec<(usize, u32, u32)> = Vec::new();
        for &(si, r, c) in &todo {
            if let Err(E::Fail(Fail::Deep)) = ev.cell(si, r, c) {
                deep.push((si, r, c));
            }
        }
        let deep: HashSet<(usize, u32, u32)> = deep.into_iter().collect();
        for &(si, r, c) in todo.iter().rev() {
            if deep.contains(&(si, r, c)) {
                let _ = ev.cell(si, r, c);
            }
        }
        let mut out = Outcome::default();
        for &(si, r, c) in &todo {
            match ev.memo.get(&memo_key(si, r, c)) {
                Some(Memo::Done(v)) => {
                    let v = if *v == Val::Empty { Val::Num(0.0) } else { v.clone() };
                    out.values.insert((si, r, c), v);
                }
                _ => out.failed = out.failed.saturating_add(1),
            }
        }
        out
    }
}
