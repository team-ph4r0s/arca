//! Format identification (from content only) and dispatch to the extractors.

use arca_container::cfb::{CompoundFile, format_clsid};
use arca_container::zip::ZipArchive;
use arca_xray::format::{
    Magic, classify_text, odf_format_from_mimetype, opc_format_from_content_type, sniff,
};

use crate::model::{FileFormat, NoticeKind};
use crate::opc::Package;
use crate::sink::Sink;
use crate::{PreviewError, PreviewPolicy, plain};

/// CLSIDs of Windows Installer packages (never opened).
const MSI_CLSIDS: [&str; 3] = [
    "000C1084-0000-0000-C000-000000000046",
    "000C1082-0000-0000-C000-000000000046",
    "000C109A-0000-0000-C000-000000000046",
];

/// Cap on `mimetype` read during format detection.
const MAX_DETECT_MIMETYPE: u64 = 4 << 10;
/// Cap on `META-INF/manifest.xml` read during ODF fallback detection.
const MAX_DETECT_MANIFEST: u64 = 256 << 10;
/// Cap on `content.xml` read during ODF fallback detection.
const MAX_DETECT_CONTENT: u64 = 1 << 20;
/// Cap on bytes scanned inside `content.xml` during ODF fallback detection.
const MAX_CONTENT_SCAN: usize = 256 << 10;

/// An identified, opened document.
pub(crate) enum Doc<'a> {
    /// OPC package (Word, Excel, PowerPoint, Visio).
    Opc { pkg: Package<'a>, format: FileFormat },
    /// ODF package.
    Odf { pkg: Package<'a>, format: FileFormat },
    /// OLE2 compound file (legacy Office).
    Cfb { cf: CompoundFile<'a>, format: FileFormat },
    /// Rich Text Format bytes.
    Rtf(&'a [u8]),
    /// PDF bytes.
    Pdf(&'a [u8]),
    /// SVG vector image bytes.
    Svg(&'a [u8]),
    /// Raw RFC 5322 / MIME email bytes.
    Eml(&'a [u8]),
    /// A picture file.
    Picture { data: &'a [u8], format: FileFormat },
    /// Access database bytes.
    Access { data: &'a [u8], format: FileFormat },
    /// Decoded text; `legacy` is the code page assumed for old 8-bit text.
    Text { text: String, format: FileFormat, legacy: Option<u16> },
}

/// Identifies and opens `data`.
pub(crate) fn open<'a>(data: &'a [u8], policy: &PreviewPolicy) -> Result<Doc<'a>, PreviewError> {
    match sniff(data) {
        Magic::Empty => Err(PreviewError::Unsupported(FileFormat::Empty)),
        Magic::Executable(_) => Err(PreviewError::Unsupported(FileFormat::Executable)),
        Magic::Jet(format) => Ok(Doc::Access { data, format }),
        Magic::Unknown => Err(PreviewError::Unsupported(FileFormat::Unknown)),
        Magic::Zip => open_zip(data, policy),
        Magic::Ole2 => open_cfb(data, policy),
        Magic::Pdf => Ok(Doc::Pdf(data)),
        Magic::Image(format) => Ok(Doc::Picture { data, format }),
        Magic::Media => Err(PreviewError::Unsupported(FileFormat::MediaContainer)),
        Magic::Rtf => Ok(Doc::Rtf(data)),
        Magic::Text => {
            let plain::Decoded { text, legacy } = plain::decode(data).ok_or_else(|| {
                PreviewError::Malformed(
                    "text is not valid UTF-8/UTF-16 or legacy 8-bit text".into(),
                )
            })?;
            let format = classify_text(&text);
            match format {
                FileFormat::Html | FileFormat::FlatXml | FileFormat::MediaContainer => {
                    Err(PreviewError::Unsupported(format))
                }
                FileFormat::Svg => Ok(Doc::Svg(data)),
                FileFormat::Eml => Ok(Doc::Eml(data)),
                FileFormat::Smil | FileFormat::Vcard | FileFormat::Icalendar => {
                    Ok(Doc::Text { text, format, legacy })
                }
                _ => Ok(Doc::Text { text, format, legacy }),
            }
        }
    }
}

fn open_zip<'a>(data: &'a [u8], policy: &PreviewPolicy) -> Result<Doc<'a>, PreviewError> {
    let zip = ZipArchive::parse(data, policy.zip)
        .map_err(|e| PreviewError::Malformed(format!("archive: {e}")))?;
    let is_opc = zip.entry("[Content_Types].xml").is_some();
    let is_odf = zip.entry("mimetype").is_some();
    let has_odf_fallback =
        zip.entry("META-INF/manifest.xml").is_some() || zip.entry("content.xml").is_some();
    let mut pkg = Package::new(zip, policy, data.len())?;
    if is_opc {
        let format = match pkg.main_part()? {
            Some(part) => opc_format_from_content_type(pkg.content_type(&part)),
            None => FileFormat::OpcOther,
        };
        return Ok(Doc::Opc { pkg, format });
    }
    if is_odf {
        let mimetype = read_bounded(&mut pkg, "mimetype", MAX_DETECT_MIMETYPE)?.unwrap_or_default();
        let mimetype = String::from_utf8_lossy(&mimetype);
        let mut format = odf_format_from_mimetype(mimetype.trim().trim_start_matches('\u{feff}'));
        if format == FileFormat::OdfOther
            && let Some(detected) = detect_odf_fallback(&mut pkg)?
        {
            format = detected;
        }
        return Ok(Doc::Odf { pkg, format });
    }
    if has_odf_fallback && let Some(format) = detect_odf_fallback(&mut pkg)? {
        return Ok(Doc::Odf { pkg, format });
    }
    Err(PreviewError::Unsupported(FileFormat::Zip))
}

/// Reads a package member only if its declared uncompressed size is within `max_bytes`.
fn read_bounded(
    pkg: &mut Package<'_>,
    name: &str,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, PreviewError> {
    if !pkg.size_of(name).is_some_and(|n| n <= max_bytes) {
        return Ok(None);
    }
    pkg.read(name)
}

/// Fallback ODF format identification when `mimetype` is missing or unrecognized:
/// 1. `META-INF/manifest.xml`: entry with `manifest:full-path="/"` and its `manifest:media-type`.
/// 2. `content.xml`: root element or `<office:body>` child (`office:text`, `office:spreadsheet`,
///    `office:presentation`, `office:drawing`).
fn detect_odf_fallback(pkg: &mut Package<'_>) -> Result<Option<FileFormat>, PreviewError> {
    if let Some(manifest) = read_bounded(pkg, "META-INF/manifest.xml", MAX_DETECT_MANIFEST)?
        && let Some(format) = odf_format_from_manifest(&manifest)
    {
        return Ok(Some(format));
    }
    if let Some(content) = read_bounded(pkg, "content.xml", MAX_DETECT_CONTENT)? {
        let cap = content.len().min(MAX_CONTENT_SCAN);
        if let Some(format) = odf_format_from_content(content.get(..cap).unwrap_or(&[])) {
            return Ok(Some(format));
        }
    }
    Ok(None)
}

fn odf_format_from_media_type(mt: &str) -> Option<FileFormat> {
    let mt = mt.trim();
    for (prefix, fmt) in [
        ("application/vnd.oasis.opendocument.text", FileFormat::Odt),
        ("application/vnd.oasis.opendocument.spreadsheet", FileFormat::Ods),
        ("application/vnd.oasis.opendocument.presentation", FileFormat::Odp),
        ("application/vnd.oasis.opendocument.graphics", FileFormat::Odg),
    ] {
        if let Some(rest) = mt.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with('-') || rest.starts_with(';'))
        {
            return Some(fmt);
        }
    }
    None
}

fn odf_format_from_office_tag(name: &[u8]) -> Option<FileFormat> {
    match name {
        b"office:text" => Some(FileFormat::Odt),
        b"office:spreadsheet" => Some(FileFormat::Ods),
        b"office:presentation" => Some(FileFormat::Odp),
        b"office:drawing" => Some(FileFormat::Odg),
        _ => None,
    }
}

fn odf_format_from_manifest(bytes: &[u8]) -> Option<FileFormat> {
    let mut pos = 0;
    while let Some((name, attrs)) = next_xml_tag(bytes, &mut pos) {
        if name != b"manifest:file-entry" && name != b"file-entry" {
            continue;
        }
        let full_path =
            xml_attr(attrs, b"manifest:full-path").or_else(|| xml_attr(attrs, b"full-path"));
        if full_path != Some(b"/") {
            continue;
        }
        let media =
            xml_attr(attrs, b"manifest:media-type").or_else(|| xml_attr(attrs, b"media-type"))?;
        let media = core::str::from_utf8(media).ok()?;
        return odf_format_from_media_type(media);
    }
    None
}

fn odf_format_from_content(bytes: &[u8]) -> Option<FileFormat> {
    let mut pos = 0;
    let mut saw_root = false;
    let mut in_body = false;
    while let Some((name, _)) = next_xml_tag(bytes, &mut pos) {
        if !saw_root {
            saw_root = true;
            if let Some(fmt) = odf_format_from_office_tag(name) {
                return Some(fmt);
            }
            if name != b"office:document-content" && name != b"office:document" {
                return None;
            }
            continue;
        }
        if !in_body {
            if name == b"office:body" {
                in_body = true;
            }
            continue;
        }
        return odf_format_from_office_tag(name);
    }
    None
}

/// Advances past comments, processing instructions, declarations, and CDATA sections to return
/// the next start or empty-element tag as `(name, raw_attrs)`. Zero-allocation and bounded.
fn next_xml_tag<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<(&'a [u8], &'a [u8])> {
    while *pos < bytes.len() {
        let rel = bytes.get(*pos..)?.iter().position(|&b| b == b'<')?;
        let start = pos.saturating_add(rel);
        let after = start.saturating_add(1);
        let rest = bytes.get(after..)?;
        if rest.starts_with(b"!--") {
            let body = after.saturating_add(3);
            let end = find_subslice(bytes.get(body..)?, b"-->")?;
            *pos = body.saturating_add(end).saturating_add(3);
            continue;
        }
        if rest.starts_with(b"![CDATA[") {
            let body = after.saturating_add(8);
            let end = find_subslice(bytes.get(body..)?, b"]]>")?;
            *pos = body.saturating_add(end).saturating_add(3);
            continue;
        }
        if rest.starts_with(b"?") {
            let body = after.saturating_add(1);
            let end = find_subslice(bytes.get(body..)?, b"?>")?;
            *pos = body.saturating_add(end).saturating_add(2);
            continue;
        }
        if rest.starts_with(b"!") {
            if rest.starts_with(b"!DOCTYPE") || rest.starts_with(b"!doctype") {
                return None;
            }
            let end = find_tag_end(rest)?;
            *pos = after.saturating_add(end).saturating_add(1);
            continue;
        }
        if rest.starts_with(b"/") {
            let end = rest.iter().position(|&b| b == b'>')?;
            *pos = after.saturating_add(end).saturating_add(1);
            continue;
        }
        let end = find_tag_end(rest)?;
        let tag = rest.get(..end)?;
        *pos = after.saturating_add(end).saturating_add(1);
        let name_end =
            tag.iter().position(|&b| b.is_ascii_whitespace() || b == b'/').unwrap_or(tag.len());
        let name = tag.get(..name_end)?;
        let attrs = tag.get(name_end..).unwrap_or(&[]);
        return Some((name, attrs));
    }
    None
}

fn find_tag_end(bytes: &[u8]) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn xml_attr<'a>(attrs: &'a [u8], wanted: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0;
    while let Some(&b) = attrs.get(i) {
        if b.is_ascii_whitespace() || b == b'/' {
            i += 1;
            continue;
        }
        let name_start = i;
        while attrs.get(i).is_some_and(|&c| !c.is_ascii_whitespace() && c != b'=' && c != b'/') {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = attrs.get(name_start..i)?;
        while attrs.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if attrs.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while attrs.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let quote = match attrs.get(i).copied() {
            Some(q @ (b'"' | b'\'')) => {
                i += 1;
                q
            }
            _ => return None,
        };
        let val_start = i;
        let rel_end = attrs.get(val_start..)?.iter().position(|&c| c == quote)?;
        let val_end = val_start.saturating_add(rel_end);
        let val = attrs.get(val_start..val_end)?;
        i = val_end.saturating_add(1);
        if name == wanted {
            return Some(val);
        }
    }
    None
}

fn open_cfb<'a>(data: &'a [u8], policy: &PreviewPolicy) -> Result<Doc<'a>, PreviewError> {
    let cf = CompoundFile::parse(data, policy.cfb)
        .map_err(|e| PreviewError::Malformed(format!("compound file: {e}")))?;
    let root_clsid = cf.entries().first().map(|e| format_clsid(&e.clsid)).unwrap_or_default();
    let has = |name: &str| cf.find(name).is_some();
    let format = if MSI_CLSIDS.contains(&root_clsid.as_str()) {
        return Err(PreviewError::Unsupported(FileFormat::Msi));
    } else if has("EncryptedPackage") && has("EncryptionInfo") {
        return Err(PreviewError::Encrypted);
    } else if has("WordDocument") {
        FileFormat::Doc
    } else if has("Workbook") || has("Book") {
        FileFormat::Xls
    } else if has("PowerPoint Document") {
        FileFormat::Ppt
    } else if has("VisioDocument") {
        FileFormat::Vsd
    } else if cf.entries().iter().any(|e| e.name.starts_with("__substg1.0_")) {
        FileFormat::Msg
    } else {
        FileFormat::OleOther
    };
    Ok(Doc::Cfb { cf, format })
}

/// Runs the extractor for an opened document and returns its format.
pub(crate) fn extract(doc: Doc<'_>, sink: &mut Sink<'_>) -> Result<FileFormat, PreviewError> {
    match doc {
        Doc::Eml(data) => {
            crate::eml::extract(data, sink)?;
            Ok(FileFormat::Eml)
        }
        Doc::Text { text, format, legacy } => {
            if let Some(cp) = legacy {
                sink.note_detail(NoticeKind::BestEffort, format!("text-encoding=cp{cp}"));
            }
            plain::extract(sink, &text, format);
            Ok(format)
        }
        Doc::Opc { mut pkg, format } => {
            use FileFormat as F;
            match format {
                F::Docx | F::Docm | F::Dotx | F::Dotm => crate::docx::extract(&mut pkg, sink)?,
                F::Xlsx | F::Xlsm | F::Xltx | F::Xltm => crate::xlsx::extract(&mut pkg, sink)?,
                F::Pptx | F::Pptm | F::Ppsx | F::Ppsm | F::Potx | F::Potm => {
                    crate::pptx::extract(&mut pkg, sink)?;
                }
                F::Vsdx | F::Vsdm | F::VisioTemplateOrStencil => {
                    crate::vsdx::extract(&mut pkg, sink)?;
                }
                _ => return Err(PreviewError::Unsupported(format)),
            }
            for s in std::mem::take(&mut pkg.skipped) {
                sink.skipped(&s);
            }
            Ok(format)
        }
        Doc::Odf { mut pkg, format } => {
            crate::odf::extract(&mut pkg, sink, format)?;
            for s in std::mem::take(&mut pkg.skipped) {
                sink.skipped(&s);
            }
            Ok(format)
        }
        Doc::Cfb { cf, format } => {
            match format {
                FileFormat::Doc => crate::doc::extract(&cf, sink)?,
                FileFormat::Xls => crate::xls::extract(&cf, sink)?,
                FileFormat::Ppt => crate::ppt::extract(&cf, sink)?,
                FileFormat::Msg => crate::msg::extract(&cf, sink)?,
                FileFormat::Vsd => crate::vsd::extract(&cf, sink)?,
                _ => return Err(PreviewError::Unsupported(format)),
            }
            Ok(format)
        }
        Doc::Rtf(data) => {
            crate::rtf::extract(data, sink)?;
            Ok(FileFormat::Rtf)
        }
        Doc::Pdf(data) => {
            crate::pdf::extract(data, sink)?;
            Ok(FileFormat::Pdf)
        }
        Doc::Svg(data) => {
            crate::svg::extract(data, sink)?;
            Ok(FileFormat::Svg)
        }
        Doc::Picture { data, format } => {
            crate::picture::extract_file(data, format, sink)?;
            Ok(format)
        }
        Doc::Access { data, format } => {
            crate::access::extract(data, format, sink)?;
            Ok(format)
        }
    }
}

/// The format of `data`, as far as it can be told (for refusals).
pub(crate) fn format_of(data: &[u8], policy: &PreviewPolicy) -> FileFormat {
    match open(data, policy) {
        Ok(Doc::Opc { format, .. } | Doc::Odf { format, .. } | Doc::Cfb { format, .. }) => format,
        Ok(Doc::Rtf(_)) => FileFormat::Rtf,
        Ok(Doc::Pdf(_)) => FileFormat::Pdf,
        Ok(Doc::Svg(_)) => FileFormat::Svg,
        Ok(Doc::Eml(_)) => FileFormat::Eml,
        Ok(Doc::Access { format, .. } | Doc::Text { format, .. } | Doc::Picture { format, .. }) => {
            format
        }
        Err(PreviewError::Unsupported(f)) => f,
        Err(_) => FileFormat::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::zip;

    #[test]
    fn odf_fallback_detects_manifest_root_media_type() {
        let manifest = concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<!-- <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.graphics"/> -->"#,
            r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">"#,
            r#"<manifest:file-entry manifest:full-path="/content.xml" manifest:media-type="text/xml"/>"#,
            r#"<manifest:file-entry manifest:media-type='application/vnd.oasis.opendocument.spreadsheet-template' manifest:full-path='/'/>"#,
            r#"</manifest:manifest>"#,
        );
        let data = zip(&[("META-INF/manifest.xml", manifest.as_bytes())]);
        let doc = open(&data, &PreviewPolicy::default());
        assert!(matches!(doc, Ok(Doc::Odf { format: FileFormat::Ods, .. })));

        // Non-root entry alone must not match.
        let non_root = r#"<manifest:manifest><manifest:file-entry manifest:full-path="/sub/" manifest:media-type="application/vnd.oasis.opendocument.text"/></manifest:manifest>"#;
        let data = zip(&[("META-INF/manifest.xml", non_root.as_bytes())]);
        assert!(matches!(
            open(&data, &PreviewPolicy::default()),
            Err(PreviewError::Unsupported(FileFormat::Zip))
        ));
    }

    #[test]
    fn odf_fallback_detects_content_xml_and_unrecognized_mimetype() {
        for (body, expected) in [
            (
                r#"<?xml version="1.0"?><office:document-content><office:automatic-styles/><office:body><office:text/></office:body></office:document-content>"#,
                FileFormat::Odt,
            ),
            (
                r#"<office:document-content><office:body><office:presentation/></office:body></office:document-content>"#,
                FileFormat::Odp,
            ),
            (r#"<office:drawing/>"#, FileFormat::Odg),
        ] {
            let data = zip(&[("content.xml", body.as_bytes())]);
            let doc = open(&data, &PreviewPolicy::default());
            assert!(
                matches!(doc, Ok(Doc::Odf { format, .. }) if format == expected),
                "expected {expected:?} for {body}"
            );
        }

        // Unrecognized mimetype falls back to manifest.xml.
        let manifest = r#"<manifest:manifest><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/></manifest:manifest>"#;
        let data = zip(&[
            ("mimetype", b"application/octet-stream"),
            ("META-INF/manifest.xml", manifest.as_bytes()),
        ]);
        let doc = open(&data, &PreviewPolicy::default());
        assert!(matches!(doc, Ok(Doc::Odf { format: FileFormat::Odt, .. })));

        // Plain ZIP without ODF hints stays Unsupported(Zip).
        let plain = zip(&[("hello.txt", b"world")]);
        assert!(matches!(
            open(&plain, &PreviewPolicy::default()),
            Err(PreviewError::Unsupported(FileFormat::Zip))
        ));
    }
}
