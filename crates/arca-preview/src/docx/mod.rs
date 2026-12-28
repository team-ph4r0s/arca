//! WordprocessingML (`.docx`, `.docm`, `.dotx`, `.dotm`).

mod body;
mod styles;
mod table;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::PreviewError;
use crate::model::{PageSetup, Paragraph, SectionKind};
use crate::opc::Package;
use crate::sink::{SectionId, Sink};
use crate::xml::{self, Flow, Handler, Tag, XmlError};

use body::{Mode, RelInfo, Walker};
pub(crate) use body::{hyperlink_of, strip_keyword_ci};
use styles::{Numbering, NumberingHandler, Styles, StylesHandler, twips_pt};

/// Maximum number of `<w:sectPr>` page setups collected from one document.
const MAX_SECTION_PAGES: usize = 64;

fn rel_map(pkg: &mut Package<'_>, part: &str) -> Result<BTreeMap<String, RelInfo>, PreviewError> {
    let mut map = BTreeMap::new();
    for r in pkg.rels_of(part)? {
        let target = if r.external {
            r.target.clone()
        } else {
            crate::opc::resolve(part, &r.target).unwrap_or_else(|| r.target.clone())
        };
        let id = if r.external { None } else { pkg.entry_id(&target) };
        let (bytes, ext) = if r.external {
            (0, r.target.rsplit('.').next().unwrap_or("").to_ascii_lowercase())
        } else {
            (
                pkg.size_of(&target).unwrap_or(0),
                target.rsplit('.').next().unwrap_or("").to_ascii_lowercase(),
            )
        };
        let ext = if ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            ext
        } else {
            String::new()
        };
        map.insert(r.id.clone(), RelInfo { target, external: r.external, bytes, ext, id });
    }
    Ok(map)
}

fn read_xml(pkg: &mut Package<'_>, part: &str) -> Result<Option<String>, PreviewError> {
    let Some(bytes) = pkg.read(part)? else {
        return Ok(None);
    };
    Ok(Some(pkg.decode(part, &bytes)?.into_owned()))
}

// ---------------------------------------------------------------------------
// Page setup (multi-section hook)
// ---------------------------------------------------------------------------

/// One `<w:sectPr>` parsed from the document body, together with its default header/footer rids.
///
/// Hook for multi-section layout: `model::Section` currently carries a single `page: PageSetup`
/// field and `word_draw.rs` reads the first `SectionKind::Body` section's `page`. Callers that
/// need per-section setups can read all entries via [`read_section_pages`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RawSectionPage {
    pub(crate) page: PageSetup,
    pub(crate) header: Option<String>,
    pub(crate) footer: Option<String>,
}

/// Reads all `<w:sectPr>` blocks in document order (capped at [`MAX_SECTION_PAGES`]).
#[derive(Debug, Default)]
struct PageHandler {
    sections: Vec<RawSectionPage>,
    current: Option<RawSectionPage>,
}

impl Handler for PageHandler {
    fn start(&mut self, tag: &Tag<'_>, empty: bool) -> Flow {
        let local = tag.local();
        if local == "sectPrChange" {
            return Flow::SkipChildren;
        }
        if local == "sectPr" {
            if !empty && self.sections.len() < MAX_SECTION_PAGES {
                self.current = Some(RawSectionPage::default());
            }
            return Flow::Continue;
        }
        let Some(cur) = self.current.as_mut() else {
            return Flow::Continue;
        };
        let num = |name: &str| tag.attr(name).and_then(|v| v.parse::<i64>().ok());
        match local {
            "pgSz" => {
                let (mut w, mut h) = (num("w").unwrap_or(0), num("h").unwrap_or(0));
                if tag.attr("orient").as_deref() == Some("landscape") && w < h {
                    std::mem::swap(&mut w, &mut h);
                }
                cur.page.width = twips_pt(w);
                cur.page.height = twips_pt(h);
            }
            "pgMar" => {
                cur.page.left = twips_pt(num("left").or_else(|| num("start")).unwrap_or(0));
                cur.page.right = twips_pt(num("right").or_else(|| num("end")).unwrap_or(0));
                cur.page.top = twips_pt(num("top").unwrap_or(0));
                cur.page.bottom = twips_pt(num("bottom").unwrap_or(0));
            }
            "cols" => {
                cur.page.columns = u8::try_from(num("num").unwrap_or(1).clamp(1, 8)).unwrap_or(1);
                cur.page.gap = twips_pt(num("space").unwrap_or(720));
            }
            "headerReference" | "footerReference" => {
                let slot =
                    if local == "headerReference" { &mut cur.header } else { &mut cur.footer };
                let default = tag.attr("type").is_none_or(|t| t == "default");
                if let Some(id) = tag.attr_rel("id")
                    && (default || slot.is_none())
                {
                    *slot = Some(id.into_owned());
                }
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, local: &str) {
        if local == "sectPr"
            && let Some(cur) = self.current.take()
            && self.sections.len() < MAX_SECTION_PAGES
        {
            self.sections.push(cur);
        }
    }

    fn text(&mut self, _raw: &str, _cdata: bool) -> Result<(), XmlError> {
        Ok(())
    }

    fn done(&self) -> bool {
        self.sections.len() >= MAX_SECTION_PAGES
    }
}

/// Collects every `<w:sectPr>` page setup in `body` (up to [`MAX_SECTION_PAGES`]).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn read_section_pages(
    body: &str,
    limits: &arca_container::xml::XmlLimits,
) -> Vec<RawSectionPage> {
    let mut h = PageHandler::default();
    if xml::drive(body, limits, &mut h).is_err() && h.sections.is_empty() {
        return Vec::new();
    }
    h.sections
}

/// The paragraphs of a header or footer part, read in a scratch section of the sink.
#[allow(clippy::too_many_arguments, reason = "the walker needs the shared state of the document")]
fn running_text(
    pkg: &mut Package<'_>,
    sink: &mut Sink<'_>,
    main: &str,
    rid: &str,
    styles: &Styles,
    numbering: &Numbering,
    counters: &mut BTreeMap<u32, [u32; 9]>,
    refs: &mut Vec<String>,
) -> Result<Vec<Paragraph>, PreviewError> {
    let Some((part, false)) = pkg.rel_by_id(main, rid)? else {
        return Ok(Vec::new());
    };
    let Some(text) = read_xml(pkg, &part)? else {
        return Ok(Vec::new());
    };
    let rels = rel_map(pkg, &part)?;
    let Some(id) = sink.open_section(SectionKind::Headers, "", false) else {
        return Ok(Vec::new());
    };
    {
        let mut w = Walker::new(sink, id, Mode::Headers, styles, numbering, counters, rels, refs);
        let _ = xml::drive(&text, pkg.limits(), &mut w);
        w.finish_para();
    }
    Ok(sink.take_paragraphs(id))
}

/// Sets the page of the body section from the first `<w:sectPr>` while collecting all sections.
#[allow(clippy::too_many_arguments, reason = "the walker needs the shared state of the document")]
fn read_page(
    pkg: &mut Package<'_>,
    sink: &mut Sink<'_>,
    main: &str,
    body: &str,
    sec: SectionId,
    styles: &Styles,
    numbering: &Numbering,
    counters: &mut BTreeMap<u32, [u32; 9]>,
    refs: &mut Vec<String>,
) -> Result<(), PreviewError> {
    let sections = read_section_pages(body, pkg.limits());
    let Some(first) = sections.into_iter().next() else {
        return Ok(());
    };
    let mut page = first.page;
    if let Some(rid) = first.header.as_deref() {
        page.header = running_text(pkg, sink, main, rid, styles, numbering, counters, refs)?;
    }
    if let Some(rid) = first.footer.as_deref() {
        page.footer = running_text(pkg, sink, main, rid, styles, numbering, counters, refs)?;
    }
    sink.set_page(sec, page);
    Ok(())
}

/// Extracts a Word document.
pub(crate) fn extract(pkg: &mut Package<'_>, sink: &mut Sink<'_>) -> Result<(), PreviewError> {
    let main = pkg
        .main_part()?
        .ok_or_else(|| PreviewError::Malformed("the package has no main document part".into()))?;

    // Styles and numbering.
    let mut styles = Styles::default();
    if let Some(p) = pkg.rel_target(&main, "styles")?
        && let Some(text) = read_xml(pkg, &p)?
    {
        let mut h = StylesHandler::new(&mut styles);
        if xml::drive(&text, pkg.limits(), &mut h).is_err() {
            sink.skipped(&p);
        }
    }
    let mut numbering = Numbering::default();
    if let Some(p) = pkg.rel_target(&main, "numbering")?
        && let Some(text) = read_xml(pkg, &p)?
    {
        let mut h = NumberingHandler::new(&mut numbering);
        if xml::drive(&text, pkg.limits(), &mut h).is_err() {
            sink.skipped(&p);
        }
    }

    let mut counters: BTreeMap<u32, [u32; 9]> = BTreeMap::new();
    let mut refs: Vec<String> = Vec::new();
    let rels = rel_map(pkg, &main)?;

    // Body.
    let Some(body) = read_xml(pkg, &main)? else {
        return Err(PreviewError::Malformed("the main document part is missing".into()));
    };
    let Some(sec) = sink.open_section(SectionKind::Body, "", false) else {
        return Ok(());
    };
    let failed = {
        let mut w =
            Walker::new(sink, sec, Mode::Body, &styles, &numbering, &mut counters, rels, &mut refs);
        let res = xml::drive(&body, pkg.limits(), &mut w);
        w.finish_para();
        res.is_err()
    };
    if failed {
        sink.skipped(&main);
    }
    if matches!(sink.section_kind(sec), Some(SectionKind::Body)) {
        read_page(pkg, sink, &main, &body, sec, &styles, &numbering, &mut counters, &mut refs)?;
    }

    // Footnotes and endnotes (shared Notes section).
    let mut notes_sec: Option<SectionId> = None;
    for suffix in ["footnotes", "endnotes"] {
        if sink.is_full() {
            break;
        }
        let Some(part) = pkg.rel_target(&main, suffix)? else {
            continue;
        };
        let Some(text) = read_xml(pkg, &part)? else {
            continue;
        };
        let rels = rel_map(pkg, &part)?;
        let id = match notes_sec {
            Some(existing) => existing,
            None => {
                let Some(opened) = sink.open_section(SectionKind::Notes, "", false) else {
                    break;
                };
                notes_sec = Some(opened);
                opened
            }
        };
        let failed = {
            let mut w = Walker::new(
                sink,
                id,
                Mode::Footnotes,
                &styles,
                &numbering,
                &mut counters,
                rels,
                &mut refs,
            );
            let res = xml::drive(&text, pkg.limits(), &mut w);
            w.finish_para();
            res.is_err()
        };
        if failed {
            sink.skipped(&part);
        }
    }
    if let Some(id) = notes_sec {
        sink.drop_if_empty(id);
    }

    // Comments.
    if !sink.is_full()
        && let Some(part) = pkg.rel_target(&main, "comments")?
        && let Some(text) = read_xml(pkg, &part)?
    {
        let rels = rel_map(pkg, &part)?;
        if let Some(id) = sink.open_section(SectionKind::Comments, "", false) {
            let failed = {
                let mut w = Walker::new(
                    sink,
                    id,
                    Mode::Comments,
                    &styles,
                    &numbering,
                    &mut counters,
                    rels,
                    &mut refs,
                );
                let res = xml::drive(&text, pkg.limits(), &mut w);
                w.finish_para();
                res.is_err()
            };
            if failed {
                sink.skipped(&part);
            }
            sink.drop_if_empty(id);
        }
    }

    // Headers and footers (each distinct text once).
    let mut targets = pkg.rel_targets(&main, "header")?;
    targets.extend(pkg.rel_targets(&main, "footer")?);
    if !targets.is_empty()
        && !sink.is_full()
        && let Some(id) = sink.open_section(SectionKind::Headers, "", false)
    {
        // Word repeats identical first/even/default headers: show each distinct one once.
        let mut seen: Vec<String> = Vec::new();
        for part in targets {
            let Some(text) = read_xml(pkg, &part)? else {
                continue;
            };
            if seen.contains(&text) {
                continue;
            }
            let rels = rel_map(pkg, &part)?;
            let failed = {
                let mut w = Walker::new(
                    sink,
                    id,
                    Mode::Headers,
                    &styles,
                    &numbering,
                    &mut counters,
                    rels,
                    &mut refs,
                );
                let res = xml::drive(&text, pkg.limits(), &mut w);
                w.finish_para();
                res.is_err()
            };
            if failed {
                sink.skipped(&part);
            }
            seen.push(text);
        }
        sink.drop_if_empty(id);
    }
    Ok(())
}
