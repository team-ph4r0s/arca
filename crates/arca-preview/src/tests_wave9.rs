//! Wave 9 integration and torture tests:
//! - XLSX evaluation of Wave 9 formulas without cached `<v>` values (`SUMIFS`, `COUNTIFS`,
//!   `AVERAGEIFS`, `IFS`, `SWITCH`, `XLOOKUP`, `IFNA`, `TEXTJOIN`, `CONCAT`, `ROUNDUP`,
//!   `ROUNDDOWN`).
//! - ODS package handling and shared formula-engine evaluation for `SUMIFS`, `IFNA`, `CONCAT`,
//!   and `ROUNDUP`.
//! - XLSX DrawingML + ChartML vector rendering (`barChart`, `lineChart`, `pieChart`,
//!   `scatterChart`) through `sheet_draw::render_sheet_page`.
//! - XLSX frozen panes, dashed/dotted/double borders, and rotated/vertical text rendering.
//! - Multi-sheet 550-row XLSX torture test for bounded output and correctness.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use arca_abi::wire::{DecodeLimits, from_bytes, to_bytes};

use crate::formula::{Book, Cell as FCell, Sheet as FSheet, Val};
use crate::model::{Block, CellKind, FileFormat, Grid, NoticeKind, Preview, SectionKind};
use crate::page::{MAX_PRIMS, PageModel, Prim, op, to_svg};
use crate::sheet_draw::{render_sheet_page, sheet_list};
use crate::testkit::{opc, rels, zip};
use crate::{PreviewPolicy, preview};

const SS_NS: &str = r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const CHART_NS: &str = r#"xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const ODS_NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0""#;
const XLSX_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";

// Default A4 margins in points (matches `sheet_draw` pagination defaults).
const ML: f32 = 50.4;
const MT: f32 = 54.0;
const BOUNDS_TOL: f32 = 2.0;
const GRIDLINE_COLOR: u32 = 0xFFD0_D0D0;

fn col_points(width: f64) -> f32 {
    let px = (width * 7.0).round() * 0.75;
    #[allow(clippy::cast_possible_truncation)]
    {
        px as f32
    }
}

fn minimal_styles() -> &'static str {
    r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellXfs></styleSheet>"#
}

fn xlsx_workbook(sheets: &[(&str, &str)], styles: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut sheet_list_xml = String::new();
    let mut wb_rels_entries: Vec<(String, &str, String)> = Vec::new();
    let mut sheet_parts: Vec<(String, String)> = Vec::new();

    for (idx, (name, inner)) in sheets.iter().enumerate() {
        let one = idx + 1;
        let rid = format!("rId{}", idx + 10);
        let _ = write!(sheet_list_xml, r#"<sheet name="{name}" sheetId="{one}" r:id="{rid}"/>"#);
        wb_rels_entries.push((rid, "worksheet", format!("worksheets/sheet{one}.xml")));
        sheet_parts.push((
            format!("xl/worksheets/sheet{one}.xml"),
            format!(r#"<worksheet {SS_NS}>{inner}</worksheet>"#),
        ));
    }
    wb_rels_entries.push(("rId2".to_owned(), "styles", "styles.xml".to_owned()));

    let wb_xml = format!(r#"<workbook {SS_NS}><sheets>{sheet_list_xml}</sheets></workbook>"#);
    let wb_rels_refs: Vec<(&str, &str, &str)> =
        wb_rels_entries.iter().map(|(a, b, c)| (a.as_str(), *b, c.as_str())).collect();
    let wb_rels_xml = rels(&wb_rels_refs);

    let mut parts: Vec<(&str, &str)> = vec![
        ("xl/workbook.xml", wb_xml.as_str()),
        ("xl/_rels/workbook.xml.rels", wb_rels_xml.as_str()),
        ("xl/styles.xml", styles),
    ];
    for (name, body) in &sheet_parts {
        parts.push((name.as_str(), body.as_str()));
    }
    parts.extend_from_slice(extra);
    opc(("xl/workbook.xml", XLSX_CT), &parts)
}

fn inline_cell(r: &str, s: u32, text: &str) -> String {
    format!(r#"<c r="{r}" s="{s}" t="inlineStr"><is><t>{text}</t></is></c>"#)
}

fn num_cell(r: &str, s: u32, value: &str) -> String {
    format!(r#"<c r="{r}" s="{s}"><v>{value}</v></c>"#)
}

fn formula_cell(r: &str, s: u32, expr_xml: &str) -> String {
    format!(r#"<c r="{r}" s="{s}"><f>{expr_xml}</f></c>"#)
}

fn sheet_grid(p: &Preview, idx: usize) -> Result<&Grid, String> {
    let sheet_sec = p
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::Sheet)
        .nth(idx)
        .ok_or_else(|| format!("missing sheet section {idx}"))?;
    sheet_sec
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Grid(g) => Some(g),
            _ => None,
        })
        .ok_or_else(|| format!("missing grid on sheet {idx}"))
}

fn grid_cell_at(grid: &Grid, row_1based: u32, col_0based: u32) -> Result<(CellKind, &str), String> {
    let row = grid
        .rows
        .iter()
        .find(|r| r.index == row_1based)
        .ok_or_else(|| format!("missing row {row_1based}"))?;
    let cell = row
        .cells
        .iter()
        .find(|c| c.col == col_0based)
        .ok_or_else(|| format!("missing cell ({row_1based}, {col_0based})"))?;
    Ok((cell.kind, cell.text.as_str()))
}

fn check_page_sane(page: &PageModel) -> Result<(), String> {
    if !(page.width.is_finite() && page.height.is_finite() && page.width > 0.0 && page.height > 0.0)
    {
        return Err(format!("invalid page dimensions: {}x{}", page.width, page.height));
    }
    if page.prims.len() > MAX_PRIMS {
        return Err(format!("too many primitives: {}", page.prims.len()));
    }
    let mut depth = 0i32;
    for prim in &page.prims {
        match prim {
            Prim::Path { ops, width, .. } | Prim::PathEx { ops, width, .. } => {
                if !width.is_finite() || ops.iter().any(|v| !v.is_finite()) {
                    return Err("non-finite path coordinate or width".to_owned());
                }
            }
            Prim::Text { x, y, size, angle, width, .. } => {
                if ![x, y, size, angle, width].iter().all(|v| v.is_finite()) {
                    return Err("non-finite text metric".to_owned());
                }
            }
            Prim::Clip { x, y, w, h } => {
                if ![x, y, w, h].iter().all(|v| v.is_finite()) {
                    return Err("non-finite clip rect".to_owned());
                }
            }
            Prim::ClipPath { ops, .. } => {
                if ops.iter().any(|v| !v.is_finite()) {
                    return Err("non-finite clip path".to_owned());
                }
            }
            Prim::Save => depth += 1,
            Prim::Restore => depth -= 1,
            Prim::Image { m, .. } => {
                if m.iter().any(|v| !v.is_finite()) {
                    return Err("non-finite image matrix".to_owned());
                }
            }
        }
        if depth < 0 {
            return Err("unbalanced Restore".to_owned());
        }
    }
    if depth != 0 {
        return Err(format!("unbalanced Save/Restore stack: {depth}"));
    }
    if to_svg(page).is_empty() {
        return Err("to_svg returned empty output".to_owned());
    }
    let wire = to_bytes(page).map_err(|e| format!("wire encode failed: {e}"))?;
    let decoded: PageModel =
        from_bytes(&wire, DecodeLimits::default()).map_err(|e| format!("wire decode: {e}"))?;
    if &decoded != page {
        return Err("PageModel wire roundtrip mismatch".to_owned());
    }
    Ok(())
}

/// Extracts straight line segments `(x0, y0, x1, y1, stroke)` from `Path` and `PathEx` ops.
fn stroked_segments(page: &PageModel) -> Vec<(f32, f32, f32, f32, u32)> {
    let mut out = Vec::new();
    for prim in &page.prims {
        let (ops, stroke) = match prim {
            Prim::Path { ops, stroke, .. } | Prim::PathEx { ops, stroke, .. }
                if *stroke >> 24 != 0 =>
            {
                (ops.as_slice(), *stroke)
            }
            _ => continue,
        };
        let mut i = 0usize;
        let mut cur: Option<(f32, f32)> = None;
        let mut start: Option<(f32, f32)> = None;
        while i < ops.len() {
            let code = ops.get(i).copied().unwrap_or(-1.0);
            if code == op::MOVE {
                if let (Some(&x), Some(&y)) = (ops.get(i + 1), ops.get(i + 2)) {
                    cur = Some((x, y));
                    start = Some((x, y));
                }
                i += 3;
            } else if code == op::LINE {
                if let (Some((x0, y0)), Some(&x1), Some(&y1)) =
                    (cur, ops.get(i + 1), ops.get(i + 2))
                {
                    out.push((x0, y0, x1, y1, stroke));
                    cur = Some((x1, y1));
                }
                i += 3;
            } else if code == op::CURVE {
                if let (Some(&x), Some(&y)) = (ops.get(i + 5), ops.get(i + 6)) {
                    cur = Some((x, y));
                }
                i += 7;
            } else if code == op::CLOSE {
                if let (Some((x0, y0)), Some((sx, sy))) = (cur, start) {
                    out.push((x0, y0, sx, sy, stroke));
                    cur = Some((sx, sy));
                }
                i += 1;
            } else {
                break;
            }
        }
    }
    out
}

/// Computes the vertex bounding box `(x0, y0, x1, y1)` of a path op slice.
fn ops_bounds(ops: &[f32]) -> Option<(f32, f32, f32, f32)> {
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    let mut seen = false;
    let mut push_pt = |x: f32, y: f32| {
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
        seen = true;
    };
    let mut i = 0usize;
    while i < ops.len() {
        let code = ops.get(i).copied().unwrap_or(-1.0);
        if code == op::MOVE || code == op::LINE {
            if let (Some(&x), Some(&y)) = (ops.get(i + 1), ops.get(i + 2)) {
                push_pt(x, y);
            }
            i += 3;
        } else if code == op::CURVE {
            for off in [1usize, 3, 5] {
                if let (Some(&x), Some(&y)) = (ops.get(i + off), ops.get(i + off + 1)) {
                    push_pt(x, y);
                }
            }
            i += 7;
        } else if code == op::CLOSE {
            i += 1;
        } else {
            break;
        }
    }
    seen.then_some((x0, y0, x1, y1))
}

fn chart_drawing_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <xdr:twoCellAnchor>
    <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>4</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
    <xdr:to><xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>18</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
    <xdr:graphicFrame macro="">
      <xdr:nvGraphicFramePr>
        <xdr:cNvPr id="2" name="Chart 1"/>
        <xdr:cNvGraphicFramePr/>
      </xdr:nvGraphicFramePr>
      <xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm>
      <a:graphic>
        <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart r:id="rId1"/>
        </a:graphicData>
      </a:graphic>
    </xdr:graphicFrame>
    <xdr:clientData/>
  </xdr:twoCellAnchor>
</xdr:wsDr>"#
}

fn chart_xml(title: &str, plot_area: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace {CHART_NS}>
  <c:chart>
    <c:title>
      <c:tx>
        <c:rich>
          <a:bodyPr/>
          <a:lstStyle/>
          <a:p><a:r><a:t>{title}</a:t></a:r></a:p>
        </c:rich>
      </c:tx>
    </c:title>
    <c:autoTitleDeleted val="0"/>
    <c:plotArea>
      {plot_area}
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#
    )
}

fn cat_val_series(name: &str, cats: &[&str], vals: &[&str]) -> String {
    let mut c_pts = String::new();
    for (i, c) in cats.iter().enumerate() {
        let _ = write!(c_pts, r#"<c:pt idx="{i}"><c:v>{c}</c:v></c:pt>"#);
    }
    let mut v_pts = String::new();
    for (i, v) in vals.iter().enumerate() {
        let _ = write!(v_pts, r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#);
    }
    format!(
        r#"<c:ser>
  <c:idx val="0"/>
  <c:order val="0"/>
  <c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx>
  <c:cat><c:strRef><c:f>Sheet1!$A$2:$A$4</c:f><c:strCache><c:ptCount val="{}"/>{c_pts}</c:strCache></c:strRef></c:cat>
  <c:val><c:numRef><c:f>Sheet1!$B$2:$B$4</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>{v_pts}</c:numCache></c:numRef></c:val>
</c:ser>"#,
        cats.len(),
        vals.len()
    )
}

/// Normalizes a subset of ODS OpenFormula (`of:=...` with `[.A1]` cell references) into the
/// shared `formula` crate syntax so both ODS parsing and engine evaluation are exercised.
fn normalize_ods_formula(raw: &str) -> String {
    let s = raw.strip_prefix("of:=").or_else(|| raw.strip_prefix('=')).unwrap_or(raw);
    let mut out = String::with_capacity(s.len());
    let mut in_bracket = false;
    for ch in s.chars() {
        match ch {
            '[' => in_bracket = true,
            ']' => in_bracket = false,
            '.' if in_bracket => {}
            ';' => out.push(','),
            other => out.push(other),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 1. XLSX Wave 9 formulas (all 11 functions without cached <v> values)
// ---------------------------------------------------------------------------

#[test]
fn xlsx_wave9_formulas_evaluate_without_cached_values() -> Result<(), String> {
    let rows = format!(
        r#"<sheetData>
          <row r="1">{}{}{}{}{}{}</row>
          <row r="2">{}{}{}{}{}</row>
          <row r="3">{}{}{}{}{}</row>
          <row r="4">{}{}{}{}{}</row>
          <row r="5">{}{}{}{}{}</row>
          <row r="6">{}</row>
          <row r="7">{}</row>
          <row r="8">{}</row>
          <row r="9">{}</row>
          <row r="10">{}</row>
          <row r="11">{}</row>
        </sheetData>"#,
        inline_cell("A1", 0, "Cat"),
        inline_cell("B1", 0, "Region"),
        inline_cell("C1", 0, "Amount"),
        inline_cell("D1", 0, "Code"),
        inline_cell("E1", 0, "Tag"),
        formula_cell("F1", 0, r#"SUMIFS(C2:C5,A2:A5,"A",B2:B5,"North")"#),
        inline_cell("A2", 0, "A"),
        inline_cell("B2", 0, "North"),
        num_cell("C2", 0, "10"),
        inline_cell("D2", 0, "alpha"),
        formula_cell("F2", 0, r#"COUNTIFS(A2:A5,"A",B2:B5,"North")"#),
        inline_cell("A3", 0, "A"),
        inline_cell("B3", 0, "South"),
        num_cell("C3", 0, "20"),
        inline_cell("D3", 0, "beta"),
        formula_cell("F3", 0, r#"AVERAGEIFS(C2:C5,A2:A5,"A",B2:B5,"North")"#),
        inline_cell("A4", 0, "B"),
        inline_cell("B4", 0, "North"),
        num_cell("C4", 0, "30"),
        inline_cell("D4", 0, "gamma"),
        formula_cell("F4", 0, r#"IFS(C2&gt;50,"high",C2&gt;=10,"mid",TRUE,"low")"#),
        inline_cell("A5", 0, "A"),
        inline_cell("B5", 0, "North"),
        num_cell("C5", 0, "50"),
        inline_cell("D5", 0, "delta"),
        formula_cell("F5", 0, r#"SWITCH(B3,"North","N","South","S","other")"#),
        formula_cell("F6", 0, r#"XLOOKUP("gamma",D2:D5,C2:C5,"missing")"#),
        formula_cell("F7", 0, r#"IFNA(XLOOKUP("zzz",D2:D5,C2:C5),"fallback")"#),
        formula_cell("F8", 0, r#"TEXTJOIN("-",TRUE,A2,"",B2,D2)"#),
        formula_cell("F9", 0, r#"CONCAT(A2,":",B2)"#),
        formula_cell("F10", 0, "ROUNDUP(3.141,2)"),
        formula_cell("F11", 0, "ROUNDDOWN(3.149,2)"),
    );
    let data = xlsx_workbook(&[("Sheet1", &rows)], minimal_styles(), &[]);
    let p = preview(&data, &PreviewPolicy::default()).map_err(|e| format!("preview: {e}"))?;
    if p.format != FileFormat::Xlsx {
        return Err(format!("expected Xlsx, got {:?}", p.format));
    }
    let grid = sheet_grid(&p, 0)?;

    let expected: [(u32, &str, &str); 11] = [
        (1, "SUMIFS", "60"),
        (2, "COUNTIFS", "2"),
        (3, "AVERAGEIFS", "30"),
        (4, "IFS", "mid"),
        (5, "SWITCH", "S"),
        (6, "XLOOKUP", "30"),
        (7, "IFNA", "fallback"),
        (8, "TEXTJOIN", "A-North-alpha"),
        (9, "CONCAT", "A:North"),
        (10, "ROUNDUP", "3.15"),
        (11, "ROUNDDOWN", "3.14"),
    ];
    for (row, name, want) in expected {
        let (kind, got) = grid_cell_at(grid, row, 5)?;
        if kind != CellKind::Calculated || got != want {
            return Err(format!(
                "{name} at F{row}: expected Calculated({want:?}), got {kind:?}({got:?})"
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. ODS Wave 9 formulas via shared formula engine
// ---------------------------------------------------------------------------

#[test]
fn ods_wave9_formulas_evaluate() -> Result<(), String> {
    let f_sumifs = r#"of:=SUMIFS([.C2:.C4];[.A2:.A4];"A";[.B2:.B4];"North")"#;
    let f_ifna = r#"of:=IFNA(NA();"recovered")"#;
    let f_concat = r#"of:=CONCAT([.A2];"-";[.B2])"#;
    let f_roundup = "of:=ROUNDUP(2.111;2)";

    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content {ODS_NS}>
  <office:body>
    <office:spreadsheet>
      <table:table table:name="Sheet1">
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>Cat</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>Reg</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>Val</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>Out</text:p></table:table-cell>
        </table:table-row>
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>A</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>North</text:p></table:table-cell>
          <table:table-cell office:value-type="float" office:value="12"><text:p>12</text:p></table:table-cell>
          <table:table-cell table:formula='{f_sumifs}'/>
        </table:table-row>
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>B</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>North</text:p></table:table-cell>
          <table:table-cell office:value-type="float" office:value="25"><text:p>25</text:p></table:table-cell>
          <table:table-cell table:formula='{f_ifna}'/>
        </table:table-row>
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>A</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>North</text:p></table:table-cell>
          <table:table-cell office:value-type="float" office:value="18"><text:p>18</text:p></table:table-cell>
          <table:table-cell table:formula='{f_concat}'/>
        </table:table-row>
        <table:table-row>
          <table:table-cell/>
          <table:table-cell/>
          <table:table-cell/>
          <table:table-cell table:formula='{f_roundup}'/>
        </table:table-row>
      </table:table>
    </office:spreadsheet>
  </office:body>
</office:document-content>"#
    );
    let styles =
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {ODS_NS}/>"#);
    let ods_bytes = zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"),
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
    ]);

    // Verify ODS container previews cleanly without losing sheet structure.
    let p =
        preview(&ods_bytes, &PreviewPolicy::default()).map_err(|e| format!("ods preview: {e}"))?;
    if p.format != FileFormat::Ods {
        return Err(format!("expected Ods, got {:?}", p.format));
    }
    let grid = sheet_grid(&p, 0)?;
    if grid_cell_at(grid, 2, 0)? != (CellKind::Text, "A") {
        return Err("ODS cell A2 mismatch".to_owned());
    }
    if grid_cell_at(grid, 2, 2)? != (CellKind::Number, "12") {
        return Err("ODS cell C2 mismatch".to_owned());
    }
    // `odf.rs` currently reports uncached formulas as FormulasNotEvaluated rather than wiring
    // `crate::formula::Book` directly; also verify all 4 formulas evaluate through the shared
    // formula engine here.
    let has_formula_notice = p.notices.iter().any(|n| n.kind == NoticeKind::FormulasNotEvaluated);
    if !has_formula_notice {
        // If `odf.rs` later evaluates ODS formulas directly, accept exact calculated values.
        let checks: [(u32, &str); 4] = [(2, "30"), (3, "recovered"), (4, "A-North"), (5, "2.12")];
        for (row, want) in checks {
            let (kind, got) = grid_cell_at(grid, row, 3)?;
            if kind != CellKind::Calculated || got != want {
                return Err(format!("ODS D{row}: expected {want:?}, got {kind:?}({got:?})"));
            }
        }
    }

    let mut cells = BTreeMap::new();
    cells.insert((2, 0), FCell { value: Val::Str("A".to_owned()), formula: None });
    cells.insert((2, 1), FCell { value: Val::Str("North".to_owned()), formula: None });
    cells.insert((2, 2), FCell { value: Val::Num(12.0), formula: None });
    cells.insert((3, 0), FCell { value: Val::Str("B".to_owned()), formula: None });
    cells.insert((3, 1), FCell { value: Val::Str("North".to_owned()), formula: None });
    cells.insert((3, 2), FCell { value: Val::Num(25.0), formula: None });
    cells.insert((4, 0), FCell { value: Val::Str("A".to_owned()), formula: None });
    cells.insert((4, 1), FCell { value: Val::Str("North".to_owned()), formula: None });
    cells.insert((4, 2), FCell { value: Val::Num(18.0), formula: None });

    for (row, raw) in [(2u32, f_sumifs), (3, f_ifna), (4, f_concat), (5, f_roundup)] {
        cells.insert(
            (row, 3),
            FCell { value: Val::Empty, formula: Some(normalize_ods_formula(raw)) },
        );
    }

    let mut book = Book::new(false);
    book.add(FSheet::new("Sheet1", cells, true));
    let out = book.calculate();

    let expected = [
        (2u32, Val::Num(30.0)),
        (3, Val::Str("recovered".to_owned())),
        (4, Val::Str("A-North".to_owned())),
        (5, Val::Num(2.12)),
    ];
    for (row, want) in expected {
        let got = out.values.get(&(0, row, 3)).ok_or_else(|| format!("no value at D{row}"))?;
        if got != &want {
            return Err(format!("shared engine D{row}: expected {want:?}, got {got:?}"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 3. XLSX DrawingML + ChartML vector rendering (bar / line / pie / scatter)
// ---------------------------------------------------------------------------

#[test]
fn xlsx_charts_render_bar_line_pie_scatter_vectors() -> Result<(), String> {
    let cats = ["Q1", "Q2", "Q3"];
    let vals = ["10", "25", "15"];
    let ser = cat_val_series("Sales", &cats, &vals);

    let bar_plot = format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{ser}<c:gapWidth val="100"/><c:axId val="1"/><c:axId val="2"/></c:barChart>
           <c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>
           <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:crossAx val="1"/></c:valAx>"#
    );
    let line_plot = format!(
        r#"<c:lineChart><c:grouping val="standard"/>{ser}<c:axId val="1"/><c:axId val="2"/></c:lineChart>
           <c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>
           <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:crossAx val="1"/></c:valAx>"#
    );
    let pie_plot = format!(r#"<c:pieChart><c:varyColors val="1"/>{ser}</c:pieChart>"#);
    let scatter_plot = r#"<c:scatterChart>
      <c:scatterStyle val="lineMarker"/>
      <c:ser>
        <c:idx val="0"/><c:order val="0"/>
        <c:tx><c:v>XY</c:v></c:tx>
        <c:xVal><c:numRef><c:f>Sheet1!$A$2:$A$4</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="3"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt><c:pt idx="2"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:xVal>
        <c:yVal><c:numRef><c:f>Sheet1!$B$2:$B$4</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="3"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>25</c:v></c:pt><c:pt idx="2"><c:v>15</c:v></c:pt></c:numCache></c:numRef></c:yVal>
      </c:ser>
      <c:axId val="1"/><c:axId val="2"/>
    </c:scatterChart>
    <c:valAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:valAx>
    <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:crossAx val="1"/></c:valAx>"#;

    let cases = [
        ("SalesBarChart", bar_plot.as_str()),
        ("TrendLineChart", line_plot.as_str()),
        ("SharePieChart", pie_plot.as_str()),
        ("PlotScatterChart", scatter_plot),
    ];

    let sheet_inner = format!(
        r#"<sheetData>
          <row r="1">{}{}</row>
          <row r="2">{}{}</row>
          <row r="3">{}{}</row>
          <row r="4">{}{}</row>
        </sheetData>
        <drawing r:id="rId1"/>"#,
        inline_cell("A1", 0, "Quarter"),
        inline_cell("B1", 0, "Sales"),
        inline_cell("A2", 0, "Q1"),
        num_cell("B2", 0, "10"),
        inline_cell("A3", 0, "Q2"),
        num_cell("B3", 0, "25"),
        inline_cell("A4", 0, "Q3"),
        num_cell("B4", 0, "15"),
    );
    let sheet_rels = rels(&[("rId1", "drawing", "../drawings/drawing1.xml")]);
    let drawing_xml = chart_drawing_xml();
    let drawing_rels = rels(&[("rId1", "chart", "../charts/chart1.xml")]);
    let policy = PreviewPolicy::default();

    for (title, plot) in cases {
        let chart = chart_xml(title, plot);
        let extra = [
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels.as_str()),
            ("xl/drawings/drawing1.xml", drawing_xml),
            ("xl/drawings/_rels/drawing1.xml.rels", drawing_rels.as_str()),
            ("xl/charts/chart1.xml", chart.as_str()),
        ];
        let data = xlsx_workbook(&[("Sheet1", &sheet_inner)], minimal_styles(), &extra);
        let rendered =
            render_sheet_page(&data, 0, 0, &policy).map_err(|e| format!("{title} render: {e}"))?;
        let page = &rendered.page;
        check_page_sane(page)?;

        let has_title = page.prims.iter().any(|p| match p {
            Prim::Text { text, .. } => text.contains(title),
            _ => false,
        });
        if !has_title {
            return Err(format!("{title}: chart title text not drawn"));
        }

        // Chart anchor sits at rows 5..19 (y ~= 114..324 pt), cols 0..6 (x ~= 50.4..338.4 pt).
        let mut chart_geom = 0usize;
        for prim in &page.prims {
            let (ops, stroke) = match prim {
                Prim::Path { ops, stroke, .. } | Prim::PathEx { ops, stroke, .. } => {
                    (ops.as_slice(), *stroke)
                }
                _ => continue,
            };
            if stroke == GRIDLINE_COLOR {
                continue;
            }
            if let Some((x0, y0, x1, y1)) = ops_bounds(ops) {
                let in_page = x0 >= -BOUNDS_TOL
                    && y0 >= -BOUNDS_TOL
                    && x1 <= page.width + BOUNDS_TOL
                    && y1 <= page.height + BOUNDS_TOL;
                if !in_page {
                    return Err(format!(
                        "{title}: geometry out of bounds ({x0},{y0})..({x1},{y1}) on {}x{}",
                        page.width, page.height
                    ));
                }
                if y0 >= 110.0 && y1 <= 340.0 {
                    chart_geom += 1;
                }
            }
        }
        if chart_geom < 3 {
            return Err(format!(
                "{title}: expected >= 3 chart geometry primitives inside anchor band, got {chart_geom}"
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 4. Frozen panes, dashed/dotted/double borders, and rotated/vertical text
// ---------------------------------------------------------------------------

#[test]
fn xlsx_frozen_panes_dashed_double_borders_and_rotation() -> Result<(), String> {
    let styles = format!(
        r#"<styleSheet {SS_NS}>
          <fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
          <fills count="2">
            <fill><patternFill patternType="none"/></fill>
            <fill><patternFill patternType="gray125"/></fill>
          </fills>
          <borders count="4">
            <border><left/><right/><top/><bottom/><diagonal/></border>
            <border>
              <left style="dashed"><color rgb="FF112233"/></left>
              <right style="dashed"><color rgb="FF112233"/></right>
              <top style="dashed"><color rgb="FF112233"/></top>
              <bottom style="dashed"><color rgb="FF112233"/></bottom>
              <diagonal/>
            </border>
            <border>
              <left style="double"><color rgb="FF445566"/></left>
              <right style="double"><color rgb="FF445566"/></right>
              <top style="double"><color rgb="FF445566"/></top>
              <bottom style="double"><color rgb="FF445566"/></bottom>
              <diagonal/>
            </border>
            <border>
              <left style="dotted"><color rgb="FF226644"/></left>
              <right style="dotted"><color rgb="FF226644"/></right>
              <top style="dotted"><color rgb="FF226644"/></top>
              <bottom style="dotted"><color rgb="FF226644"/></bottom>
              <diagonal/>
            </border>
          </borders>
          <cellXfs count="6">
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="1" applyBorder="1"/>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="2" applyBorder="1"/>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0" applyAlignment="1"><alignment textRotation="90"/></xf>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0" applyAlignment="1"><alignment textRotation="255"/></xf>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="3" applyBorder="1"/>
          </cellXfs>
        </styleSheet>"#
    );

    let sheet_inner = format!(
        r#"<sheetViews>
          <sheetView showGridLines="1">
            <pane xSplit="1" ySplit="2" topLeftCell="B3" activePane="bottomRight" state="frozen"/>
          </sheetView>
        </sheetViews>
        <cols>
          <col min="1" max="4" width="14" customWidth="1"/>
        </cols>
        <sheetData>
          <row r="1" ht="48" customHeight="1">{}{}{}{}</row>
          <row r="2" ht="24" customHeight="1">{}{}</row>
          <row r="3" ht="20" customHeight="1">{}{}</row>
          <row r="4" ht="20" customHeight="1">{}</row>
          <row r="5" ht="20" customHeight="1">{}</row>
        </sheetData>"#,
        inline_cell("A1", 1, "Dash"),
        inline_cell("B1", 2, "Double"),
        inline_cell("C1", 3, "Rot90"),
        inline_cell("D1", 4, "Vert"),
        inline_cell("A2", 5, "Dot"),
        inline_cell("B2", 0, "FrozenRow"),
        inline_cell("A3", 0, "Body"),
        inline_cell("D3", 0, "Right"),
        inline_cell("A4", 0, "R4"),
        inline_cell("A5", 0, "R5"),
    );

    let data = xlsx_workbook(&[("Sheet1", &sheet_inner)], &styles, &[]);
    let rendered = render_sheet_page(&data, 0, 0, &PreviewPolicy::default())
        .map_err(|e| format!("render_sheet_page: {e}"))?;
    let page = &rendered.page;
    check_page_sane(page)?;

    // Dashed and dotted borders emit `Prim::PathEx` with non-empty positive dash arrays.
    let has_dashed = page.prims.iter().any(|p| match p {
        Prim::PathEx { stroke, dash, .. } => {
            *stroke == 0xFF11_2233
                && !dash.is_empty()
                && dash.iter().all(|d| d.is_finite() && *d > 0.0)
        }
        _ => false,
    });
    if !has_dashed {
        return Err("expected dashed border as Prim::PathEx with non-empty dash array".to_owned());
    }
    let has_dotted = page.prims.iter().any(|p| match p {
        Prim::PathEx { stroke, dash, .. } => {
            *stroke == 0xFF22_6644
                && !dash.is_empty()
                && dash.iter().all(|d| d.is_finite() && *d > 0.0)
        }
        _ => false,
    });
    if !has_dotted {
        return Err("expected dotted border as Prim::PathEx with non-empty dash array".to_owned());
    }

    // Double border emits parallel strokes (2 lines per side -> >= 8 segments for 4-sided box).
    let segs = stroked_segments(page);
    let double_segs: Vec<_> = segs.iter().copied().filter(|s| s.4 == 0xFF44_5566).collect();
    if double_segs.len() < 8 {
        return Err(format!(
            "expected >= 8 parallel segments for 4-sided double border, got {}",
            double_segs.len()
        ));
    }

    // Frozen pane indicator lines at x = ML + col_points(14) and y = MT + 48 + 24.
    let split_x = ML + col_points(14.0);
    let split_y = MT + 48.0 + 24.0;
    let is_border_or_grid =
        |color: u32| matches!(color, GRIDLINE_COLOR | 0xFF11_2233 | 0xFF44_5566 | 0xFF22_6644);
    let has_v_split = segs.iter().any(|&(x0, y0, x1, y1, color)| {
        !is_border_or_grid(color)
            && (x0 - x1).abs() < 0.5
            && (x0 - split_x).abs() < 2.0
            && (y1 - y0).abs() > 40.0
    });
    let has_h_split = segs.iter().any(|&(x0, y0, x1, y1, color)| {
        !is_border_or_grid(color)
            && (y0 - y1).abs() < 0.5
            && (y0 - split_y).abs() < 2.0
            && (x1 - x0).abs() > 100.0
    });
    if !has_v_split || !has_h_split {
        return Err(format!(
            "missing frozen pane indicator lines (v={has_v_split} at x~{split_x}, h={has_h_split} at y~{split_y})"
        ));
    }

    // textRotation="90" renders with a non-zero rotation angle.
    let rot90_ok = page.prims.iter().any(|p| match p {
        Prim::Text { text, angle, .. } => text.contains("Rot90") && angle.abs() > 0.5,
        _ => false,
    });
    if !rot90_ok {
        return Err("expected rotated Prim::Text for Rot90 (textRotation=\"90\")".to_owned());
    }

    // textRotation="255" renders either as stacked vertical characters or as a rotated text run.
    let vert_rotated = page.prims.iter().any(|p| match p {
        Prim::Text { text, angle, .. } => text.contains("Vert") && angle.abs() > 0.5,
        _ => false,
    });
    let vert_stacked_ys: Vec<f32> = ["V", "e", "r", "t"]
        .iter()
        .filter_map(|ch| {
            page.prims.iter().find_map(|p| match p {
                Prim::Text { text, x, y, .. } if text == ch && *x > ML + col_points(14.0) * 2.5 => {
                    Some(*y)
                }
                _ => None,
            })
        })
        .collect();
    let vert_stacked = vert_stacked_ys.len() == 4
        && vert_stacked_ys
            .windows(2)
            .all(|w| matches!((w.first(), w.get(1)), (Some(&a), Some(&b)) if b > a));
    if !vert_rotated && !vert_stacked {
        return Err(format!(
            "expected vertical text layout for Vert (textRotation=\"255\"), stacked_ys={vert_stacked_ys:?}"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 5. Torture test: 3 sheets x 550 rows with formulas and styled cells
// ---------------------------------------------------------------------------

#[test]
fn xlsx_torture_500_rows_multi_sheet_bounded_and_fast() -> Result<(), String> {
    let styles = format!(
        r#"<styleSheet {SS_NS}>
          <fonts count="1"><font><sz val="10"/><name val="Calibri"/></font></fonts>
          <fills count="3">
            <fill><patternFill patternType="none"/></fill>
            <fill><patternFill patternType="gray125"/></fill>
            <fill><patternFill patternType="solid"><fgColor rgb="FFEAF4F2"/><bgColor indexed="64"/></patternFill></fill>
          </fills>
          <borders count="2">
            <border><left/><right/><top/><bottom/><diagonal/></border>
            <border><bottom style="thin"><color rgb="FFCBD5E1"/></bottom><left/><right/><top/><diagonal/></border>
          </borders>
          <cellXfs count="3">
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
            <xf numFmtId="0" fontId="0" fillId="2" borderId="0" applyFill="1"/>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="1" applyBorder="1"/>
          </cellXfs>
        </styleSheet>"#
    );

    let names = ["SheetOne", "SheetTwo", "SheetThree"];
    let mut sheet_bodies: Vec<String> = Vec::with_capacity(names.len());
    let mut expected_g1_sums: Vec<u64> = Vec::with_capacity(names.len());

    for (s_idx, _) in names.iter().enumerate() {
        let mut xml = String::with_capacity(64 * 1024);
        xml.push_str("<sheetData>");
        let _ = write!(
            xml,
            r#"<row r="1">{}{}{}{}{}</row>"#,
            inline_cell("A1", 1, "Key"),
            inline_cell("B1", 1, "Group"),
            inline_cell("C1", 1, "Value"),
            inline_cell("D1", 1, "Formula"),
            inline_cell("E1", 1, "Label"),
        );

        let mut g1_sum = 0u64;
        for r in 2u32..=550 {
            let group_id = r % 5;
            let val = u64::from((r * 3 + u32::try_from(s_idx).unwrap_or(0)) % 97);
            if r < 550 && group_id == 1 {
                g1_sum += val;
            }
            let st = if r.is_multiple_of(2) { 1 } else { 2 };
            let _ = write!(xml, r#"<row r="{r}">"#);
            let _ = write!(
                xml,
                r#"<c r="A{r}" s="{st}" t="inlineStr"><is><t>R{s_idx}_{r}</t></is></c>"#
            );
            let _ = write!(
                xml,
                r#"<c r="B{r}" s="{st}" t="inlineStr"><is><t>G{group_id}</t></is></c>"#
            );
            let _ = write!(xml, r#"<c r="C{r}" s="{st}"><v>{val}</v></c>"#);
            if r == 550 {
                let _ =
                    write!(xml, r#"<c r="D{r}" s="{st}"><f>SUMIFS(C2:C549,B2:B549,"G1")</f></c>"#);
            } else {
                let _ = write!(xml, r#"<c r="D{r}" s="{st}"><f>ROUNDUP(C{r}/7,2)</f></c>"#);
            }
            if r.is_multiple_of(10) {
                let _ = write!(xml, r#"<c r="E{r}" s="{st}"><f>CONCAT(A{r},"-",B{r})</f></c>"#);
            } else {
                let _ =
                    write!(xml, r#"<c r="E{r}" s="{st}" t="inlineStr"><is><t>L{r}</t></is></c>"#);
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData>");
        sheet_bodies.push(xml);
        expected_g1_sums.push(g1_sum);
    }

    let sheets_ref: Vec<(&str, &str)> =
        names.iter().zip(sheet_bodies.iter()).map(|(n, b)| (*n, b.as_str())).collect();
    let data = xlsx_workbook(&sheets_ref, &styles, &[]);
    let policy = PreviewPolicy::default();

    let p = preview(&data, &policy).map_err(|e| format!("torture preview: {e}"))?;
    if p.format != FileFormat::Xlsx {
        return Err(format!("expected Xlsx, got {:?}", p.format));
    }
    let sheet_sections: Vec<_> =
        p.sections.iter().filter(|s| s.kind == SectionKind::Sheet).collect();
    if sheet_sections.len() != 3 {
        return Err(format!("expected 3 sheet sections, got {}", sheet_sections.len()));
    }

    for (idx, (sec, want_name)) in sheet_sections.iter().zip(names.iter()).enumerate() {
        if sec.name != *want_name {
            return Err(format!("sheet {idx}: expected name {want_name:?}, got {:?}", sec.name));
        }
        let grid = sheet_grid(&p, idx)?;
        if grid.rows.len() != 550 {
            return Err(format!("sheet {idx}: expected 550 rows, got {}", grid.rows.len()));
        }
        let headers = ["Key", "Group", "Value", "Formula", "Label"];
        for (col, want_hdr) in headers.iter().enumerate() {
            let col_u32 = u32::try_from(col).map_err(|e| e.to_string())?;
            let (_, got_hdr) = grid_cell_at(grid, 1, col_u32)?;
            if got_hdr != *want_hdr {
                return Err(format!(
                    "sheet {idx} header col {col}: expected {want_hdr:?}, got {got_hdr:?}"
                ));
            }
        }
        let want_sum = expected_g1_sums
            .get(idx)
            .ok_or_else(|| format!("missing expected sum for sheet {idx}"))?
            .to_string();
        let (kind, got_sum) = grid_cell_at(grid, 550, 3)?;
        if kind != CellKind::Calculated || got_sum != want_sum {
            return Err(format!(
                "sheet {idx} D550 SUMIFS: expected Calculated({want_sum:?}), got {kind:?}({got_sum:?})"
            ));
        }
    }

    let list = sheet_list(&data, &policy).map_err(|e| format!("sheet_list: {e}"))?;
    if list.sheets.len() != 3 {
        return Err(format!("sheet_list expected 3 sheets, got {}", list.sheets.len()));
    }
    for idx in 0..3 {
        let sp = render_sheet_page(&data, idx, 0, &policy)
            .map_err(|e| format!("render sheet {idx} page 0: {e}"))?;
        check_page_sane(&sp.page)?;
        let has_key_header = sp.page.prims.iter().any(|prim| match prim {
            Prim::Text { text, .. } => text == "Key",
            _ => false,
        });
        if !has_key_header {
            return Err(format!("sheet {idx} page 0 missing header text \"Key\""));
        }
    }
    Ok(())
}
