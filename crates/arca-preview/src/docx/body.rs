//! WordprocessingML content walker (paragraphs, runs, fields, notes, drawings, tables).

use std::collections::BTreeMap;

use crate::model::{Align, Block, IMAGE_NONE, ImageInfo, ParaFmt, ParaStyle, Run, TabStop, style};
use crate::sink::{ParaBuilder, SectionId, Sink};
use crate::xml::{Flow, Handler, Tag, XmlError, unescape};

use super::styles::{
    Borders, Look, Numbering, Styles, finish_borders, para_prop, run_look, run_prop, tab_stop,
};
use super::table::TableState;

/// Elements whose subtree describes *previous* formatting or layout, never content.
/// Note: `tblPr` and `tblGrid` are intentionally NOT skipped so column widths and borders are
/// parsed by [`TableState`].
const SKIPPED: [&str; 10] = [
    "rPrChange",
    "pPrChange",
    "tblPrChange",
    "sectPrChange",
    "trPrChange",
    "tcPrChange",
    "numberingChange",
    "tblGridChange",
    "Fallback",
    "sectPr",
];

#[derive(Debug, Clone, Default)]
pub(super) struct RelInfo {
    pub(super) target: String,
    pub(super) external: bool,
    pub(super) bytes: u64,
    pub(super) ext: String,
    /// The member's number in the package, for a picture that is part of it.
    pub(super) id: Option<u32>,
}

#[derive(Debug, Default)]
struct ParaState {
    b: ParaBuilder,
    style_id: String,
    outline: Option<u8>,
    num: Option<(u32, u32)>,
    align: Align,
    images: Vec<ImageInfo>,
    page_break: bool,
    fmt: ParaFmt,
    borders: Borders,
    tabs: Vec<TabStop>,
}

#[derive(Debug, Default)]
struct FieldState {
    in_code: bool,
    code: String,
    href: String,
}

/// What kind of part the walker is reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Body,
    Footnotes,
    Comments,
    Headers,
}

pub(super) struct Walker<'a, 'p> {
    sink: &'a mut Sink<'p>,
    sec: SectionId,
    mode: Mode,
    styles: &'a Styles,
    numbering: &'a Numbering,
    counters: &'a mut BTreeMap<u32, [u32; 9]>,
    rels: BTreeMap<String, RelInfo>,
    // Footnote / comment bookkeeping.
    refs: &'a mut Vec<String>,
    // Parsing state.
    para: Option<ParaState>,
    saved: Vec<Option<ParaState>>,
    tables: Vec<TableState>,
    in_ppr: bool,
    in_rpr: bool,
    in_text: bool,
    in_instr: bool,
    in_deltext: bool,
    run_style: u16,
    run_base: u16,
    run_look: Look,
    base_look: Look,
    in_borders: bool,
    ins: u32,
    del: u32,
    hrefs: Vec<String>,
    fields: Vec<FieldState>,
    // Footnote / comment being read.
    label: Option<(String, String)>,
    skip_note: u32,
    depth_note: u32,
    drawing: u32,
    /// Depth inside standalone `<wp:anchor>` / `<wp:inline>` elements.
    anchor: u32,
    /// Size of the drawing being read, in points (`wp:extent`), `(0, 0)` if not given.
    extent: (u16, u16),
    alt: String,
}

impl<'a, 'p> Walker<'a, 'p> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        sink: &'a mut Sink<'p>,
        sec: SectionId,
        mode: Mode,
        styles: &'a Styles,
        numbering: &'a Numbering,
        counters: &'a mut BTreeMap<u32, [u32; 9]>,
        rels: BTreeMap<String, RelInfo>,
        refs: &'a mut Vec<String>,
    ) -> Self {
        Self {
            sink,
            sec,
            mode,
            styles,
            numbering,
            counters,
            rels,
            refs,
            para: None,
            saved: Vec::new(),
            tables: Vec::new(),
            in_ppr: false,
            in_rpr: false,
            in_text: false,
            in_instr: false,
            in_deltext: false,
            run_style: 0,
            run_base: 0,
            run_look: Look::default(),
            base_look: Look::default(),
            in_borders: false,
            ins: 0,
            del: 0,
            hrefs: Vec::new(),
            fields: Vec::new(),
            label: None,
            skip_note: 0,
            depth_note: 0,
            drawing: 0,
            anchor: 0,
            extent: (0, 0),
            alt: String::new(),
        }
    }

    fn drawing_active(&self) -> bool {
        self.drawing > 0 || self.anchor > 0
    }

    fn current_href(&self) -> &str {
        for f in self.fields.iter().rev() {
            if !f.href.is_empty() && !f.in_code {
                return &f.href;
            }
        }
        self.hrefs.last().map_or("", String::as_str)
    }

    fn begin_para(&mut self) {
        self.para = Some(ParaState::default());
    }

    fn add_text(&mut self, text: &str) {
        if self.skip_note > 0 {
            return;
        }
        if self.para.is_none() {
            self.begin_para();
        }
        let mut st = self.run_style | self.run_base;
        if self.del > 0 || self.in_deltext {
            st |= style::DELETED;
        }
        if self.ins > 0 {
            st |= style::INSERTED;
        }
        let href = self.current_href().to_owned();
        let fmt = self.styles.run_fmt(self.run_look.or(self.base_look));
        if let Some(p) = self.para.as_mut() {
            p.b.text_fmt(text, st, &href, fmt);
        }
    }

    fn push_image(&mut self, info: ImageInfo) {
        if self.para.is_none() {
            self.begin_para();
        }
        if let Some(p) = self.para.as_mut() {
            p.images.push(info);
        }
    }

    pub(super) fn finish_para(&mut self) {
        let Some(mut ps) = self.para.take() else {
            return;
        };
        let mut resolved = self.styles.resolve(&ps.style_id);
        if let Some(level) = ps.outline
            && level < 9
            && resolved.para == ParaStyle::Body
        {
            resolved.para = ParaStyle::heading(level.saturating_add(1));
        }
        let mut para = ps.b.take(match self.mode {
            Mode::Footnotes => ParaStyle::Footnote,
            Mode::Comments => ParaStyle::Comment,
            Mode::Headers => ParaStyle::HeaderFooter,
            Mode::Body => resolved.para,
        });
        para.align = ps.align;
        let mut own = ps.fmt;
        finish_borders(ps.borders, &mut own);
        para = para.with_fmt(own.or(resolved.fmt));
        let mut tabs = if ps.tabs.is_empty() { self.styles.tabs_of(&ps.style_id) } else { ps.tabs };
        tabs.sort_by_key(|t| t.pos);
        para.tabs = tabs;
        // Lists.
        let num = ps.num.or(resolved.num);
        if let Some((num_id, ilvl)) = num
            && num_id != 0
        {
            para.marker = self.numbering.marker(num_id, ilvl, self.counters);
            para.level = u8::try_from(ilvl.min(8).saturating_add(1)).unwrap_or(1);
        }
        // Footnote and comment labels go on the first paragraph.
        if let Some((marker, author)) = self.label.take() {
            para.marker = marker;
            if !author.is_empty() {
                para.runs.insert(
                    0,
                    Run {
                        text: format!("{author}: "),
                        style: style::BOLD,
                        href: String::new(),
                        ..Run::default()
                    },
                );
            }
        }
        let blank = para.runs.is_empty() && para.marker.is_empty();

        if let Some(cell) = self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
            for img in ps.images.drain(..) {
                let label = if !img.alt.trim().is_empty() {
                    img.alt.as_str()
                } else if !img.media.is_empty() {
                    img.media.as_str()
                } else {
                    "image"
                };
                para.runs.push(Run {
                    text: format!("▣ {label}"),
                    style: style::ITALIC,
                    href: String::new(),
                    ..Run::default()
                });
            }
            if !(blank && para.runs.is_empty()) {
                cell.paras.push(para);
            }
            return;
        }
        if !blank {
            self.sink.para(self.sec, para);
        }
        for img in ps.images.drain(..) {
            self.sink.image(self.sec, img);
        }
        if ps.page_break {
            self.sink.push(self.sec, Block::Rule);
        }
    }

    fn rel(&self, id: &str) -> Option<&RelInfo> {
        self.rels.get(id)
    }

    fn open_field_instr(&mut self, instr: &str) {
        if let Some(href) = hyperlink_of(instr)
            && let Some(f) = self.fields.last_mut()
        {
            f.href = href;
        }
    }

    fn handle_note_start(&mut self, tag: &Tag<'_>) -> bool {
        let local = tag.local();
        match (self.mode, local) {
            (Mode::Footnotes, "footnote" | "endnote") => {
                let id = tag.attr("id").unwrap_or_default().into_owned();
                let key = format!("{local}:{id}");
                if let Some(pos) = self.refs.iter().position(|r| *r == key) {
                    self.label = Some((format!("[{}]", pos + 1), String::new()));
                    self.depth_note = 0;
                    false
                } else {
                    true
                }
            }
            (Mode::Comments, "comment") => {
                let id = tag.attr("id").unwrap_or_default().into_owned();
                let key = format!("comment:{id}");
                let n = self.refs.iter().position(|r| *r == key).map_or(0, |p| p + 1);
                let author = tag.attr("author").unwrap_or_default().into_owned();
                let marker = if n > 0 { format!("[{n}]") } else { "[•]".to_owned() };
                self.label = Some((marker, author));
                false
            }
            _ => false,
        }
    }

    fn handle_drawing_start(&mut self, tag: &Tag<'_>) -> bool {
        match tag.local() {
            "drawing" | "pict" | "object" => {
                if !self.drawing_active() {
                    self.alt.clear();
                    self.extent = (0, 0);
                }
                self.drawing = self.drawing.saturating_add(1);
                true
            }
            "anchor" | "inline" => {
                if !self.drawing_active() {
                    self.alt.clear();
                    self.extent = (0, 0);
                }
                self.anchor = self.anchor.saturating_add(1);
                true
            }
            "extent" if self.drawing_active() => {
                let pt = |name: &str| {
                    tag.attr(name)
                        .and_then(|v| v.parse::<i64>().ok())
                        .map_or(0, |emu| u16::try_from((emu / 12_700).clamp(0, 5_000)).unwrap_or(0))
                };
                self.extent = (pt("cx"), pt("cy"));
                true
            }
            "docPr" | "cNvPr" if self.drawing_active() => {
                let d = tag
                    .attr("descr")
                    .filter(|d| !d.trim().is_empty())
                    .or_else(|| tag.attr("title").filter(|d| !d.trim().is_empty()))
                    .or_else(|| tag.attr("name").filter(|d| !d.trim().is_empty()))
                    .unwrap_or_default();
                if !d.is_empty() || self.alt.is_empty() {
                    self.alt = d.into_owned();
                }
                true
            }
            "blip" | "imagedata" if self.drawing_active() => {
                let embed = tag.attr_rel("embed").or_else(|| tag.attr_rel("id"));
                let link = tag.attr_rel("link");
                let (bytes, ext, external, pic_id) = if let Some(id) =
                    embed.as_deref().or(link.as_deref())
                    && let Some(r) = self.rel(id)
                {
                    (
                        r.bytes,
                        r.ext.clone(),
                        r.external || (embed.is_none() && link.is_some()),
                        r.id.unwrap_or(IMAGE_NONE),
                    )
                } else {
                    (0, String::new(), link.is_some(), IMAGE_NONE)
                };
                self.push_image(ImageInfo {
                    alt: self.alt.clone(),
                    media: ext,
                    bytes,
                    external,
                    id: pic_id,
                    width: self.extent.0,
                    height: self.extent.1,
                });
                true
            }
            "OLEObject" if self.drawing_active() => {
                let prog = tag.attr("ProgID").unwrap_or_default();
                self.push_image(ImageInfo {
                    alt: format!("OLE: {prog}"),
                    media: "ole".to_owned(),
                    bytes: 0,
                    external: tag.attr_plain("Type").is_some_and(|t| t == "Link"),
                    ..ImageInfo::default()
                });
                true
            }
            _ => false,
        }
    }

    fn handle_para_prop_start(&mut self, tag: &Tag<'_>, empty: bool) {
        match tag.local() {
            "pStyle" => {
                if let Some(p) = self.para.as_mut() {
                    p.style_id = tag.attr("val").unwrap_or_default().into_owned();
                    let resolved = self.styles.resolve(&p.style_id);
                    self.run_base = resolved.run;
                    self.base_look = resolved.look;
                }
            }
            "pBdr" => self.in_borders = !empty,
            _ if self.in_borders => {
                if let Some(p) = self.para.as_mut() {
                    para_prop(tag, &mut p.fmt, &mut p.borders, true);
                }
            }
            "ind" | "spacing" => {
                if let Some(p) = self.para.as_mut() {
                    para_prop(tag, &mut p.fmt, &mut p.borders, false);
                }
            }
            "tab" => {
                if let Some(p) = self.para.as_mut()
                    && let Some(t) = tab_stop(tag)
                    && p.tabs.len() < 64
                {
                    p.tabs.push(t);
                }
            }
            "outlineLvl" => {
                if let Some(p) = self.para.as_mut() {
                    p.outline = tag.attr("val").and_then(|v| v.parse().ok());
                }
            }
            "jc" => {
                if let Some(p) = self.para.as_mut() {
                    p.align = match tag.attr("val").as_deref() {
                        Some("center") => Align::Center,
                        Some("right" | "end") => Align::End,
                        Some("both" | "distribute") => Align::Justify,
                        _ => Align::Start,
                    };
                }
            }
            "numId" => {
                let id = tag.attr("val").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                if let Some(p) = self.para.as_mut() {
                    let lvl = p.num.map_or(0, |(_, l)| l);
                    p.num = Some((id, lvl));
                }
            }
            "ilvl" => {
                let l = tag.attr("val").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                if let Some(p) = self.para.as_mut() {
                    let id = p.num.map_or(0, |(i, _)| i);
                    p.num = Some((id, l));
                }
            }
            _ => {}
        }
    }
}

/// `s` without the field keyword `keyword`, which Word matches case-insensitively
/// (`Hyperlink`, `HyperLink` and `hyperlink` all make a link).
pub(crate) fn strip_keyword_ci<'a>(s: &'a str, keyword: &str) -> Option<&'a str> {
    let head = s.get(..keyword.len())?;
    head.eq_ignore_ascii_case(keyword).then(|| s.get(keyword.len()..)).flatten()
}

/// Extracts the target of `HYPERLINK "url"` field instructions.
pub(crate) fn hyperlink_of(instr: &str) -> Option<String> {
    let t = instr.trim_start();
    let rest = strip_keyword_ci(t, "HYPERLINK")?;
    let rest = rest.trim_start();
    if let Some(q) = rest.strip_prefix('"') {
        return q.split('"').next().map(str::to_owned);
    }
    rest.split_whitespace().next().filter(|s| !s.starts_with('\\')).map(str::to_owned)
}

impl Handler for Walker<'_, '_> {
    fn start(&mut self, tag: &Tag<'_>, empty: bool) -> Flow {
        let local = tag.local();
        if SKIPPED.contains(&local) {
            return Flow::SkipChildren;
        }
        if self.handle_note_start(tag) {
            return Flow::SkipChildren;
        }
        if let Some(t) = self.tables.last_mut()
            && t.handle_meta_start(tag, empty)
        {
            return Flow::Continue;
        }
        if self.handle_drawing_start(tag) {
            return Flow::Continue;
        }
        match local {
            "p" => {
                if self.para.is_some() {
                    // A paragraph inside a paragraph without a text-box wrapper:
                    // close the outer one so no text is lost.
                    self.finish_para();
                }
                self.begin_para();
            }
            "pPr" => self.in_ppr = !empty,
            "rPr" => self.in_rpr = !empty,
            _ if self.in_ppr => self.handle_para_prop_start(tag, empty),
            "r" => {
                self.run_style = 0;
                self.run_look = Look::default();
            }
            "rStyle" if self.in_rpr => {
                let id = tag.attr("val").unwrap_or_default();
                let resolved = self.styles.resolve(&id);
                self.run_style |= resolved.run;
                self.run_look = self.run_look.or(resolved.look);
            }
            _ if self.in_rpr => {
                self.run_style |= run_prop(tag);
                self.run_look = run_look(tag).or(self.run_look);
            }
            "t" => self.in_text = !empty,
            "delText" => {
                self.in_text = !empty;
                self.in_deltext = !empty;
            }
            "instrText" => self.in_instr = !empty,
            "tab" | "ptab" => self.add_text("\t"),
            "br" | "cr" => {
                if tag.attr("type").as_deref() == Some("page") {
                    if let Some(p) = self.para.as_mut() {
                        p.page_break = true;
                    }
                } else {
                    self.add_text("\n");
                }
            }
            "noBreakHyphen" => self.add_text("-"),
            "sym" => {
                let font = tag.attr("font").and_then(|f| crate::symbols::symbol_font(&f));
                if let Some(c) = tag
                    .attr("char")
                    .and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok())
                    .and_then(char::from_u32)
                    // The character the glyph of the named symbol font looks like; a private-use
                    // code of a font that is not known is a neutral bullet.
                    .map(|c| match font {
                        Some(f) => crate::symbols::map_char(f, c),
                        None if ('\u{F000}'..='\u{F8FF}').contains(&c) => '•',
                        None => c,
                    })
                {
                    self.add_text(&c.to_string());
                }
            }
            "ins" | "moveTo" => self.ins = self.ins.saturating_add(1),
            "del" | "moveFrom" => self.del = self.del.saturating_add(1),
            "hyperlink" => {
                let href = if let Some(id) = tag.attr_rel("id") {
                    self.rel(&id).map(|r| r.target.clone()).unwrap_or_default()
                } else if let Some(a) = tag.attr("anchor") {
                    format!("#{a}")
                } else {
                    String::new()
                };
                self.hrefs.push(href);
            }
            "fldSimple" => {
                let mut f = FieldState::default();
                if let Some(instr) = tag.attr("instr") {
                    f.href = hyperlink_of(&instr).unwrap_or_default();
                }
                self.fields.push(f);
            }
            "fldChar" => match tag.attr("fldCharType").as_deref() {
                Some("begin") => {
                    self.fields.push(FieldState { in_code: true, ..FieldState::default() })
                }
                Some("separate") => {
                    let code = self.fields.last().map(|f| f.code.clone()).unwrap_or_default();
                    self.open_field_instr(&code);
                    if let Some(f) = self.fields.last_mut() {
                        f.in_code = false;
                    }
                }
                Some("end") => {
                    self.fields.pop();
                }
                _ => {}
            },
            "footnoteReference" | "endnoteReference" | "commentReference" => {
                let kind = match local {
                    "footnoteReference" => "footnote",
                    "endnoteReference" => "endnote",
                    _ => "comment",
                };
                let id = tag.attr("id").unwrap_or_default();
                let key = format!("{kind}:{id}");
                let n = match self.refs.iter().position(|r| *r == key) {
                    Some(p) => p + 1,
                    None => {
                        self.refs.push(key);
                        self.refs.len()
                    }
                };
                let saved = self.run_style;
                self.run_style |= style::SUPER;
                self.add_text(&format!("[{n}]"));
                self.run_style = saved;
            }
            "tbl" => self.tables.push(TableState::default()),
            "tr" => {
                if let Some(t) = self.tables.last_mut() {
                    t.start_row();
                }
            }
            "tblHeader" => {
                if let Some(t) = self.tables.last_mut() {
                    t.header_row = tag.flag("val");
                }
            }
            "tc" => {
                if let Some(t) = self.tables.last_mut() {
                    t.start_cell();
                }
            }
            "gridSpan" => {
                if let Some(t) = self.tables.last_mut() {
                    t.set_grid_span(tag);
                }
            }
            "vMerge" => {
                if let Some(t) = self.tables.last_mut() {
                    t.set_vmerge(tag);
                }
            }
            // Cell fill (`w:shd` inside `w:tcPr`; paragraph/run/table shading is handled above).
            "shd" => {
                if let Some(t) = self.tables.last_mut() {
                    t.set_cell_fill(tag);
                }
            }
            "txbxContent" => {
                // Text box: its paragraphs are independent of the enclosing one.
                self.saved.push(self.para.take());
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        if let Some(t) = self.tables.last_mut()
            && t.handle_meta_end(local)
        {
            return;
        }
        match local {
            "p" => {
                self.finish_para();
                self.in_ppr = false;
                self.in_rpr = false;
                self.in_borders = false;
                self.run_base = 0;
                self.run_style = 0;
                self.run_look = Look::default();
                self.base_look = Look::default();
            }
            "pPr" => self.in_ppr = false,
            "pBdr" => self.in_borders = false,
            "rPr" => self.in_rpr = false,
            "r" => {
                self.run_style = 0;
                self.run_look = Look::default();
            }
            "t" => self.in_text = false,
            "delText" => {
                self.in_text = false;
                self.in_deltext = false;
            }
            "instrText" => self.in_instr = false,
            "ins" | "moveTo" => self.ins = self.ins.saturating_sub(1),
            "del" | "moveFrom" => self.del = self.del.saturating_sub(1),
            "hyperlink" => {
                self.hrefs.pop();
            }
            "fldSimple" => {
                self.fields.pop();
            }
            "txbxContent" => {
                self.finish_para();
                self.para = self.saved.pop().flatten();
            }
            "drawing" | "pict" | "object" => {
                self.drawing = self.drawing.saturating_sub(1);
                if !self.drawing_active() {
                    self.extent = (0, 0);
                }
            }
            "anchor" | "inline" => {
                self.anchor = self.anchor.saturating_sub(1);
                if !self.drawing_active() {
                    self.extent = (0, 0);
                }
            }
            "tc" => {
                if let Some(t) = self.tables.last_mut() {
                    t.end_cell();
                }
            }
            "tr" => {
                if let Some(t) = self.tables.last_mut() {
                    t.end_row();
                }
            }
            "tbl" => {
                if let Some(t) = self.tables.pop() {
                    if t.is_empty() {
                        return;
                    }
                    if let Some(outer) = self.tables.last_mut().and_then(|o| o.cell.as_mut()) {
                        t.flatten_into(outer);
                    } else {
                        self.sink.push(self.sec, Block::Table(t.finish()));
                    }
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) -> Result<(), XmlError> {
        if self.in_text {
            let s = if cdata { std::borrow::Cow::Borrowed(raw) } else { unescape(raw)? };
            self.add_text(&s);
        } else if self.in_instr {
            let s = if cdata { std::borrow::Cow::Borrowed(raw) } else { unescape(raw)? };
            if let Some(f) = self.fields.last_mut()
                && f.code.len() < 4096
            {
                f.code.push_str(&s);
            }
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.sink.is_full()
    }
}
