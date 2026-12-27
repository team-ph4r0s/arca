// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Wave 10 integration tests:
//! - Legacy binary PowerPoint (`.ppt`) vector drawing via `ppt::draw::render_ppt_slide`.
//! - PPTX OOXML `<a:gradFill>` gradients and `<a:prstDash>` dashed strokes as `Prim::PathEx`.
//! - ODP `<draw:gradient>` and `<draw:stroke-dash>` styles as `Prim::PathEx`.
//! - Visio VSDX dashed `LinePattern` as `Prim::PathEx`.
//! - Access ER diagram non-overlapping table cards, balanced stack, SVG output, and wire roundtrip.

use arca_abi::wire::{DecodeLimits, from_bytes, to_bytes};
use arca_container::cfb::writer::CfbBuilder;

use crate::access::synthetic_tests::testdb::{ColSpec, IndexSpec, TestDb, int, t, text};
use crate::page::{MAX_PRIMS, PageModel, Prim, op, to_svg};
use crate::testkit::{opc, rels, zip};
use crate::{PreviewPolicy, render_page};

const P_NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
const PPTX_CT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const GROUP_HEAD: &str =
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;

const VSDX_CT: &str = "application/vnd.ms-visio.drawing.main+xml";
const VSDX_NS: &str = r#"xmlns="http://schemas.microsoft.com/office/visio/2012/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

const ODF_NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0""#;

// PowerPoint binary record types ([MS-PPT] / [MS-ODRAW]).
const RT_DOCUMENT: u16 = 0x03E8;
const RT_DOCUMENT_ATOM: u16 = 0x03E9;
const RT_SLIDE: u16 = 0x03EE;
const RT_SLIDE_ATOM: u16 = 0x03EF;
const RT_SLIDE_PERSIST: u16 = 0x03F3;
const RT_SLIDE_SHOW_INFO: u16 = 0x03F9;
const RT_PP_DRAWING: u16 = 0x040C;
const RT_TEXT_HEADER: u16 = 0x0F9F;
const RT_TEXT_CHARS: u16 = 0x0FA0;
const RT_LIST_WITH_TEXTS: u16 = 0x0FF0;
const RT_USER_EDIT: u16 = 0x0FF5;
const RT_CURRENT_USER: u16 = 0x0FF6;
const RT_PERSIST_DIRECTORY: u16 = 0x1772;

const ESC_DG_CONTAINER: u16 = 0xF002;
const ESC_SPGR_CONTAINER: u16 = 0xF003;
const ESC_SP_CONTAINER: u16 = 0xF004;
const ESC_SPGR: u16 = 0xF009;
const ESC_SP: u16 = 0xF00A;
const ESC_OPT: u16 = 0xF00B;
const ESC_CLIENT_TEXTBOX: u16 = 0xF00D;
const ESC_CLIENT_ANCHOR: u16 = 0xF010;
const ESC_BLIP_PNG: u16 = 0xF01E;

const TOKEN_PLAIN: u32 = 0xE391_C05F;
const MSOSPT_RECTANGLE: u16 = 1;
const MSOSPT_PICTURE_FRAME: u16 = 75;
const MSOSPT_TEXT_BOX: u16 = 202;

const SYSTEM_FLAG: i64 = -2_147_483_648;
const BOUNDS_TOL: f32 = 2.0;

// ---- Shared page invariants ------------------------------------------------------------------

fn check_finite_slice(vals: &[f32], what: &str) -> Result<(), String> {
    if vals.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(format!("non-finite float in {what}"))
    }
}

fn check_prim_finite(prim: &Prim) -> Result<(), String> {
    match prim {
        Prim::Path { ops, width, .. } => {
            check_finite_slice(ops, "Path.ops")?;
            check_finite_slice(&[*width], "Path.width")
        }
        Prim::PathEx { ops, width, dash, dash_offset, miter_limit, gradient, .. } => {
            check_finite_slice(ops, "PathEx.ops")?;
            check_finite_slice(&[*width, *dash_offset, *miter_limit], "PathEx.style")?;
            check_finite_slice(dash, "PathEx.dash")?;
            if let Some(g) = gradient {
                check_finite_slice(&g.coords, "Gradient.coords")?;
                for stop in &g.stops {
                    check_finite_slice(&[stop.offset], "GradientStop.offset")?;
                }
            }
            Ok(())
        }
        Prim::Text { x, y, size, angle, width, .. } => {
            check_finite_slice(&[*x, *y, *size, *angle, *width], "Text")
        }
        Prim::Image { m, .. } => check_finite_slice(m, "Image.m"),
        Prim::Clip { x, y, w, h } => check_finite_slice(&[*x, *y, *w, *h], "Clip"),
        Prim::ClipPath { ops, .. } => check_finite_slice(ops, "ClipPath.ops"),
        Prim::Save | Prim::Restore => Ok(()),
    }
}

fn verify_page_invariants(page: &PageModel) -> Result<(), String> {
    if !page.width.is_finite()
        || !page.height.is_finite()
        || page.width <= 0.0
        || page.height <= 0.0
    {
        return Err(format!("invalid page dimensions: {}x{}", page.width, page.height));
    }
    if page.prims.len() > MAX_PRIMS {
        return Err(format!("primitive count {} exceeds MAX_PRIMS", page.prims.len()));
    }
    let mut depth: isize = 0;
    for prim in &page.prims {
        check_prim_finite(prim)?;
        match prim {
            Prim::Save => depth += 1,
            Prim::Restore => {
                depth -= 1;
                if depth < 0 {
                    return Err("unbalanced Restore before Save".to_owned());
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err(format!("unbalanced Save/Restore stack: final depth {depth}"));
    }
    let wire = to_bytes(page).map_err(|e| format!("wire encode failed: {e}"))?;
    let back: PageModel = from_bytes(&wire, DecodeLimits::default())
        .map_err(|e| format!("wire decode failed: {e}"))?;
    if &back != page {
        return Err("wire roundtrip mismatch".to_owned());
    }
    let svg = to_svg(page);
    if !svg.contains("<svg") || !svg.contains("</svg>") {
        return Err("to_svg output missing svg root".to_owned());
    }
    Ok(())
}

fn has_positive_dash(page: &PageModel) -> bool {
    page.prims.iter().any(|prim| match prim {
        Prim::PathEx { dash, .. } => {
            !dash.is_empty() && dash.iter().all(|&d| d.is_finite() && d > 0.0)
        }
        _ => false,
    })
}

fn has_gradient(page: &PageModel) -> bool {
    page.prims.iter().any(|prim| matches!(prim, Prim::PathEx { gradient: Some(_), .. }))
}

fn check_card_non_overlap(cards: &[(String, f32, f32, f32, f32)]) -> Result<(), String> {
    for (i, a) in cards.iter().enumerate() {
        for b in cards.iter().skip(i + 1) {
            let apart =
                a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1 || a.2 + a.4 <= b.2 || b.2 + b.4 <= a.2;
            if !apart {
                return Err(format!(
                    "overlapping cards '{}' ({},{},{}x{}) and '{}' ({},{},{}x{})",
                    a.0, a.1, a.2, a.3, a.4, b.0, b.1, b.2, b.3, b.4
                ));
            }
        }
    }
    Ok(())
}

// ---- PPT binary builder helpers --------------------------------------------------------------

fn ppt_rec(ver: u8, inst: u16, typ: u16, data: &[u8]) -> Result<Vec<u8>, String> {
    let len = u32::try_from(data.len()).map_err(|_| "ppt record too large".to_owned())?;
    let mut out = Vec::with_capacity(8 + data.len());
    out.extend((u16::from(ver) | (inst << 4)).to_le_bytes());
    out.extend(typ.to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(data);
    Ok(out)
}

fn ppt_container(inst: u16, typ: u16, children: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    ppt_rec(0xF, inst, typ, &children.concat())
}

fn ppt_opt(props: &[(u16, u32)]) -> Result<Vec<u8>, String> {
    let count = u16::try_from(props.len()).map_err(|_| "too many opt props".to_owned())?;
    let mut data = Vec::with_capacity(props.len() * 6);
    for &(id, val) in props {
        data.extend(id.to_le_bytes());
        data.extend(val.to_le_bytes());
    }
    ppt_rec(3, count, ESC_OPT, &data)
}

fn ppt_sp(spid: u32, shape_type: u16, flags: u32) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(8);
    data.extend(spid.to_le_bytes());
    data.extend(flags.to_le_bytes());
    ppt_rec(2, shape_type, ESC_SP, &data)
}

fn ppt_anchor(top: i16, left: i16, right: i16, bottom: i16) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(8);
    data.extend(top.to_le_bytes());
    data.extend(left.to_le_bytes());
    data.extend(right.to_le_bytes());
    data.extend(bottom.to_le_bytes());
    ppt_rec(0, 0, ESC_CLIENT_ANCHOR, &data)
}

fn ppt_document_atom(width_pt: i32, height_pt: i32) -> Result<Vec<u8>, String> {
    // Master coordinates use 576 units/inch = 8 units/pt.
    let mut data = Vec::with_capacity(40);
    data.extend((width_pt * 8).to_le_bytes());
    data.extend((height_pt * 8).to_le_bytes());
    data.extend((height_pt * 8).to_le_bytes());
    data.extend((width_pt * 8).to_le_bytes());
    data.extend(1i32.to_le_bytes());
    data.extend(1i32.to_le_bytes());
    data.extend([0u8; 16]);
    ppt_rec(1, 0, RT_DOCUMENT_ATOM, &data)
}

fn ppt_persist_atom(persist_id: u32, slide_id: u32) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(20);
    data.extend(persist_id.to_le_bytes());
    data.extend([0u8; 8]);
    data.extend(slide_id.to_le_bytes());
    data.extend([0u8; 4]);
    ppt_rec(0, 0, RT_SLIDE_PERSIST, &data)
}

fn ppt_current_user(last_edit_off: u32) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(20);
    data.extend(0x14u32.to_le_bytes());
    data.extend(TOKEN_PLAIN.to_le_bytes());
    data.extend(last_edit_off.to_le_bytes());
    data.extend([0u8; 8]);
    ppt_rec(0, 0, RT_CURRENT_USER, &data)
}

fn build_synthetic_ppt() -> Result<Vec<u8>, String> {
    let mut spgr_bytes = Vec::with_capacity(16);
    for v in [0i32, 0, 5760, 4320] {
        spgr_bytes.extend(v.to_le_bytes());
    }
    let patriarch = ppt_container(
        0,
        ESC_SP_CONTAINER,
        &[ppt_rec(1, 0, ESC_SPGR, &spgr_bytes)?, ppt_sp(1024, 0, 0x0003)?],
    )?;

    let rect_shape = ppt_container(
        0,
        ESC_SP_CONTAINER,
        &[
            ppt_sp(1025, MSOSPT_RECTANGLE, 0x0A00)?,
            ppt_opt(&[
                (0x0181, 0x0063_6B0B),
                (0x01BF, 0x0010_0010),
                (0x01C0, 0x0024_1F1B),
                (0x01CB, 19_050),
                (0x01CE, 6),
                (0x01FF, 0x0008_0008),
            ])?,
            ppt_anchor(576, 576, 2304, 1440)?,
        ],
    )?;

    let utf16: Vec<u8> = "LegacySlide".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let textbox = ppt_container(
        0,
        ESC_CLIENT_TEXTBOX,
        &[
            ppt_rec(0, 0, RT_TEXT_HEADER, &1u32.to_le_bytes())?,
            ppt_rec(0, 0, RT_TEXT_CHARS, &utf16)?,
        ],
    )?;
    let text_shape = ppt_container(
        0,
        ESC_SP_CONTAINER,
        &[ppt_sp(1026, MSOSPT_TEXT_BOX, 0x0A00)?, ppt_anchor(1600, 576, 4000, 2200)?, textbox],
    )?;

    let pic_shape = ppt_container(
        0,
        ESC_SP_CONTAINER,
        &[
            ppt_sp(1027, MSOSPT_PICTURE_FRAME, 0x0A00)?,
            ppt_opt(&[(0x4104, 1)])?,
            ppt_anchor(2400, 576, 2000, 3600)?,
        ],
    )?;

    let drawing = ppt_container(
        0,
        RT_PP_DRAWING,
        &[ppt_container(
            0,
            ESC_DG_CONTAINER,
            &[ppt_container(
                0,
                ESC_SPGR_CONTAINER,
                &[patriarch, rect_shape, text_shape, pic_shape],
            )?],
        )?],
    )?;
    let slide = ppt_container(
        0,
        RT_SLIDE,
        &[
            ppt_rec(2, 0, RT_SLIDE_ATOM, &[0u8; 24])?,
            ppt_rec(0, 0, RT_SLIDE_SHOW_INFO, &[0u8; 16])?,
            drawing,
        ],
    )?;
    let doc = ppt_container(
        0,
        RT_DOCUMENT,
        &[
            ppt_document_atom(720, 540)?,
            ppt_container(0, RT_LIST_WITH_TEXTS, &[ppt_persist_atom(2, 256)?])?,
        ],
    )?;

    let mut stream = Vec::new();
    let slide_off = u32::try_from(stream.len()).map_err(|_| "offset overflow".to_owned())?;
    stream.extend(&slide);
    let doc_off = u32::try_from(stream.len()).map_err(|_| "offset overflow".to_owned())?;
    stream.extend(&doc);

    let mut persist = Vec::new();
    for (id, off) in [(1u32, doc_off), (2u32, slide_off)] {
        persist.extend((id | (1 << 20)).to_le_bytes());
        persist.extend(off.to_le_bytes());
    }
    let dir_off = u32::try_from(stream.len()).map_err(|_| "offset overflow".to_owned())?;
    stream.extend(ppt_rec(0, 0, RT_PERSIST_DIRECTORY, &persist)?);

    let mut ue = vec![0u8; 8];
    ue.extend(0u32.to_le_bytes());
    ue.extend(dir_off.to_le_bytes());
    ue.extend(1u32.to_le_bytes());
    ue.extend([0u8; 8]);
    let edit_off = u32::try_from(stream.len()).map_err(|_| "offset overflow".to_owned())?;
    stream.extend(ppt_rec(0, 0, RT_USER_EDIT, &ue)?);

    let mut png_blip = vec![0u8; 16];
    png_blip.push(0xFF);
    png_blip.extend([0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let pictures = ppt_rec(0, 0x6E0, ESC_BLIP_PNG, &png_blip)?;

    let mut cfb = CfbBuilder::new();
    cfb.add_stream("PowerPoint Document", stream).map_err(|e| format!("add doc: {e:?}"))?;
    cfb.add_stream("Current User", ppt_current_user(edit_off)?)
        .map_err(|e| format!("add user: {e:?}"))?;
    cfb.add_stream("Pictures", pictures).map_err(|e| format!("add pictures: {e:?}"))?;
    cfb.finish().map_err(|e| format!("cfb finish: {e:?}"))
}

// ---- PPTX / ODP / VSDX builders --------------------------------------------------------------

fn emu(pt: i64) -> i64 {
    pt * 12_700
}

fn pptx_shape(id: u32, x: i64, y: i64, w: i64, h: i64, sp_pr_extra: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="s{id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{sp_pr_extra}</p:spPr></p:sp>"#,
        emu(x),
        emu(y),
        emu(w),
        emu(h)
    )
}

fn build_synthetic_pptx(shapes_xml: &str) -> Vec<u8> {
    let pres = format!(
        r#"<p:presentation {P_NS}><p:sldIdLst><p:sldId id="256" r:id="rId11"/></p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/></p:presentation>"#
    );
    let pres_rels = rels(&[
        ("rId11", "slide", "slides/slide1.xml"),
        ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
    ]);
    let slide = format!(
        r#"<p:sld {P_NS}><p:cSld><p:spTree>{GROUP_HEAD}{shapes_xml}</p:spTree></p:cSld></p:sld>"#
    );
    let slide_rels = rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]);
    let layout = format!(
        r#"<p:sldLayout {P_NS}><p:cSld><p:spTree>{GROUP_HEAD}</p:spTree></p:cSld></p:sldLayout>"#
    );
    let layout_rels = rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]);
    let clr_map = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;
    let master = format!(
        r#"<p:sldMaster {P_NS}><p:cSld><p:spTree>{GROUP_HEAD}</p:spTree></p:cSld>{clr_map}</p:sldMaster>"#
    );
    let master_rels = rels(&[
        ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
        ("rId2", "theme", "../theme/theme1.xml"),
    ]);
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="T"><a:themeElements><a:clrScheme name="C"><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2><a:accent1><a:srgbClr val="0B6B63"/></a:accent1><a:accent2><a:srgbClr val="4FD1C5"/></a:accent2><a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4><a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme></a:themeElements></a:theme>"#;
    opc(
        ("ppt/presentation.xml", PPTX_CT),
        &[
            ("ppt/presentation.xml", pres.as_str()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_str()),
            ("ppt/slides/slide1.xml", slide.as_str()),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels.as_str()),
            ("ppt/slideLayouts/slideLayout1.xml", layout.as_str()),
            ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", layout_rels.as_str()),
            ("ppt/slideMasters/slideMaster1.xml", master.as_str()),
            ("ppt/slideMasters/_rels/slideMaster1.xml.rels", master_rels.as_str()),
            ("ppt/theme/theme1.xml", theme),
        ],
    )
}

fn build_synthetic_odp() -> Vec<u8> {
    let manifest = r#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.presentation"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/></manifest:manifest>"#;
    let styles = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {ODF_NS} office:version="1.2"><office:styles><draw:gradient draw:name="TealGrad" draw:style="linear" draw:start-color="#0b6b63" draw:end-color="#4fd1c5" draw:angle="450" draw:border="0%"/><draw:stroke-dash draw:name="WaveDash" draw:style="rect" draw:dots1="1" draw:dots1-length="0.2cm" draw:distance="0.15cm"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"##
    );
    let content = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><office:document-content {ODF_NS} office:version="1.2"><office:automatic-styles><style:style style:name="gradBox" style:family="graphic"><style:graphic-properties draw:fill="gradient" draw:fill-gradient-name="TealGrad" draw:stroke="none"/></style:style><style:style style:name="dashBox" style:family="graphic"><style:graphic-properties draw:fill="none" draw:stroke="dash" draw:stroke-dash="WaveDash" svg:stroke-color="#1b1f24" svg:stroke-width="0.08cm"/></style:style></office:automatic-styles><office:body><office:presentation><draw:page draw:name="Slide1" draw:master-page-name="Default"><draw:rect draw:style-name="gradBox" svg:x="2cm" svg:y="2cm" svg:width="10cm" svg:height="6cm"/><draw:rect draw:style-name="dashBox" svg:x="14cm" svg:y="2cm" svg:width="10cm" svg:height="6cm"/></draw:page></office:presentation></office:body></office:document-content>"##
    );
    zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.presentation"),
        ("META-INF/manifest.xml", manifest.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("content.xml", content.as_bytes()),
    ])
}

fn build_synthetic_vsdx_dashed() -> Vec<u8> {
    let shape = r##"<Shape ID="1" Type="Shape"><Cell N="PinX" V="3"/><Cell N="PinY" V="4"/><Cell N="Width" V="2"/><Cell N="Height" V="1"/><Cell N="LocPinX" V="1"/><Cell N="LocPinY" V="0.5"/><Cell N="LinePattern" V="2"/><Cell N="LineWeight" V="0.02"/><Cell N="LineColor" V="#0b6b63"/><Cell N="FillPattern" V="0"/><Section N="Geometry" IX="0"><Row T="MoveTo" IX="1"><Cell N="X" V="0"/><Cell N="Y" V="0"/></Row><Row T="LineTo" IX="2"><Cell N="X" V="2"/><Cell N="Y" V="0"/></Row><Row T="LineTo" IX="3"><Cell N="X" V="2"/><Cell N="Y" V="1"/></Row><Row T="LineTo" IX="4"><Cell N="X" V="0"/><Cell N="Y" V="1"/></Row><Row T="LineTo" IX="5"><Cell N="X" V="0"/><Cell N="Y" V="0"/></Row></Section></Shape>"##;
    let doc = format!(r#"<VisioDocument {VSDX_NS}/>"#);
    let doc_rels = rels(&[("rId1", "pages", "pages/pages.xml")]);
    let pages = format!(
        r#"<Pages {VSDX_NS}><Page ID="1" Name="P1" NameU="P1"><PageSheet><Cell N="PageWidth" V="8.5"/><Cell N="PageHeight" V="11"/></PageSheet><Rel r:id="rId1"/></Page></Pages>"#
    );
    let pages_rels = rels(&[("rId1", "page", "page1.xml")]);
    let page1 =
        format!(r#"<PageContents {VSDX_NS}><Shapes>{shape}</Shapes><Connects/></PageContents>"#);
    opc(
        ("visio/document.xml", VSDX_CT),
        &[
            ("visio/document.xml", doc.as_str()),
            ("visio/_rels/document.xml.rels", doc_rels.as_str()),
            ("visio/pages/pages.xml", pages.as_str()),
            ("visio/pages/_rels/pages.xml.rels", pages_rels.as_str()),
            ("visio/pages/page1.xml", page1.as_str()),
        ],
    )
}

fn build_synthetic_access_db() -> Vec<u8> {
    let mut tdb = TestDb::new(1);
    let pk = |name: &str| IndexSpec {
        name: name.to_owned(),
        columns: vec![(0, true)],
        kind: 1,
        unique: true,
    };
    tdb.add_table(
        "Customers",
        0,
        &[ColSpec::new("id", t::LONG), ColSpec::new("name", t::TEXT)],
        &[vec![int(1), text("Alice")]],
        &[pk("PrimaryKey")],
    );
    tdb.add_table(
        "Products",
        0,
        &[ColSpec::new("id", t::LONG), ColSpec::new("sku", t::TEXT)],
        &[vec![int(10), text("A-1")]],
        &[pk("PrimaryKey")],
    );
    tdb.add_table(
        "Orders",
        0,
        &[
            ColSpec::new("id", t::LONG),
            ColSpec::new("customer_id", t::LONG),
            ColSpec::new("product_id", t::LONG),
        ],
        &[vec![int(100), int(1), int(10)]],
        &[pk("PrimaryKey")],
    );
    let rel_cols = [
        ColSpec::new("ccolumn", t::LONG),
        ColSpec::new("grbit", t::LONG),
        ColSpec::new("icolumn", t::LONG),
        ColSpec::new("szColumn", t::TEXT),
        ColSpec::new("szObject", t::TEXT),
        ColSpec::new("szReferencedColumn", t::TEXT),
        ColSpec::new("szReferencedObject", t::TEXT),
        ColSpec::new("szRelationship", t::TEXT),
    ];
    let rel = |col: &str, ref_tbl: &str, name: &str| {
        vec![
            int(1),
            int(0),
            int(0),
            text(col),
            text("Orders"),
            text("id"),
            text(ref_tbl),
            text(name),
        ]
    };
    tdb.add_table(
        "MSysRelationships",
        SYSTEM_FLAG,
        &rel_cols,
        &[
            rel("customer_id", "Customers", "CustomersOrders"),
            rel("product_id", "Products", "ProductsOrders"),
        ],
        &[],
    );
    tdb.finish()
}

fn rect_bounds(ops: &[f32]) -> Option<(f32, f32, f32, f32)> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut i = 0usize;
    let mut pts = 0usize;
    let mut add = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
        pts += 1;
    };
    while let Some(&code) = ops.get(i) {
        if code == op::MOVE || code == op::LINE {
            let (Some(&x), Some(&y)) = (ops.get(i + 1), ops.get(i + 2)) else {
                return None;
            };
            add(x, y);
            i += 3;
        } else if code == op::CURVE {
            let (Some(&x), Some(&y)) = (ops.get(i + 5), ops.get(i + 6)) else {
                return None;
            };
            add(x, y);
            i += 7;
        } else if code == op::CLOSE {
            i += 1;
        } else {
            return None;
        }
    }
    (pts >= 4 && min_x.is_finite() && max_x > min_x && max_y > min_y).then_some((
        min_x,
        min_y,
        max_x - min_x,
        max_y - min_y,
    ))
}

// ---- Wave 10 tests ---------------------------------------------------------------------------

#[test]
fn ppt_legacy_escher_vector_slide_renders_shapes_text_and_blip_id() -> Result<(), String> {
    let data = build_synthetic_ppt()?;
    let page = render_page(&data, 0, &PreviewPolicy::default())
        .map_err(|e| format!("ppt render_page failed: {e}"))?;
    verify_page_invariants(&page)?;
    if (page.width - 720.0).abs() > BOUNDS_TOL || (page.height - 540.0).abs() > BOUNDS_TOL {
        return Err(format!("unexpected ppt slide size: {}x{}", page.width, page.height));
    }
    let has_vector =
        page.prims.iter().any(|p| matches!(p, Prim::Path { .. } | Prim::PathEx { .. }));
    if !has_vector {
        return Err("expected at least one vector path from Escher rectangle".to_owned());
    }
    let has_text = page
        .prims
        .iter()
        .any(|p| matches!(p, Prim::Text { text, .. } if text.contains("LegacySlide")));
    if !has_text {
        return Err("expected Prim::Text containing 'LegacySlide'".to_owned());
    }
    let has_blip = page.prims.iter().any(|p| matches!(p, Prim::Image { id: 1, .. }));
    if !has_blip {
        return Err("expected Prim::Image with id == 1".to_owned());
    }
    Ok(())
}

#[test]
fn pptx_gradients_and_dashed_strokes_emit_path_ex() -> Result<(), String> {
    let grad = pptx_shape(
        2,
        40,
        40,
        240,
        120,
        r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="0B6B63"/></a:gs><a:gs pos="100000"><a:srgbClr val="4FD1C5"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="1"/></a:gradFill><a:ln><a:noFill/></a:ln>"#,
    );
    let dashed = pptx_shape(
        3,
        320,
        40,
        240,
        120,
        r#"<a:noFill/><a:ln w="25400"><a:solidFill><a:srgbClr val="1B1F24"/></a:solidFill><a:prstDash val="dash"/></a:ln>"#,
    );
    let data = build_synthetic_pptx(&format!("{grad}{dashed}"));
    let page = render_page(&data, 0, &PreviewPolicy::default())
        .map_err(|e| format!("pptx render_page failed: {e}"))?;
    verify_page_invariants(&page)?;
    if !has_gradient(&page) {
        return Err("expected Prim::PathEx with gradient for PPTX <a:gradFill>".to_owned());
    }
    if !has_positive_dash(&page) {
        return Err("expected Prim::PathEx with positive dash for PPTX <a:prstDash>".to_owned());
    }
    Ok(())
}

#[test]
fn odp_gradients_and_dashed_strokes_emit_path_ex() -> Result<(), String> {
    let data = build_synthetic_odp();
    let page = render_page(&data, 0, &PreviewPolicy::default())
        .map_err(|e| format!("odp render_page failed: {e}"))?;
    verify_page_invariants(&page)?;
    if !has_gradient(&page) {
        return Err("expected Prim::PathEx with gradient for ODP <draw:gradient>".to_owned());
    }
    if !has_positive_dash(&page) {
        return Err(
            "expected Prim::PathEx with positive dash for ODP <draw:stroke-dash>".to_owned()
        );
    }
    Ok(())
}

#[test]
fn visio_dashed_line_pattern_emits_path_ex() -> Result<(), String> {
    let data = build_synthetic_vsdx_dashed();
    let page = render_page(&data, 0, &PreviewPolicy::default())
        .map_err(|e| format!("vsdx render_page failed: {e}"))?;
    verify_page_invariants(&page)?;
    if (page.width - 612.0).abs() > BOUNDS_TOL || (page.height - 792.0).abs() > BOUNDS_TOL {
        return Err(format!("unexpected vsdx page size: {}x{}", page.width, page.height));
    }
    if !has_positive_dash(&page) {
        return Err("expected Prim::PathEx with positive dash for Visio LinePattern=2".to_owned());
    }
    Ok(())
}

#[test]
fn access_er_diagram_renders_non_overlapping_cards() -> Result<(), String> {
    let data = build_synthetic_access_db();
    let page = render_page(&data, 0, &PreviewPolicy::default())
        .map_err(|e| format!("access render_page failed: {e}"))?;
    verify_page_invariants(&page)?;

    let wanted = ["Customers", "Orders", "Products"];
    let mut cards: Vec<(String, f32, f32, f32, f32)> = Vec::new();
    for prim in &page.prims {
        let ops = match prim {
            Prim::Path { ops, fill, stroke, .. }
                if (*fill != 0 && *stroke != 0) || *fill == 0xFFF7_F9FA =>
            {
                ops
            }
            Prim::PathEx { ops, fill, stroke, gradient, .. }
                if (*fill != 0 || gradient.is_some()) && *stroke != 0 =>
            {
                ops
            }
            _ => continue,
        };
        let Some((x, y, w, h)) = rect_bounds(ops) else {
            continue;
        };
        if w < 40.0 || h < 28.0 {
            continue;
        }
        if x < -BOUNDS_TOL
            || y < -BOUNDS_TOL
            || x + w > page.width + BOUNDS_TOL
            || y + h > page.height + BOUNDS_TOL
        {
            return Err(format!(
                "card out of bounds: ({x}, {y}, {w}x{h}) in {}x{}",
                page.width, page.height
            ));
        }
        let title = page.prims.iter().find_map(|tp| match tp {
            Prim::Text { text, x: tx, y: ty, .. }
                if wanted.contains(&text.as_str())
                    && *tx > x
                    && *tx < x + w
                    && *ty > y
                    && *ty < y + 28.0 =>
            {
                Some(text.clone())
            }
            _ => None,
        });
        if let Some(name) = title
            && !cards.iter().any(|c| c.0 == name)
        {
            cards.push((name, x, y, w, h));
        }
    }
    if cards.len() != wanted.len() {
        return Err(format!(
            "expected {} table cards, found {}: {cards:?}",
            wanted.len(),
            cards.len()
        ));
    }
    check_card_non_overlap(&cards)
}
