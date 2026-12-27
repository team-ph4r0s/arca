// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Aggregate, arithmetic, date and text formula functions plus numeric helpers.

use crate::numfmt;

use super::eval::{Eval, Opd, bool_opd, need, num_opd, text_opd};
use super::parse::{Expr, to_i32, to_i64, to_usize};
use super::{ErrCode, MAX_TEXT_CHARS, UNSUPPORTED, Val, X, err};

impl Eval<'_> {
    pub(super) fn call_math_or_text(&mut self, name: &str, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        match name {
            // ---- aggregates ----
            "SUM" => {
                need(argc, 1, 255)?;
                num_opd(self.numbers(args)?.iter().sum())
            }
            "PRODUCT" => {
                need(argc, 1, 255)?;
                let ns = self.numbers(args)?;
                num_opd(if ns.is_empty() { 0.0 } else { ns.iter().product() })
            }
            "SUMSQ" => {
                need(argc, 1, 255)?;
                num_opd(self.numbers(args)?.iter().map(|x| x * x).sum())
            }
            "AVERAGE" => {
                need(argc, 1, 255)?;
                let ns = self.numbers(args)?;
                if ns.is_empty() {
                    return err(ErrCode::Div0);
                }
                num_opd(ns.iter().sum::<f64>() / ns.len() as f64)
            }
            "MIN" | "MAX" => {
                need(argc, 1, 255)?;
                let ns = self.numbers(args)?;
                let pick = if name == "MIN" {
                    ns.iter()
                        .copied()
                        .fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))))
                } else {
                    ns.iter()
                        .copied()
                        .fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))))
                };
                num_opd(pick.unwrap_or(0.0))
            }
            "MEDIAN" => {
                need(argc, 1, 255)?;
                let mut ns = self.numbers(args)?;
                if ns.is_empty() {
                    return err(ErrCode::Num);
                }
                ns.sort_by(f64::total_cmp);
                let mid = ns.len() / 2;
                let hi = *ns.get(mid).ok_or(UNSUPPORTED)?;
                if ns.len() % 2 == 1 {
                    num_opd(hi)
                } else {
                    let lo = *ns.get(mid - 1).ok_or(UNSUPPORTED)?;
                    num_opd((lo + hi) / 2.0)
                }
            }
            "LARGE" | "SMALL" => {
                need(argc, 2, 2)?;
                let r = self.arg_range(args, 0)?;
                let k = self.arg_num(args, 1)?.trunc();
                let mut ns: Vec<f64> = Vec::new();
                for (_, v) in self.cells_of(r)? {
                    match v {
                        Val::Num(n) => ns.push(n),
                        Val::Err(c) => return err(c),
                        _ => {}
                    }
                }
                if k < 1.0 || k > ns.len() as f64 {
                    return err(ErrCode::Num);
                }
                ns.sort_by(f64::total_cmp);
                if name == "LARGE" {
                    ns.reverse();
                }
                num_opd(*ns.get(to_usize(k) - 1).ok_or(UNSUPPORTED)?)
            }
            "COUNT" => {
                need(argc, 1, 255)?;
                let mut n = 0u32;
                for (from_range, v) in self.flat_lenient(args)? {
                    match (&v, from_range) {
                        (Val::Num(_), _) => n += 1,
                        (Val::Bool(_), false) => n += 1,
                        (Val::Str(s), false) if text_to_number(s).is_ok() => n += 1,
                        _ => {}
                    }
                }
                num_opd(f64::from(n))
            }
            "COUNTA" => {
                need(argc, 1, 255)?;
                let n = self.flat_lenient(args)?.iter().filter(|(_, v)| *v != Val::Empty).count();
                num_opd(n as f64)
            }
            "COUNTBLANK" => {
                need(argc, 1, 1)?;
                let r = self.arg_range(args, 0)?;
                let area = u64::from(r.rows()) * u64::from(r.cols());
                let filled = self
                    .cells_of(r)?
                    .iter()
                    .filter(|(_, v)| !matches!(v, Val::Str(s) if s.is_empty()))
                    .count();
                num_opd(area.saturating_sub(filled as u64) as f64)
            }
            "SUMPRODUCT" => {
                need(argc, 1, 30)?;
                let mut rngs = Vec::new();
                for i in 0..argc {
                    rngs.push(self.arg_range(args, i)?);
                }
                let first = *rngs.first().ok_or(UNSUPPORTED)?;
                if rngs.iter().any(|r| r.rows() != first.rows() || r.cols() != first.cols()) {
                    return err(ErrCode::Value);
                }
                let mut total = 0.0;
                // Only the cells that the first range holds can contribute: the rest multiply
                // by an empty cell.
                for ((row, col), v) in self.cells_of(first)? {
                    let mut prod = match v {
                        Val::Num(n) => n,
                        Val::Err(c) => return err(c),
                        _ => 0.0,
                    };
                    for r in rngs.iter().skip(1) {
                        self.step(1)?;
                        prod *= match self.cell(
                            r.sheet,
                            r.r1 + (row - first.r1),
                            r.c1 + (col - first.c1),
                        )? {
                            Val::Num(n) => n,
                            Val::Err(c) => return err(c),
                            _ => 0.0,
                        };
                    }
                    total += prod;
                }
                num_opd(total)
            }
            // ---- arithmetic ----
            "ABS" => {
                need(argc, 1, 1)?;
                num_opd(self.arg_num(args, 0)?.abs())
            }
            "SIGN" => {
                need(argc, 1, 1)?;
                let x = self.arg_num(args, 0)?;
                num_opd(if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                })
            }
            "SQRT" => {
                need(argc, 1, 1)?;
                let x = self.arg_num(args, 0)?;
                if x < 0.0 { err(ErrCode::Num) } else { num_opd(x.sqrt()) }
            }
            "EXP" => {
                need(argc, 1, 1)?;
                num_opd(self.arg_num(args, 0)?.exp())
            }
            "LN" | "LOG10" => {
                need(argc, 1, 1)?;
                let x = self.arg_num(args, 0)?;
                if x <= 0.0 {
                    err(ErrCode::Num)
                } else {
                    num_opd(if name == "LN" { x.ln() } else { x.log10() })
                }
            }
            "LOG" => {
                need(argc, 1, 2)?;
                let x = self.arg_num(args, 0)?;
                let b = self.arg_opt_num(args, 1, 10.0)?;
                if x <= 0.0 || b <= 0.0 || b == 1.0 {
                    err(ErrCode::Num)
                } else {
                    num_opd(x.ln() / b.ln())
                }
            }
            "NA" => {
                need(argc, 0, 0)?;
                err(ErrCode::Na)
            }
            "PI" => {
                need(argc, 0, 0)?;
                num_opd(std::f64::consts::PI)
            }
            "POWER" => {
                need(argc, 2, 2)?;
                let a = self.arg_num(args, 0)?;
                let b = self.arg_num(args, 1)?;
                num_opd(power(a, b)?)
            }
            "MOD" => {
                need(argc, 2, 2)?;
                let n = self.arg_num(args, 0)?;
                let d = self.arg_num(args, 1)?;
                if d == 0.0 { err(ErrCode::Div0) } else { num_opd(n - d * (n / d).floor()) }
            }
            "INT" => {
                need(argc, 1, 1)?;
                num_opd(norm15(self.arg_num(args, 0)?).floor())
            }
            "TRUNC" | "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
                if name == "TRUNC" {
                    need(argc, 1, 2)?;
                } else {
                    need(argc, 2, 2)?;
                }
                let x = self.arg_num(args, 0)?;
                let d = self.arg_opt_num(args, 1, 0.0)?.trunc();
                if !x.is_finite() || !d.is_finite() {
                    return err(ErrCode::Num);
                }
                if d.abs() > 15.0 {
                    return Err(UNSUPPORTED);
                }
                let mode = match name {
                    "ROUND" => Rounding::Nearest,
                    "ROUNDUP" => Rounding::Up,
                    _ => Rounding::Down,
                };
                num_opd(round_to(x, to_i32(d), mode))
            }
            // ---- dates ----
            "DATE" => {
                need(argc, 3, 3)?;
                let y = self.arg_num(args, 0)?.trunc();
                let m = self.arg_num(args, 1)?.trunc();
                let d = self.arg_num(args, 2)?.trunc();
                if !(0.0..10000.0).contains(&y) || m.abs() > 1e6 || d.abs() > 1e7 {
                    return err(ErrCode::Num);
                }
                let y = if y < 1900.0 { y + 1900.0 } else { y };
                let serial =
                    numfmt::serial_from_civil(to_i64(y), to_i64(m), to_i64(d), self.book.date1904)
                        .ok_or(UNSUPPORTED)?;
                num_opd(serial)
            }
            "YEAR" | "MONTH" | "DAY" | "WEEKDAY" => {
                need(argc, 1, if name == "WEEKDAY" { 2 } else { 1 })?;
                let serial = self.arg_num(args, 0)?;
                let Some(dt) = numfmt::serial_to_datetime(serial.floor(), self.book.date1904)
                else {
                    return err(ErrCode::Num);
                };
                match name {
                    "YEAR" => num_opd(dt.year as f64),
                    "MONTH" => num_opd(f64::from(dt.month)),
                    "DAY" => num_opd(f64::from(dt.day)),
                    _ => {
                        let kind = self.arg_opt_num(args, 1, 1.0)?.trunc();
                        let wd = dt.weekday;
                        match to_i64(kind) {
                            1 => num_opd(f64::from(wd + 1)),
                            2 => num_opd(f64::from((wd + 6) % 7 + 1)),
                            3 => num_opd(f64::from((wd + 6) % 7)),
                            _ => err(ErrCode::Num),
                        }
                    }
                }
            }
            // ---- text ----
            _ => self.call_text(name, args),
        }
    }

    fn call_text(&mut self, name: &str, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        match name {
            "LEN" => {
                need(argc, 1, 1)?;
                num_opd(self.arg_text(args, 0)?.chars().count() as f64)
            }
            "UPPER" => {
                need(argc, 1, 1)?;
                text_opd(self.arg_text(args, 0)?.to_uppercase())
            }
            "LOWER" => {
                need(argc, 1, 1)?;
                text_opd(self.arg_text(args, 0)?.to_lowercase())
            }
            "TRIM" => {
                need(argc, 1, 1)?;
                let s = self.arg_text(args, 0)?;
                text_opd(s.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "))
            }
            "PROPER" => {
                need(argc, 1, 1)?;
                let s = self.arg_text(args, 0)?;
                let mut out = String::new();
                let mut start = true;
                for c in s.chars() {
                    if c.is_alphabetic() {
                        if start {
                            out.extend(c.to_uppercase());
                        } else {
                            out.extend(c.to_lowercase());
                        }
                        start = false;
                    } else {
                        out.push(c);
                        start = true;
                    }
                }
                text_opd(out)
            }
            "LEFT" | "RIGHT" => {
                need(argc, 1, 2)?;
                let s = self.arg_text(args, 0)?;
                let n = self.arg_opt_num(args, 1, 1.0)?.trunc();
                if n < 0.0 {
                    return err(ErrCode::Value);
                }
                let n = to_usize(n.min(1e9));
                let total = s.chars().count();
                let out: String = if name == "LEFT" {
                    s.chars().take(n).collect()
                } else {
                    s.chars().skip(total.saturating_sub(n)).collect()
                };
                text_opd(out)
            }
            "MID" => {
                need(argc, 3, 3)?;
                let s = self.arg_text(args, 0)?;
                let start = self.arg_num(args, 1)?.trunc();
                let n = self.arg_num(args, 2)?.trunc();
                if start < 1.0 || n < 0.0 {
                    return err(ErrCode::Value);
                }
                text_opd(
                    s.chars()
                        .skip(to_usize(start.min(1e9)) - 1)
                        .take(to_usize(n.min(1e9)))
                        .collect(),
                )
            }
            "CONCAT" | "CONCATENATE" => {
                need(argc, 1, 255)?;
                let mut s = String::new();
                let mut len = 0usize;
                for (_, v) in self.flat(args)? {
                    let piece = self.text(&v)?;
                    len = len.saturating_add(piece.chars().count());
                    if len > MAX_TEXT_CHARS {
                        return err(ErrCode::Value);
                    }
                    s.push_str(&piece);
                }
                Ok(Opd::V(Val::Str(s)))
            }
            "TEXTJOIN" => self.eval_textjoin(args),
            "EXACT" => {
                need(argc, 2, 2)?;
                Ok(bool_opd(self.arg_text(args, 0)? == self.arg_text(args, 1)?))
            }
            "REPT" => {
                need(argc, 2, 2)?;
                let s = self.arg_text(args, 0)?;
                let n = self.arg_num(args, 1)?.trunc();
                if n < 0.0 || s.chars().count() as f64 * n > MAX_TEXT_CHARS as f64 {
                    return err(ErrCode::Value);
                }
                text_opd(s.repeat(to_usize(n)))
            }
            "SUBSTITUTE" => self.eval_substitute(args),
            "FIND" | "SEARCH" => {
                need(argc, 2, 3)?;
                let pat = self.arg_text(args, 0)?;
                let within = self.arg_text(args, 1)?;
                let start = self.arg_opt_num(args, 2, 1.0)?.trunc();
                if start < 1.0 || start > within.chars().count() as f64 + 1.0 {
                    return err(ErrCode::Value);
                }
                if name == "SEARCH" && pat.contains(['*', '?', '~']) {
                    return Err(UNSUPPORTED);
                }
                let (pat, hay) = if name == "SEARCH" {
                    (pat.to_lowercase(), within.to_lowercase())
                } else {
                    (pat, within)
                };
                let hay_chars: Vec<char> = hay.chars().collect();
                let pat_chars: Vec<char> = pat.chars().collect();
                let from = to_usize(start) - 1;
                for i in from..=hay_chars.len().saturating_sub(pat_chars.len()).max(from) {
                    if hay_chars.get(i..i + pat_chars.len()) == Some(pat_chars.as_slice()) {
                        return num_opd((i + 1) as f64);
                    }
                }
                err(ErrCode::Value)
            }
            "VALUE" => {
                need(argc, 1, 1)?;
                let v = self.arg_val(args, 0)?;
                match v {
                    Val::Str(ref s) => num_opd(text_to_number(s)?),
                    other => num_opd(self.num(&other)?),
                }
            }
            "TEXT" => {
                need(argc, 2, 2)?;
                let v = self.arg_val(args, 0)?;
                let fmt = self.arg_text(args, 1)?;
                if fmt.chars().count() > 128 {
                    return Err(UNSUPPORTED);
                }
                let f = numfmt::parse(&fmt);
                match v {
                    Val::Num(n) => text_opd(f.number(n, self.book.date1904).0),
                    Val::Bool(_) | Val::Empty => {
                        let n = self.num(&v)?;
                        text_opd(f.number(n, self.book.date1904).0)
                    }
                    Val::Str(s) => text_opd(f.text(&s)),
                    Val::Err(c) => err(c),
                }
            }
            // Anything else — including every function that would read the clock, a random
            // number, another file or the network — is not calculated.
            _ => Err(UNSUPPORTED),
        }
    }

    fn eval_textjoin(&mut self, args: &[Expr]) -> X<Opd> {
        need(args.len(), 3, 255)?;
        let delim = self.arg_text(args, 0)?;
        let delim_len = delim.chars().count();
        let skip_empty = {
            let v = self.arg_val(args, 1)?;
            self.truth(&v)?
        };
        let mut out = String::new();
        let mut out_len = 0usize;
        let mut first = true;
        let mut push_piece = |piece: &str| -> X<()> {
            if skip_empty && piece.is_empty() {
                return Ok(());
            }
            let add_delim = if first { 0 } else { delim_len };
            out_len = out_len.saturating_add(add_delim).saturating_add(piece.chars().count());
            if out_len > MAX_TEXT_CHARS {
                return err(ErrCode::Value);
            }
            if !first {
                out.push_str(&delim);
            }
            out.push_str(piece);
            first = false;
            Ok(())
        };
        for arg in args.get(2..).unwrap_or_default() {
            match self.operand(arg)? {
                Opd::V(v) => {
                    let piece = self.text(&v)?;
                    push_piece(&piece)?;
                }
                Opd::R(r) if skip_empty || delim.is_empty() => {
                    for (_, v) in self.cells_of(r)? {
                        let piece = self.text(&v)?;
                        push_piece(&piece)?;
                    }
                }
                Opd::R(r) => {
                    for row in r.r1..=r.r2 {
                        for col in r.c1..=r.c2 {
                            self.step(1)?;
                            let v = self.cell(r.sheet, row, col)?;
                            let piece = self.text(&v)?;
                            push_piece(&piece)?;
                        }
                    }
                }
            }
        }
        Ok(Opd::V(Val::Str(out)))
    }

    fn eval_substitute(&mut self, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        need(argc, 3, 4)?;
        let s = self.arg_text(args, 0)?;
        let old = self.arg_text(args, 1)?;
        let new = self.arg_text(args, 2)?;
        if old.is_empty() {
            return text_opd(s);
        }
        let out = if argc == 4 {
            let which = self.arg_num(args, 3)?.trunc();
            if which < 1.0 {
                return err(ErrCode::Value);
            }
            let mut out = String::new();
            let mut rest = s.as_str();
            let mut seen = 0.0;
            while let Some(at) = rest.find(&old) {
                seen += 1.0;
                let (head, tail) = rest.split_at(at);
                out.push_str(head);
                let tail = tail.get(old.len()..).unwrap_or_default();
                if seen == which {
                    out.push_str(&new);
                    out.push_str(tail);
                    rest = "";
                    break;
                }
                out.push_str(&old);
                rest = tail;
            }
            out.push_str(rest);
            out
        } else {
            s.replace(&old, &new)
        };
        text_opd(out)
    }
}

// ---------------------------------------------------------------------------
// Numeric helpers
// ---------------------------------------------------------------------------

pub(super) fn finite(x: f64) -> X<f64> {
    if x.is_finite() { Ok(x) } else { err(ErrCode::Num) }
}

pub(super) fn power(a: f64, b: f64) -> X<f64> {
    if a == 0.0 && b == 0.0 {
        return err(ErrCode::Num);
    }
    if a == 0.0 && b < 0.0 {
        return err(ErrCode::Div0);
    }
    if a < 0.0 && b.fract() != 0.0 {
        return err(ErrCode::Num);
    }
    finite(a.powf(b))
}

/// A number the way a spreadsheet keeps it: 15 significant digits.
fn norm15(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.14e}").parse().unwrap_or(x)
}

#[derive(Debug, Clone, Copy)]
enum Rounding {
    Nearest,
    Up,
    Down,
}

fn round_to(x: f64, digits: i32, mode: Rounding) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let scale = 10f64.powi(digits.abs());
    let y = if digits >= 0 {
        let scaled = x * scale;
        if !scaled.is_finite() {
            return x;
        }
        norm15(scaled)
    } else {
        norm15(x / scale)
    };
    let r = match mode {
        Rounding::Nearest => y.round(),
        Rounding::Up => y.signum() * y.abs().ceil(),
        Rounding::Down => y.trunc(),
    };
    let out = if digits >= 0 { r / scale } else { r * scale };
    if out == 0.0 { 0.0 } else { out }
}

/// A number from text, as a spreadsheet reads one in an arithmetic expression. Text that a
/// spreadsheet might still read as a date, a currency or the like is not decided here.
pub(super) fn text_to_number(s: &str) -> X<f64> {
    let t = s.trim();
    let (body, pct) = match t.strip_suffix('%') {
        Some(b) => (b.trim_end(), true),
        None => (t, false),
    };
    let plain = !body.is_empty()
        && body.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
        && body.chars().any(|c| c.is_ascii_digit());
    if plain && let Ok(n) = body.parse::<f64>() {
        let n = if pct { n / 100.0 } else { n };
        return if n.is_finite() { Ok(n) } else { err(ErrCode::Value) };
    }
    if t.chars().any(|c| c.is_ascii_digit()) {
        // "2020-01-01", "1,234", "$5", "12:30": a spreadsheet may well read these.
        Err(UNSUPPORTED)
    } else {
        err(ErrCode::Value)
    }
}
