//! PresentationML (`.pptx` and its variants) drawn as pages.
//!
//! The slide, its layout and its master are read into small trees (see [`super::parse`]); the
//! layout and the master supply the shapes under the slide's, the positions and look of
//! placeholders, the text styles and the theme colours. Everything is looked up by local name and
//! by *unprefixed* attribute (`x`, `cx`, `val`); relationship ids are read only from the attribute
//! bound to the relationships namespace.

use std::collections::{BTreeMap, BTreeSet};

mod chart;
mod shapes;
mod styles;
mod text;

use super::presets;
use super::{
    Canvas, Mat, Node, Outcome, Parsed, Rendered, RunStyle, Seg, f32c, num, parse, root_attr, side,
};
use crate::model::IMAGE_NONE;
use crate::opc::{self, Package};
use crate::page::Prim;
use crate::{PreviewError, PreviewPolicy};
use shapes::{Pass, paint_path_ex};
use styles::{
    DEFAULT_COLORS, GradFill, LineStyle, Look, Paint, RelTab, emu_pt, fill_picture, hex6,
    no_levels, off, slot,
};

/// Elements whose text is kept: runs and the table style id.
const KEEP_TEXT: [&str; 4] = ["t", "tableStyleId", "v", "formatCode"];
/// Elements whose relationship attributes are read.
const REL_ELEMS: [&str; 4] = ["blip", "sldId", "relIds", "chart"];
/// Most diagrams drawn on one slide.
const MAX_DIAGRAMS: usize = 64;
/// Most charts drawn on one slide.
const MAX_CHARTS: usize = 32;
/// Slide size when the presentation names none: 4:3, 10 × 7.5 inches.
const DEFAULT_SIZE: (f64, f64) = (720.0, 540.0);

/// Slide, layout and master (and the theme): the parts a slide is drawn from.
struct Parts {
    slide: Parsed,
    layout: Option<Parsed>,
    master: Option<Parsed>,
    theme: Option<Parsed>,
}

fn build_look(parts: &Parts, pres: &Node) -> Look {
    let mut look = Look {
        colors: DEFAULT_COLORS,
        map: Vec::new(),
        major: String::new(),
        minor: String::new(),
        fills: Vec::new(),
        bg_fills: Vec::new(),
        lines: Vec::new(),
        default_lvls: no_levels(),
        title: no_levels(),
        body: no_levels(),
        other: no_levels(),
    };
    if let Some(theme) = &parts.theme {
        let els = theme.root.child("themeElements");
        if let Some(scheme) = els.and_then(|e| e.child("clrScheme")) {
            for k in &scheme.kids {
                let Some(i) = slot(&k.name) else { continue };
                let c = k.kids.iter().find_map(|c| match c.name.as_str() {
                    "srgbClr" => c.attr("val").and_then(hex6),
                    "sysClr" => c.attr("lastClr").and_then(hex6).or(Some(
                        if c.attr("val") == Some("window") { 0xFFFF_FFFF } else { 0xFF00_0000 },
                    )),
                    _ => None,
                });
                if let (Some(c), Some(slot)) = (c, look.colors.get_mut(i)) {
                    *slot = c;
                }
            }
        }
        if let Some(fonts) = els.and_then(|e| e.child("fontScheme")) {
            let face = |n: &str| {
                fonts
                    .child(n)
                    .and_then(|f| f.child("latin"))
                    .and_then(|l| l.attr("typeface"))
                    .unwrap_or_default()
                    .to_owned()
            };
            look.major = face("majorFont");
            look.minor = face("minorFont");
        }
        if let Some(fmt) = els.and_then(|e| e.child("fmtScheme")) {
            let list = |n: &str| fmt.child(n).map(|l| l.kids.clone()).unwrap_or_default();
            look.fills = list("fillStyleLst");
            look.bg_fills = list("bgFillStyleLst");
            look.lines = list("lnStyleLst");
        }
    }
    let mut set_map = |n: &Node| {
        for (k, v) in n.attrs_iter() {
            if let Some(slot) = look.map.iter_mut().find(|(a, _)| a == k) {
                slot.1 = v.to_owned();
            } else {
                look.map.push((k.to_owned(), v.to_owned()));
            }
        }
    };
    if let Some(m) = parts.master.as_ref().and_then(|m| m.root.child("clrMap")) {
        set_map(m);
    }
    for tree in [parts.layout.as_ref(), Some(&parts.slide)].into_iter().flatten() {
        if let Some(o) = tree.root.child("clrMapOvr").and_then(|c| c.child("overrideClrMapping")) {
            set_map(o);
        }
    }
    let default_lvls = pres.child("defaultTextStyle").map(|n| look.read_levels(n));
    let styles = parts.master.as_ref().and_then(|m| m.root.child("txStyles"));
    let get = |n: &str| styles.and_then(|s| s.child(n)).map(|l| look.read_levels(l));
    let (title, body, other) = (get("titleStyle"), get("bodyStyle"), get("otherStyle"));
    if let Some(l) = default_lvls {
        look.default_lvls = l;
    }
    if let Some(l) = title {
        look.title = l;
    }
    if let Some(l) = body {
        look.body = l;
    }
    if let Some(l) = other {
        look.other = l;
    }
    look
}

/// The page size from `sldSz`, with a note when it is missing or not believable.
fn slide_size(pres: &Node, cv: &mut Canvas) -> (f64, f64) {
    let sz = pres.child("sldSz");
    let w = side(emu_pt(sz.and_then(|s| s.attr("cx"))));
    let h = side(emu_pt(sz.and_then(|s| s.attr("cy"))));
    match (w, h) {
        (Some(w), Some(h)) => (w, h),
        _ => {
            cv.approximated("the slide size is missing or not believable");
            DEFAULT_SIZE
        }
    }
}

/// What the slide is painted with before its shapes.
#[derive(Debug, Clone, PartialEq)]
enum Background {
    Color(u32),
    Picture(u32),
    Gradient(GradFill),
}

/// The background paint of the slide: its own, else the layout's, else the master's.
fn background(look: &Look, parts: &Parts, rels: &[RelTab; 3], cv: &mut Canvas) -> Background {
    for (tree, rels) in [Some(&parts.slide), parts.layout.as_ref(), parts.master.as_ref()]
        .into_iter()
        .zip(rels)
        .filter_map(|(t, r)| t.map(|t| (t, r)))
    {
        let Some(bg) = tree.root.child("cSld").and_then(|c| c.child("bg")) else {
            continue;
        };
        if let Some(pr) = bg.child("bgPr") {
            if let Some(g) = look.grad_in(pr, None) {
                return Background::Gradient(g);
            }
            match look.paint_in(pr, None, cv) {
                Paint::Color(c) => return Background::Color(c),
                Paint::None => return Background::Color(0),
                Paint::Picture => {
                    let id = fill_picture(pr, rels);
                    if id != IMAGE_NONE {
                        if pr.child("blipFill").is_some_and(|b| b.child("tile").is_some()) {
                            cv.approximated("a tiled picture background is drawn stretched");
                        }
                        return Background::Picture(id);
                    }
                    cv.approximated("a picture background that is not in the file is not drawn");
                    return Background::Color(0);
                }
                Paint::Unset => {}
            }
        }
        if let Some(r) = bg.child("bgRef") {
            if let Some(g) = look.ref_grad(r) {
                return Background::Gradient(g);
            }
            match look.ref_fill(r, cv) {
                Paint::Color(c) => return Background::Color(c),
                Paint::Picture => {
                    cv.approximated("a picture background from the theme is not drawn")
                }
                Paint::None | Paint::Unset => {}
            }
            if let Some(c) = look.color_in(r, None) {
                return Background::Color(c);
            }
        }
    }
    Background::Color(0)
}

fn read_part(pkg: &mut Package<'_>, part: &str) -> Result<Option<String>, PreviewError> {
    let Some(bytes) = pkg.read(part)? else {
        return Ok(None);
    };
    Ok(Some(pkg.decode(part, &bytes)?.into_owned()))
}

fn read_tree(
    pkg: &mut Package<'_>,
    part: &str,
    root: &str,
) -> Result<Option<Parsed>, PreviewError> {
    let Some(text) = read_part(pkg, part)? else {
        return Ok(None);
    };
    Ok(parse(&text, pkg.limits(), &KEEP_TEXT, &REL_ELEMS).ok().filter(|p| p.root.name == root))
}

fn rel_tab(pkg: &mut Package<'_>, part: &str) -> Result<RelTab, PreviewError> {
    let mut tab = RelTab::new();
    for r in pkg.rels_of(part)? {
        let id = if r.external {
            None
        } else {
            opc::resolve(part, &r.target).and_then(|t| pkg.entry_id(&t))
        };
        tab.insert(r.id, id);
    }
    Ok(tab)
}

/// The number in the name of a diagram part: `3` for `ppt/diagrams/data3.xml` and prefix `data`.
fn diagram_number<'p>(part: &'p str, prefix: &str) -> Option<&'p str> {
    let name = part.rsplit('/').next()?;
    let digits = name.strip_prefix(prefix)?.strip_suffix(".xml")?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

/// The cached drawings of the diagrams of a slide, by the relationship id of the diagram's data
/// part. PowerPoint numbers the parts of one diagram alike (`data3.xml`, `drawing3.xml`).
fn load_diagrams(
    pkg: &mut Package<'_>,
    slide_part: &str,
) -> Result<BTreeMap<String, Parsed>, PreviewError> {
    let mut out = BTreeMap::new();
    let rels = pkg.rels_of(slide_part)?;
    for data in rels.iter().filter(|r| !r.external && r.suffix() == "diagramData") {
        if out.len() >= MAX_DIAGRAMS {
            break;
        }
        let Some(data_part) = opc::resolve(slide_part, &data.target) else {
            continue;
        };
        let Some(n) = diagram_number(&data_part, "data") else {
            continue;
        };
        let drawing = rels
            .iter()
            .filter(|r| !r.external && r.suffix() == "diagramDrawing")
            .filter_map(|r| opc::resolve(slide_part, &r.target))
            .find(|p| diagram_number(p, "drawing") == Some(n));
        if let Some(part) = drawing
            && let Some(tree) = read_tree(pkg, &part, "drawing")?
        {
            out.insert(data.id.clone(), tree);
        }
    }
    Ok(out)
}

/// The charts of a slide that are drawn, by relationship id.
fn load_charts(
    pkg: &mut Package<'_>,
    slide_part: &str,
    look: &Look,
    cv: &mut Canvas,
) -> Result<BTreeMap<String, chart::Chart>, PreviewError> {
    let mut out = BTreeMap::new();
    for rel in pkg.rels_of(slide_part)?.iter().filter(|r| !r.external && r.suffix() == "chart") {
        if out.len() >= MAX_CHARTS {
            break;
        }
        let Some(part) = opc::resolve(slide_part, &rel.target) else {
            continue;
        };
        let Some(tree) = read_tree(pkg, &part, "chartSpace")? else {
            continue;
        };
        if let Some(c) = chart::read(&tree.root, look, cv) {
            out.insert(rel.id.clone(), c);
        }
    }
    Ok(out)
}

fn load_parts(
    pkg: &mut Package<'_>,
    main: &str,
    slide_part: &str,
) -> Result<(Parts, [RelTab; 3]), PreviewError> {
    let slide = read_tree(pkg, slide_part, "sld")?
        .ok_or_else(|| PreviewError::Malformed("the slide could not be read".into()))?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    seen.insert(slide_part.to_ascii_lowercase());
    let mut layout_part = None;
    let mut layout = None;
    if let Some(p) = pkg.rel_target(slide_part, "slideLayout")?
        && seen.insert(p.to_ascii_lowercase())
    {
        layout = read_tree(pkg, &p, "sldLayout")?;
        layout_part = Some(p);
    }
    let mut master_part = None;
    let mut master = None;
    if let Some(lp) = &layout_part
        && layout.is_some()
        && let Some(p) = pkg.rel_target(lp, "slideMaster")?
        && seen.insert(p.to_ascii_lowercase())
    {
        master = read_tree(pkg, &p, "sldMaster")?;
        master_part = Some(p);
    }
    let theme_part = match &master_part {
        Some(mp) => pkg.rel_target(mp, "theme")?,
        None => None,
    };
    let theme_part = match theme_part {
        Some(t) => Some(t),
        None => pkg.rel_target(main, "theme")?,
    };
    let theme = match theme_part {
        Some(t) => read_tree(pkg, &t, "theme")?,
        None => None,
    };
    let tabs = [
        rel_tab(pkg, slide_part)?,
        match &layout_part {
            Some(p) if layout.is_some() => rel_tab(pkg, p)?,
            _ => RelTab::new(),
        },
        match &master_part {
            Some(p) if master.is_some() => rel_tab(pkg, p)?,
            _ => RelTab::new(),
        },
    ];
    Ok((Parts { slide, layout, master, theme }, tabs))
}

/// Runs the deck: counts the slides and, if `want` is given, draws that slide.
pub(super) fn run(pkg: &mut Package<'_>, want: Option<usize>, policy: &PreviewPolicy) -> Outcome {
    let main = pkg
        .main_part()?
        .ok_or_else(|| PreviewError::Malformed("the package has no presentation part".into()))?;
    let text = read_part(pkg, &main)?
        .ok_or_else(|| PreviewError::Malformed("the presentation part is missing".into()))?;
    let pres = parse(&text, pkg.limits(), &[], &REL_ELEMS)
        .map_err(|_| PreviewError::Malformed("the presentation part is not readable".into()))?;
    let mut parts: Vec<String> = Vec::new();
    if let Some(list) = pres.root.child("sldIdLst") {
        for id in list.kids_named("sldId").take(policy.max_sections) {
            let Some(rid) = id.rel("id") else { continue };
            let Some((part, external)) = pkg.rel_by_id(&main, rid)? else {
                continue;
            };
            if external || pkg.size_of(&part).is_none() {
                continue;
            }
            parts.push(part);
        }
    }
    if !policy.reveal_hidden {
        let mut shown = Vec::with_capacity(parts.len());
        for part in parts {
            let hidden = match read_part(pkg, &part)? {
                Some(t) => {
                    root_attr(&t, pkg.limits(), "show").is_some_and(|v| off(Some(v.as_str())))
                }
                None => false,
            };
            if !hidden {
                shown.push(part);
            }
        }
        parts = shown;
    }
    let pages = parts.len();
    let Some(index) = want else {
        return Ok((pages, None));
    };
    let slide_part = parts
        .get(index)
        .ok_or_else(|| PreviewError::Malformed("the document has no such page".into()))?
        .clone();

    let (loaded, tabs) = load_parts(pkg, &main, &slide_part)?;
    let diagrams = load_diagrams(pkg, &slide_part)?;
    let table_styles = match pkg.rel_target(&main, "tableStyles")? {
        Some(p) => read_tree(pkg, &p, "tblStyleLst")?,
        None => None,
    };
    let mut cv = Canvas::new();
    let (w, h) = slide_size(&pres.root, &mut cv);
    let look = build_look(&loaded, &pres.root);
    let charts = load_charts(pkg, &slide_part, &look, &mut cv)?;
    cv.push(Prim::Save);
    cv.push(Prim::Clip { x: 0.0, y: 0.0, w: f32c(w), h: f32c(h) });
    match background(&look, &loaded, &tabs, &mut cv) {
        Background::Color(bg) if bg >> 24 != 0 && bg != 0xFFFF_FFFF => {
            cv.path(&presets::rect(w, h), &Mat::ID, bg, 0, 0.0, false);
        }
        Background::Gradient(g) => {
            let rect = presets::rect(w, h);
            if let Some(grad) = g.to_gradient(w, h, &Mat::ID, cv.opacity) {
                paint_path_ex(
                    &mut cv,
                    &rect,
                    &Mat::ID,
                    g.first_color(),
                    &LineStyle::default(),
                    false,
                    false,
                    Some(grad),
                );
            } else {
                let bg = g.first_color();
                if bg >> 24 != 0 {
                    cv.path(&rect, &Mat::ID, bg, 0, 0.0, false);
                }
            }
        }
        Background::Picture(id) => cv.image(&Mat::ID, w, h, "", id),
        Background::Color(_) => {}
    }
    fn tree(p: &Parsed) -> Option<&Node> {
        p.root.child("cSld").and_then(|c| c.child("spTree"))
    }
    let slide_tree = tree(&loaded.slide);
    let layout_tree = loaded.layout.as_ref().and_then(tree);
    let master_tree = loaded.master.as_ref().and_then(tree);
    let slide_shows = !off(loaded.slide.root.attr("showMasterSp"));
    let layout_shows = loaded.layout.as_ref().is_none_or(|l| !off(l.root.attr("showMasterSp")));
    {
        let mut pass = Pass {
            cv: &mut cv,
            look: &look,
            reveal: policy.reveal_hidden,
            slide_no: index + 1,
            layout: layout_tree,
            master: master_tree,
            rels: &tabs[2],
            table_styles: table_styles.as_ref().map(|t| &t.root),
            diagrams: &diagrams,
            charts: &charts,
        };
        if slide_shows {
            if layout_shows && let Some(t) = master_tree {
                pass.rels = &tabs[2];
                pass.shapes(t, &Mat::ID, 0, true);
            }
            if let Some(t) = layout_tree {
                pass.rels = &tabs[1];
                pass.shapes(t, &Mat::ID, 0, true);
            }
        }
        if let Some(t) = slide_tree {
            pass.rels = &tabs[0];
            pass.shapes(t, &Mat::ID, 0, false);
        }
    }
    cv.push(Prim::Restore);
    let damaged = loaded.slide.damaged || loaded.slide.cut;
    if loaded.slide.cut {
        cv.full = true;
    }
    let Rendered { page, notes } = cv.finish(w, h, index, pages, damaged);
    Ok((pages, Some(Rendered { page, notes })))
}
