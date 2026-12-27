//! What a page draws, recorded while its content stream is interpreted.
//!
//! The interpreter calls into [`Rec`] as it meets path, colour, clip, text and picture operators.
//! Everything is first kept in the page's own coordinates (points, y up); [`Rec::finish`] maps it
//! to the page as it is shown (origin at the top left, y down, the page's rotation applied).

use super::content::Mat;
use crate::page::{
    Gradient, GradientKind, MAX_DASH_LEN, MAX_PATH_NUMBERS, MAX_PRIMS, PageModel, Prim, argb, cap,
    join, op,
};

/// A colour as red, green, blue in 0..=1.
pub(super) type Rgb = [f64; 3];

/// Black.
pub(super) const BLACK: Rgb = [0.0, 0.0, 0.0];

/// Extra stroke and fill styling for a path.
///
/// When [`Self::is_plain`] is `true`, [`Rec::paint_styled`] emits a compact [`Prim::Path`] so
/// simple pages keep their original representation.
#[derive(Debug, Clone)]
pub(super) struct PathStyle {
    pub(super) dash: Vec<f32>,
    pub(super) dash_offset: f32,
    pub(super) cap: u8,
    pub(super) join: u8,
    pub(super) miter_limit: f32,
    pub(super) gradient: Option<Gradient>,
}

impl Default for PathStyle {
    fn default() -> Self {
        Self {
            dash: Vec::new(),
            dash_offset: 0.0,
            cap: cap::BUTT,
            join: join::MITER,
            miter_limit: 10.0,
            gradient: None,
        }
    }
}

impl PathStyle {
    pub(super) fn is_plain(&self) -> bool {
        self.dash.is_empty()
            && self.cap == cap::BUTT
            && self.join == join::MITER
            && self.gradient.is_none()
    }
}

/// Converts CMYK to RGB the simple way (what most viewers do without a colour profile).
pub(super) fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Rgb {
    let k = 1.0 - k.clamp(0.0, 1.0);
    [(1.0 - c.clamp(0.0, 1.0)) * k, (1.0 - m.clamp(0.0, 1.0)) * k, (1.0 - y.clamp(0.0, 1.0)) * k]
}

/// The recorder.
#[derive(Debug, Default)]
pub(super) struct Rec {
    pub(super) prims: Vec<Prim>,
    /// The path under construction: `op` codes and coordinates in page space.
    path: Vec<f32>,
    cur: [f64; 2],
    start: [f64; 2],
    open: bool,
    /// Bounding box of the path under construction: `[x0, y0, x1, y1]`.
    bbox: Option<[f64; 4]>,
    /// A clip operator was seen; the next painting (or end) operator applies it.
    pub(super) clip_pending: bool,
    even_odd_clip: bool,
    /// The page was cut short by a limit.
    pub(super) full: bool,
    /// Something was only approximated (a gradient, a pattern).
    pub(super) approximate: bool,
}

#[allow(clippy::cast_possible_truncation)] // a coordinate on a page fits an f32
fn f(v: f64) -> f32 {
    v as f32
}

impl Rec {
    pub(super) fn push(&mut self, p: Prim) {
        if self.prims.len() >= MAX_PRIMS {
            self.full = true;
        } else {
            self.prims.push(p);
        }
    }

    fn grow(&mut self, x: f64, y: f64) {
        self.bbox = Some(match self.bbox {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        });
    }

    fn room(&mut self, numbers: usize) -> bool {
        if self.path.len().saturating_add(numbers) > MAX_PATH_NUMBERS {
            self.full = true;
            return false;
        }
        true
    }

    pub(super) fn move_to(&mut self, x: f64, y: f64) {
        if !self.room(3) {
            return;
        }
        self.path.extend([op::MOVE, f(x), f(y)]);
        self.cur = [x, y];
        self.start = [x, y];
        self.open = true;
        self.grow(x, y);
    }

    pub(super) fn line_to(&mut self, x: f64, y: f64) {
        if !self.open {
            self.move_to(x, y);
            return;
        }
        if !self.room(3) {
            return;
        }
        self.path.extend([op::LINE, f(x), f(y)]);
        self.cur = [x, y];
        self.grow(x, y);
    }

    pub(super) fn curve_to(&mut self, p1: [f64; 2], p2: [f64; 2], p3: [f64; 2]) {
        if !self.open {
            self.move_to(p1[0], p1[1]);
        }
        if !self.room(7) {
            return;
        }
        self.path.extend([op::CURVE, f(p1[0]), f(p1[1]), f(p2[0]), f(p2[1]), f(p3[0]), f(p3[1])]);
        self.cur = p3;
        for p in [p1, p2, p3] {
            self.grow(p[0], p[1]);
        }
    }

    pub(super) fn close(&mut self) {
        if self.open && self.room(1) {
            self.path.push(op::CLOSE);
            self.cur = self.start;
        }
    }

    /// The current point (for curves that start from it).
    pub(super) const fn current(&self) -> [f64; 2] {
        self.cur
    }

    /// A rectangle given by its four corners in page space.
    pub(super) fn rect(&mut self, corners: [[f64; 2]; 4]) {
        self.move_to(corners[0][0], corners[0][1]);
        for c in &corners[1..] {
            self.line_to(c[0], c[1]);
        }
        self.close();
    }

    pub(super) fn has_path(&self) -> bool {
        !self.path.is_empty()
    }

    /// Paints the path under construction with default stroke style.
    pub(super) fn paint(&mut self, fill: u32, stroke: u32, width: f64, even_odd: bool) {
        self.paint_styled(fill, stroke, width, even_odd, &PathStyle::default());
    }

    /// Paints the path under construction, emitting [`Prim::PathEx`] only when dash, cap, join
    /// or gradient styling is active.
    pub(super) fn paint_styled(
        &mut self,
        fill: u32,
        stroke: u32,
        width: f64,
        even_odd: bool,
        style: &PathStyle,
    ) {
        if !self.has_path() {
            return;
        }
        let has_fill = fill >> 24 != 0 || style.gradient.is_some();
        let has_stroke = stroke >> 24 != 0;
        if !has_fill && !has_stroke {
            return;
        }
        let ops = self.path.clone();
        let w = if width.is_finite() { f(width) } else { 0.0 };
        if style.is_plain() {
            self.push(Prim::Path { ops, fill, stroke, width: w, even_odd });
        } else {
            let dash = if style.dash.len() > MAX_DASH_LEN {
                style.dash.get(..MAX_DASH_LEN).unwrap_or(&[]).to_vec()
            } else {
                style.dash.clone()
            };
            let dash_offset = if style.dash_offset.is_finite() { style.dash_offset } else { 0.0 };
            let miter_limit = if style.miter_limit.is_finite() && style.miter_limit > 0.0 {
                style.miter_limit
            } else {
                10.0
            };
            self.push(Prim::PathEx {
                ops,
                fill,
                stroke,
                width: w,
                even_odd,
                dash,
                dash_offset,
                cap: style.cap,
                join: style.join,
                miter_limit,
                gradient: style.gradient.clone(),
            });
        }
    }

    /// Fills a quadrilateral in page space with a gradient without disturbing the current path.
    pub(super) fn fill_gradient(&mut self, corners: [[f64; 2]; 4], gradient: Gradient) {
        if !corners.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
            return;
        }
        let fallback = gradient.stops.first().map_or(0, |s| s.color);
        let ops = vec![
            op::MOVE,
            f(corners[0][0]),
            f(corners[0][1]),
            op::LINE,
            f(corners[1][0]),
            f(corners[1][1]),
            op::LINE,
            f(corners[2][0]),
            f(corners[2][1]),
            op::LINE,
            f(corners[3][0]),
            f(corners[3][1]),
            op::CLOSE,
        ];
        self.push(Prim::PathEx {
            ops,
            fill: fallback,
            stroke: 0,
            width: 0.0,
            even_odd: false,
            dash: Vec::new(),
            dash_offset: 0.0,
            cap: cap::BUTT,
            join: join::MITER,
            miter_limit: 10.0,
            gradient: Some(gradient),
        });
    }

    /// Marks the next painting or path-ending operator as one that also clips.
    pub(super) fn will_clip(&mut self, even_odd: bool) {
        self.clip_pending = true;
        self.even_odd_clip = even_odd;
    }

    /// Ends the path: applies a pending clip (fast-path [`Prim::Clip`] for axis-aligned
    /// rectangles, [`Prim::ClipPath`] otherwise) and forgets the path.
    pub(super) fn end_path(&mut self) {
        if self.clip_pending {
            self.clip_pending = false;
            if let Some([x0, y0, x1, y1]) = is_axis_aligned_rect(&self.path) {
                self.push(Prim::Clip { x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
            } else if self.has_path() {
                let ops = self.path.clone();
                self.push(Prim::ClipPath { ops, even_odd: self.even_odd_clip });
            }
        }
        self.even_odd_clip = false;
        self.path.clear();
        self.bbox = None;
        self.open = false;
    }

    /// Turns the recorded page space into the page as it is shown.
    ///
    /// `view` maps page space to the shown page (origin top left, y down).
    pub(super) fn finish(
        self,
        view: Mat,
        width: f64,
        height: f64,
        index: u32,
        pages: u32,
    ) -> PageModel {
        let mut prims = Vec::with_capacity(self.prims.len());
        for p in self.prims {
            prims.push(match p {
                Prim::Path { mut ops, fill, stroke, width, even_odd } => {
                    transform_ops(&mut ops, view);
                    Prim::Path { ops, fill, stroke, width, even_odd }
                }
                Prim::PathEx {
                    mut ops,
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
                    transform_ops(&mut ops, view);
                    let gradient = gradient.map(|g| transform_gradient(g, view));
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
                    }
                }
                Prim::ClipPath { mut ops, even_odd } => {
                    transform_ops(&mut ops, view);
                    Prim::ClipPath { ops, even_odd }
                }
                Prim::Text { x, y, size, angle, width, style, color, text } => {
                    let (nx, ny) = view.apply(f64::from(x), f64::from(y));
                    // `angle` was recorded as the direction in page space.
                    let (ux, uy) = (f64::from(angle).cos(), f64::from(angle).sin());
                    let (vx, vy) = (ux * view.a + uy * view.c, ux * view.b + uy * view.d);
                    Prim::Text {
                        x: f(nx),
                        y: f(ny),
                        size,
                        angle: f(vy.atan2(vx)),
                        width,
                        style,
                        color,
                        text,
                    }
                }
                Prim::Image { m, label, id } => {
                    let img = Mat {
                        a: f64::from(m[0]),
                        b: f64::from(m[1]),
                        c: f64::from(m[2]),
                        d: f64::from(m[3]),
                        e: f64::from(m[4]),
                        f: f64::from(m[5]),
                    }
                    .then(view);
                    Prim::Image {
                        m: [f(img.a), f(img.b), f(img.c), f(img.d), f(img.e), f(img.f)],
                        label,
                        id,
                    }
                }
                Prim::Clip { x, y, w, h } => {
                    let corners = [
                        view.apply(f64::from(x), f64::from(y)),
                        view.apply(f64::from(x + w), f64::from(y)),
                        view.apply(f64::from(x), f64::from(y + h)),
                        view.apply(f64::from(x + w), f64::from(y + h)),
                    ];
                    let xs = corners.iter().map(|c| c.0);
                    let ys = corners.iter().map(|c| c.1);
                    let (x0, x1) = (
                        xs.clone().fold(f64::INFINITY, f64::min),
                        xs.fold(f64::NEG_INFINITY, f64::max),
                    );
                    let (y0, y1) = (
                        ys.clone().fold(f64::INFINITY, f64::min),
                        ys.fold(f64::NEG_INFINITY, f64::max),
                    );
                    Prim::Clip { x: f(x0), y: f(y0), w: f(x1 - x0), h: f(y1 - y0) }
                }
                other => other,
            });
        }
        PageModel {
            width: f(width),
            height: f(height),
            index,
            pages,
            prims,
            truncated: self.full,
            approximate: self.approximate,
        }
    }
}

/// Transforms path coordinates in place by `view`.
fn transform_ops(ops: &mut [f32], view: Mat) {
    let mut i = 0;
    while i < ops.len() {
        let n = match ops.get(i).copied() {
            Some(c) if c == op::MOVE || c == op::LINE => 1,
            Some(c) if c == op::CURVE => 3,
            _ => 0,
        };
        for k in 0..n {
            let at = i + 1 + 2 * k;
            if let (Some(&x), Some(&y)) = (ops.get(at), ops.get(at + 1)) {
                let (nx, ny) = view.apply(f64::from(x), f64::from(y));
                if let Some(s) = ops.get_mut(at) {
                    *s = f(nx);
                }
                if let Some(s) = ops.get_mut(at + 1) {
                    *s = f(ny);
                }
            }
        }
        i += 1 + 2 * n;
    }
}

/// Transforms gradient coordinates from page space into shown page space.
fn transform_gradient(g: Gradient, view: Mat) -> Gradient {
    let rscale = (view.a * view.d - view.b * view.c).abs().sqrt();
    let c = g.coords;
    let coords = match g.kind {
        GradientKind::Linear => {
            let (x0, y0) = view.apply(f64::from(c[0]), f64::from(c[1]));
            let (x1, y1) = view.apply(f64::from(c[2]), f64::from(c[3]));
            [f(x0), f(y0), f(x1), f(y1), 0.0, 0.0]
        }
        GradientKind::Radial => {
            let (x0, y0) = view.apply(f64::from(c[0]), f64::from(c[1]));
            let (x1, y1) = view.apply(f64::from(c[3]), f64::from(c[4]));
            let r0 = (f64::from(c[2]) * rscale).max(0.0);
            let r1 = (f64::from(c[5]) * rscale).max(0.0);
            [f(x0), f(y0), f(r0), f(x1), f(y1), f(r1)]
        }
    };
    Gradient { kind: g.kind, coords, stops: g.stops }
}

/// Returns `[x0, y0, x1, y1]` if `ops` describes a single axis-aligned rectangle.
fn is_axis_aligned_rect(ops: &[f32]) -> Option<[f32; 4]> {
    const EPS: f32 = 1e-3;
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(5);
    let mut i = 0;
    let mut closed = false;
    while i < ops.len() {
        let code = ops.get(i).copied()?;
        if code == op::MOVE {
            if !pts.is_empty() {
                return None; // multiple subpaths
            }
            let x = ops.get(i + 1).copied()?;
            let y = ops.get(i + 2).copied()?;
            pts.push([x, y]);
            i += 3;
        } else if code == op::LINE {
            if closed || pts.len() >= 5 {
                return None;
            }
            let x = ops.get(i + 1).copied()?;
            let y = ops.get(i + 2).copied()?;
            pts.push([x, y]);
            i += 3;
        } else if code == op::CLOSE {
            if closed {
                return None;
            }
            closed = true;
            i += 1;
        } else {
            return None; // curves or unknown ops
        }
    }
    let four: &[[f32; 2]] = match pts.as_slice() {
        [_, _, _, _] if closed => &pts,
        [p0, _, _, _, p4] if (p4[0] - p0[0]).abs() <= EPS && (p4[1] - p0[1]).abs() <= EPS => {
            pts.get(..4)?
        }
        _ => return None,
    };
    if !four.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
        return None;
    }
    let mut last_horiz: Option<bool> = None;
    for k in 0..4 {
        let a = four.get(k)?;
        let b = four.get((k + 1) % 4)?;
        let dx = (b[0] - a[0]).abs();
        let dy = (b[1] - a[1]).abs();
        let horiz = if dy <= EPS && dx > EPS {
            true
        } else if dx <= EPS && dy > EPS {
            false
        } else {
            return None;
        };
        if last_horiz == Some(horiz) {
            return None;
        }
        last_horiz = Some(horiz);
    }
    let (mut x0, mut x1) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut y0, mut y1) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in four {
        x0 = x0.min(p[0]);
        x1 = x1.max(p[0]);
        y0 = y0.min(p[1]);
        y1 = y1.max(p[1]);
    }
    Some([x0, y0, x1, y1])
}

/// The transform from page space to the page as shown, for a page box and a rotation in degrees
/// (a multiple of 90), and the size of the shown page.
pub(super) fn view_of(visible: [f64; 4], rotate: i64) -> (Mat, f64, f64) {
    let [x0, y0, x1, y1] = visible;
    let (w, h) = ((x1 - x0).abs(), (y1 - y0).abs());
    let (x0, y0, x1, y1) = (x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
    match rotate.rem_euclid(360) {
        90 => (Mat { a: 0.0, b: 1.0, c: 1.0, d: 0.0, e: -y0, f: -x0 }, h, w),
        180 => (Mat { a: -1.0, b: 0.0, c: 0.0, d: 1.0, e: x1, f: -y0 }, w, h),
        270 => (Mat { a: 0.0, b: -1.0, c: -1.0, d: 0.0, e: y1, f: x1 }, h, w),
        _ => (Mat { a: 1.0, b: 0.0, c: 0.0, d: -1.0, e: -x0, f: y1 }, w, h),
    }
}

/// A colour with an opacity as `0xAARRGGBB`.
pub(super) fn color(rgb: Rgb, alpha: f64) -> u32 {
    argb(rgb[0], rgb[1], rgb[2], alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_rotations_put_the_corners_where_a_viewer_does() {
        let page = [10.0, 20.0, 110.0, 220.0]; // 100 wide, 200 tall
        let bottom_left = (10.0, 20.0);
        let top_left = (10.0, 220.0);
        for (rotate, bl, tl, w, h) in [
            (0, (0.0, 200.0), (0.0, 0.0), 100.0, 200.0),
            (90, (0.0, 0.0), (200.0, 0.0), 200.0, 100.0),
            (180, (100.0, 0.0), (100.0, 200.0), 100.0, 200.0),
            (270, (200.0, 100.0), (0.0, 100.0), 200.0, 100.0),
            (-90, (200.0, 100.0), (0.0, 100.0), 200.0, 100.0),
        ] {
            let (m, ww, hh) = view_of(page, rotate);
            assert_eq!((ww, hh), (w, h), "size at {rotate}");
            let a = m.apply(bottom_left.0, bottom_left.1);
            let b = m.apply(top_left.0, top_left.1);
            assert!(
                (a.0 - bl.0).abs() < 1e-9 && (a.1 - bl.1).abs() < 1e-9,
                "bottom left at {rotate}: {a:?}"
            );
            assert!(
                (b.0 - tl.0).abs() < 1e-9 && (b.1 - tl.1).abs() < 1e-9,
                "top left at {rotate}: {b:?}"
            );
        }
    }

    #[test]
    fn cmyk_is_converted_without_a_profile() {
        assert_eq!(cmyk(0.0, 0.0, 0.0, 0.0), [1.0, 1.0, 1.0]);
        assert_eq!(cmyk(0.0, 0.0, 0.0, 1.0), [0.0, 0.0, 0.0]);
        assert_eq!(cmyk(1.0, 0.0, 0.0, 0.0), [0.0, 1.0, 1.0]);
    }

    #[test]
    fn axis_aligned_rect_clip_stays_clip_rect() {
        let mut r = Rec::default();
        r.rect([[10.0, 20.0], [110.0, 20.0], [110.0, 70.0], [10.0, 70.0]]);
        r.will_clip(false);
        r.end_path();
        assert_eq!(r.prims, vec![Prim::Clip { x: 10.0, y: 20.0, w: 100.0, h: 50.0 }]);
    }

    #[test]
    fn non_rect_clip_emits_clip_path_and_transforms() {
        let mut r = Rec::default();
        r.move_to(0.0, 0.0);
        r.line_to(50.0, 0.0);
        r.line_to(25.0, 50.0);
        r.close();
        r.will_clip(true);
        r.end_path();
        assert!(matches!(r.prims.first(), Some(Prim::ClipPath { even_odd: true, .. })));
        let (view, _, _) = view_of([0.0, 0.0, 100.0, 100.0], 0);
        let model = r.finish(view, 100.0, 100.0, 0, 1);
        match model.prims.first() {
            Some(Prim::ClipPath { ops, even_odd: true }) => {
                assert_eq!(ops.get(2).copied(), Some(100.0));
                assert_eq!(ops.get(8).copied(), Some(50.0));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn plain_style_emits_path_and_styled_emits_path_ex() {
        let mut r = Rec::default();
        r.move_to(0.0, 0.0);
        r.line_to(10.0, 0.0);
        r.paint(0, 0xFF00_0000, 1.0, false);
        assert!(matches!(r.prims.first(), Some(Prim::Path { .. })));

        let styled = PathStyle {
            dash: vec![4.0, 2.0],
            cap: cap::ROUND,
            join: join::BEVEL,
            miter_limit: 4.0,
            ..PathStyle::default()
        };
        r.paint_styled(0, 0xFF00_0000, 1.0, false, &styled);
        assert!(matches!(r.prims.get(1), Some(Prim::PathEx { cap: 1, join: 2, .. })));
    }

    #[test]
    fn gradients_transform_through_view() {
        use crate::page::GradientStop;
        let mut r = Rec::default();
        let lin = Gradient {
            kind: GradientKind::Linear,
            coords: [10.0, 20.0, 50.0, 80.0, 0.0, 0.0],
            stops: vec![GradientStop { offset: 0.0, color: 0xFFFF_0000 }],
        };
        let rad = Gradient {
            kind: GradientKind::Radial,
            coords: [10.0, 20.0, 5.0, 30.0, 40.0, 25.0],
            stops: vec![GradientStop { offset: 1.0, color: 0xFF00_00FF }],
        };
        r.fill_gradient([[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]], lin);
        r.fill_gradient([[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]], rad);
        let (view, _, _) = view_of([0.0, 0.0, 100.0, 100.0], 0);
        let m = r.finish(view, 100.0, 100.0, 0, 1);
        match m.prims.first() {
            Some(Prim::PathEx { gradient: Some(g), .. }) => {
                assert_eq!(g.coords, [10.0, 80.0, 50.0, 20.0, 0.0, 0.0]);
            }
            other => panic!("{other:?}"),
        }
        match m.prims.get(1) {
            Some(Prim::PathEx { gradient: Some(g), .. }) => {
                assert_eq!(g.coords, [10.0, 80.0, 5.0, 30.0, 60.0, 25.0]);
            }
            other => panic!("{other:?}"),
        }
    }
}
