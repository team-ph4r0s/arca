//! SpreadsheetML (`.xlsx`, `.xlsm`, `.xltx`, `.xltm`).
//!
//! Cells are shown the way the author sees them: numbers go through their
//! number format (dates, percentages, currency), shared strings are resolved,
//! formulas show their cached result; one that has none (files written by libraries rather than
//! by a spreadsheet application) is calculated by [`crate::formula`] when that can be done
//! faithfully and is marked as calculated, otherwise its text is shown. Hidden sheets, rows and
//! comments are included and labelled.

mod sheet;
mod styles;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use self::sheet::{
    CommentsHandler, MAX_CALC_FORMULAS, RawLink, SheetHandler, Waiting, calculate, fill_calculated,
    link_range,
};
use self::styles::{Formats, SstHandler, StylesHandler};
use crate::PreviewError;
use crate::formula;
use crate::model::{Block, NoticeKind, ParaStyle, Paragraph, Run, SectionKind, style};
use crate::opc::Package;
use crate::sink::{CellLink, GridBuilder, Sink, clip_href};
use crate::xml::{self, Flow, Handler, Tag, XmlError};

// ---------------------------------------------------------------------------
// workbook.xml
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct SheetRef {
    name: String,
    hidden: bool,
    rid: String,
}

#[derive(Default)]
struct WorkbookHandler {
    date1904: bool,
    /// `<calcPr fullCalcOnLoad>`: the file asks to be recalculated when opened, so the results
    /// it stores may be stale (libraries write `0` there).
    recalc_all: bool,
    sheets: Vec<SheetRef>,
}

impl Handler for WorkbookHandler {
    fn start(&mut self, tag: &Tag<'_>, _empty: bool) -> Flow {
        match tag.local() {
            "workbookPr" => {
                self.date1904 = tag.attr("date1904").is_some_and(|v| matches!(&*v, "1" | "true"));
            }
            "calcPr" => {
                self.recalc_all =
                    tag.attr("fullCalcOnLoad").is_some_and(|v| matches!(&*v, "1" | "true"));
            }
            "sheet" => {
                self.sheets.push(SheetRef {
                    name: tag.attr("name").unwrap_or_default().into_owned(),
                    hidden: tag
                        .attr("state")
                        .is_some_and(|s| matches!(&*s, "hidden" | "veryHidden")),
                    rid: tag.attr_rel("id").unwrap_or_default().into_owned(),
                });
            }
            _ => {}
        }
        Flow::Continue
    }

    fn end(&mut self, _local: &str) {}

    fn text(&mut self, _raw: &str, _cdata: bool) -> Result<(), XmlError> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub(super) fn read_xml(pkg: &mut Package<'_>, part: &str) -> Result<Option<String>, PreviewError> {
    let Some(bytes) = pkg.read(part)? else {
        return Ok(None);
    };
    Ok(Some(pkg.decode(part, &bytes)?.into_owned()))
}

/// The links of a sheet that lead out of the workbook. A link that only names a location
/// (`Sheet2!A1`) is a jump inside the workbook and is not shown as a link.
fn sheet_links(
    pkg: &mut Package<'_>,
    part: &str,
    raw: &[RawLink],
    max_href: usize,
) -> Result<Vec<CellLink>, PreviewError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    // One lookup table instead of a scan of the relationships per link.
    let targets: BTreeMap<String, String> =
        pkg.rels_of(part)?.into_iter().filter(|r| r.external).map(|r| (r.id, r.target)).collect();
    let mut out = Vec::new();
    for l in raw {
        let (Some((row1, row2, col1, col2)), Some(target)) =
            (link_range(&l.cells), targets.get(&l.rid))
        else {
            continue;
        };
        let mut href = target.trim().to_owned();
        if href.is_empty() {
            continue;
        }
        if !l.location.is_empty() {
            href.push('#');
            href.push_str(&l.location);
        }
        out.push(CellLink { row1, row2, col1, col2, href: clip_href(&href, max_href) });
    }
    Ok(out)
}

/// Extracts a workbook.
pub(crate) fn extract(pkg: &mut Package<'_>, sink: &mut Sink<'_>) -> Result<(), PreviewError> {
    let main = pkg
        .main_part()?
        .ok_or_else(|| PreviewError::Malformed("the package has no workbook part".into()))?;
    let Some(wb_text) = read_xml(pkg, &main)? else {
        return Err(PreviewError::Malformed("the workbook part is missing".into()));
    };
    let mut wb = WorkbookHandler::default();
    if xml::drive(&wb_text, pkg.limits(), &mut wb).is_err() && wb.sheets.is_empty() {
        return Err(PreviewError::Malformed("the workbook part is not readable".into()));
    }

    // Shared strings.
    let mut sst = Vec::new();
    if let Some(p) = pkg.rel_target(&main, "sharedStrings")?
        && let Some(text) = read_xml(pkg, &p)?
    {
        let mut h = SstHandler::new(sink.policy);
        let res = xml::drive(&text, pkg.limits(), &mut h);
        if res.is_err() {
            sink.skipped(&p);
        }
        if h.truncated {
            sink.truncated("shared strings");
        }
        sst = h.out;
    }

    // Number formats.
    let mut formats = Formats::new();
    if let Some(p) = pkg.rel_target(&main, "styles")?
        && let Some(text) = read_xml(pkg, &p)?
    {
        let mut h = StylesHandler::default();
        if xml::drive(&text, pkg.limits(), &mut h).is_err() {
            sink.skipped(&p);
        }
        formats.load(h.custom, h.xfs);
    }

    let mut comments: Vec<(String, String, String, String)> = Vec::new();
    let mut formulas = 0u64;
    let mut drawings = false;
    // What the calculator gets to see, and the grids that wait for its results.
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut waiting: Vec<Waiting> = Vec::new();
    let mut pending_items = 0usize;
    // Every sheet part the workbook names, shown or not.
    let mut named: Vec<String> = Vec::new();

    for sheet in &wb.sheets {
        if sink.is_full() {
            break;
        }
        let Some((part, external)) = pkg.rel_by_id(&main, &sheet.rid)? else {
            sink.skipped(&sheet.name);
            continue;
        };
        if external {
            sink.skipped(&sheet.name);
            continue;
        }
        named.push(part.clone());
        let Some(sec) = sink.open_section(SectionKind::Sheet, &sheet.name, sheet.hidden) else {
            break;
        };
        let Some(text) = read_xml(pkg, &part)? else {
            sink.skipped(&part);
            sink.drop_if_empty(sec);
            continue;
        };
        let grid = GridBuilder::new(sink.policy, sink.items_left().saturating_sub(pending_items))
            .with_char_budget(sink.chars_left());
        let mut h = SheetHandler::for_display(
            grid,
            &sst,
            &mut formats,
            (wb.date1904, wb.recalc_all),
            sink.policy.max_cell_bytes,
        );
        let res = xml::drive(&text, pkg.limits(), &mut h);
        formulas = formulas.saturating_add(h.formulas);
        if h.formulas_unshared > 0 {
            sink.note(
                NoticeKind::Unsupported,
                "shared formulas too long to be shown for every cell",
            );
        }
        let raw_links = std::mem::take(&mut h.links);
        let uncached = std::mem::take(&mut h.uncached);
        let hidden_cols = h.grid.hidden_columns();
        if hidden_cols > 0 {
            let kind = if h.grid.omits_hidden() {
                NoticeKind::HiddenOmitted
            } else {
                NoticeKind::HiddenShown
            };
            sink.count(kind, "columns", hidden_cols);
        }
        let mut grid = h.grid.finish();
        if !grid.attach_links(&sheet_links(pkg, &part, &raw_links, sink.policy.max_href_bytes)?) {
            sink.truncated("hyperlinks");
        }
        if res.is_err() {
            sink.skipped(&part);
        }
        if grid.truncated {
            sink.truncated("grid");
        }
        let sheet_index = parts.len();
        parts.push((sheet.name.clone(), part.clone()));
        if uncached.is_empty() {
            // Empty sheets still list their name so nothing appears to be missing.
            sink.push(sec, Block::Grid(grid));
        } else {
            // This sheet has formulas without a result: it is pushed once they are calculated.
            pending_items = pending_items.saturating_add(
                grid.rows
                    .iter()
                    .fold(1usize, |n, r| n.saturating_add(1).saturating_add(r.cells.len())),
            );
            waiting.push(Waiting { sec, sheet: sheet_index, grid, styles: uncached });
        }

        // Notes attached to cells, and drawings we do not render.
        for target in pkg.rel_targets(&part, "comments")? {
            if let Some(ctext) = read_xml(pkg, &target)? {
                let mut ch = CommentsHandler::default();
                if xml::drive(&ctext, pkg.limits(), &mut ch).is_ok() {
                    for (r, a, t) in ch.out {
                        comments.push((sheet.name.clone(), r, a, t));
                    }
                } else {
                    sink.skipped(&target);
                }
            }
        }
        if !pkg.rel_targets(&part, "drawing")?.is_empty() {
            drawings = true;
        }
    }

    if !sink.is_full() {
        let extra = pkg.count_unlisted("xl/worksheets/", &named);
        if extra > 0 {
            sink.note_detail(
                NoticeKind::Skipped,
                format!("{extra} worksheet part(s) that the workbook does not list"),
            );
        }
    }

    // Calculate what has no stored result, then hand over the grids that waited for it.
    let candidates: usize = waiting.iter().map(|w| w.styles.len()).sum();
    let outcome = if waiting.is_empty() || candidates > MAX_CALC_FORMULAS {
        // Nothing to calculate, or more than is worth the time: shown as stored (or as text).
        formula::Outcome::default()
    } else {
        calculate(pkg, &parts, sink, &sst, &mut formats, (wb.date1904, wb.recalc_all))?
    };
    let mut calculated = 0u64;
    for mut w in waiting {
        calculated = calculated.saturating_add(fill_calculated(
            &mut w.grid,
            w.sheet,
            &w.styles,
            &outcome,
            &mut formats,
            wb.date1904,
        ));
        sink.push(w.sec, Block::Grid(w.grid));
    }

    if !comments.is_empty()
        && let Some(sec) = sink.open_section(SectionKind::Comments, "", false)
    {
        for (sheet, cell, author, text) in comments {
            let mut runs = Vec::new();
            if !author.is_empty() {
                runs.push(Run {
                    text: format!("{author}: "),
                    style: style::BOLD,
                    href: String::new(),
                    ..Default::default()
                });
            }
            runs.push(Run { text, style: 0, href: String::new(), ..Run::default() });
            let p = Paragraph {
                style: ParaStyle::Comment,
                marker: format!("{sheet}!{cell}"),
                runs,
                ..Paragraph::default()
            };
            if !sink.para(sec, p) {
                break;
            }
        }
    }
    if calculated > 0 {
        sink.count(NoticeKind::FormulasCalculated, "", calculated);
    }
    if formulas > calculated {
        sink.count(NoticeKind::FormulasNotEvaluated, "", formulas - calculated);
    }
    if drawings {
        sink.note(NoticeKind::Unsupported, "drawings and charts");
    }
    Ok(())
}
