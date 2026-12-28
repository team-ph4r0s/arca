// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Security regression tests for ODF inline active content, ODF namespace-alias
//! sanitization, Access non-`AutoExec` macros / `MSysAccessStorage`, and EXIF/GPS
//! scrubbing in sterile OOXML and ODF copies.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration tests")]

use arca_container::InflateBudget;
use arca_container::jet::database_with_objects;
use arca_container::zip::writer::{Compression, ZipWriter};
use arca_container::zip::{ZipArchive, ZipLimits};
use arca_image::{Limits, inspect};
use arca_xray::sanitize::{SanitizeOptions, sanitize};
use arca_xray::{FileFormat, ScanPolicy, ThreatKind, Verdict, scan_default};

const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const CT_DOCX: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const ODT_MIME: &[u8] = b"application/vnd.oasis.opendocument.text";

/// An IFD entry for the synthetic TIFF block inside an EXIF APP1 segment.
struct IfdEntry(u16, u16, u32, Vec<u8>);

fn ifd_ascii(tag: u16, value: &str) -> IfdEntry {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    IfdEntry(tag, 2, u32::try_from(bytes.len()).expect("len fits u32"), bytes)
}

fn ifd_rationals(tag: u16, values: &[(u32, u32)]) -> IfdEntry {
    let mut bytes = Vec::with_capacity(values.len().saturating_mul(8));
    for (num, den) in values {
        bytes.extend_from_slice(&num.to_le_bytes());
        bytes.extend_from_slice(&den.to_le_bytes());
    }
    IfdEntry(tag, 5, u32::try_from(values.len()).expect("len fits u32"), bytes)
}

fn put_bytes(buf: &mut [u8], offset: usize, src: &[u8]) {
    if let Some(dst) = buf.get_mut(offset..offset.saturating_add(src.len())) {
        dst.copy_from_slice(src);
    }
}

fn write_ifd(tiff: &mut Vec<u8>, entries: Vec<IfdEntry>, ptr_tag: Option<u16>) -> Option<usize> {
    let count = entries.len().saturating_add(usize::from(ptr_tag.is_some()));
    tiff.extend_from_slice(&u16::try_from(count).expect("count fits u16").to_le_bytes());
    let table = tiff.len();
    tiff.resize(table.saturating_add(count.saturating_mul(12)).saturating_add(4), 0);
    let data_base = tiff.len();
    let mut data = Vec::new();
    let mut at = table;
    for IfdEntry(tag, typ, cnt, bytes) in entries {
        put_bytes(tiff, at, &tag.to_le_bytes());
        put_bytes(tiff, at + 2, &typ.to_le_bytes());
        put_bytes(tiff, at + 4, &cnt.to_le_bytes());
        if bytes.len() <= 4 {
            put_bytes(tiff, at + 8, &bytes);
        } else {
            let off = u32::try_from(data_base.saturating_add(data.len())).expect("off fits u32");
            put_bytes(tiff, at + 8, &off.to_le_bytes());
            data.extend_from_slice(&bytes);
            if data.len() % 2 == 1 {
                data.push(0);
            }
        }
        at = at.saturating_add(12);
    }
    let fixup = ptr_tag.map(|tag| {
        put_bytes(tiff, at, &tag.to_le_bytes());
        put_bytes(tiff, at + 2, &4u16.to_le_bytes());
        put_bytes(tiff, at + 4, &1u32.to_le_bytes());
        at + 8
    });
    tiff.extend_from_slice(&data);
    fixup
}

/// Minimal valid JPEG containing an EXIF APP1 segment with GPS coordinates.
fn gps_jpeg() -> Vec<u8> {
    let ifd0 = vec![ifd_ascii(0x010F, "ArcaCam")];
    let gps = vec![
        ifd_ascii(1, "N"),
        ifd_rationals(2, &[(55, 1), (45, 1), (30, 1)]),
        ifd_ascii(3, "E"),
        ifd_rationals(4, &[(37, 1), (37, 1), (0, 1)]),
    ];

    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    let gps_fixup = write_ifd(&mut tiff, ifd0, Some(0x8825)).expect("gps pointer slot");
    let gps_offset = u32::try_from(tiff.len()).expect("gps offset fits u32");
    let _ = write_ifd(&mut tiff, gps, None);
    put_bytes(&mut tiff, gps_fixup, &gps_offset.to_le_bytes());

    let mut exif_body = b"Exif\0\0".to_vec();
    exif_body.extend_from_slice(&tiff);

    let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE1];
    jpg.extend_from_slice(
        &u16::try_from(exif_body.len().saturating_add(2)).expect("segment fits u16").to_be_bytes(),
    );
    jpg.extend_from_slice(&exif_body);
    // SOF0: 8-bit, 8x8, one component.
    jpg.extend_from_slice(&[
        0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x08, 0x00, 0x08, 0x01, 0x01, 0x11, 0x00,
    ]);
    // SOS + minimal entropy-coded bytes + EOI.
    jpg.extend_from_slice(&[
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x12, 0x34, 0xFF, 0xD9,
    ]);
    jpg
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn read_zip_member(archive: &[u8], name: &str) -> Vec<u8> {
    let zip = ZipArchive::parse(archive, ZipLimits::default()).expect("valid zip");
    let mut budget = InflateBudget::new(64 << 20, 1000, 16 << 20);
    zip.read_by_name(name, &mut budget).expect("read ok").expect("member exists")
}

fn build_odt(content_xml: &str, extra_parts: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut manifest = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>"#,
    );
    for (path, media_type, _) in extra_parts {
        manifest.push_str(&format!(
            r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{media_type}"/>"#
        ));
    }
    manifest.push_str("</manifest:manifest>");

    let meta_xml = r#"<?xml version="1.0" encoding="UTF-8"?><office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" office:version="1.2"><office:meta><meta:initial-creator>Test Author</meta:initial-creator></office:meta></office:document-meta>"#;

    let mut w = ZipWriter::new();
    w.add("mimetype", ODT_MIME, Compression::Stored).expect("add mimetype");
    w.add("META-INF/manifest.xml", manifest.as_bytes(), Compression::Deflated)
        .expect("add manifest");
    w.add("meta.xml", meta_xml.as_bytes(), Compression::Deflated).expect("add meta");
    w.add("content.xml", content_xml.as_bytes(), Compression::Deflated).expect("add content");
    for (path, _, data) in extra_parts {
        w.add(path, data, Compression::Deflated).expect("add extra part");
    }
    w.finish().expect("finish odt")
}

fn build_docx_with_jpeg(jpeg_bytes: &[u8]) -> Vec<u8> {
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="jpg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="{CT_DOCX}"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#
    );
    let root_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R_NS}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="{R_NS}/extended-properties" Target="docProps/app.xml"/></Relationships>"#
    );
    let doc_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R_NS}/settings" Target="settings.xml"/><Relationship Id="rId2" Type="{R_NS}/image" Target="media/image1.jpg"/></Relationships>"#
    );
    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}"><w:body><w:p><w:r><w:t>Image test</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#
    );
    let settings_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W_NS}" xmlns:r="{R_NS}"><w:zoom w:percent="100"/></w:settings>"#
    );
    let core_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>Test Author</dc:creator></cp:coreProperties>"#;
    let app_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Arca Test</Application></Properties>"#;

    let mut w = ZipWriter::new();
    w.add("[Content_Types].xml", content_types.as_bytes(), Compression::Deflated)
        .expect("add content types");
    w.add("_rels/.rels", root_rels.as_bytes(), Compression::Deflated).expect("add root rels");
    w.add("word/document.xml", document_xml.as_bytes(), Compression::Deflated)
        .expect("add document");
    w.add("word/_rels/document.xml.rels", doc_rels.as_bytes(), Compression::Deflated)
        .expect("add doc rels");
    w.add("word/settings.xml", settings_xml.as_bytes(), Compression::Deflated)
        .expect("add settings");
    w.add("word/media/image1.jpg", jpeg_bytes, Compression::Deflated).expect("add jpeg");
    w.add("docProps/core.xml", core_xml.as_bytes(), Compression::Deflated).expect("add core");
    w.add("docProps/app.xml", app_xml.as_bytes(), Compression::Deflated).expect("add app");
    w.finish().expect("finish docx")
}

#[test]
fn odf_inline_office_scripts_and_draw_plugin_not_clean() {
    let content = r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:script="urn:oasis:names:tc:opendocument:xmlns:script:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><office:scripts><office:script script:language="ooo:Basic">Sub Main()
End Sub</office:script></office:scripts><office:body><office:text><text:p>Hello</text:p><draw:frame><draw:plugin draw:name="embedded-plugin"/></draw:frame></office:text></office:body></office:document-content>"#;
    let odt = build_odt(content, &[]);
    let report = scan_default(&odt);
    assert_eq!(report.format, FileFormat::Odt);
    assert_ne!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    assert_eq!(report.verdict, Verdict::ActiveContentNeutralized, "{:#?}", report.findings);
}

#[test]
fn odf_custom_xml_prefix_sanitized() {
    let content = r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:x="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><o:scripts><o:script/></o:scripts><office:body><office:text><text:p>Safe body</text:p><x:annotation><text:p>secret note</text:p></x:annotation><d:object/></office:text></office:body></office:document-content>"#;
    let odt = build_odt(content, &[]);
    let sterile =
        sanitize(&odt, &ScanPolicy::default(), &SanitizeOptions::default()).expect("sanitize odt");
    let cleaned_bytes = read_zip_member(&sterile.bytes, "content.xml");
    let cleaned = String::from_utf8_lossy(&cleaned_bytes);
    assert!(cleaned.contains("Safe body"), "document text must survive: {cleaned}");
    assert!(!cleaned.contains("secret note"), "x:annotation must be stripped: {cleaned}");
    assert!(!cleaned.contains("d:object"), "d:object must be stripped: {cleaned}");
    assert!(!cleaned.contains("o:scripts"), "o:scripts must be stripped: {cleaned}");
}

#[test]
fn access_non_autoexec_macro_not_clean() {
    // Non-AutoExec macro object (kind == -32766) must not yield Clean.
    let macro_db = database_with_objects(1, &[(-32766, "HelperMacro")]);
    let macro_report = scan_default(&macro_db);
    assert_eq!(macro_report.format, FileFormat::AccessJet4);
    assert_ne!(macro_report.verdict, Verdict::Clean, "{:#?}", macro_report.findings);

    // MSysAccessStorage holds embedded forms/reports/macros/modules.
    let storage_db = database_with_objects(1, &[(1, "MSysAccessStorage")]);
    let storage_report = scan_default(&storage_db);
    assert_eq!(storage_report.format, FileFormat::AccessJet4);
    assert_ne!(storage_report.verdict, Verdict::Clean, "{:#?}", storage_report.findings);
}

#[test]
fn sterile_docx_with_gps_jpeg_scrubs_exif() {
    let jpeg = gps_jpeg();
    let before_facts = inspect(&jpeg, &Limits::default()).expect("inspect input jpeg");
    assert!(before_facts.exif.as_ref().is_some_and(|e| e.gps), "input jpeg must contain GPS");

    let docx = build_docx_with_jpeg(&jpeg);
    let before_report = scan_default(&docx);
    assert_eq!(before_report.format, FileFormat::Docx);
    assert!(before_report.has(ThreatKind::ImageGpsLocation), "{:#?}", before_report.findings);

    let opts = SanitizeOptions { strip_metadata: true, ..SanitizeOptions::default() };
    let sterile = sanitize(&docx, &ScanPolicy::default(), &opts).expect("sanitize docx");
    let cleaned_jpeg = read_zip_member(&sterile.bytes, "word/media/image1.jpg");
    assert!(!contains_subslice(&cleaned_jpeg, b"Exif\0\0"), "EXIF APP1 marker survived in DOCX");

    let after_facts = inspect(&cleaned_jpeg, &Limits::default()).expect("inspect cleaned jpeg");
    assert!(after_facts.exif.is_none_or(|e| !e.gps), "GPS metadata survived in DOCX image");
    assert!(
        !sterile.verification.has(ThreatKind::ImageGpsLocation),
        "{:#?}",
        sterile.verification.findings
    );
}

#[test]
fn sterile_odf_with_gps_jpeg_scrubs_exif() {
    let jpeg = gps_jpeg();
    let before_facts = inspect(&jpeg, &Limits::default()).expect("inspect input jpeg");
    assert!(before_facts.exif.as_ref().is_some_and(|e| e.gps), "input jpeg must contain GPS");

    let content = r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><office:body><office:text><text:p><draw:frame><draw:image xlink:href="Pictures/photo.jpg"/></draw:frame></text:p></office:text></office:body></office:document-content>"#;
    let odt = build_odt(content, &[("Pictures/photo.jpg", "image/jpeg", &jpeg)]);
    let before_report = scan_default(&odt);
    assert_eq!(before_report.format, FileFormat::Odt);
    assert!(before_report.has(ThreatKind::ImageGpsLocation), "{:#?}", before_report.findings);

    let opts = SanitizeOptions { strip_metadata: true, ..SanitizeOptions::default() };
    let sterile = sanitize(&odt, &ScanPolicy::default(), &opts).expect("sanitize odt");
    let cleaned_jpeg = read_zip_member(&sterile.bytes, "Pictures/photo.jpg");
    assert!(!contains_subslice(&cleaned_jpeg, b"Exif\0\0"), "EXIF APP1 marker survived in ODF");

    let after_facts = inspect(&cleaned_jpeg, &Limits::default()).expect("inspect cleaned jpeg");
    assert!(after_facts.exif.is_none_or(|e| !e.gps), "GPS metadata survived in ODF image");
    assert!(
        !sterile.verification.has(ThreatKind::ImageGpsLocation),
        "{:#?}",
        sterile.verification.findings
    );
}
