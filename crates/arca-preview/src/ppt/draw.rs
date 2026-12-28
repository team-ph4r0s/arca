//! Escher (`OfficeArt`) vector slide renderer for legacy PowerPoint (`.ppt`) presentations.
//!
//! Draws slide geometry directly from `PPDrawing` containers (`DgContainer` -> `SpgrContainer` ->
//! `SpContainer`) with group transforms, anchors, flip flags, rotation, solid fills, strokes,
//! dash patterns (`Prim::PathEx`), basic preset geometries, picture placeholders (`Prim::Image`
//! with 1-based `pib` matching `crate::picture::picture`), and wrapped formatted text boxes.

#![allow(
    clippy::cast_possible_truncation,
    reason = "slide geometry is computed in f64 and emitted as clamped f32 points"
)]

use arca_container::cfb::CompoundFile;

use super::records::{
    BlipMeta, DEFAULT_SCHEME, DrawShape, ESC_DG_CONTAINER, ESC_SP_CONTAINER, ESC_SPGR_CONTAINER,
    MAX_DEPTH, MAX_RECORDS, OptProps, RT_MAIN_MASTER, RT_PP_DRAWING, Rec, Recs,
    collect_picture_blips, document_slide_size, open_document_stream, parse_draw_shape,
    plan_from_edits, plan_from_scan, read_color_scheme, read_document, resolve_doc,
};
use super::text::{Item, TextItem, document_code_page, read_items, set_byte_text_page};
use crate::model::IMAGE_NONE;
use crate::page::{MAX_PATH_NUMBERS, MAX_PRIMS, PageModel, Prim, cap, join, op, style as pstyle};
use crate::sink::{CleanCounts, clean_text};
use crate::slide_draw::{RunStyle, text_width};
use crate::{PreviewError, PreviewPolicy};

const DEFAULT_W: f64 = 720.0;
const DEFAULT_H: f64 = 540.0;
const MIN_SIDE: f64 = 1.0;
const MAX_SIDE: f64 = 5_000.0;
const MAX_COORD: f64 = 1.0e6;
const MAX_SHAPES: usize = 20_000;
const MAX_PAGE_NUMBERS: usize = 4_000_000;
const MAX_TEXT_CHARS: usize = 1 << 20;
const MAX_LINES: usize = 4_000;
const MASTER_PER_PT: f64 = 8.0; // 576 master units/in ÷ 72 pt/in
const BEZIER_CIRCLE: f64 = 0.552_284_749_8;

const FLAG_GROUP: u32 = 0x0001;
const FLAG_DELETED: u32 = 0x0008;
const FLAG_FLIP_H: u32 = 0x0040;
const FLAG_FLIP_V: u32 = 0x0080;
const FLAG_BACKGROUND: u32 = 0x0400;

const SPT_ROUND_RECT: u16 = 2;
const SPT_ELLIPSE: u16 = 3;
const SPT_DIAMOND: u16 = 4;
const SPT_ISOSCELES_TRIANGLE: u16 = 5;
const SPT_RIGHT_TRIANGLE: u16 = 6;
const SPT_RIGHT_ARROW: u16 = 13;
const SPT_LINE: u16 = 20;
const SPT_STRAIGHT_CONNECTOR_1: u16 = 32;
const SPT_PICTURE_FRAME: u16 = 75;
const SPT_TEXT_BOX: u16 = 202;

fn fin(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-MAX_COORD, MAX_COORD) } else { 0.0 }
}

fn f32c(v: f64) -> f32 {
    fin(v) as f32
}

fn fade(color: u32, k: f64) -> u32 {
    if k >= 1.0 || color >> 24 == 0 {
        return color;
    }
    #[allow(clippy::cast_sign_loss)]
    let a = (f64::from(color >> 24) * k.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u32;
    (a << 24) | (color & 0x00FF_FFFF)
}

#[derive(Debug, Clone, Copy)]
struct Mat {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Mat {
    const fn scale(sx: f64, sy: f64) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, e: 0.0, f: 0.0 }
    }
    const fn translate(tx: f64, ty: f64) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: tx, f: ty }
    }
    fn rotate(rad: f64) -> Self {
        let (s, c) = rad.sin_cos();
        Self { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }
    fn then(self, o: Self) -> Self {
        Self {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
            e: self.e * o.a + self.f * o.c + o.e,
            f: self.e * o.b + self.f * o.d + o.f,
        }
    }
    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (fin(x * self.a + y * self.c + self.e), fin(x * self.b + y * self.d + self.f))
    }
    fn text_angle(self) -> f64 {
        let ang = (-self.c).atan2(self.d);
        if ang.is_finite() { ang } else { 0.0 }
    }
    fn axis_scales(self) -> (f64, f64) {
        (fin(self.a.hypot(self.b)).max(0.01), fin(self.c.hypot(self.d)).max(0.01))
    }
}

#[derive(Debug, Clone, Copy)]
enum Seg {
    M(f64, f64),
    L(f64, f64),
    C(f64, f64, f64, f64, f64, f64),
    Z,
}

/// Resolves an `OfficeArtCOLORREF` (`OPT` properties) using the slide color scheme.
fn resolve_opt_color(raw: u32, scheme: &[u32; 8], opacity: f64) -> Option<u32> {
    let flag = (raw >> 24) & 0xFF;
    if flag & 0x10 != 0 {
        return None;
    }
    let rgb = if flag & 0x08 != 0 {
        *scheme.get(usize::try_from(raw & 0xFF).ok()?)?
    } else {
        ((raw & 0xFF) << 16) | (raw & 0xFF00) | ((raw >> 16) & 0xFF)
    };
    #[allow(clippy::cast_sign_loss)]
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u32;
    Some((a << 24) | (rgb & 0x00FF_FFFF))
}

/// Resolves a PowerPoint `ColorIndexStruct` (`RT_STYLE_TEXT` runs) using the slide color scheme.
fn resolve_text_color(raw: u32, scheme: &[u32; 8], fallback: u32) -> u32 {
    let idx = (raw >> 24) & 0xFF;
    let rgb = if idx == 0xFE {
        ((raw & 0xFF) << 16) | (raw & 0xFF00) | ((raw >> 16) & 0xFF)
    } else if let Some(&c) = usize::try_from(idx).ok().and_then(|i| scheme.get(i)) {
        c
    } else {
        return fallback;
    };
    0xFF00_0000 | (rgb & 0x00FF_FFFF)
}

fn dash_pattern(code: u32, width: f64) -> Vec<f32> {
    let w = width.max(0.75);
    let mul = |xs: &[f64]| xs.iter().map(|&k| f32c((k * w).max(0.5))).collect();
    match code {
        1 => mul(&[3.0, 1.0]),
        2 => mul(&[1.0, 1.0]),
        3 => mul(&[3.0, 1.0, 1.0, 1.0]),
        4 => mul(&[3.0, 1.0, 1.0, 1.0, 1.0, 1.0]),
        5 => mul(&[1.0, 2.0]),
        6 => mul(&[4.0, 3.0]),
        7 => mul(&[8.0, 3.0]),
        8 => mul(&[4.0, 3.0, 1.0, 3.0]),
        9 => mul(&[8.0, 3.0, 1.0, 3.0]),
        10 => mul(&[8.0, 3.0, 1.0, 3.0, 1.0, 3.0]),
        _ => Vec::new(),
    }
}

fn shape_geometry(kind: u16, w: f64, h: f64) -> (Vec<Seg>, bool) {
    let (cx, cy) = (w * 0.5, h * 0.5);
    match kind {
        SPT_LINE | SPT_STRAIGHT_CONNECTOR_1 => (vec![Seg::M(0.0, 0.0), Seg::L(w, h)], false),
        SPT_ROUND_RECT => {
            let r = (w.min(h) * 0.15).max(0.0);
            let k = r * BEZIER_CIRCLE;
            (
                vec![
                    Seg::M(r, 0.0),
                    Seg::L(w - r, 0.0),
                    Seg::C(w - r + k, 0.0, w, r - k, w, r),
                    Seg::L(w, h - r),
                    Seg::C(w, h - r + k, w - r + k, h, w - r, h),
                    Seg::L(r, h),
                    Seg::C(r - k, h, 0.0, h - r + k, 0.0, h - r),
                    Seg::L(0.0, r),
                    Seg::C(0.0, r - k, r - k, 0.0, r, 0.0),
                    Seg::Z,
                ],
                true,
            )
        }
        SPT_ELLIPSE => {
            let (kx, ky) = (cx * BEZIER_CIRCLE, cy * BEZIER_CIRCLE);
            (
                vec![
                    Seg::M(cx, 0.0),
                    Seg::C(cx + kx, 0.0, w, cy - ky, w, cy),
                    Seg::C(w, cy + ky, cx + kx, h, cx, h),
                    Seg::C(cx - kx, h, 0.0, cy + ky, 0.0, cy),
                    Seg::C(0.0, cy - ky, cx - kx, 0.0, cx, 0.0),
                    Seg::Z,
                ],
                true,
            )
        }
        SPT_DIAMOND => {
            (vec![Seg::M(cx, 0.0), Seg::L(w, cy), Seg::L(cx, h), Seg::L(0.0, cy), Seg::Z], true)
        }
        SPT_ISOSCELES_TRIANGLE => {
            (vec![Seg::M(cx, 0.0), Seg::L(w, h), Seg::L(0.0, h), Seg::Z], true)
        }
        SPT_RIGHT_TRIANGLE => (vec![Seg::M(0.0, 0.0), Seg::L(w, h), Seg::L(0.0, h), Seg::Z], true),
        SPT_RIGHT_ARROW => (
            vec![
                Seg::M(0.0, h * 0.25),
                Seg::L(w * 0.6, h * 0.25),
                Seg::L(w * 0.6, 0.0),
                Seg::L(w, cy),
                Seg::L(w * 0.6, h),
                Seg::L(w * 0.6, h * 0.75),
                Seg::L(0.0, h * 0.75),
                Seg::Z,
            ],
            true,
        ),
        _ => (vec![Seg::M(0.0, 0.0), Seg::L(w, 0.0), Seg::L(w, h), Seg::L(0.0, h), Seg::Z], true),
    }
}

type StyledLine = (u16, Vec<(String, RunStyle, f64)>, f64);

struct Renderer<'a> {
    prims: Vec<Prim>,
    truncated: bool,
    approximate: bool,
    numbers: usize,
    shapes_left: usize,
    chars_left: usize,
    budget: usize,
    opacity: f64,
    fallback_y: f64,
    page_w: f64,
    page_h: f64,
    scheme: [u32; 8],
    outline: &'a [Item],
    blips: &'a [BlipMeta],
    reveal_hidden: bool,
}

impl<'a> Renderer<'a> {
    fn new(
        page_w: f64,
        page_h: f64,
        scheme: [u32; 8],
        outline: &'a [Item],
        blips: &'a [BlipMeta],
        reveal_hidden: bool,
    ) -> Self {
        Self {
            prims: Vec::new(),
            truncated: false,
            approximate: true,
            numbers: 0,
            shapes_left: MAX_SHAPES,
            chars_left: MAX_TEXT_CHARS,
            budget: MAX_RECORDS,
            opacity: 1.0,
            fallback_y: 36.0,
            page_w,
            page_h,
            scheme,
            outline,
            blips,
            reveal_hidden,
        }
    }

    fn push(&mut self, p: Prim) {
        if self.prims.len() >= MAX_PRIMS {
            self.truncated = true;
        } else {
            self.prims.push(p);
        }
    }

    fn take_shape(&mut self) -> bool {
        if self.shapes_left == 0 {
            self.truncated = true;
            return false;
        }
        self.shapes_left -= 1;
        true
    }

    fn take_chars(&mut self, n: usize) -> bool {
        if self.chars_left < n {
            self.chars_left = 0;
            self.truncated = true;
            return false;
        }
        self.chars_left -= n;
        true
    }

    fn paint_path(
        &mut self,
        segs: &[Seg],
        m: Mat,
        fill: u32,
        stroke: u32,
        width: f64,
        dash: &[f32],
    ) {
        let (fill, stroke) = (fade(fill, self.opacity), fade(stroke, self.opacity));
        if fill >> 24 == 0 && stroke >> 24 == 0 {
            return;
        }
        let mut ops = Vec::with_capacity(segs.len().min(64).saturating_mul(4));
        for &seg in segs {
            let need = match seg {
                Seg::M(..) | Seg::L(..) => 3,
                Seg::C(..) => 7,
                Seg::Z => 1,
            };
            if ops.len().saturating_add(need) > MAX_PATH_NUMBERS
                || self.numbers.saturating_add(ops.len()).saturating_add(need) > MAX_PAGE_NUMBERS
            {
                self.truncated = true;
                break;
            }
            match seg {
                Seg::M(x, y) => {
                    let (px, py) = m.apply(x, y);
                    ops.extend([op::MOVE, f32c(px), f32c(py)]);
                }
                Seg::L(x, y) => {
                    let (px, py) = m.apply(x, y);
                    ops.extend([op::LINE, f32c(px), f32c(py)]);
                }
                Seg::C(x1, y1, x2, y2, x, y) => {
                    let ((a, b), (c, d), (e, f)) =
                        (m.apply(x1, y1), m.apply(x2, y2), m.apply(x, y));
                    ops.extend([op::CURVE, f32c(a), f32c(b), f32c(c), f32c(d), f32c(e), f32c(f)]);
                }
                Seg::Z => ops.push(op::CLOSE),
            }
        }
        if ops.is_empty() {
            return;
        }
        self.numbers = self.numbers.saturating_add(ops.len());
        let w = f32c(fin(width).clamp(0.0, 200.0));
        if !dash.is_empty() && stroke >> 24 != 0 {
            self.push(Prim::PathEx {
                ops,
                fill,
                stroke,
                width: w,
                even_odd: false,
                dash: dash.to_vec(),
                dash_offset: 0.0,
                cap: cap::BUTT,
                join: join::MITER,
                miter_limit: 4.0,
                gradient: None,
            });
        } else {
            self.push(Prim::Path { ops, fill, stroke, width: w, even_odd: false });
        }
    }

    fn draw_image(&mut self, m: Mat, w: f64, h: f64, pib: u32) {
        let (id, label) = if pib >= 1
            && let Some(meta) = usize::try_from(pib - 1).ok().and_then(|i| self.blips.get(i))
        {
            (pib, meta.media.to_owned())
        } else {
            (IMAGE_NONE, String::new())
        };
        let mat = [
            f32c(m.a * w),
            f32c(m.b * w),
            f32c(-m.c * h),
            f32c(-m.d * h),
            f32c(m.e + m.c * h),
            f32c(m.f + m.d * h),
        ];
        self.push(Prim::Image { m: mat, label, id });
    }

    fn draw_textbox(&mut self, tb: &Rec<'_>, opt: &OptProps, m: Mat, w_local: f64, h_local: f64) {
        let items = read_items(tb.children());
        let mut texts: Vec<&TextItem> = Vec::new();
        for item in &items {
            match item {
                Item::Text(t) => texts.push(t),
                Item::Ref(i) => {
                    if let Some(Item::Text(t)) = self.outline.get(*i) {
                        texts.push(t);
                    }
                }
            }
        }
        if texts.is_empty() {
            return;
        }
        let (sx, sy) = m.axis_scales();
        let (w_pt, h_pt) = ((w_local * sx).max(1.0), (h_local * sy).max(1.0));
        let il = opt.insets[0].unwrap_or(7.2).min(w_pt * 0.4);
        let it = opt.insets[1].unwrap_or(3.6).min(h_pt * 0.4);
        let ir = opt.insets[2].unwrap_or(7.2).min(w_pt * 0.4);
        let ib = opt.insets[3].unwrap_or(3.6).min(h_pt * 0.4);
        let max_w = (w_pt - il - ir).max(8.0);

        let mut lines: Vec<StyledLine> = Vec::new();
        let mut total_h = 0.0f64;
        for t in texts {
            let def_sz = match t.ty {
                0 | 6 => 32.0,
                5 => 24.0,
                1 => 18.0,
                _ => 14.0,
            };
            let cidx = if matches!(t.ty, 0 | 6) { 3 } else { 1 };
            let fallback =
                0xFF00_0000 | (DEFAULT_SCHEME.get(cidx).copied().unwrap_or(0) & 0x00FF_FFFF);
            let def_col =
                self.scheme.get(cidx).map_or(fallback, |&c| 0xFF00_0000 | (c & 0x00FF_FFFF));
            let (mut start, mut pf_idx) = (0usize, 0usize);
            let mut pf_end = t.pf.first().map_or(0, |r| r.count.max(1));
            while start <= t.units.len() && lines.len() < MAX_LINES {
                let end = t
                    .units
                    .get(start..)
                    .and_then(|rest| rest.iter().position(|&u| u == 0x0D))
                    .map_or(t.units.len(), |p| start.saturating_add(p));
                while pf_idx < t.pf.len() && start >= pf_end {
                    pf_idx += 1;
                    pf_end = pf_end.saturating_add(t.pf.get(pf_idx).map_or(0, |r| r.count.max(1)));
                }
                let align = t.pf.get(pf_idx).and_then(|p| p.align).unwrap_or(0);
                let spans = self.collect_para_spans(t, start, end, def_sz, def_col);
                start = end.saturating_add(1);
                for (segs, lh) in wrap_spans(&spans, max_w, MAX_LINES.saturating_sub(lines.len())) {
                    total_h += lh;
                    lines.push((align, segs, lh));
                }
            }
        }
        if lines.is_empty() {
            return;
        }
        let avail_h = (h_pt - it - ib).max(0.0);
        let mut cursor_y = match opt.anchor_text {
            1 | 4 => it + ((avail_h - total_h) * 0.5).max(0.0),
            2 | 5 => it + (avail_h - total_h).max(0.0),
            _ => it,
        };
        let angle = f32c(m.text_angle());
        for (align, segs, line_h) in lines {
            let line_w: f64 = segs.iter().map(|(_, _, sw)| *sw).sum();
            let mut cursor_x = match align {
                1 => il + ((max_w - line_w) * 0.5).max(0.0),
                2 => il + (max_w - line_w).max(0.0),
                _ => il,
            };
            let baseline_pt = cursor_y + line_h * 0.80;
            for (text, st, sw) in segs {
                if !self.take_chars(text.len()) {
                    return;
                }
                let (px, py) = m.apply(
                    (cursor_x / sx).clamp(-MAX_COORD, MAX_COORD),
                    (baseline_pt / sy).clamp(-MAX_COORD, MAX_COORD),
                );
                let bits =
                    (u8::from(st.bold) * pstyle::BOLD) | (u8::from(st.italic) * pstyle::ITALIC);
                self.push(Prim::Text {
                    x: f32c(px),
                    y: f32c(py),
                    size: f32c(st.size.clamp(1.0, 400.0)),
                    angle,
                    width: f32c(sw),
                    style: bits,
                    color: fade(st.color, self.opacity),
                    text,
                });
                cursor_x += sw;
            }
            cursor_y += line_h;
        }
    }

    fn collect_para_spans(
        &self,
        t: &TextItem,
        start: usize,
        end: usize,
        default_size: f64,
        default_color: u32,
    ) -> Vec<(String, RunStyle)> {
        let mut cuts = vec![start, end];
        for r in t.cf.iter().skip(t.cf.partition_point(|r| r.end <= start)) {
            if r.end >= end {
                break;
            }
            cuts.push(r.end);
        }
        let f0 = t.fields.partition_point(|f| f.0 < start);
        let f1 = t.fields.partition_point(|f| f.0 < end);
        for &(p, _) in t.fields.get(f0..f1).unwrap_or_default() {
            cuts.extend([p, p.saturating_add(1)]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut out = Vec::new();
        for (&a, &z) in cuts.iter().zip(cuts.iter().skip(1)) {
            if a >= z || a < start || z > end {
                continue;
            }
            let raw = if let Ok(i) = t.fields.binary_search_by_key(&a, |f| f.0)
                && let Some((_, label)) = t.fields.get(i)
            {
                (*label).to_owned()
            } else {
                String::from_utf16_lossy(t.units.get(a..z).unwrap_or(&[])).replace('\u{B}', " ")
            };
            let mut counts = CleanCounts::default();
            let cleaned: String = clean_text(&raw, &mut counts)
                .chars()
                .map(|c| if matches!(c, '\n' | '\t') { ' ' } else { c })
                .collect();
            if cleaned.is_empty() {
                continue;
            }
            let mut st = RunStyle::plain(default_size, default_color);
            if let Some(cf) = t.cf.get(t.cf.partition_point(|r| r.end <= a)) {
                st.bold = cf.bold.unwrap_or(false);
                st.italic = cf.italic.unwrap_or(false);
                if let Some(sz) = cf.font_size_pt.filter(|&s| s > 0) {
                    st.size = f64::from(sz).clamp(1.0, 400.0);
                }
                if let Some(col) = cf.color_raw {
                    st.color = resolve_text_color(col, &self.scheme, default_color);
                }
            }
            out.push((cleaned, st));
        }
        out
    }

    fn draw_shape(&mut self, s: &DrawShape<'_>, parent_mat: Mat, is_root: bool) {
        if !self.take_shape() {
            return;
        }
        let deleted = s.flags & FLAG_DELETED != 0;
        let hidden = s.opt.hidden;
        if (deleted || hidden) && !self.reveal_hidden {
            return;
        }
        let (x, y, w, h, m_base) = match s.anchor {
            Some([l, t, rt, b]) => (
                f64::from(l.min(rt)),
                f64::from(t.min(b)),
                f64::from(rt.saturating_sub(l)).abs(),
                f64::from(b.saturating_sub(t)).abs(),
                parent_mat,
            ),
            None if is_root && s.textbox.is_some() => {
                let y0 = self.fallback_y;
                self.fallback_y = (y0 + 110.0).min((self.page_h - 80.0).max(36.0));
                (
                    36.0,
                    y0,
                    (self.page_w - 72.0).max(40.0),
                    (self.page_h - y0 - 36.0).clamp(40.0, 160.0),
                    Mat::scale(1.0, 1.0),
                )
            }
            None => return,
        };
        if w <= 0.0 && h <= 0.0 {
            return;
        }
        let is_line = matches!(s.kind, SPT_LINE | SPT_STRAIGHT_CONNECTOR_1);
        let flip_h = if s.flags & FLAG_FLIP_H != 0 { -1.0 } else { 1.0 };
        let flip_v = if s.flags & FLAG_FLIP_V != 0 { -1.0 } else { 1.0 };
        let shape_mat = Mat::translate(-w * 0.5, -h * 0.5)
            .then(Mat::scale(flip_h, flip_v))
            .then(Mat::rotate(s.opt.rotation_deg.to_radians()))
            .then(Mat::translate(x + w * 0.5, y + h * 0.5))
            .then(m_base);

        let prev_opacity = self.opacity;
        if deleted || hidden {
            self.opacity = 0.4;
        }
        if let Some(pib) = s.opt.pib {
            self.draw_image(shape_mat, w.max(1.0), h.max(1.0), pib);
        } else if s.kind == SPT_PICTURE_FRAME {
            self.draw_image(shape_mat, w.max(1.0), h.max(1.0), 0);
        } else {
            let (segs, fillable) = shape_geometry(s.kind, w, h);
            let has_fill = fillable && s.opt.filled.unwrap_or(fillable && s.kind != SPT_TEXT_BOX);
            if has_fill && s.opt.fill_type.unwrap_or(0) != 0 {
                self.approximate = true;
            }
            let fill = if has_fill {
                resolve_opt_color(
                    s.opt.fill_color.unwrap_or(0x0800_0004),
                    &self.scheme,
                    s.opt.fill_opacity,
                )
                .unwrap_or(0)
            } else {
                0
            };
            let has_stroke = s.opt.stroked.unwrap_or(is_line || s.kind != SPT_TEXT_BOX);
            let lw = s.opt.line_width_pt.unwrap_or(0.75);
            let stroke = if has_stroke && lw > 0.0 {
                resolve_opt_color(
                    s.opt.line_color.unwrap_or(0x0800_0001),
                    &self.scheme,
                    s.opt.line_opacity,
                )
                .unwrap_or(0)
            } else {
                0
            };
            self.paint_path(&segs, shape_mat, fill, stroke, lw, &dash_pattern(s.opt.line_dash, lw));
        }
        if let Some(ref tb) = s.textbox {
            self.draw_textbox(tb, &s.opt, shape_mat, w, h);
        }
        self.opacity = prev_opacity;
    }

    fn walk_spgr(&mut self, data: &[u8], depth: usize, parent_mat: Mat, is_root: bool) {
        if depth > MAX_DEPTH || self.truncated {
            return;
        }
        let (mut group_mat, mut first) = (parent_mat, true);
        for r in (Recs { buf: data, pos: 0 }) {
            if self.budget == 0 {
                self.truncated = true;
                return;
            }
            self.budget -= 1;
            if r.ver != 0xF {
                continue;
            }
            if r.typ == ESC_SP_CONTAINER {
                let ds = parse_draw_shape(&r);
                let is_group_head = first && ds.flags & FLAG_GROUP != 0;
                first = false;
                if is_group_head {
                    if let (Some(ch), Some(an)) = (ds.spgr, ds.anchor) {
                        let cw = f64::from(ch[2].saturating_sub(ch[0]));
                        let ch_h = f64::from(ch[3].saturating_sub(ch[1]));
                        if cw.abs() > 0.0 && ch_h.abs() > 0.0 {
                            let aw = f64::from(an[2].saturating_sub(an[0]));
                            let ah = f64::from(an[3].saturating_sub(an[1]));
                            group_mat = Mat::translate(-f64::from(ch[0]), -f64::from(ch[1]))
                                .then(Mat::scale(aw / cw, ah / ch_h))
                                .then(Mat::translate(f64::from(an[0]), f64::from(an[1])))
                                .then(parent_mat);
                        }
                    }
                    continue;
                }
                if ds.flags & FLAG_BACKGROUND == 0 {
                    self.draw_shape(&ds, group_mat, is_root);
                }
            } else if r.typ == ESC_SPGR_CONTAINER {
                first = false;
                self.walk_spgr(r.data, depth.saturating_add(1), group_mat, false);
            }
        }
    }
}

fn find_background_fill(slide: &Rec<'_>, master: Option<&Rec<'_>>, scheme: &[u32; 8]) -> u32 {
    let scan = |rec: &Rec<'_>| -> Option<u32> {
        let dg = rec
            .children()
            .find(|r| r.typ == RT_PP_DRAWING)?
            .children()
            .find(|r| r.typ == ESC_DG_CONTAINER)?;
        for c in dg.children().filter(|c| c.typ == ESC_SP_CONTAINER) {
            let ds = parse_draw_shape(&c);
            if ds.flags & FLAG_BACKGROUND != 0 || ds.opt.fill_color.is_some() {
                if ds.opt.filled == Some(false) {
                    return None;
                }
                return resolve_opt_color(
                    ds.opt.fill_color.unwrap_or(0x0800_0000),
                    scheme,
                    ds.opt.fill_opacity,
                );
            }
        }
        None
    };
    scan(slide).or_else(|| master.and_then(scan)).unwrap_or(0xFFFF_FFFF)
}

type WrappedLine = (Vec<(String, RunStyle, f64)>, f64);

fn wrap_spans(spans: &[(String, RunStyle)], max_w: f64, limit: usize) -> Vec<WrappedLine> {
    let mut lines: Vec<WrappedLine> = Vec::new();
    if limit == 0 || spans.is_empty() {
        return lines;
    }
    let (mut cur, mut cur_w, mut cur_h) = (Vec::new(), 0.0f64, 0.0f64);
    for (text, st) in spans {
        let line_h = (st.size * 1.25).max(8.0);
        for word in text.split_inclusive(' ') {
            if lines.len() >= limit {
                return lines;
            }
            let ww = text_width(word, st);
            if cur_w > 0.0 && cur_w + ww > max_w && !cur.is_empty() {
                lines.push((std::mem::take(&mut cur), cur_h.max(10.0)));
                cur_w = 0.0;
                cur_h = 0.0;
                if lines.len() >= limit {
                    return lines;
                }
            }
            let trimmed = if cur.is_empty() { word.trim_start() } else { word };
            if trimmed.is_empty() {
                continue;
            }
            let tw = text_width(trimmed, st);
            cur.push((trimmed.to_owned(), st.clone(), tw));
            cur_w += tw;
            cur_h = cur_h.max(line_h);
        }
    }
    if !cur.is_empty() {
        lines.push((cur, cur_h.max(10.0)));
    }
    lines
}

/// Renders slide `index` (from 0) of a legacy `.ppt` presentation from its Escher drawing records.
///
/// # Errors
/// [`PreviewError::Encrypted`] for password-protected decks; [`PreviewError::Malformed`] when the
/// container is invalid or `index` is out of range.
pub(crate) fn render_ppt_slide(
    data: &[u8],
    index: usize,
    policy: &PreviewPolicy,
) -> Result<PageModel, PreviewError> {
    let cf = CompoundFile::parse(data, policy.cfb)
        .map_err(|e| PreviewError::Malformed(format!("PowerPoint presentation: {e}")))?;
    let (stream, current_edit) = open_document_stream(&cf)?;
    let (edits, doc_rec) = resolve_doc(&stream, current_edit)?;
    set_byte_text_page(doc_rec.as_ref().map_or(1252, document_code_page));
    let info = doc_rec.as_ref().map(read_document).unwrap_or_default();
    let (page_w, page_h) = doc_rec
        .as_ref()
        .and_then(document_slide_size)
        .filter(|&(w, h)| (MIN_SIDE..=MAX_SIDE).contains(&w) && (MIN_SIDE..=MAX_SIDE).contains(&h))
        .unwrap_or((DEFAULT_W, DEFAULT_H));
    let mut plans = edits.as_ref().map_or_else(Vec::new, |e| plan_from_edits(&stream, e, &info));
    if plans.is_empty() {
        plans = plan_from_scan(&stream, &info);
    }
    let pages = plans.len();
    let Some(plan) = plans.get(index) else {
        return Err(PreviewError::Malformed("the document has no such page".into()));
    };
    let master = Recs { buf: &stream, pos: 0 }.take(MAX_RECORDS).find(|r| r.typ == RT_MAIN_MASTER);
    let scheme = read_color_scheme(&plan.slide)
        .or_else(|| master.as_ref().and_then(read_color_scheme))
        .unwrap_or(DEFAULT_SCHEME);
    let blips = collect_picture_blips(&cf);
    let mut r = Renderer::new(page_w, page_h, scheme, &plan.outline, &blips, policy.reveal_hidden);
    let bg = find_background_fill(&plan.slide, master.as_ref(), &scheme);
    let bg_segs = [
        Seg::M(0.0, 0.0),
        Seg::L(page_w, 0.0),
        Seg::L(page_w, page_h),
        Seg::L(0.0, page_h),
        Seg::Z,
    ];
    r.paint_path(&bg_segs, Mat::translate(0.0, 0.0), bg, 0, 0.0, &[]);
    if let Some(pp) = plan.slide.children().find(|rec| rec.typ == RT_PP_DRAWING)
        && let Some(dg) = pp.children().find(|rec| rec.typ == ESC_DG_CONTAINER)
    {
        let root_mat = Mat::scale(1.0 / MASTER_PER_PT, 1.0 / MASTER_PER_PT);
        for child in dg.children().filter(|c| c.typ == ESC_SPGR_CONTAINER) {
            r.walk_spgr(child.data, 0, root_mat, true);
        }
    }
    Ok(PageModel {
        width: f32c(page_w),
        height: f32c(page_h),
        index: u32::try_from(index).unwrap_or(u32::MAX),
        pages: u32::try_from(pages).unwrap_or(u32::MAX),
        prims: r.prims,
        truncated: r.truncated,
        approximate: r.approximate,
    })
}
