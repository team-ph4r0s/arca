//! Wave 8 integration tests:
//! - DOCX table structure (`tblGrid`, `tblBorders`, `shd`, `vMerge`, `gridSpan`), multi-section
//!   `<w:sectPr>`, and `word_draw` layout of column widths, borderless tables, fills and `vmerge`.
//! - Mimetype-less ODF detection via `META-INF/manifest.xml` and `content.xml` for ODT/ODS/ODP/ODG.
//! - RTF table structure (`\cellxN`, `\clcbpatN`, `\clvmgf`/`\clvmrg`, `\brdrnone`, nested
//!   `\itap2` table without losing text).
//! - Legacy OLE2 (`.doc`/`.xls`/`.ppt`/`.msg`) 1-based `ImageInfo::id` alignment with
//!   `picture::picture()`.

use arca_container::cfb::writer::CfbBuilder;

use crate::model::{Block, FileFormat, ImageInfo, Preview, SectionKind, Table};
use crate::page::{PageModel, Prim};
use crate::testkit::{docx, ok, section_of, text_of, zip};
use crate::{PreviewPolicy, picture, preview, word_draw};

fn first_table(p: &Preview) -> Result<&Table, String> {
    let sec = section_of(p, SectionKind::Body).ok_or_else(|| "missing body section".to_owned())?;
    sec.blocks
        .iter()
        .find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .ok_or_else(|| "missing table block".to_owned())
}

fn png_bytes(r: u8, g: u8, b: u8) -> Result<Vec<u8>, String> {
    let px = [r, g, b, 255];
    let rgba = [px, px, px, px].concat();
    let (bytes, _) = arca_image::encode_png(2, 2, &rgba).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn dib_2x2_bgr(b: u8, g: u8, r: u8) -> Vec<u8> {
    let mut dib = Vec::with_capacity(40 + 16);
    dib.extend(40u32.to_le_bytes()); // biSize
    dib.extend(2i32.to_le_bytes()); // biWidth
    dib.extend(2i32.to_le_bytes()); // biHeight
    dib.extend(1u16.to_le_bytes()); // biPlanes
    dib.extend(24u16.to_le_bytes()); // biBitCount
    dib.extend(0u32.to_le_bytes()); // biCompression (BI_RGB)
    dib.extend(16u32.to_le_bytes()); // biSizeImage
    dib.extend([0u8; 16]); // ppm + colors
    // Two rows of 2 BGR pixels padded to 4-byte stride (8 bytes per row).
    for _ in 0..2 {
        dib.extend([b, g, r, b, g, r, 0, 0]);
    }
    dib
}

fn bmp_2x2_bgr(b: u8, g: u8, r: u8) -> Vec<u8> {
    let dib = dib_2x2_bgr(b, g, r);
    let total = 14u32.saturating_add(u32::try_from(dib.len()).unwrap_or(0));
    let mut bmp = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
    bmp.extend(b"BM");
    bmp.extend(total.to_le_bytes());
    bmp.extend(0u32.to_le_bytes());
    bmp.extend(54u32.to_le_bytes());
    bmp.extend(dib);
    bmp
}

fn escher_rec(ver: u8, inst: u16, rec_type: u16, payload: &[u8]) -> Vec<u8> {
    let ver_inst = (inst << 4) | u16::from(ver & 0x0F);
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend(ver_inst.to_le_bytes());
    out.extend(rec_type.to_le_bytes());
    out.extend(u32::try_from(payload.len()).unwrap_or(0).to_le_bytes());
    out.extend(payload);
    out
}

fn blip_png(png: &[u8]) -> Vec<u8> {
    let mut payload = vec![0u8; 16];
    payload.push(0xFF);
    payload.extend(png);
    escher_rec(0, 0x6E0, 0xF01E, &payload)
}

fn blip_dib(dib: &[u8]) -> Vec<u8> {
    let mut payload = vec![0u8; 16];
    payload.push(0xFF);
    payload.extend(dib);
    escher_rec(0, 0x7A8, 0xF01F, &payload)
}

fn fbse(blip_bytes: &[u8], bt: u8) -> Vec<u8> {
    let mut body = vec![0u8; 36];
    body[0] = bt;
    body[1] = bt;
    body[20..24].copy_from_slice(&u32::try_from(blip_bytes.len()).unwrap_or(0).to_le_bytes());
    body[24..28].copy_from_slice(&1u32.to_le_bytes());
    body.extend(blip_bytes);
    escher_rec(2, u16::from(bt), 0xF007, &body)
}

fn collect_images(p: &Preview) -> Vec<&ImageInfo> {
    p.sections
        .iter()
        .flat_map(|s| s.blocks.iter())
        .filter_map(|b| match b {
            Block::Image(info) => Some(info),
            _ => None,
        })
        .collect()
}

fn text_x(page: &PageModel, needle: &str) -> Option<f32> {
    page.prims.iter().find_map(|p| match p {
        Prim::Text { x, text, .. } if text.contains(needle) => Some(*x),
        _ => None,
    })
}

// ---------------------------------------------------------------------------
// DOCX tables, multi-section, and word_draw
// ---------------------------------------------------------------------------

#[test]
fn docx_table_grid_borders_shading_vmerge_and_gridspan() -> Result<(), String> {
    let body = r#"<w:tbl>
      <w:tblPr>
        <w:tblBorders>
          <w:top w:val="single" w:color="112233"/>
          <w:left w:val="single" w:color="112233"/>
          <w:bottom w:val="single" w:color="112233"/>
          <w:right w:val="single" w:color="112233"/>
        </w:tblBorders>
      </w:tblPr>
      <w:tblGrid>
        <w:gridCol w:w="5400"/>
        <w:gridCol w:w="1800"/>
        <w:gridCol w:w="1800"/>
      </w:tblGrid>
      <w:tr>
        <w:tc>
          <w:tcPr><w:vMerge w:val="restart"/><w:shd w:val="clear" w:fill="FFCC00"/></w:tcPr>
          <w:p><w:r><w:t>SpanStart</w:t></w:r></w:p>
        </w:tc>
        <w:tc>
          <w:tcPr><w:gridSpan w:val="2"/></w:tcPr>
          <w:p><w:r><w:t>Wide</w:t></w:r></w:p>
        </w:tc>
      </w:tr>
      <w:tr>
        <w:tc>
          <w:tcPr><w:vMerge/></w:tcPr>
          <w:p/>
        </w:tc>
        <w:tc><w:p><w:r><w:t>B2</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>C2</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>"#;
    let p = ok(&docx(body));
    let t = first_table(&p)?;
    // 5400, 1800, 1800 twips -> 2700, 900, 900 tenths of a point.
    assert_eq!(t.col_widths, vec![2700, 900, 900]);
    assert_eq!(t.border, 0xFF11_2233);
    assert_eq!(t.rows.len(), 2);

    let r0 = t.rows.first().ok_or_else(|| "row 0 missing".to_owned())?;
    let c00 = r0.cells.first().ok_or_else(|| "cell 0,0 missing".to_owned())?;
    let c01 = r0.cells.get(1).ok_or_else(|| "cell 0,1 missing".to_owned())?;
    assert_eq!(c00.vmerge, 1);
    assert_eq!(c00.fill, 0xFFFF_CC00);
    assert_eq!(c01.span, 2);

    let r1 = t.rows.get(1).ok_or_else(|| "row 1 missing".to_owned())?;
    let c10 = r1.cells.first().ok_or_else(|| "cell 1,0 missing".to_owned())?;
    assert_eq!(c10.vmerge, 2);
    Ok(())
}

#[test]
fn docx_borderless_table_and_word_draw_rendering() -> Result<(), String> {
    let body = r#"<w:tbl>
      <w:tblPr>
        <w:tblBorders>
          <w:top w:val="none"/>
          <w:left w:val="none"/>
          <w:bottom w:val="none"/>
          <w:right w:val="none"/>
          <w:insideH w:val="none"/>
          <w:insideV w:val="none"/>
        </w:tblBorders>
      </w:tblPr>
      <w:tblGrid>
        <w:gridCol w:w="6000"/>
        <w:gridCol w:w="2000"/>
      </w:tblGrid>
      <w:tr>
        <w:tc>
          <w:tcPr><w:vMerge w:val="restart"/><w:shd w:val="clear" w:fill="DDEEFF"/></w:tcPr>
          <w:p><w:r><w:t>LeftCol</w:t></w:r></w:p>
        </w:tc>
        <w:tc><w:p><w:r><w:t>RightTop</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
        <w:tc><w:p><w:r><w:t>RightBot</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>"#;
    let data = docx(body);
    let p = ok(&data);
    let t = first_table(&p)?;
    assert_eq!(t.border, 0x0100_0000);
    assert_eq!(t.col_widths, vec![3000, 1000]);

    let page = word_draw::render_text_page(&data, 0, &PreviewPolicy::default())
        .map_err(|e| e.to_string())?;
    let x_left = text_x(&page, "LeftCol").ok_or_else(|| "missing LeftCol text".to_owned())?;
    let x_right = text_x(&page, "RightTop").ok_or_else(|| "missing RightTop text".to_owned())?;
    let usable = page.width - 2.0 * x_left;
    // With 3:1 column widths, right column starts well past the horizontal midpoint.
    assert!(
        x_right > x_left + usable * 0.6,
        "x_left={x_left} x_right={x_right} width={}",
        page.width
    );
    assert!(
        page.prims.iter().any(|pr| matches!(pr, Prim::Path { fill, .. } if *fill == 0xFFDD_EEFF)),
        "expected cell fill 0xFFDDEEFF"
    );
    assert!(
        !page.prims.iter().any(|pr| matches!(pr, Prim::Path { stroke, .. } if *stroke != 0)),
        "borderless table should not emit stroked cell borders"
    );
    assert!(text_x(&page, "RightBot").is_some(), "expected continuation row text");
    Ok(())
}

#[test]
fn docx_multi_section_keeps_all_section_content() -> Result<(), String> {
    let body = r#"<w:p><w:r><w:t>FirstSection</w:t></w:r></w:p>
      <w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr></w:p>
      <w:p><w:r><w:t>SecondSection</w:t></w:r></w:p>
      <w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr>"#;
    let p = ok(&docx(body));
    let sec = section_of(&p, SectionKind::Body).ok_or_else(|| "missing body".to_owned())?;
    let text = text_of(sec);
    assert!(text.contains("FirstSection"), "got {text:?}");
    assert!(text.contains("SecondSection"), "got {text:?}");
    Ok(())
}

// ---------------------------------------------------------------------------
// Mimetype-less ODF detection
// ---------------------------------------------------------------------------

#[test]
fn mimetypeless_odf_detected_from_manifest() -> Result<(), String> {
    let cases = [
        (
            "application/vnd.oasis.opendocument.text",
            FileFormat::Odt,
            "<office:text><text:p>Hi</text:p></office:text>",
        ),
        (
            "application/vnd.oasis.opendocument.spreadsheet",
            FileFormat::Ods,
            "<office:spreadsheet><table:table table:name=\"S1\"><table:table-row><table:table-cell><text:p>1</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet>",
        ),
        (
            "application/vnd.oasis.opendocument.presentation",
            FileFormat::Odp,
            "<office:presentation><draw:page draw:name=\"Slide 1\"/></office:presentation>",
        ),
        ("application/vnd.oasis.opendocument.graphics", FileFormat::Odg, "<office:drawing/>"),
    ];
    for (media, expected, body) in cases {
        let manifest = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="{media}"/></manifest:manifest>"#
        );
        let content = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"><office:body>{body}</office:body></office:document-content>"#
        );
        let pkg = zip(&[
            ("META-INF/manifest.xml", manifest.as_bytes()),
            ("content.xml", content.as_bytes()),
        ]);
        let res = preview(&pkg, &PreviewPolicy::default());
        match expected {
            FileFormat::Odt | FileFormat::Ods | FileFormat::Odp => {
                let p = res.map_err(|e| format!("{expected:?}: {e}"))?;
                assert_eq!(p.format, expected);
            }
            FileFormat::Odg => {
                assert_eq!(
                    crate::detect::format_of(&pkg, &PreviewPolicy::default()),
                    FileFormat::Odg
                );
            }
            _ => {}
        }
    }
    Ok(())
}

#[test]
fn mimetypeless_odf_detected_from_content_xml_body() -> Result<(), String> {
    let cases = [
        (FileFormat::Odt, "<office:text><text:p>Doc</text:p></office:text>"),
        (FileFormat::Ods, "<office:spreadsheet/>"),
        (FileFormat::Odp, "<office:presentation/>"),
        (FileFormat::Odg, "<office:drawing/>"),
    ];
    for (expected, body) in cases {
        let content = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body>{body}</office:body></office:document-content>"#
        );
        let pkg = zip(&[("content.xml", content.as_bytes())]);
        assert_eq!(
            crate::detect::format_of(&pkg, &PreviewPolicy::default()),
            expected,
            "content.xml body mismatch for {expected:?}"
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// RTF table structure and nested table
// ---------------------------------------------------------------------------

#[test]
fn rtf_table_widths_fill_vmerge_borderless_and_nested_text() -> Result<(), String> {
    let rtf = br#"{\rtf1\ansi{\colortbl;\red255\green204\blue0;}
\trowd\trbrdrt\brdrnone\trbrdrl\brdrnone\trbrdrb\brdrnone\trbrdrr\brdrnone
\clvmgf\clcbpat1\cellx4000\cellx6000
\intbl TopMerged\cell TopRight\cell\row
\trowd\trbrdrt\brdrnone\trbrdrl\brdrnone\trbrdrb\brdrnone\trbrdrr\brdrnone
\clvmrg\cellx4000\cellx6000
\intbl\cell BotRight\cell\row
\trowd\cellx3000\cellx6000
\intbl OuterA\intbl\itap2 InnerText\nestcell\nestrow\cell OuterB\cell\row
\pard}"#;
    let p = ok(rtf);
    let sec = section_of(&p, SectionKind::Body).ok_or_else(|| "missing body".to_owned())?;
    let all = text_of(sec);
    assert!(all.contains("TopMerged"), "got {all:?}");
    assert!(all.contains("TopRight"), "got {all:?}");
    assert!(all.contains("BotRight"), "got {all:?}");
    assert!(all.contains("OuterA"), "got {all:?}");
    assert!(all.contains("InnerText"), "got {all:?}");
    assert!(all.contains("OuterB"), "got {all:?}");

    let t = first_table(&p)?;
    assert_eq!(t.border, 0x0100_0000);
    // 4000 twips -> 2000 tenths of a point; second col is 6000 - 4000 = 2000 twips -> 1000.
    assert_eq!(t.col_widths, vec![2000, 1000]);
    let r0 = t.rows.first().ok_or_else(|| "row 0 missing".to_owned())?;
    let c00 = r0.cells.first().ok_or_else(|| "cell 0,0 missing".to_owned())?;
    assert_eq!(c00.vmerge, 1);
    assert_eq!(c00.fill, 0xFFFF_CC00);
    let r1 = t.rows.get(1).ok_or_else(|| "row 1 missing".to_owned())?;
    let c10 = r1.cells.first().ok_or_else(|| "cell 1,0 missing".to_owned())?;
    assert_eq!(c10.vmerge, 2);
    Ok(())
}

// ---------------------------------------------------------------------------
// OLE2 embedded images (1-based ImageInfo::id matching picture::picture)
// ---------------------------------------------------------------------------

fn build_doc_with_data(text: &str, data_stream: Vec<u8>) -> Result<Vec<u8>, String> {
    const TEXT_AT: usize = 0x800;
    const PAGE: usize = 512;
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut wd = vec![0u8; TEXT_AT];
    for &u in &units {
        wd.push(u8::try_from(u & 0xFF).unwrap_or(b'?'));
    }
    let cp_end = u32::try_from(units.len()).map_err(|e| e.to_string())?;
    let fc_end = u32::try_from(wd.len()).map_err(|e| e.to_string())?;
    while !wd.len().is_multiple_of(PAGE) {
        wd.push(0);
    }

    // Build CHPX FKP marking every 0x01 character as fSpec (sprmCFSpec = 0x0855).
    let mut table = Vec::new();
    let mut pairs = vec![(0u32, 0u32); 80];

    // CLX (index 33)
    let mut plc = Vec::new();
    plc.extend(0u32.to_le_bytes());
    plc.extend(cp_end.to_le_bytes());
    plc.extend(0u16.to_le_bytes());
    plc.extend(((u32::try_from(TEXT_AT).unwrap_or(0) * 2) | 0x4000_0000).to_le_bytes());
    plc.extend(0u16.to_le_bytes());
    let mut clx = vec![2u8];
    clx.extend(u32::try_from(plc.len()).unwrap_or(0).to_le_bytes());
    clx.extend(plc);
    pairs[33] = (u32::try_from(table.len()).unwrap_or(0), u32::try_from(clx.len()).unwrap_or(0));
    table.extend(clx);

    // CHPX FKP for 0x01 marks.
    let spec_positions: Vec<usize> =
        units.iter().enumerate().filter_map(|(i, &u)| (u == 0x01).then_some(i)).collect();
    if !spec_positions.is_empty() {
        let mut runs: Vec<(u32, u32, bool)> = Vec::new();
        let mut cur = 0usize;
        for pos in spec_positions {
            if cur < pos {
                runs.push((
                    u32::try_from(TEXT_AT + cur).unwrap_or(0),
                    u32::try_from(TEXT_AT + pos).unwrap_or(0),
                    false,
                ));
            }
            runs.push((
                u32::try_from(TEXT_AT + pos).unwrap_or(0),
                u32::try_from(TEXT_AT + pos + 1).unwrap_or(0),
                true,
            ));
            cur = pos + 1;
        }
        if cur < units.len() {
            runs.push((u32::try_from(TEXT_AT + cur).unwrap_or(0), fc_end, false));
        }
        let mut fkp = vec![0u8; PAGE];
        let crun = runs.len();
        fkp[PAGE - 1] = u8::try_from(crun).unwrap_or(0);
        let rgb = (crun + 1) * 4;
        let mut top = PAGE - 1;
        for (i, &(a, b, is_spec)) in runs.iter().enumerate() {
            fkp[i * 4..i * 4 + 4].copy_from_slice(&a.to_le_bytes());
            fkp[(i + 1) * 4..(i + 1) * 4 + 4].copy_from_slice(&b.to_le_bytes());
            if is_spec {
                let prl = [0x55u8, 0x08, 0x01];
                top -= prl.len() + 1;
                top &= !1;
                fkp[top] = u8::try_from(prl.len()).unwrap_or(0);
                fkp[top + 1..top + 1 + prl.len()].copy_from_slice(&prl);
                fkp[rgb + i] = u8::try_from(top / 2).unwrap_or(0);
            }
        }
        let pn = u32::try_from(wd.len() / PAGE).unwrap_or(0);
        wd.extend(fkp);
        let mut plcf = Vec::new();
        plcf.extend(u32::try_from(TEXT_AT).unwrap_or(0).to_le_bytes());
        plcf.extend(u32::try_from(wd.len()).unwrap_or(0).to_le_bytes());
        plcf.extend(pn.to_le_bytes());
        pairs[12] =
            (u32::try_from(table.len()).unwrap_or(0), u32::try_from(plcf.len()).unwrap_or(0));
        table.extend(plcf);
    }

    let mut fib = vec![0u8; 0x9A + 8 * pairs.len()];
    fib[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
    fib[2..4].copy_from_slice(&0x00C1u16.to_le_bytes());
    fib[0x0A..0x0C].copy_from_slice(&(0x0200u16 | 0x1000).to_le_bytes());
    fib[0x20..0x22].copy_from_slice(&14u16.to_le_bytes());
    fib[0x3E..0x40].copy_from_slice(&22u16.to_le_bytes());
    fib[0x4C..0x50].copy_from_slice(&cp_end.to_le_bytes());
    fib[0x98..0x9A].copy_from_slice(&u16::try_from(pairs.len()).unwrap_or(0).to_le_bytes());
    for (i, &(fc, lcb)) in pairs.iter().enumerate() {
        let at = 0x9A + 8 * i;
        fib[at..at + 4].copy_from_slice(&fc.to_le_bytes());
        fib[at + 4..at + 8].copy_from_slice(&lcb.to_le_bytes());
    }
    fib[0x18..0x1C].copy_from_slice(&u32::try_from(TEXT_AT).unwrap_or(0).to_le_bytes());
    wd[..fib.len()].copy_from_slice(&fib);

    let mut cfb = CfbBuilder::new();
    cfb.add_stream("WordDocument", wd).map_err(|e| format!("{e}"))?;
    cfb.add_stream("1Table", table).map_err(|e| format!("{e}"))?;
    cfb.add_stream("Data", data_stream).map_err(|e| format!("{e}"))?;
    cfb.finish().map_err(|e| format!("{e}"))
}

fn biff_rec(id: u16, data: &[u8]) -> Vec<u8> {
    let mut o = id.to_le_bytes().to_vec();
    o.extend(u16::try_from(data.len()).unwrap_or(0).to_le_bytes());
    o.extend(data);
    o
}

fn build_xls_with_images(png: &[u8], dib: &[u8]) -> Result<Vec<u8>, String> {
    let bstore =
        escher_rec(0xF, 2, 0xF001, &[fbse(&blip_png(png), 6), fbse(&blip_dib(dib), 7)].concat());
    let dgg = escher_rec(0xF, 0, 0xF000, &bstore);

    let mut bof_global = 0x0600u16.to_le_bytes().to_vec();
    bof_global.extend(0x0005u16.to_le_bytes());
    bof_global.extend([0u8; 12]);
    let mut wb = biff_rec(0x0809, &bof_global);

    // Split MsoDrawingGroup across 0x00EB + 0x003C CONTINUE to verify continuation reassembly.
    let split = dgg.len() / 2;
    let first = dgg.get(..split).ok_or_else(|| "split".to_owned())?;
    let second = dgg.get(split..).ok_or_else(|| "split".to_owned())?;
    wb.extend(biff_rec(0x00EB, first));
    wb.extend(biff_rec(0x003C, second));

    let bs_pos = wb.len();
    let mut bs_placeholder = vec![0u8; 14];
    bs_placeholder[6] = 6; // "Sheet1"
    bs_placeholder[8..14].copy_from_slice(b"Sheet1");
    wb.extend(biff_rec(0x0085, &bs_placeholder));
    wb.extend(biff_rec(0x000A, &[])); // EOF

    let sheet_off = u32::try_from(wb.len()).unwrap_or(0);
    wb[bs_pos + 4..bs_pos + 8].copy_from_slice(&sheet_off.to_le_bytes());
    let mut bof_sheet = 0x0600u16.to_le_bytes().to_vec();
    bof_sheet.extend(0x0010u16.to_le_bytes());
    bof_sheet.extend([0u8; 12]);
    wb.extend(biff_rec(0x0809, &bof_sheet));
    wb.extend(biff_rec(0x000A, &[]));

    let mut cfb = CfbBuilder::new();
    cfb.add_stream("Workbook", wb).map_err(|e| format!("{e}"))?;
    cfb.finish().map_err(|e| format!("{e}"))
}

fn build_ppt_with_images(png: &[u8], dib: &[u8]) -> Result<Vec<u8>, String> {
    let make_pic_shape = |pib: u32| -> Vec<u8> {
        let mut sp = 75u32.to_le_bytes().to_vec();
        sp.extend(0x0A00u32.to_le_bytes());
        let mut opt = 0x4104u16.to_le_bytes().to_vec();
        opt.extend(pib.to_le_bytes());
        escher_rec(
            0xF,
            0,
            0xF004,
            &[escher_rec(2, 75, 0xF00A, &sp), escher_rec(3, 1, 0xF00B, &opt)].concat(),
        )
    };
    let spgr = escher_rec(0xF, 0, 0xF003, &[make_pic_shape(1), make_pic_shape(2)].concat());
    let dg = escher_rec(0xF, 0, 0xF002, &spgr);
    let ppd = escher_rec(0xF, 0, 1036, &dg);
    let slide = escher_rec(0xF, 0, 1006, &ppd);

    let doc = escher_rec(0xF, 0, 1000, &[]);
    let pictures = [blip_png(png), blip_dib(dib)].concat();

    let mut cfb = CfbBuilder::new();
    cfb.add_stream("PowerPoint Document", [doc, slide].concat()).map_err(|e| format!("{e}"))?;
    cfb.add_stream("Pictures", pictures).map_err(|e| format!("{e}"))?;
    cfb.finish().map_err(|e| format!("{e}"))
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn build_msg_with_images(png: &[u8], bmp: &[u8]) -> Result<Vec<u8>, String> {
    let mut cfb = CfbBuilder::new();
    cfb.add_stream("__properties_version1.0", vec![0u8; 32]).map_err(|e| format!("{e}"))?;
    cfb.add_stream("__substg1.0_0037001F", utf16("Images")).map_err(|e| format!("{e}"))?;
    cfb.add_stream("__substg1.0_1000001F", utf16("Body")).map_err(|e| format!("{e}"))?;

    // Add out of order to verify sorted storage-name order and skipping of non-image attachment.
    let items: [(&str, &str, &[u8]); 3] = [
        ("__attach_version1.0_#00000002", "logo.bmp", bmp),
        ("__attach_version1.0_#00000000", "notes.txt", b"plain text"),
        ("__attach_version1.0_#00000001", "photo.png", png),
    ];
    for (dir, name, bytes) in items {
        cfb.add_storage(dir, [0u8; 16]).map_err(|e| format!("{e}"))?;
        let mut ap = vec![0u8; 8];
        ap.extend(0x0003u16.to_le_bytes()); // PT_LONG
        ap.extend(0x3705u16.to_le_bytes()); // ATTACH_METHOD
        ap.extend(6u32.to_le_bytes());
        ap.extend(1u32.to_le_bytes());
        ap.extend(0u32.to_le_bytes());
        cfb.add_stream(&format!("{dir}/__properties_version1.0"), ap)
            .map_err(|e| format!("{e}"))?;
        cfb.add_stream(&format!("{dir}/__substg1.0_3707001F"), utf16(name))
            .map_err(|e| format!("{e}"))?;
        cfb.add_stream(&format!("{dir}/__substg1.0_37010102"), bytes.to_vec())
            .map_err(|e| format!("{e}"))?;
    }
    cfb.finish().map_err(|e| format!("{e}"))
}

fn check_roundtrip_images(name: &str, data: &[u8]) -> Result<(), String> {
    let policy = PreviewPolicy::default();
    let p = preview(data, &policy).map_err(|e| format!("{name} preview: {e}"))?;
    let imgs = collect_images(&p);
    let ids: Vec<u32> = imgs.iter().map(|i| i.id).collect();
    assert_eq!(ids, vec![1, 2], "{name}: expected 1-based image IDs [1, 2], got {ids:?}");
    for id in ids {
        let decoded =
            picture(data, id, &policy).map_err(|e| format!("{name} picture({id}): {e}"))?;
        assert_eq!((decoded.width, decoded.height), (2, 2), "{name} picture({id}) dimensions");
    }
    Ok(())
}

#[test]
fn ole2_extractors_emit_one_based_image_ids_matching_picture_api() -> Result<(), String> {
    let png = png_bytes(220, 40, 40)?;
    let dib = dib_2x2_bgr(200, 100, 20);
    let bmp = bmp_2x2_bgr(200, 100, 20);

    let doc_bytes =
        build_doc_with_data("A\x01B\x01C\r", [blip_png(&png), blip_dib(&dib)].concat())?;
    check_roundtrip_images("doc", &doc_bytes)?;

    let xls_bytes = build_xls_with_images(&png, &dib)?;
    check_roundtrip_images("xls", &xls_bytes)?;

    let ppt_bytes = build_ppt_with_images(&png, &dib)?;
    check_roundtrip_images("ppt", &ppt_bytes)?;

    let msg_bytes = build_msg_with_images(&png, &bmp)?;
    check_roundtrip_images("msg", &msg_bytes)?;
    Ok(())
}
