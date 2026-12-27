//! Text bodies, paragraphs, bullets, numbering and tables for PresentationML slides.

use std::collections::BTreeMap;

use super::super::{
    Align, Anchor, Canvas, CellDraw, Flow, Laid, Mat, Node, Para, Piece, RunStyle, Spacing,
    TextBody, draw_cells, layout, stack_letters,
};
use super::shapes::{Pass, Xf};
use super::styles::{Bu, Levels, Lvl, Paint, Sp, channels, emu_pt, frac, no_levels, on, pack};
use crate::symbols::{self, SymbolFont};

struct TblRegion {
    fill: Option<u32>,
    bold: Option<bool>,
    color: Option<u32>,
    border: Option<(u32, f64)>,
}

impl TblRegion {
    const fn empty() -> Self {
        Self { fill: None, bold: None, color: None, border: None }
    }

    fn over(&mut self, o: &Self) {
        if o.fill.is_some() {
            self.fill = o.fill;
        }
        if o.bold.is_some() {
            self.bold = o.bold;
        }
        if o.color.is_some() {
            self.color = o.color;
        }
        if o.border.is_some() {
            self.border = o.border;
        }
    }
}

/// Most rows and columns of a table that are drawn, and most cells.
const MAX_TABLE_LINE: usize = 500;
const MAX_TABLE_CELLS: usize = 10_000;

/// The bullet character as it is drawn: a symbol-font code becomes the character that looks
/// like its glyph, and a private-use code without a known font a plain bullet.
fn bullet_text(raw: &str, font: Option<SymbolFont>) -> String {
    let Some(first) = raw.chars().next() else {
        return "•".to_owned();
    };
    match font {
        Some(f) => symbols::map_char(f, first).to_string(),
        None if ('\u{E000}'..='\u{F8FF}').contains(&first) => "•".to_owned(),
        None => first.to_string(),
    }
}

fn first_size(pieces: &[Piece]) -> Option<f64> {
    pieces.iter().find(|p| p.text != "\n").map(|p| p.st.size)
}

fn auto_marker(kind: &str, n: u32) -> String {
    let format = if kind.starts_with("alphaLc") {
        "a"
    } else if kind.starts_with("alphaUc") {
        "A"
    } else if kind.starts_with("romanLc") {
        "i"
    } else if kind.starts_with("romanUc") {
        "I"
    } else {
        "1"
    };
    let body = crate::listfmt::counter(format, n);
    if kind.contains("ParenBoth") {
        format!("({body})")
    } else if kind.contains("ParenR") {
        format!("{body})")
    } else {
        format!("{body}.")
    }
}

impl Pass<'_> {
    /// The text of a shape. `tx_chain` is the shape's `txBody` first, then its layout's and
    /// master's placeholders' ones.
    pub(super) fn text_body(
        &mut self,
        tx_chain: &[&Node],
        kind: &str,
        font_ref: Option<u32>,
        extra: Option<&Lvl>,
    ) -> Option<TextBody> {
        let look = self.look;
        let tx = tx_chain.first()?;
        let master_style: &Levels = match kind {
            "title" => &look.title,
            "other" | "tbl" | "dt" | "ftr" | "sldNum" | "hdr" => &look.other,
            _ => &look.body,
        };
        let own: Vec<Levels> = tx_chain
            .iter()
            .rev()
            .map(|t| t.child("lstStyle").map(|l| look.read_levels(l)).unwrap_or_else(no_levels))
            .collect();
        let mut layers: Vec<&Levels> = vec![&look.default_lvls, master_style];
        layers.extend(own.iter());

        // Body properties: the first that sets an attribute wins.
        let bps: Vec<&Node> = tx_chain.iter().filter_map(|t| t.child("bodyPr")).collect();
        let bp = |k: &str| bps.iter().find_map(|b| b.attr(k));
        let ins = [
            emu_pt(bp("lIns").or(Some("91440"))).max(0.0),
            emu_pt(bp("tIns").or(Some("45720"))).max(0.0),
            emu_pt(bp("rIns").or(Some("91440"))).max(0.0),
            emu_pt(bp("bIns").or(Some("45720"))).max(0.0),
        ];
        let anchor = match bp("anchor").map(str::trim) {
            Some("ctr") => Anchor::Middle,
            Some("b") => Anchor::Bottom,
            _ => Anchor::Top,
        };
        let flow = match bp("vert").map(str::trim) {
            Some("vert" | "eaVert" | "mongolianVert" | "wordArtVertRtl") => Flow::Down,
            Some("vert270") => Flow::Up,
            Some("wordArtVert") => Flow::Stacked,
            _ => Flow::Horizontal,
        };
        let scale = bps
            .iter()
            .find_map(|b| b.child("normAutofit"))
            .and_then(|a| frac(a.attr("fontScale")))
            .map_or(1.0, |s| s.clamp(0.1, 1.0));
        let mut body = TextBody {
            paras: Vec::new(),
            ins,
            anchor,
            wrap: bp("wrap").map(str::trim) != Some("none"),
            scale,
            flow,
        };
        let mut counters = [0u32; 9];
        for p in tx.kids_named("p").take(2_000) {
            let para = self.para(p, &layers, font_ref, extra, &mut counters);
            body.paras.push(para);
        }
        if flow == Flow::Stacked {
            stack_letters(&mut body);
        }
        body.paras
            .iter()
            .any(|p| p.pieces.iter().any(|pc| !pc.text.trim().is_empty()))
            .then_some(body)
    }

    fn para(
        &mut self,
        p: &Node,
        layers: &[&Levels],
        font_ref: Option<u32>,
        extra: Option<&Lvl>,
        counters: &mut [u32; 9],
    ) -> Para {
        let look = self.look;
        let ppr = p.child("pPr");
        let level = ppr
            .and_then(|n| n.attr("lvl"))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map_or(0, |l| l.min(8));
        let mut eff = Lvl::default();
        for l in layers {
            if let Some(lv) = l.get(level) {
                eff.over(lv);
            }
        }
        if font_ref.is_some() {
            eff.color = font_ref;
        }
        if let Some(e) = extra {
            eff.over(e);
        }
        if let Some(n) = ppr {
            eff.over(&look.read_ppr(n));
        }
        let tx1 = look.scheme("tx1", None).unwrap_or(0xFF00_0000);
        let style_of = |lvl: &Lvl| RunStyle {
            size: lvl.size.unwrap_or(18.0),
            bold: lvl.bold.unwrap_or(false),
            italic: lvl.italic.unwrap_or(false),
            mono: lvl.mono.unwrap_or(false),
            serif: lvl.serif.unwrap_or(false),
            underline: lvl.underline.unwrap_or(false),
            strike: lvl.strike.unwrap_or(false),
            color: lvl.color.unwrap_or(tx1),
            shift: lvl.shift.unwrap_or(0),
        };
        let run_lvl = |rpr: Option<&Node>| -> Lvl {
            let mut l = eff.clone();
            if let Some(r) = rpr {
                let mut own = Lvl::default();
                look.read_rpr(r, &mut own);
                l.over(&own);
            }
            l
        };
        let run_style = |rpr: Option<&Node>| -> RunStyle { style_of(&run_lvl(rpr)) };
        let mut pieces: Vec<Piece> = Vec::new();
        for k in &p.kids {
            match k.name.as_str() {
                "r" | "fld" => {
                    let rpr = k.child("rPr");
                    let lvl = run_lvl(rpr);
                    let st = style_of(&lvl);
                    let raw = if k.name == "fld"
                        && k.attr("type").is_some_and(|t| t.starts_with("slidenum"))
                    {
                        self.slide_no.to_string()
                    } else {
                        k.child("t").map(Node::own_text).unwrap_or_default()
                    };
                    if !raw.is_empty() {
                        let of_symbols = rpr
                            .and_then(|r| r.child("sym"))
                            .and_then(|s| s.attr("typeface"))
                            .and_then(symbols::symbol_font);
                        let shown = match lvl.sym.flatten() {
                            Some(font) => symbols::map_text(font, &raw),
                            None => symbols::map_private(&raw, of_symbols).into_owned(),
                        };
                        let shown =
                            if lvl.caps == Some(true) { shown.to_uppercase() } else { shown };
                        let text = self.cv.tidy(&shown);
                        pieces.push(Piece { text, st });
                    }
                }
                "br" => pieces.push(Piece { text: "\n".to_owned(), st: run_style(k.child("rPr")) }),
                _ => {}
            }
        }
        let end_size = style_of(&{
            let mut l = eff.clone();
            if let Some(r) = p.child("endParaRPr") {
                let mut own = Lvl::default();
                look.read_rpr(r, &mut own);
                l.over(&own);
            }
            l
        })
        .size;
        // Numbering restarts after any paragraph that is not numbered.
        let marker = match &eff.bullet {
            Some(Bu::Char(c)) => Some(bullet_text(c, eff.bu_font.flatten())),
            Some(Bu::Auto(kind, start)) => {
                if let Some(slot) = counters.get_mut(level) {
                    *slot = if *slot == 0 { *start } else { slot.saturating_add(1) };
                }
                for deeper in counters.iter_mut().skip(level + 1) {
                    *deeper = 0;
                }
                let n = counters.get(level).copied().unwrap_or(1);
                Some(auto_marker(kind, n))
            }
            _ => None,
        };
        if !matches!(eff.bullet, Some(Bu::Auto(..))) {
            for c in counters.iter_mut().skip(level) {
                *c = 0;
            }
        }
        let first = pieces.iter().find(|pc| pc.text != "\n").map(|pc| pc.st.clone());
        let bullet = marker.zip(first).map(|(m, mut st)| {
            if let Some(c) = eff.bu_color {
                st.color = c;
            }
            if let Some(pts) = eff.bu_pts {
                st.size = pts;
            } else if let Some(k) = eff.bu_pct {
                st.size *= k;
            }
            st.underline = false;
            st.strike = false;
            st.shift = 0;
            Piece { text: m, st }
        });
        let size_hint = first_size(&pieces).unwrap_or(end_size);
        let to_pts = |s: Option<Sp>| match s {
            Some(Sp::Pct(k)) => k * size_hint * 1.2,
            Some(Sp::Pts(v)) => v,
            None => 0.0,
        };
        Para {
            pieces,
            align: match (eff.algn, eff.rtl) {
                (None, Some(true)) => Align::End,
                (a, _) => a.unwrap_or_default(),
            },
            left: eff.mar_l.unwrap_or(0.0),
            indent: eff.indent.unwrap_or(0.0),
            bullet,
            before: to_pts(eff.before),
            after: to_pts(eff.after),
            line: match eff.line {
                Some(Sp::Pct(k)) => Spacing::Pct(k.clamp(0.1, 10.0)),
                Some(Sp::Pts(v)) => Spacing::Exact(v.clamp(1.0, 1000.0)),
                None => Spacing::Pct(1.0),
            },
            end_size,
        }
    }

    // ---- tables ----------------------------------------------------------------------------

    /// A region of a table style (`wholeTbl`, `firstRow`, ...) read from the style definition.
    fn region(&self, style: &Node, name: &str) -> TblRegion {
        let look = self.look;
        let mut r = TblRegion::empty();
        let Some(reg) = style.child(name) else {
            return r;
        };
        if let Some(tx) = reg.child("tcTxStyle") {
            if let Some(b) = tx.attr("b") {
                r.bold = Some(on(Some(b)));
            }
            r.color = look.color_in(tx, None);
        }
        if let Some(tc) = reg.child("tcStyle") {
            if let Some(fill) = tc.child("fill") {
                let mut scratch = Canvas::new();
                if let Paint::Color(c) = look.paint_in(fill, None, &mut scratch) {
                    r.fill = Some(c);
                }
            }
            if let Some(b) = tc.child("tcBdr") {
                let ln = ["insideH", "insideV", "left", "top", "right", "bottom"]
                    .iter()
                    .filter_map(|s| b.child(s))
                    .filter_map(|s| s.child("ln"))
                    .next();
                if let Some(ln) = ln {
                    let mut scratch = Canvas::new();
                    if let Paint::Color(c) = look.paint_in(ln, None, &mut scratch) {
                        r.border =
                            Some((c, ln.attr("w").map_or(0.75, |w| emu_pt(Some(w)).max(0.25))));
                    }
                }
            }
        }
        r
    }

    /// The regions of the built-in "Medium Style 2 - Accent 1", for decks that name it without
    /// defining it (PowerPoint does not write the built-in styles out).
    fn builtin_medium2(&self) -> BTreeMap<&'static str, TblRegion> {
        let look = self.look;
        let acc = look.scheme("accent1", None).unwrap_or(0xFF4F_81BD);
        let lt1 = look.scheme("lt1", None).unwrap_or(0xFFFF_FFFF);
        let dk1 = look.scheme("dk1", None).unwrap_or(0xFF00_0000);
        let tint = |t: f64| {
            let c = channels(acc);
            pack(c.map(|v| v * t + (1.0 - t)), 1.0)
        };
        let white = Some((lt1, 1.0));
        let mut m = BTreeMap::new();
        m.insert(
            "wholeTbl",
            TblRegion { fill: Some(tint(0.2)), bold: None, color: Some(dk1), border: white },
        );
        m.insert("band1H", TblRegion { fill: Some(tint(0.4)), ..TblRegion::empty() });
        m.insert(
            "firstRow",
            TblRegion { fill: Some(acc), bold: Some(true), color: Some(lt1), border: white },
        );
        m.insert(
            "lastRow",
            TblRegion { fill: Some(acc), bold: Some(true), color: Some(lt1), border: white },
        );
        m.insert(
            "firstCol",
            TblRegion { fill: Some(acc), bold: Some(true), color: Some(lt1), border: white },
        );
        m.insert(
            "lastCol",
            TblRegion { fill: Some(acc), bold: Some(true), color: Some(lt1), border: white },
        );
        m
    }

    #[allow(clippy::too_many_lines)] // one pass: sizes, then fills, borders and text
    pub(super) fn table(&mut self, tbl: &Node, xf: &Xf, parent: &Mat) {
        let look = self.look;
        let base = Mat::translate(xf.x, xf.y).then(*parent);
        let cols: Vec<f64> = tbl
            .child("tblGrid")
            .map(|g| {
                g.kids_named("gridCol")
                    .take(MAX_TABLE_LINE)
                    .map(|c| emu_pt(c.attr("w")).max(0.0))
                    .collect()
            })
            .unwrap_or_default();
        let rows: Vec<&Node> = tbl.kids_named("tr").take(MAX_TABLE_LINE).collect();
        if cols.is_empty() || rows.is_empty() {
            return;
        }
        if tbl.child("tblGrid").is_some_and(|g| g.kids_named("gridCol").count() > MAX_TABLE_LINE)
            || tbl.kids_named("tr").count() > MAX_TABLE_LINE
        {
            self.cv.full = true;
        }

        let pr = tbl.child("tblPr");
        let flag = |k: &str| pr.is_some_and(|p| on(p.attr(k)));
        let style_id = pr
            .and_then(|p| p.child("tableStyleId"))
            .map(Node::own_text)
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        let defined = self.table_styles.and_then(|t| {
            t.kids_named("tblStyle").find(|s| s.attr("styleId") == Some(style_id.as_str()))
        });
        let mut regions: BTreeMap<&'static str, TblRegion> = BTreeMap::new();
        if let Some(def) = defined {
            for name in [
                "wholeTbl", "band1H", "band2H", "band1V", "band2V", "firstCol", "lastCol",
                "firstRow", "lastRow",
            ] {
                regions.insert(name, self.region(def, name));
            }
        } else if style_id.eq_ignore_ascii_case("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}") {
            regions = self.builtin_medium2();
        }

        let mut draws: Vec<CellDraw> = Vec::new();
        let mut row_h: Vec<f64> = rows.iter().map(|r| emu_pt(r.attr("h")).max(0.0)).collect();
        let col_x: Vec<f64> = {
            let mut acc = 0.0;
            std::iter::once(0.0)
                .chain(cols.iter().map(|w| {
                    acc += w;
                    acc
                }))
                .collect()
        };
        let mut placed: Vec<(usize, usize, usize, usize, &Node)> = Vec::new();
        for (ri, row) in rows.iter().enumerate() {
            for (ci, tc) in row.kids_named("tc").enumerate() {
                if placed.len() >= MAX_TABLE_CELLS {
                    self.cv.full = true;
                    break;
                }
                let span = tc
                    .attr("gridSpan")
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, MAX_TABLE_LINE);
                let rspan = tc
                    .attr("rowSpan")
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, MAX_TABLE_LINE);
                if !(on(tc.attr("hMerge")) || on(tc.attr("vMerge"))) {
                    placed.push((ri, ci, span, rspan, tc));
                }
            }
        }
        let last_row = rows.len().saturating_sub(1);
        let last_col = cols.len().saturating_sub(1);
        struct Prepared<'n> {
            ri: usize,
            ci: usize,
            span: usize,
            rspan: usize,
            tc: &'n Node,
            body: Option<TextBody>,
            laid: Laid,
            fill: u32,
            borders: [Option<(u32, f64)>; 4],
            mar: [f64; 4],
            anchor: Anchor,
        }
        let mut prepared: Vec<Prepared<'_>> = Vec::new();
        for (ri, ci, span, rspan, tc) in placed {
            if ci >= cols.len() {
                continue;
            }
            let mut reg = TblRegion::empty();
            if let Some(r) = regions.get("wholeTbl") {
                reg.over(r);
            }
            let first_row = flag("firstRow");
            if flag("bandRow") {
                let k = ri.saturating_sub(usize::from(first_row));
                if let Some(r) = regions.get(if k % 2 == 0 { "band1H" } else { "band2H" }) {
                    reg.over(r);
                }
            }
            if flag("bandCol")
                && let Some(r) = regions.get(if ci % 2 == 0 { "band1V" } else { "band2V" })
            {
                reg.over(r);
            }
            for (on_flag, cond, name) in [
                (flag("firstCol"), ci == 0, "firstCol"),
                (flag("lastCol"), ci == last_col, "lastCol"),
                (first_row, ri == 0, "firstRow"),
                (flag("lastRow"), ri == last_row, "lastRow"),
            ] {
                if on_flag
                    && cond
                    && let Some(r) = regions.get(name)
                {
                    reg.over(r);
                }
            }
            let tcpr = tc.child("tcPr");
            let mar = [
                emu_pt(tcpr.and_then(|p| p.attr("marL")).or(Some("91440"))).max(0.0),
                emu_pt(tcpr.and_then(|p| p.attr("marT")).or(Some("45720"))).max(0.0),
                emu_pt(tcpr.and_then(|p| p.attr("marR")).or(Some("91440"))).max(0.0),
                emu_pt(tcpr.and_then(|p| p.attr("marB")).or(Some("45720"))).max(0.0),
            ];
            let anchor = match tcpr.and_then(|p| p.attr("anchor")).map(str::trim) {
                Some("ctr") => Anchor::Middle,
                Some("b") => Anchor::Bottom,
                _ => Anchor::Top,
            };
            let fill = match tcpr.map(|p| look.paint_in(p, None, self.cv)) {
                Some(Paint::Color(c)) => c,
                Some(Paint::None) => 0,
                Some(Paint::Picture) => {
                    self.cv.approximated("a picture fill of a table cell is not drawn");
                    reg.fill.unwrap_or(0)
                }
                _ => reg.fill.unwrap_or(0),
            };
            let mut borders = [None; 4];
            for (i, name) in ["lnL", "lnT", "lnR", "lnB"].iter().enumerate() {
                let own = tcpr.and_then(|p| p.child(name));
                let b = match own {
                    Some(ln) => match look.paint_in(ln, None, self.cv) {
                        Paint::Color(c) => {
                            Some((c, ln.attr("w").map_or(0.75, |w| emu_pt(Some(w)).max(0.25))))
                        }
                        Paint::None => None,
                        Paint::Unset | Paint::Picture => reg.border,
                    },
                    None => reg.border,
                };
                if let Some(slot) = borders.get_mut(i) {
                    *slot = b;
                }
            }
            let extra = Lvl { bold: reg.bold, color: reg.color, ..Lvl::default() };
            let width: f64 = cols.iter().skip(ci).take(span).sum();
            let mut body = tc.child("txBody").and_then(|t| {
                let chain = [t];
                self.text_body(&chain, "tbl", None, Some(&extra))
            });
            let mut sideways = false;
            let laid = match body.as_mut() {
                Some(b) => {
                    b.ins = mar;
                    b.anchor = anchor;
                    b.flow = match tcpr.and_then(|p| p.attr("vert")).map(str::trim) {
                        Some("vert" | "eaVert" | "mongolianVert" | "wordArtVertRtl") => Flow::Down,
                        Some("vert270") => Flow::Up,
                        Some("wordArtVert") => Flow::Stacked,
                        _ => Flow::Horizontal,
                    };
                    if b.flow == Flow::Stacked {
                        stack_letters(b);
                    }
                    sideways = b.flow.sideways();
                    let along: f64 =
                        if sideways { row_h.iter().skip(ri).take(rspan).sum() } else { width };
                    layout(b, along, self.cv)
                }
                None => Laid::default(),
            };
            if rspan == 1 && !sideways {
                let need = laid.height + mar[1] + mar[3];
                if let Some(h) = row_h.get_mut(ri) {
                    *h = h.max(need.min(5_000.0));
                }
            }
            prepared.push(Prepared {
                ri,
                ci,
                span,
                rspan,
                tc,
                body,
                laid,
                fill,
                borders,
                mar,
                anchor,
            });
        }
        let row_y: Vec<f64> = {
            let mut acc = 0.0;
            std::iter::once(0.0)
                .chain(row_h.iter().map(|h| {
                    acc += h;
                    acc
                }))
                .collect()
        };
        for p in prepared {
            let _ = (p.tc, p.mar, p.anchor);
            let x0 = col_x.get(p.ci).copied().unwrap_or(0.0);
            let x1 = col_x.get((p.ci + p.span).min(cols.len())).copied().unwrap_or(x0);
            let y0 = row_y.get(p.ri).copied().unwrap_or(0.0);
            let y1 = row_y.get((p.ri + p.rspan).min(rows.len())).copied().unwrap_or(y0);
            let body = p.body.unwrap_or(TextBody {
                paras: Vec::new(),
                ins: [0.0; 4],
                anchor: Anchor::Top,
                wrap: true,
                scale: 1.0,
                flow: Flow::Horizontal,
            });
            draws.push(CellDraw {
                rect: [x0, y0, x1 - x0, y1 - y0],
                fill: p.fill,
                borders: p.borders,
                body,
                laid: p.laid,
            });
        }
        draw_cells(self.cv, &draws, &base);
    }
}
