//! Safe vector SVG renderer ([`PageModel`]) and reading-view extractor.
//!
//! Uses [`crate::xml::drive`], so `DOCTYPE` declarations, external entities,
//! undefined entity references and oversized documents are rejected before any
//! shape or text is emitted. External resources, scripts, filters and embedded
//! rasters are never fetched or decoded; unsupported SVG features set
//! [`PageModel::approximate`].

use core::f32::consts::{FRAC_PI_2, PI, TAU};

use arca_container::xml::decode_xml_bytes;

use crate::model::{IMAGE_NONE, ImageInfo, ParaStyle, SectionKind};
use crate::page::{MAX_PATH_NUMBERS, MAX_PRIMS, PageModel, Prim, op, style as tstyle};
use crate::sink::{ParaBuilder, Sink};
use crate::xml::{self, Flow, Handler, Tag, XmlError};
use crate::{PreviewError, PreviewPolicy};

/// Cubic Bezier approximation constant for a quarter circle: `4 * (sqrt(2) - 1) / 3`.
const KAPPA: f32 = 0.552_284_8;
/// Default SVG viewport width in CSS pixels when omitted.
const DEFAULT_W_PX: f32 = 800.0;
/// Default SVG viewport height in CSS pixels when omitted.
const DEFAULT_H_PX: f32 = 600.0;
/// CSS pixel to point conversion (`72 pt / 96 px`).
const PX_TO_PT: f32 = 0.75;
/// Minimum clamped page dimension in points.
const MIN_PAGE_PT: f32 = 1.0;
/// Maximum clamped page dimension in points.
const MAX_PAGE_PT: f32 = 14_400.0;
/// Default ink color for `currentColor` (`#1A1A1A`).
const DEFAULT_INK_RGB: u32 = 0x001A_1A1A;
/// Hard cap on path tokens processed per `<path>` element.
const MAX_PATH_TOKENS: usize = 200_000;
/// Hard cap on polygon/polyline points per element.
const MAX_POLY_POINTS: usize = 65_536;
/// Hard cap on text bytes collected inside one `<text>` element.
const MAX_TEXT_BYTES: usize = 16_384;
/// Hard cap on arcs produced by one elliptical arc command.
const MAX_ARC_SEGMENTS: usize = 8;

/// Returns the page count of an SVG document (always `1` for a valid SVG).
pub(crate) fn page_count(data: &[u8], policy: &PreviewPolicy) -> Result<u32, PreviewError> {
    if data.len() > policy.max_input_bytes {
        return Err(PreviewError::TooLarge(policy.max_input_bytes));
    }
    let text =
        decode_xml_bytes(data, &policy.xml).map_err(|e| PreviewError::Malformed(e.to_string()))?;
    let mut check = RootCheck { saw_root: false, is_svg: false };
    xml::drive(&text, &policy.xml, &mut check)
        .map_err(|e| PreviewError::Malformed(e.to_string()))?;
    if check.is_svg {
        Ok(1)
    } else {
        Err(PreviewError::Malformed("root element is not <svg>".to_owned()))
    }
}

struct RootCheck {
    saw_root: bool,
    is_svg: bool,
}

impl Handler for RootCheck {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        if !self.saw_root {
            self.saw_root = true;
            self.is_svg = tag.local().eq_ignore_ascii_case("svg");
            if !self.is_svg {
                return Flow::SkipChildren;
            }
        }
        Flow::Continue
    }
    fn end(&mut self, _local: &str) {}
    fn text(&mut self, _raw: &str, _cdata: bool) -> Result<(), XmlError> {
        Ok(())
    }
}

/// Renders page `index` (only `0` is valid) of an SVG document to a [`PageModel`].
pub(crate) fn render_page(
    data: &[u8],
    index: usize,
    policy: &PreviewPolicy,
) -> Result<PageModel, PreviewError> {
    if index != 0 {
        return Err(PreviewError::Malformed("SVG has only one page".to_owned()));
    }
    if data.len() > policy.max_input_bytes {
        return Err(PreviewError::TooLarge(policy.max_input_bytes));
    }
    let text =
        decode_xml_bytes(data, &policy.xml).map_err(|e| PreviewError::Malformed(e.to_string()))?;
    let mut renderer = Renderer::new();
    xml::drive(&text, &policy.xml, &mut renderer)
        .map_err(|e| PreviewError::Malformed(e.to_string()))?;
    if !renderer.is_svg {
        return Err(PreviewError::Malformed("root element is not <svg>".to_owned()));
    }
    if renderer.pushed_root_clip && !renderer.model.truncated {
        if renderer.model.prims.len() < MAX_PRIMS {
            renderer.model.prims.push(Prim::Restore);
        } else {
            renderer.model.truncated = true;
        }
    }
    Ok(renderer.model)
}

/// Extracts visible `<title>`, `<desc>` and `<text>` content from an SVG into
/// the reading view, plus a summary placeholder for vector graphics.
pub(crate) fn extract(data: &[u8], sink: &mut Sink<'_>) -> Result<(), PreviewError> {
    if data.len() > sink.policy.max_input_bytes {
        return Err(PreviewError::TooLarge(sink.policy.max_input_bytes));
    }
    let text = decode_xml_bytes(data, &sink.policy.xml)
        .map_err(|e| PreviewError::Malformed(e.to_string()))?;
    let mut ex = Extractor::new();
    xml::drive(&text, &sink.policy.xml, &mut ex)
        .map_err(|e| PreviewError::Malformed(e.to_string()))?;
    if !ex.is_svg {
        return Err(PreviewError::Malformed("root element is not <svg>".to_owned()));
    }
    let Some(sec) = sink.open_section(SectionKind::Page, "", false) else {
        return Ok(());
    };
    if let Some(title) = collapse_ws_opt(&ex.title) {
        let mut pb = ParaBuilder::new();
        pb.text(&title, 0, "");
        sink.para(sec, pb.take(ParaStyle::Title));
    }
    if let Some(desc) = collapse_ws_opt(&ex.desc) {
        let mut pb = ParaBuilder::new();
        pb.text(&desc, 0, "");
        sink.para(sec, pb.take(ParaStyle::Note));
    }
    for line in ex.texts {
        if let Some(cleaned) = collapse_ws_opt(&line) {
            let mut pb = ParaBuilder::new();
            pb.text(&cleaned, 0, "");
            sink.para(sec, pb.take(ParaStyle::Body));
        }
    }
    if ex.shapes > 0 || ex.has_media {
        let w = f32_to_u16(ex.width_pt.round());
        let h = f32_to_u16(ex.height_pt.round());
        let alt = format!("SVG {}x{} pt ({} shapes)", w, h, ex.shapes);
        sink.image(
            sec,
            ImageInfo {
                alt,
                media: "svg".to_owned(),
                bytes: u64::try_from(data.len()).unwrap_or(u64::MAX),
                external: false,
                id: IMAGE_NONE,
                width: w,
                height: h,
            },
        );
    }
    Ok(())
}

struct Extractor {
    saw_root: bool,
    is_svg: bool,
    width_pt: f32,
    height_pt: f32,
    title: String,
    desc: String,
    texts: Vec<String>,
    current_text: String,
    text_depth: usize,
    title_depth: usize,
    desc_depth: usize,
    skip_depth: usize,
    shapes: u64,
    has_media: bool,
}

impl Extractor {
    fn new() -> Self {
        Self {
            saw_root: false,
            is_svg: false,
            width_pt: DEFAULT_W_PX * PX_TO_PT,
            height_pt: DEFAULT_H_PX * PX_TO_PT,
            title: String::new(),
            desc: String::new(),
            texts: Vec::new(),
            current_text: String::new(),
            text_depth: 0,
            title_depth: 0,
            desc_depth: 0,
            skip_depth: 0,
            shapes: 0,
            has_media: false,
        }
    }

    fn push_text_buf(&mut self, s: &str) {
        if self.title_depth > 0 && self.title.len() < MAX_TEXT_BYTES {
            push_capped(&mut self.title, s, MAX_TEXT_BYTES);
        } else if self.desc_depth > 0 && self.desc.len() < MAX_TEXT_BYTES {
            push_capped(&mut self.desc, s, MAX_TEXT_BYTES);
        } else if self.text_depth > 0 && self.current_text.len() < MAX_TEXT_BYTES {
            push_capped(&mut self.current_text, s, MAX_TEXT_BYTES);
        }
    }
}

impl Handler for Extractor {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        let local = tag.local().to_ascii_lowercase();
        if !self.saw_root {
            self.saw_root = true;
            self.is_svg = local == "svg";
            if !self.is_svg {
                return Flow::SkipChildren;
            }
            let (w, h, _) = compute_viewport(tag);
            self.width_pt = w;
            self.height_pt = h;
            return Flow::Continue;
        }
        if self.skip_depth > 0 {
            self.skip_depth = self.skip_depth.saturating_add(1);
            return Flow::Continue;
        }
        match local.as_str() {
            "script" | "style" | "defs" | "metadata" | "foreignobject" | "clippath" | "mask"
            | "filter" | "pattern" | "lineargradient" | "radialgradient" => {
                self.skip_depth = 1;
                return Flow::SkipChildren;
            }
            "title" if self.text_depth == 0 => {
                self.title_depth = self.title_depth.saturating_add(1)
            }
            "desc" if self.text_depth == 0 => self.desc_depth = self.desc_depth.saturating_add(1),
            "text" => {
                self.text_depth = self.text_depth.saturating_add(1);
                if self.text_depth == 1 {
                    self.current_text.clear();
                }
            }
            "tspan" if self.text_depth > 0 => {
                self.text_depth = self.text_depth.saturating_add(1);
                if !self.current_text.is_empty() && !self.current_text.ends_with(' ') {
                    push_capped(&mut self.current_text, " ", MAX_TEXT_BYTES);
                }
            }
            "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" => {
                self.shapes = self.shapes.saturating_add(1);
            }
            "image" | "use" => self.has_media = true,
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        let l = local.to_ascii_lowercase();
        if self.skip_depth > 0 {
            self.skip_depth = self.skip_depth.saturating_sub(1);
            return;
        }
        match l.as_str() {
            "title" if self.title_depth > 0 => {
                self.title_depth = self.title_depth.saturating_sub(1)
            }
            "desc" if self.desc_depth > 0 => self.desc_depth = self.desc_depth.saturating_sub(1),
            "text" | "tspan" if self.text_depth > 0 => {
                self.text_depth = self.text_depth.saturating_sub(1);
                if self.text_depth == 0
                    && !self.current_text.trim().is_empty()
                    && self.texts.len() < 4_096
                {
                    let s = core::mem::take(&mut self.current_text);
                    self.texts.push(s);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) -> Result<(), XmlError> {
        if self.skip_depth > 0
            || (self.title_depth == 0 && self.desc_depth == 0 && self.text_depth == 0)
        {
            return Ok(());
        }
        if cdata {
            self.push_text_buf(raw);
        } else {
            let decoded = xml::unescape(raw)?;
            self.push_text_buf(&decoded);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Paint {
    None,
    Color(u32), // 0x00RRGGBB
    CurrentColor,
    Unsupported,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy)]
struct StyleState {
    fill: Paint,
    stroke: Paint,
    stroke_width: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    opacity: f32,
    even_odd: bool,
    font_size: f32,
    bold: bool,
    italic: bool,
    family: u8,
    anchor: Anchor,
    display_none: bool,
    visibility_hidden: bool,
    current_color: u32,
    matrix: [f32; 6],
}

impl Default for StyleState {
    fn default() -> Self {
        Self {
            fill: Paint::Color(0x0000_0000),
            stroke: Paint::None,
            stroke_width: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            opacity: 1.0,
            even_odd: false,
            font_size: 16.0,
            bold: false,
            italic: false,
            family: 0,
            anchor: Anchor::Start,
            display_none: false,
            visibility_hidden: false,
            current_color: DEFAULT_INK_RGB,
            matrix: IDENTITY,
        }
    }
}

impl StyleState {
    fn resolve_paint(self, paint: Paint, local_alpha: f32) -> u32 {
        let rgb = match paint {
            Paint::Color(c) => c,
            Paint::CurrentColor => self.current_color,
            Paint::None | Paint::Unsupported => return 0,
        };
        let a = f32_to_u8((local_alpha * self.opacity * 255.0).round());
        if a == 0 {
            return 0;
        }
        (u32::from(a) << 24) | (rgb & 0x00FF_FFFF)
    }

    fn resolve_fill(self) -> u32 {
        self.resolve_paint(self.fill, self.fill_opacity)
    }

    fn resolve_stroke(self) -> u32 {
        self.resolve_paint(self.stroke, self.stroke_opacity)
    }

    fn text_style_bits(self) -> u8 {
        let mut bits = self.family;
        if self.bold {
            bits |= tstyle::BOLD;
        }
        if self.italic {
            bits |= tstyle::ITALIC;
        }
        bits
    }

    fn hidden(self) -> bool {
        self.display_none || self.visibility_hidden
    }
}

struct TextState {
    x: f32,
    y: f32,
    style: StyleState,
    buf: String,
    depth: usize,
}

struct Renderer {
    model: PageModel,
    saw_root: bool,
    is_svg: bool,
    pushed_root_clip: bool,
    styles: Vec<StyleState>,
    skip_depth: usize,
    text_state: Option<TextState>,
}

impl Renderer {
    fn new() -> Self {
        Self {
            model: PageModel { index: 0, pages: 1, ..PageModel::default() },
            saw_root: false,
            is_svg: false,
            pushed_root_clip: false,
            styles: vec![StyleState::default()],
            skip_depth: 0,
            text_state: None,
        }
    }

    fn current_style(&self) -> StyleState {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_prim(&mut self, prim: Prim) -> bool {
        let limit = if self.pushed_root_clip { MAX_PRIMS.saturating_sub(1) } else { MAX_PRIMS };
        if self.model.prims.len() >= limit {
            self.model.truncated = true;
            return false;
        }
        self.model.prims.push(prim);
        true
    }

    fn derive_style(&mut self, tag: &Tag<'_>, is_group: bool) -> StyleState {
        let parent = self.current_style();
        let mut st = parent;
        if is_group {
            st.opacity = 1.0;
        }
        for (name, raw_v) in tag.attrs() {
            let local = xml::local_part(name);
            if local == "transform" {
                if let Ok(v) = xml::unescape(raw_v) {
                    let m = parse_transform(&v);
                    st.matrix = mat_mul(parent.matrix, m);
                }
            } else if local == "style" {
                continue;
            } else if let Ok(v) = xml::unescape(raw_v) {
                self.apply_prop(&mut st, local, &v);
            }
        }
        if let Some(style_attr) = tag.attr("style") {
            for decl in style_attr.split(';') {
                if let Some((k, v)) = decl.split_once(':') {
                    let key = k.trim();
                    let val = strip_important(v.trim());
                    self.apply_prop(&mut st, key, val);
                }
            }
        }
        if is_group {
            st.opacity = (parent.opacity * st.opacity).clamp(0.0, 1.0);
        }
        st
    }

    fn apply_prop(&mut self, st: &mut StyleState, key: &str, val: &str) {
        let v = val.trim();
        match key.to_ascii_lowercase().as_str() {
            "fill" => match parse_paint(v) {
                Paint::Unsupported => {
                    self.model.approximate = true;
                    st.fill = Paint::None;
                }
                p => st.fill = p,
            },
            "stroke" => match parse_paint(v) {
                Paint::Unsupported => {
                    self.model.approximate = true;
                    st.stroke = Paint::None;
                }
                p => st.stroke = p,
            },
            "color" => {
                if let Paint::Color(rgb) = parse_paint(v) {
                    st.current_color = rgb;
                }
            }
            "stroke-width" => {
                if let Some(w) = parse_length_user(v) {
                    st.stroke_width = w.max(0.0);
                }
            }
            "opacity" => {
                if let Some(a) = parse_number(v) {
                    st.opacity = a.clamp(0.0, 1.0);
                }
            }
            "fill-opacity" => {
                if let Some(a) = parse_number(v) {
                    st.fill_opacity = a.clamp(0.0, 1.0);
                }
            }
            "stroke-opacity" => {
                if let Some(a) = parse_number(v) {
                    st.stroke_opacity = a.clamp(0.0, 1.0);
                }
            }
            "fill-rule" => {
                if v.eq_ignore_ascii_case("evenodd") {
                    st.even_odd = true;
                } else if v.eq_ignore_ascii_case("nonzero") {
                    st.even_odd = false;
                }
            }
            "font-size" => {
                if let Some(sz) = parse_length_user(v)
                    && sz > 0.0
                {
                    st.font_size = sz;
                }
            }
            "font-weight" => {
                let l = v.to_ascii_lowercase();
                if l == "bold" || l == "bolder" {
                    st.bold = true;
                } else if l == "normal" || l == "lighter" {
                    st.bold = false;
                } else if let Some(n) = parse_number(v) {
                    st.bold = n >= 600.0;
                }
            }
            "font-style" => {
                let l = v.to_ascii_lowercase();
                st.italic = l == "italic" || l == "oblique";
            }
            "font-family" => {
                let l = v.to_ascii_lowercase();
                if l.contains("mono") || l.contains("courier") || l.contains("consolas") {
                    st.family = tstyle::MONO;
                } else if l.contains("serif") && !l.contains("sans") || l.contains("georgia") {
                    st.family = tstyle::SERIF;
                } else {
                    st.family = 0;
                }
            }
            "text-anchor" => {
                if v.eq_ignore_ascii_case("middle") {
                    st.anchor = Anchor::Middle;
                } else if v.eq_ignore_ascii_case("end") {
                    st.anchor = Anchor::End;
                } else if v.eq_ignore_ascii_case("start") {
                    st.anchor = Anchor::Start;
                }
            }
            "display" => {
                if v.eq_ignore_ascii_case("none") {
                    st.display_none = true;
                }
            }
            "visibility" => {
                if v.eq_ignore_ascii_case("hidden") || v.eq_ignore_ascii_case("collapse") {
                    st.visibility_hidden = true;
                } else if v.eq_ignore_ascii_case("visible") {
                    st.visibility_hidden = false;
                }
            }
            "filter" | "clip-path" | "mask" if !v.eq_ignore_ascii_case("none") => {
                self.model.approximate = true;
            }
            _ => {}
        }
    }

    fn emit_path(&mut self, ops: Vec<f32>, st: StyleState, allow_fill: bool) {
        if st.hidden() || ops.is_empty() {
            return;
        }
        if !ops.iter().all(|v| v.is_finite()) {
            return;
        }
        let fill = if allow_fill { st.resolve_fill() } else { 0 };
        let stroke = st.resolve_stroke();
        if fill == 0 && stroke == 0 {
            return;
        }
        let width = (st.stroke_width * mat_scale(st.matrix)).max(0.0);
        let width = if width.is_finite() { width } else { 0.0 };
        self.push_prim(Prim::Path { ops, fill, stroke, width, even_odd: st.even_odd });
    }

    fn flush_text(&mut self, ts: TextState) {
        if ts.style.hidden() {
            return;
        }
        let Some(text) = collapse_ws_opt(&ts.buf) else {
            return;
        };
        let color = ts.style.resolve_fill();
        if color == 0 {
            return;
        }
        let scale = mat_scale(ts.style.matrix);
        let size = (ts.style.font_size * scale).clamp(0.5, 1_000.0);
        let angle = mat_angle(ts.style.matrix);
        if !size.is_finite() || !angle.is_finite() {
            return;
        }
        let width = estimate_text_width(&text, size, ts.style.bold);
        let (mut tx, mut ty) = mat_apply(ts.style.matrix, ts.x, ts.y);
        let offset = match ts.style.anchor {
            Anchor::Start => 0.0,
            Anchor::Middle => -width * 0.5,
            Anchor::End => -width,
        };
        tx += offset * angle.cos();
        ty += offset * angle.sin();
        if !tx.is_finite() || !ty.is_finite() || !width.is_finite() {
            return;
        }
        self.push_prim(Prim::Text {
            x: tx,
            y: ty,
            size,
            angle,
            width,
            style: ts.style.text_style_bits(),
            color,
            text,
        });
    }
}

impl Handler for Renderer {
    fn done(&self) -> bool {
        self.model.truncated
    }

    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        let local = tag.local().to_ascii_lowercase();
        if !self.saw_root {
            self.saw_root = true;
            self.is_svg = local == "svg";
            if !self.is_svg {
                return Flow::SkipChildren;
            }
            let (w, h, root_mat) = compute_viewport(tag);
            self.model.width = w;
            self.model.height = h;
            let mut root_style = StyleState { matrix: root_mat, ..StyleState::default() };
            if let Some(style_attr) = tag.attr("style") {
                for decl in style_attr.split(';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        self.apply_prop(&mut root_style, k.trim(), strip_important(v.trim()));
                    }
                }
            }
            for (name, raw_v) in tag.attrs() {
                let k = xml::local_part(name);
                if !matches!(
                    k,
                    "width" | "height" | "viewBox" | "style" | "transform" | "preserveAspectRatio"
                ) && let Ok(v) = xml::unescape(raw_v)
                {
                    self.apply_prop(&mut root_style, k, &v);
                }
            }
            self.styles = vec![root_style];
            if self.push_prim(Prim::Save) {
                self.pushed_root_clip = true;
                self.push_prim(Prim::Clip { x: 0.0, y: 0.0, w, h });
            }
            return Flow::Continue;
        }
        if self.skip_depth > 0 {
            self.skip_depth = self.skip_depth.saturating_add(1);
            return Flow::Continue;
        }
        match local.as_str() {
            "filter" | "lineargradient" | "radialgradient" | "clippath" | "mask" | "pattern"
            | "foreignobject" => {
                self.model.approximate = true;
                self.skip_depth = 1;
                return Flow::SkipChildren;
            }
            "defs" | "script" | "style" | "metadata" | "title" | "desc" => {
                self.skip_depth = 1;
                return Flow::SkipChildren;
            }
            "image" | "use" => {
                self.model.approximate = true;
                self.skip_depth = 1;
                return Flow::SkipChildren;
            }
            "g" | "a" | "switch" | "svg" => {
                let st = self.derive_style(tag, true);
                if st.display_none {
                    self.skip_depth = 1;
                    return Flow::SkipChildren;
                }
                self.styles.push(st);
            }
            "rect" => {
                let st = self.derive_style(tag, false);
                let ops = build_rect(tag, st.matrix);
                self.emit_path(ops, st, true);
                self.styles.push(st);
            }
            "circle" => {
                let st = self.derive_style(tag, false);
                let ops = build_circle(tag, st.matrix);
                self.emit_path(ops, st, true);
                self.styles.push(st);
            }
            "ellipse" => {
                let st = self.derive_style(tag, false);
                let ops = build_ellipse(tag, st.matrix);
                self.emit_path(ops, st, true);
                self.styles.push(st);
            }
            "line" => {
                let st = self.derive_style(tag, false);
                let ops = build_line(tag, st.matrix);
                self.emit_path(ops, st, false);
                self.styles.push(st);
            }
            "polyline" => {
                let st = self.derive_style(tag, false);
                let ops = build_poly(tag, st.matrix, false);
                self.emit_path(ops, st, true);
                self.styles.push(st);
            }
            "polygon" => {
                let st = self.derive_style(tag, false);
                let ops = build_poly(tag, st.matrix, true);
                self.emit_path(ops, st, true);
                self.styles.push(st);
            }
            "path" => {
                let st = self.derive_style(tag, false);
                let (ops, truncated) = build_path(tag, st.matrix);
                if truncated {
                    self.model.truncated = true;
                }
                self.emit_path(ops, st, true);
                self.styles.push(st);
            }
            "text" => {
                let st = self.derive_style(tag, false);
                let x = attr_len(tag, "x").unwrap_or(0.0) + attr_len(tag, "dx").unwrap_or(0.0);
                let y = attr_len(tag, "y").unwrap_or(0.0) + attr_len(tag, "dy").unwrap_or(0.0);
                self.text_state = Some(TextState { x, y, style: st, buf: String::new(), depth: 1 });
                self.styles.push(st);
            }
            "tspan" => {
                let st = self.derive_style(tag, false);
                if let Some(ts) = &mut self.text_state {
                    ts.depth = ts.depth.saturating_add(1);
                    if let Some(nx) = attr_len(tag, "x") {
                        ts.x = nx;
                    }
                    if let Some(ny) = attr_len(tag, "y") {
                        ts.y = ny;
                    }
                    if !ts.buf.is_empty() && !ts.buf.ends_with(' ') {
                        push_capped(&mut ts.buf, " ", MAX_TEXT_BYTES);
                    }
                }
                self.styles.push(st);
            }
            _ => {
                self.styles.push(self.current_style());
            }
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        if self.skip_depth > 0 {
            self.skip_depth = self.skip_depth.saturating_sub(1);
            return;
        }
        let l = local.to_ascii_lowercase();
        if matches!(l.as_str(), "text" | "tspan")
            && let Some(mut ts) = self.text_state.take()
        {
            ts.depth = ts.depth.saturating_sub(1);
            if ts.depth == 0 {
                self.flush_text(ts);
            } else {
                self.text_state = Some(ts);
            }
        }
        if self.styles.len() > 1 {
            self.styles.pop();
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) -> Result<(), XmlError> {
        if self.skip_depth > 0 {
            return Ok(());
        }
        if let Some(ts) = &mut self.text_state {
            if cdata {
                push_capped(&mut ts.buf, raw, MAX_TEXT_BYTES);
            } else {
                let decoded = xml::unescape(raw)?;
                push_capped(&mut ts.buf, &decoded, MAX_TEXT_BYTES);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Viewport, lengths & transforms
// ---------------------------------------------------------------------------

fn compute_viewport(tag: &Tag<'_>) -> (f32, f32, [f32; 6]) {
    let w_pt = tag.attr("width").and_then(|v| parse_length_pt(&v));
    let h_pt = tag.attr("height").and_then(|v| parse_length_pt(&v));
    let viewbox = tag.attr("viewBox").and_then(|v| parse_viewbox(&v));
    let meet =
        tag.attr("preserveAspectRatio").is_none_or(|p| !p.trim().eq_ignore_ascii_case("none"));

    let (page_w, page_h) = match (w_pt, h_pt, viewbox) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((_, _, vw, vh))) if vw > 0.0 => (w, w * (vh / vw)),
        (None, Some(h), Some((_, _, vw, vh))) if vh > 0.0 => (h * (vw / vh), h),
        (None, None, Some((_, _, vw, vh))) => (vw * PX_TO_PT, vh * PX_TO_PT),
        (Some(w), None, _) => (w, DEFAULT_H_PX * PX_TO_PT),
        (None, Some(h), _) => (DEFAULT_W_PX * PX_TO_PT, h),
        (None, None, None) => (DEFAULT_W_PX * PX_TO_PT, DEFAULT_H_PX * PX_TO_PT),
    };
    let page_w = clamp_page_dim(page_w, DEFAULT_W_PX * PX_TO_PT);
    let page_h = clamp_page_dim(page_h, DEFAULT_H_PX * PX_TO_PT);

    let mat = match viewbox {
        Some((vx, vy, vw, vh)) if vw > 0.0 && vh > 0.0 => {
            if meet {
                let s = (page_w / vw).min(page_h / vh);
                let tx = (page_w - vw * s) * 0.5 - vx * s;
                let ty = (page_h - vh * s) * 0.5 - vy * s;
                [s, 0.0, 0.0, s, tx, ty]
            } else {
                let sx = page_w / vw;
                let sy = page_h / vh;
                [sx, 0.0, 0.0, sy, -vx * sx, -vy * sy]
            }
        }
        _ => {
            let user_w = w_pt.map_or(DEFAULT_W_PX, |w| w / PX_TO_PT).max(1.0);
            let user_h = h_pt.map_or(DEFAULT_H_PX, |h| h / PX_TO_PT).max(1.0);
            [page_w / user_w, 0.0, 0.0, page_h / user_h, 0.0, 0.0]
        }
    };
    (page_w, page_h, mat)
}

fn clamp_page_dim(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v.clamp(MIN_PAGE_PT, MAX_PAGE_PT) } else { fallback }
}

fn parse_viewbox(raw: &str) -> Option<(f32, f32, f32, f32)> {
    let mut nums = NumIter::new(raw);
    let x = nums.next_num()?;
    let y = nums.next_num()?;
    let w = nums.next_num()?;
    let h = nums.next_num()?;
    if w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() {
        Some((x, y, w, h))
    } else {
        None
    }
}

fn parse_length_pt(raw: &str) -> Option<f32> {
    let (num, unit) = split_length(raw)?;
    let pt = match unit.to_ascii_lowercase().as_str() {
        "" | "px" => num * PX_TO_PT,
        "pt" => num,
        "pc" => num * 12.0,
        "in" => num * 72.0,
        "cm" => num * (72.0 / 2.54),
        "mm" => num * (72.0 / 25.4),
        _ => return None,
    };
    (pt.is_finite() && pt > 0.0).then_some(pt)
}

fn parse_length_user(raw: &str) -> Option<f32> {
    let (num, unit) = split_length(raw)?;
    let u = match unit.to_ascii_lowercase().as_str() {
        "" | "px" => num,
        "pt" => num / PX_TO_PT,
        "pc" => num * 16.0,
        "in" => num * 96.0,
        "cm" => num * (96.0 / 2.54),
        "mm" => num * (96.0 / 25.4),
        _ => return None,
    };
    u.is_finite().then_some(u)
}

fn split_length(raw: &str) -> Option<(f32, &str)> {
    let t = raw.trim();
    let mut it = NumIter::new(t);
    let num = it.next_num()?;
    let unit = t.get(it.pos..).unwrap_or("").trim();
    Some((num, unit))
}

fn attr_len(tag: &Tag<'_>, name: &str) -> Option<f32> {
    tag.attr(name).and_then(|v| parse_length_user(&v))
}

fn parse_number(raw: &str) -> Option<f32> {
    let v = raw.trim().parse::<f32>().ok()?;
    v.is_finite().then_some(v)
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mat_mul(m1: [f32; 6], m2: [f32; 6]) -> [f32; 6] {
    let [a1, b1, c1, d1, e1, f1] = m1;
    let [a2, b2, c2, d2, e2, f2] = m2;
    [
        a1 * a2 + c1 * b2,
        b1 * a2 + d1 * b2,
        a1 * c2 + c1 * d2,
        b1 * c2 + d1 * d2,
        a1 * e2 + c1 * f2 + e1,
        b1 * e2 + d1 * f2 + f1,
    ]
}

fn mat_apply(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    let [a, b, c, d, e, f] = m;
    (a * x + c * y + e, b * x + d * y + f)
}

fn mat_scale(m: [f32; 6]) -> f32 {
    let [a, b, c, d, _, _] = m;
    ((a * a + b * b).sqrt() + (c * c + d * d).sqrt()) * 0.5
}

fn mat_angle(m: [f32; 6]) -> f32 {
    let [a, b, _, _, _, _] = m;
    b.atan2(a)
}

fn parse_transform(raw: &str) -> [f32; 6] {
    let mut cur = IDENTITY;
    let mut rest = raw;
    for _ in 0..128 {
        let Some(open) = rest.find('(') else { break };
        let Some(close_rel) = rest.get(open + 1..).and_then(|s| s.find(')')) else {
            break;
        };
        let name = rest.get(..open).unwrap_or("").trim().trim_start_matches(',').trim();
        let args_str = rest.get(open + 1..open + 1 + close_rel).unwrap_or("");
        rest = rest.get(open + 1 + close_rel + 1..).unwrap_or("");

        let mut it = NumIter::new(args_str);
        let next = match name.to_ascii_lowercase().as_str() {
            "matrix" => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                ) {
                    [a, b, c, d, e, f]
                } else {
                    continue;
                }
            }
            "translate" => {
                let Some(tx) = it.next_num() else { continue };
                let ty = it.next_num().unwrap_or(0.0);
                [1.0, 0.0, 0.0, 1.0, tx, ty]
            }
            "scale" => {
                let Some(sx) = it.next_num() else { continue };
                let sy = it.next_num().unwrap_or(sx);
                [sx, 0.0, 0.0, sy, 0.0, 0.0]
            }
            "rotate" => {
                let Some(deg) = it.next_num() else { continue };
                let rad = deg.to_radians();
                let (sin, cos) = rad.sin_cos();
                let rot = [cos, sin, -sin, cos, 0.0, 0.0];
                if let (Some(cx), Some(cy)) = (it.next_num(), it.next_num()) {
                    mat_mul(
                        [1.0, 0.0, 0.0, 1.0, cx, cy],
                        mat_mul(rot, [1.0, 0.0, 0.0, 1.0, -cx, -cy]),
                    )
                } else {
                    rot
                }
            }
            "skewx" => {
                let Some(deg) = it.next_num() else { continue };
                [1.0, 0.0, deg.to_radians().tan(), 1.0, 0.0, 0.0]
            }
            "skewy" => {
                let Some(deg) = it.next_num() else { continue };
                [1.0, deg.to_radians().tan(), 0.0, 1.0, 0.0, 0.0]
            }
            _ => continue,
        };
        if next.iter().all(|v| v.is_finite()) {
            cur = mat_mul(cur, next);
        }
    }
    cur
}

// ---------------------------------------------------------------------------
// Colors & inline CSS
// ---------------------------------------------------------------------------

fn strip_important(v: &str) -> &str {
    let t = v.trim();
    if t.len() >= 10 {
        let tail_start = t.len() - 10;
        if t.get(tail_start..).is_some_and(|s| s.eq_ignore_ascii_case("!important")) {
            return t.get(..tail_start).unwrap_or(t).trim_end();
        }
    }
    t
}

fn parse_paint(raw: &str) -> Paint {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("transparent") {
        return Paint::None;
    }
    if t.eq_ignore_ascii_case("currentcolor") {
        return Paint::CurrentColor;
    }
    if t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
        return Paint::Unsupported;
    }
    if let Some(hex) = t.strip_prefix('#') {
        return parse_hex_color(hex).map_or(Paint::None, Paint::Color);
    }
    if let Some(inner) = strip_fn(t, "rgb") {
        return parse_rgb_fn(inner).map_or(Paint::None, Paint::Color);
    }
    if let Some(inner) = strip_fn(t, "rgba") {
        return parse_rgb_fn(inner).map_or(Paint::None, Paint::Color);
    }
    named_color(&t.to_ascii_lowercase()).map_or(Paint::None, Paint::Color)
}

fn strip_fn<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let n = name.len();
    let head = s.get(..n)?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = s.get(n..)?.trim_start().strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn parse_hex_color(hex: &str) -> Option<u32> {
    let b = hex.as_bytes();
    match b {
        [r, g, bl] => {
            let (r, g, bl) = (hex_digit(*r)?, hex_digit(*g)?, hex_digit(*bl)?);
            Some((u32::from(r * 17) << 16) | (u32::from(g * 17) << 8) | u32::from(bl * 17))
        }
        [r, g, bl, a] => {
            let (r, g, bl, a) = (hex_digit(*r)?, hex_digit(*g)?, hex_digit(*bl)?, hex_digit(*a)?);
            if a == 0 {
                return None;
            }
            Some((u32::from(r * 17) << 16) | (u32::from(g * 17) << 8) | u32::from(bl * 17))
        }
        [r1, r2, g1, g2, b1, b2] => {
            let r = hex_byte(*r1, *r2)?;
            let g = hex_byte(*g1, *g2)?;
            let bl = hex_byte(*b1, *b2)?;
            Some((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(bl))
        }
        [r1, r2, g1, g2, b1, b2, a1, a2] => {
            let a = hex_byte(*a1, *a2)?;
            if a == 0 {
                return None;
            }
            let r = hex_byte(*r1, *r2)?;
            let g = hex_byte(*g1, *g2)?;
            let bl = hex_byte(*b1, *b2)?;
            Some((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(bl))
        }
        _ => None,
    }
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(h: u8, l: u8) -> Option<u8> {
    Some((hex_digit(h)? << 4) | hex_digit(l)?)
}

fn parse_rgb_fn(inner: &str) -> Option<u32> {
    let mut parts =
        inner.split(|c: char| c == ',' || c == '/' || c.is_whitespace()).filter(|s| !s.is_empty());
    let r = parse_channel(parts.next()?)?;
    let g = parse_channel(parts.next()?)?;
    let b = parse_channel(parts.next()?)?;
    Some((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
}

fn parse_channel(tok: &str) -> Option<u8> {
    if let Some(pct) = tok.strip_suffix('%') {
        let v = parse_number(pct)?;
        Some(f32_to_u8((v * 2.55).round()))
    } else {
        Some(f32_to_u8(parse_number(tok)?.round()))
    }
}

fn named_color(name: &str) -> Option<u32> {
    Some(match name {
        "black" => 0x00_0000,
        "silver" => 0xC0_C0C0,
        "gray" | "grey" => 0x80_8080,
        "white" => 0xFF_FFFF,
        "maroon" => 0x80_0000,
        "red" => 0xFF_0000,
        "purple" => 0x80_0080,
        "fuchsia" | "magenta" => 0xFF_00FF,
        "green" => 0x00_8000,
        "lime" => 0x00_FF00,
        "olive" => 0x80_8000,
        "yellow" => 0xFF_FF00,
        "navy" => 0x00_0080,
        "blue" => 0x00_00FF,
        "teal" => 0x00_8080,
        "aqua" | "cyan" => 0x00_FFFF,
        "orange" => 0xFF_A500,
        "orangered" => 0xFF_4500,
        "gold" => 0xFF_D700,
        "coral" => 0xFF_7F50,
        "salmon" => 0xFA_8072,
        "tomato" => 0xFF_6347,
        "crimson" => 0xDC_143C,
        "darkred" => 0x8B_0000,
        "pink" => 0xFF_C0CB,
        "hotpink" => 0xFF_69B4,
        "deeppink" => 0xFF_1493,
        "violet" => 0xEE_82EE,
        "indigo" => 0x4B_0082,
        "plum" => 0xDD_A0DD,
        "brown" => 0xA5_2A2A,
        "chocolate" => 0xD2_691E,
        "sienna" => 0xA0_522D,
        "tan" => 0xD2_B48C,
        "beige" => 0xF5_F5DC,
        "wheat" => 0xF5_DEB3,
        "khaki" => 0xF0_E68C,
        "ivory" => 0xFF_FFF0,
        "linen" => 0xFA_F0E6,
        "whitesmoke" => 0xF5_F5F5,
        "gainsboro" => 0xDC_DCDC,
        "lightgray" | "lightgrey" => 0xD3_D3D3,
        "darkgray" | "darkgrey" => 0xA9_A9A9,
        "dimgray" | "dimgrey" => 0x69_6969,
        "slategray" | "slategrey" => 0x70_8090,
        "darkslategray" | "darkslategrey" => 0x2F_4F4F,
        "midnightblue" => 0x19_1970,
        "darkblue" => 0x00_008B,
        "royalblue" => 0x41_69E1,
        "steelblue" => 0x46_82B4,
        "dodgerblue" => 0x1E_90FF,
        "cornflowerblue" => 0x64_95ED,
        "skyblue" => 0x87_CEEB,
        "lightblue" => 0xAD_D8E6,
        "cadetblue" => 0x5F_9EA0,
        "turquoise" => 0x40_E0D0,
        "darkcyan" => 0x00_8B8B,
        "seagreen" => 0x2E_8B57,
        "forestgreen" => 0x22_8B22,
        "darkgreen" => 0x00_6400,
        "limegreen" => 0x32_CD32,
        "lightgreen" => 0x90_EE90,
        "rebeccapurple" => 0x66_3399,
        "blueviolet" => 0x8A_2BE2,
        "lavender" => 0xE6_E6FA,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Shape builders
// ---------------------------------------------------------------------------

fn push_move(ops: &mut Vec<f32>, m: [f32; 6], x: f32, y: f32) -> bool {
    if ops.len().saturating_add(3) > MAX_PATH_NUMBERS {
        return false;
    }
    let (tx, ty) = mat_apply(m, x, y);
    ops.extend_from_slice(&[op::MOVE, tx, ty]);
    true
}

fn push_line(ops: &mut Vec<f32>, m: [f32; 6], x: f32, y: f32) -> bool {
    if ops.len().saturating_add(3) > MAX_PATH_NUMBERS {
        return false;
    }
    let (tx, ty) = mat_apply(m, x, y);
    ops.extend_from_slice(&[op::LINE, tx, ty]);
    true
}

#[allow(clippy::too_many_arguments, reason = "cubic bezier control points")]
fn push_curve(
    ops: &mut Vec<f32>,
    m: [f32; 6],
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x: f32,
    y: f32,
) -> bool {
    if ops.len().saturating_add(7) > MAX_PATH_NUMBERS {
        return false;
    }
    let (tx1, ty1) = mat_apply(m, x1, y1);
    let (tx2, ty2) = mat_apply(m, x2, y2);
    let (tx, ty) = mat_apply(m, x, y);
    ops.extend_from_slice(&[op::CURVE, tx1, ty1, tx2, ty2, tx, ty]);
    true
}

fn push_close(ops: &mut Vec<f32>) -> bool {
    if ops.len().saturating_add(1) > MAX_PATH_NUMBERS {
        return false;
    }
    ops.push(op::CLOSE);
    true
}

fn build_rect(tag: &Tag<'_>, m: [f32; 6]) -> Vec<f32> {
    let x = attr_len(tag, "x").unwrap_or(0.0);
    let y = attr_len(tag, "y").unwrap_or(0.0);
    let w = attr_len(tag, "width").unwrap_or(0.0);
    let h = attr_len(tag, "height").unwrap_or(0.0);
    if w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let rx_opt = attr_len(tag, "rx").filter(|&v| v > 0.0);
    let ry_opt = attr_len(tag, "ry").filter(|&v| v > 0.0);
    let (mut rx, mut ry) = match (rx_opt, ry_opt) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, a),
        (None, Some(b)) => (b, b),
        (None, None) => (0.0, 0.0),
    };
    rx = rx.min(w * 0.5);
    ry = ry.min(h * 0.5);

    let mut ops = Vec::with_capacity(if rx > 0.0 { 40 } else { 16 });
    if rx <= 0.0 || ry <= 0.0 {
        push_move(&mut ops, m, x, y);
        push_line(&mut ops, m, x + w, y);
        push_line(&mut ops, m, x + w, y + h);
        push_line(&mut ops, m, x, y + h);
        push_close(&mut ops);
    } else {
        let kx = rx * KAPPA;
        let ky = ry * KAPPA;
        push_move(&mut ops, m, x + rx, y);
        push_line(&mut ops, m, x + w - rx, y);
        push_curve(&mut ops, m, x + w - rx + kx, y, x + w, y + ry - ky, x + w, y + ry);
        push_line(&mut ops, m, x + w, y + h - ry);
        push_curve(&mut ops, m, x + w, y + h - ry + ky, x + w - rx + kx, y + h, x + w - rx, y + h);
        push_line(&mut ops, m, x + rx, y + h);
        push_curve(&mut ops, m, x + rx - kx, y + h, x, y + h - ry + ky, x, y + h - ry);
        push_line(&mut ops, m, x, y + ry);
        push_curve(&mut ops, m, x, y + ry - ky, x + rx - kx, y, x + rx, y);
        push_close(&mut ops);
    }
    ops
}

fn build_ellipse_pts(cx: f32, cy: f32, rx: f32, ry: f32, m: [f32; 6]) -> Vec<f32> {
    if rx <= 0.0 || ry <= 0.0 {
        return Vec::new();
    }
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    let mut ops = Vec::with_capacity(32);
    push_move(&mut ops, m, cx + rx, cy);
    push_curve(&mut ops, m, cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    push_curve(&mut ops, m, cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    push_curve(&mut ops, m, cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    push_curve(&mut ops, m, cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    push_close(&mut ops);
    ops
}

fn build_circle(tag: &Tag<'_>, m: [f32; 6]) -> Vec<f32> {
    let r = attr_len(tag, "r").unwrap_or(0.0);
    build_ellipse_pts(
        attr_len(tag, "cx").unwrap_or(0.0),
        attr_len(tag, "cy").unwrap_or(0.0),
        r,
        r,
        m,
    )
}

fn build_ellipse(tag: &Tag<'_>, m: [f32; 6]) -> Vec<f32> {
    build_ellipse_pts(
        attr_len(tag, "cx").unwrap_or(0.0),
        attr_len(tag, "cy").unwrap_or(0.0),
        attr_len(tag, "rx").unwrap_or(0.0),
        attr_len(tag, "ry").unwrap_or(0.0),
        m,
    )
}

fn build_line(tag: &Tag<'_>, m: [f32; 6]) -> Vec<f32> {
    let mut ops = Vec::with_capacity(6);
    push_move(&mut ops, m, attr_len(tag, "x1").unwrap_or(0.0), attr_len(tag, "y1").unwrap_or(0.0));
    push_line(&mut ops, m, attr_len(tag, "x2").unwrap_or(0.0), attr_len(tag, "y2").unwrap_or(0.0));
    ops
}

fn build_poly(tag: &Tag<'_>, m: [f32; 6], close: bool) -> Vec<f32> {
    let Some(pts) = tag.attr("points") else {
        return Vec::new();
    };
    let mut it = NumIter::new(&pts);
    let mut ops = Vec::new();
    let mut first = true;
    for _ in 0..MAX_POLY_POINTS {
        let (Some(x), Some(y)) = (it.next_num(), it.next_num()) else {
            break;
        };
        let ok = if first {
            first = false;
            push_move(&mut ops, m, x, y)
        } else {
            push_line(&mut ops, m, x, y)
        };
        if !ok {
            break;
        }
    }
    if close && !ops.is_empty() {
        push_close(&mut ops);
    }
    ops
}

// ---------------------------------------------------------------------------
// Path `d` parser
// ---------------------------------------------------------------------------

struct NumIter<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> NumIter<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn skip_sep(&mut self) {
        let bytes = self.src.as_bytes();
        while let Some(&b) = bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b',') {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn peek_cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        let &b = self.src.as_bytes().get(self.pos)?;
        if b.is_ascii_alphabetic() { Some(b) } else { None }
    }

    fn consume_byte(&mut self) -> Option<u8> {
        let &b = self.src.as_bytes().get(self.pos)?;
        self.pos = self.pos.saturating_add(1);
        Some(b)
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_sep();
        match self.src.as_bytes().get(self.pos)? {
            b'0' => {
                self.pos = self.pos.saturating_add(1);
                Some(false)
            }
            b'1' => {
                self.pos = self.pos.saturating_add(1);
                Some(true)
            }
            _ => None,
        }
    }

    fn next_num(&mut self) -> Option<f32> {
        self.skip_sep();
        let bytes = self.src.as_bytes();
        let start = self.pos;
        let mut i = start;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let mut has_digit = false;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            has_digit = true;
            i += 1;
        }
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                has_digit = true;
                i += 1;
            }
        }
        if !has_digit {
            return None;
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            let mut j = i + 1;
            if matches!(bytes.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if bytes.get(j).is_some_and(u8::is_ascii_digit) {
                i = j;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
            }
        }
        let slice = self.src.get(start..i)?;
        let val = slice.parse::<f32>().ok()?;
        self.pos = i;
        val.is_finite().then_some(val)
    }
}

fn build_path(tag: &Tag<'_>, m: [f32; 6]) -> (Vec<f32>, bool) {
    let Some(d) = tag.attr("d") else {
        return (Vec::new(), false);
    };
    let mut it = NumIter::new(&d);
    let mut ops = Vec::new();
    let mut cmd = 0u8;
    let mut prev_cmd = 0u8;
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let (mut lc_x, mut lc_y) = (0.0f32, 0.0f32);
    let (mut lq_x, mut lq_y) = (0.0f32, 0.0f32);
    let mut truncated = false;

    for _ in 0..MAX_PATH_TOKENS {
        if let Some(c) = it.peek_cmd() {
            it.consume_byte();
            cmd = c;
        } else if cmd == 0 {
            break;
        }
        match cmd {
            b'M' | b'm' => {
                let (Some(x), Some(y)) = (it.next_num(), it.next_num()) else {
                    break;
                };
                let (nx, ny) = if cmd == b'm' { (cx + x, cy + y) } else { (x, y) };
                if !push_move(&mut ops, m, nx, ny) {
                    truncated = true;
                    break;
                }
                cx = nx;
                cy = ny;
                sx = nx;
                sy = ny;
                prev_cmd = cmd;
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let (Some(x), Some(y)) = (it.next_num(), it.next_num()) else {
                    break;
                };
                let (nx, ny) = if cmd == b'l' { (cx + x, cy + y) } else { (x, y) };
                if !push_line(&mut ops, m, nx, ny) {
                    truncated = true;
                    break;
                }
                cx = nx;
                cy = ny;
                prev_cmd = cmd;
            }
            b'H' | b'h' => {
                let Some(x) = it.next_num() else { break };
                let nx = if cmd == b'h' { cx + x } else { x };
                if !push_line(&mut ops, m, nx, cy) {
                    truncated = true;
                    break;
                }
                cx = nx;
                prev_cmd = cmd;
            }
            b'V' | b'v' => {
                let Some(y) = it.next_num() else { break };
                let ny = if cmd == b'v' { cy + y } else { y };
                if !push_line(&mut ops, m, cx, ny) {
                    truncated = true;
                    break;
                }
                cy = ny;
                prev_cmd = cmd;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                ) else {
                    break;
                };
                let (ax1, ay1, ax2, ay2, ax, ay) = if cmd == b'c' {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                if !push_curve(&mut ops, m, ax1, ay1, ax2, ay2, ax, ay) {
                    truncated = true;
                    break;
                }
                lc_x = ax2;
                lc_y = ay2;
                cx = ax;
                cy = ay;
                prev_cmd = cmd;
            }
            b'S' | b's' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) =
                    (it.next_num(), it.next_num(), it.next_num(), it.next_num())
                else {
                    break;
                };
                let (ax1, ay1) = if matches!(prev_cmd, b'C' | b'c' | b'S' | b's') {
                    (2.0 * cx - lc_x, 2.0 * cy - lc_y)
                } else {
                    (cx, cy)
                };
                let (ax2, ay2, ax, ay) =
                    if cmd == b's' { (cx + x2, cy + y2, cx + x, cy + y) } else { (x2, y2, x, y) };
                if !push_curve(&mut ops, m, ax1, ay1, ax2, ay2, ax, ay) {
                    truncated = true;
                    break;
                }
                lc_x = ax2;
                lc_y = ay2;
                cx = ax;
                cy = ay;
                prev_cmd = cmd;
            }
            b'Q' | b'q' => {
                let (Some(qx), Some(qy), Some(x), Some(y)) =
                    (it.next_num(), it.next_num(), it.next_num(), it.next_num())
                else {
                    break;
                };
                let (aqx, aqy, ax, ay) =
                    if cmd == b'q' { (cx + qx, cy + qy, cx + x, cy + y) } else { (qx, qy, x, y) };
                if !push_quad(&mut ops, m, cx, cy, aqx, aqy, ax, ay) {
                    truncated = true;
                    break;
                }
                lq_x = aqx;
                lq_y = aqy;
                cx = ax;
                cy = ay;
                prev_cmd = cmd;
            }
            b'T' | b't' => {
                let (Some(x), Some(y)) = (it.next_num(), it.next_num()) else {
                    break;
                };
                let (aqx, aqy) = if matches!(prev_cmd, b'Q' | b'q' | b'T' | b't') {
                    (2.0 * cx - lq_x, 2.0 * cy - lq_y)
                } else {
                    (cx, cy)
                };
                let (ax, ay) = if cmd == b't' { (cx + x, cy + y) } else { (x, y) };
                if !push_quad(&mut ops, m, cx, cy, aqx, aqy, ax, ay) {
                    truncated = true;
                    break;
                }
                lq_x = aqx;
                lq_y = aqy;
                cx = ax;
                cy = ay;
                prev_cmd = cmd;
            }
            b'A' | b'a' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) = (
                    it.next_num(),
                    it.next_num(),
                    it.next_num(),
                    it.next_flag(),
                    it.next_flag(),
                    it.next_num(),
                    it.next_num(),
                ) else {
                    break;
                };
                let (ax, ay) = if cmd == b'a' { (cx + x, cy + y) } else { (x, y) };
                if !push_arc(&mut ops, m, cx, cy, rx, ry, rot, large, sweep, ax, ay) {
                    truncated = true;
                    break;
                }
                cx = ax;
                cy = ay;
                prev_cmd = cmd;
            }
            b'Z' | b'z' => {
                if !ops.is_empty() && !push_close(&mut ops) {
                    truncated = true;
                    break;
                }
                cx = sx;
                cy = sy;
                prev_cmd = cmd;
                cmd = 0;
            }
            _ => break,
        }
    }
    (ops, truncated)
}

#[allow(clippy::too_many_arguments, reason = "quadratic bezier control points")]
fn push_quad(
    ops: &mut Vec<f32>,
    m: [f32; 6],
    x0: f32,
    y0: f32,
    qx: f32,
    qy: f32,
    x: f32,
    y: f32,
) -> bool {
    let c1x = x0 + (2.0 / 3.0) * (qx - x0);
    let c1y = y0 + (2.0 / 3.0) * (qy - y0);
    let c2x = x + (2.0 / 3.0) * (qx - x);
    let c2y = y + (2.0 / 3.0) * (qy - y);
    push_curve(ops, m, c1x, c1y, c2x, c2y, x, y)
}

/// Converts an SVG elliptical arc (SVG 1.1 Appendix F.6.5/F.6.6) to cubic
/// Bezier segments.
#[allow(clippy::too_many_arguments)]
fn push_arc(
    ops: &mut Vec<f32>,
    m: [f32; 6],
    x1: f32,
    y1: f32,
    rx_in: f32,
    ry_in: f32,
    phi_deg: f32,
    large_arc: bool,
    sweep: bool,
    x2: f32,
    y2: f32,
) -> bool {
    if (x2 - x1).abs() < 1e-6 && (y2 - y1).abs() < 1e-6 {
        return true;
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx < 1e-6 || ry < 1e-6 {
        return push_line(ops, m, x2, y2);
    }
    let (sin_p, cos_p) = phi_deg.to_radians().sin_cos();
    let dx = (x1 - x2) * 0.5;
    let dy = (y1 - y2) * 0.5;
    let x1p = cos_p * dx + sin_p * dy;
    let y1p = -sin_p * dx + cos_p * dy;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let denom = rx2 * y1p2 + ry2 * x1p2;
    if denom <= 0.0 || !denom.is_finite() {
        return push_line(ops, m, x2, y2);
    }
    let num = (rx2 * ry2 - denom).max(0.0);
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = sign * (num / denom).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);
    let cx = cos_p * cxp - sin_p * cyp + (x1 + x2) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (y1 + y2) * 0.5;

    let u = ((x1p - cxp) / rx, (y1p - cyp) / ry);
    let v = ((-x1p - cxp) / rx, (-y1p - cyp) / ry);
    let theta1 = vec_angle(1.0, 0.0, u.0, u.1);
    let mut dtheta = vec_angle(u.0, u.1, v.0, v.1);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }
    let segs = ((dtheta.abs() / FRAC_PI_2).ceil()).clamp(1.0, 8.0);
    let n_segs = f32_to_u8(segs).clamp(1, u8::try_from(MAX_ARC_SEGMENTS).unwrap_or(8));
    let dt = dtheta / f32::from(n_segs);
    let alpha = dt.sin() * (((4.0 + 3.0 * (dt * 0.5).tan().powi(2)).sqrt() - 1.0) / 3.0);

    let mut t1 = theta1;
    let (mut p1x, mut p1y) = arc_point(cx, cy, rx, ry, cos_p, sin_p, t1);
    let (mut d1x, mut d1y) = arc_deriv(rx, ry, cos_p, sin_p, t1);
    for _ in 0..n_segs {
        let t2 = t1 + dt;
        let (p2x, p2y) = arc_point(cx, cy, rx, ry, cos_p, sin_p, t2);
        let (d2x, d2y) = arc_deriv(rx, ry, cos_p, sin_p, t2);
        if !push_curve(
            ops,
            m,
            p1x + alpha * d1x,
            p1y + alpha * d1y,
            p2x - alpha * d2x,
            p2y - alpha * d2y,
            p2x,
            p2y,
        ) {
            return false;
        }
        t1 = t2;
        p1x = p2x;
        p1y = p2y;
        d1x = d2x;
        d1y = d2y;
    }
    true
}

fn vec_angle(ux: f32, uy: f32, vx: f32, vy: f32) -> f32 {
    let dot = ux * vx + uy * vy;
    let cross = ux * vy - uy * vx;
    cross.atan2(dot).clamp(-PI, PI)
}

fn arc_point(cx: f32, cy: f32, rx: f32, ry: f32, cos_p: f32, sin_p: f32, t: f32) -> (f32, f32) {
    let (sin_t, cos_t) = t.sin_cos();
    let x = rx * cos_t;
    let y = ry * sin_t;
    (cx + cos_p * x - sin_p * y, cy + sin_p * x + cos_p * y)
}

fn arc_deriv(rx: f32, ry: f32, cos_p: f32, sin_p: f32, t: f32) -> (f32, f32) {
    let (sin_t, cos_t) = t.sin_cos();
    let dx = -rx * sin_t;
    let dy = ry * cos_t;
    (cos_p * dx - sin_p * dy, sin_p * dx + cos_p * dy)
}

// ---------------------------------------------------------------------------
// Text & numeric helpers (zero `as` casts)
// ---------------------------------------------------------------------------

fn push_capped(dst: &mut String, s: &str, max: usize) {
    let room = max.saturating_sub(dst.len());
    if room > 0 {
        dst.push_str(arca_container::text::truncate_utf8(s, room));
    }
}

fn collapse_ws_opt(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut pending_space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn estimate_text_width(text: &str, size: f32, bold: bool) -> f32 {
    let factor = if bold { 0.62 } else { 0.55 };
    let mut total = 0.0f32;
    for c in text.chars() {
        total += match c {
            ' ' | '\t' => 0.30,
            'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '|' => 0.28,
            'm' | 'w' | 'M' | 'W' => 0.82,
            _ => factor,
        };
    }
    total * size
}

fn f32_to_u8(v: f32) -> u8 {
    let clamped = if v.is_finite() { v.clamp(0.0, 255.0) } else { 0.0 };
    let mut lo = 0u8;
    let mut hi = 255u8;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if f32::from(mid) <= clamped {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

fn f32_to_u16(v: f32) -> u16 {
    let clamped = if v.is_finite() { v.clamp(0.0, f32::from(u16::MAX)) } else { 0.0 };
    let mut lo = 0u16;
    let mut hi = u16::MAX;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if f32::from(mid) <= clamped {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewbox_and_units() {
        let policy = PreviewPolicy::default();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 200 100"><rect x="0" y="0" width="200" height="100" fill="teal"/></svg>"#;
        assert_eq!(page_count(svg, &policy).unwrap(), 1);
        let page = render_page(svg, 0, &policy).unwrap();
        assert!((page.width - (100.0 * 72.0 / 25.4)).abs() < 0.1);
        assert!((page.height - (50.0 * 72.0 / 25.4)).abs() < 0.1);
        assert!(!page.approximate);
        assert!(!page.truncated);
        assert!(page.prims.iter().any(|p| matches!(p, Prim::Path { fill: 0xFF00_8080, .. })));

        // Default size when omitted.
        let bare =
            br#"<svg xmlns="http://www.w3.org/2000/svg"><circle cx="10" cy="10" r="5"/></svg>"#;
        let p2 = render_page(bare, 0, &policy).unwrap();
        assert!((p2.width - 600.0).abs() < 0.1);
        assert!((p2.height - 450.0).abs() < 0.1);
        assert!(render_page(bare, 1, &policy).is_err());
    }

    #[test]
    fn shapes_and_rounded_rect() {
        let policy = PreviewPolicy::default();
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <rect x="0" y="0" width="40" height="20" rx="5" fill="#0B6B63"/>
            <circle cx="50" cy="50" r="10" fill="rgb(255, 0, 128)"/>
            <ellipse cx="20" cy="80" rx="10" ry="5" fill="#f00"/>
            <line x1="0" y1="0" x2="100" y2="100" stroke="#000" stroke-width="2"/>
            <polyline points="0,0 10,10 20,0" fill="none" stroke="navy"/>
            <polygon points="0,0 10,0 5,10" fill="currentColor"/>
        </svg>"##;
        let page = render_page(svg, 0, &policy).unwrap();
        let path_count = page.prims.iter().filter(|p| matches!(p, Prim::Path { .. })).count();
        assert_eq!(path_count, 6);
        assert!(
            page.prims
                .iter()
                .any(|p| matches!(p, Prim::Path { ops, .. } if ops.contains(&op::CURVE)))
        );
    }

    #[test]
    fn path_commands_including_compact_arcs() {
        let policy = PreviewPolicy::default();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <path d="M10 10 l10 0 H30 h5 V25 v5 C40 30 45 20 50 20 S60 10 65 20 Q70 5 75 20 T85 20 A10 10 0 0195 30 a5 5 0 10-5 5 Z" fill="none" stroke="black"/>
            <path d="M.5.5 L10-5" stroke="red"/>
        </svg>"#;
        let page = render_page(svg, 0, &policy).unwrap();
        let paths: Vec<_> = page.prims.iter().filter(|p| matches!(p, Prim::Path { .. })).collect();
        assert_eq!(paths.len(), 2);
        if let Some(Prim::Path { ops, .. }) = paths.first() {
            assert!(ops.contains(&op::MOVE));
            assert!(ops.contains(&op::LINE));
            assert!(ops.contains(&op::CURVE));
            assert!(ops.contains(&op::CLOSE));
            assert!(ops.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn transforms_inheritance_and_hidden() {
        let policy = PreviewPolicy::default();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <g fill="red" opacity="0.5" fill-rule="evenodd" transform="translate(10, 20) scale(2) rotate(45 5 5)">
                <rect x="0" y="0" width="10" height="10" style="fill: #00ff00; stroke: #000000"/>
                <rect x="0" y="0" width="10" height="10" display="none"/>
                <g display="none"><rect x="0" y="0" width="10" height="10"/></g>
                <g visibility="hidden"><rect x="0" y="0" width="10" height="10"/></g>
                <rect x="20" y="20" width="5" height="5"/>
            </g>
        </svg>"#;
        let page = render_page(svg, 0, &policy).unwrap();
        let paths: Vec<_> = page
            .prims
            .iter()
            .filter_map(|p| match p {
                Prim::Path { fill, even_odd, .. } => Some((*fill, *even_odd)),
                _ => None,
            })
            .collect();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].0, 0x8000_FF00);
        assert!(paths[0].1);
        assert_eq!(paths[1].0, 0x80FF_0000);
    }

    #[test]
    fn approximate_flag_and_doctype_rejection() {
        let policy = PreviewPolicy::default();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
            <defs><linearGradient id="g"><stop offset="0%"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/>
            <filter id="f"/>
        </svg>"#;
        let page = render_page(svg, 0, &policy).unwrap();
        assert!(page.approximate);

        let xxe = br#"<!DOCTYPE svg [<!ENTITY x "y">]><svg/>"#;
        assert!(render_page(xxe, 0, &policy).is_err());
        assert!(page_count(xxe, &policy).is_err());
    }

    #[test]
    fn max_prims_cap_sets_truncated() {
        let policy = PreviewPolicy::default();
        let mut svg =
            String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">"#);
        for _ in 0..(MAX_PRIMS + 5) {
            svg.push_str(r#"<rect width="1" height="1"/>"#);
        }
        svg.push_str("</svg>");
        let page = render_page(svg.as_bytes(), 0, &policy).unwrap();
        assert!(page.truncated);
        assert!(page.prims.len() <= MAX_PRIMS);
    }

    #[test]
    fn text_and_extract() {
        let policy = PreviewPolicy::default();
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
            <title>Diagram</title>
            <desc>Flow overview</desc>
            <script>ignored()</script>
            <style>.a { fill: red; }</style>
            <rect x="0" y="0" width="200" height="100" fill="white"/>
            <text x="100" y="50" text-anchor="middle" font-size="14" font-weight="bold" fill="#0B6B63">Hello <tspan>Arca</tspan></text>
        </svg>"##;
        let page = render_page(svg, 0, &policy).unwrap();
        assert!(
            page.prims.iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "Hello Arca"))
        );

        let mut sink = Sink::new(&policy);
        extract(svg, &mut sink).unwrap();
        let preview = sink.finish(crate::model::FileFormat::Svg);
        let dumped = format!("{preview:?}");
        assert!(dumped.contains("Diagram"));
        assert!(dumped.contains("Flow overview"));
        assert!(dumped.contains("Hello Arca"));
        assert!(!dumped.contains("ignored()"));
        assert!(!dumped.contains("fill: red"));
    }
}
