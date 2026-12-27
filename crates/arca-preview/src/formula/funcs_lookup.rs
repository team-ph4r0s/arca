// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Lookup, conditional aggregate, wildcard matching and criterion functions.

use std::cmp::Ordering;

use super::eval::{Eval, Opd, Rng, compare, need, num_opd, rank, same_kind};
use super::parse::{Bin, Expr, to_i64, to_u32};
use super::{ErrCode, MAX_KEY_CHARS, UNSUPPORTED, Val, X, err};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IfsKind {
    Sum,
    Count,
    Average,
}

impl Eval<'_> {
    /// Returns `Some(result)` if `name` is a lookup or conditional-aggregate function.
    pub(super) fn call_lookup(&mut self, name: &str, args: &[Expr]) -> Option<X<Opd>> {
        let res = match name {
            "SUMIF" | "COUNTIF" | "AVERAGEIF" => self.eval_if_agg(name, args),
            "SUMIFS" => self.eval_ifs_agg(IfsKind::Sum, args),
            "COUNTIFS" => self.eval_ifs_agg(IfsKind::Count, args),
            "AVERAGEIFS" => self.eval_ifs_agg(IfsKind::Average, args),
            "ROWS" | "COLUMNS" => self.eval_dims(name, args),
            "INDEX" => self.eval_index(args),
            "MATCH" => self.eval_match(args),
            "VLOOKUP" | "HLOOKUP" => self.eval_vh_lookup(name == "VLOOKUP", args),
            "XLOOKUP" => self.eval_xlookup(args),
            _ => return None,
        };
        Some(res)
    }

    fn eval_if_agg(&mut self, name: &str, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        if name == "COUNTIF" {
            need(argc, 2, 2)?;
        } else {
            need(argc, 2, 3)?;
        }
        let r = self.arg_range(args, 0)?;
        let crit = self.arg_val(args, 1)?;
        let crit = Criterion::new(&crit)?;
        let sum_r = if name == "COUNTIF" || argc < 3 { r } else { self.arg_range(args, 2)? };
        let mut total = 0.0;
        let mut n = 0u32;
        // The offsets (row, column) from the top left of the range of every cell that meets the
        // criterion. A blank cell meets "<>x", and the cell beside it in the sum range may hold a
        // number, so for such criteria blanks are visited as well.
        let mut hits: Vec<(u32, u32)> = Vec::new();
        if crit.matches_empty() {
            let rows = self.used(r, true).max(self.used(sum_r, true)).min(r.rows());
            let cols = self.used(r, false).max(self.used(sum_r, false)).min(r.cols());
            for dr in 0..rows {
                for dc in 0..cols {
                    self.step(1)?;
                    let v = self.cell_at(r, dr, dc)?;
                    if crit.matches(&v) {
                        hits.push((dr, dc));
                    }
                }
            }
            if name == "COUNTIF" {
                // The blanks outside the used part of the sheet count too.
                let area = u64::from(r.rows()) * u64::from(r.cols());
                let visited = u64::from(rows) * u64::from(cols);
                n = n.saturating_add(
                    u32::try_from(area.saturating_sub(visited)).unwrap_or(u32::MAX),
                );
            }
        } else {
            for ((row, col), v) in self.cells_of(r)? {
                if crit.matches(&v) {
                    hits.push((row - r.r1, col - r.c1));
                }
            }
        }
        for (dr, dc) in hits {
            n = n.saturating_add(1);
            if name != "COUNTIF" {
                match self.cell_at(sum_r, dr, dc)? {
                    Val::Num(x) => total += x,
                    Val::Err(c) => return err(c),
                    _ => n -= 1,
                }
            }
        }
        match name {
            "COUNTIF" => num_opd(f64::from(n)),
            "SUMIF" => num_opd(total),
            _ if n == 0 => err(ErrCode::Div0),
            _ => num_opd(total / f64::from(n)),
        }
    }

    fn eval_ifs_agg(&mut self, kind: IfsKind, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        let (sum_r, pair_start) = match kind {
            IfsKind::Count => {
                need(argc, 2, 254)?;
                if !argc.is_multiple_of(2) {
                    return Err(UNSUPPORTED);
                }
                (None, 0)
            }
            IfsKind::Sum | IfsKind::Average => {
                need(argc, 3, 255)?;
                if argc % 2 != 1 {
                    return Err(UNSUPPORTED);
                }
                (Some(self.arg_range(args, 0)?), 1)
            }
        };
        let mut pairs: Vec<(Rng, Criterion)> = Vec::new();
        let mut i = pair_start;
        while i + 1 < argc {
            let r = self.arg_range(args, i)?;
            let c = Criterion::new(&self.arg_val(args, i + 1)?)?;
            pairs.push((r, c));
            i += 2;
        }
        let first_r = pairs.first().ok_or(UNSUPPORTED)?.0;
        let (want_r, want_c) =
            sum_r.map_or((first_r.rows(), first_r.cols()), |r| (r.rows(), r.cols()));
        if pairs.iter().any(|(r, _)| r.rows() != want_r || r.cols() != want_c) {
            return err(ErrCode::Value);
        }

        let mut total = 0.0;
        let mut n = 0u64;
        let mut record = |this: &mut Self, dr: u32, dc: u32| -> X<()> {
            if let Some(sr) = sum_r {
                match this.cell_at(sr, dr, dc)? {
                    Val::Num(x) => {
                        total += x;
                        n = n.saturating_add(1);
                    }
                    Val::Err(c) => return err(c),
                    _ => {}
                }
            } else {
                n = n.saturating_add(1);
            }
            Ok(())
        };

        if pairs.iter().all(|(_, c)| c.matches_empty()) {
            let mut max_r = sum_r.map_or(0, |r| self.used(r, true));
            let mut max_c = sum_r.map_or(0, |r| self.used(r, false));
            for (r, _) in &pairs {
                max_r = max_r.max(self.used(*r, true));
                max_c = max_c.max(self.used(*r, false));
            }
            let rows = max_r.min(want_r);
            let cols = max_c.min(want_c);
            for dr in 0..rows {
                'cols: for dc in 0..cols {
                    self.step(1)?;
                    for (r, c) in &pairs {
                        self.step(1)?;
                        let v = self.cell_at(*r, dr, dc)?;
                        if !c.matches(&v) {
                            continue 'cols;
                        }
                    }
                    record(self, dr, dc)?;
                }
            }
            if kind == IfsKind::Count {
                let area = u64::from(want_r).saturating_mul(u64::from(want_c));
                let visited = u64::from(rows).saturating_mul(u64::from(cols));
                n = n.saturating_add(area.saturating_sub(visited));
            }
        } else {
            let pivot_idx = pairs
                .iter()
                .enumerate()
                .filter(|(_, (_, c))| !c.matches_empty())
                .min_by_key(|(_, (r, _))| {
                    self.book.sheet(r.sheet).map_or(usize::MAX, |s| s.cells.len())
                })
                .map(|(idx, _)| idx)
                .ok_or(UNSUPPORTED)?;
            let (pivot_r, pivot_c) = pairs.get(pivot_idx).ok_or(UNSUPPORTED)?;
            let pivot_r = *pivot_r;
            let pivot_cells = self.cells_of(pivot_r)?;
            for ((row, col), v) in pivot_cells {
                if !pivot_c.matches(&v) {
                    continue;
                }
                let (dr, dc) = (row - pivot_r.r1, col - pivot_r.c1);
                let mut ok = true;
                for (idx, (r, c)) in pairs.iter().enumerate() {
                    if idx == pivot_idx {
                        continue;
                    }
                    self.step(1)?;
                    let cv = self.cell_at(*r, dr, dc)?;
                    if !c.matches(&cv) {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    record(self, dr, dc)?;
                }
            }
        }

        match kind {
            IfsKind::Count => num_opd(n as f64),
            IfsKind::Sum => num_opd(total),
            IfsKind::Average if n == 0 => err(ErrCode::Div0),
            IfsKind::Average => num_opd(total / n as f64),
        }
    }

    fn eval_dims(&mut self, name: &str, args: &[Expr]) -> X<Opd> {
        need(args.len(), 1, 1)?;
        match args.first().map(|e| self.operand(e)).transpose()? {
            Some(Opd::R(r)) => num_opd(f64::from(if name == "ROWS" { r.rows() } else { r.cols() })),
            Some(Opd::V(_)) => num_opd(1.0),
            None => Err(UNSUPPORTED),
        }
    }

    fn eval_index(&mut self, args: &[Expr]) -> X<Opd> {
        let argc = args.len();
        need(argc, 2, 3)?;
        let r = self.arg_range(args, 0)?;
        let i = self.arg_num(args, 1)?.trunc();
        let j = self.arg_opt_num(args, 2, 0.0)?.trunc();
        let (row, col) = match (r.rows(), r.cols(), argc) {
            (_, 1, 2) => (i, 1.0),
            (1, _, 2) => (1.0, i),
            (_, _, 3) => (i, j),
            _ => return Err(UNSUPPORTED),
        };
        if row < 1.0 || col < 1.0 || row > f64::from(r.rows()) || col > f64::from(r.cols()) {
            return err(ErrCode::Ref);
        }
        Ok(Opd::V(self.cell_at(
            r,
            to_u32(row).ok_or(UNSUPPORTED)? - 1,
            to_u32(col).ok_or(UNSUPPORTED)? - 1,
        )?))
    }

    fn eval_match(&mut self, args: &[Expr]) -> X<Opd> {
        need(args.len(), 2, 3)?;
        let key = lookup_key(self.arg_val(args, 0)?)?;
        let r = self.arg_range(args, 1)?;
        let kind = self.arg_opt_num(args, 2, 1.0)?.trunc();
        if r.rows() != 1 && r.cols() != 1 {
            return err(ErrCode::Na);
        }
        let n = self.used(r, r.cols() == 1);
        let mut hit: Option<u32> = None;
        for k in 0..n {
            self.step(1)?;
            let (dr, dc) = if r.cols() == 1 { (k, 0) } else { (0, k) };
            let v = self.cell_at(r, dr, dc)?;
            if kind == 0.0 {
                if exact_equal(&key, &v) {
                    hit = Some(k);
                    break;
                }
            } else if same_kind(&key, &v) {
                let ord = compare(&v, &key)?;
                let ok = if kind > 0.0 { ord != Ordering::Greater } else { ord != Ordering::Less };
                if ok {
                    hit = Some(k);
                } else {
                    break;
                }
            }
        }
        match hit {
            Some(k) => num_opd(f64::from(k + 1)),
            None => err(ErrCode::Na),
        }
    }

    fn eval_vh_lookup(&mut self, vertical: bool, args: &[Expr]) -> X<Opd> {
        need(args.len(), 3, 4)?;
        let key = lookup_key(self.arg_val(args, 0)?)?;
        let r = self.arg_range(args, 1)?;
        let idx = self.arg_num(args, 2)?.trunc();
        let approx = match args.get(3) {
            None | Some(Expr::Missing) => true,
            Some(_) => {
                let v = self.arg_val(args, 3)?;
                self.truth(&v)?
            }
        };
        let width = if vertical { r.cols() } else { r.rows() };
        let len = self.used(r, vertical);
        if idx < 1.0 {
            return err(ErrCode::Value);
        }
        if idx > f64::from(width) {
            return err(ErrCode::Ref);
        }
        let at = |k: u32, off: u32| if vertical { (k, off) } else { (off, k) };
        let mut hit: Option<u32> = None;
        for k in 0..len {
            self.step(1)?;
            let (dr, dc) = at(k, 0);
            let v = self.cell_at(r, dr, dc)?;
            if approx {
                if same_kind(&key, &v) {
                    if compare(&v, &key)? != Ordering::Greater {
                        hit = Some(k);
                    } else {
                        break;
                    }
                }
            } else if exact_equal(&key, &v) {
                hit = Some(k);
                break;
            }
        }
        let Some(k) = hit else {
            return err(ErrCode::Na);
        };
        let (dr, dc) = at(k, to_u32(idx).ok_or(UNSUPPORTED)? - 1);
        Ok(Opd::V(self.cell_at(r, dr, dc)?))
    }

    fn eval_xlookup(&mut self, args: &[Expr]) -> X<Opd> {
        need(args.len(), 3, 6)?;
        let key = lookup_key(self.arg_val(args, 0)?)?;
        let lookup_r = self.arg_range(args, 1)?;
        let ret_r = self.arg_range(args, 2)?;
        if lookup_r.rows() != 1 && lookup_r.cols() != 1 {
            return err(ErrCode::Value);
        }
        let vertical = if lookup_r.cols() == 1 && lookup_r.rows() > 1 {
            true
        } else if lookup_r.rows() == 1 && lookup_r.cols() > 1 {
            false
        } else {
            !(ret_r.rows() == 1 && ret_r.cols() > 1)
        };
        let (l_len, r_len, r_cross) = if vertical {
            (lookup_r.rows(), ret_r.rows(), ret_r.cols())
        } else {
            (lookup_r.cols(), ret_r.cols(), ret_r.rows())
        };
        if l_len != r_len {
            return err(ErrCode::Value);
        }
        if r_cross != 1 {
            return Err(UNSUPPORTED);
        }
        let raw_match = self.arg_opt_num(args, 4, 0.0)?.trunc();
        if !raw_match.is_finite() {
            return err(ErrCode::Value);
        }
        let match_mode = to_i64(raw_match);
        if !matches!(match_mode, -1..=2) {
            return err(ErrCode::Value);
        }
        let raw_search = self.arg_opt_num(args, 5, 1.0)?.trunc();
        if !raw_search.is_finite() {
            return err(ErrCode::Value);
        }
        let search_mode = to_i64(raw_search);
        match search_mode {
            1 | -1 => {}
            2 | -2 => return Err(UNSUPPORTED),
            _ => return err(ErrCode::Value),
        }

        let len = self.used(lookup_r, vertical);
        let at = |k: u32| if vertical { (k, 0) } else { (0, k) };
        let mut exact_hit: Option<u32> = None;
        let mut best: Option<(u32, Val)> = None;
        for step_i in 0..len {
            self.step(1)?;
            let k = if search_mode == -1 { len - 1 - step_i } else { step_i };
            let (dr, dc) = at(k);
            let v = self.cell_at(lookup_r, dr, dc)?;
            if matches!(v, Val::Err(_)) {
                continue;
            }
            let matched =
                if match_mode == 2 { exact_equal(&key, &v) } else { xlookup_exact(&key, &v) };
            if matched {
                exact_hit = Some(k);
                break;
            }
            if matches!(match_mode, -1 | 1) && same_kind(&key, &v) {
                let ord = compare(&v, &key)?;
                let is_cand =
                    if match_mode == -1 { ord == Ordering::Less } else { ord == Ordering::Greater };
                if is_cand {
                    let better = match &best {
                        None => true,
                        Some((_, prev)) => {
                            let po = compare(&v, prev)?;
                            if match_mode == -1 {
                                po == Ordering::Greater
                            } else {
                                po == Ordering::Less
                            }
                        }
                    };
                    if better {
                        best = Some((k, v));
                    }
                }
            }
        }
        match exact_hit.or_else(|| best.map(|(k, _)| k)) {
            Some(k) => {
                let (dr, dc) = at(k);
                Ok(Opd::V(self.cell_at(ret_r, dr, dc)?))
            }
            None => match args.get(3) {
                None | Some(Expr::Missing) => err(ErrCode::Na),
                Some(e) => self.branch(Some(e)),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Key matching, wildcards and criteria
// ---------------------------------------------------------------------------

/// A lookup key; text longer than Excel allows is `#VALUE!`.
fn lookup_key(v: Val) -> X<Val> {
    match &v {
        Val::Str(s) if s.chars().nth(MAX_KEY_CHARS).is_some() => err(ErrCode::Value),
        _ => Ok(v),
    }
}

/// Exact-match lookup: same kind, equal; text may use `*` and `?`.
fn exact_equal(key: &Val, cell: &Val) -> bool {
    match (key, cell) {
        (Val::Str(k), Val::Str(c)) => wildcard_match(&k.to_lowercase(), &c.to_lowercase()),
        (Val::Num(k), Val::Num(c)) => k == c,
        (Val::Bool(k), Val::Bool(c)) => k == c,
        (Val::Empty, Val::Num(c)) => *c == 0.0,
        _ => false,
    }
}

/// Exact match without wildcards (used by `XLOOKUP` with `match_mode` 0, -1, 1).
fn xlookup_exact(key: &Val, cell: &Val) -> bool {
    match (key, cell) {
        (Val::Str(k), Val::Str(c)) => k.to_lowercase() == c.to_lowercase(),
        (Val::Num(k), Val::Num(c)) => k == c,
        (Val::Bool(k), Val::Bool(c)) => k == c,
        (Val::Empty, Val::Num(c)) => *c == 0.0,
        (Val::Empty, Val::Str(c)) => c.is_empty(),
        (Val::Empty, Val::Empty) => true,
        _ => false,
    }
}

/// `*` any run, `?` any one character, `~` quotes the next one.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    // Iterative matching with backtracking to the last `*`; cost is bounded by |p|·|t|.
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some('?') => {
                pi += 1;
                ti += 1;
            }
            Some('~') if p.get(pi + 1).is_some() => {
                if p.get(pi + 1) == t.get(ti) {
                    pi += 2;
                    ti += 1;
                } else if let Some((sp, st)) = star {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                } else {
                    return false;
                }
            }
            Some(c) if Some(c) == t.get(ti) => {
                pi += 1;
                ti += 1;
            }
            _ => {
                if let Some((sp, st)) = star {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                } else {
                    return false;
                }
            }
        }
    }
    while p.get(pi) == Some(&'*') {
        pi += 1;
    }
    pi == p.len()
}

/// The criterion of `SUMIF`, `SUMIFS` and friends: `5`, `">5"`, `"<>x"`, `"a*"`.
struct Criterion {
    op: Bin,
    rhs: Val,
}

impl Criterion {
    fn new(v: &Val) -> X<Self> {
        match v {
            Val::Err(c) => err(*c),
            Val::Str(s) if s.chars().nth(MAX_KEY_CHARS + 2).is_some() => err(ErrCode::Value),
            Val::Str(s) => {
                let (op, rest) = ["<>", "<=", ">=", "<", ">", "="]
                    .iter()
                    .find_map(|p| s.strip_prefix(p).map(|r| (*p, r)))
                    .unwrap_or(("=", s.as_str()));
                let op = match op {
                    "<>" => Bin::Ne,
                    "<=" => Bin::Le,
                    ">=" => Bin::Ge,
                    "<" => Bin::Lt,
                    ">" => Bin::Gt,
                    _ => Bin::Eq,
                };
                let trimmed = rest.trim();
                let rhs = match trimmed.parse::<f64>() {
                    Ok(n) if n.is_finite() && !trimmed.is_empty() => Val::Num(n),
                    _ if trimmed.eq_ignore_ascii_case("TRUE") => Val::Bool(true),
                    _ if trimmed.eq_ignore_ascii_case("FALSE") => Val::Bool(false),
                    _ => Val::Str(rest.to_owned()),
                };
                Ok(Self { op, rhs })
            }
            other => Ok(Self { op: Bin::Eq, rhs: other.clone() }),
        }
    }

    /// Whether a blank cell meets the criterion: `"<>x"` and `""` do, `0` and `">1"` do not.
    fn matches_empty(&self) -> bool {
        match (&self.rhs, self.op) {
            (Val::Str(p), Bin::Eq) => p.is_empty(),
            (Val::Str(p), Bin::Ne) => !p.is_empty(),
            (_, Bin::Ne) => true,
            _ => false,
        }
    }

    fn matches(&self, cell: &Val) -> bool {
        if matches!(cell, Val::Err(_)) {
            return false;
        }
        if *cell == Val::Empty {
            return self.matches_empty();
        }
        if let (Val::Str(p), Val::Str(s)) = (&self.rhs, cell)
            && matches!(self.op, Bin::Eq | Bin::Ne)
        {
            let m = wildcard_match(&p.to_lowercase(), &s.to_lowercase());
            return m == (self.op == Bin::Eq);
        }
        if rank(&self.rhs) != rank(cell) || matches!(cell, Val::Empty) {
            // Different kinds are never equal and never ordered, but "not equal" holds.
            return self.op == Bin::Ne;
        }
        match compare(cell, &self.rhs) {
            Ok(ord) => match self.op {
                Bin::Eq => ord == Ordering::Equal,
                Bin::Ne => ord != Ordering::Equal,
                Bin::Lt => ord == Ordering::Less,
                Bin::Le => ord != Ordering::Greater,
                Bin::Gt => ord == Ordering::Greater,
                _ => ord != Ordering::Less,
            },
            Err(_) => false,
        }
    }
}
