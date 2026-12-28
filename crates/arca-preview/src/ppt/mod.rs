//! Legacy PowerPoint presentations (`.ppt`, `.pps`, `.pot`): the binary format of PowerPoint
//! 97–2003.
//!
//! Only *text and structure* are read — nothing is executed:
//!
//! * the **edit chain** (`Current User` -> `UserEditAtom` -> `PersistDirectoryAtom`) tells which
//!   records are the *current* slides and notes pages. Slides that older saves left behind are
//!   not shown, but counted, so a reader knows the file carries more than it displays;
//! * **slide text** comes from the drawing of each slide (`PPDrawing`, Escher shape containers)
//!   and from the document's text lists (`SlideListWithTexts`), which hold the text of
//!   placeholders. Text that no shape refers to is shown too — nothing is silently lost;
//! * **hidden slides** and **hidden or deleted shapes** are shown and labelled;
//! * **bold, italic and underline** come from the character runs of the text, **links inside
//!   the text** from its interactive-info records (their targets are also listed in their own
//!   section);
//! * a **table** is how PowerPoint 97–2003 stores it, a group of one rectangle per cell; a group
//!   whose cells line up in rows and columns is shown as a table;
//! * **speaker notes** follow the slide's content;
//! * pictures, embedded objects, macros (VBA) and animations are never interpreted.
//!
//! Visual slide rendering from Escher `PPDrawing` records lives in [`draw`].
//!
//! Password-protected presentations are reported, not opened. All offsets and counts come from
//! the (untrusted) file and are bounds-checked; every loop and recursion is capped.

use std::collections::{BTreeMap, BTreeSet};

use arca_container::cfb::CompoundFile;

pub(crate) mod draw;
mod records;
mod text;

#[cfg(test)]
mod tests;

use records::{
    BlipMeta, MAX_RECORDS, MAX_TABLE_SHAPES, Shape, all_slide_offsets, collect_picture_blips,
    open_document_stream, plan_from_edits, plan_from_scan, read_document, read_notes, read_slide,
    resolve_doc,
};
use text::{Item, document_code_page, set_byte_text_page, shape_bits, text_blocks};

use crate::PreviewError;
use crate::model::{
    Block, Cell, IMAGE_NONE, ImageInfo, NoticeKind, ParaStyle, Row, SectionKind, Table,
};
use crate::sink::{ParaBuilder, Sink};

/// Groups the values (sorted) into stretches whose members are within `tol` of the first.
fn cluster(mut v: Vec<i32>, tol: i32) -> Vec<i32> {
    v.sort_unstable();
    let mut out: Vec<i32> = Vec::new();
    for x in v {
        if out.last().is_none_or(|&c| x.saturating_sub(c) > tol) {
            out.push(x);
        }
    }
    out
}

/// The cluster `v` belongs to.
fn slot(clusters: &[i32], v: i32, tol: i32) -> Option<usize> {
    clusters.iter().position(|&c| (v.saturating_sub(c)).abs() <= tol)
}

/// A group of shapes that line up in rows and columns, the way PowerPoint 97–2003 stores a
/// table: one rectangle per cell, spanning cells wider than one column.
fn table_of(
    group: &[Shape],
    outline: &[Item],
    used: &mut [bool],
    links: &BTreeMap<u32, String>,
) -> Option<Table> {
    let cells: Vec<(&Shape, [i32; 4])> = group
        .iter()
        .filter(|s| !s.is_group && !s.picture && s.kind != 20)
        .filter_map(|s| s.anchor.map(|a| (s, a)))
        .collect();
    if cells.len() < 4 || cells.len() > MAX_TABLE_SHAPES {
        return None;
    }
    let min_of = |f: &dyn Fn(&[i32; 4]) -> i32| cells.iter().map(|(_, a)| f(a)).min().unwrap_or(0);
    let max_of = |f: &dyn Fn(&[i32; 4]) -> i32| cells.iter().map(|(_, a)| f(a)).max().unwrap_or(0);
    let tol_x = (max_of(&|a| a[2]).saturating_sub(min_of(&|a| a[0])) / 200).max(8);
    let tol_y = (max_of(&|a| a[3]).saturating_sub(min_of(&|a| a[1])) / 200).max(8);
    let cols = cluster(cells.iter().map(|(_, a)| a[0]).collect(), tol_x);
    let rows = cluster(cells.iter().map(|(_, a)| a[1]).collect(), tol_y);
    let (nr, nc) = (rows.len(), cols.len());
    if nr < 2 || nc < 2 || nr.saturating_mul(nc) > cells.len().saturating_mul(4) / 3 + 1 {
        return None;
    }
    let mut at: Vec<Option<(usize, usize)>> = vec![None; nr.saturating_mul(nc)];
    for (k, (_, a)) in cells.iter().enumerate() {
        let r = slot(&rows, a[1], tol_y)?;
        let c = slot(&cols, a[0], tol_x)?;
        let span = cols
            .iter()
            .enumerate()
            .filter(|&(i, &x)| {
                i >= c && x >= a[0].saturating_sub(tol_x) && x < a[2].saturating_sub(tol_x)
            })
            .count()
            .max(1);
        for i in 0..span {
            let cell = at.get_mut(r * nc + c + i)?;
            if cell.is_some() {
                return None;
            }
            *cell = Some((k, if i == 0 { span } else { 0 }));
        }
    }
    let mut table = Table::default();
    for r in 0..nr {
        let mut row = Row::default();
        for c in 0..nc {
            match at.get(r * nc + c).copied().flatten() {
                Some((_, 0)) => {}
                Some((k, span)) => {
                    let (shape, _) = cells.get(k)?;
                    let mut blocks: Vec<(bool, Block)> = Vec::new();
                    for item in &shape.items {
                        match item {
                            Item::Text(t) => {
                                text_blocks(t, shape_bits(Some(shape)), false, links, &mut blocks);
                            }
                            Item::Ref(i) => {
                                if let Some(Item::Text(t)) = outline.get(*i)
                                    && let Some(u) = used.get_mut(*i)
                                    && !*u
                                {
                                    *u = true;
                                    text_blocks(
                                        t,
                                        shape_bits(Some(shape)),
                                        false,
                                        links,
                                        &mut blocks,
                                    );
                                }
                            }
                        }
                    }
                    let paras = blocks
                        .into_iter()
                        .filter_map(|(_, b)| match b {
                            Block::Para(p) => Some(p),
                            _ => None,
                        })
                        .collect();
                    row.cells.push(Cell {
                        span: u16::try_from(span).unwrap_or(1),
                        header: false,
                        paras,
                        ..Cell::default()
                    });
                }
                None => row.cells.push(Cell { span: 1, header: false, ..Cell::default() }),
            }
        }
        table.rows.push(row);
    }
    Some(table)
}

/// Turns the shapes of a slide or notes page into blocks. Text that no shape refers to follows.
fn shape_blocks(
    shapes: &[Shape],
    outline: &[Item],
    notes: bool,
    links: &BTreeMap<u32, String>,
    blips: &[BlipMeta],
    images: &mut u64,
) -> Vec<(bool, Block)> {
    let mut out: Vec<(bool, Block)> = Vec::new();
    let mut used = vec![false; outline.len()];
    let mut i = 0usize;
    let mut no_table_until = 0usize;
    while let Some(shape) = shapes.get(i) {
        if shape.group != 0 && i >= no_table_until && !notes {
            let end = shapes
                .iter()
                .enumerate()
                .skip(i)
                .find(|(_, s)| s.group != shape.group)
                .map_or(shapes.len(), |(j, _)| j);
            let run = shapes.get(i..end).unwrap_or(&[]);
            if let Some(table) = table_of(run, outline, &mut used, links) {
                out.push((false, Block::Table(table)));
                i = end;
                continue;
            }
            no_table_until = end;
        }
        i += 1;
        for item in &shape.items {
            match item {
                Item::Text(t) => text_blocks(t, shape_bits(Some(shape)), notes, links, &mut out),
                Item::Ref(r) => {
                    if let Some(Item::Text(t)) = outline.get(*r)
                        && let Some(u) = used.get_mut(*r)
                        && !*u
                    {
                        *u = true;
                        text_blocks(t, shape_bits(Some(shape)), notes, links, &mut out);
                    }
                }
            }
        }
        if shape.picture && !notes {
            *images = images.saturating_add(1);
            let info = if shape.pib >= 1
                && let Some(idx) = usize::try_from(shape.pib - 1).ok()
                && let Some(meta) = blips.get(idx)
            {
                ImageInfo {
                    media: meta.media.to_owned(),
                    bytes: meta.bytes,
                    id: shape.pib,
                    ..ImageInfo::default()
                }
            } else {
                ImageInfo { id: IMAGE_NONE, ..ImageInfo::default() }
            };
            out.push((false, Block::Image(info)));
        }
    }
    for (item, u) in outline.iter().zip(&used) {
        if !*u && let Item::Text(t) = item {
            text_blocks(t, 0, notes, links, &mut out);
        }
    }
    out
}

/// Extracts a legacy PowerPoint presentation into `sink`.
pub(crate) fn extract(cf: &CompoundFile<'_>, sink: &mut Sink<'_>) -> Result<(), PreviewError> {
    let (stream, current_edit) = open_document_stream(cf)?;
    let (edits, doc_rec) = resolve_doc(&stream, current_edit)?;
    set_byte_text_page(doc_rec.as_ref().map_or(1252, document_code_page));
    let info = doc_rec.as_ref().map(read_document).unwrap_or_default();

    let mut plans = match edits.as_ref() {
        Some(e) => plan_from_edits(&stream, e, &info),
        None => Vec::new(),
    };
    let mut best_effort = false;
    if plans.is_empty() {
        plans = plan_from_scan(&stream, &info);
        best_effort = !plans.is_empty();
    }
    if best_effort {
        sink.note(NoticeKind::BestEffort, "damaged presentation structure");
    }

    let blips = collect_picture_blips(cf);
    let mut budget = MAX_RECORDS;
    let mut images = 0u64;
    for plan in &plans {
        if sink.is_full() {
            break;
        }
        let slide = read_slide(&plan.slide, &mut budget);
        let mut blocks = shape_blocks(
            &slide.shapes,
            &plan.outline,
            false,
            &info.link_targets,
            &blips,
            &mut images,
        );
        if let Some((notes_rec, notes_items)) = &plan.notes {
            let shapes = read_notes(notes_rec, &mut budget);
            let notes: Vec<(bool, Block)> =
                shape_blocks(&shapes, notes_items, true, &info.link_targets, &blips, &mut images)
                    .into_iter()
                    .filter(|(_, b)| !matches!(b, Block::Image(_)))
                    .collect();
            let (titles, rest): (Vec<_>, Vec<_>) = blocks.drain(..).partition(|(t, _)| *t);
            blocks = titles.into_iter().chain(rest).chain(notes).collect();
        } else {
            let (titles, rest): (Vec<_>, Vec<_>) = blocks.drain(..).partition(|(t, _)| *t);
            blocks = titles.into_iter().chain(rest).collect();
        }
        let name = blocks
            .iter()
            .find_map(|(is_title, b)| match b {
                Block::Para(p) if *is_title && !p.is_blank() => {
                    Some(p.text().chars().take(80).collect::<String>())
                }
                _ => None,
            })
            .or_else(|| {
                blocks.iter().find_map(|(_, b)| match b {
                    Block::Para(p) if p.style != ParaStyle::Note && !p.is_blank() => {
                        Some(p.text().chars().take(80).collect::<String>())
                    }
                    _ => None,
                })
            })
            .unwrap_or_default();
        let Some(sec) = sink.open_section(SectionKind::Slide, &name, slide.hidden) else {
            break;
        };
        for (_, b) in blocks {
            let pushed = match b {
                Block::Image(i) => sink.image(sec, i),
                other => sink.push(sec, other),
            };
            if !pushed {
                break;
            }
        }
    }

    if !best_effort {
        let current: BTreeSet<usize> = plans.iter().map(|p| p.offset).collect();
        let stale = all_slide_offsets(&stream).difference(&current).count();
        if stale > 0 {
            sink.note_detail(NoticeKind::Skipped, format!("older revisions of slides: {stale}"));
        }
    }

    if !info.links.is_empty()
        && !sink.is_full()
        && let Some(sec) = sink.open_section(SectionKind::Notes, "Hyperlinks", false)
    {
        for (name, target) in &info.links {
            let mut b = ParaBuilder::new();
            if name.is_empty() || name == target {
                b.text(target, 0, target);
            } else if target.is_empty() {
                b.text(name, 0, "");
            } else {
                b.text(&format!("{name} → {target}"), 0, target);
            }
            if !sink.para(sec, b.take(ParaStyle::Body)) {
                break;
            }
        }
    }

    if info.embedded {
        sink.note(NoticeKind::Unsupported, "embedded objects and macros");
    }
    Ok(())
}
