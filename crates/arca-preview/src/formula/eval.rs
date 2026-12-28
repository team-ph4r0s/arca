// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Formula evaluator, coercions, range traversal, value comparison and logical/info functions.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::numfmt;

use super::funcs_math::{finite, power, text_to_number};
use super::parse::{Bin, Expr, parse, to_usize};
use super::{
    Book, E, ErrCode, Fail, MAX_CHAIN, MAX_TEXT_CHARS, STEP_LIMIT, UNSUPPORTED, Val, X, err,
};

/// Sheet, row (21 bits) and column (14 bits) in one number.
pub(super) fn memo_key(sheet: usize, row: u32, col: u32) -> u64 {
    (u64::try_from(sheet).unwrap_or(0) << 40) | (u64::from(row) << 16) | u64::from(col)
}

#[derive(Debug, Clone)]
pub(super) enum Memo {
    Busy,
    Done(Val),
    Failed,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Rng {
    pub(super) sheet: usize,
    pub(super) r1: u32,
    pub(super) c1: u32,
    pub(super) r2: u32,
    pub(super) c2: u32,
}

impl Rng {
    pub(super) fn single(self) -> bool {
        self.r1 == self.r2 && self.c1 == self.c2
    }

    pub(super) fn rows(self) -> u32 {
        self.r2 - self.r1 + 1
    }

    pub(super) fn cols(self) -> u32 {
        self.c2 - self.c1 + 1
    }
}

pub(super) enum Opd {
    V(Val),
    R(Rng),
}

pub(super) struct Eval<'a> {
    pub(super) book: &'a Book,
    pub(super) memo: BTreeMap<u64, Memo>,
    steps: u64,
    depth: u32,
    /// The sheet of the formula being calculated.
    sheet: usize,
}

pub(super) fn need(argc: usize, lo: usize, hi: usize) -> X<()> {
    if (lo..=hi).contains(&argc) { Ok(()) } else { Err(UNSUPPORTED) }
}

pub(super) fn num_opd(n: f64) -> X<Opd> {
    Ok(Opd::V(Val::Num(finite(n)?)))
}

pub(super) fn text_opd(s: String) -> X<Opd> {
    if s.chars().count() > MAX_TEXT_CHARS { err(ErrCode::Value) } else { Ok(Opd::V(Val::Str(s))) }
}

pub(super) fn bool_opd(b: bool) -> Opd {
    Opd::V(Val::Bool(b))
}

impl<'a> Eval<'a> {
    pub(super) fn new(book: &'a Book) -> Self {
        Self { book, memo: BTreeMap::new(), steps: 0, depth: 0, sheet: 0 }
    }

    pub(super) fn step(&mut self, n: u64) -> X<()> {
        self.steps = self.steps.saturating_add(n);
        if self.steps > STEP_LIMIT {
            return Err(E::Fail(Fail::Budget));
        }
        Ok(())
    }

    /// The value of a cell, calculating its formula if it has one without a stored result.
    pub(super) fn cell(&mut self, si: usize, r: u32, c: u32) -> X<Val> {
        let Some(sheet) = self.book.sheet(si) else {
            return err(ErrCode::Ref);
        };
        let Some(cell) = sheet.cells.get(&(r, c)) else {
            return Ok(Val::Empty);
        };
        let Some(src) = cell.formula.as_deref() else {
            return Ok(cell.value.clone());
        };
        match self.memo.get(&memo_key(si, r, c)) {
            Some(Memo::Done(v)) => return Ok(v.clone()),
            Some(Memo::Failed) | Some(Memo::Busy) => return Err(UNSUPPORTED),
            None => {}
        }
        if self.depth >= MAX_CHAIN {
            return Err(E::Fail(Fail::Deep));
        }
        self.step(1)?;
        self.memo.insert(memo_key(si, r, c), Memo::Busy);
        let saved = (self.sheet, self.depth);
        self.sheet = si;
        self.depth += 1;
        let expr = parse(src);
        let result = match &expr {
            Some(e) => self.eval(e).and_then(|o| self.scalar(o)),
            None => Err(UNSUPPORTED),
        };
        (self.sheet, self.depth) = saved;
        match result {
            Ok(v) => {
                self.memo.insert(memo_key(si, r, c), Memo::Done(v.clone()));
                Ok(v)
            }
            // An error value is a result like any other.
            Err(E::Err(code)) => {
                let v = Val::Err(code);
                self.memo.insert(memo_key(si, r, c), Memo::Done(v.clone()));
                Ok(v)
            }
            Err(E::Fail(Fail::Unsupported)) => {
                self.memo.insert(memo_key(si, r, c), Memo::Failed);
                Err(UNSUPPORTED)
            }
            Err(E::Fail(f)) => {
                // Not the formula's fault: leave it to be tried again.
                self.memo.remove(&memo_key(si, r, c));
                Err(E::Fail(f))
            }
        }
    }

    fn scalar(&mut self, o: Opd) -> X<Val> {
        match o {
            Opd::V(v) => Ok(v),
            Opd::R(r) if r.single() => self.cell(r.sheet, r.r1, r.c1),
            // Implicit intersection and arrays are what a spreadsheet would do differently.
            Opd::R(_) => Err(UNSUPPORTED),
        }
    }

    pub(super) fn value(&mut self, e: &Expr) -> X<Val> {
        let o = self.eval(e)?;
        self.scalar(o)
    }

    fn eval(&mut self, e: &Expr) -> X<Opd> {
        self.step(1)?;
        match e {
            Expr::Missing => Ok(Opd::V(Val::Empty)),
            Expr::Num(n) => Ok(Opd::V(Val::Num(*n))),
            Expr::Str(s) => Ok(Opd::V(Val::Str(s.clone()))),
            Expr::Bool(b) => Ok(Opd::V(Val::Bool(*b))),
            Expr::Err(c) => Ok(Opd::V(Val::Err(*c))),
            Expr::Ref { .. } => {
                let rng = self.ref_range(e)?;
                if rng.single() {
                    Ok(Opd::V(self.cell(rng.sheet, rng.r1, rng.c1)?))
                } else {
                    Ok(Opd::R(rng))
                }
            }
            Expr::Neg(inner) => {
                let v = self.value(inner)?;
                let n = self.num(&v)?;
                Ok(Opd::V(Val::Num(-n)))
            }
            Expr::Pct(inner) => {
                let v = self.value(inner)?;
                let n = self.num(&v)?;
                Ok(Opd::V(Val::Num(finite(n / 100.0)?)))
            }
            Expr::Bin(op, a, b) => {
                let l = self.value(a)?;
                let r = self.value(b)?;
                self.binary(*op, &l, &r).map(Opd::V)
            }
            Expr::Call(name, args) => match self.call(name, args) {
                Ok(o) => Ok(o),
                Err(E::Err(c)) => Ok(Opd::V(Val::Err(c))),
                Err(f) => Err(f),
            },
        }
    }

    /// The cells a reference names, whatever their number.
    fn ref_range(&mut self, e: &Expr) -> X<Rng> {
        let Expr::Ref { sheet, r1, c1, r2, c2 } = e else {
            return Err(UNSUPPORTED);
        };
        let si = match sheet {
            None => self.sheet,
            Some(name) => match self.book.index.get(&name.to_lowercase()) {
                Some(&i) => i,
                // A sheet that was not read (or does not exist).
                None => return Err(UNSUPPORTED),
            },
        };
        if !self.book.sheet(si).is_some_and(|sh| sh.complete) {
            return Err(UNSUPPORTED);
        }
        Ok(Rng { sheet: si, r1: *r1, c1: *c1, r2: *r2, c2: *c2 })
    }

    /// Like [`Self::eval`], but a reference stays a reference even when it names one cell: a
    /// function treats the contents of a cell it is pointed at differently from a typed value
    /// (`SUM` skips text in a cell and refuses text typed in).
    pub(super) fn operand(&mut self, e: &Expr) -> X<Opd> {
        if matches!(e, Expr::Ref { .. }) {
            self.step(1)?;
            self.ref_range(e).map(Opd::R)
        } else {
            self.eval(e)
        }
    }

    // ---- coercions -----------------------------------------------------------------------

    pub(super) fn num(&self, v: &Val) -> X<f64> {
        match v {
            Val::Empty => Ok(0.0),
            Val::Num(n) => Ok(*n),
            Val::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            Val::Err(c) => err(*c),
            Val::Str(s) => text_to_number(s),
        }
    }

    pub(super) fn text(&self, v: &Val) -> X<String> {
        match v {
            Val::Empty => Ok(String::new()),
            Val::Num(n) => Ok(numfmt::general(*n)),
            Val::Str(s) => Ok(s.clone()),
            Val::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.to_owned()),
            Val::Err(c) => err(*c),
        }
    }

    pub(super) fn truth(&self, v: &Val) -> X<bool> {
        match v {
            Val::Empty => Ok(false),
            Val::Num(n) => Ok(*n != 0.0),
            Val::Bool(b) => Ok(*b),
            Val::Err(c) => err(*c),
            Val::Str(s) => {
                if s.eq_ignore_ascii_case("TRUE") {
                    Ok(true)
                } else if s.eq_ignore_ascii_case("FALSE") {
                    Ok(false)
                } else {
                    err(ErrCode::Value)
                }
            }
        }
    }

    fn binary(&self, op: Bin, l: &Val, r: &Val) -> X<Val> {
        match op {
            Bin::Cat => {
                let mut s = self.text(l)?;
                s.push_str(&self.text(r)?);
                if s.chars().count() > MAX_TEXT_CHARS {
                    return err(ErrCode::Value);
                }
                Ok(Val::Str(s))
            }
            Bin::Eq | Bin::Ne | Bin::Lt | Bin::Le | Bin::Gt | Bin::Ge => {
                let ord = compare(l, r)?;
                Ok(Val::Bool(match op {
                    Bin::Eq => ord == Ordering::Equal,
                    Bin::Ne => ord != Ordering::Equal,
                    Bin::Lt => ord == Ordering::Less,
                    Bin::Le => ord != Ordering::Greater,
                    Bin::Gt => ord == Ordering::Greater,
                    _ => ord != Ordering::Less,
                }))
            }
            Bin::Add | Bin::Sub | Bin::Mul | Bin::Div | Bin::Pow => {
                let a = self.num(l)?;
                let b = self.num(r)?;
                match op {
                    Bin::Add => Ok(Val::Num(finite(a + b)?)),
                    Bin::Sub => Ok(Val::Num(finite(a - b)?)),
                    Bin::Mul => Ok(Val::Num(finite(a * b)?)),
                    Bin::Div => {
                        if b == 0.0 {
                            err(ErrCode::Div0)
                        } else {
                            Ok(Val::Num(finite(a / b)?))
                        }
                    }
                    _ => power(a, b).map(Val::Num),
                }
            }
        }
    }

    // ---- ranges --------------------------------------------------------------------------

    /// The non-empty cells of a range in row-major order, with their positions.
    pub(super) fn cells_of(&mut self, r: Rng) -> X<Vec<((u32, u32), Val)>> {
        let book = self.book;
        let sh = book.sheet(r.sheet).ok_or(UNSUPPORTED)?;
        let mut out = Vec::new();
        for (&(row, col), cell) in sh.cells.range((r.r1, 0)..=(r.r2, u32::MAX)) {
            // Cells beside the range are walked past, so they are charged too: a narrow column
            // range over a wide sheet is as much work as a wide one.
            self.step(1)?;
            if col < r.c1 || col > r.c2 {
                continue;
            }
            let v = match cell.formula {
                None => cell.value.clone(),
                Some(_) => self.cell(r.sheet, row, col)?,
            };
            if v != Val::Empty {
                out.push(((row, col), v));
            }
        }
        Ok(out)
    }

    /// How much of a vector range lies within the used part of its sheet: lookups over a whole
    /// column stop where the data stops.
    pub(super) fn used(&self, r: Rng, vertical: bool) -> u32 {
        let Some(sh) = self.book.sheet(r.sheet) else {
            return 0;
        };
        let (len, top, max) =
            if vertical { (r.rows(), r.r1, sh.max_row) } else { (r.cols(), r.c1, sh.max_col) };
        if max < top { 0 } else { len.min(max - top + 1) }
    }

    pub(super) fn cell_at(&mut self, r: Rng, row_off: u32, col_off: u32) -> X<Val> {
        self.cell(r.sheet, r.r1 + row_off, r.c1 + col_off)
    }

    /// Every argument flattened: `(from_a_range, value)`; empty cells of ranges are left out.
    pub(super) fn flat(&mut self, args: &[Expr]) -> X<Vec<(bool, Val)>> {
        let mut out = Vec::new();
        for a in args {
            match self.operand(a)? {
                Opd::V(v) => out.push((false, v)),
                Opd::R(r) => {
                    for (_, v) in self.cells_of(r)? {
                        out.push((true, v));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Like [`Self::flat`], but an argument that is itself an error stays a value instead of
    /// ending the calculation (`COUNT(1/0)` is 0, `COUNTA(1/0)` is 1).
    pub(super) fn flat_lenient(&mut self, args: &[Expr]) -> X<Vec<(bool, Val)>> {
        let mut out = Vec::new();
        for a in args {
            match self.flat(std::slice::from_ref(a)) {
                Ok(v) => out.extend(v),
                Err(E::Err(c)) => out.push((false, Val::Err(c))),
                Err(f) => return Err(f),
            }
        }
        Ok(out)
    }

    /// Numbers for SUM-like functions: from ranges only real numbers, directly typed arguments
    /// are coerced; errors anywhere propagate.
    pub(super) fn numbers(&mut self, args: &[Expr]) -> X<Vec<f64>> {
        let mut out = Vec::new();
        for (from_range, v) in self.flat(args)? {
            match (&v, from_range) {
                (Val::Err(c), _) => return err(*c),
                (Val::Num(n), _) => out.push(*n),
                (_, true) => {}
                (Val::Bool(b), false) => out.push(if *b { 1.0 } else { 0.0 }),
                (Val::Empty, false) => {}
                (Val::Str(s), false) => out.push(text_to_number(s)?),
            }
        }
        Ok(out)
    }

    pub(super) fn arg_val(&mut self, args: &[Expr], i: usize) -> X<Val> {
        match args.get(i) {
            Some(e) => self.value(e),
            None => Ok(Val::Empty),
        }
    }

    pub(super) fn arg_num(&mut self, args: &[Expr], i: usize) -> X<f64> {
        let v = self.arg_val(args, i)?;
        self.num(&v)
    }

    pub(super) fn arg_text(&mut self, args: &[Expr], i: usize) -> X<String> {
        let v = self.arg_val(args, i)?;
        self.text(&v)
    }

    pub(super) fn arg_opt_num(&mut self, args: &[Expr], i: usize, default: f64) -> X<f64> {
        match args.get(i) {
            None | Some(Expr::Missing) => Ok(default),
            Some(_) => self.arg_num(args, i),
        }
    }

    pub(super) fn arg_range(&mut self, args: &[Expr], i: usize) -> X<Rng> {
        match args.get(i).map(|e| self.operand(e)).transpose()? {
            Some(Opd::R(r)) => Ok(r),
            Some(Opd::V(_)) | None => Err(UNSUPPORTED),
        }
    }

    /// An argument that is only evaluated when it is chosen.
    pub(super) fn branch(&mut self, e: Option<&Expr>) -> X<Opd> {
        match e {
            None | Some(Expr::Missing) => Ok(Opd::V(Val::Num(0.0))),
            Some(e) => self.eval(e),
        }
    }

    // ---- functions -----------------------------------------------------------------------

    fn call(&mut self, name: &str, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        match name {
            // ---- logic ----
            "TRUE" => {
                need(argc, 0, 0)?;
                Ok(bool_opd(true))
            }
            "FALSE" => {
                need(argc, 0, 0)?;
                Ok(bool_opd(false))
            }
            "IF" => {
                need(argc, 2, 3)?;
                let c = self.arg_val(args, 0)?;
                if self.truth(&c)? {
                    self.branch(args.get(1))
                } else if argc == 3 {
                    self.branch(args.get(2))
                } else {
                    Ok(bool_opd(false))
                }
            }
            "IFS" => {
                need(argc, 1, 255)?;
                if !argc.is_multiple_of(2) {
                    return err(ErrCode::Value);
                }
                for pair in args.chunks_exact(2) {
                    let [cond, val] = pair else {
                        return Err(UNSUPPORTED);
                    };
                    let c = self.value(cond)?;
                    if self.truth(&c)? {
                        return self.branch(Some(val));
                    }
                }
                err(ErrCode::Na)
            }
            "SWITCH" => {
                need(argc, 3, 255)?;
                let target = self.value(args.first().ok_or(UNSUPPORTED)?)?;
                if let Val::Err(c) = target {
                    return err(c);
                }
                let rest = args.get(1..).ok_or(UNSUPPORTED)?;
                let mut i = 0;
                while i + 1 < rest.len() {
                    let cand = self.value(rest.get(i).ok_or(UNSUPPORTED)?)?;
                    if compare(&target, &cand)? == Ordering::Equal {
                        return self.branch(rest.get(i + 1));
                    }
                    i += 2;
                }
                if let Some(default) = rest.get(i) {
                    self.branch(Some(default))
                } else {
                    err(ErrCode::Na)
                }
            }
            "IFERROR" | "IFNA" => {
                need(argc, 2, 2)?;
                let first = args.first().ok_or(UNSUPPORTED)?;
                let caught = match self.eval(first).and_then(|o| self.scalar(o)) {
                    Ok(Val::Err(c)) | Err(E::Err(c)) => Some(c),
                    Ok(v) => return Ok(Opd::V(v)),
                    Err(f) => return Err(f),
                };
                match caught {
                    Some(ErrCode::Na) => self.branch(args.get(1)),
                    Some(_) if name == "IFERROR" => self.branch(args.get(1)),
                    Some(c) => err(c),
                    None => Err(UNSUPPORTED),
                }
            }
            "AND" | "OR" | "XOR" => {
                need(argc, 1, 255)?;
                let mut seen = false;
                let mut acc = name == "AND";
                let mut parity = false;
                for (from_range, v) in self.flat(args)? {
                    let b = match (&v, from_range) {
                        (Val::Err(c), _) => return err(*c),
                        (Val::Str(_) | Val::Empty, true) => continue,
                        (Val::Empty, false) => false,
                        _ => self.truth(&v)?,
                    };
                    seen = true;
                    match name {
                        "AND" => acc &= b,
                        "OR" => acc |= b,
                        _ => parity ^= b,
                    }
                }
                if !seen {
                    return err(ErrCode::Value);
                }
                Ok(bool_opd(if name == "XOR" { parity } else { acc }))
            }
            "NOT" => {
                need(argc, 1, 1)?;
                let v = self.arg_val(args, 0)?;
                Ok(bool_opd(!self.truth(&v)?))
            }
            "CHOOSE" => {
                need(argc, 2, 255)?;
                let i = self.arg_num(args, 0)?.trunc();
                if i < 1.0 || i >= argc as f64 {
                    return err(ErrCode::Value);
                }
                self.branch(args.get(to_usize(i)))
            }
            // ---- information ----
            "ISNUMBER" | "ISTEXT" | "ISBLANK" | "ISLOGICAL" | "ISERROR" | "ISERR" | "ISNA"
            | "ISNONTEXT" => {
                need(argc, 1, 1)?;
                let v = match args.first().map(|e| self.eval(e).and_then(|o| self.scalar(o))) {
                    Some(Ok(v)) => v,
                    Some(Err(E::Err(c))) => Val::Err(c),
                    Some(Err(f)) => return Err(f),
                    None => return Err(UNSUPPORTED),
                };
                Ok(bool_opd(match name {
                    "ISNUMBER" => matches!(v, Val::Num(_)),
                    "ISTEXT" => matches!(v, Val::Str(_)),
                    "ISNONTEXT" => !matches!(v, Val::Str(_)),
                    "ISBLANK" => v == Val::Empty,
                    "ISLOGICAL" => matches!(v, Val::Bool(_)),
                    "ISERROR" => matches!(v, Val::Err(_)),
                    "ISERR" => matches!(v, Val::Err(c) if c != ErrCode::Na),
                    _ => v == Val::Err(ErrCode::Na),
                }))
            }
            _ => {
                if let Some(res) = self.call_lookup(name, args) {
                    res
                } else {
                    self.call_math_or_text(name, args)
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Comparison helpers
// ---------------------------------------------------------------------------

pub(super) fn rank(v: &Val) -> u8 {
    match v {
        Val::Num(_) | Val::Empty => 0,
        Val::Str(_) => 1,
        Val::Bool(_) => 2,
        Val::Err(_) => 3,
    }
}

/// Ordering as a spreadsheet compares: numbers before text before booleans; text without regard
/// to case; an empty cell is 0, "" or FALSE depending on the other side.
pub(super) fn compare(a: &Val, b: &Val) -> X<Ordering> {
    if let Val::Err(c) = a {
        return err(*c);
    }
    if let Val::Err(c) = b {
        return err(*c);
    }
    let (a, b) = match (a, b) {
        (Val::Empty, Val::Str(_)) => (&Val::Str(String::new()), b),
        (Val::Str(_), Val::Empty) => (a, &Val::Str(String::new())),
        (Val::Empty, Val::Bool(_)) => (&Val::Bool(false), b),
        (Val::Bool(_), Val::Empty) => (a, &Val::Bool(false)),
        _ => (a, b),
    };
    Ok(match (a, b) {
        (Val::Str(x), Val::Str(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (Val::Bool(x), Val::Bool(y)) => x.cmp(y),
        _ if rank(a) != rank(b) => rank(a).cmp(&rank(b)),
        _ => {
            let x = match a {
                Val::Num(n) => *n,
                _ => 0.0,
            };
            let y = match b {
                Val::Num(n) => *n,
                _ => 0.0,
            };
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
    })
}

pub(super) fn same_kind(a: &Val, b: &Val) -> bool {
    rank(a) == rank(b) && !matches!(b, Val::Empty)
}
