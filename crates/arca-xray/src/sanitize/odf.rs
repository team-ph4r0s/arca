//! OpenDocument package rebuilding for the sanitizer (`.odt .ods .odp .odg`).
//!
//! An ODF package is a ZIP of XML parts. What goes:
//!
//! * macro libraries, scripts and dialogs (`Basic/`, `Scripts/`, `Dialogs/`), the user-interface
//!   configuration (`Configurations2/`), thumbnails, digital signatures (they would no longer
//!   match), embedded objects and their previews (`Object N/`, `ObjectReplacements/`) and any
//!   other member that is an OLE container or an executable;
//! * in the XML: `office:scripts`, event listeners, DDE links, plug-ins, applets, OLE frames,
//!   every reference that leaves the package or invokes a macro (hyperlinks keep their text),
//!   cell formulas that call out (the cached value stays), tracked changes (accepted),
//!   comments, and the fields that display who edited the document and when;
//! * metadata: everything under `office:meta`, and printer names in `settings.xml`.
//!
//! Everything else is copied byte for byte, the `mimetype` member stays first and uncompressed,
//! and the manifest is rewritten to match.

use std::borrow::Cow;
use std::collections::BTreeSet;

use arca_container::InflateBudget;
use arca_container::xml::rewrite::{Action, AttrAction, Context, rebuild_tag, rewrite};
use arca_container::xml::{self, XmlError, XmlLimits};
use arca_container::zip::ZipArchive;
use arca_container::zip::writer::{Compression, ZipWriter};
use quick_xml::events::{BytesStart, Event};

use super::{ActionKind, SanitizeAction, SanitizeError, SanitizeOptions};
use crate::format::{FileFormat, Magic, odf_format_from_mimetype, sniff};
use crate::{ScanPolicy, formulas, memfind_ci, url};

/// Upper bound on active XML namespace bindings tracked while rewriting one part.
const MAX_NS_BINDINGS: usize = 4_096;
/// Matches `formulas::MAX_FORMULA_CHARS` so oversized formulas are stripped instead of truncated.
const MAX_FORMULA_CHARS: usize = 8_192;
/// Matches the pipe scan cap in `formulas::assess`.
const MAX_FORMULA_PIPES: usize = 64;

/// Standard OpenDocument namespace URIs relevant to sanitization.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OdfNs {
    Office,
    Draw,
    Text,
    Table,
    XLink,
    Dc,
    Meta,
    Script,
    Form,
    Config,
    Manifest,
    /// Any other URI; still recorded to shadow outer bindings of the same prefix.
    Other,
}

fn classify_odf_ns(uri: &str) -> OdfNs {
    match uri {
        "urn:oasis:names:tc:opendocument:xmlns:office:1.0" => OdfNs::Office,
        "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" => OdfNs::Draw,
        "urn:oasis:names:tc:opendocument:xmlns:text:1.0" => OdfNs::Text,
        "urn:oasis:names:tc:opendocument:xmlns:table:1.0" => OdfNs::Table,
        "http://www.w3.org/1999/xlink" => OdfNs::XLink,
        "http://purl.org/dc/elements/1.1/" => OdfNs::Dc,
        "urn:oasis:names:tc:opendocument:xmlns:meta:1.0" => OdfNs::Meta,
        "urn:oasis:names:tc:opendocument:xmlns:script:1.0"
        | "http://openoffice.org/2000/script" => OdfNs::Script,
        "urn:oasis:names:tc:opendocument:xmlns:form:1.0" => OdfNs::Form,
        "urn:oasis:names:tc:opendocument:xmlns:config:1.0" => OdfNs::Config,
        "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" => OdfNs::Manifest,
        _ => OdfNs::Other,
    }
}

fn parse_xmlns(e: &BytesStart<'_>) -> Vec<(String, OdfNs)> {
    if !e.attributes_raw().contains("xmlns") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (k, v) in xml::attrs(e) {
        let prefix = if k == "xmlns" {
            ""
        } else if let Some(p) = k.strip_prefix("xmlns:") {
            p
        } else {
            continue;
        };
        out.push((prefix.to_owned(), classify_odf_ns(v.trim())));
    }
    out
}

fn resolve_ns(
    prefix: Option<&str>,
    ns_stack: &[Vec<(String, OdfNs)>],
    current: &[(String, OdfNs)],
) -> Option<OdfNs> {
    let key = prefix.unwrap_or("");
    for (p, ns) in current.iter().rev() {
        if p == key {
            return Some(*ns);
        }
    }
    for frame in ns_stack.iter().rev() {
        for (p, ns) in frame.iter().rev() {
            if p == key {
                return Some(*ns);
            }
        }
    }
    None
}

fn normalize_formula_ws(formula: &str) -> Cow<'_, str> {
    if formula.chars().any(|c| c.is_whitespace() && c != ' ') {
        Cow::Owned(formula.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect())
    } else {
        Cow::Borrowed(formula)
    }
}

fn formula_hits_limit(formula: &str) -> bool {
    formula.chars().nth(MAX_FORMULA_CHARS).is_some()
        || formula.bytes().filter(|&b| b == b'|').nth(MAX_FORMULA_PIPES).is_some()
}

fn is_script_url(value: &str) -> bool {
    let v: String = value
        .chars()
        .filter(|c| !c.is_ascii_control())
        .collect::<String>()
        .trim()
        .to_ascii_lowercase();
    v.starts_with("vnd.sun.star.script:")
        || v.starts_with("macro:")
        || v.starts_with("javascript:")
        || v.starts_with("vbscript:")
}

fn may_hold_script_url(e: &BytesStart<'_>) -> bool {
    let raw = e.attributes_raw().as_bytes();
    memfind_ci(raw, b"script:").is_some()
        || memfind_ci(raw, b"macro:").is_some()
        || memfind_ci(raw, b"&#").is_some()
}

fn format_qname(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(p) if !p.is_empty() => format!("{p}:{local}"),
        _ => local.to_owned(),
    }
}

fn err(e: impl core::fmt::Display) -> SanitizeError {
    SanitizeError::Rebuild(e.to_string())
}

/// Directories (and name prefixes) whose members never survive, with the reason.
const DROPPED_PREFIXES: &[(&str, &str)] = &[
    ("basic/", "macro library"),
    ("scripts/", "script"),
    ("dialogs/", "dialog"),
    ("configurations2/", "user-interface configuration"),
    ("thumbnails/", "thumbnail"),
    ("objectreplacements/", "object preview"),
    ("object ", "embedded object"),
    ("meta-inf/documentsignatures.xml", "digital signature"),
    ("meta-inf/macrosignatures.xml", "macro signature"),
];

/// Fields (`text:*`) that show who touched the document, when, or where it lives.
const META_FIELDS: &[&str] = &[
    "author-name",
    "author-initials",
    "initial-creator",
    "creator",
    "editing-cycles",
    "editing-duration",
    "creation-date",
    "creation-time",
    "modification-date",
    "modification-time",
    "print-date",
    "print-time",
    "printed-by",
    "file-name",
    "template-name",
    "user-defined",
    "sender-company",
    "sender-firstname",
    "sender-lastname",
    "sender-initials",
    "sender-street",
    "sender-country",
    "sender-postal-code",
    "sender-city",
    "sender-title",
    "sender-position",
    "sender-phone-private",
    "sender-phone-work",
    "sender-fax",
    "sender-email",
    "sender-state-or-province",
];

/// Which part is being rewritten.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// `content.xml`, `styles.xml`.
    Body,
    Meta,
    Settings,
    Manifest,
}

/// Why the member called `lname` (lower case) must go, judging by its name alone.
fn dropped_by_name(lname: &str) -> Option<&'static str> {
    let norm = lname.trim_start_matches("./");
    DROPPED_PREFIXES
        .iter()
        .find(|(p, _)| {
            norm.starts_with(p)
                || ((p.ends_with('/') || *p == "object ") && norm.contains(&format!("/{p}")))
        })
        .map(|(_, why)| *why)
}

/// `true` for a link that leaves the package or runs a macro.
fn bad_href(href: &str) -> bool {
    let h = href.trim();
    is_script_url(h)
        || url::leaves_package(h)
        || h.starts_with('/')
        || h.trim_start_matches("./").starts_with("../")
}

fn start_of<'a>(item: &'a xml::XmlItem<'_>) -> Option<(&'a BytesStart<'a>, bool)> {
    match &item.event {
        Event::Start(e) => Some((e, false)),
        Event::Empty(e) => Some((e, true)),
        _ => None,
    }
}

fn prefix_of(e: &BytesStart<'_>) -> Option<String> {
    let name: &str = e.name().into_inner();
    xml::split_qname(name).0.map(str::to_owned)
}

type Act<'a> = &'a mut dyn FnMut(ActionKind, &str);

struct ElemState<'a, 's> {
    part: Part,
    opts: &'a SanitizeOptions,
    ctx: &'a Context<'s>,
    removed: &'a BTreeSet<String>,
    ns_stack: &'a [Vec<(String, OdfNs)>],
    current_ns: &'a [(String, OdfNs)],
}

fn decide_element(e: &BytesStart<'_>, empty: bool, st: &ElemState<'_, '_>, act: Act<'_>) -> Action {
    let local = xml::local_name(e);
    let prefix = prefix_of(e);
    let prefix = prefix.as_deref();
    let ns = resolve_ns(prefix, st.ns_stack, st.current_ns);

    if st.part == Part::Manifest {
        if local == "file-entry" {
            let path = xml::attr(e, "full-path").unwrap_or_default();
            let lname = path.trim_start_matches("./").trim_end_matches('/').to_ascii_lowercase();
            let hit = st.removed.contains(&lname)
                || dropped_by_name(&lname).is_some()
                || dropped_by_name(&format!("{lname}/")).is_some();
            if hit {
                return Action::Drop;
            }
        }
        return Action::Keep;
    }

    // Scripts, DDE and active frames: always dropped by local name so rebound or unknown prefixes
    // cannot smuggle active elements past the sanitizer.
    match local {
        "scripts" | "script" | "event-listeners" | "event-listener" => {
            act(ActionKind::RemovedElement, &format_qname(prefix, local));
            return Action::Drop;
        }
        "dde-source"
        | "dde-link"
        | "dde-links"
        | "dde-connection"
        | "dde-connection-decl"
        | "dde-connection-decls" => {
            act(ActionKind::RemovedElement, &format!("DDE link ({local})"));
            return Action::Drop;
        }
        "plugin" | "applet" | "floating-frame" | "object-ole" => {
            act(ActionKind::RemovedElement, &format_qname(prefix, local));
            return Action::Drop;
        }
        "object" if ns == Some(OdfNs::Draw) || (ns.is_none() && prefix == Some("draw")) => {
            act(ActionKind::RemovedElement, "draw:object (embedded object)");
            return Action::Drop;
        }
        _ => {}
    }
    if st.opts.accept_revisions
        && (local == "tracked-changes"
            || ((ns == Some(OdfNs::Text) || (ns.is_none() && prefix == Some("text")))
                && matches!(local, "change" | "change-start" | "change-end")))
    {
        if local == "tracked-changes" {
            act(ActionKind::AcceptedRevisions, "tracked changes");
        }
        return Action::Drop;
    }
    if st.opts.remove_comments && matches!(local, "annotation" | "annotation-end") {
        if local == "annotation" {
            act(ActionKind::RemovedComments, &format_qname(prefix, local));
        }
        return Action::Drop;
    }
    if st.opts.strip_metadata
        && (ns == Some(OdfNs::Text) || (ns.is_none() && prefix == Some("text")))
        && META_FIELDS.contains(&local)
    {
        act(ActionKind::StrippedMetadata, &format!("field text:{local}"));
        return Action::Drop;
    }
    if st.part == Part::Meta && st.opts.strip_metadata && st.ctx.parent() == Some("meta") {
        act(ActionKind::StrippedMetadata, &format!("meta:{local}"));
        return Action::Drop;
    }
    if st.part == Part::Settings
        && st.opts.strip_metadata
        && local == "config-item"
        && matches!(
            xml::attr(e, "name").as_deref(),
            Some("PrinterName" | "PrinterSetup" | "PrinterPaperFromSetup")
        )
    {
        act(ActionKind::StrippedMetadata, "printer settings");
        return Action::Drop;
    }

    let raw_attrs = e.attributes_raw();
    let has_href = raw_attrs.contains("href");
    let has_formula = raw_attrs.contains("formula");
    let has_target_loc = raw_attrs.contains("target-location");
    let may_script = may_hold_script_url(e);
    if !(has_href || has_formula || has_target_loc || may_script) {
        return Action::Keep;
    }

    let attrs = xml::attrs(e);
    // Addresses: inspect every `href` attribute regardless of prefix; a link that leaves the
    // package or points to a dropped member is removed (a hyperlink keeps its text).
    if has_href {
        for (k, href) in &attrs {
            if xml::split_qname(k).1 != "href" {
                continue;
            }
            let target = href.trim().trim_start_matches("./").to_ascii_lowercase();
            let dropped_target = st.removed.contains(&target)
                || dropped_by_name(&target).is_some()
                || dropped_by_name(&format!("{target}/")).is_some();
            if bad_href(href) || dropped_target {
                act(ActionKind::RemovedExternalReference, &format!("{local} → {href}"));
                return if local == "a" { Action::Unwrap } else { Action::Drop };
            }
        }
    }

    // Attributes: dangerous or oversized formulas, button targets leaving the package, and any
    // script URL attribute.
    let mut drop_formula = false;
    if has_formula {
        for (k, raw) in &attrs {
            if xml::split_qname(k).1 != "formula" {
                continue;
            }
            let stripped = formulas::strip_odf_prefix(raw).trim();
            let f = normalize_formula_ws(stripped);
            let bad = formula_hits_limit(&f)
                || (formulas::may_contain_risk(&f)
                    && (!formulas::assess(&f).is_empty() || !formulas::url_uses(&f).is_empty()))
                || !formulas::odf_document_refs(&f).is_empty();
            if bad {
                drop_formula = true;
                act(ActionKind::RemovedFormula, &format!("={stripped}"));
            }
        }
    }
    let bad_target = has_target_loc
        && attrs.iter().any(|(k, v)| xml::split_qname(k).1 == "target-location" && bad_href(v));
    let has_script_attr = may_script
        && attrs.iter().any(|(k, v)| k != "xmlns" && !k.starts_with("xmlns:") && is_script_url(v));
    if drop_formula || bad_target || has_script_attr {
        if bad_target {
            act(ActionKind::RemovedExternalReference, &format!("{local} target location"));
        }
        if has_script_attr {
            act(ActionKind::RemovedElement, &format!("{local} script attribute"));
        }
        return Action::Replace(rebuild_tag(e, empty, |p, l, v| {
            let is_xmlns = p == Some("xmlns") || (p.is_none() && l == "xmlns");
            if (drop_formula && l == "formula")
                || (l == "target-location" && bad_href(v))
                || (has_script_attr && !is_xmlns && is_script_url(v))
            {
                AttrAction::Drop
            } else {
                AttrAction::Keep
            }
        }));
    }
    Action::Keep
}

fn xml_part(
    src: &str,
    part: Part,
    opts: &SanitizeOptions,
    limits: XmlLimits,
    removed: &BTreeSet<String>,
    act: Act<'_>,
) -> Result<String, SanitizeError> {
    let mut ns_stack: Vec<Vec<(String, OdfNs)>> = Vec::new();
    let mut ns_total: usize = 0;
    rewrite(src, limits, |item, ctx| {
        while ns_stack.len() > ctx.ancestors.len() {
            if let Some(popped) = ns_stack.pop() {
                ns_total = ns_total.saturating_sub(popped.len());
            }
        }
        let Some((e, empty)) = start_of(item) else {
            if let Event::PI(pi) = &item.event
                && pi.target().eq_ignore_ascii_case("xml-stylesheet")
            {
                act(ActionKind::RemovedExternalReference, "xml-stylesheet");
                return Ok(Action::Drop);
            }
            return Ok(Action::Keep);
        };
        let frame = parse_xmlns(e);
        if ns_total.saturating_add(frame.len()) > MAX_NS_BINDINGS {
            return Err(XmlError::TooManyAttributes(MAX_NS_BINDINGS));
        }
        let st = ElemState { part, opts, ctx, removed, ns_stack: &ns_stack, current_ns: &frame };
        let action = decide_element(e, empty, &st, act);
        if !empty && !matches!(action, Action::Drop) {
            ns_total = ns_total.saturating_add(frame.len());
            ns_stack.push(frame);
        }
        Ok(action)
    })
    .map_err(err)
}

/// Rebuilds an ODF package without anything active, remote or personal.
pub(super) fn rebuild(
    data: &[u8],
    policy: &ScanPolicy,
    opts: &SanitizeOptions,
    format: FileFormat,
) -> Result<(Vec<u8>, FileFormat, Vec<SanitizeAction>), SanitizeError> {
    let limits = policy.xml;
    let zip = ZipArchive::parse(data, policy.zip).map_err(err)?;
    let mut budget = InflateBudget::new(policy.inflate_budget, policy.aggregate_ratio, 16 << 20)
        .with_original_input(data.len() as u64);
    let mut members: Vec<(String, Vec<u8>)> = Vec::new();
    for e in zip.entries() {
        if e.is_dir() {
            continue;
        }
        let bytes = zip.read(e, &mut budget).map_err(err)?;
        members.push((e.name().to_owned(), bytes));
    }
    let mut actions: Vec<SanitizeAction> = Vec::new();
    let mut act = |kind: ActionKind, target: &str| {
        if actions.len() < 10_000 {
            actions.push(SanitizeAction {
                kind,
                target: arca_container::text::display_safe(target, 300),
            });
        }
    };

    let mimetype = members
        .iter()
        .find(|(n, _)| n == "mimetype")
        .map(|(_, b)| b.clone())
        .ok_or_else(|| err("missing mimetype member"))?;
    let new_format = odf_format_from_mimetype(&String::from_utf8_lossy(&mimetype));
    debug_assert!(new_format == format || format == FileFormat::OdfOther);

    // ---- 1. members that go ---------------------------------------------------------
    let mut removed: BTreeSet<String> = BTreeSet::new();
    for (name, bytes) in &members {
        let lname = name.to_ascii_lowercase();
        if lname == "mimetype" {
            continue;
        }
        let why = dropped_by_name(&lname).map(str::to_owned).or_else(|| {
            if arca_container::cfb::has_cfb_signature(bytes) {
                Some("embedded OLE object".to_owned())
            } else if let Magic::Executable(what) = sniff(bytes) {
                Some(format!("{what} stored inside the package"))
            } else {
                None
            }
        });
        if let Some(why) = why {
            act(ActionKind::RemovedPart, &format!("{name} ({why})"));
            removed.insert(lname.trim_start_matches("./").to_owned());
        }
    }
    // Also drop any member declared in a manifest with a script or basic media-type.
    for (name, bytes) in &members {
        let lname = name.to_ascii_lowercase();
        if removed.contains(&lname)
            || !(lname == "meta-inf/manifest.xml" || lname.ends_with("/meta-inf/manifest.xml"))
        {
            continue;
        }
        let decoded = xml::decode_xml_bytes(bytes, &limits).map_err(err)?;
        let src = xml::declare_utf8(&decoded);
        let mut r = xml::SecureXmlReader::new(&src, limits).map_err(err)?;
        while let Some(item) = r.next_item().map_err(err)? {
            let Some((e, _)) = start_of(&item) else { continue };
            match xml::local_name(e) {
                "encryption-data" => {
                    return Err(err("the document is encrypted and cannot be rebuilt"));
                }
                "file-entry" => {
                    let mt = xml::attr(e, "media-type").unwrap_or_default().to_ascii_lowercase();
                    if mt.contains("script") || mt.contains("basic") {
                        let path = xml::attr(e, "full-path").unwrap_or_default();
                        let pnorm = path
                            .trim_start_matches("./")
                            .trim_end_matches('/')
                            .to_ascii_lowercase();
                        if !pnorm.is_empty() && removed.insert(pnorm) {
                            act(ActionKind::RemovedPart, &format!("{path} (manifest {mt})"));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // ---- 2. rewrite and write -------------------------------------------------------
    let mut w = ZipWriter::new();
    w.add("mimetype", &mimetype, Compression::Stored).map_err(err)?;
    for (name, bytes) in &members {
        let lname = name.to_ascii_lowercase();
        let norm = lname.trim_start_matches("./");
        if lname == "mimetype" || removed.contains(&lname) || removed.contains(norm) {
            continue;
        }
        let part = if lname == "meta-inf/manifest.xml" || lname.ends_with("/meta-inf/manifest.xml")
        {
            Some(Part::Manifest)
        } else if lname == "meta.xml" || lname.ends_with("/meta.xml") {
            Some(Part::Meta)
        } else if lname == "settings.xml" || lname.ends_with("/settings.xml") {
            Some(Part::Settings)
        } else if lname.ends_with(".xml") || lname.ends_with(".rdf") {
            Some(Part::Body)
        } else {
            None
        };
        let out = match part {
            Some(part) => {
                let decoded = xml::decode_xml_bytes(bytes, &limits).map_err(err)?;
                // Written back as UTF-8: a UTF-16 declaration must not survive.
                let src = xml::declare_utf8(&decoded).into_owned();
                if part == Part::Manifest && src.contains("encryption-data") {
                    return Err(err("the document is encrypted and cannot be rebuilt"));
                }
                if part == Part::Meta && opts.strip_metadata {
                    act(ActionKind::StrippedMetadata, name);
                }
                xml_part(&src, part, opts, limits, &removed, &mut act)?.into_bytes()
            }
            None => {
                if opts.strip_metadata
                    && (norm.starts_with("pictures/") || arca_image::sniff(bytes).is_some())
                    && let Some(scrubbed) = super::opc::strip_image_metadata(bytes)
                {
                    act(ActionKind::StrippedMetadata, &format!("{name} (image metadata)"));
                    scrubbed
                } else {
                    bytes.clone()
                }
            }
        };
        w.add(name, &out, Compression::Deflated).map_err(err)?;
    }
    let bytes = w.finish().map_err(err)?;
    Ok((bytes, new_format, actions))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_odt(content: &str, extra: &[(&str, &str, &[u8])]) -> Result<Vec<u8>, SanitizeError> {
        let mut manifest = String::from(
            r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>"#,
        );
        for (path, mt, _) in extra {
            manifest.push_str(&format!(
                r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{mt}"/>"#
            ));
        }
        manifest.push_str("</manifest:manifest>");
        let mut w = ZipWriter::new();
        w.add("mimetype", b"application/vnd.oasis.opendocument.text", Compression::Stored)
            .map_err(err)?;
        w.add("META-INF/manifest.xml", manifest.as_bytes(), Compression::Deflated).map_err(err)?;
        w.add("content.xml", content.as_bytes(), Compression::Deflated).map_err(err)?;
        for (path, _, bytes) in extra {
            w.add(path, bytes, Compression::Deflated).map_err(err)?;
        }
        w.finish().map_err(err)
    }

    fn read_member(archive: &[u8], name: &str) -> Result<Option<String>, SanitizeError> {
        let zip = ZipArchive::parse(archive, ScanPolicy::default().zip).map_err(err)?;
        let mut budget = InflateBudget::new(16 << 20, 1000, 16 << 20);
        zip.read_by_name(name, &mut budget)
            .map_err(err)
            .map(|opt| opt.map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    #[test]
    fn namespace_stack_rebound_shadowed_and_extra_xml_sanitized() -> Result<(), SanitizeError> {
        let content = concat!(
            r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0""#,
            r#" xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0""#,
            r#" xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0""#,
            r#" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0""#,
            r#" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0""#,
            r#" xmlns:xlink="http://www.w3.org/1999/xlink">"#,
            r#"<o:scripts><o:script><![CDATA[Sub Main()]]></o:script></o:scripts>"#,
            r#"<office:body><office:text><text:p>ok</text:p>"#,
            r#"<o:annotation><text:p>note</text:p></o:annotation>"#,
            r#"<d:object/>"#,
            r#"<text:p xmlns:d="urn:example:safe"><d:object>kept</d:object></text:p>"#,
            r#"<text:a foo:href="ok" xlink:href="http://evil.example/">linktext</text:a>"#,
            r#"<text:a xlink:href="vnd.sun.star.&#9;script:Lib.Mod.Main">macrotext</text:a>"#,
            r#"<table:table-cell table:formula="of:=WEBSERVICE&#9;(&quot;http://evil.example/&quot;)"/>"#,
            r#"</office:text></office:body></office:document-content>"#,
        );
        let extra = r#"<?xml-stylesheet href="http://evil.example/s.xsl"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"><draw:plugin/><text:p>extra-ok</text:p></office:document-content>"#;
        let odt = test_odt(
            content,
            &[
                ("sub/extra.xml", "text/xml", extra.as_bytes()),
                ("payload.dat", "application/javascript-script", b"alert(1)"),
            ],
        )?;
        let (rebuilt, _, _) =
            rebuild(&odt, &ScanPolicy::default(), &SanitizeOptions::default(), FileFormat::Odt)?;
        let out_content = read_member(&rebuilt, "content.xml")?.unwrap_or_default();
        assert!(out_content.contains("ok"));
        assert!(!out_content.contains("o:scripts"));
        assert!(!out_content.contains("note"));
        assert!(out_content.contains("<d:object>kept</d:object>"));
        assert_eq!(out_content.matches("d:object").count(), 2);
        assert!(out_content.contains("linktext") && !out_content.contains("evil.example"));
        assert!(out_content.contains("macrotext") && !out_content.contains("vnd.sun.star"));
        assert!(!out_content.contains("WEBSERVICE"));

        let out_extra = read_member(&rebuilt, "sub/extra.xml")?.unwrap_or_default();
        assert!(out_extra.contains("extra-ok"));
        assert!(!out_extra.contains("draw:plugin"));
        assert!(!out_extra.contains("xml-stylesheet"));

        assert!(read_member(&rebuilt, "payload.dat")?.is_none());
        let out_manifest = read_member(&rebuilt, "META-INF/manifest.xml")?.unwrap_or_default();
        assert!(!out_manifest.contains("payload.dat"));
        Ok(())
    }

    #[test]
    fn oversized_formula_is_stripped() -> Result<(), SanitizeError> {
        let content = format!(
            r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"><table:table-cell table:formula="of:={}"/></office:document-content>"#,
            "A1+".repeat(3_000) + "1"
        );
        let odt = test_odt(&content, &[])?;
        let (rebuilt, _, _) =
            rebuild(&odt, &ScanPolicy::default(), &SanitizeOptions::default(), FileFormat::Odt)?;
        let out_content = read_member(&rebuilt, "content.xml")?.unwrap_or_default();
        assert!(!out_content.contains("table:formula"));
        Ok(())
    }

    #[test]
    fn embedded_picture_metadata_is_stripped() -> Result<(), SanitizeError> {
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x0A, b'E', b'x', b'i', b'f', 0x00, 0x00, b'X', b'Y',
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF,
            0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x12, 0x34, 0xFF, 0xD9, b'T',
        ];
        let content = r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"><office:body><office:text/></office:body></office:document-content>"#;
        let odt = test_odt(content, &[("Pictures/photo.jpg", "image/jpeg", &jpeg)])?;
        let opts = SanitizeOptions { strip_metadata: true, ..SanitizeOptions::default() };
        let (rebuilt, _, actions) = rebuild(&odt, &ScanPolicy::default(), &opts, FileFormat::Odt)?;
        let zip = ZipArchive::parse(&rebuilt, ScanPolicy::default().zip).map_err(err)?;
        let mut budget = InflateBudget::new(16 << 20, 1000, 16 << 20);
        let out_img =
            zip.read_by_name("Pictures/photo.jpg", &mut budget).map_err(err)?.unwrap_or_default();
        assert!(!out_img.windows(6).any(|w| w == b"Exif\0\0"));
        assert!(out_img.ends_with(&[0xFF, 0xD9]));
        assert!(actions.iter().any(|a| a.kind == ActionKind::StrippedMetadata));
        Ok(())
    }
}
