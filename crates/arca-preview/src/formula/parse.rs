// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Lexer, reference shifter and recursive-descent parser for spreadsheet formulas.

use super::{ErrCode, MAX_COL, MAX_FORMULA_CHARS, MAX_NESTING, MAX_ROW, MAX_TOKENS};

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CellTok {
    pub(super) col: u32,
    pub(super) row: u32,
    col_abs: bool,
    row_abs: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tok {
    Num(f64),
    Str(String),
    Err(ErrCode),
    Name(String),
    Cell(CellTok),
    /// `Sheet1!` or `'My sheet'!`.
    Sheet(String),
    Op(char),
    Ne,
    Le,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Lexed {
    pub(super) tok: Tok,
    start: usize,
    end: usize,
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.'
}

fn column_number(letters: &str) -> Option<u32> {
    let mut n: u32 = 0;
    for b in letters.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        n = n.checked_mul(26)?.checked_add(u32::from(b.to_ascii_uppercase() - b'A') + 1)?;
    }
    (1..=MAX_COL).contains(&n).then_some(n - 1)
}

/// A cell reference at char index `i`: `$?LETTERS$?DIGITS`, not followed by anything that would
/// make it part of a longer name, a function call or a sheet prefix.
fn match_cell(cs: &[(usize, char)], i: usize) -> Option<(CellTok, usize)> {
    let mut j = i;
    let col_abs = cs.get(j).is_some_and(|c| c.1 == '$');
    if col_abs {
        j += 1;
    }
    let mut letters = String::new();
    while let Some(&(_, c)) = cs.get(j) {
        if c.is_ascii_alphabetic() && letters.len() < 3 {
            letters.push(c);
            j += 1;
        } else {
            break;
        }
    }
    if letters.is_empty() {
        return None;
    }
    let row_abs = cs.get(j).is_some_and(|c| c.1 == '$');
    if row_abs {
        j += 1;
    }
    let mut digits = String::new();
    while let Some(&(_, c)) = cs.get(j) {
        if c.is_ascii_digit() && digits.len() < 8 {
            digits.push(c);
            j += 1;
        } else {
            break;
        }
    }
    if digits.is_empty() {
        return None;
    }
    if let Some(&(_, c)) = cs.get(j)
        && (is_ident_char(c) || c == '(' || c == '!' || c == '$')
    {
        return None;
    }
    let col = column_number(&letters)?;
    let row: u32 = digits.parse().ok()?;
    if !(1..=MAX_ROW).contains(&row) {
        return None;
    }
    Some((CellTok { col, row, col_abs, row_abs }, j))
}

pub(super) fn lex(src: &str) -> Option<Vec<Lexed>> {
    // The byte test first: counting the characters of a megabyte formula is itself work, and a
    // file may ask for it once per cell.
    if src.len() > MAX_FORMULA_CHARS * 4 || src.chars().count() > MAX_FORMULA_CHARS {
        return None;
    }
    let cs: Vec<(usize, char)> = src.char_indices().collect();
    let at = |k: usize| cs.get(k).map_or(src.len(), |c| c.0);
    let mut out: Vec<Lexed> = Vec::new();
    let mut i = 0;
    while let Some(&(start, c)) = cs.get(i) {
        if out.len() > MAX_TOKENS {
            return None;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let (tok, next) = match c {
            '"' => {
                let mut s = String::new();
                let mut j = i + 1;
                loop {
                    let &(_, ch) = cs.get(j)?;
                    if ch == '"' {
                        if cs.get(j + 1).is_some_and(|n| n.1 == '"') {
                            s.push('"');
                            j += 2;
                            continue;
                        }
                        j += 1;
                        break;
                    }
                    s.push(ch);
                    j += 1;
                }
                (Tok::Str(s), j)
            }
            '\'' => {
                let mut s = String::new();
                let mut j = i + 1;
                loop {
                    let &(_, ch) = cs.get(j)?;
                    if ch == '\'' {
                        if cs.get(j + 1).is_some_and(|n| n.1 == '\'') {
                            s.push('\'');
                            j += 2;
                            continue;
                        }
                        j += 1;
                        break;
                    }
                    s.push(ch);
                    j += 1;
                }
                if cs.get(j).map(|c| c.1) != Some('!') {
                    return None;
                }
                (Tok::Sheet(s), j + 1)
            }
            '#' => {
                let rest = src.get(start..)?;
                let code = ErrCode::ALL.into_iter().find(|e| {
                    rest.get(..e.text().len()).is_some_and(|h| h.eq_ignore_ascii_case(e.text()))
                })?;
                (Tok::Err(code), i + code.text().chars().count())
            }
            '0'..='9' | '.' => {
                let mut j = i;
                let mut seen_digit = false;
                while cs.get(j).is_some_and(|c| c.1.is_ascii_digit()) {
                    j += 1;
                    seen_digit = true;
                }
                if cs.get(j).is_some_and(|c| c.1 == '.') {
                    j += 1;
                    while cs.get(j).is_some_and(|c| c.1.is_ascii_digit()) {
                        j += 1;
                        seen_digit = true;
                    }
                }
                if !seen_digit {
                    return None;
                }
                if cs.get(j).is_some_and(|c| c.1 == 'e' || c.1 == 'E') {
                    let mut k = j + 1;
                    if cs.get(k).is_some_and(|c| c.1 == '+' || c.1 == '-') {
                        k += 1;
                    }
                    if cs.get(k).is_some_and(|c| c.1.is_ascii_digit()) {
                        while cs.get(k).is_some_and(|c| c.1.is_ascii_digit()) {
                            k += 1;
                        }
                        j = k;
                    }
                }
                let n: f64 = src.get(at(i)..at(j))?.parse().ok()?;
                if !n.is_finite() {
                    return None;
                }
                (Tok::Num(n), j)
            }
            '$' | 'A'..='Z' | 'a'..='z' | '_' | '\\' => {
                if let Some((cell, j)) = match_cell(&cs, i) {
                    (Tok::Cell(cell), j)
                } else if c == '$' {
                    return None;
                } else {
                    let mut j = i;
                    while cs.get(j).is_some_and(|c| is_ident_char(c.1)) {
                        j += 1;
                    }
                    if j == i {
                        return None;
                    }
                    let name = src.get(at(i)..at(j))?.to_owned();
                    if cs.get(j).is_some_and(|c| c.1 == '!') {
                        (Tok::Sheet(name), j + 1)
                    } else {
                        (Tok::Name(name), j)
                    }
                }
            }
            c if c.is_alphabetic() => {
                // A name in another script (a sheet called "Лист1").
                let mut j = i;
                while cs.get(j).is_some_and(|c| is_ident_char(c.1)) {
                    j += 1;
                }
                let name = src.get(at(i)..at(j))?.to_owned();
                if cs.get(j).is_some_and(|c| c.1 == '!') {
                    (Tok::Sheet(name), j + 1)
                } else {
                    (Tok::Name(name), j)
                }
            }
            '<' => match cs.get(i + 1).map(|c| c.1) {
                Some('>') => (Tok::Ne, i + 2),
                Some('=') => (Tok::Le, i + 2),
                _ => (Tok::Op('<'), i + 1),
            },
            '>' => {
                if cs.get(i + 1).is_some_and(|c| c.1 == '=') {
                    (Tok::Ge, i + 2)
                } else {
                    (Tok::Op('>'), i + 1)
                }
            }
            '+' | '-' | '*' | '/' | '^' | '&' | '=' | '(' | ')' | ',' | ':' | '%' => {
                (Tok::Op(c), i + 1)
            }
            _ => return None,
        };
        out.push(Lexed { tok, start, end: at(next) });
        i = next;
    }
    Some(out)
}

/// The same formula as it reads in a cell `rows` down and `cols` to the right (shared
/// formulas). `None` when that moves a reference off the sheet or the formula is not understood.
pub(crate) fn shifted(src: &str, rows: i64, cols: i64) -> Option<String> {
    let toks = lex(src)?;
    let mut out = String::new();
    let mut last = 0;
    for (k, t) in toks.iter().enumerate() {
        match &t.tok {
            Tok::Cell(c) => {
                let row = if c.row_abs { i64::from(c.row) } else { i64::from(c.row) + rows };
                let col = if c.col_abs { i64::from(c.col) } else { i64::from(c.col) + cols };
                if !(1..=i64::from(MAX_ROW)).contains(&row)
                    || !(0..i64::from(MAX_COL)).contains(&col)
                {
                    return None;
                }
                out.push_str(src.get(last..t.start)?);
                if c.col_abs {
                    out.push('$');
                }
                out.push_str(&column_name(u32::try_from(col).ok()?));
                if c.row_abs {
                    out.push('$');
                }
                out.push_str(&row.to_string());
                last = t.end;
            }
            // `A:A` and `1:1` would need shifting too; do not guess.
            Tok::Name(n)
                if column_number(n).is_some()
                    && toks.get(k + 1).is_some_and(|x| x.tok == Tok::Op(':')) =>
            {
                return None;
            }
            Tok::Num(_) if toks.get(k + 1).is_some_and(|x| x.tok == Tok::Op(':')) => {
                return None;
            }
            _ => {}
        }
    }
    out.push_str(src.get(last..)?);
    Some(out)
}

pub(super) fn column_name(mut col: u32) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(char::from(b'A' + u8::try_from(col % 26).unwrap_or(0)));
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    letters.iter().rev().collect()
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Cat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Expr {
    /// An omitted argument: `IF(A1,,2)`.
    Missing,
    Num(f64),
    Str(String),
    Bool(bool),
    Err(ErrCode),
    Ref {
        sheet: Option<String>,
        r1: u32,
        c1: u32,
        r2: u32,
        c2: u32,
    },
    Neg(Box<Expr>),
    Pct(Box<Expr>),
    Bin(Bin, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

struct Parser {
    toks: Vec<Lexed>,
    pos: usize,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.pos + k).map(|t| &t.tok)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos)?.tok.clone();
        self.pos += 1;
        Some(t)
    }

    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= MAX_NESTING).then_some(())
    }

    fn expr(&mut self) -> Option<Expr> {
        self.enter()?;
        let mut left = self.concat()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op('=')) => Bin::Eq,
                Some(Tok::Ne) => Bin::Ne,
                Some(Tok::Op('<')) => Bin::Lt,
                Some(Tok::Le) => Bin::Le,
                Some(Tok::Op('>')) => Bin::Gt,
                Some(Tok::Ge) => Bin::Ge,
                _ => break,
            };
            self.pos += 1;
            let right = self.concat()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Some(left)
    }

    fn concat(&mut self) -> Option<Expr> {
        let mut left = self.add()?;
        while self.eat('&') {
            let right = self.add()?;
            left = Expr::Bin(Bin::Cat, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn add(&mut self) -> Option<Expr> {
        let mut left = self.mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op('+')) => Bin::Add,
                Some(Tok::Op('-')) => Bin::Sub,
                _ => break,
            };
            self.pos += 1;
            let right = self.mul()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn mul(&mut self) -> Option<Expr> {
        let mut left = self.pow()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op('*')) => Bin::Mul,
                Some(Tok::Op('/')) => Bin::Div,
                _ => break,
            };
            self.pos += 1;
            let right = self.pow()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn pow(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        while self.eat('^') {
            let right = self.unary()?;
            left = Expr::Bin(Bin::Pow, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    /// In a spreadsheet a minus sign binds tighter than `^`: `-2^2` is 4.
    fn unary(&mut self) -> Option<Expr> {
        if self.eat('-') {
            self.enter()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return Some(Expr::Neg(Box::new(inner)));
        }
        if self.eat('+') {
            self.enter()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return Some(inner);
        }
        let mut e = self.primary()?;
        while self.eat('%') {
            e = Expr::Pct(Box::new(e));
        }
        Some(e)
    }

    fn primary(&mut self) -> Option<Expr> {
        match self.next()? {
            Tok::Num(n) => {
                // `1:3` is a range of rows.
                if self.peek() == Some(&Tok::Op(':')) {
                    let Some(&Tok::Num(m)) = self.peek_at(1) else {
                        return None;
                    };
                    if n.fract() != 0.0 || m.fract() != 0.0 || n < 1.0 || m < 1.0 {
                        return None;
                    }
                    self.pos += 2;
                    return Some(Expr::Ref {
                        sheet: None,
                        r1: to_u32(n.min(m))?,
                        c1: 0,
                        r2: to_u32(n.max(m))?,
                        c2: MAX_COL - 1,
                    });
                }
                Some(Expr::Num(n))
            }
            Tok::Str(s) => Some(Expr::Str(s)),
            Tok::Err(e) => Some(Expr::Err(e)),
            Tok::Op('(') => {
                let e = self.expr()?;
                self.eat(')').then_some(e)
            }
            Tok::Sheet(name) => self.reference(Some(name)),
            Tok::Cell(c) => self.reference_from_cell(None, c),
            Tok::Name(n) => {
                if self.peek() == Some(&Tok::Op('(')) {
                    self.pos += 1;
                    return self.call(&n);
                }
                if n.eq_ignore_ascii_case("TRUE") {
                    return Some(Expr::Bool(true));
                }
                if n.eq_ignore_ascii_case("FALSE") {
                    return Some(Expr::Bool(false));
                }
                // `A:C`, a range of whole columns.
                if column_number(&n).is_some() && self.peek() == Some(&Tok::Op(':')) {
                    self.pos -= 1;
                    return self.reference(None);
                }
                // A defined name: this calculator does not read them.
                None
            }
            _ => None,
        }
    }

    /// A reference after an optional sheet prefix (the prefix is already consumed).
    fn reference(&mut self, sheet: Option<String>) -> Option<Expr> {
        match self.next()? {
            Tok::Cell(c) => self.reference_from_cell(sheet, c),
            Tok::Name(n) => {
                let c1 = column_number(&n)?;
                if !self.eat(':') {
                    return None;
                }
                let Tok::Name(m) = self.next()? else {
                    return None;
                };
                let c2 = column_number(&m)?;
                Some(Expr::Ref { sheet, r1: 1, c1: c1.min(c2), r2: MAX_ROW, c2: c1.max(c2) })
            }
            _ => None,
        }
    }

    /// The cell token `c` has just been read; a `:` and a second cell make it a range.
    fn reference_from_cell(&mut self, sheet: Option<String>, c: CellTok) -> Option<Expr> {
        if self.eat(':') {
            let Tok::Cell(d) = self.next()? else {
                return None;
            };
            Some(Expr::Ref {
                sheet,
                r1: c.row.min(d.row),
                c1: c.col.min(d.col),
                r2: c.row.max(d.row),
                c2: c.col.max(d.col),
            })
        } else {
            Some(Expr::Ref { sheet, r1: c.row, c1: c.col, r2: c.row, c2: c.col })
        }
    }

    fn call(&mut self, name: &str) -> Option<Expr> {
        self.enter()?;
        let mut args = Vec::new();
        if self.eat(')') {
            self.depth -= 1;
            return Some(Expr::Call(canonical(name), args));
        }
        loop {
            match self.peek() {
                Some(Tok::Op(',')) | Some(Tok::Op(')')) => args.push(Expr::Missing),
                _ => args.push(self.expr()?),
            }
            if self.eat(',') {
                continue;
            }
            if self.eat(')') {
                break;
            }
            return None;
        }
        self.depth -= 1;
        Some(Expr::Call(canonical(name), args))
    }
}

/// A whole non-negative number as `u32`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn to_u32(x: f64) -> Option<u32> {
    (x >= 0.0 && x <= f64::from(u32::MAX)).then_some(x as u32)
}

/// Float to index; negative and NaN become 0, huge values saturate (the semantics of `as`).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn to_usize(x: f64) -> usize {
    x as usize
}

#[allow(clippy::cast_possible_truncation)]
pub(super) fn to_i64(x: f64) -> i64 {
    x as i64
}

#[allow(clippy::cast_possible_truncation)]
pub(super) fn to_i32(x: f64) -> i32 {
    x as i32
}

/// Function name in upper case without the prefixes newer functions are stored with.
fn canonical(name: &str) -> String {
    let up = name.to_uppercase();
    for prefix in ["_XLFN._XLWS.", "_XLFN.", "_XLWS."] {
        if let Some(rest) = up.strip_prefix(prefix) {
            return rest.to_owned();
        }
    }
    up
}

pub(super) fn parse(src: &str) -> Option<Expr> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return None;
    }
    let mut p = Parser { toks, pos: 0, depth: 0 };
    let e = p.expr()?;
    (p.pos == p.toks.len()).then_some(e)
}
