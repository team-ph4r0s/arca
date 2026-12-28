//! Shape, connector, picture, SmartArt, chart and graphic-frame rendering for PresentationML
//! slides, including extended path output (`Prim::PathEx`) for gradients and dashed strokes.

use std::collections::BTreeMap;

use super::super::presets::{self, arc_to};
use super::super::{
    Canvas, Flow, MAX_GROUP_DEPTH, MAX_PAGE_NUMBERS, Mat, Node, Parsed, Seg, draw_laid, f32c, fade,
    fin, layout, num,
};
use super::chart;
use super::styles::{
    GradFill, LineStyle, Look, Paint, RelTab, dash_preset, emu_pt, fill_picture, line_cap,
    line_join, off, on, scale_dash, tiled_or_cropped,
};
use crate::model::IMAGE_NONE;
use crate::page::{Gradient, MAX_DASH_LEN, MAX_PATH_NUMBERS, Prim, cap, join, op};

// ---- geometry --------------------------------------------------------------------------------

/// A shape's frame, in points, in its parent's coordinates.
#[derive(Debug, Clone, Copy)]
pub(super) struct Xf {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
    pub(super) rot: f64,
    pub(super) flip_h: bool,
    pub(super) flip_v: bool,
}

pub(super) fn read_xf(n: &Node) -> Xf {
    let off = n.child("off");
    let ext = n.child("ext");
    Xf {
        x: emu_pt(off.and_then(|o| o.attr("x"))),
        y: emu_pt(off.and_then(|o| o.attr("y"))),
        w: emu_pt(ext.and_then(|o| o.attr("cx"))).max(0.0),
        h: emu_pt(ext.and_then(|o| o.attr("cy"))).max(0.0),
        rot: fin(n.attr("rot").and_then(num).unwrap_or(0.0).rem_euclid(21_600_000.0) / 60_000.0)
            .to_radians(),
        flip_h: on(n.attr("flipH")),
        flip_v: on(n.attr("flipV")),
    }
}

/// Maps the shape's own coordinates (`0..w × 0..h`) to its parent's: flips and the rotation turn
/// about the centre of the frame.
pub(super) fn shape_mat(xf: &Xf, parent: &Mat) -> Mat {
    let (fx, fy) = (if xf.flip_h { -1.0 } else { 1.0 }, if xf.flip_v { -1.0 } else { 1.0 });
    Mat::translate(-xf.w / 2.0, -xf.h / 2.0)
        .then(Mat::scale(fx, fy))
        .then(Mat::rotate(xf.rot))
        .then(Mat::translate(xf.x + xf.w / 2.0, xf.y + xf.h / 2.0))
        .then(*parent)
}

/// The frame text is laid out in: its size on the page and the transform from it to the page.
fn text_frame(m: &Mat, rect: [f64; 4], angle: f64, flow: Flow) -> (Mat, f64, f64) {
    let [x, y, w, h] = rect;
    let c = m.apply(x + w / 2.0, y + h / 2.0);
    let (sx, sy) = m.axis_scales();
    let (tw, th) = if flow.sideways() { (h * sy, w * sx) } else { (w * sx, h * sy) };
    let mt = Mat::translate(-tw / 2.0, -th / 2.0)
        .then(Mat::rotate(angle + flow.turn()))
        .then(Mat::translate(c.0, c.1));
    (mt, tw, th)
}

/// A path of a shape's geometry.
struct GPath {
    segs: Vec<Seg>,
    fill: bool,
    stroke: bool,
}

/// The value of the first `gd` named `want` in an `avLst`: `val N`.
fn guide(av: Option<&Node>, want: &str) -> Option<f64> {
    av?.kids_named("gd")
        .find(|g| g.attr("name") == Some(want))
        .and_then(|g| g.attr("fmla"))
        .and_then(|f| f.trim().strip_prefix("val"))
        .and_then(num)
}

/// Custom geometry: the paths, scaled from their own `w × h` to the frame.
fn cust_geom(g: &Node, w: f64, h: f64, cv: &mut Canvas) -> Vec<GPath> {
    let mut out = Vec::new();
    let Some(list) = g.child("pathLst") else {
        return out;
    };
    let mut approx = false;
    for path in list.kids_named("path").take(64) {
        let pw = path.attr("w").and_then(num).filter(|v| *v > 0.0);
        let ph = path.attr("h").and_then(num).filter(|v| *v > 0.0);
        let sx = pw.map_or(1.0 / 12_700.0, |pw| w / pw);
        let sy = ph.map_or(1.0 / 12_700.0, |ph| h / ph);
        let mut segs: Vec<Seg> = Vec::new();
        let mut cur = (0.0, 0.0);
        let mut start = (0.0, 0.0);
        let pt = |n: &Node, approx: &mut bool| -> (f64, f64) {
            let c = |k: &str, approx: &mut bool| -> f64 {
                match n.attr(k).and_then(num) {
                    Some(v) => v,
                    None => {
                        *approx = true;
                        0.0
                    }
                }
            };
            (fin(c("x", approx) * sx), fin(c("y", approx) * sy))
        };
        let pts = |n: &Node, approx: &mut bool| -> Vec<(f64, f64)> {
            n.kids_named("pt").take(3).map(|p| pt(p, approx)).collect()
        };
        for cmd in path.kids.iter().take(50_000) {
            match cmd.name.as_str() {
                "moveTo" => {
                    if let Some(p) = pts(cmd, &mut approx).first() {
                        segs.push(Seg::M(p.0, p.1));
                        cur = *p;
                        start = *p;
                    }
                }
                "lnTo" => {
                    if let Some(p) = pts(cmd, &mut approx).first() {
                        segs.push(Seg::L(p.0, p.1));
                        cur = *p;
                    }
                }
                "cubicBezTo" => {
                    if let [a, b, c] = pts(cmd, &mut approx)[..] {
                        segs.push(Seg::C(a.0, a.1, b.0, b.1, c.0, c.1));
                        cur = c;
                    }
                }
                "quadBezTo" => {
                    if let [a, b] = pts(cmd, &mut approx)[..] {
                        let c1 =
                            (cur.0 + 2.0 / 3.0 * (a.0 - cur.0), cur.1 + 2.0 / 3.0 * (a.1 - cur.1));
                        let c2 = (b.0 + 2.0 / 3.0 * (a.0 - b.0), b.1 + 2.0 / 3.0 * (a.1 - b.1));
                        segs.push(Seg::C(c1.0, c1.1, c2.0, c2.1, b.0, b.1));
                        cur = b;
                    }
                }
                "arcTo" => {
                    let get = |k: &str| cmd.attr(k).and_then(num);
                    if let (Some(wr), Some(hr), Some(st), Some(sw)) =
                        (get("wR"), get("hR"), get("stAng"), get("swAng"))
                    {
                        cur = arc_to(
                            &mut segs,
                            cur,
                            fin(wr * sx),
                            fin(hr * sy),
                            st / 60_000.0,
                            sw / 60_000.0,
                        );
                    } else {
                        approx = true;
                    }
                }
                "close" => {
                    segs.push(Seg::Z);
                    cur = start;
                }
                _ => {}
            }
        }
        if !segs.is_empty() {
            out.push(GPath {
                segs,
                fill: path.attr("fill").is_none_or(|v| v.trim() != "none"),
                stroke: !off(path.attr("stroke")),
            });
        }
    }
    if approx {
        cv.approximated("custom geometry uses formulas, which are not evaluated");
    }
    out
}

/// Emits a [`Prim::PathEx`] directly through `Canvas`'s existing primitive recorder and number
/// budget, avoiding cross-module coupling on new helper methods.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_path_ex(
    cv: &mut Canvas,
    segs: &[Seg],
    m: &Mat,
    fill: u32,
    line: &LineStyle,
    stroke_on: bool,
    even_odd: bool,
    gradient: Option<Gradient>,
) {
    let fill = fade(fill, cv.opacity);
    let stroke = if stroke_on { fade(line.color, cv.opacity) } else { 0 };
    if fill >> 24 == 0 && stroke >> 24 == 0 && gradient.is_none() {
        return;
    }
    let mut ops: Vec<f32> = Vec::with_capacity(segs.len().min(1024) * 3);
    for s in segs {
        let need = match s {
            Seg::M(..) | Seg::L(..) => 3,
            Seg::C(..) => 7,
            Seg::Z => 1,
        };
        if ops.len() + need > MAX_PATH_NUMBERS || cv.numbers + ops.len() + need > MAX_PAGE_NUMBERS {
            cv.full = true;
            break;
        }
        match *s {
            Seg::M(x, y) => {
                let (x, y) = m.apply(x, y);
                ops.extend([op::MOVE, f32c(x), f32c(y)]);
            }
            Seg::L(x, y) => {
                let (x, y) = m.apply(x, y);
                ops.extend([op::LINE, f32c(x), f32c(y)]);
            }
            Seg::C(x1, y1, x2, y2, x, y) => {
                let (a, b) = m.apply(x1, y1);
                let (c, d) = m.apply(x2, y2);
                let (e, f) = m.apply(x, y);
                ops.extend([op::CURVE, f32c(a), f32c(b), f32c(c), f32c(d), f32c(e), f32c(f)]);
            }
            Seg::Z => ops.push(op::CLOSE),
        }
    }
    if ops.is_empty() {
        return;
    }
    cv.numbers += ops.len();
    let width = if line.width.is_finite() { line.width.clamp(0.0, 1_000.0) } else { 0.0 };
    let dash: Vec<f32> = if stroke_on {
        line.dash.iter().take(MAX_DASH_LEN).copied().filter(|v| v.is_finite() && *v > 0.0).collect()
    } else {
        Vec::new()
    };
    let miter_limit =
        if line.miter_limit.is_finite() && line.miter_limit > 0.0 { line.miter_limit } else { 4.0 };
    cv.push(Prim::PathEx {
        ops,
        fill,
        stroke,
        width: f32c(width),
        even_odd,
        dash,
        dash_offset: 0.0,
        cap: line.cap,
        join: line.join,
        miter_limit,
        gradient,
    });
}

// ---- the pass over one slide -----------------------------------------------------------------

pub(super) struct Pass<'a> {
    pub(super) cv: &'a mut Canvas,
    pub(super) look: &'a Look,
    pub(super) reveal: bool,
    pub(super) slide_no: usize,
    pub(super) layout: Option<&'a Node>,
    pub(super) master: Option<&'a Node>,
    pub(super) rels: &'a RelTab,
    pub(super) table_styles: Option<&'a Node>,
    /// The cached drawings of the slide's SmartArt diagrams, by the relationship id of the
    /// diagram's data part (the one the frame names in `dgm:relIds`).
    pub(super) diagrams: &'a BTreeMap<String, Parsed>,
    /// The charts of the slide, by the relationship id the frame names in `c:chart`.
    pub(super) charts: &'a BTreeMap<String, chart::Chart>,
}

struct FillInfo {
    color: u32,
    grad: Option<GradFill>,
    picture: u32,
}

impl FillInfo {
    const fn none() -> Self {
        Self { color: 0, grad: None, picture: IMAGE_NONE }
    }
}

/// The kind of text style a placeholder takes from the master.
fn ph_kind(ty: Option<&str>) -> &str {
    match ty.map(str::trim) {
        None
        | Some(
            "body" | "obj" | "subTitle" | "tbl" | "chart" | "dgm" | "media" | "clipArt" | "pic"
            | "",
        ) => "body",
        Some("title" | "ctrTitle") => "title",
        Some(other) => other,
    }
}

/// The `ph` element of a shape node, if it is a placeholder.
fn ph_of(sp: &Node) -> Option<&Node> {
    ["nvSpPr", "nvPicPr", "nvGraphicFramePr"]
        .iter()
        .find_map(|n| sp.child(n))
        .and_then(|nv| nv.child("nvPr"))
        .and_then(|p| p.child("ph"))
}

fn is_hidden(sp: &Node) -> bool {
    ["nvSpPr", "nvPicPr", "nvGraphicFramePr", "nvGrpSpPr", "nvCxnSpPr"]
        .iter()
        .find_map(|n| sp.child(n))
        .and_then(|nv| nv.child("cNvPr"))
        .is_some_and(|c| on(c.attr("hidden")))
}

impl<'a> Pass<'a> {
    /// The layout's and the master's counterpart of a slide placeholder.
    fn find_ph(&self, ph: &Node) -> (Option<&'a Node>, Option<&'a Node>) {
        fn scan<'n>(tree: &'n Node, ty: Option<&str>, idx: Option<&str>) -> Option<&'n Node> {
            let want = ph_kind(ty);
            let mut by_kind = None;
            for sp in tree.kids.iter().filter(|k| matches!(k.name.as_str(), "sp" | "pic")) {
                let Some(p) = ph_of(sp) else { continue };
                if idx.is_some() && p.attr("idx") == idx && idx != Some("0") {
                    return Some(sp);
                }
                if by_kind.is_none() && ph_kind(p.attr("type")) == want {
                    by_kind = Some(sp);
                }
            }
            by_kind
        }
        let (ty, idx) = (ph.attr("type"), ph.attr("idx"));
        let lay = self.layout.and_then(|t| scan(t, ty, idx));
        let lay_ty = lay.and_then(ph_of).and_then(|p| p.attr("type")).or(ty);
        let mas = self.master.and_then(|t| scan(t, lay_ty, None));
        (lay, mas)
    }

    /// The shapes of a tree (`spTree`, a group, a `Choice`) in drawing order.
    pub(super) fn shapes(&mut self, parent: &Node, m: &Mat, depth: usize, layer: bool) {
        for k in &parent.kids {
            if self.cv.full {
                return;
            }
            match k.name.as_str() {
                "sp" => self.sp(k, m, layer, false),
                "cxnSp" => self.sp(k, m, layer, true),
                "pic" => self.pic(k, m, layer),
                "grpSp" => self.group(k, m, depth, layer),
                "graphicFrame" => self.frame(k, m, layer),
                "AlternateContent" => {
                    let pick = k.child("Choice").or_else(|| k.child("Fallback"));
                    if let Some(c) = pick {
                        self.shapes(c, m, depth, layer);
                    }
                }
                _ => {}
            }
        }
    }

    fn begin(&mut self, node: &Node) -> Option<f64> {
        if !self.cv.take_shape() {
            return None;
        }
        let before = self.cv.opacity;
        if is_hidden(node) {
            if !self.reveal {
                return None;
            }
            self.cv.opacity *= 0.35;
        }
        Some(before)
    }

    fn group(&mut self, g: &Node, parent: &Mat, depth: usize, layer: bool) {
        if depth >= MAX_GROUP_DEPTH {
            self.cv.full = true;
            return;
        }
        let Some(before) = self.begin(g) else { return };
        let m = match g.child("grpSpPr").and_then(|p| p.child("xfrm")) {
            Some(x) => {
                let xf = read_xf(x);
                let off = x.child("chOff");
                let ext = x.child("chExt");
                let (cox, coy) =
                    (emu_pt(off.and_then(|o| o.attr("x"))), emu_pt(off.and_then(|o| o.attr("y"))));
                let (cw, ch) = (
                    emu_pt(ext.and_then(|o| o.attr("cx"))),
                    emu_pt(ext.and_then(|o| o.attr("cy"))),
                );
                let sx = if cw.abs() > 1e-9 { xf.w / cw } else { 1.0 };
                let sy = if ch.abs() > 1e-9 { xf.h / ch } else { 1.0 };
                let (fx, fy) =
                    (if xf.flip_h { -1.0 } else { 1.0 }, if xf.flip_v { -1.0 } else { 1.0 });
                let (cx, cy) = (xf.x + xf.w / 2.0, xf.y + xf.h / 2.0);
                Mat::translate(-cox, -coy)
                    .then(Mat::scale(sx, sy))
                    .then(Mat::translate(xf.x, xf.y))
                    .then(Mat::translate(-cx, -cy))
                    .then(Mat::scale(fx, fy))
                    .then(Mat::rotate(xf.rot))
                    .then(Mat::translate(cx, cy))
                    .then(*parent)
            }
            None => *parent,
        };
        self.shapes(g, &m, depth + 1, layer);
        self.cv.opacity = before;
    }

    // ---- paint of a shape ------------------------------------------------------------------

    fn fill_of(&mut self, chain: &[&Node], style: Option<&Node>) -> FillInfo {
        let look = self.look;
        for sp_pr in chain {
            if let Some(grad) = look.grad_in(sp_pr, None) {
                return FillInfo {
                    color: grad.first_color(),
                    grad: Some(grad),
                    picture: IMAGE_NONE,
                };
            }
            match look.paint_in(sp_pr, None, self.cv) {
                Paint::Unset => {}
                Paint::None => return FillInfo::none(),
                Paint::Color(c) => return FillInfo { color: c, grad: None, picture: IMAGE_NONE },
                Paint::Picture => {
                    let id = fill_picture(sp_pr, self.rels);
                    if id == IMAGE_NONE {
                        self.cv.approximated("a picture fill that is not in the file is not drawn");
                    }
                    return FillInfo { color: 0, grad: None, picture: id };
                }
            }
        }
        if let Some(r) = style.and_then(|s| s.child("fillRef")) {
            if let Some(grad) = look.ref_grad(r) {
                return FillInfo {
                    color: grad.first_color(),
                    grad: Some(grad),
                    picture: IMAGE_NONE,
                };
            }
            match look.ref_fill(r, self.cv) {
                Paint::Color(c) => return FillInfo { color: c, grad: None, picture: IMAGE_NONE },
                Paint::Picture => {
                    self.cv.approximated("a picture fill from the theme is not drawn");
                }
                _ => {}
            }
        }
        FillInfo::none()
    }

    fn line_of(&mut self, chain: &[&Node], style: Option<&Node>) -> LineStyle {
        let look = self.look;
        let lns: Vec<&Node> = chain.iter().filter_map(|p| p.child("ln")).collect();
        let mut width = lns.iter().find_map(|l| l.attr("w")).map(|w| emu_pt(Some(w)));
        let mut paint = Paint::Unset;
        for ln in &lns {
            paint = look.paint_in(ln, None, self.cv);
            if paint != Paint::Unset {
                break;
            }
        }
        let own_dash = lns.iter().find_map(|l| l.child("prstDash").and_then(|d| d.attr("val")));
        let own_cap = lns.iter().copied().find(|l| l.attr("cap").is_some());
        let own_join = lns.iter().copied().find(|l| {
            l.child("round").is_some() || l.child("bevel").is_some() || l.child("miter").is_some()
        });
        let mut theme_ln = None;
        if (paint == Paint::Unset || width.is_none())
            && let Some(r) = style.and_then(|s| s.child("lnRef"))
        {
            let idx = r.attr("idx").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
            if idx >= 1 {
                theme_ln = look.lines.get(idx - 1);
            }
            let (w, p) = look.ref_line(r, self.cv);
            if paint == Paint::Unset {
                paint = p;
            }
            if width.is_none() {
                width = w;
            }
        }
        let dash_val = own_dash
            .or_else(|| theme_ln.and_then(|l| l.child("prstDash").and_then(|d| d.attr("val"))));
        let cap_val = own_cap.or(theme_ln).map_or(cap::BUTT, line_cap);
        let (join_val, miter_limit) = own_join.or(theme_ln).map_or((join::MITER, 4.0), line_join);
        let (color, final_w) = match paint {
            Paint::Color(c) => {
                let w = width.unwrap_or(0.75);
                (c, if w < 0.25 { 0.5 } else { w })
            }
            Paint::Picture => {
                self.cv.approximated("a line filled with a picture is not drawn");
                (0, 0.0)
            }
            _ => (0, 0.0),
        };
        let mut dash = Vec::new();
        if let Some(dv) = dash_val
            && dv.trim() != "solid"
        {
            match dash_preset(dv) {
                Some(preset) if color >> 24 != 0 => dash = scale_dash(preset, final_w),
                Some(_) => {}
                None => self.cv.approximated("dashed lines are drawn solid"),
            }
        }
        LineStyle { color, width: final_w, dash, cap: cap_val, join: join_val, miter_limit }
    }

    // ---- shapes ----------------------------------------------------------------------------

    fn sp(&mut self, sp: &Node, parent: &Mat, layer: bool, connector: bool) {
        let ph = ph_of(sp);
        if layer && ph.is_some() {
            return;
        }
        let Some(before) = self.begin(sp) else { return };
        self.sp_inner(sp, ph, parent, layer, connector);
        self.cv.opacity = before;
    }

    fn sp_inner(
        &mut self,
        sp: &Node,
        ph: Option<&Node>,
        parent: &Mat,
        layer: bool,
        connector: bool,
    ) {
        let look = self.look;
        let (lay, mas) = match ph {
            Some(p) if !layer => self.find_ph(p),
            _ => (None, None),
        };
        let mut chain: Vec<&Node> = Vec::new();
        for s in [Some(sp), lay, mas].into_iter().flatten() {
            if let Some(p) = s.child("spPr") {
                chain.push(p);
            }
        }
        let style = sp.child("style");
        let Some(xf_node) = chain.iter().find_map(|p| p.child("xfrm")) else {
            if sp.child("txBody").is_some_and(|t| t.child("p").is_some()) {
                self.cv.approximated("a placeholder has no position");
            }
            return;
        };
        let xf = read_xf(xf_node);
        let m = shape_mat(&xf, parent);

        let geom = chain.iter().find_map(|p| p.child("custGeom").or_else(|| p.child("prstGeom")));
        let mut outline_only = false;
        let paths: Vec<GPath> = match geom {
            Some(g) if g.name == "custGeom" => cust_geom(g, xf.w, xf.h, self.cv),
            Some(g) => {
                let prst = g.attr("prst").unwrap_or("rect");
                let av = g.child("avLst");
                let adj = [guide(av, "adj").or_else(|| guide(av, "adj1")), guide(av, "adj2")];
                match presets::preset(prst, xf.w, xf.h, adj) {
                    Some(p) => {
                        if p.rough {
                            self.cv.approximated("a preset shape is drawn as a rough likeness");
                        }
                        vec![GPath { segs: p.segs, fill: !p.open, stroke: true }]
                    }
                    None => {
                        self.cv
                            .approximated("a shape outside the preset table is drawn as its frame");
                        let filled = !presets::is_line_like(prst);
                        outline_only = !filled;
                        vec![GPath { segs: presets::rect(xf.w, xf.h), fill: filled, stroke: true }]
                    }
                }
            }
            None => vec![GPath { segs: presets::rect(xf.w, xf.h), fill: true, stroke: true }],
        };
        let fill_info = if connector { FillInfo::none() } else { self.fill_of(&chain, style) };
        if fill_info.picture != IMAGE_NONE {
            let rect = geom
                .is_none_or(|g| g.name == "prstGeom" && g.attr("prst").is_none_or(|p| p == "rect"));
            if !rect || tiled_or_cropped(&chain) {
                self.cv
                    .approximated("a picture fill is drawn stretched over the frame of the shape");
            }
            self.cv.image(&m, xf.w, xf.h, "", fill_info.picture);
        }
        let mut line = self.line_of(&chain, style);
        if outline_only && line.color >> 24 == 0 {
            line.color = 0xFF80_8080;
            line.width = 0.75;
        }
        let grad_resolved =
            fill_info.grad.as_ref().and_then(|g| g.to_gradient(xf.w, xf.h, &m, self.cv.opacity));
        let multi = paths.len() > 1;
        for p in &paths {
            let p_grad = if p.fill { grad_resolved.clone() } else { None };
            let use_ex = p_grad.is_some() || (p.stroke && !line.dash.is_empty());
            if use_ex {
                paint_path_ex(
                    self.cv,
                    &p.segs,
                    &m,
                    if p.fill { fill_info.color } else { 0 },
                    &line,
                    p.stroke,
                    multi,
                    p_grad,
                );
            } else {
                self.cv.path(
                    &p.segs,
                    &m,
                    if p.fill { fill_info.color } else { 0 },
                    if p.stroke { line.color } else { 0 },
                    line.width,
                    multi,
                );
            }
        }

        let Some(tx) = sp.child("txBody") else { return };
        if tx.child("p").is_none() {
            return;
        }
        let tx_chain: Vec<&Node> =
            [Some(sp), lay, mas].into_iter().flatten().filter_map(|s| s.child("txBody")).collect();
        let font_ref = style.and_then(|s| s.child("fontRef")).and_then(|r| look.color_in(r, None));
        let kind = match ph {
            Some(p) => {
                ph_kind(p.attr("type").or_else(|| lay.and_then(ph_of).and_then(|l| l.attr("type"))))
            }
            None => "other",
        };
        let Some(tb) = self.text_body(&tx_chain, kind, font_ref, None) else {
            return;
        };
        let rot = xf.rot + if xf.flip_v { std::f64::consts::PI } else { 0.0 };
        let angle = Mat::rotate(rot).then(*parent).text_angle();
        let rect = match geom {
            Some(g) if g.name == "prstGeom" => {
                presets::text_rect(g.attr("prst").unwrap_or("rect"), xf.w, xf.h)
            }
            _ => [0.0, 0.0, xf.w, xf.h],
        };
        let (mt, tw, th) = text_frame(&m, rect, angle, tb.flow);
        let laid = layout(&tb, tw, self.cv);
        draw_laid(self.cv, &tb, &laid, tw, th, &mt);
    }

    fn pic(&mut self, pic: &Node, parent: &Mat, layer: bool) {
        let ph = ph_of(pic);
        if layer && ph.is_some() {
            return;
        }
        let Some(before) = self.begin(pic) else {
            return;
        };
        let (lay, mas) = match ph {
            Some(p) if !layer => self.find_ph(p),
            _ => (None, None),
        };
        let xf_node = [Some(pic), lay, mas]
            .into_iter()
            .flatten()
            .filter_map(|s| s.child("spPr"))
            .find_map(|p| p.child("xfrm"));
        if let Some(xn) = xf_node {
            let xf = read_xf(xn);
            let m = shape_mat(&xf, parent);
            let alt = pic
                .child("nvPicPr")
                .and_then(|n| n.child("cNvPr"))
                .and_then(|c| {
                    ["descr", "title", "name"]
                        .iter()
                        .filter_map(|k| c.attr(k))
                        .find(|v| !v.trim().is_empty())
                })
                .unwrap_or("");
            let id = pic
                .child("blipFill")
                .and_then(|b| b.child("blip"))
                .and_then(|b| b.rel("embed").or_else(|| b.rel("link")))
                .and_then(|rid| self.rels.get(rid).copied().flatten())
                .unwrap_or(IMAGE_NONE);
            self.cv.image(&m, xf.w, xf.h, alt, id);
        }
        self.cv.opacity = before;
    }

    fn diagram(&mut self, data: &Node, xf: &Xf, parent: &Mat) -> bool {
        let Some(tree) = data
            .child("relIds")
            .and_then(|r| r.rel("dm"))
            .and_then(|id| self.diagrams.get(id))
            .and_then(|d| d.root.child("spTree"))
        else {
            return false;
        };
        let origin = Mat::translate(xf.x, xf.y).then(*parent);
        self.shapes(tree, &origin, 1, false);
        true
    }

    fn chart(&mut self, data: &Node, xf: &Xf, parent: &Mat) -> bool {
        let charts = self.charts;
        let Some(c) = data.child("chart").and_then(|n| n.rel("id")).and_then(|id| charts.get(id))
        else {
            return false;
        };
        chart::draw(c, xf.w, xf.h, &shape_mat(xf, parent), self.cv);
        true
    }

    fn frame(&mut self, gf: &Node, parent: &Mat, layer: bool) {
        let ph = ph_of(gf);
        if layer && ph.is_some() {
            return;
        }
        let Some(before) = self.begin(gf) else { return };
        let (lay, mas) = match ph {
            Some(p) if !layer => self.find_ph(p),
            _ => (None, None),
        };
        let xf_node = gf.child("xfrm").or_else(|| {
            [lay, mas]
                .into_iter()
                .flatten()
                .filter_map(|s| s.child("spPr"))
                .find_map(|p| p.child("xfrm"))
        });
        let data = gf.child("graphic").and_then(|g| g.child("graphicData"));
        if let (Some(xn), Some(data)) = (xf_node, data) {
            let mut xf = read_xf(xn);
            xf.rot = 0.0;
            let uri = data.attr("uri").unwrap_or_default();
            if uri.ends_with("/table") {
                if let Some(tbl) = data.child("tbl") {
                    self.table(tbl, &xf, parent);
                }
            } else if uri.contains("diagram") && self.diagram(data, &xf, parent) {
                // drawn from the diagram's cached drawing
            } else if uri.ends_with("/chart") && self.chart(data, &xf, parent) {
                // drawn from the values the chart caches
            } else {
                let label = if uri.contains("chart") {
                    "chart"
                } else if uri.contains("diagram") {
                    "SmartArt"
                } else {
                    "object"
                };
                let m = shape_mat(&xf, parent);
                self.cv.image(&m, xf.w, xf.h, label, IMAGE_NONE);
            }
        }
        self.cv.opacity = before;
    }
}
