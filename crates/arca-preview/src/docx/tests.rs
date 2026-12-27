//! Tests for the WordprocessingML extractor.

use crate::PreviewError;
use crate::model::{
    Align, Block, IMAGE_NONE, ImageInfo, NoticeKind, ParaStyle, Paragraph, RunFmt, SectionKind,
    TabStop, style,
};
use crate::testkit::{docx, docx_with, ok, paragraphs, rels, run, section_of, text_of};

use super::body::hyperlink_of;
use super::read_section_pages;
use super::styles::{format_number, letters, para_style_by_name, roman, split_digits};
use super::table::{BORDER_NONE, MAX_TABLE_COLS};

#[test]
fn style_names() {
    assert_eq!(para_style_by_name("heading 2"), Some(ParaStyle::Heading2));
    assert_eq!(para_style_by_name("Heading 1"), Some(ParaStyle::Heading1));
    assert_eq!(para_style_by_name("Title"), Some(ParaStyle::Title));
    assert_eq!(para_style_by_name("Source Code"), Some(ParaStyle::Code));
    assert_eq!(para_style_by_name("Normal"), None);
    assert_eq!(split_digits("Heading1"), "Heading 1");
    assert_eq!(split_digits("Title"), "Title");
}

#[test]
fn numbering_formats() {
    assert_eq!(letters(1, false), "a");
    assert_eq!(letters(27, false), "aa");
    assert_eq!(letters(26, true), "Z");
    assert_eq!(roman(1994, true), "MCMXCIV");
    assert_eq!(roman(4, false), "iv");
    assert_eq!(roman(0, true), "0");
    assert_eq!(format_number(7, "decimalZero"), "07");
}

#[test]
fn hyperlink_fields() {
    assert_eq!(
        hyperlink_of(" HYPERLINK \"http://a.example/x\" \\o tip").as_deref(),
        Some("http://a.example/x")
    );
    assert_eq!(hyperlink_of("HYPERLINK http://b.example").as_deref(), Some("http://b.example"));
    assert_eq!(hyperlink_of("PAGE"), None);
    assert_eq!(hyperlink_of("HYPERLINK \\l bookmark"), None);
}

fn body(p: &crate::model::Preview) -> &crate::model::Section {
    section_of(p, SectionKind::Body).expect("body section")
}

#[test]
fn runs_and_formatting() {
    let p = ok(&docx(
        r#"<w:p><w:r><w:t>plain </w:t></w:r><w:r><w:rPr><w:b/><w:i w:val="1"/></w:rPr><w:t>bold-italic</w:t></w:r>
        <w:r><w:rPr><w:u w:val="single"/><w:strike/></w:rPr><w:t xml:space="preserve"> under</w:t></w:r>
        <w:r><w:rPr><w:rFonts w:ascii="Consolas"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>m</w:t></w:r>
        <w:r><w:rPr><w:b w:val="0"/></w:rPr><w:t>not bold</w:t></w:r>
        <w:r><w:tab/><w:t>a</w:t><w:br/><w:t>b</w:t></w:r></w:p>"#,
    ));
    let paras = paragraphs(body(&p));
    assert_eq!(paras.len(), 1);
    let para = paras.first().expect("paragraph");
    assert_eq!(para.text(), "plain bold-italic undermnot bold\ta\nb");
    let by = |t: &str| para.runs.iter().find(|r| r.text == t).map(|r| r.style);
    assert_eq!(by("bold-italic"), Some(style::BOLD | style::ITALIC));
    assert_eq!(by(" under"), Some(style::UNDERLINE | style::STRIKE));
    assert_eq!(by("m"), Some(style::MONO | style::SUPER));
    let tail = para.runs.iter().find(|r| r.text.starts_with("not bold")).map(|r| r.style);
    assert_eq!(tail, Some(0), "w:val=0 switches a toggle off; equal neighbours merge");
    let _ = by;
}

#[test]
fn headings_titles_alignment_and_code() {
    let styles = format!(
        r#"<w:styles {}><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>
        <w:style w:type="paragraph" w:styleId="Kapitel"><w:name w:val="Kapitel"/><w:basedOn w:val="Heading1"/></w:style>
        <w:style w:type="paragraph" w:styleId="Tit"><w:name w:val="Title"/><w:rPr><w:b/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Source Code"/></w:style></w:styles>"#,
        crate::testkit::W_NS
    );
    let r = rels(&[("rId1", "styles", "styles.xml")]);
    let p = ok(&docx_with(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Kapitel"/><w:jc w:val="center"/></w:pPr><w:r><w:t>Derived</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Tit"/></w:pPr><w:r><w:t>Big</w:t></w:r></w:p>
           <w:p><w:pPr><w:outlineLvl w:val="2"/></w:pPr><w:r><w:t>Outline</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Code"/></w:pPr><w:r><w:t>x = 1</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Missing"/></w:pPr><w:r><w:t>Normal</w:t></w:r></w:p>"#,
        &[("word/styles.xml", styles.as_str()), ("word/_rels/document.xml.rels", r.as_str())],
    ));
    let paras = paragraphs(body(&p));
    let got: Vec<(ParaStyle, Align, String)> =
        paras.iter().map(|p| (p.style, p.align, p.text())).collect();
    assert_eq!(
        got,
        [
            (ParaStyle::Heading1, Align::Start, "One".to_owned()),
            (ParaStyle::Heading1, Align::Center, "Derived".to_owned()),
            (ParaStyle::Title, Align::Start, "Big".to_owned()),
            (ParaStyle::Heading3, Align::Start, "Outline".to_owned()),
            (ParaStyle::Code, Align::Start, "x = 1".to_owned()),
            (ParaStyle::Body, Align::Start, "Normal".to_owned()),
        ]
    );
    // The style's own bold applies to its runs.
    assert_eq!(paras.get(2).and_then(|p| p.runs.first()).map(|r| r.style), Some(style::BOLD));
}

#[test]
fn colours_sizes_indents_spacing_and_borders_follow_the_style_chain() {
    let styles = format!(
        r#"<w:styles {}>
        <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
        <w:style w:type="paragraph" w:styleId="Note"><w:name w:val="Note"/><w:basedOn w:val="Normal"/>
          <w:pPr><w:pBdr><w:left w:val="single" w:sz="12" w:color="3366CC"/></w:pBdr>
          <w:spacing w:line="360" w:lineRule="auto"/><w:ind w:left="720" w:hanging="360"/></w:pPr>
          <w:rPr><w:color w:val="CC0000"/><w:sz w:val="28"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Warn"><w:name w:val="Warn"/><w:basedOn w:val="Note"/>
          <w:rPr><w:color w:val="00AA00"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/>
          <w:rPr><w:color w:val="1F3864"/><w:sz w:val="40"/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="Loud"><w:name w:val="Loud"/><w:rPr><w:highlight w:val="yellow"/></w:rPr></w:style>
        </w:styles>"#,
        crate::testkit::W_NS
    );
    let r = rels(&[("rId1", "styles", "styles.xml")]);
    let p = ok(&docx_with(
        r#"<w:p><w:pPr><w:pStyle w:val="Warn"/></w:pPr><w:r><w:t>derived</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Note"/><w:pBdr><w:top w:val="single" w:color="auto"/><w:left w:val="single" w:color="auto"/><w:bottom w:val="single" w:color="auto"/><w:right w:val="single" w:color="auto"/></w:pBdr><w:ind w:left="1440" w:firstLine="360"/></w:pPr>
             <w:r><w:rPr><w:color w:val="auto"/></w:rPr><w:t>boxed</w:t></w:r>
             <w:r><w:rPr><w:rStyle w:val="Loud"/><w:color w:val="0000FF"/><w:sz w:val="11"/></w:rPr><w:t>small blue on yellow</w:t></w:r>
             <w:r><w:rPr><w:shd w:val="clear" w:fill="DDEEFF"/></w:rPr><w:t>shaded</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Head</w:t></w:r></w:p>
           <w:p><w:r><w:t>plain</w:t></w:r></w:p>"#,
        &[("word/styles.xml", styles.as_str()), ("word/_rels/document.xml.rels", r.as_str())],
    ));
    let paras = paragraphs(body(&p));
    let derived = paras[0];
    // From "Warn": its own colour, the size and the paragraph settings from "Note".
    assert_eq!(derived.runs[0].fg, 0xFF00_AA00);
    assert_eq!(derived.runs[0].scale, 127, "28 half-points against a body of 22");
    assert_eq!((derived.indent_left, derived.indent_first), (36, -18));
    assert_eq!(derived.line_spacing, 150);
    assert_eq!((derived.border, derived.boxed), (0xFF33_66CC, false), "a bar down the left edge");

    let boxed = paras[1];
    assert_eq!((boxed.indent_left, boxed.indent_first), (72, 18), "direct formatting wins");
    assert!(boxed.boxed && boxed.border != 0, "four sides make a frame");
    let by = |t: &str| boxed.runs.iter().find(|r| r.text == t).expect("run");
    assert_eq!(by("boxed").fg, 0xFFCC_0000, "w:color auto keeps the style's colour");
    let blue = by("small blue on yellow");
    assert_eq!((blue.fg, blue.bg), (0xFF00_00FF, 0xFFFF_FF00));
    assert_eq!(blue.scale, 50, "11 half-points against 22");
    assert_eq!(by("shaded").bg, 0xFFDD_EEFF);

    // Headings keep the viewer's sizes; their colour is kept.
    let head = paras[2];
    assert_eq!(head.style, ParaStyle::Heading1);
    assert_eq!((head.runs[0].fg, head.runs[0].scale), (0xFF1F_3864, 0));

    let plain = paras[3];
    assert_eq!(plain.runs[0].fmt(), RunFmt::default());
    assert_eq!((plain.indent_left, plain.line_spacing, plain.border), (0, 0, 0));
}

#[test]
fn a_colour_that_is_not_six_hex_digits_is_ignored() {
    let p = ok(&docx(
        r#"<w:p><w:r><w:rPr><w:color w:val="zzzzzz"/></w:rPr><w:t>a</w:t></w:r><w:r><w:rPr><w:color w:val="FF00FF00"/></w:rPr><w:t>b</w:t></w:r><w:r><w:rPr><w:sz w:val="0"/></w:rPr><w:t>c</w:t></w:r></w:p>"#,
    ));
    let paras = paragraphs(body(&p));
    assert!(paras[0].runs.iter().all(|r| r.fmt() == RunFmt::default()));
}

#[test]
fn lists_are_numbered_per_level() {
    let numbering = format!(
        r#"<w:numbering {}>
        <w:abstractNum w:abstractNumId="0">
          <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
          <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/></w:lvl>
        </w:abstractNum>
        <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#xF0B7;"/></w:lvl></w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
        <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#,
        crate::testkit::W_NS
    );
    let r = rels(&[("rId1", "numbering", "numbering.xml")]);
    let item = |num: u32, lvl: u32, t: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{lvl}"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#
        )
    };
    let b = [
        item(1, 0, "a"),
        item(1, 1, "b"),
        item(1, 1, "c"),
        item(1, 0, "d"),
        item(1, 1, "e"),
        item(2, 0, "f"),
    ]
    .concat();
    let p = ok(&docx_with(
        &b,
        &[("word/numbering.xml", numbering.as_str()), ("word/_rels/document.xml.rels", r.as_str())],
    ));
    let got: Vec<(String, u8, String)> =
        paragraphs(body(&p)).iter().map(|p| (p.marker.clone(), p.level, p.text())).collect();
    assert_eq!(
        got,
        [
            ("1.".to_owned(), 1, "a".to_owned()),
            ("1.a)".to_owned(), 2, "b".to_owned()),
            ("1.b)".to_owned(), 2, "c".to_owned()),
            ("2.".to_owned(), 1, "d".to_owned()),
            ("2.a)".to_owned(), 2, "e".to_owned()),
            ("•".to_owned(), 1, "f".to_owned()),
        ]
    );
}

#[test]
fn cells_carry_their_fill_and_vertical_merge() {
    let p = ok(&docx(
        r#"<w:tbl><w:tblGrid><w:gridCol/></w:tblGrid>
        <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/><w:shd w:val="clear" w:fill="DDEEFF"/></w:tcPr><w:p><w:r><w:t>top</w:t></w:r></w:p></w:tc>
              <w:tc><w:p><w:r><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr><w:t>run</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
              <w:tc><w:p><w:r><w:t>plain</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    ));
    let Some(Block::Table(t)) = body(&p).blocks.first() else { panic!("no table") };
    let cells: Vec<(u32, u8)> =
        t.rows.iter().flat_map(|r| r.cells.iter().map(|c| (c.fill, c.vmerge))).collect();
    // The run's own shading does not colour its cell.
    assert_eq!(cells, [(0xFFDD_EEFF, 1), (0, 0), (0, 2), (0, 0)]);
    assert!(t.col_widths.is_empty());
    assert_eq!(t.border, 0);
}

#[test]
fn tables_with_spans_headers_and_nesting() {
    let p = ok(&docx(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0"/></w:tblPr><w:tblGrid><w:gridCol/></w:tblGrid>
        <w:tr><w:trPr><w:tblHeader/></w:trPr>
          <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Head</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>
          <w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>n1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>n2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
          </w:tc></w:tr></w:tbl>
        <w:p><w:r><w:t>after</w:t></w:r></w:p>"#,
    ));
    let sec = body(&p);
    let Some(Block::Table(t)) = sec.blocks.first() else { panic!("no table: {:?}", sec.blocks) };
    assert_eq!(t.rows.len(), 2);
    let head = t.rows.first().and_then(|r| r.cells.first()).expect("head cell");
    assert_eq!((head.span, head.header), (2, true));
    let second = t.rows.get(1).expect("row 2");
    assert!(second.cells.iter().all(|c| !c.header));
    let texts: Vec<String> =
        second.cells.get(1).map(|c| c.paras.iter().map(|p| p.text()).collect()).unwrap_or_default();
    assert_eq!(texts, ["b", "n1 │ n2"]);
    assert!(matches!(sec.blocks.get(1), Some(Block::Para(p)) if p.text() == "after"));
}

#[test]
fn table_col_widths_borders_and_tbl_pr_isolation() {
    let cols_over: String =
        (0..300).map(|i| format!(r#"<w:gridCol w:w="{}"/>"#, (i + 1) * 2)).collect();
    let xml = format!(
        r#"<w:tbl>
          <w:tblPr>
            <w:jc w:val="center"/>
            <w:shd w:val="clear" w:fill="112233"/>
            <w:tblBorders>
              <w:top w:val="single" w:color="336699"/>
              <w:left w:val="none"/>
              <w:bottom w:val="single" w:color="AA0000"/>
              <w:right w:val="none"/>
            </w:tblBorders>
          </w:tblPr>
          <w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="2880"/><w:gridCol w:w="200000"/></w:tblGrid>
          <w:tr><w:tc><w:tcPr><w:shd w:val="clear" w:fill="auto"/></w:tcPr><w:p><w:r><w:t>c1</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
          <w:tblPr>
            <w:tblBorders>
              <w:top w:val="none"/><w:left w:val="nil"/><w:bottom w:val="none"/><w:right w:val="nil"/>
            </w:tblBorders>
          </w:tblPr>
          <w:tblGrid>{cols_over}</w:tblGrid>
          <w:tr><w:tc><w:p><w:r><w:t>borderless</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
          <w:tblPr>
            <w:tblBorders>
              <w:top w:val="single" w:color="auto"/>
            </w:tblBorders>
          </w:tblPr>
          <w:tr><w:tc><w:p><w:r><w:t>auto</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>"#
    );
    let p = ok(&docx(&xml));
    let sec = body(&p);
    let Some(Block::Table(t1)) = sec.blocks.first() else { panic!("no table 1") };
    assert_eq!(t1.col_widths, vec![720, 1440, u16::MAX]);
    assert_eq!(t1.border, 0xFF33_6699);
    let cell = t1.rows.first().and_then(|r| r.cells.first()).expect("cell");
    assert_eq!(cell.fill, 0, "auto shading and tblPr shading must not fill the cell");
    assert_eq!(
        cell.paras.first().map(|q| q.align),
        Some(Align::Start),
        "tblPr jc must not leak into paragraph align"
    );

    let Some(Block::Table(t2)) = sec.blocks.get(1) else { panic!("no table 2") };
    assert_eq!(t2.border, BORDER_NONE);
    assert_eq!(t2.col_widths.len(), MAX_TABLE_COLS);
    assert_eq!(t2.col_widths.first().copied(), Some(1));
    assert_eq!(t2.col_widths.last().copied(), Some(256));

    let Some(Block::Table(t3)) = sec.blocks.get(2) else { panic!("no table 3") };
    assert_eq!(t3.border, 0);
}

#[test]
fn hyperlinks_and_fields_show_text_not_codes() {
    let r = rels(&[("rId5", "hyperlink", "https://evil.example/a?b=1&c=2")]);
    let p = ok(&docx_with(
        r#"<w:p><w:hyperlink r:id="rId5"><w:r><w:t>site</w:t></w:r></w:hyperlink>
           <w:fldSimple w:instr=" HYPERLINK &quot;http://simple.example&quot; "><w:r><w:t>simple</w:t></w:r></w:fldSimple>
           <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK "http://complex.example" </w:instrText></w:r>
           <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>complex</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
           <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> DDEAUTO c:\\windows\\system32\\cmd.exe </w:instrText></w:r>
           <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>result</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
           <w:hyperlink w:anchor="bm1"><w:r><w:t>inner</w:t></w:r></w:hyperlink></w:p>"#,
        &[("word/_rels/document.xml.rels", r.as_str())],
    ));
    let para = paragraphs(body(&p)).into_iter().next().expect("paragraph").clone();
    assert_eq!(para.text(), "sitesimplecomplexresultinner");
    let href = |t: &str| para.runs.iter().find(|r| r.text == t).map(|r| r.href.clone());
    assert_eq!(href("site").as_deref(), Some("https://evil.example/a?b=1&c=2"));
    assert_eq!(href("simple").as_deref(), Some("http://simple.example"));
    assert_eq!(href("complex").as_deref(), Some("http://complex.example"));
    assert_eq!(href("result").as_deref(), Some(""));
    assert_eq!(href("inner").as_deref(), Some("#bm1"));
    assert!(!para.text().contains("DDEAUTO"));
}

#[test]
fn tracked_changes_and_hidden_text_are_shown_and_labelled() {
    let p = ok(&docx(
        r#"<w:p><w:r><w:t>keep </w:t></w:r><w:ins w:id="1" w:author="a"><w:r><w:t>added </w:t></w:r></w:ins>
        <w:del w:id="2" w:author="a"><w:r><w:delText>removed </w:delText></w:r></w:del>
        <w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>
        <w:r><w:rPr><w:rPrChange w:id="3"><w:rPr><w:b/></w:rPr></w:rPrChange></w:rPr><w:t> tail</w:t></w:r></w:p>"#,
    ));
    let para = paragraphs(body(&p)).into_iter().next().expect("paragraph").clone();
    let by = |t: &str| para.runs.iter().find(|r| r.text.trim() == t).map(|r| r.style);
    assert_eq!(by("keep"), Some(0));
    assert_eq!(by("added"), Some(style::INSERTED));
    assert_eq!(by("removed"), Some(style::DELETED));
    assert_eq!(by("secret"), Some(style::HIDDEN));
    assert_eq!(by("tail"), Some(0), "formatting history must not leak into the current run");
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::HiddenShown && n.detail == "text"));
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::TrackedChanges && n.count == 2));
}

#[test]
fn page_setup_columns_running_text_and_tab_stops() {
    let header = format!(
        r#"<w:hdr {}><w:p><w:r><w:t>Top line</w:t></w:r></w:p></w:hdr>"#,
        crate::testkit::W_NS
    );
    let footer = format!(
        r#"<w:ftr {}><w:p><w:r><w:t>Bottom line</w:t></w:r></w:p></w:ftr>"#,
        crate::testkit::W_NS
    );
    let r = rels(&[("rH", "header", "header1.xml"), ("rF", "footer", "footer1.xml")]);
    let body_xml = r#"<w:p><w:pPr><w:tabs><w:tab w:val="clear" w:pos="100"/><w:tab w:val="right" w:leader="dot" w:pos="8000"/><w:tab w:val="left" w:pos="1440"/></w:tabs></w:pPr><w:r><w:t>Chapter</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>7</w:t></w:r></w:p>
        <w:sectPr><w:headerReference w:type="default" r:id="rH"/><w:footerReference w:type="default" r:id="rF"/>
        <w:pgSz w:w="12240" w:h="15840" w:orient="landscape"/><w:pgMar w:top="1440" w:right="720" w:bottom="1000" w:left="1080"/>
        <w:cols w:num="2" w:space="360"/></w:sectPr>"#;
    let p = ok(&docx_with(
        body_xml,
        &[
            ("word/header1.xml", header.as_str()),
            ("word/footer1.xml", footer.as_str()),
            ("word/_rels/document.xml.rels", r.as_str()),
        ],
    ));
    let sec = body(&p);
    let page = &sec.page;
    assert_eq!((page.width, page.height), (792, 612), "Letter turned to landscape");
    assert_eq!((page.left, page.right, page.top, page.bottom), (54, 36, 72, 50));
    assert_eq!((page.columns, page.gap), (2, 18));
    assert_eq!(page.header.first().map(Paragraph::text).as_deref(), Some("Top line"));
    assert_eq!(page.footer.first().map(Paragraph::text).as_deref(), Some("Bottom line"));
    // The reading view still has its own section of headers and footers.
    assert_eq!(p.sections.iter().filter(|s| s.kind == SectionKind::Headers).count(), 1);
    let para = paragraphs(sec).into_iter().next().expect("paragraph").clone();
    assert_eq!(
        para.tabs,
        vec![TabStop { pos: 72, kind: 0, leader: 0 }, TabStop { pos: 400, kind: 2, leader: 1 }],
        "a cleared stop is dropped and the rest are in order"
    );
}

#[test]
fn multi_section_page_setup_collects_all_sections() {
    let doc = format!(
        r#"<w:document {}><w:body>
          <w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rH1"/>
            <w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1000" w:bottom="1000" w:left="1000"/>
          </w:sectPr></w:pPr><w:r><w:t>Sec 1</w:t></w:r></w:p>
          <w:sectPr><w:headerReference w:type="default" r:id="rH2"/>
            <w:pgSz w:w="11906" w:h="16838" w:orient="landscape"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>
          </w:sectPr>
        </w:body></w:document>"#,
        crate::testkit::W_NS
    );
    let limits = arca_container::xml::XmlLimits::default();
    let pages = read_section_pages(&doc, &limits);
    assert_eq!(pages.len(), 2);
    assert_eq!((pages[0].page.width, pages[0].page.height), (595, 841));
    assert_eq!(pages[0].header.as_deref(), Some("rH1"));
    assert_eq!((pages[1].page.width, pages[1].page.height), (841, 595));
    assert_eq!(pages[1].header.as_deref(), Some("rH2"));
}

#[test]
fn notes_comments_and_headers() {
    let fnotes = format!(
        r#"<w:footnotes {}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
        <w:footnote w:id="2"><w:p><w:r><w:t>Footnote text</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
        crate::testkit::W_NS
    );
    let enotes = format!(
        r#"<w:endnotes {}><w:endnote w:id="3"><w:p><w:r><w:t>Endnote text</w:t></w:r></w:p></w:endnote></w:endnotes>"#,
        crate::testkit::W_NS
    );
    let comments = format!(
        r#"<w:comments {}><w:comment w:id="0" w:author="Mallory"><w:p><w:r><w:t>Check this</w:t></w:r></w:p></w:comment></w:comments>"#,
        crate::testkit::W_NS
    );
    let header = format!(
        r#"<w:hdr {}><w:p><w:r><w:t>CONFIDENTIAL</w:t></w:r></w:p></w:hdr>"#,
        crate::testkit::W_NS
    );
    let r = rels(&[
        ("r1", "footnotes", "footnotes.xml"),
        ("r1b", "endnotes", "endnotes.xml"),
        ("r2", "comments", "comments.xml"),
        ("r3", "header", "header1.xml"),
        ("r4", "header", "header2.xml"),
        ("r5", "footer", "header1.xml"),
    ]);
    let p = ok(&docx_with(
        r#"<w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r>
           <w:commentRangeStart w:id="0"/><w:r><w:t> flagged</w:t></w:r><w:r><w:commentReference w:id="0"/></w:r>
           <w:r><w:endnoteReference w:id="3"/></w:r></w:p>"#,
        &[
            ("word/footnotes.xml", fnotes.as_str()),
            ("word/endnotes.xml", enotes.as_str()),
            ("word/comments.xml", comments.as_str()),
            ("word/header1.xml", header.as_str()),
            ("word/header2.xml", header.as_str()),
            ("word/_rels/document.xml.rels", r.as_str()),
        ],
    ));
    assert_eq!(text_of(body(&p)), "Body[1] flagged[2][3]");
    assert_eq!(
        p.sections.iter().filter(|s| s.kind == SectionKind::Notes).count(),
        1,
        "footnotes and endnotes share one Notes section"
    );
    let notes = section_of(&p, SectionKind::Notes).expect("notes");
    let note_paras = paragraphs(notes);
    assert_eq!(note_paras.len(), 2);
    assert_eq!(
        (note_paras[0].marker.as_str(), note_paras[0].text().as_str(), note_paras[0].style),
        ("[1]", "Footnote text", ParaStyle::Footnote)
    );
    assert_eq!(
        (note_paras[1].marker.as_str(), note_paras[1].text().as_str(), note_paras[1].style),
        ("[3]", "Endnote text", ParaStyle::Footnote)
    );
    let comm = section_of(&p, SectionKind::Comments).expect("comments");
    let c = paragraphs(comm).into_iter().next().expect("comment").clone();
    assert_eq!(c.marker, "[2]");
    assert_eq!(c.text(), "Mallory: Check this");
    let h = section_of(&p, SectionKind::Headers).expect("headers");
    assert_eq!(paragraphs(h).len(), 1, "identical headers are shown once");
}

#[test]
fn alternate_content_prefers_choice_and_text_boxes_are_read() {
    let p = ok(&docx(
        r#"<w:p><w:r><w:t>before </w:t></w:r>
          <mc:AlternateContent>
            <mc:Choice Requires="wps"><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Box" descr="a box"/>
              <a:graphic><a:graphicData><wps:wsp xmlns:wps="x"><wps:txbx><w:txbxContent>
                <w:p><w:r><w:t>inside box</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic>
            </wp:inline></w:drawing></w:r></mc:Choice>
            <mc:Fallback><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>DUPLICATE</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></mc:Fallback>
          </mc:AlternateContent><w:r><w:t>after</w:t></w:r></w:p>"#,
    ));
    let text = text_of(body(&p));
    assert!(text.contains("inside box"), "{text}");
    assert!(!text.contains("DUPLICATE"), "{text}");
    assert!(text.contains("before after"), "outer paragraph survives the text box: {text}");
}

#[test]
fn pictures_become_placeholders() {
    let r = rels(&[
        ("rId9", "image", "media/logo.png"),
        ("rId8", "image", "http://t.example/pixel.gif"),
    ]);
    let p = ok(&docx_with(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Picture 1" descr="Company logo"/>
           <a:graphic><a:graphicData><a:blip r:embed="rId9"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
           <w:p><w:r><w:drawing><wp:inline><wp:docPr id="2" name="Tracker"/>
           <a:graphic><a:graphicData><a:blip r:link="rId8"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        &[("word/media/logo.png", "PNGDATA"), ("word/_rels/document.xml.rels", r.as_str())],
    ));
    let images: Vec<&ImageInfo> = body(&p)
        .blocks
        .iter()
        .filter_map(|b| if let Block::Image(i) = b { Some(i) } else { None })
        .collect();
    assert_eq!(images.len(), 2);
    assert_eq!(
        images.first().map(|i| (i.alt.as_str(), i.media.as_str(), i.bytes, i.external)),
        Some(("Company logo", "png", 7, false))
    );
    assert_eq!(images.get(1).map(|i| (i.alt.as_str(), i.external)), Some(("Tracker", true)));
    // The picture that is part of the package can be opened (it has an id); the remote one
    // cannot, and only that one is counted as not shown.
    assert_ne!(images.first().map(|i| i.id), Some(IMAGE_NONE));
    assert_eq!(images.get(1).map(|i| i.id), Some(IMAGE_NONE));
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::ImagesNotShown && n.count == 1));
}

#[test]
fn anchored_drawing_and_image_in_table_cell() {
    let r = rels(&[("rId1", "image", "media/fig.png")]);
    let p = ok(&docx_with(
        r#"<w:p><w:r><w:drawing><wp:anchor>
             <wp:extent cx="1270000" cy="635000"/>
             <wp:docPr id="1" name="Pic 1" descr="Diagram"/>
             <a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="0" name=""/></pic:nvPicPr>
               <pic:blipFill><a:blip r:embed="rId1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic>
           </wp:anchor></w:drawing></w:r></w:p>
           <w:tbl><w:tr><w:tc><w:p><w:r><w:drawing><wp:anchor>
             <wp:docPr id="2" name="CellPic"/>
             <a:graphic><a:graphicData><a:blip r:embed="rId1"/></a:graphicData></a:graphic>
           </wp:anchor></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        &[("word/media/fig.png", "PNG"), ("word/_rels/document.xml.rels", r.as_str())],
    ));
    let sec = body(&p);
    let Some(Block::Image(img)) = sec.blocks.first() else { panic!("no anchored image") };
    assert_eq!((img.alt.as_str(), img.width, img.height), ("Diagram", 100, 50));
    let Some(Block::Table(t)) = sec.blocks.get(1) else { panic!("no table") };
    let cell_text = t
        .rows
        .first()
        .and_then(|r| r.cells.first())
        .and_then(|c| c.paras.first())
        .map(|q| q.text());
    assert_eq!(cell_text.as_deref(), Some("▣ CellPic"));
}

#[test]
fn invisible_and_bidi_characters_are_removed() {
    let p = ok(&docx("<w:p><w:r><w:t>invoice\u{202E}gpj.exe\u{200B}x\u{E0049}</w:t></w:r></w:p>"));
    assert_eq!(text_of(body(&p)), "invoicegpj.exex");
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::InvisibleRemoved && n.count == 3));
}

#[test]
fn entity_attacks_do_not_expand_and_do_not_crash() {
    let evil = r#"<?xml version="1.0"?><!DOCTYPE d [<!ENTITY x SYSTEM "file:///etc/passwd">]><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>&x;</w:t></w:r></w:p></w:body></w:document>"#;
    let data = crate::testkit::opc(
        ("word/document.xml", crate::testkit::DOCX_CT),
        &[("word/document.xml", evil)],
    );
    let p = ok(&data);
    assert!(text_of(body(&p)).is_empty());
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::Skipped));
}

#[test]
fn missing_main_part_is_an_error() {
    let data = crate::testkit::opc(("word/document.xml", crate::testkit::DOCX_CT), &[]);
    assert!(matches!(run(&data), Err(PreviewError::Malformed(_))));
}

#[test]
fn hostile_documents_never_panic() {
    let base = format!(
        r#"<?xml version="1.0"?><w:document {}><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:ilvl w:val="3"/><w:numId w:val="9"/></w:numPr></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>héllo</w:t></w:r><w:hyperlink r:id="x"><w:r><w:t>l</w:t></w:r></w:hyperlink></w:p><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl></w:body></w:document>"#,
        crate::testkit::W_NS
    );
    let bytes = base.as_bytes();
    for i in (0..bytes.len()).step_by(3) {
        for mask in [0x01u8, 0x20, 0xFF] {
            let mut m = bytes.to_vec();
            if let Some(b) = m.get_mut(i) {
                *b ^= mask;
            }
            if let Ok(s) = std::str::from_utf8(&m) {
                let data = crate::testkit::opc(
                    ("word/document.xml", crate::testkit::DOCX_CT),
                    &[("word/document.xml", s)],
                );
                let _ = run(&data);
            }
        }
    }
}

#[test]
fn budget_truncates_huge_documents() {
    let para = "<w:p><w:r><w:t>0123456789</w:t></w:r></w:p>".repeat(5000);
    let data = docx(&para);
    let policy = crate::PreviewPolicy { max_chars: 5000, ..crate::PreviewPolicy::default() };
    let p = crate::preview(&data, &policy).expect("preview");
    assert!(p.stats.truncated);
    assert!(p.stats.chars <= 5000);
    assert!(p.notices.iter().any(|n| n.kind == NoticeKind::Truncated));
}
