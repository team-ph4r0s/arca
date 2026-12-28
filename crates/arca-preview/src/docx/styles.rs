//! WordprocessingML styles (`styles.xml`) and list numbering (`numbering.xml`).

use std::collections::BTreeMap;

use crate::model::{ParaFmt, ParaStyle, RunFmt, TabStop, style};
use crate::xml::{Flow, Handler, Tag, XmlError};

/// Colours and size of text as a style or a run gives them; the size is in half-points here and
/// becomes a percentage of the body text only when a run is emitted.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Look {
    pub(super) fg: u32,
    pub(super) bg: u32,
    pub(super) sz: u16,
}

impl Look {
    pub(super) fn or(self, base: Self) -> Self {
        Self {
            fg: if self.fg != 0 { self.fg } else { base.fg },
            bg: if self.bg != 0 { self.bg } else { base.bg },
            sz: if self.sz != 0 { self.sz } else { base.sz },
        }
    }
}

/// `RRGGBB` as `0xFFRRGGBB`; `auto` and anything else give `0` (the viewer's own colour).
pub(super) fn rgb(value: &str) -> u32 {
    let v = value.trim();
    if v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(v, 16).map_or(0, |c| 0xFF00_0000 | c)
    } else {
        0
    }
}

/// The colour of a `w:highlight` name; white and `none` are no highlight.
fn highlight(name: &str) -> u32 {
    let c = match name {
        "yellow" => 0xFFFF00,
        "green" => 0x00FF00,
        "cyan" => 0x00FFFF,
        "magenta" => 0xFF00FF,
        "blue" => 0x0000FF,
        "red" => 0xFF0000,
        "darkBlue" => 0x000080,
        "darkCyan" => 0x008080,
        "darkGreen" => 0x008000,
        "darkMagenta" => 0x800080,
        "darkRed" => 0x800000,
        "darkYellow" => 0x808000,
        "darkGray" => 0x808080,
        "lightGray" => 0xC0C0C0,
        "black" => 0x000000,
        _ => return 0,
    };
    0xFF00_0000 | c
}

/// A run property that carries a colour or a size (shared by styles and runs).
pub(super) fn run_look(tag: &Tag<'_>) -> Look {
    match tag.local() {
        "color" => Look { fg: tag.attr("val").map_or(0, |v| rgb(&v)), ..Look::default() },
        "highlight" => Look { bg: tag.attr("val").map_or(0, |v| highlight(&v)), ..Look::default() },
        "shd" => {
            let fill = tag.attr("fill").map_or(0, |v| rgb(&v));
            Look { bg: fill, ..Look::default() }
        }
        "sz" => Look {
            sz: tag.attr("val").and_then(|v| v.parse::<u16>().ok()).unwrap_or(0),
            ..Look::default()
        },
        _ => Look::default(),
    }
}

/// Twips to points, as the `u16` the model keeps.
pub(super) fn twips_pt(v: i64) -> u16 {
    u16::try_from((v / 20).clamp(0, 2000)).unwrap_or(0)
}

/// Collects `w:pBdr` children while a paragraph property block is read.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Borders {
    left: u32,
    sides: u8,
}

fn border_color(tag: &Tag<'_>) -> u32 {
    match tag.attr("val").as_deref() {
        None | Some("nil" | "none") => 0,
        Some(_) => match tag.attr("color").map_or(0, |c| rgb(&c)) {
            0 => 0xFF80_8080,
            c => c,
        },
    }
}

/// A paragraph property element: indents, line spacing, borders.
pub(super) fn para_prop(tag: &Tag<'_>, fmt: &mut ParaFmt, borders: &mut Borders, in_borders: bool) {
    let num = |name: &str| tag.attr(name).and_then(|v| v.parse::<i64>().ok());
    if in_borders {
        let c = border_color(tag);
        match tag.local() {
            "left" | "start" => {
                borders.left = c;
                borders.sides |= u8::from(c != 0);
            }
            "top" | "bottom" | "right" | "end" => borders.sides += u8::from(c != 0) << 1,
            _ => {}
        }
        return;
    }
    match tag.local() {
        "ind" => {
            if let Some(v) = num("left").or_else(|| num("start")) {
                fmt.indent_left = twips_pt(v);
            }
            if let Some(v) = num("firstLine") {
                fmt.indent_first = i64::from(twips_pt(v));
            } else if let Some(v) = num("hanging") {
                fmt.indent_first = -i64::from(twips_pt(v));
            }
        }
        "spacing" => {
            let rule = tag.attr("lineRule");
            if let Some(line) = num("line")
                && rule.as_deref().is_none_or(|r| r == "auto")
                && line > 0
            {
                fmt.line_spacing = u16::try_from((line * 100 / 240).clamp(50, 500)).unwrap_or(0);
            }
        }
        _ => {}
    }
}

/// The border of a paragraph from what `w:pBdr` held: a bar down the left edge, or a frame when
/// at least the left side and another one are drawn.
pub(super) fn finish_borders(b: Borders, fmt: &mut ParaFmt) {
    if b.left != 0 {
        fmt.border = b.left;
        fmt.boxed = b.sides >= 3;
    }
}

/// A `w:tab` of a paragraph's tab stops; `clear` and bar tabs give nothing.
pub(super) fn tab_stop(tag: &Tag<'_>) -> Option<TabStop> {
    let kind = match tag.attr("val").as_deref() {
        None | Some("left" | "start" | "num") => 0,
        Some("center") => 1,
        Some("right" | "end") => 2,
        Some("decimal") => 3,
        _ => return None,
    };
    let leader = match tag.attr("leader").as_deref() {
        Some("dot" | "middleDot") => 1,
        Some("hyphen") => 2,
        Some("underscore" | "heavy") => 3,
        _ => 0,
    };
    let pos = tag.attr("pos").and_then(|v| v.parse::<i64>().ok())?;
    Some(TabStop { pos: twips_pt(pos), kind, leader })
}

#[derive(Debug, Default, Clone)]
struct StyleDef {
    name: String,
    based_on: String,
    outline: Option<u8>,
    run: u16,
    num: Option<(u32, u32)>,
    look: Look,
    para: ParaFmt,
    tabs: Vec<TabStop>,
}

/// Paragraph styles by id.
#[derive(Debug, Default)]
pub(crate) struct Styles {
    defs: BTreeMap<String, StyleDef>,
    /// Size of the body text in half-points (`docDefaults`, then the `Normal` style).
    base_sz: u16,
}

/// Resolved properties of a style chain.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Resolved {
    pub(super) para: ParaStyle,
    pub(super) run: u16,
    pub(super) num: Option<(u32, u32)>,
    pub(super) look: Look,
    pub(super) fmt: ParaFmt,
}

pub(super) fn para_style_by_name(name: &str) -> Option<ParaStyle> {
    let n = name.trim().to_ascii_lowercase();
    if let Some(rest) = n.strip_prefix("heading") {
        let digits: String = rest.trim().chars().take_while(char::is_ascii_digit).collect();
        if let Ok(level) = digits.parse::<u8>()
            && (1..=9).contains(&level)
        {
            return Some(ParaStyle::heading(level));
        }
    }
    match n.as_str() {
        "title" => Some(ParaStyle::Title),
        "subtitle" => Some(ParaStyle::Subtitle),
        "quote" | "intense quote" | "block text" | "block quotation" => Some(ParaStyle::Quote),
        "source code" | "code" | "html code" | "html preformatted" | "preformatted text"
        | "plain text" | "macro text" => Some(ParaStyle::Code),
        _ => None,
    }
}

impl Styles {
    /// The tab stops a style chain gives (the nearest style that sets any).
    pub(super) fn tabs_of(&self, id: &str) -> Vec<TabStop> {
        let mut cur = id;
        for _ in 0..12 {
            let Some(def) = self.defs.get(cur) else { break };
            if !def.tabs.is_empty() {
                return def.tabs.clone();
            }
            if def.based_on.is_empty() {
                break;
            }
            cur = &def.based_on;
        }
        Vec::new()
    }

    pub(super) fn resolve(&self, id: &str) -> Resolved {
        let mut out = Resolved::default();
        let mut cur = id;
        let mut para_found = false;
        let mut seen = 0;
        while let Some(def) = self.defs.get(cur) {
            if !para_found {
                if let Some(p) = para_style_by_name(&def.name) {
                    out.para = p;
                    para_found = true;
                } else if let Some(level) = def.outline
                    && level < 9
                {
                    out.para = ParaStyle::heading(level.saturating_add(1));
                    para_found = true;
                }
            }
            out.run |= def.run;
            // The style itself wins over the one it is based on, property by property.
            out.look = out.look.or(def.look);
            out.fmt = out.fmt.or(def.para);
            if out.num.is_none() {
                out.num = def.num;
            }
            if def.based_on.is_empty() {
                break;
            }
            cur = &def.based_on;
            seen += 1;
            if seen > 12 {
                break;
            }
        }
        if !para_found {
            // Style ids are usually the name without spaces: "Heading1".
            if let Some(p) = para_style_by_name(&split_digits(id)) {
                out.para = p;
            }
        }
        // The viewer sets headings and titles in sizes of its own.
        if !matches!(out.para, ParaStyle::Body | ParaStyle::Quote | ParaStyle::Code) {
            out.look.sz = 0;
        }
        out
    }

    /// The size of the body text in half-points.
    fn body_size(&self) -> u16 {
        if self.base_sz >= 8 { self.base_sz } else { 22 }
    }

    /// The model's colours and relative size for `look`.
    pub(super) fn run_fmt(&self, look: Look) -> RunFmt {
        let scale = if look.sz == 0 {
            0
        } else {
            let pct = u32::from(look.sz) * 100 / u32::from(self.body_size());
            // Within a few percent of the body text it is the body text.
            if (96..=104).contains(&pct) {
                0
            } else {
                u16::try_from(pct.clamp(40, 400)).unwrap_or(0)
            }
        };
        RunFmt { fg: look.fg, bg: look.bg, scale }
    }
}

/// `Heading1` → `Heading 1`.
pub(super) fn split_digits(id: &str) -> String {
    let at = id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len());
    let (head, tail) = id.split_at(at);
    if tail.is_empty() { head.to_owned() } else { format!("{head} {tail}") }
}

pub(super) struct StylesHandler<'a> {
    styles: &'a mut Styles,
    cur: Option<(String, StyleDef)>,
    in_rpr: bool,
    in_ppr: bool,
    in_num: bool,
    num_id: u32,
    ilvl: u32,
    in_defaults: bool,
    in_borders: bool,
    borders: Borders,
}

impl<'a> StylesHandler<'a> {
    pub(super) fn new(styles: &'a mut Styles) -> Self {
        Self {
            styles,
            cur: None,
            in_rpr: false,
            in_ppr: false,
            in_num: false,
            num_id: 0,
            ilvl: 0,
            in_defaults: false,
            in_borders: false,
            borders: Borders::default(),
        }
    }
}

fn mono_font(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["courier", "consolas", "mono", "lucida console", "menlo", "fixed", "terminal"]
        .iter()
        .any(|m| n.contains(m))
}

/// Run property element → style bits (shared by styles and runs).
pub(super) fn run_prop(tag: &Tag<'_>) -> u16 {
    match tag.local() {
        "b" if tag.flag("val") => style::BOLD,
        "i" if tag.flag("val") => style::ITALIC,
        "u" if tag.attr("val").is_none_or(|v| v != "none") => style::UNDERLINE,
        "strike" | "dstrike" if tag.flag("val") => style::STRIKE,
        "vanish" | "specVanish" if tag.flag("val") => style::HIDDEN,
        "vertAlign" => match tag.attr("val").as_deref() {
            Some("superscript") => style::SUPER,
            Some("subscript") => style::SUB,
            _ => 0,
        },
        "rFonts" => {
            let font = tag
                .attr("ascii")
                .or_else(|| tag.attr("hAnsi"))
                .or_else(|| tag.attr("cs"))
                .unwrap_or_default();
            if mono_font(&font) { style::MONO } else { 0 }
        }
        _ => 0,
    }
}

impl Handler for StylesHandler<'_> {
    fn start(&mut self, tag: &Tag<'_>, empty: bool) -> Flow {
        match tag.local() {
            "style" => {
                let id = tag.attr("styleId").unwrap_or_default().into_owned();
                self.cur = Some((id, StyleDef::default()));
            }
            "name" => {
                if let Some((_, d)) = self.cur.as_mut() {
                    d.name = tag.attr("val").unwrap_or_default().into_owned();
                }
            }
            "basedOn" => {
                if let Some((_, d)) = self.cur.as_mut() {
                    d.based_on = tag.attr("val").unwrap_or_default().into_owned();
                }
            }
            "docDefaults" => self.in_defaults = true,
            "pPr" => {
                self.in_ppr = true;
                self.borders = Borders::default();
            }
            "rPr" => self.in_rpr = true,
            "pBdr" if self.in_ppr => self.in_borders = !empty,
            _ if self.in_ppr && self.in_borders => {
                if let Some((_, d)) = self.cur.as_mut() {
                    para_prop(tag, &mut d.para, &mut self.borders, true);
                }
            }
            "ind" | "spacing" if self.in_ppr => {
                if let Some((_, d)) = self.cur.as_mut() {
                    para_prop(tag, &mut d.para, &mut self.borders, false);
                }
            }
            "tab" if self.in_ppr => {
                if let Some((_, d)) = self.cur.as_mut()
                    && let Some(t) = tab_stop(tag)
                    && d.tabs.len() < 64
                {
                    d.tabs.push(t);
                }
            }
            "numPr" if self.in_ppr => {
                self.in_num = true;
                self.num_id = 0;
                self.ilvl = 0;
            }
            "numId" if self.in_num => {
                self.num_id = tag.attr("val").and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "ilvl" if self.in_num => {
                self.ilvl = tag.attr("val").and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "outlineLvl" if self.in_ppr => {
                if let Some((_, d)) = self.cur.as_mut() {
                    d.outline = tag.attr("val").and_then(|v| v.parse().ok());
                }
            }
            _ if self.in_rpr => {
                let bits = run_prop(tag);
                let look = run_look(tag);
                if let Some((_, d)) = self.cur.as_mut() {
                    d.run |= bits;
                    d.look = d.look.or(look);
                } else if self.in_defaults && look.sz != 0 {
                    self.styles.base_sz = look.sz;
                }
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        match local {
            "docDefaults" => self.in_defaults = false,
            "pBdr" => self.in_borders = false,
            "style" => {
                if let Some((id, def)) = self.cur.take()
                    && !id.is_empty()
                {
                    if id == "Normal" && def.look.sz != 0 {
                        self.styles.base_sz = def.look.sz;
                    }
                    self.styles.defs.insert(id, def);
                }
            }
            "pPr" => {
                self.in_ppr = false;
                if let Some((_, d)) = self.cur.as_mut() {
                    finish_borders(self.borders, &mut d.para);
                }
            }
            "rPr" => self.in_rpr = false,
            "numPr" => {
                if self.in_num
                    && self.num_id != 0
                    && let Some((_, d)) = self.cur.as_mut()
                {
                    d.num = Some((self.num_id, self.ilvl));
                }
                self.in_num = false;
            }
            _ => {}
        }
    }

    fn text(&mut self, _raw: &str, _cdata: bool) -> Result<(), XmlError> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// numbering.xml
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct LevelDef {
    fmt: String,
    text: String,
    start: u32,
}

/// List definitions.
#[derive(Debug, Default)]
pub(crate) struct Numbering {
    nums: BTreeMap<u32, u32>,
    abstracts: BTreeMap<u32, Vec<LevelDef>>,
}

pub(super) struct NumberingHandler<'a> {
    out: &'a mut Numbering,
    abstract_id: Option<u32>,
    num_id: Option<u32>,
    ilvl: Option<usize>,
    levels: Vec<LevelDef>,
}

impl<'a> NumberingHandler<'a> {
    pub(super) fn new(out: &'a mut Numbering) -> Self {
        Self { out, abstract_id: None, num_id: None, ilvl: None, levels: Vec::new() }
    }
}

impl Handler for NumberingHandler<'_> {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        match tag.local() {
            "abstractNum" => {
                self.abstract_id = tag.attr("abstractNumId").and_then(|v| v.parse().ok());
                self.levels.clear();
            }
            "lvl" if self.abstract_id.is_some() => {
                let i = tag.attr("ilvl").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                if i < 9 {
                    self.ilvl = Some(i);
                    while self.levels.len() <= i {
                        self.levels.push(LevelDef::default());
                    }
                    if let Some(l) = self.levels.get_mut(i) {
                        l.start = 1;
                    }
                }
            }
            "numFmt" => {
                if let (Some(i), Some(l)) =
                    (self.ilvl, self.ilvl.and_then(|i| self.levels.get_mut(i)))
                {
                    let _ = i;
                    l.fmt = tag.attr("val").unwrap_or_default().into_owned();
                }
            }
            "lvlText" => {
                if let Some(l) = self.ilvl.and_then(|i| self.levels.get_mut(i)) {
                    l.text = tag.attr("val").unwrap_or_default().into_owned();
                }
            }
            "start" => {
                if let Some(l) = self.ilvl.and_then(|i| self.levels.get_mut(i)) {
                    l.start = tag.attr("val").and_then(|v| v.parse().ok()).unwrap_or(1);
                }
            }
            "num" => self.num_id = tag.attr("numId").and_then(|v| v.parse().ok()),
            "abstractNumId" if self.num_id.is_some() => {
                if let (Some(n), Some(a)) =
                    (self.num_id, tag.attr("val").and_then(|v| v.parse::<u32>().ok()))
                {
                    self.out.nums.insert(n, a);
                }
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        match local {
            "abstractNum" => {
                if let Some(id) = self.abstract_id.take() {
                    self.out.abstracts.insert(id, std::mem::take(&mut self.levels));
                }
                self.ilvl = None;
            }
            "lvl" => self.ilvl = None,
            "num" => self.num_id = None,
            _ => {}
        }
    }

    fn text(&mut self, _raw: &str, _cdata: bool) -> Result<(), XmlError> {
        Ok(())
    }
}

pub(super) fn letters(mut n: u32, upper: bool) -> String {
    let mut s = Vec::new();
    while n > 0 {
        n -= 1;
        let base = if upper { b'A' } else { b'a' };
        s.push(char::from(base.saturating_add(u8::try_from(n % 26).unwrap_or(0))));
        n /= 26;
        if s.len() > 8 {
            break;
        }
    }
    s.iter().rev().collect()
}

pub(super) fn roman(n: u32, upper: bool) -> String {
    if n == 0 || n >= 4000 {
        return n.to_string();
    }
    const T: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    let mut rest = n;
    for (v, s) in T {
        while rest >= v {
            out.push_str(s);
            rest -= v;
        }
    }
    if upper { out } else { out.to_lowercase() }
}

pub(super) fn format_number(n: u32, fmt: &str) -> String {
    match fmt {
        "lowerLetter" => letters(n, false),
        "upperLetter" => letters(n, true),
        "lowerRoman" => roman(n, false),
        "upperRoman" => roman(n, true),
        "decimalZero" => format!("{n:02}"),
        _ => n.to_string(),
    }
}

impl Numbering {
    /// Marker text for the next item at (`num_id`, `ilvl`), advancing `counters`.
    pub(super) fn marker(
        &self,
        num_id: u32,
        ilvl: u32,
        counters: &mut BTreeMap<u32, [u32; 9]>,
    ) -> String {
        let level = usize::try_from(ilvl).unwrap_or(0).min(8);
        let levels = self.nums.get(&num_id).and_then(|a| self.abstracts.get(a));
        let def = levels.and_then(|l| l.get(level));
        let fmt = def.map_or("decimal", |d| d.fmt.as_str());
        if matches!(fmt, "bullet" | "none") {
            let custom = def.map(|d| d.text.as_str()).unwrap_or_default();
            let mut chars = custom.chars();
            if let (Some(c), None) = (chars.next(), chars.next())
                && (c.is_ascii_punctuation() || ('\u{2010}'..='\u{25FF}').contains(&c))
            {
                return c.to_string();
            }
            return match level {
                0 => "•",
                1 => "◦",
                _ => "▪",
            }
            .to_owned();
        }
        let c = counters.entry(num_id).or_insert([0; 9]);
        let start = |l: usize| levels.and_then(|v| v.get(l)).map_or(1, |d| d.start.max(1));
        if let Some(slot) = c.get_mut(level) {
            *slot = if *slot == 0 { start(level) } else { slot.saturating_add(1) };
        }
        for deeper in c.iter_mut().skip(level + 1) {
            *deeper = 0;
        }
        let pattern = def.map_or("", |d| d.text.as_str());
        if pattern.is_empty() {
            return format!("{}.", format_number(c.get(level).copied().unwrap_or(1), fmt));
        }
        let mut out = String::new();
        let mut chars = pattern.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '%'
                && let Some(d) = chars.peek().and_then(|d| d.to_digit(10))
                && (1..=9).contains(&d)
            {
                chars.next();
                let l = usize::try_from(d - 1).unwrap_or(0);
                let lf = levels.and_then(|v| v.get(l)).map_or("decimal", |x| x.fmt.as_str());
                let n = c.get(l).copied().unwrap_or(0);
                out.push_str(&format_number(if n == 0 { start(l) } else { n }, lf));
            } else {
                out.push(ch);
            }
        }
        out
    }
}
