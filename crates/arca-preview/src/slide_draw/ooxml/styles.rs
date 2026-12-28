//! Theme, colours, fills, gradients, line styles, text-style levels and slide backgrounds for
//! PresentationML (`.pptx` and its variants).

use std::collections::BTreeMap;

use super::super::{Align, Canvas, Mat, Node, f32c, fade, family_of, fin, from_hsl, num, to_hsl};
use crate::model::IMAGE_NONE;
use crate::page::{
    Gradient, GradientKind, GradientStop, MAX_DASH_LEN, MAX_GRADIENT_STOPS, cap, join,
};
use crate::symbols::{self, SymbolFont};

/// The colours of the Office theme, for a presentation without a readable one.
pub(super) const DEFAULT_COLORS: [u32; 12] = [
    0xFF00_0000,
    0xFFFF_FFFF,
    0xFF1F_497D,
    0xFFEE_ECE1,
    0xFF4F_81BD,
    0xFFC0_504D,
    0xFF9B_BB59,
    0xFF80_64A2,
    0xFF4B_ACC6,
    0xFFF7_9646,
    0xFF00_00FF,
    0xFF80_0080,
];

// ---- small readers ---------------------------------------------------------------------------

/// A length in EMU as points.
pub(super) fn emu_pt(v: Option<&str>) -> f64 {
    let n = v.and_then(num).unwrap_or(0.0);
    fin(n.clamp(-1.0e11, 1.0e11) / 12_700.0)
}

/// A percentage in 1/100000 as a fraction.
pub(super) fn frac(v: Option<&str>) -> Option<f64> {
    v.and_then(num).map(|n| n.clamp(-1.0e9, 1.0e9) / 100_000.0)
}

pub(super) fn on(v: Option<&str>) -> bool {
    matches!(v.map(str::trim), Some("1" | "true" | "on"))
}

pub(super) fn off(v: Option<&str>) -> bool {
    matches!(v.map(str::trim), Some("0" | "false" | "off"))
}

pub(super) fn hex6(s: &str) -> Option<u32> {
    let s = s.trim();
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
        .map(|v| 0xFF00_0000 | v)
}

fn preset_color(name: &str) -> Option<u32> {
    let v = match name {
        "black" => 0x00_0000,
        "white" => 0xFF_FFFF,
        "red" => 0xFF_0000,
        "green" => 0x00_8000,
        "lime" => 0x00_FF00,
        "blue" => 0x00_00FF,
        "yellow" => 0xFF_FF00,
        "cyan" | "aqua" => 0x00_FFFF,
        "magenta" | "fuchsia" => 0xFF_00FF,
        "gray" | "grey" => 0x80_8080,
        "dkGray" | "dkGrey" => 0xA9_A9A9,
        "ltGray" | "ltGrey" => 0xD3_D3D3,
        "orange" => 0xFF_A500,
        "purple" => 0x80_0080,
        "brown" => 0xA5_2A2A,
        "pink" => 0xFF_C0CB,
        "navy" => 0x00_0080,
        "maroon" => 0x80_0000,
        _ => return None,
    };
    Some(0xFF00_0000 | v)
}

/// Slot of a theme colour name in [`Look::colors`].
pub(super) fn slot(name: &str) -> Option<usize> {
    Some(match name {
        "dk1" => 0,
        "lt1" => 1,
        "dk2" => 2,
        "lt2" => 3,
        "accent1" => 4,
        "accent2" => 5,
        "accent3" => 6,
        "accent4" => 7,
        "accent5" => 8,
        "accent6" => 9,
        "hlink" => 10,
        "folHlink" => 11,
        _ => return None,
    })
}

pub(super) fn channels(c: u32) -> [f64; 3] {
    [
        f64::from((c >> 16) & 255) / 255.0,
        f64::from((c >> 8) & 255) / 255.0,
        f64::from(c & 255) / 255.0,
    ]
}

pub(super) fn pack(rgb: [f64; 3], alpha: f64) -> u32 {
    crate::page::argb(rgb[0], rgb[1], rgb[2], alpha)
}

// ---- gradients and dashes --------------------------------------------------------------------

/// Geometry of a parsed `a:gradFill` before mapping to page points.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum GradGeom {
    /// Linear gradient whose angle is in degrees clockwise from `+x`.
    Linear { angle_deg: f64 },
    /// Radial gradient (`circle`, `rect` or `shape`) with normalized `fillToRect` insets.
    Radial { l: f64, t: f64, r: f64, b: f64 },
}

/// A parsed `a:gradFill` with at least two valid colour stops.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GradFill {
    pub(super) geom: GradGeom,
    pub(super) stops: Vec<(f64, u32)>,
}

impl GradFill {
    /// First stop colour, used as a flat fallback for renderers without gradient support.
    pub(super) fn first_color(&self) -> u32 {
        self.stops.first().map_or(0, |&(_, c)| c)
    }

    /// Maps the gradient from shape-local `0..w × 0..h` coordinates into page points via `m`.
    pub(super) fn to_gradient(&self, w: f64, h: f64, m: &Mat, opacity: f64) -> Option<Gradient> {
        if self.stops.len() < 2 {
            return None;
        }
        let stops: Vec<GradientStop> = self
            .stops
            .iter()
            .take(MAX_GRADIENT_STOPS)
            .filter(|&&(pos, _)| pos.is_finite())
            .map(|&(pos, col)| GradientStop {
                offset: f32c(pos.clamp(0.0, 1.0)),
                color: fade(col, opacity),
            })
            .collect();
        if stops.len() < 2 {
            return None;
        }
        let (kind, coords) = match self.geom {
            GradGeom::Linear { angle_deg } => {
                let rad = if angle_deg.is_finite() { angle_deg.to_radians() } else { 0.0 };
                let (s, c) = rad.sin_cos();
                let (cx, cy) = (w * 0.5, h * 0.5);
                let half = 0.5 * (c.abs() * w + s.abs() * h);
                let (x0, y0) = m.apply(cx - c * half, cy - s * half);
                let (x1, y1) = m.apply(cx + c * half, cy + s * half);
                (GradientKind::Linear, [f32c(x0), f32c(y0), f32c(x1), f32c(y1), 0.0, 0.0])
            }
            GradGeom::Radial { l, t, r, b } => {
                let fx = ((l + (1.0 - r)) * 0.5).clamp(0.0, 1.0) * w;
                let fy = ((t + (1.0 - b)) * 0.5).clamp(0.0, 1.0) * h;
                let r_shape = fx.max(w - fx).hypot(fy.max(h - fy));
                let (sx, sy) = m.axis_scales();
                let r_page = (r_shape * sx.max(sy)).max(0.0);
                let (px, py) = m.apply(fx, fy);
                (GradientKind::Radial, [f32c(px), f32c(py), f32c(px), f32c(py), 0.0, f32c(r_page)])
            }
        };
        if !coords.iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(Gradient { kind, coords, stops })
    }
}

/// Resolved stroke styling for a shape outline.
#[derive(Debug, Clone, Default)]
pub(super) struct LineStyle {
    pub(super) color: u32,
    pub(super) width: f64,
    pub(super) dash: Vec<f32>,
    pub(super) cap: u8,
    pub(super) join: u8,
    pub(super) miter_limit: f32,
}

/// Dash/gap multipliers (in stroke-width units) for an OOXML `a:prstDash` value.
pub(super) fn dash_preset(name: &str) -> Option<&'static [f32]> {
    Some(match name.trim() {
        "dash" => &[4.0, 3.0],
        "sysDash" => &[3.0, 1.0],
        "dot" => &[1.0, 3.0],
        "sysDot" => &[1.0, 1.0],
        "dashDot" => &[4.0, 3.0, 1.0, 3.0],
        "sysDashDot" => &[3.0, 1.0, 1.0, 1.0],
        "lgDash" => &[8.0, 3.0],
        "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
        "lgDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        "sysDashDotDot" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        _ => return None,
    })
}

/// Scales a unit dash preset by stroke width, clamped to positive finite values.
pub(super) fn scale_dash(preset: &[f32], width: f64) -> Vec<f32> {
    let w = if width.is_finite() { width.clamp(0.5, 1_000.0) } else { 0.75 };
    preset
        .iter()
        .take(MAX_DASH_LEN)
        .map(|&m| {
            let v = f64::from(m) * w;
            f32c(if v.is_finite() { v.clamp(0.25, 10_000.0) } else { 1.0 })
        })
        .collect()
}

/// Maps `a:ln/@cap` to [`crate::page::cap`].
pub(super) fn line_cap(ln: &Node) -> u8 {
    match ln.attr("cap").map(str::trim) {
        Some("rnd" | "round") => cap::ROUND,
        Some("sq" | "square") => cap::SQUARE,
        _ => cap::BUTT,
    }
}

/// Maps `a:round` / `a:bevel` / `a:miter` children of `a:ln` to `(join, miter_limit)`.
pub(super) fn line_join(ln: &Node) -> (u8, f32) {
    if ln.child("round").is_some() {
        (join::ROUND, 4.0)
    } else if ln.child("bevel").is_some() {
        (join::BEVEL, 4.0)
    } else if let Some(m) = ln.child("miter") {
        let lim = frac(m.attr("lim"))
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(8.0, |v| v.clamp(1.0, 100.0));
        (join::MITER, f32c(lim))
    } else {
        (join::MITER, 4.0)
    }
}

// ---- text properties -------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Sp {
    Pct(f64),
    Pts(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Bu {
    None,
    Char(String),
    Auto(String, u32),
}

/// The properties one level of a text style can set; `None` is "not set here".
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Lvl {
    pub(super) size: Option<f64>,
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) underline: Option<bool>,
    pub(super) strike: Option<bool>,
    pub(super) color: Option<u32>,
    pub(super) mono: Option<bool>,
    pub(super) serif: Option<bool>,
    pub(super) shift: Option<i8>,
    pub(super) algn: Option<Align>,
    pub(super) mar_l: Option<f64>,
    pub(super) indent: Option<f64>,
    pub(super) bullet: Option<Bu>,
    pub(super) before: Option<Sp>,
    pub(super) after: Option<Sp>,
    pub(super) line: Option<Sp>,
    /// The symbol font of the Latin typeface (`Some(None)`: an ordinary font is set).
    pub(super) sym: Option<Option<SymbolFont>>,
    /// The symbol font of the bullet (`Some(None)`: the bullet follows the text).
    pub(super) bu_font: Option<Option<SymbolFont>>,
    pub(super) bu_color: Option<u32>,
    /// The size of the bullet as a fraction of the text's.
    pub(super) bu_pct: Option<f64>,
    /// The size of the bullet in points.
    pub(super) bu_pts: Option<f64>,
    pub(super) caps: Option<bool>,
    pub(super) rtl: Option<bool>,
}

impl Lvl {
    /// Lets the properties set in `o` win.
    pub(super) fn over(&mut self, o: &Self) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f.clone_from(&o.$f); } )* };
        }
        take!(
            size, bold, italic, underline, strike, color, mono, serif, shift, algn, mar_l, indent,
            bullet, before, after, line, sym, bu_font, bu_color, bu_pct, bu_pts, caps, rtl
        );
    }
}

pub(super) type Levels = [Lvl; 9];

pub(super) fn no_levels() -> Levels {
    std::array::from_fn(|_| Lvl::default())
}

// ---- the look: theme, colour map, text styles --------------------------------------------------

pub(super) struct Look {
    pub(super) colors: [u32; 12],
    pub(super) map: Vec<(String, String)>,
    pub(super) major: String,
    pub(super) minor: String,
    pub(super) fills: Vec<Node>,
    pub(super) bg_fills: Vec<Node>,
    pub(super) lines: Vec<Node>,
    pub(super) default_lvls: Levels,
    pub(super) title: Levels,
    pub(super) body: Levels,
    pub(super) other: Levels,
}

/// A fill or a line paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Paint {
    Unset,
    None,
    Color(u32),
    /// A picture fill (`blipFill`): the caller reads the picture from the element and draws it,
    /// or says that it cannot.
    Picture,
}

/// Whether the picture fill of the first property element in `chain` that has one is tiled or
/// cropped (`a:tile`, or an `a:srcRect` with an edge), which is not applied.
pub(super) fn tiled_or_cropped(chain: &[&Node]) -> bool {
    chain.iter().find_map(|p| p.child("blipFill")).is_some_and(|b| {
        b.child("tile").is_some()
            || b.child("srcRect").is_some_and(|r| {
                ["l", "t", "r", "b"].iter().any(|k| r.attr(k).is_some_and(|v| v != "0"))
            })
    })
}

/// The picture a fill element holds: `holder` is the node whose child is `blipFill` (a shape's
/// `spPr`, a background's `bgPr`); [`IMAGE_NONE`] if there is none, it is not embedded, or the
/// relationship does not lead to a picture of the package.
pub(super) fn fill_picture(holder: &Node, rels: &RelTab) -> u32 {
    holder
        .child("blipFill")
        .and_then(|b| b.child("blip"))
        .and_then(|b| b.rel("embed").or_else(|| b.rel("link")))
        .and_then(|rid| rels.get(rid).copied().flatten())
        .unwrap_or(IMAGE_NONE)
}

impl Look {
    pub(super) fn scheme(&self, name: &str, ph: Option<u32>) -> Option<u32> {
        if name == "phClr" {
            return ph;
        }
        let default = match name {
            "bg1" => "lt1",
            "tx1" => "dk1",
            "bg2" => "lt2",
            "tx2" => "dk2",
            other => other,
        };
        let mapped = self.map.iter().find(|(k, _)| k == name).map_or(default, |(_, v)| v.as_str());
        slot(mapped).and_then(|i| self.colors.get(i).copied())
    }

    /// The colour an element such as `srgbClr` or `schemeClr` stands for, with its transforms.
    pub(super) fn color(&self, n: &Node, ph: Option<u32>) -> Option<u32> {
        let (base, alpha0) = match n.name.as_str() {
            "srgbClr" => (hex6(n.attr("val")?)?, 1.0),
            "schemeClr" => {
                let c = self.scheme(n.attr("val")?, ph)?;
                (c, f64::from(c >> 24) / 255.0)
            }
            "sysClr" => {
                let c = n.attr("lastClr").and_then(hex6).or_else(|| match n.attr("val") {
                    Some("window") => Some(0xFFFF_FFFF),
                    _ => Some(0xFF00_0000),
                })?;
                (c, 1.0)
            }
            "prstClr" => (preset_color(n.attr("val")?)?, 1.0),
            "scrgbClr" => {
                let ch = |k: &str| frac(n.attr(k)).unwrap_or(0.0).clamp(0.0, 1.0);
                (pack([ch("r"), ch("g"), ch("b")], 1.0), 1.0)
            }
            "hslClr" => {
                let h = n.attr("hue").and_then(num).unwrap_or(0.0) / 60_000.0;
                let s = frac(n.attr("sat")).unwrap_or(0.0);
                let l = frac(n.attr("lum")).unwrap_or(0.0);
                (pack(from_hsl(h, s, l), 1.0), 1.0)
            }
            _ => return None,
        };
        let mut rgb = channels(base);
        let mut alpha = alpha0;
        for t in &n.kids {
            let v = frac(t.attr("val"));
            match (t.name.as_str(), v) {
                ("alpha", Some(v)) => alpha = v,
                ("alphaMod", Some(v)) => alpha *= v,
                ("alphaOff", Some(v)) => alpha += v,
                ("lumMod" | "lumOff" | "lum" | "satMod" | "satOff" | "sat", Some(v)) => {
                    let (h, mut s, mut l) = to_hsl(rgb);
                    match t.name.as_str() {
                        "lumMod" => l *= v,
                        "lumOff" => l += v,
                        "lum" => l = v,
                        "satMod" => s *= v,
                        "satOff" => s += v,
                        _ => s = v,
                    }
                    rgb = from_hsl(h, s, l);
                }
                ("hueOff", _) | ("hue", _) | ("hueMod", _) => {
                    let deg = t.attr("val").and_then(num).unwrap_or(0.0) / 60_000.0;
                    let (h, s, l) = to_hsl(rgb);
                    let h = match t.name.as_str() {
                        "hue" => deg,
                        "hueOff" => h + deg,
                        _ => h * deg / 360.0 * 6.0,
                    };
                    rgb = from_hsl(h, s, l);
                }
                ("tint", Some(v)) => {
                    let v = v.clamp(0.0, 1.0);
                    rgb = rgb.map(|c| c * v + (1.0 - v));
                }
                ("shade", Some(v)) => {
                    let v = v.clamp(0.0, 1.0);
                    rgb = rgb.map(|c| c * v);
                }
                ("gray", _) => {
                    let y = 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
                    rgb = [y, y, y];
                }
                ("inv" | "comp", _) => rgb = rgb.map(|c| 1.0 - c),
                _ => {}
            }
        }
        Some(pack(rgb, alpha.clamp(0.0, 1.0)))
    }

    /// The first colour among the children of `holder` (a `solidFill`, a `gs`, ...).
    pub(super) fn color_in(&self, holder: &Node, ph: Option<u32>) -> Option<u32> {
        holder.kids.iter().find_map(|k| self.color(k, ph))
    }

    /// Parses a `gradFill` element with at least two valid colour stops.
    pub(super) fn grad_el(&self, el: &Node, ph: Option<u32>) -> Option<GradFill> {
        if el.name != "gradFill" {
            return None;
        }
        let list = el.child("gsLst")?;
        let mut stops: Vec<(f64, u32)> = Vec::new();
        for gs in list.kids_named("gs").take(MAX_GRADIENT_STOPS) {
            let pos = frac(gs.attr("pos")).unwrap_or(0.0);
            if !pos.is_finite() {
                continue;
            }
            if let Some(c) = self.color_in(gs, ph) {
                stops.push((pos.clamp(0.0, 1.0), c));
            }
        }
        if stops.len() < 2 {
            return None;
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let geom = if let Some(path) = el.child("path")
            && matches!(path.attr("path").map(str::trim), Some("circle" | "rect" | "shape"))
        {
            let (l, t, r, b) = match path.child("fillToRect") {
                Some(fr) => (
                    frac(fr.attr("l")).unwrap_or(0.0).clamp(0.0, 1.0),
                    frac(fr.attr("t")).unwrap_or(0.0).clamp(0.0, 1.0),
                    frac(fr.attr("r")).unwrap_or(0.0).clamp(0.0, 1.0),
                    frac(fr.attr("b")).unwrap_or(0.0).clamp(0.0, 1.0),
                ),
                None => (0.5, 0.5, 0.5, 0.5),
            };
            GradGeom::Radial { l, t, r, b }
        } else {
            let angle_deg = el
                .child("lin")
                .and_then(|l| l.attr("ang"))
                .and_then(num)
                .map_or(0.0, |a| a.rem_euclid(21_600_000.0) / 60_000.0);
            GradGeom::Linear { angle_deg: fin(angle_deg) }
        };
        Some(GradFill { geom, stops })
    }

    /// Returns the first fill element inside `holder` if it is a multi-stop `gradFill`.
    pub(super) fn grad_in(&self, holder: &Node, ph: Option<u32>) -> Option<GradFill> {
        let first_fill = holder.kids.iter().find(|k| {
            matches!(
                k.name.as_str(),
                "noFill" | "solidFill" | "gradFill" | "pattFill" | "blipFill" | "grpFill"
            )
        })?;
        self.grad_el(first_fill, ph)
    }

    /// Resolves a theme `fillRef` into a [`GradFill`] when the referenced style is a multi-stop
    /// gradient.
    pub(super) fn ref_grad(&self, r: &Node) -> Option<GradFill> {
        let idx = r.attr("idx").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
        if idx == 0 {
            return None;
        }
        let ph = self.color_in(r, None);
        let el = if idx >= 1001 { self.bg_fills.get(idx - 1001) } else { self.fills.get(idx - 1) };
        el.and_then(|e| self.grad_el(e, ph))
    }

    /// The paint of one fill element (`solidFill`, `noFill`, ...); `None` if it is not one.
    pub(super) fn paint_el(&self, el: &Node, ph: Option<u32>, cv: &mut Canvas) -> Option<Paint> {
        Some(match el.name.as_str() {
            "noFill" => Paint::None,
            "solidFill" => self.color_in(el, ph).map_or(Paint::Unset, Paint::Color),
            "gradFill" => {
                cv.approximated("a gradient is drawn with its first colour");
                el.child("gsLst")
                    .and_then(|l| l.child("gs"))
                    .and_then(|gs| self.color_in(gs, ph))
                    .map_or(Paint::Unset, Paint::Color)
            }
            "pattFill" => {
                cv.approximated("a pattern is drawn with its foreground colour");
                el.child("fgClr")
                    .and_then(|c| self.color_in(c, ph))
                    .map_or(Paint::Unset, Paint::Color)
            }
            "blipFill" => Paint::Picture,
            "grpFill" => Paint::Unset,
            _ => return None,
        })
    }

    /// The paint a shape property element (`spPr`, `ln`, `bgPr`, ...) sets.
    pub(super) fn paint_in(&self, holder: &Node, ph: Option<u32>, cv: &mut Canvas) -> Paint {
        holder.kids.iter().find_map(|k| self.paint_el(k, ph, cv)).unwrap_or(Paint::Unset)
    }

    /// A theme fill style (`fillRef`) for a colour.
    pub(super) fn ref_fill(&self, r: &Node, cv: &mut Canvas) -> Paint {
        let idx = r.attr("idx").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
        if idx == 0 {
            return Paint::None;
        }
        let ph = self.color_in(r, None);
        let el = if idx >= 1001 { self.bg_fills.get(idx - 1001) } else { self.fills.get(idx - 1) };
        el.and_then(|e| self.paint_el(e, ph, cv)).unwrap_or(Paint::Unset)
    }

    /// A theme line style (`lnRef`): its width in points, if it has one, and its paint.
    pub(super) fn ref_line(&self, r: &Node, cv: &mut Canvas) -> (Option<f64>, Paint) {
        let idx = r.attr("idx").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
        if idx == 0 {
            return (None, Paint::None);
        }
        let ph = self.color_in(r, None);
        match self.lines.get(idx - 1) {
            Some(ln) => (ln.attr("w").map(|w| emu_pt(Some(w))), self.paint_in(ln, ph, cv)),
            None => (None, Paint::Unset),
        }
    }

    pub(super) fn typeface_family(&self, face: &str) -> (bool, bool) {
        match face {
            "+mj-lt" | "+mj-ea" | "+mj-cs" => family_of(&self.major),
            "+mn-lt" | "+mn-ea" | "+mn-cs" => family_of(&self.minor),
            other => family_of(other),
        }
    }

    // ---- text style readers --------------------------------------------------------------

    pub(super) fn read_rpr(&self, n: &Node, out: &mut Lvl) {
        if let Some(sz) = n.attr("sz").and_then(num) {
            out.size = Some((sz / 100.0).clamp(1.0, 2000.0));
        }
        if let Some(v) = n.attr("b") {
            out.bold = Some(on(Some(v)));
        }
        if let Some(v) = n.attr("i") {
            out.italic = Some(on(Some(v)));
        }
        if let Some(v) = n.attr("u") {
            out.underline = Some(v.trim() != "none");
        }
        if let Some(v) = n.attr("strike") {
            out.strike = Some(v.trim() != "noStrike");
        }
        if let Some(v) = n.attr("cap") {
            out.caps = Some(matches!(v.trim(), "all" | "small"));
        }
        if let Some(b) = n.attr("baseline").and_then(num) {
            out.shift = Some(if b > 0.0 {
                1
            } else if b < 0.0 {
                -1
            } else {
                0
            });
        }
        for k in &n.kids {
            match k.name.as_str() {
                "solidFill" => {
                    if let Some(c) = self.color_in(k, None) {
                        out.color = Some(c);
                    }
                }
                "latin" => {
                    if let Some(face) = k.attr("typeface") {
                        let (mono, serif) = self.typeface_family(face);
                        out.mono = Some(mono);
                        out.serif = Some(serif);
                        out.sym = Some(symbols::symbol_font(face));
                    }
                }
                _ => {}
            }
        }
    }

    fn read_spacing(n: &Node) -> Option<Sp> {
        if let Some(v) = frac(n.child("spcPct").and_then(|c| c.attr("val"))) {
            return Some(Sp::Pct(v.clamp(0.0, 10.0)));
        }
        n.child("spcPts")
            .and_then(|c| c.attr("val"))
            .and_then(num)
            .map(|v| Sp::Pts((v / 100.0).clamp(0.0, 1000.0)))
    }

    /// A paragraph-properties element (`pPr`, `lvl1pPr`, ...) with its default run properties.
    pub(super) fn read_ppr(&self, n: &Node) -> Lvl {
        let mut out = Lvl::default();
        if let Some(v) = n.attr("marL") {
            out.mar_l = Some(emu_pt(Some(v)).max(0.0));
        }
        if let Some(v) = n.attr("indent") {
            out.indent = Some(emu_pt(Some(v)));
        }
        if let Some(v) = n.attr("rtl") {
            out.rtl = Some(on(Some(v)));
        }
        out.algn = match n.attr("algn").map(str::trim) {
            Some("l") => Some(Align::Start),
            Some("ctr") => Some(Align::Center),
            Some("r") => Some(Align::End),
            Some("just" | "dist" | "justLow" | "thaiDist") => Some(Align::Justify),
            _ => None,
        };
        for k in &n.kids {
            match k.name.as_str() {
                "lnSpc" => out.line = Self::read_spacing(k),
                "spcBef" => out.before = Self::read_spacing(k),
                "spcAft" => out.after = Self::read_spacing(k),
                "buNone" => out.bullet = Some(Bu::None),
                "buChar" => {
                    let c = k.attr("char").unwrap_or_default();
                    out.bullet = Some(Bu::Char(c.chars().take(4).collect()));
                }
                "buFont" => {
                    out.bu_font = Some(k.attr("typeface").and_then(symbols::symbol_font));
                }
                "buFontTx" => out.bu_font = Some(None),
                "buClr" => out.bu_color = self.color_in(k, None).or(out.bu_color),
                "buSzPct" => {
                    out.bu_pct = frac(k.attr("val")).map(|v| v.clamp(0.25, 4.0));
                }
                "buSzPts" => {
                    out.bu_pts = k.attr("val").and_then(num).map(|v| (v / 100.0).clamp(1.0, 400.0));
                }
                "buAutoNum" => {
                    let start = k.attr("startAt").and_then(|v| v.trim().parse::<u32>().ok());
                    out.bullet = Some(Bu::Auto(
                        k.attr("type").unwrap_or_default().to_owned(),
                        start.unwrap_or(1).clamp(1, 100_000),
                    ));
                }
                "defRPr" => self.read_rpr(k, &mut out),
                _ => {}
            }
        }
        out
    }

    /// The nine levels of a list style (`lstStyle`, `titleStyle`, `defaultTextStyle`, ...).
    pub(super) fn read_levels(&self, n: &Node) -> Levels {
        std::array::from_fn(|i| {
            n.child(&format!("lvl{}pPr", i + 1)).map(|k| self.read_ppr(k)).unwrap_or_default()
        })
    }
}

pub(super) type RelTab = BTreeMap<String, Option<u32>>;
