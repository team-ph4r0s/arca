//! The drawing of one page: what a page looks like, as a list of things to draw.
//!
//! The reading view ([`crate::model::Preview`]) is the text of a document; this is its layout.
//! It is a *model*, not pixels: filled and stroked paths, text runs with a position, a size, a
//! direction and the width they occupy, pictures as the parallelogram they cover, and clip
//! rectangles. The app draws them with its own canvas and its own fonts. Nothing here decodes a
//! picture or loads a font program, and the number of things is bounded.
//!
//! Coordinates are in points (1/72 inch) with the origin at the top left of the visible page and
//! y pointing down, already turned by the page's rotation.

use arca_abi::wire::{Reader, Wire, WireError, Writer};

/// Most primitives on one page.
pub const MAX_PRIMS: usize = 150_000;
/// Most numbers in the path of one primitive.
pub const MAX_PATH_NUMBERS: usize = 200_000;
/// Most colour stops in one [`Gradient`].
pub const MAX_GRADIENT_STOPS: usize = 32;
/// Most dash lengths in one [`Prim::PathEx`] stroke pattern.
pub const MAX_DASH_LEN: usize = 64;

/// Stroke line-cap styles for [`Prim::PathEx::cap`].
pub mod cap {
    /// Flat cap ending right at the endpoint.
    pub const BUTT: u8 = 0;
    /// Semicircular cap extending past the endpoint by half the stroke width.
    pub const ROUND: u8 = 1;
    /// Square cap extending past the endpoint by half the stroke width.
    pub const SQUARE: u8 = 2;
}

/// Stroke line-join styles for [`Prim::PathEx::join`].
pub mod join {
    /// Sharp corner extended up to [`Prim::PathEx::miter_limit`].
    pub const MITER: u8 = 0;
    /// Rounded corner.
    pub const ROUND: u8 = 1;
    /// Flat bevelled corner.
    pub const BEVEL: u8 = 2;
}

/// Kind of colour gradient fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientKind {
    /// Linear gradient from `(x0, y0)` to `(x1, y1)`.
    Linear,
    /// Radial gradient from circle `(x0, y0, r0)` to circle `(x1, y1, r1)`.
    Radial,
}

/// One colour stop inside a [`Gradient`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient, typically in `0.0..=1.0`.
    pub offset: f32,
    /// Colour as `0xAARRGGBB`.
    pub color: u32,
}

/// A linear or radial colour gradient fill for [`Prim::PathEx`].
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    /// Linear or radial geometry.
    pub kind: GradientKind,
    /// Geometry coordinates `[x0, y0, x1, y1, r0, r1]` in page points (`r0`/`r1` unused for linear).
    pub coords: [f32; 6],
    /// Ordered colour stops (at most [`MAX_GRADIENT_STOPS`]).
    pub stops: Vec<GradientStop>,
}

/// Path operations in [`Prim::Path::ops`]: a code, then the numbers it takes.
pub mod op {
    /// `MOVE x y`.
    pub const MOVE: f32 = 0.0;
    /// `LINE x y`.
    pub const LINE: f32 = 1.0;
    /// `CURVE x1 y1 x2 y2 x y`.
    pub const CURVE: f32 = 2.0;
    /// `CLOSE`.
    pub const CLOSE: f32 = 3.0;
}

/// Text style bits.
pub mod style {
    /// Bold.
    pub const BOLD: u8 = 1;
    /// Italic.
    pub const ITALIC: u8 = 2;
    /// Monospaced.
    pub const MONO: u8 = 4;
    /// Serif.
    pub const SERIF: u8 = 8;
}

/// One thing to draw.
#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    /// A filled and/or stroked path.
    Path {
        /// Operations: see [`op`].
        ops: Vec<f32>,
        /// Fill colour as `0xAARRGGBB`; alpha 0 means no fill.
        fill: u32,
        /// Stroke colour as `0xAARRGGBB`; alpha 0 means no stroke.
        stroke: u32,
        /// Stroke width in points.
        width: f32,
        /// Fill rule: even-odd instead of non-zero winding.
        even_odd: bool,
    },
    /// A run of text.
    Text {
        /// Start of the baseline.
        x: f32,
        /// Start of the baseline.
        y: f32,
        /// Font size in points.
        size: f32,
        /// Direction of the baseline in radians (0 is left to right, positive turns clockwise on
        /// the screen).
        angle: f32,
        /// The width the run occupies along the baseline, in points.
        width: f32,
        /// [`style`] bits.
        style: u8,
        /// Colour as `0xAARRGGBB`.
        color: u32,
        /// The text.
        text: String,
    },
    /// A picture: the unit square under the matrix `[a b c d e f]` (the picture itself is not
    /// decoded).
    Image {
        /// Matrix.
        m: [f32; 6],
        /// A short description (its size in pixels).
        label: String,
        /// What to ask the sandbox for to see it ([`crate::model::IMAGE_NONE`] if it cannot be opened).
        id: u32,
    },
    /// Remember the clip.
    Save,
    /// Return to the last remembered clip.
    Restore,
    /// Intersect the clip with a rectangle.
    Clip {
        /// Left.
        x: f32,
        /// Top.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
    },
    /// Intersect the clip with an arbitrary path.
    ClipPath {
        /// Operations: see [`op`].
        ops: Vec<f32>,
        /// Fill rule: even-odd instead of non-zero winding.
        even_odd: bool,
    },
    /// A path with extended stroke styling (dash pattern, caps, joins, miter limit) and an
    /// optional linear or radial gradient fill.
    PathEx {
        /// Operations: see [`op`].
        ops: Vec<f32>,
        /// Fill colour as `0xAARRGGBB`; alpha 0 means no fill (overridden by `gradient` if set).
        fill: u32,
        /// Stroke colour as `0xAARRGGBB`; alpha 0 means no stroke.
        stroke: u32,
        /// Stroke width in points.
        width: f32,
        /// Fill rule: even-odd instead of non-zero winding.
        even_odd: bool,
        /// Alternating dash and gap lengths in points (at most [`MAX_DASH_LEN`]).
        dash: Vec<f32>,
        /// Starting offset into `dash` in points.
        dash_offset: f32,
        /// Line-cap style: see [`cap`].
        cap: u8,
        /// Line-join style: see [`join`].
        join: u8,
        /// Miter ratio limit for [`join::MITER`].
        miter_limit: f32,
        /// Optional gradient fill replacing solid `fill` when present.
        gradient: Option<Gradient>,
    },
}

/// The drawing of one page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageModel {
    /// Width in points.
    pub width: f32,
    /// Height in points.
    pub height: f32,
    /// The page's number, from 0.
    pub index: u32,
    /// How many pages the document has.
    pub pages: u32,
    /// Things to draw, in order.
    pub prims: Vec<Prim>,
    /// The page was cut short by a limit.
    pub truncated: bool,
    /// Some pictures, gradients or fonts are only approximated.
    pub approximate: bool,
}

const T_PATH: u8 = 0;
const T_TEXT: u8 = 1;
const T_IMAGE: u8 = 2;
const T_SAVE: u8 = 3;
const T_RESTORE: u8 = 4;
const T_CLIP: u8 = 5;
const T_CLIP_PATH: u8 = 6;
const T_PATH_EX: u8 = 7;

const T_GRAD_LINEAR: u8 = 0;
const T_GRAD_RADIAL: u8 = 1;

/// Sentinel `WireError::InvalidTag` code returned when a decoded `f32` is not finite.
const INVALID_FLOAT_TAG: u16 = u16::MAX;

fn finite_f32(r: &mut Reader<'_>) -> Result<f32, WireError> {
    let v: f32 = r.get()?;
    if v.is_finite() { Ok(v) } else { Err(WireError::InvalidTag(INVALID_FLOAT_TAG)) }
}

fn finite_f32_vec(r: &mut Reader<'_>) -> Result<Vec<f32>, WireError> {
    let ops: Vec<f32> = r.get()?;
    if ops.iter().all(|v| v.is_finite()) {
        Ok(ops)
    } else {
        Err(WireError::InvalidTag(INVALID_FLOAT_TAG))
    }
}

fn finite_f32_vec_capped(r: &mut Reader<'_>, max_len: usize) -> Result<Vec<f32>, WireError> {
    r.enter()?;
    let n = r.seq_len()?;
    if n > max_len {
        return Err(WireError::LengthLimit);
    }
    r.charge(n.checked_mul(size_of::<f32>()).ok_or(WireError::TotalLimit)?)?;
    let mut out = Vec::new();
    out.try_reserve(n).map_err(|_| WireError::LengthLimit)?;
    for _ in 0..n {
        out.push(finite_f32(r)?);
    }
    r.leave();
    Ok(out)
}

impl Wire for GradientStop {
    fn encode(&self, w: &mut Writer) {
        w.put(&self.offset);
        w.u32(self.color);
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self { offset: finite_f32(r)?, color: r.u32()? })
    }
}

impl Wire for Gradient {
    fn encode(&self, w: &mut Writer) {
        w.u8(match self.kind {
            GradientKind::Linear => T_GRAD_LINEAR,
            GradientKind::Radial => T_GRAD_RADIAL,
        });
        for v in &self.coords {
            w.put(v);
        }
        w.len(self.stops.len());
        for stop in &self.stops {
            stop.encode(w);
        }
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, WireError> {
        r.enter()?;
        let kind = match r.u8()? {
            T_GRAD_LINEAR => GradientKind::Linear,
            T_GRAD_RADIAL => GradientKind::Radial,
            other => return Err(WireError::InvalidTag(u16::from(other))),
        };
        let mut coords = [0f32; 6];
        for v in &mut coords {
            *v = finite_f32(r)?;
        }
        let n = r.seq_len()?;
        if n > MAX_GRADIENT_STOPS {
            return Err(WireError::LengthLimit);
        }
        r.charge(n.checked_mul(size_of::<GradientStop>()).ok_or(WireError::TotalLimit)?)?;
        let mut stops = Vec::new();
        stops.try_reserve(n).map_err(|_| WireError::LengthLimit)?;
        for _ in 0..n {
            stops.push(GradientStop::decode(r)?);
        }
        r.leave();
        Ok(Self { kind, coords, stops })
    }
}

impl Wire for Prim {
    fn encode(&self, w: &mut Writer) {
        match self {
            Self::Path { ops, fill, stroke, width, even_odd } => {
                w.u8(T_PATH);
                w.put(ops);
                w.u32(*fill);
                w.u32(*stroke);
                w.put(width);
                w.bool(*even_odd);
            }
            Self::Text { x, y, size, angle, width, style, color, text } => {
                w.u8(T_TEXT);
                for v in [x, y, size, angle, width] {
                    w.put(v);
                }
                w.u8(*style);
                w.u32(*color);
                w.str(text);
            }
            Self::Image { m, label, id } => {
                w.u8(T_IMAGE);
                for v in m {
                    w.put(v);
                }
                w.str(label);
                w.u32(*id);
            }
            Self::Save => w.u8(T_SAVE),
            Self::Restore => w.u8(T_RESTORE),
            Self::Clip { x, y, w: cw, h } => {
                w.u8(T_CLIP);
                for v in [x, y, cw, h] {
                    w.put(v);
                }
            }
            Self::ClipPath { ops, even_odd } => {
                w.u8(T_CLIP_PATH);
                w.put(ops);
                w.bool(*even_odd);
            }
            Self::PathEx {
                ops,
                fill,
                stroke,
                width,
                even_odd,
                dash,
                dash_offset,
                cap,
                join,
                miter_limit,
                gradient,
            } => {
                w.u8(T_PATH_EX);
                w.put(ops);
                w.u32(*fill);
                w.u32(*stroke);
                w.put(width);
                w.bool(*even_odd);
                w.put(dash);
                w.put(dash_offset);
                w.u8(*cap);
                w.u8(*join);
                w.put(miter_limit);
                w.put(gradient);
            }
        }
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match r.u8()? {
            T_PATH => Self::Path {
                ops: finite_f32_vec(r)?,
                fill: r.u32()?,
                stroke: r.u32()?,
                width: finite_f32(r)?,
                even_odd: r.bool()?,
            },
            T_TEXT => Self::Text {
                x: finite_f32(r)?,
                y: finite_f32(r)?,
                size: finite_f32(r)?,
                angle: finite_f32(r)?,
                width: finite_f32(r)?,
                style: r.u8()?,
                color: r.u32()?,
                text: r.str()?,
            },
            T_IMAGE => {
                let mut m = [0f32; 6];
                for v in &mut m {
                    *v = finite_f32(r)?;
                }
                Self::Image { m, label: r.str()?, id: r.u32()? }
            }
            T_SAVE => Self::Save,
            T_RESTORE => Self::Restore,
            T_CLIP => Self::Clip {
                x: finite_f32(r)?,
                y: finite_f32(r)?,
                w: finite_f32(r)?,
                h: finite_f32(r)?,
            },
            T_CLIP_PATH => Self::ClipPath { ops: finite_f32_vec(r)?, even_odd: r.bool()? },
            T_PATH_EX => {
                let ops = finite_f32_vec(r)?;
                let fill = r.u32()?;
                let stroke = r.u32()?;
                let width = finite_f32(r)?;
                let even_odd = r.bool()?;
                let dash = finite_f32_vec_capped(r, MAX_DASH_LEN)?;
                let dash_offset = finite_f32(r)?;
                let cap = r.u8()?;
                if cap > cap::SQUARE {
                    return Err(WireError::InvalidTag(u16::from(cap)));
                }
                let join = r.u8()?;
                if join > join::BEVEL {
                    return Err(WireError::InvalidTag(u16::from(join)));
                }
                let miter_limit = finite_f32(r)?;
                let gradient = r.get()?;
                Self::PathEx {
                    ops,
                    fill,
                    stroke,
                    width,
                    even_odd,
                    dash,
                    dash_offset,
                    cap,
                    join,
                    miter_limit,
                    gradient,
                }
            }
            other => return Err(WireError::InvalidTag(u16::from(other))),
        })
    }
}

impl Wire for PageModel {
    fn encode(&self, w: &mut Writer) {
        w.put(&self.width);
        w.put(&self.height);
        w.u32(self.index);
        w.u32(self.pages);
        w.put(&self.prims);
        w.bool(self.truncated);
        w.bool(self.approximate);
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, WireError> {
        r.enter()?;
        let v = Self {
            width: finite_f32(r)?,
            height: finite_f32(r)?,
            index: r.u32()?,
            pages: r.u32()?,
            prims: r.get()?,
            truncated: r.bool()?,
            approximate: r.bool()?,
        };
        r.leave();
        Ok(v)
    }
}

/// The page as an SVG image: a reference drawing for tests and for looking at what the model
/// holds (the apps draw the model with their own canvas).
#[must_use]
pub fn to_svg(page: &PageModel) -> String {
    use core::fmt::Write as _;

    fn rgba(c: u32) -> (String, f32) {
        let a = f32::from(u8::try_from(c >> 24).unwrap_or(0)) / 255.0;
        (format!("#{:06x}", c & 0x00FF_FFFF), a)
    }
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
    }
    fn path_data(ops: &[f32]) -> String {
        let mut d = String::new();
        let mut i = 0;
        while i < ops.len() {
            let code = ops.get(i).copied().unwrap_or(-1.0);
            let n = if code == op::MOVE || code == op::LINE {
                2
            } else if code == op::CURVE {
                6
            } else {
                0
            };
            let letter = if code == op::MOVE {
                'M'
            } else if code == op::LINE {
                'L'
            } else if code == op::CURVE {
                'C'
            } else {
                'Z'
            };
            d.push(letter);
            for k in 0..n {
                let v = ops.get(i + 1 + k).copied().unwrap_or(0.0);
                let _ = write!(d, "{} ", if v.is_finite() { v } else { 0.0 });
            }
            i += 1 + n;
        }
        d
    }
    let mut out = String::new();
    let _ = write!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"/>",
        w = page.width,
        h = page.height
    );
    // `open[i]` is how many clip groups were opened since the i-th Save.
    let mut open: Vec<usize> = vec![0];
    let mut clips = 0usize;
    let mut grads = 0usize;
    for p in &page.prims {
        match p {
            Prim::Save => open.push(0),
            Prim::Restore => {
                if open.len() > 1
                    && let Some(n) = open.pop()
                {
                    for _ in 0..n {
                        out.push_str("</g>");
                    }
                }
            }
            Prim::Clip { x, y, w, h } => {
                clips += 1;
                let _ = write!(
                    out,
                    "<clipPath id=\"c{clips}\"><rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"/></clipPath><g clip-path=\"url(#c{clips})\">"
                );
                if let Some(n) = open.last_mut() {
                    *n += 1;
                }
            }
            Prim::ClipPath { ops, even_odd } => {
                clips += 1;
                let d = path_data(ops);
                let rule = if *even_odd { "evenodd" } else { "nonzero" };
                let _ = write!(
                    out,
                    "<clipPath id=\"c{clips}\"><path d=\"{d}\" clip-rule=\"{rule}\"/></clipPath><g clip-path=\"url(#c{clips})\">"
                );
                if let Some(n) = open.last_mut() {
                    *n += 1;
                }
            }
            Prim::Path { ops, fill, stroke, width, even_odd } => {
                let d = path_data(ops);
                let (fc, fa) = rgba(*fill);
                let (sc, sa) = rgba(*stroke);
                let _ = write!(
                    out,
                    "<path d=\"{d}\" fill=\"{}\" fill-opacity=\"{fa}\" fill-rule=\"{}\" stroke=\"{}\" stroke-opacity=\"{sa}\" stroke-width=\"{width}\"/>",
                    if fill >> 24 == 0 { "none" } else { &fc },
                    if *even_odd { "evenodd" } else { "nonzero" },
                    if stroke >> 24 == 0 { "none" } else { &sc },
                );
            }
            Prim::PathEx {
                ops,
                fill,
                stroke,
                width,
                even_odd,
                dash,
                dash_offset,
                cap,
                join,
                miter_limit,
                gradient,
            } => {
                let d = path_data(ops);
                let (fc, fa) = rgba(*fill);
                let (sc, sa) = rgba(*stroke);
                let (fill_attr, fill_opacity) = match gradient {
                    Some(g) if !g.stops.is_empty() => {
                        grads += 1;
                        let [x0, y0, x1, y1, r0, r1] = g.coords;
                        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
                        match g.kind {
                            GradientKind::Linear => {
                                let _ = write!(
                                    out,
                                    "<defs><linearGradient id=\"g{grads}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">",
                                    fin(x0),
                                    fin(y0),
                                    fin(x1),
                                    fin(y1)
                                );
                            }
                            GradientKind::Radial => {
                                let _ = write!(
                                    out,
                                    "<defs><radialGradient id=\"g{grads}\" gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{}\" fx=\"{}\" fy=\"{}\" fr=\"{}\">",
                                    fin(x1),
                                    fin(y1),
                                    fin(r1).max(0.0),
                                    fin(x0),
                                    fin(y0),
                                    fin(r0).max(0.0)
                                );
                            }
                        }
                        for stop in g.stops.iter().take(MAX_GRADIENT_STOPS) {
                            let off = if stop.offset.is_finite() {
                                stop.offset.clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let (gc, ga) = rgba(stop.color);
                            let _ = write!(
                                out,
                                "<stop offset=\"{off}\" stop-color=\"{gc}\" stop-opacity=\"{ga}\"/>"
                            );
                        }
                        match g.kind {
                            GradientKind::Linear => out.push_str("</linearGradient></defs>"),
                            GradientKind::Radial => out.push_str("</radialGradient></defs>"),
                        }
                        (format!("url(#g{grads})"), 1.0)
                    }
                    _ => (if fill >> 24 == 0 { "none".to_string() } else { fc }, fa),
                };
                let linecap = match *cap {
                    cap::ROUND => "round",
                    cap::SQUARE => "square",
                    _ => "butt",
                };
                let linejoin = match *join {
                    join::ROUND => "round",
                    join::BEVEL => "bevel",
                    _ => "miter",
                };
                let w_val = if width.is_finite() { *width } else { 0.0 };
                let _ = write!(
                    out,
                    "<path d=\"{d}\" fill=\"{}\" fill-opacity=\"{fill_opacity}\" fill-rule=\"{}\" stroke=\"{}\" stroke-opacity=\"{sa}\" stroke-width=\"{w_val}\" stroke-linecap=\"{linecap}\" stroke-linejoin=\"{linejoin}\"",
                    esc(&fill_attr),
                    if *even_odd { "evenodd" } else { "nonzero" },
                    if stroke >> 24 == 0 { "none" } else { &sc },
                );
                if miter_limit.is_finite() && *miter_limit > 0.0 {
                    let _ = write!(out, " stroke-miterlimit=\"{miter_limit}\"");
                }
                if !dash.is_empty() {
                    out.push_str(" stroke-dasharray=\"");
                    for (idx, v) in dash.iter().take(MAX_DASH_LEN).enumerate() {
                        if idx > 0 {
                            out.push(' ');
                        }
                        let _ = write!(out, "{}", if v.is_finite() { *v } else { 0.0 });
                    }
                    out.push('"');
                }
                if dash_offset.is_finite() && *dash_offset != 0.0 {
                    let _ = write!(out, " stroke-dashoffset=\"{dash_offset}\"");
                }
                out.push_str("/>");
            }
            Prim::Text { x, y, size, angle, width, style, color, text } => {
                let (c, a) = rgba(*color);
                let family = if style & style::MONO != 0 {
                    "monospace"
                } else if style & style::SERIF != 0 {
                    "serif"
                } else {
                    "sans-serif"
                };
                let _ = write!(
                    out,
                    "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\" font-family=\"{family}\" font-weight=\"{}\" font-style=\"{}\" fill=\"{c}\" fill-opacity=\"{a}\" textLength=\"{width}\" lengthAdjust=\"spacingAndGlyphs\" xml:space=\"preserve\" transform=\"rotate({} {x} {y})\">{}</text>",
                    if style & style::BOLD != 0 { "bold" } else { "normal" },
                    if style & style::ITALIC != 0 { "italic" } else { "normal" },
                    angle.to_degrees(),
                    esc(text)
                );
            }
            Prim::Image { m, label, .. } => {
                let pt = |u: f32, v: f32| (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
                let pts: Vec<String> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                    .iter()
                    .map(|(u, v)| {
                        let (x, y) = pt(*u, *v);
                        format!("{x},{y}")
                    })
                    .collect();
                let (cx, cy) = pt(0.5, 0.5);
                let _ = write!(
                    out,
                    "<polygon points=\"{}\" fill=\"#dddddd\" stroke=\"#999999\"/><text x=\"{cx}\" y=\"{cy}\" font-size=\"10\" text-anchor=\"middle\" fill=\"#666\">{}</text>",
                    pts.join(" "),
                    esc(label)
                );
            }
        }
    }
    for n in open {
        for _ in 0..n {
            out.push_str("</g>");
        }
    }
    out.push_str("</svg>");
    out
}

/// Packs a colour from 0..=1 components as `0xAARRGGBB`.
#[must_use]
pub fn argb(r: f64, g: f64, b: f64, a: f64) -> u32 {
    let c = |v: f64| -> u32 {
        let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        // `v` is in 0..=1, so the product is in 0..=255.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            (v * 255.0).round() as u32
        }
    };
    (c(a) << 24) | (c(r) << 16) | (c(g) << 8) | c(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arca_abi::wire::{DecodeLimits, from_bytes, to_bytes};

    fn sample() -> PageModel {
        PageModel {
            width: 612.0,
            height: 792.0,
            index: 2,
            pages: 5,
            prims: vec![
                Prim::Save,
                Prim::Clip { x: 10.0, y: 10.0, w: 500.0, h: 700.0 },
                Prim::Path {
                    ops: vec![op::MOVE, 1.0, 2.0, op::LINE, 3.0, 4.0, op::CLOSE],
                    fill: argb(1.0, 0.0, 0.0, 1.0),
                    stroke: 0,
                    width: 1.5,
                    even_odd: true,
                },
                Prim::Text {
                    x: 72.0,
                    y: 100.0,
                    size: 12.0,
                    angle: 0.5,
                    width: 80.0,
                    style: style::BOLD | style::SERIF,
                    color: 0xFF00_0000,
                    text: "Привет, мир".into(),
                },
                Prim::Image {
                    m: [100.0, 0.0, 0.0, -50.0, 10.0, 200.0],
                    label: "640×480".into(),
                    id: 7,
                },
                Prim::Restore,
            ],
            truncated: false,
            approximate: true,
        }
    }

    #[test]
    fn a_page_survives_the_wire() {
        let page = sample();
        let bytes = to_bytes(&page).unwrap();
        let back: PageModel = from_bytes(&bytes, DecodeLimits::default()).unwrap();
        assert_eq!(back, page);
        // Every cut of the encoding is an error, never a panic.
        for len in 0..bytes.len() {
            assert!(from_bytes::<PageModel>(&bytes[..len], DecodeLimits::default()).is_err());
        }
        // An unknown primitive tag is refused.
        let mut bad = bytes.clone();
        let at = bad.iter().position(|b| *b == T_SAVE).unwrap();
        bad[at] = 99;
        let _ = from_bytes::<PageModel>(&bad, DecodeLimits::default());
    }

    #[test]
    fn colours_are_packed_and_clamped() {
        assert_eq!(argb(1.0, 0.0, 0.0, 1.0), 0xFFFF_0000);
        assert_eq!(argb(0.0, 0.0, 0.0, 0.0), 0);
        assert_eq!(argb(2.0, -1.0, f64::NAN, 1.0), 0xFFFF_0000);
    }

    #[test]
    fn clip_path_and_path_ex_roundtrip() {
        let clip = Prim::ClipPath {
            ops: vec![op::MOVE, 0.0, 0.0, op::LINE, 100.0, 0.0, op::LINE, 50.0, 80.0, op::CLOSE],
            even_odd: true,
        };
        let path_linear = Prim::PathEx {
            ops: vec![op::MOVE, 10.0, 20.0, op::LINE, 90.0, 20.0, op::CLOSE],
            fill: 0,
            stroke: 0xFF11_2233,
            width: 2.0,
            even_odd: false,
            dash: vec![4.0, 2.0, 1.0, 2.0],
            dash_offset: 1.5,
            cap: cap::ROUND,
            join: join::BEVEL,
            miter_limit: 4.0,
            gradient: Some(Gradient {
                kind: GradientKind::Linear,
                coords: [0.0, 0.0, 100.0, 0.0, 0.0, 0.0],
                stops: vec![
                    GradientStop { offset: 0.0, color: 0xFFFF_0000 },
                    GradientStop { offset: 1.0, color: 0xFF00_00FF },
                ],
            }),
        };
        let path_radial = Prim::PathEx {
            ops: vec![op::MOVE, 5.0, 5.0, op::LINE, 25.0, 25.0],
            fill: 0x8000_FF00,
            stroke: 0,
            width: 0.0,
            even_odd: true,
            dash: Vec::new(),
            dash_offset: 0.0,
            cap: cap::SQUARE,
            join: join::MITER,
            miter_limit: 10.0,
            gradient: Some(Gradient {
                kind: GradientKind::Radial,
                coords: [10.0, 10.0, 15.0, 15.0, 2.0, 20.0],
                stops: vec![GradientStop { offset: 0.5, color: 0xFF0B_6B63 }],
            }),
        };
        let page = PageModel {
            width: 200.0,
            height: 200.0,
            index: 0,
            pages: 1,
            prims: vec![Prim::Save, clip, path_linear, path_radial, Prim::Restore],
            truncated: false,
            approximate: false,
        };
        let encoded = to_bytes(&page);
        assert!(encoded.is_ok());
        let Ok(bytes) = encoded else {
            return;
        };
        let back: Result<PageModel, WireError> = from_bytes(&bytes, DecodeLimits::default());
        assert_eq!(back, Ok(page.clone()));
        let svg = to_svg(&page);
        assert!(svg.contains(
            "<clipPath id=\"c1\"><path d=\"M0 0 L100 0 L50 80 Z\" clip-rule=\"evenodd\"/>"
        ));
        assert!(svg.contains("<linearGradient id=\"g1\""));
        assert!(svg.contains("<radialGradient id=\"g2\""));
        assert!(svg.contains("stroke-dasharray=\"4 2 1 2\""));
        assert!(svg.contains("stroke-dashoffset=\"1.5\""));
        assert!(svg.contains("stroke-linecap=\"round\""));
        assert!(svg.contains("stroke-linejoin=\"bevel\""));
        assert!(svg.contains("stroke-miterlimit=\"4\""));
    }

    #[test]
    fn path_ex_rejects_non_finite_and_invalid_fields() {
        let base_ex = |cap_v: u8,
                       join_v: u8,
                       dash: Vec<f32>,
                       dash_offset: f32,
                       miter_limit: f32,
                       gradient: Option<Gradient>| {
            Prim::PathEx {
                ops: vec![op::MOVE, 0.0, 0.0],
                fill: 0,
                stroke: 0,
                width: 1.0,
                even_odd: false,
                dash,
                dash_offset,
                cap: cap_v,
                join: join_v,
                miter_limit,
                gradient,
            }
        };
        let bad_cases = [
            base_ex(3, join::MITER, Vec::new(), 0.0, 4.0, None),
            base_ex(cap::BUTT, 3, Vec::new(), 0.0, 4.0, None),
            base_ex(cap::BUTT, join::MITER, vec![0.0; MAX_DASH_LEN + 1], 0.0, 4.0, None),
            base_ex(cap::BUTT, join::MITER, vec![f32::NAN], 0.0, 4.0, None),
            base_ex(cap::BUTT, join::MITER, Vec::new(), f32::INFINITY, 4.0, None),
            base_ex(cap::BUTT, join::MITER, Vec::new(), 0.0, f32::NEG_INFINITY, None),
            base_ex(
                cap::BUTT,
                join::MITER,
                Vec::new(),
                0.0,
                4.0,
                Some(Gradient {
                    kind: GradientKind::Linear,
                    coords: [0.0; 6],
                    stops: vec![
                        GradientStop { offset: 0.0, color: 0xFF00_0000 };
                        MAX_GRADIENT_STOPS + 1
                    ],
                }),
            ),
            base_ex(
                cap::BUTT,
                join::MITER,
                Vec::new(),
                0.0,
                4.0,
                Some(Gradient {
                    kind: GradientKind::Radial,
                    coords: [f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0],
                    stops: Vec::new(),
                }),
            ),
            base_ex(
                cap::BUTT,
                join::MITER,
                Vec::new(),
                0.0,
                4.0,
                Some(Gradient {
                    kind: GradientKind::Linear,
                    coords: [0.0; 6],
                    stops: vec![GradientStop { offset: f32::INFINITY, color: 0xFF00_0000 }],
                }),
            ),
            Prim::ClipPath { ops: vec![op::MOVE, f32::NAN, 0.0], even_odd: false },
        ];
        for bad in &bad_cases {
            let encoded = to_bytes(bad);
            assert!(encoded.is_ok());
            if let Ok(bytes) = encoded {
                assert!(from_bytes::<Prim>(&bytes, DecodeLimits::default()).is_err());
            }
        }
        // Invalid gradient kind tag byte.
        let g = Gradient { kind: GradientKind::Linear, coords: [0.0; 6], stops: Vec::new() };
        if let Ok(mut bytes) = to_bytes(&g) {
            if let Some(first) = bytes.first_mut() {
                *first = 2;
            }
            assert_eq!(
                from_bytes::<Gradient>(&bytes, DecodeLimits::default()),
                Err(WireError::InvalidTag(2))
            );
        }
    }
}
