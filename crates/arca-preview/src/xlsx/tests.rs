use super::sheet::parse_ref;
use crate::model::{Block, CellKind, Grid, NoticeKind, Preview, SectionKind};
use crate::testkit::{ok, opc, paragraphs, rels, section_of};

const SS_NS: &str = r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const XLSX_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";

fn workbook(sheets: &str, props: &str) -> String {
    format!(r#"<workbook {SS_NS}>{props}<sheets>{sheets}</sheets></workbook>"#)
}

fn xlsx(sheet_xml: &[&str], sst: &str, styles: &str, wb_props: &str) -> Vec<u8> {
    let sheets: String = (1..=sheet_xml.len())
        .map(|i| format!(r#"<sheet name="Sheet{i}" sheetId="{i}" r:id="rId{}"/>"#, i + 10))
        .collect();
    let wb = workbook(&sheets, wb_props);
    let mut rel_list: Vec<(String, &str, String)> = (1..=sheet_xml.len())
        .map(|i| (format!("rId{}", i + 10), "worksheet", format!("worksheets/sheet{i}.xml")))
        .collect();
    rel_list.push(("rId1".into(), "sharedStrings", "sharedStrings.xml".into()));
    rel_list.push(("rId2".into(), "styles", "styles.xml".into()));
    let rl: Vec<(&str, &str, &str)> =
        rel_list.iter().map(|(a, b, c)| (a.as_str(), *b, c.as_str())).collect();
    let wb_rels = rels(&rl);
    let sheets_full: Vec<String> = sheet_xml
        .iter()
        .map(|s| format!(r#"<worksheet {SS_NS}><sheetData>{s}</sheetData></worksheet>"#))
        .collect();
    let names: Vec<String> =
        (1..=sheet_xml.len()).map(|i| format!("xl/worksheets/sheet{i}.xml")).collect();
    let mut parts: Vec<(&str, &str)> = vec![
        ("xl/workbook.xml", wb.as_str()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
        ("xl/sharedStrings.xml", sst),
        ("xl/styles.xml", styles),
    ];
    for (n, s) in names.iter().zip(&sheets_full) {
        parts.push((n.as_str(), s.as_str()));
    }
    opc(("xl/workbook.xml", XLSX_CT), &parts)
}

fn grid(p: &Preview, sheet: usize) -> &Grid {
    let sec = p.sections.get(sheet).expect("section");
    match sec.blocks.first() {
        Some(Block::Grid(g)) => g,
        other => panic!("not a grid: {other:?}"),
    }
}

fn cell(g: &Grid, row: u32, col: u32) -> Option<(&str, CellKind)> {
    g.rows
        .iter()
        .find(|r| r.index == row)?
        .cells
        .iter()
        .find(|c| c.col == col)
        .map(|c| (c.text.as_str(), c.kind))
}

fn sst_xml(items: &[&str]) -> String {
    let si: String = items.iter().map(|s| format!("<si><t>{s}</t></si>")).collect();
    format!(r#"<sst {SS_NS} count="1">{si}</sst>"#)
}

fn styles_xml(custom: &str, xfs: &[u32]) -> String {
    let xf: String = xfs.iter().map(|id| format!(r#"<xf numFmtId="{id}"/>"#)).collect();
    format!(
        r#"<styleSheet {SS_NS}><numFmts>{custom}</numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs>{xf}</cellXfs></styleSheet>"#
    )
}

/// A preview may legitimately have no sections at all: every sheet hidden and hidden
/// content not asked for. Clients must cope (the Android screen shows "nothing to show"
/// together with the notice); this pins the shape they are written against.
#[test]
fn a_workbook_of_hidden_sheets_gives_a_preview_without_sections_and_says_why() {
    let sheets = r#"<sheet name="Only" sheetId="1" state="hidden" r:id="rId11"/>"#;
    let wb = workbook(sheets, "");
    let wb_rels = rels(&[("rId11", "worksheet", "worksheets/sheet1.xml")]);
    let s1 = format!(
        r#"<worksheet {SS_NS}><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>x</t></is></c></row></sheetData></worksheet>"#
    );
    let data = opc(
        ("xl/workbook.xml", XLSX_CT),
        &[
            ("xl/workbook.xml", wb.as_str()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
            ("xl/worksheets/sheet1.xml", s1.as_str()),
        ],
    );
    let policy = crate::PreviewPolicy { reveal_hidden: false, ..crate::PreviewPolicy::default() };
    let p = crate::preview(&data, &policy).expect("preview");
    assert!(p.sections.is_empty(), "the only sheet is hidden and was not asked for");
    assert!(
        p.notices.iter().any(|n| n.kind == NoticeKind::HiddenOmitted && n.detail == "sheets"),
        "the person is told something was left out"
    );
    // The same file with hidden content asked for shows the sheet.
    let shown = ok(&data);
    assert_eq!(shown.sections.len(), 1);
}

#[test]
fn cell_references() {
    assert_eq!(parse_ref("A1"), Some((0, 1)));
    assert_eq!(parse_ref("Z9"), Some((25, 9)));
    assert_eq!(parse_ref("AA10"), Some((26, 10)));
    assert_eq!(parse_ref("XFD1048576"), Some((16_383, 1_048_576)));
    assert_eq!(parse_ref("1A"), None);
    assert_eq!(parse_ref("ABCD1"), None);
    assert_eq!(parse_ref("A"), None);
    assert_eq!(parse_ref(""), None);
}

#[test]
fn strings_numbers_booleans_errors_and_inline() {
    let data = xlsx(
        &[
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1"><v>3.5</v></c></row>
             <row r="3"><c r="A3" t="b"><v>1</v></c><c r="B3" t="e"><v>#DIV/0!</v></c>
             <c r="D3" t="inlineStr"><is><t>inline</t></is></c><c r="E3" t="str"><v>fstr</v></c></row>"#,
        ],
        &sst_xml(&["Имя", "A &amp; B"]),
        &styles_xml("", &[0]),
        "",
    );
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(g.cols, 5);
    assert_eq!(cell(g, 1, 0), Some(("Имя", CellKind::Text)));
    assert_eq!(cell(g, 1, 1), Some(("A & B", CellKind::Text)));
    assert_eq!(cell(g, 1, 2), Some(("3.5", CellKind::Number)));
    assert_eq!(cell(g, 3, 0), Some(("TRUE", CellKind::Bool)));
    assert_eq!(cell(g, 3, 1), Some(("#DIV/0!", CellKind::Error)));
    assert_eq!(cell(g, 3, 3), Some(("inline", CellKind::Text)));
    assert_eq!(cell(g, 3, 4), Some(("fstr", CellKind::Text)));
    assert_eq!(g.rows.len(), 2, "empty row 2 is not stored");
}

#[test]
fn number_formats_dates_and_1904() {
    let custom = r##"<numFmt numFmtId="164" formatCode="#,##0.00&quot; руб.&quot;"/><numFmt numFmtId="165" formatCode="dd/mm/yyyy"/>"##;
    let rows = r#"<row r="1"><c r="A1" s="1"><v>1234.5</v></c><c r="B1" s="2"><v>0.256</v></c><c r="C1" s="3"><v>45356</v></c>
        <c r="D1" s="4"><v>45356.75</v></c><c r="E1" s="5"><v>45356</v></c></row>"#;
    let data = xlsx(&[rows], &sst_xml(&[]), &styles_xml(custom, &[0, 164, 9, 14, 22, 165]), "");
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(cell(g, 1, 0), Some(("1,234.50 руб.", CellKind::Number)));
    assert_eq!(cell(g, 1, 1), Some(("26%", CellKind::Number)));
    assert_eq!(cell(g, 1, 2), Some(("2024-03-05", CellKind::Date)));
    assert_eq!(cell(g, 1, 3), Some(("2024-03-05 18:00", CellKind::Date)));
    assert_eq!(cell(g, 1, 4), Some(("05/03/2024", CellKind::Date)));

    let data = xlsx(
        &[r#"<row r="1"><c r="A1" s="1"><v>0</v></c></row>"#],
        &sst_xml(&[]),
        &styles_xml("", &[0, 14]),
        r#"<workbookPr date1904="1"/>"#,
    );
    assert_eq!(cell(grid(&ok(&data), 0), 1, 0), Some(("1904-01-01", CellKind::Date)));
}

#[test]
fn formulas_without_a_stored_result_are_calculated_and_marked() {
    // What a library writes: formulas and no results. Sheet2 reads Sheet1.
    let s1 = r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c><c r="C1"><f>A1*B1</f></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>x</t></is></c><c r="C2" s="1"><f>C1/4</f></c><c r="D2"><f>A2&amp;"!"</f></c></row>
        <row r="3"><c r="A3"><f>SUM(A1:B1)</f><v>99</v></c><c r="B3"><f>1/0</f></c><c r="C3"><f>TODAY()</f></c></row>"#;
    let s2 = r#"<row r="1"><c r="A1"><f>Sheet1!C1+1</f></c><c r="B1"><f>IF(A1&gt;6,"big","small")</f></c></row>"#;
    let data = xlsx(&[s1, s2], &sst_xml(&[]), &styles_xml("", &[0, 9]), "");
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(cell(g, 1, 2), Some(("6", CellKind::Calculated)));
    assert_eq!(cell(g, 2, 2), Some(("150%", CellKind::Calculated)), "the cell's own number format");
    assert_eq!(cell(g, 2, 3), Some(("x!", CellKind::Calculated)));
    assert_eq!(
        cell(g, 3, 0),
        Some(("99", CellKind::Number)),
        "a stored result is never recalculated"
    );
    assert_eq!(cell(g, 3, 1), Some(("#DIV/0!", CellKind::Error)));
    assert_eq!(cell(g, 3, 2), Some(("=TODAY()", CellKind::Formula)), "not calculable: the formula");
    let g = grid(&p, 1);
    assert_eq!(cell(g, 1, 0), Some(("7", CellKind::Calculated)));
    assert_eq!(cell(g, 1, 1), Some(("big", CellKind::Calculated)));
    let n = |k| p.notices.iter().find(|n| n.kind == k).map(|n| n.count);
    assert_eq!(n(NoticeKind::FormulasCalculated), Some(6));
    assert_eq!(n(NoticeKind::FormulasNotEvaluated), Some(2), "A3 (stored) and C3 (unknown)");
}

#[test]
fn a_file_that_asks_for_recalculation_gets_it_where_possible() {
    // xlsxwriter and openpyxl store 0 or nothing and set fullCalcOnLoad.
    let s1 = r#"<row r="1"><c r="A1"><v>4</v></c><c r="B1"><f>A1*5</f><v>0</v></c><c r="C1"><f>TODAY()</f><v>45000</v></c></row>"#;
    let data = xlsx(&[s1], &sst_xml(&[]), &styles_xml("", &[0]), r#"<calcPr fullCalcOnLoad="1"/>"#);
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(cell(g, 1, 1), Some(("20", CellKind::Calculated)), "not the stored 0");
    assert_eq!(
        cell(g, 1, 2),
        Some(("45000", CellKind::Number)),
        "what cannot be calculated keeps its stored result"
    );
    // Without the flag the stored result stands.
    let data = xlsx(&[s1], &sst_xml(&[]), &styles_xml("", &[0]), "");
    let p = ok(&data);
    assert_eq!(cell(grid(&p, 0), 1, 1), Some(("0", CellKind::Number)));
}

#[test]
fn a_workbook_written_by_a_library_is_calculated() {
    // tools/fixtures/make_formulas.py: formulas, no stored results, fullCalcOnLoad.
    let data =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/formulas.xlsx"))
            .expect("the fixture");
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(cell(g, 5, 1), Some(("100", CellKind::Calculated)));
    assert_eq!(cell(g, 6, 1), Some(("Всего: 100.00 руб.", CellKind::Calculated)));
    assert_eq!(cell(g, 7, 1), Some(("Яблоки", CellKind::Calculated)));
    assert_eq!(cell(g, 8, 1), Some(("40%", CellKind::Calculated)));
    assert_eq!(cell(g, 9, 1), Some(("=TODAY()", CellKind::Formula)));
    assert_eq!(cell(grid(&p, 1), 1, 1), Some(("200", CellKind::Calculated)));
    let n = |k| p.notices.iter().find(|n| n.kind == k).map(|n| n.count);
    assert_eq!(n(NoticeKind::FormulasCalculated), Some(5));
    assert_eq!(n(NoticeKind::FormulasNotEvaluated), Some(1));
}

#[test]
fn shared_formulas_are_moved_to_each_cell() {
    let s1 = r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B4" si="0">A1*10</f></c></row>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/></c></row>
        <row r="3"><c r="A3"><v>3</v></c><c r="B3"><f t="shared" si="0"/><v>777</v></c></row>
        <row r="4"><c r="A4"><v>4</v></c><c r="B4"><f t="shared" si="0"/></c></row>
        <row r="5"><c r="A5"><f t="array" ref="A5">SUM(A1:A4*2)</f></c></row>"#;
    let data = xlsx(&[s1], &sst_xml(&[]), &styles_xml("", &[0]), "");
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(cell(g, 1, 1), Some(("10", CellKind::Calculated)));
    assert_eq!(cell(g, 2, 1), Some(("20", CellKind::Calculated)));
    assert_eq!(cell(g, 3, 1), Some(("777", CellKind::Number)), "a stored result wins");
    assert_eq!(cell(g, 4, 1), Some(("40", CellKind::Calculated)));
    assert_eq!(
        cell(g, 5, 0),
        Some(("=SUM(A1:A4*2)", CellKind::Formula)),
        "array formulas are not guessed at"
    );
}

#[test]
fn calculated_cells_use_stored_values_and_shared_strings() {
    let s1 = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1"><f>COUNTIF(A1:A3,"a*")</f></c></row>
        <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2" t="b"><v>1</v></c><c r="C2"><f>IF(B2,"yes","no")</f></c></row>
        <row r="3"><c r="A3" t="e"><v>#N/A</v></c><c r="C3"><f>IFERROR(A3,"gone")</f></c></row>"#;
    let data = xlsx(&[s1], &sst_xml(&["apple", "banana"]), &styles_xml("", &[0]), "");
    let g_p = ok(&data);
    let g = grid(&g_p, 0);
    assert_eq!(cell(g, 1, 2), Some(("1", CellKind::Calculated)));
    assert_eq!(cell(g, 2, 2), Some(("yes", CellKind::Calculated)));
    assert_eq!(cell(g, 3, 2), Some(("gone", CellKind::Calculated)));
}

#[test]
fn formulas_show_cached_values_or_their_text() {
    let data = xlsx(
        &[r#"<row r="1"><c r="A1"><f>SUM(B1:B3)</f><v>6</v></c></row>
             <row r="2"><c r="A2"><f>cmd|' /C calc'!A0</f></c></row>
             <row r="3"><c r="A3" t="str"><f>A1&amp;A2</f><v>joined</v></c></row>"#],
        &sst_xml(&[]),
        &styles_xml("", &[0]),
        "",
    );
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(cell(g, 1, 0), Some(("6", CellKind::Number)));
    assert_eq!(cell(g, 2, 0), Some(("=cmd|' /C calc'!A0", CellKind::Formula)));
    assert_eq!(cell(g, 3, 0), Some(("joined", CellKind::Text)));
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::FormulasNotEvaluated));
}

#[test]
fn hidden_sheets_and_rows_are_shown_and_labelled() {
    let sheets = r#"<sheet name="Visible" sheetId="1" r:id="rId11"/><sheet name="Секрет" sheetId="2" state="veryHidden" r:id="rId12"/>"#;
    let wb = workbook(sheets, "");
    let wb_rels = rels(&[
        ("rId11", "worksheet", "worksheets/sheet1.xml"),
        ("rId12", "worksheet", "worksheets/sheet2.xml"),
    ]);
    let s1 = format!(
        r#"<worksheet {SS_NS}><sheetData><row r="1" hidden="1"><c r="A1" t="inlineStr"><is><t>hidden row</t></is></c></row></sheetData></worksheet>"#
    );
    let s2 = format!(
        r#"<worksheet {SS_NS}><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>password</t></is></c></row></sheetData></worksheet>"#
    );
    let data = opc(
        ("xl/workbook.xml", XLSX_CT),
        &[
            ("xl/workbook.xml", wb.as_str()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
            ("xl/worksheets/sheet1.xml", s1.as_str()),
            ("xl/worksheets/sheet2.xml", s2.as_str()),
        ],
    );
    let p = ok(&data);
    assert_eq!(p.sections.len(), 2);
    assert_eq!(p.sections.get(1).map(|s| (s.name.as_str(), s.hidden)), Some(("Секрет", true)));
    assert!(grid(&p, 0).rows.first().is_some_and(|r| r.hidden));
    assert_eq!(cell(grid(&p, 1), 1, 0), Some(("password", CellKind::Text)));
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::HiddenShown && n.detail == "sheets"));
}

#[test]
fn hyperlinks_of_cells_are_attached_and_never_followed() {
    let sheets = r#"<sheet name="S" sheetId="1" r:id="rId11"/>"#;
    let wb = workbook(sheets, "");
    let wb_rels = rels(&[("rId11", "worksheet", "worksheets/sheet1.xml")]);
    let s1 = format!(
        r#"<worksheet {SS_NS}><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>site</t></is></c><c r="B1"><v>2</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>jump</t></is></c><c r="C2" t="inlineStr"><is><t>bound</t></is></c><c r="D2" t="inlineStr"><is><t>same</t></is></c></row></sheetData><hyperlinks><hyperlink ref="A1" r:id="rId1"/><hyperlink ref="A2" location="Sheet2!A1" display="inside"/><hyperlink ref="C2:D2" r:id="rId2" location="top"/><hyperlink ref="Z9" r:id="rId1"/><hyperlink ref="bad ref" r:id="rId1"/><hyperlink ref="B1" r:id="rId404"/></hyperlinks></worksheet>"#
    );
    let s1_rels = rels(&[
        ("rId1", "hyperlink", "https://example.org/a?x=1&y=2"),
        ("rId2", "hyperlink", "https://example.org/b"),
    ]);
    let data = opc(
        ("xl/workbook.xml", XLSX_CT),
        &[
            ("xl/workbook.xml", wb.as_str()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
            ("xl/worksheets/sheet1.xml", s1.as_str()),
            ("xl/worksheets/_rels/sheet1.xml.rels", s1_rels.as_str()),
        ],
    );
    let p = ok(&data);
    let g = grid(&p, 0);
    let href = |row: u32, col: u32| {
        g.rows
            .iter()
            .find(|r| r.index == row)
            .and_then(|r| r.cells.iter().find(|c| c.col == col))
            .map(|c| c.href.as_str())
    };
    assert_eq!(href(1, 0), Some("https://example.org/a?x=1&y=2"));
    assert_eq!(href(1, 1), Some(""), "an unknown relationship is no link");
    assert_eq!(href(2, 0), Some(""), "a jump inside the workbook is no link out");
    assert_eq!(href(2, 2), Some("https://example.org/b#top"), "a range, with its location");
    assert_eq!(href(2, 3), Some("https://example.org/b#top"));
}

#[test]
fn comments_and_drawings() {
    let sheets = r#"<sheet name="S" sheetId="1" r:id="rId11"/>"#;
    let wb = workbook(sheets, "");
    let wb_rels = rels(&[("rId11", "worksheet", "worksheets/sheet1.xml")]);
    let s1 = format!(
        r#"<worksheet {SS_NS}><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#
    );
    let s1_rels = rels(&[
        ("r1", "comments", "../comments1.xml"),
        ("r2", "drawing", "../drawings/drawing1.xml"),
    ]);
    let comments = format!(
        r#"<comments {SS_NS}><authors><author>Eve</author></authors><commentList><comment ref="A1" authorId="0"><text><r><t>look </t></r><r><t>here</t></r></text></comment></commentList></comments>"#
    );
    let data = opc(
        ("xl/workbook.xml", XLSX_CT),
        &[
            ("xl/workbook.xml", wb.as_str()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_str()),
            ("xl/worksheets/sheet1.xml", s1.as_str()),
            ("xl/worksheets/_rels/sheet1.xml.rels", s1_rels.as_str()),
            ("xl/comments1.xml", comments.as_str()),
        ],
    );
    let p = ok(&data);
    let c = section_of(&p, SectionKind::Comments).expect("comments section");
    let para = paragraphs(c).into_iter().next().expect("comment").clone();
    assert_eq!(para.marker, "S!A1");
    assert_eq!(para.text(), "Eve: look here");
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::Unsupported));
}

#[test]
fn huge_sparse_sheets_are_cut_not_expanded() {
    // 3 cells in rows near the limit of a tiny budget.
    let mut rows = String::new();
    for r in 1..=200 {
        rows.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}"><v>1</v></c></row>"#
        ));
    }
    let data = xlsx(&[&rows], &sst_xml(&[]), &styles_xml("", &[0]), "");
    let policy = crate::PreviewPolicy { max_grid_cells: 50, ..crate::PreviewPolicy::default() };
    let p = crate::preview(&data, &policy).expect("preview");
    let g = grid(&p, 0);
    assert!(g.truncated);
    assert_eq!(g.rows.iter().map(|r| r.cells.len()).sum::<usize>(), 50);
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::Truncated));
}

#[test]
fn rows_far_out_and_columns_beyond_limits() {
    let data = xlsx(
        &[
            r#"<row r="1048576"><c r="XFD1048576"><v>1</v></c></row><row r="2000000"><c r="A1"><v>2</v></c></row>"#,
        ],
        &sst_xml(&[]),
        &styles_xml("", &[0]),
        "",
    );
    let p = ok(&data);
    let g = grid(&p, 0);
    assert_eq!(g.rows.len(), 1);
    assert_eq!(g.cols, 16_384);
    assert!(g.truncated, "row beyond the grid limit");
}

#[test]
fn phonetic_runs_and_rich_text_in_shared_strings() {
    let sst = format!(
        r#"<sst {SS_NS}><si><r><t>Rich </t></r><r><t>text</t></r><rPh sb="0" eb="1"><t>ふりがな</t></rPh></si></sst>"#
    );
    let data = xlsx(
        &[r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>99</v></c></row>"#],
        &sst,
        &styles_xml("", &[0]),
        "",
    );
    let p = ok(&data);
    assert_eq!(cell(grid(&p, 0), 1, 0), Some(("Rich text", CellKind::Text)));
    assert_eq!(cell(grid(&p, 0), 1, 1), None, "out-of-range string index shows nothing");
}

#[test]
fn hostile_sheet_xml_never_panics() {
    let base = r#"<row r="1"><c r="A1" t="s" s="9"><v>0</v></c><c t="b"><v>x</v></c><c r="ZZZ9"><f>1+1</f></c><c r="B1" s="1"><v>1e400</v></c></row><row><c><v>-0</v></c></row>"#;
    let bytes = base.as_bytes();
    for i in 0..bytes.len() {
        for mask in [0x01u8, 0x20, 0xFF] {
            let mut m = bytes.to_vec();
            if let Some(b) = m.get_mut(i) {
                *b ^= mask;
            }
            if let Ok(s) = std::str::from_utf8(&m) {
                let data = xlsx(&[s], &sst_xml(&["a"]), &styles_xml("", &[0, 14]), "");
                let _ = crate::preview(&data, &crate::PreviewPolicy::default());
            }
        }
    }
}
