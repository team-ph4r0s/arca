//! Minimal OOXML Excel chart parser and vector renderer.
//!
//! Reads DrawingML chart parts referenced from a worksheet's drawing relationship and paints them
//! directly into [`Prim`] vectors using pure Safe Rust and [`arca_container::xml`]. No external
//! relationships, DTDs, or unbounded allocations are allowed.

use std::borrow::Cow;
use std::f64::consts::{FRAC_PI_2, TAU};

use arca_container::text::truncate_utf8;
use arca_container::xml::{
    AttrLookup, SecureXmlReader, StartTag, XmlEvent, XmlLimits, attr, attr_ns, local_name,
    local_of_name, push_text,
};

use super::model::{Font, MAX_COLS, MAX_ROWS, f32_of};
use super::text;
use crate::opc::Package;
use crate::page::{MAX_PATH_NUMBERS, MAX_PRIMS, Prim, op, style};
use crate::sink::{CleanCounts, clean_text};

const MAX_CHARTS: usize = 16;
const MAX_SERIES: usize = 16;
const MAX_POINTS: usize = 256;
const MAX_XML_BYTES: usize = 2 * 1024 * 1024;
const MAX_XML_EVENTS: u64 = 200_000;
const DEFAULT_SPAN: (u32, u32) = (8, 15);
const MAX_LABEL: (usize, usize, usize) = (256, 128, 64); // (title, series, category)

/// Grounded Arca fallback series palette (`0xAARRGGBB`).
const PALETTE: [u32; 6] =
    [0xFF0B_6B63, 0xFF2B_6CB0, 0xFFC0_5621, 0xFF6B_46C1, 0xFF2F_855A, 0xFFB7_791F];

const CARD_BG: u32 = 0xFFFF_FFFF;
const CARD_BORDER: u32 = 0xFFD0_D7DE;
const GRID_COLOR: u32 = 0xFFE2_E8F0;
const AXIS_COLOR: u32 = 0xFF94_A3B8;
const TEXT_DARK: u32 = 0xFF1A_202C;
const TEXT_MUTED: u32 = 0xFF64_748B;

/// Supported Excel chart families.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ChartKind {
    Bar,
    Line,
    Pie,
    Area,
    Scatter,
}

/// One data series inside a [`SheetChart`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChartSeries {
    pub(super) name: String,
    pub(super) vals: Vec<f64>,
    pub(super) x_vals: Vec<f64>,
    pub(super) color: u32,
}

/// A parsed chart anchored to worksheet cell coordinates (zero-based).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SheetChart {
    pub(super) kind: ChartKind,
    pub(super) title: String,
    pub(super) cats: Vec<String>,
    pub(super) series: Vec<ChartSeries>,
    pub(super) col0: u32,
    pub(super) row0: u32,
    pub(super) col1: u32,
    pub(super) row1: u32,
}

fn bounded_xml_limits(base: &XmlLimits) -> XmlLimits {
    XmlLimits {
        max_depth: base.max_depth.min(64),
        max_attributes: base.max_attributes.min(256),
        max_events: base.max_events.min(MAX_XML_EVENTS),
        max_name_len: base.max_name_len.min(1024),
        max_input_bytes: base.max_input_bytes.min(MAX_XML_BYTES),
    }
}

fn read_bounded_xml(pkg: &mut Package<'_>, part: &str) -> Option<String> {
    if pkg.size_of(part)? > u64::try_from(MAX_XML_BYTES).unwrap_or(u64::MAX) {
        return None;
    }
    let bytes = pkg.read(part).ok()??;
    (bytes.len() <= MAX_XML_BYTES).then(|| pkg.decode(part, &bytes).ok().map(Cow::into_owned))?
}

fn clean_label(raw: &str, max_bytes: usize) -> String {
    let mut counts = CleanCounts::default();
    let cleaned = clean_text(raw, &mut counts);
    let flat: String = cleaned
        .chars()
        .map(|c| if c.is_control() || matches!(c, '\n' | '\t') { ' ' } else { c })
        .collect();
    truncate_utf8(flat.trim(), max_bytes).to_owned()
}

fn parse_rgb_hex(s: &str) -> Option<u32> {
    let hex = s.trim().trim_start_matches('#');
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok().map(|rgb| 0xFF00_0000 | rgb))
        .flatten()
}

fn parse_finite_f64(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn palette_color(idx: usize) -> u32 {
    PALETTE.get(idx % PALETTE.len()).copied().unwrap_or(0xFF0B_6B63)
}

fn font_of(size: f64, bold: bool) -> Font {
    Font { size: f32_of(size), bold, ..Font::default() }
}

/// Reads at most [`MAX_CHARTS`] charts referenced by `sheet_part`.
pub(super) fn read_sheet_charts(pkg: &mut Package<'_>, sheet_part: &str) -> Vec<SheetChart> {
    let Ok(drawings) = pkg.rel_targets(sheet_part, "drawing") else { return Vec::new() };
    let limits = bounded_xml_limits(pkg.limits());
    let mut out = Vec::new();
    for drawing_part in drawings {
        if out.len() >= MAX_CHARTS {
            break;
        }
        let Some(drawing_xml) = read_bounded_xml(pkg, &drawing_part) else { continue };
        for (bounds, rid) in parse_drawing_anchors(&drawing_xml, limits, MAX_CHARTS - out.len()) {
            if out.len() >= MAX_CHARTS {
                break;
            }
            let Ok(Some((chart_part, false))) = pkg.rel_by_id(&drawing_part, &rid) else {
                continue;
            };
            let Some(chart_xml) = read_bounded_xml(pkg, &chart_part) else { continue };
            if let Some(chart) = parse_chart_xml(&chart_xml, limits, bounds) {
                out.push(chart);
            }
        }
    }
    out
}

fn extract_rel_id(tag: &StartTag<'_>) -> Option<String> {
    match attr_ns(tag, Some("r"), "id") {
        AttrLookup::Found(v) | AttrLookup::OtherPrefix(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

fn parse_drawing_anchors(
    xml_text: &str,
    limits: XmlLimits,
    max_out: usize,
) -> Vec<((u32, u32, u32, u32), String)> {
    let Ok(mut rd) = SecureXmlReader::new(xml_text, limits) else { return Vec::new() };
    let mut out = Vec::new();
    let (mut in_anchor, mut pos, mut field) = (false, 0u8, 0u8);
    let (mut c0, mut r0, mut c1, mut r1, mut has_to) = (0u32, 0u32, 0u32, 0u32, false);
    let (mut rid, mut buf) = (String::new(), String::new());
    while let Ok(Some(item)) = rd.next_item() {
        match &item.event {
            XmlEvent::Start(tag) => match local_name(tag) {
                "twoCellAnchor" | "oneCellAnchor" => {
                    in_anchor = true;
                    (pos, field, has_to, c0, r0, c1, r1) = (0, 0, false, 0, 0, 0, 0);
                    rid.clear();
                }
                "from" if in_anchor => pos = 1,
                "to" if in_anchor => (pos, has_to) = (2, true),
                "col" if pos != 0 => (field, buf) = (1, String::new()),
                "row" if pos != 0 => (field, buf) = (2, String::new()),
                "chart" if in_anchor && rid.is_empty() => {
                    rid = extract_rel_id(tag).unwrap_or_default();
                }
                _ => {}
            },
            XmlEvent::Empty(tag) if local_name(tag) == "chart" && in_anchor && rid.is_empty() => {
                rid = extract_rel_id(tag).unwrap_or_default();
            }
            XmlEvent::Text(_) | XmlEvent::CData(_) if field != 0 && buf.len() < 32 => {
                push_text(&item.event, &mut buf);
            }
            XmlEvent::End(name) => match local_of_name(name) {
                "col" if field == 1 => {
                    let v = buf.trim().parse::<u32>().unwrap_or(0).min(MAX_COLS - 1);
                    if pos == 1 {
                        c0 = v
                    } else {
                        c1 = v
                    }
                    field = 0;
                }
                "row" if field == 2 => {
                    let v = buf.trim().parse::<u32>().unwrap_or(0).min(MAX_ROWS - 1);
                    if pos == 1 {
                        r0 = v
                    } else {
                        r1 = v
                    }
                    field = 0;
                }
                "from" | "to" => (pos, field) = (0, 0),
                "twoCellAnchor" | "oneCellAnchor" => {
                    if in_anchor && !rid.is_empty() && out.len() < max_out {
                        let span = |base: u32, end: u32, d: u32, max: u32| {
                            if has_to { end.max(base) } else { base.saturating_add(d).min(max) }
                        };
                        let ec = span(c0, c1, DEFAULT_SPAN.0, MAX_COLS - 1);
                        let er = span(r0, r1, DEFAULT_SPAN.1, MAX_ROWS - 1);
                        out.push(((c0, r0, ec, er), std::mem::take(&mut rid)));
                        if out.len() >= max_out {
                            break;
                        }
                    }
                    (in_anchor, pos, field) = (false, 0, 0);
                }
                _ => {}
            },
            _ => {}
        }
    }
    out
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum SerSec {
    #[default]
    None,
    Tx,
    Cat,
    Val,
    XVal,
    SpPr,
}

#[derive(Default)]
struct SeriesBuilder {
    name_inline: String,
    name_pts: Vec<(Option<usize>, String)>,
    cat_pts: Vec<(Option<usize>, String)>,
    val_pts: Vec<(Option<usize>, String)>,
    x_pts: Vec<(Option<usize>, String)>,
    color: Option<u32>,
}

fn resolve_points(mut pts: Vec<(Option<usize>, String)>) -> Vec<String> {
    if pts.len() > 1 && pts.iter().any(|(i, _)| i.is_some()) {
        let mut idx: Vec<(usize, String)> =
            pts.drain(..).enumerate().map(|(p, (i, s))| (i.unwrap_or(p), s)).collect();
        idx.sort_by_key(|(i, _)| *i);
        idx.into_iter().take(MAX_POINTS).map(|(_, s)| s).collect()
    } else {
        pts.into_iter().take(MAX_POINTS).map(|(_, s)| s).collect()
    }
}

fn push_pt(dst: &mut Vec<(Option<usize>, String)>, idx: Option<usize>, val: String) {
    if dst.len() < MAX_POINTS {
        dst.push((idx, val));
    }
}

fn chart_kind_of(local: &str) -> Option<ChartKind> {
    match local {
        "barChart" | "bar3DChart" => Some(ChartKind::Bar),
        "lineChart" | "line3DChart" => Some(ChartKind::Line),
        "pieChart" | "pie3DChart" | "doughnutChart" => Some(ChartKind::Pie),
        "areaChart" | "area3DChart" => Some(ChartKind::Area),
        "scatterChart" => Some(ChartKind::Scatter),
        _ => None,
    }
}

#[derive(Default)]
struct ChartState {
    kind: Option<ChartKind>,
    title: String,
    cats: Vec<String>,
    series: Vec<ChartSeries>,
    stack: Vec<String>,
    title_depth: usize,
    chart_depth: usize,
    ser_depth: usize,
    ser_sec_depth: usize,
    skip_depth: Option<usize>,
    ser_sec: SerSec,
    in_pt: bool,
    pt_idx: Option<usize>,
    collect_v: bool,
    collect_t: bool,
    buf: String,
    cur_ser: Option<SeriesBuilder>,
}

impl ChartState {
    fn on_start(&mut self, tag: &StartTag<'_>, is_empty: bool) {
        let (local, depth) = (local_name(tag), self.stack.len() + 1);
        if !is_empty {
            self.stack.push(local.to_owned());
        }
        if let Some(k) = chart_kind_of(local) {
            self.kind.get_or_insert(k);
            if !is_empty {
                self.chart_depth = depth;
            }
            return;
        }
        if self.skip_depth.is_some() {
            return;
        }
        let blocked = self.stack.iter().any(|n| {
            matches!(n.as_str(), "plotArea" | "catAx" | "valAx" | "dateAx" | "serAx" | "legend")
        });
        if local == "title" && self.chart_depth == 0 && self.ser_depth == 0 && !blocked {
            if !is_empty {
                self.title_depth = depth;
            }
            return;
        }
        if self.title_depth != 0 && matches!(local, "t" | "v") && !is_empty {
            (self.collect_t, self.buf) = (true, String::new());
            return;
        }
        if self.ser_depth == 0 {
            if local == "ser" && !is_empty && self.series.len() < MAX_SERIES {
                (self.ser_depth, self.ser_sec) = (depth, SerSec::None);
                self.cur_ser = Some(SeriesBuilder::default());
            }
            return;
        }
        if matches!(local, "dPt" | "dLbls" | "marker" | "trendline" | "errBars") && !is_empty {
            self.skip_depth = Some(depth);
            return;
        }
        if self.ser_sec == SerSec::None && !is_empty {
            let sec = match local {
                "tx" => SerSec::Tx,
                "cat" => SerSec::Cat,
                "val" | "yVal" => SerSec::Val,
                "xVal" => SerSec::XVal,
                "spPr" => SerSec::SpPr,
                _ => SerSec::None,
            };
            if sec != SerSec::None {
                (self.ser_sec, self.ser_sec_depth) = (sec, depth);
                return;
            }
        }
        if self.ser_sec == SerSec::SpPr && local == "srgbClr" {
            if let Some(ser) = self.cur_ser.as_mut()
                && ser.color.is_none()
                && let Some(val) = attr(tag, "val")
            {
                ser.color = parse_rgb_hex(&val);
            }
        } else if self.ser_sec != SerSec::None && self.ser_sec != SerSec::SpPr && !is_empty {
            match local {
                "pt" => {
                    self.in_pt = true;
                    self.pt_idx = attr(tag, "idx").and_then(|v| v.trim().parse().ok());
                }
                "v" => (self.collect_v, self.buf) = (true, String::new()),
                "t" if self.ser_sec == SerSec::Tx => {
                    (self.collect_t, self.buf) = (true, String::new());
                }
                _ => {}
            }
        }
    }

    fn on_end(&mut self, name: &str) {
        let (local, depth) = (local_of_name(name), self.stack.len());
        self.stack.pop();
        if self.skip_depth == Some(depth) {
            self.skip_depth = None;
            return;
        }
        if self.skip_depth.is_some() {
            return;
        }
        if self.title_depth != 0 {
            if self.collect_t && matches!(local, "t" | "v") {
                if !self.buf.is_empty() && self.title.len() < MAX_LABEL.0 {
                    self.title.push_str(&self.buf);
                }
                (self.collect_t, self.buf) = (false, String::new());
            } else if local == "p" && !self.title.is_empty() && !self.title.ends_with(' ') {
                self.title.push(' ');
            }
            if depth == self.title_depth {
                self.title_depth = 0;
            }
            return;
        }
        if depth == self.chart_depth && self.chart_depth != 0 {
            self.chart_depth = 0;
        }
        if self.ser_depth == 0 {
            return;
        }
        if self.collect_v && local == "v" {
            self.collect_v = false;
            let text = std::mem::take(&mut self.buf);
            if let Some(ser) = self.cur_ser.as_mut() {
                match self.ser_sec {
                    SerSec::Tx if self.in_pt => push_pt(&mut ser.name_pts, self.pt_idx, text),
                    SerSec::Tx if ser.name_inline.is_empty() => ser.name_inline = text,
                    SerSec::Cat => push_pt(&mut ser.cat_pts, self.pt_idx, text),
                    SerSec::Val => push_pt(&mut ser.val_pts, self.pt_idx, text),
                    SerSec::XVal => push_pt(&mut ser.x_pts, self.pt_idx, text),
                    _ => {}
                }
            }
        } else if self.collect_t && local == "t" && self.ser_sec == SerSec::Tx {
            self.collect_t = false;
            if let Some(ser) = self.cur_ser.as_mut()
                && ser.name_inline.len() < MAX_LABEL.1
            {
                ser.name_inline.push_str(&self.buf);
            }
            self.buf.clear();
        } else if local == "pt" && self.in_pt {
            (self.in_pt, self.pt_idx) = (false, None);
        }
        if self.ser_sec != SerSec::None && depth == self.ser_sec_depth {
            (self.ser_sec, self.ser_sec_depth) = (SerSec::None, 0);
        }
        if depth == self.ser_depth {
            self.ser_depth = 0;
            if let Some(sb) = self.cur_ser.take() {
                self.finish_series(sb);
            }
        }
    }

    fn finish_series(&mut self, sb: SeriesBuilder) {
        let name_raw = if !sb.name_pts.is_empty() {
            resolve_points(sb.name_pts).into_iter().next().unwrap_or_default()
        } else {
            sb.name_inline
        };
        if self.cats.is_empty() && !sb.cat_pts.is_empty() {
            self.cats = resolve_points(sb.cat_pts)
                .into_iter()
                .map(|c| clean_label(&c, MAX_LABEL.2))
                .collect();
        }
        let vals: Vec<f64> =
            resolve_points(sb.val_pts).into_iter().filter_map(|s| parse_finite_f64(&s)).collect();
        let x_vals: Vec<f64> =
            resolve_points(sb.x_pts).into_iter().filter_map(|s| parse_finite_f64(&s)).collect();
        if vals.is_empty() && x_vals.is_empty() {
            return;
        }
        let color = sb.color.unwrap_or_else(|| palette_color(self.series.len()));
        self.series.push(ChartSeries {
            name: clean_label(&name_raw, MAX_LABEL.1),
            vals,
            x_vals,
            color,
        });
    }
}

fn parse_chart_xml(
    xml_text: &str,
    limits: XmlLimits,
    (col0, row0, col1, row1): (u32, u32, u32, u32),
) -> Option<SheetChart> {
    let mut rd = SecureXmlReader::new(xml_text, limits).ok()?;
    let mut st = ChartState::default();
    while let Ok(Some(item)) = rd.next_item() {
        match &item.event {
            XmlEvent::Start(tag) => st.on_start(tag, false),
            XmlEvent::Empty(tag) => st.on_start(tag, true),
            XmlEvent::Text(_) | XmlEvent::CData(_)
                if (st.collect_v || st.collect_t) && st.buf.len() < 1024 =>
            {
                push_text(&item.event, &mut st.buf);
            }
            XmlEvent::End(name) => st.on_end(name),
            _ => {}
        }
    }
    let kind = st.kind?;
    if st.series.is_empty() {
        return None;
    }
    Some(SheetChart {
        kind,
        title: clean_label(&st.title, MAX_LABEL.0),
        cats: st.cats,
        series: st.series,
        col0,
        row0,
        col1,
        row1,
    })
}

fn finite_all(vs: &[f64]) -> bool {
    vs.iter().all(|v| v.is_finite())
}

struct Painter<'a> {
    prims: &'a mut Vec<Prim>,
    truncated: &'a mut bool,
}

impl Painter<'_> {
    fn push(&mut self, p: Prim) {
        if self.prims.len() >= MAX_PRIMS {
            *self.truncated = true;
        } else {
            self.prims.push(p);
        }
    }

    fn path(&mut self, ops: Vec<f32>, fill: u32, stroke: u32, width: f32) {
        if !ops.is_empty()
            && ops.len() <= MAX_PATH_NUMBERS
            && width.is_finite()
            && ops.iter().all(|v| v.is_finite())
        {
            self.push(Prim::Path { ops, fill, stroke, width, even_odd: false });
        }
    }

    fn rect(&mut self, r: [f64; 4], fill: u32, stroke: u32, width: f32) {
        let [x0, y0, x1, y1] = r;
        if !finite_all(&r) {
            return;
        }
        let (a, b, c, d) = (f32_of(x0), f32_of(y0), f32_of(x1), f32_of(y1));
        let ops = vec![op::MOVE, a, b, op::LINE, c, b, op::LINE, c, d, op::LINE, a, d, op::CLOSE];
        self.path(ops, fill, stroke, width);
    }

    fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, stroke: u32, width: f32) {
        if !finite_all(&[x0, y0, x1, y1]) {
            return;
        }
        let ops = vec![op::MOVE, f32_of(x0), f32_of(y0), op::LINE, f32_of(x1), f32_of(y1)];
        self.path(ops, 0, stroke, width);
    }

    fn poly(&mut self, pts: &[(f64, f64)], fill: u32, stroke: u32, width: f32, close: bool) {
        let Some(&(sx, sy)) = pts.first() else { return };
        if (close && pts.len() < 3) || !finite_all(&[sx, sy]) {
            return;
        }
        let cap = (pts.len() * 3 + usize::from(close)).min(MAX_PATH_NUMBERS);
        let mut ops = Vec::with_capacity(cap);
        ops.extend([op::MOVE, f32_of(sx), f32_of(sy)]);
        for &(px, py) in pts.iter().skip(1) {
            if !finite_all(&[px, py]) || ops.len() + 4 > MAX_PATH_NUMBERS {
                break;
            }
            ops.extend([op::LINE, f32_of(px), f32_of(py)]);
        }
        if close {
            ops.push(op::CLOSE);
        }
        self.path(ops, fill, stroke, width);
    }

    fn dot(&mut self, cx: f64, cy: f64, r: f64, fill: u32) {
        if !finite_all(&[cx, cy, r]) || r <= 0.0 {
            return;
        }
        #[allow(clippy::cast_precision_loss)]
        let pts: Vec<(f64, f64)> = (0..10usize)
            .map(|i| {
                let a = TAU * (i as f64) / 10.0;
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        self.poly(&pts, fill, CARD_BG, 0.5, true);
    }

    fn text(&mut self, tx: f64, base: f64, size: f64, color: u32, bold: bool, s: &str) {
        if s.is_empty() || !finite_all(&[tx, base, size]) {
            return;
        }
        let width = text::width(s, &font_of(size, bold));
        let st = if bold { style::BOLD } else { 0 };
        self.push(Prim::Text {
            x: f32_of(tx),
            y: f32_of(base),
            size: f32_of(size),
            angle: 0.0,
            width,
            style: st,
            color,
            text: s.to_owned(),
        });
    }
}

fn fit_text(raw: &str, max_w: f64, size: f64, bold: bool) -> String {
    if max_w <= 4.0 || raw.is_empty() {
        return String::new();
    }
    let font = font_of(size, bold);
    if f64::from(text::width(raw, &font)) <= max_w {
        return raw.to_owned();
    }
    let mut out = String::new();
    for ch in raw.chars() {
        out.push(ch);
        if f64::from(text::width(&out, &font)) > max_w {
            out.pop();
            break;
        }
    }
    out
}

fn format_tick(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let av = v.abs();
    if av >= 1_000_000.0 {
        format!("{:.1}M", v / 1_000_000.0)
    } else if av >= 10_000.0 {
        format!("{:.0}k", v / 1_000.0)
    } else if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v.round())
    } else {
        format!("{v:.1}")
    }
}

fn range_of(series: &[ChartSeries], is_x: bool, include_zero: bool) -> (f64, f64) {
    let mut lo = if include_zero { 0.0 } else { f64::INFINITY };
    let mut hi = if include_zero { 0.0 } else { f64::NEG_INFINITY };
    for s in series {
        if is_x && s.x_vals.is_empty() {
            #[allow(clippy::cast_precision_loss)]
            (0..s.vals.len()).for_each(|i| {
                lo = lo.min(i as f64);
                hi = hi.max(i as f64);
            });
        } else {
            for &v in if is_x { &s.x_vals } else { &s.vals } {
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        (0.0, 1.0)
    } else if (hi - lo).abs() < 1e-9 && include_zero && hi >= 0.0 {
        (0.0, if hi == 0.0 { 1.0 } else { hi * 1.2 })
    } else if (hi - lo).abs() < 1e-9 {
        (lo - 1.0, hi + 1.0)
    } else {
        (lo, hi)
    }
}

fn legend_items(chart: &SheetChart) -> Vec<(u32, String)> {
    if chart.kind == ChartKind::Pie {
        let Some(s) = chart.series.first() else { return Vec::new() };
        return (0..s.vals.len().min(MAX_SERIES))
            .map(|i| {
                let lbl = chart
                    .cats
                    .get(i)
                    .filter(|c| !c.is_empty())
                    .cloned()
                    .unwrap_or_else(|| format!("{}", i + 1));
                (palette_color(i), lbl)
            })
            .collect();
    }
    if chart.series.len() <= 1 {
        return Vec::new();
    }
    chart
        .series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let lbl = if s.name.is_empty() { format!("Series {}", i + 1) } else { s.name.clone() };
            (s.color, lbl)
        })
        .collect()
}

/// Paints `chart` inside rectangle `(x, y, w, h)` in page points.
pub(super) fn paint_chart(
    chart: &SheetChart,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    prims: &mut Vec<Prim>,
    truncated: &mut bool,
) {
    if !finite_all(&[x, y, w, h]) || w < 16.0 || h < 16.0 || chart.series.is_empty() {
        return;
    }
    let mut p = Painter { prims, truncated };
    p.push(Prim::Save);
    p.push(Prim::Clip { x: f32_of(x), y: f32_of(y), w: f32_of(w), h: f32_of(h) });
    p.rect([x, y, x + w, y + h], CARD_BG, CARD_BORDER, 0.75);

    let pad = (w.min(h) * 0.05).clamp(6.0, 12.0);
    let (mut top, mut bottom) = (y + pad, y + h - pad);
    if !chart.title.is_empty() && h >= 44.0 {
        let sz = (h * 0.075).clamp(7.0, 11.5);
        let fitted = fit_text(&chart.title, w - 2.0 * pad, sz, true);
        let tw = f64::from(text::width(&fitted, &font_of(sz, true)));
        p.text(x + (w - tw) / 2.0, top + sz, sz, TEXT_DARK, true, &fitted);
        top += sz * 1.45;
    }
    let legend = legend_items(chart);
    if !legend.is_empty() && h >= 72.0 {
        let sz = (h * 0.045).clamp(6.0, 8.5);
        let (ly, font, mut cx, max_x) = (bottom - sz, font_of(sz, false), x + pad, x + w - pad);
        for (color, lbl) in &legend {
            let short = fit_text(lbl, 84.0, sz, false);
            let need = sz + 3.0 + f64::from(text::width(&short, &font)) + 10.0;
            if cx + need - 10.0 > max_x && cx > x + pad {
                break;
            }
            p.rect([cx, ly + 1.0, cx + sz - 1.0, ly + sz], *color, 0, 0.0);
            p.text(cx + sz + 3.0, ly + sz - 0.5, sz, TEXT_MUTED, false, &short);
            cx += need;
        }
        bottom -= sz * 1.65;
    }
    let (plot_w, plot_h) = (w - 2.0 * pad, bottom - top);
    if plot_w >= 8.0 && plot_h >= 8.0 {
        if chart.kind == ChartKind::Pie {
            paint_pie(&mut p, chart, x + pad, top, plot_w, plot_h);
        } else {
            paint_cartesian(&mut p, chart, x + pad, top, plot_w, plot_h);
        }
    }
    p.push(Prim::Restore);
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
fn paint_pie(p: &mut Painter<'_>, chart: &SheetChart, x: f64, y: f64, w: f64, h: f64) {
    let Some(ser) = chart.series.first() else { return };
    let total: f64 = ser.vals.iter().copied().filter(|v| v.is_finite() && *v > 0.0).sum();
    if !total.is_finite() || total <= 0.0 {
        return;
    }
    let (cx, cy, r) = (x + w / 2.0, y + h / 2.0, w.min(h) * 0.44);
    let mut angle = -FRAC_PI_2;
    for (i, &v) in ser.vals.iter().enumerate() {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        let sweep = TAU * (v / total);
        let segs = ((sweep / (TAU / 48.0)).ceil().clamp(3.0, 64.0)) as usize;
        let mut pts = Vec::with_capacity(segs + 2);
        pts.push((cx, cy));
        for s in 0..=segs {
            let a = angle + sweep * (s as f64) / (segs as f64);
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
        p.poly(&pts, palette_color(i), CARD_BG, 0.5, true);
        angle += sweep;
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
fn paint_cartesian(p: &mut Painter<'_>, chart: &SheetChart, x: f64, y: f64, w: f64, h: f64) {
    let show_y = w >= 88.0 && h >= 44.0;
    let show_x = chart.kind != ChartKind::Scatter && !chart.cats.is_empty() && h >= 52.0;
    let sz = (h * 0.055).clamp(5.5, 7.5);
    let (left_g, bot_g) = (if show_y { 30.0 } else { 4.0 }, if show_x { sz * 1.55 } else { 4.0 });
    let (px, py) = (x + left_g, y + 3.0);
    let (pw, ph) = ((w - left_g - 4.0).max(4.0), (h - bot_g - 3.0).max(4.0));
    let (y_min, y_max) =
        range_of(&chart.series, false, matches!(chart.kind, ChartKind::Bar | ChartKind::Area));
    let y_of = |v: f64| py + ph - ((v - y_min) / (y_max - y_min).max(1e-9)) * ph;
    let tick_font = font_of(sz, false);
    for t in 0..=4usize {
        let val = y_min + (t as f64 / 4.0) * (y_max - y_min);
        let gy = y_of(val);
        p.line(px, gy, px + pw, gy, if t == 0 { AXIS_COLOR } else { GRID_COLOR }, 0.5);
        if show_y && matches!(t, 0 | 2 | 4) {
            let lbl = fit_text(&format_tick(val), left_g - 4.0, sz, false);
            let lw = f64::from(text::width(&lbl, &tick_font));
            p.text(px - 3.0 - lw, gy + sz * 0.35, sz, TEXT_MUTED, false, &lbl);
        }
    }
    p.line(px, py, px, py + ph, AXIS_COLOR, 0.75);
    if y_min < 0.0 && y_max > 0.0 {
        p.line(px, y_of(0.0), px + pw, y_of(0.0), AXIS_COLOR, 0.75);
    }
    let n_max = chart.series.iter().map(|s| s.vals.len()).max().unwrap_or(0);
    let y0 = y_of(0.0);
    match chart.kind {
        ChartKind::Bar => {
            let gw = pw / n_max.max(1) as f64;
            let pg = gw * 0.16;
            let bw = ((gw - 2.0 * pg) / chart.series.len().max(1) as f64).max(1.0);
            for (si, ser) in chart.series.iter().enumerate() {
                for (ci, &v) in ser.vals.iter().enumerate().filter(|(_, v)| v.is_finite()) {
                    let x0 = px + ci as f64 * gw + pg + si as f64 * bw;
                    let (x1, y1) = (x0 + (bw - 0.5).max(0.75), y_of(v));
                    p.rect([x0, y0.min(y1), x1, y0.max(y1)], ser.color, 0, 0.0);
                }
            }
        }
        ChartKind::Line | ChartKind::Area => {
            for ser in &chart.series {
                let x_at = |i: usize| {
                    if n_max <= 1 {
                        px + pw / 2.0
                    } else {
                        px + (i as f64 / (n_max - 1) as f64) * pw
                    }
                };
                let pts: Vec<(f64, f64)> = ser
                    .vals
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.is_finite())
                    .map(|(i, &v)| (x_at(i), y_of(v)))
                    .collect();
                if chart.kind == ChartKind::Area
                    && let (Some(&(fx, _)), Some(&(lx, _))) = (pts.first(), pts.last())
                    && pts.len() >= 2
                {
                    let mut poly = Vec::with_capacity(pts.len() + 2);
                    poly.push((fx, y0));
                    poly.extend_from_slice(&pts);
                    poly.push((lx, y0));
                    p.poly(&poly, 0x4000_0000 | (ser.color & 0x00FF_FFFF), 0, 0.0, true);
                }
                p.poly(&pts, 0, ser.color, 1.5, false);
                if chart.kind == ChartKind::Line && pts.len() <= 24 {
                    for &(dx, dy) in &pts {
                        p.dot(dx, dy, 2.0, ser.color);
                    }
                }
            }
        }
        ChartKind::Scatter => {
            let (x_min, x_max) = range_of(&chart.series, true, false);
            let x_span = (x_max - x_min).max(1e-9);
            for ser in &chart.series {
                for (i, &yv) in ser.vals.iter().enumerate() {
                    let xv = ser.x_vals.get(i).copied().unwrap_or(i as f64);
                    if xv.is_finite() && yv.is_finite() {
                        p.dot(px + ((xv - x_min) / x_span) * pw, y_of(yv), 2.2, ser.color);
                    }
                }
            }
        }
        ChartKind::Pie => {}
    }
    if show_x {
        let n_cats = chart.cats.len().min(MAX_POINTS);
        let max_lbls = ((pw / 32.0).floor().max(1.0) as usize).min(12).min(n_cats);
        let step = n_cats.div_ceil(max_lbls).max(1);
        let slot_w = pw / n_cats.max(1) as f64;
        for i in (0..n_cats).step_by(step) {
            let Some(cat) = chart.cats.get(i) else { continue };
            let lbl = fit_text(cat, slot_w * step as f64 - 2.0, sz, false);
            let lw = f64::from(text::width(&lbl, &tick_font));
            let tx = px + (i as f64 + 0.5) * slot_w - lw / 2.0;
            p.text(tx, py + ph + sz * 1.15, sz, TEXT_MUTED, false, &lbl);
        }
    }
}
