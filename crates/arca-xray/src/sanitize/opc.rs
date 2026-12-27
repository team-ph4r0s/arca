//! OPC package rebuilding for the sanitizer.

use std::collections::{BTreeMap, BTreeSet};

use arca_container::InflateBudget;
use arca_container::xml::rewrite::{Action, AttrAction, Context, rebuild_tag, rewrite};
use arca_container::xml::{
    self, SecureXmlReader, StartTag, XmlError, XmlEvent, XmlItem, XmlLimits,
};
use arca_container::zip::ZipArchive;
use arca_container::zip::writer::{Compression, ZipWriter};

use super::{ActionKind, SanitizeAction, SanitizeError, SanitizeOptions};
use crate::format::{FileFormat, opc_format_from_content_type};
use crate::ooxml::{ContentTypes, Package, Rel, Role, rels_source, resolve_target};
use crate::report::TargetClass;
use crate::{ScanPolicy, fields, formulas, url};

/// Relationship-valued attribute local names (with an `r:` prefix).
const REL_ATTRS: &[&str] = &["id", "embed", "link", "pict", "href", "dm", "lo", "qs", "cs"];

/// Maximum text length captured for formulas, defined names and field instructions.
const MAX_FORMULA_BYTES: usize = 8_192;

/// Maximum token count inspected in a Word field instruction before neutralising it.
const MAX_FIELD_TOKENS: usize = 64;

/// VML Office namespace URI for `o:href` attributes regardless of prefix.
const OFFICE_NS: &str = "urn:schemas-microsoft-com:office:office";

/// Appends `text` to `buf` up to `limit` bytes on a UTF-8 boundary, returning
/// `true` if any bytes were dropped.
fn push_capped(buf: &mut String, text: &str, limit: usize) -> bool {
    if buf.len() >= limit {
        return !text.is_empty();
    }
    let remaining = limit - buf.len();
    if text.len() <= remaining {
        buf.push_str(text);
        false
    } else {
        let mut end = remaining;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        if let Some(prefix) = text.get(..end) {
            buf.push_str(prefix);
        }
        true
    }
}

/// Decodes a text or CDATA event and appends it to `buf` up to `limit` bytes,
/// returning `true` if any bytes were dropped.
fn push_event_capped(buf: &mut String, event: &XmlEvent<'_>, limit: usize) -> bool {
    let mut chunk = String::new();
    xml::push_text(event, &mut chunk);
    push_capped(buf, &chunk, limit)
}

/// Extracts `xmlns:<prefix>="<uri>"` declarations from a start or empty tag.
fn xmlns_bindings(e: &StartTag<'_>) -> Vec<(String, String)> {
    xml::attrs(e)
        .into_iter()
        .filter_map(|(k, v)| k.strip_prefix("xmlns:").map(|p| (p.to_owned(), v)))
        .collect()
}

/// `true` if `prefix` resolves to [`OFFICE_NS`] in the current scope, or is
/// the undeclared legacy `o:` prefix.
fn is_office_prefix(
    ns_stack: &[Vec<(String, String)>],
    elem_bindings: &[(String, String)],
    prefix: Option<&str>,
) -> bool {
    let Some(p) = prefix else { return false };
    if let Some((_, uri)) = elem_bindings.iter().rev().find(|(k, _)| k == p) {
        return uri.eq_ignore_ascii_case(OFFICE_NS);
    }
    for frame in ns_stack.iter().rev() {
        if let Some((_, uri)) = frame.iter().rev().find(|(k, _)| k == p) {
            return uri.eq_ignore_ascii_case(OFFICE_NS);
        }
    }
    p == "o"
}

/// Elements removed entirely when they point at a removed relationship.
const DROP_IF_REFS: &[&str] = &[
    "attachedTemplate",
    "sheet",
    "externalReference",
    "control",
    "altChunk",
    "subDoc",
    "OLEObject",
    "oleObject",
    "hlinkClick",
    "hlinkHover",
    "hlinkMouseOver",
    "embedRegular",
    "embedBold",
    "embedItalic",
    "embedBoldItalic",
    "sourceFileName",
    "dataSource",
    "headerSource",
    "embeddedFont",
    "oleObj",
    "legacyDrawing",
];

/// Macro-enabled → macro-free content types.
const CT_MAP: &[(&str, &str)] = &[
    (
        "application/vnd.ms-word.document.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    ),
    (
        "application/vnd.ms-word.template.macroenabledtemplate.main+xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
    ),
    (
        "application/vnd.ms-excel.sheet.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
    ),
    (
        "application/vnd.ms-excel.template.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml",
    ),
    (
        "application/vnd.ms-excel.addin.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
    ),
    (
        "application/vnd.ms-powerpoint.presentation.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
    ),
    (
        "application/vnd.ms-powerpoint.slideshow.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
    ),
    (
        "application/vnd.ms-powerpoint.template.macroenabled.main+xml",
        "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
    ),
    (
        "application/vnd.ms-visio.drawing.macroenabled.main+xml",
        "application/vnd.ms-visio.drawing.main+xml",
    ),
    (
        "application/vnd.ms-visio.template.macroenabled.main+xml",
        "application/vnd.ms-visio.template.main+xml",
    ),
    (
        "application/vnd.ms-visio.stencil.macroenabled.main+xml",
        "application/vnd.ms-visio.stencil.main+xml",
    ),
];

/// `true` for the bytes of a part that must not be carried over: containers and documents (the
/// scanner recurses into them, the sterile copy would have to be rebuilt recursively), programs,
/// and data of a kind nothing can inspect.
fn unsafe_binary(bytes: &[u8], content_type: &str) -> bool {
    use crate::format::{Magic, sniff};
    match sniff(bytes) {
        Magic::Executable(_)
        | Magic::Zip
        | Magic::Ole2
        | Magic::Pdf
        | Magic::Rtf
        | Magic::Jet(_) => true,
        Magic::Unknown => !crate::ooxml::is_inert_media(content_type),
        Magic::Empty | Magic::Image(_) | Magic::Media | Magic::Text => false,
    }
}

fn err(e: impl core::fmt::Display) -> SanitizeError {
    SanitizeError::Rebuild(e.to_string())
}

struct Parts {
    order: Vec<String>,
    data: BTreeMap<String, Vec<u8>>,
}

impl Parts {
    fn key(name: &str) -> String {
        name.to_ascii_lowercase()
    }
    fn get(&self, name: &str) -> Option<&Vec<u8>> {
        self.data.get(&Self::key(name))
    }
}

fn text_of(bytes: &[u8], limits: &XmlLimits) -> Result<String, SanitizeError> {
    // The text is written back as UTF-8, so a UTF-16 part must stop saying it is UTF-16.
    xml::decode_xml_bytes(bytes, limits)
        .map(|text| xml::declare_utf8(&text).into_owned())
        .map_err(err)
}

/// `(defaults: ext → ct, overrides: part → ct)`.
/// `(extension → content type, part name → content type)`.
type ContentTypeMaps = (BTreeMap<String, String>, BTreeMap<String, String>);

fn content_types(src: &str, limits: XmlLimits) -> Result<ContentTypeMaps, XmlError> {
    let mut defaults = BTreeMap::new();
    let mut overrides = BTreeMap::new();
    let mut r = SecureXmlReader::new(src, limits)?;
    while let Some(item) = r.next_item()? {
        if let XmlEvent::Start(e) | XmlEvent::Empty(e) = &item.event {
            match xml::local_name(e) {
                "Default" => {
                    if let (Some(x), Some(ct)) =
                        (xml::attr(e, "Extension"), xml::attr(e, "ContentType"))
                    {
                        defaults.insert(x.to_ascii_lowercase(), ct);
                    }
                }
                "Override" => {
                    if let (Some(p), Some(ct)) =
                        (xml::attr(e, "PartName"), xml::attr(e, "ContentType"))
                    {
                        overrides.insert(
                            url::percent_decode(p.trim_start_matches('/')).to_ascii_lowercase(),
                            ct,
                        );
                    }
                }
                _ => {}
            }
        }
    }
    Ok((defaults, overrides))
}

fn parse_rels(src: &str, limits: XmlLimits) -> Result<Vec<Rel>, XmlError> {
    let mut out = Vec::new();
    let mut r = SecureXmlReader::new(src, limits)?;
    while let Some(item) = r.next_item()? {
        if let XmlEvent::Start(e) | XmlEvent::Empty(e) = &item.event
            && xml::local_name(e) == "Relationship"
        {
            out.push(Rel {
                id: xml::attr(e, "Id").unwrap_or_default(),
                rtype: xml::attr(e, "Type").unwrap_or_default(),
                target: xml::attr(e, "Target").unwrap_or_default(),
                external: xml::attr(e, "TargetMode")
                    .is_some_and(|m| m.eq_ignore_ascii_case("External")),
            });
        }
    }
    Ok(out)
}

/// `true` if the attribute `p:l` can hold a relationship id. The prefix that is bound to the
/// relationships namespace is the author's choice (`r:id`, `q:id`, ...), so any prefix counts
/// except the ones the document formats use for their own, unrelated ids.
fn is_rel_attr(p: Option<&str>, l: &str) -> bool {
    (REL_ATTRS.contains(&l)
        && p.is_some_and(|p| !matches!(p, "w" | "w14" | "w15" | "xml" | "xmlns")))
        || l == "relid"
}

fn refers(e: &StartTag<'_>, dropped: &BTreeSet<String>) -> bool {
    !dropped.is_empty()
        && xml::attrs(e).iter().any(|(k, v)| {
            let (p, l) = xml::split_qname(k);
            dropped.contains(v) && is_rel_attr(p, l)
        })
}

/// Rebuilds the tag if any attribute must go; `None` if nothing changes.
fn strip_attrs(
    e: &StartTag<'_>,
    empty: bool,
    mut drop: impl FnMut(Option<&str>, &str, &str) -> bool,
) -> Option<String> {
    let any = xml::attrs(e).iter().any(|(k, v)| {
        let (p, l) = xml::split_qname(k);
        drop(p, l, v)
    });
    any.then(|| {
        rebuild_tag(
            e,
            empty,
            |p, l, v| {
                if drop(p, l, v) { AttrAction::Drop } else { AttrAction::Keep }
            },
        )
    })
}

fn start_of<'a>(item: &'a XmlItem<'_>) -> Option<(&'a StartTag<'a>, bool)> {
    match &item.event {
        XmlEvent::Start(e) => Some((e, false)),
        XmlEvent::Empty(e) => Some((e, true)),
        _ => None,
    }
}

/// Rebuilds the package.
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
    let mut parts = Parts { order: Vec::new(), data: BTreeMap::new() };
    for e in zip.entries() {
        if e.is_dir() {
            continue;
        }
        let bytes = zip.read(e, &mut budget).map_err(err)?;
        parts.order.push(e.name().to_owned());
        parts.data.insert(Parts::key(e.name()), bytes);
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

    let ct_src = text_of(
        parts.get("[Content_Types].xml").ok_or_else(|| err("missing [Content_Types].xml"))?,
        &limits,
    )?;
    let (defaults, overrides) = content_types(&ct_src, limits).map_err(err)?;
    // The relationships of every source part, so that the role of each part is decided by the
    // very code the scanner uses (content type, then relationships, then name).
    let mut all_rels: BTreeMap<String, Vec<Rel>> = BTreeMap::new();
    for name in &parts.order {
        if !name.to_ascii_lowercase().ends_with(".rels") {
            continue;
        }
        let Some(source) = rels_source(name) else {
            continue;
        };
        let text = text_of(parts.get(name).ok_or_else(|| err("missing part"))?, &limits)?;
        all_rels.insert(source.to_ascii_lowercase(), parse_rels(&text, limits).map_err(err)?);
    }
    let pkg = Package::new(
        ContentTypes { defaults: defaults.clone(), overrides: overrides.clone() },
        all_rels,
    );
    let role_of = |name: &str| -> Result<Role, SanitizeError> {
        let c = pkg.classify(name);
        if let Some(other) = c.conflict {
            return Err(err(format!(
                "part {name} is {:?} by one source and {other:?} by another; it cannot be rebuilt safely",
                c.role
            )));
        }
        // Declared as relationships but not named like them: nothing parsed it as such.
        Ok(if c.role == Role::Rels && !name.to_ascii_lowercase().ends_with(".rels") {
            Role::OtherXml
        } else {
            c.role
        })
    };
    let ct_of = |name: &str| -> String {
        let key = name.to_ascii_lowercase();
        overrides.get(&key).cloned().unwrap_or_else(|| {
            let ext = key
                .rsplit('/')
                .next()
                .and_then(|f| f.rsplit_once('.'))
                .map(|(_, x)| x)
                .unwrap_or("");
            defaults.get(ext).cloned().unwrap_or_default()
        })
    };

    // ---- 1. parts to remove -------------------------------------------------
    let mut dropped_parts: BTreeSet<String> = BTreeSet::new();
    for name in &parts.order {
        let lname = name.to_ascii_lowercase();
        let r = role_of(name)?;
        let bytes = parts.get(name).map_or(&[][..], |b| b.as_slice());
        let drop = match r {
            Role::VbaProject
            | Role::VbaSignature
            | Role::VbaData
            | Role::ActiveX
            | Role::Embedding
            | Role::RibbonUi
            | Role::MacroSheet
            | Role::ExternalLink
            | Role::Connections
            | Role::PrinterSettings
            | Role::Font
            | Role::WebExtension
            | Role::Thumbnail => true,
            // Bytes the scanner would have to recurse into or cannot read at all do not survive.
            Role::Binary => unsafe_binary(bytes, &ct_of(name)),
            Role::CustomXml if !lname.ends_with(".xml") => unsafe_binary(bytes, &ct_of(name)),
            Role::CustomProps | Role::Labels => opts.strip_metadata,
            Role::People | Role::Comments => opts.remove_comments,
            Role::CustomXml => opts.remove_custom_xml,
            _ => {
                lname.contains("querytables/")
                    || (lname.contains("externallinks/") && !lname.ends_with(".rels"))
            }
        };
        if drop && r != Role::Rels {
            dropped_parts.insert(lname);
        }
    }
    // Relationship parts of removed parts go too.
    for name in &parts.order {
        let lname = name.to_ascii_lowercase();
        if lname.ends_with(".rels")
            && let Some(src) = rels_source(name)
            && dropped_parts.contains(&src.to_ascii_lowercase())
        {
            dropped_parts.insert(lname);
        }
    }
    for name in &parts.order {
        if dropped_parts.contains(&name.to_ascii_lowercase()) {
            act(ActionKind::RemovedPart, name);
        }
    }

    // ---- 2. relationships -----------------------------------------------------
    // source part (lowercase) → removed relationship ids
    let mut dropped_ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut new_rels: BTreeMap<String, String> = BTreeMap::new();
    for name in &parts.order {
        let lname = name.to_ascii_lowercase();
        if !lname.ends_with(".rels") || dropped_parts.contains(&lname) {
            continue;
        }
        let Some(source) = rels_source(name) else {
            continue;
        };
        let src = text_of(parts.get(name).ok_or_else(|| err("missing part"))?, &limits)?;
        let rels = parse_rels(&src, limits).map_err(err)?;
        let mut ids = BTreeSet::new();
        for rel in &rels {
            // The very criterion the scanner uses to list a reference as external.
            if crate::ooxml::reaches_outside(rel) {
                ids.insert(rel.id.clone());
                act(
                    ActionKind::RemovedExternalReference,
                    &format!("{} → {}", rel.type_suffix(), rel.target),
                );
                continue;
            }
            match resolve_target(&source, &rel.target) {
                Some(t) if dropped_parts.contains(&t.to_ascii_lowercase()) => {
                    ids.insert(rel.id.clone());
                    act(ActionKind::RemovedRelationship, &format!("{} → {t}", rel.type_suffix()));
                }
                None => {
                    ids.insert(rel.id.clone());
                    act(
                        ActionKind::RemovedRelationship,
                        &format!("{} → {} (escapes package)", rel.type_suffix(), rel.target),
                    );
                }
                Some(_) => {}
            }
        }
        if !ids.is_empty() {
            let out = rewrite(&src, limits, |item, _| {
                Ok(match start_of(item) {
                    Some((e, _))
                        if xml::local_name(e) == "Relationship"
                            && xml::attr(e, "Id").is_some_and(|id| ids.contains(&id)) =>
                    {
                        Action::Drop
                    }
                    _ => Action::Keep,
                })
            })
            .map_err(err)?;
            new_rels.insert(lname.clone(), out);
            dropped_ids.insert(source.to_ascii_lowercase(), ids);
        }
    }

    // ---- 3. rewrite parts -----------------------------------------------------
    let mut out_parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let empty = BTreeSet::new();
    let mut new_format = format;
    for name in &parts.order {
        let lname = name.to_ascii_lowercase();
        if dropped_parts.contains(&lname) {
            continue;
        }
        if let Some(r) = new_rels.remove(&lname) {
            out_parts.insert(lname, r.into_bytes());
            continue;
        }
        let bytes = parts.get(name).ok_or_else(|| err("missing part"))?;
        if lname == "[content_types].xml" {
            let (out, converted) = rewrite_content_types(&ct_src, &dropped_parts, limits)?;
            if let Some((from, to)) = converted {
                act(ActionKind::ConvertedContentType, &format!("{from} → {to}"));
                new_format = opc_format_from_content_type(&to);
            }
            out_parts.insert(lname, out.into_bytes());
            continue;
        }
        let ids = dropped_ids.get(&lname).unwrap_or(&empty);
        let r = role_of(name)?;
        let is_xml = !matches!(r, Role::Binary | Role::Thumbnail)
            && (lname.ends_with(".xml") || lname.ends_with(".vml") || ct_of(name).contains("xml"));
        if !is_xml {
            if opts.strip_metadata
                && (is_media_path(&lname) || arca_image::sniff(bytes).is_some())
                && let Some(scrubbed) = strip_image_metadata(bytes)
            {
                act(ActionKind::StrippedMetadata, &format!("{name} (image metadata)"));
                out_parts.insert(lname, scrubbed);
                continue;
            }
            out_parts.insert(lname, bytes.clone());
            continue;
        }
        let src = text_of(bytes, &limits)?;
        let out = match r {
            Role::WordBody => word_body(&src, ids, opts, limits, &mut act)?,
            Role::WordSettings => word_settings(&src, ids, opts, limits, &mut act)?,
            Role::Workbook => workbook(&src, ids, opts, limits, &mut act)?,
            Role::Worksheet => worksheet(&src, ids, limits, &mut act)?,
            Role::Slide | Role::Presentation => slide(&src, ids, limits, &mut act)?,
            Role::Visio => visio(&src, ids, limits, &mut act)?,
            Role::CoreProps if opts.strip_metadata => core_props(&src, limits, &mut act)?,
            Role::AppProps if opts.strip_metadata => app_props(&src, limits, &mut act)?,
            Role::Vml => vml(&src, ids, opts, limits)?,
            _ if !ids.is_empty() => generic(&src, ids, limits)?,
            _ => src,
        };
        out_parts.insert(lname, out.into_bytes());
    }

    // ---- 4. write -------------------------------------------------------------
    let mut w = ZipWriter::new();
    let ct_key = "[content_types].xml";
    let ct_bytes = out_parts.get(ct_key).ok_or_else(|| err("content types lost"))?;
    w.add("[Content_Types].xml", ct_bytes, Compression::Deflated).map_err(err)?;
    for name in &parts.order {
        let lname = name.to_ascii_lowercase();
        if lname == ct_key {
            continue;
        }
        if let Some(b) = out_parts.get(&lname) {
            w.add(name, b, Compression::Deflated).map_err(err)?;
        }
    }
    let bytes = w.finish().map_err(err)?;
    Ok((bytes, new_format, actions))
}

fn rewrite_content_types(
    src: &str,
    dropped: &BTreeSet<String>,
    limits: XmlLimits,
) -> Result<(String, Option<(String, String)>), SanitizeError> {
    let mut converted = None;
    let out = rewrite(src, limits, |item, _| {
        let Some((e, empty)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        match xml::local_name(e) {
            "Override" => {
                let part = xml::attr(e, "PartName")
                    .map(|p| url::percent_decode(p.trim_start_matches('/')).to_ascii_lowercase())
                    .unwrap_or_default();
                if dropped.contains(&part) {
                    return Ok(Action::Drop);
                }
                let ct = xml::attr(e, "ContentType").unwrap_or_default();
                if let Some((_, to)) = CT_MAP.iter().find(|(from, _)| ct.eq_ignore_ascii_case(from))
                {
                    converted = Some((ct.clone(), (*to).to_owned()));
                    return Ok(Action::Replace(rebuild_tag(e, empty, |_, l, _| {
                        if l == "ContentType" {
                            AttrAction::Set((*to).to_owned())
                        } else {
                            AttrAction::Keep
                        }
                    })));
                }
                Ok(Action::Keep)
            }
            "Default" => {
                let ct = xml::attr(e, "ContentType").unwrap_or_default().to_ascii_lowercase();
                // Defaults that only ever describe macro projects.
                if ct == "application/vnd.ms-office.vbaproject"
                    || ct.contains("vbaprojectsignature")
                {
                    return Ok(Action::Drop);
                }
                Ok(Action::Keep)
            }
            _ => Ok(Action::Keep),
        }
    })
    .map_err(err)?;
    Ok((out, converted))
}

/// Generic part: drop elements / attributes pointing at removed relationships.
fn generic(src: &str, ids: &BTreeSet<String>, limits: XmlLimits) -> Result<String, SanitizeError> {
    rewrite(src, limits, |item, _| Ok(generic_action(item, ids))).map_err(err)
}

fn generic_action(item: &XmlItem<'_>, ids: &BTreeSet<String>) -> Action {
    let Some((e, empty)) = start_of(item) else {
        return Action::Keep;
    };
    if refers(e, ids) {
        if DROP_IF_REFS.contains(&xml::local_name(e)) {
            return Action::Drop;
        }
        if let Some(t) = strip_attrs(e, empty, |p, l, v| ids.contains(v) && is_rel_attr(p, l)) {
            return Action::Replace(t);
        }
    }
    Action::Keep
}

fn is_dangerous_field(instr: &str) -> bool {
    if instr.len() >= MAX_FORMULA_BYTES {
        return true;
    }
    let args = fields::split_args(instr);
    if args.len() >= MAX_FIELD_TOKENS {
        return true;
    }
    let kw =
        args.first().map(|k| k.trim_start_matches('\\').to_ascii_uppercase()).unwrap_or_default();
    // A link that is not an ordinary web or mail link is neutralised (its text stays); the
    // scanner reports it as a dangerous protocol, and a sterile copy must not keep it.
    let hyperlink = kw == "HYPERLINK"
        && args.iter().skip(1).find(|a| !fields::is_switch(a)).is_some_and(|t| {
            !matches!(
                url::classify(t),
                TargetClass::Web | TargetClass::Mail | TargetClass::Relative
            )
        });
    hyperlink
        || matches!(
            kw.as_str(),
            "DDE"
                | "DDEAUTO"
                | "INCLUDEPICTURE"
                | "INCLUDETEXT"
                | "IMPORT"
                | "INCLUDE"
                | "LINK"
                | "DATABASE"
                | "MACROBUTTON"
        )
        || fields::decode_quote_codes(instr).is_some()
}

/// Word body: neutralise fields, accept revisions, drop comments, rsids,
/// OLE/ActiveX/altChunk anchors and dangling relationship references.
fn word_body(
    src: &str,
    ids: &BTreeSet<String>,
    opts: &SanitizeOptions,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    // Pass A0: collect field instructions in begin order with the very tracker the scanner
    // uses. A nested `QUOTE` contributes its text to the enclosing instruction, and a field
    // whose keyword comes out of a nested field is dangerous because nothing says what it is.
    let mut instrs: Vec<String> = Vec::new();
    let mut computed: Vec<bool> = Vec::new();
    let mut truncated: Vec<bool> = Vec::new();
    {
        struct LocalField {
            index: usize,
            in_instr: bool,
            instr_bytes: usize,
        }
        fn record(
            instrs: &mut Vec<String>,
            computed: &mut Vec<bool>,
            truncated: &mut Vec<bool>,
            f: fields::Finished,
        ) {
            if instrs.len() <= f.index {
                instrs.resize(f.index + 1, String::new());
                computed.resize(f.index + 1, false);
                truncated.resize(f.index + 1, false);
            }
            if let (Some(slot), Some(flag)) = (instrs.get_mut(f.index), computed.get_mut(f.index)) {
                *slot = f.instr;
                *flag = f.computed_keyword || f.merged;
            }
        }
        let mut tracker = fields::Tracker::default();
        let mut local_stack: Vec<LocalField> = Vec::new();
        let mut r = SecureXmlReader::new(src, limits).map_err(err)?;
        let mut in_instr_text = false;
        while let Some(item) = r.next_item().map_err(err)? {
            match &item.event {
                XmlEvent::Start(e) | XmlEvent::Empty(e) if xml::local_name(e) == "fldChar" => {
                    match xml::attr(e, "fldCharType").as_deref() {
                        Some("begin") => {
                            let Some(idx) = tracker.begin() else {
                                return Err(err("fields are nested too deeply to rebuild"));
                            };
                            if truncated.len() <= idx {
                                truncated.resize(idx + 1, false);
                            }
                            local_stack.push(LocalField {
                                index: idx,
                                in_instr: true,
                                instr_bytes: 0,
                            });
                        }
                        Some("separate") => {
                            tracker.separate();
                            if let Some(frame) = local_stack.last_mut() {
                                frame.in_instr = false;
                            }
                        }
                        Some("end") => {
                            let finished_frame = local_stack.pop();
                            if let Some(f) = tracker.end() {
                                if let Some(frame) = finished_frame
                                    && frame.instr_bytes >= MAX_FORMULA_BYTES
                                    && let Some(flag) = truncated.get_mut(f.index)
                                {
                                    *flag = true;
                                }
                                record(&mut instrs, &mut computed, &mut truncated, f);
                            }
                        }
                        _ => {}
                    }
                }
                XmlEvent::Start(e)
                    if matches!(xml::local_name(e), "instrText" | "delInstrText") =>
                {
                    in_instr_text = true;
                }
                XmlEvent::End(e)
                    if matches!(xml::local_of_name(e), "instrText" | "delInstrText") =>
                {
                    in_instr_text = false;
                }
                XmlEvent::Text(_) | XmlEvent::CData(_) if in_instr_text => {
                    let mut text = String::new();
                    xml::push_text(&item.event, &mut text);
                    if let Some(frame) = local_stack.last_mut()
                        && frame.in_instr
                    {
                        frame.instr_bytes = frame.instr_bytes.saturating_add(text.len());
                        if frame.instr_bytes >= MAX_FORMULA_BYTES
                            && let Some(flag) = truncated.get_mut(frame.index)
                        {
                            *flag = true;
                        }
                    }
                    tracker.push_text(&text);
                }
                _ => {}
            }
        }
        for f in tracker.finish() {
            record(&mut instrs, &mut computed, &mut truncated, f);
        }
    }
    let dangerous: Vec<bool> = instrs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let is_computed = computed.get(i).copied().unwrap_or(false);
            let is_truncated = truncated.get(i).copied().unwrap_or(false);
            is_computed || is_truncated || s.len() >= MAX_FORMULA_BYTES || is_dangerous_field(s)
        })
        .collect();
    for (i, (s, d)) in instrs.iter().zip(&dangerous).enumerate() {
        if *d {
            let is_truncated =
                truncated.get(i).copied().unwrap_or(false) || s.len() >= MAX_FORMULA_BYTES;
            if is_truncated {
                act(
                    ActionKind::NeutralizedField,
                    &format!(
                        "oversized field instruction (>={MAX_FORMULA_BYTES} bytes): {}",
                        s.trim()
                    ),
                );
            } else {
                act(ActionKind::NeutralizedField, s.trim());
            }
        }
    }

    // Pass A: neutralise dangerous complex and simple fields.
    struct Frame {
        dangerous: bool,
        in_instr: bool,
    }
    let mut frames: Vec<Frame> = Vec::new();
    let mut counter = 0usize;
    let in_dangerous_instr = |frames: &[Frame]| frames.iter().any(|f| f.dangerous && f.in_instr);
    let mut simple_neutralized: Vec<String> = Vec::new();
    let pass_a = rewrite(src, limits, |item, _| {
        let Some((e, _)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        match xml::local_name(e) {
            "fldChar" => {
                let outer = in_dangerous_instr(&frames);
                match xml::attr(e, "fldCharType").as_deref() {
                    Some("begin") => {
                        let d = dangerous.get(counter).copied().unwrap_or(false);
                        counter += 1;
                        frames.push(Frame { dangerous: d, in_instr: true });
                        Ok(if d || outer { Action::Drop } else { Action::Keep })
                    }
                    Some("separate") => {
                        let top_dangerous = frames.last().is_some_and(|f| f.dangerous);
                        if let Some(f) = frames.last_mut() {
                            f.in_instr = false;
                        }
                        let outer_after = in_dangerous_instr(&frames);
                        Ok(if top_dangerous || outer_after { Action::Drop } else { Action::Keep })
                    }
                    Some("end") => {
                        let f = frames.pop();
                        let outer_after = in_dangerous_instr(&frames);
                        Ok(if f.is_some_and(|f| f.dangerous) || outer_after {
                            Action::Drop
                        } else {
                            Action::Keep
                        })
                    }
                    _ => Ok(Action::Keep),
                }
            }
            // Everything inside a dangerous instruction goes, including the
            // visible results of nested (e.g. QUOTE) fields.
            "instrText" | "delInstrText" | "t" if in_dangerous_instr(&frames) => Ok(Action::Drop),
            "fldSimple" => {
                let bad: Vec<String> = crate::xmlwalk::attr_all(e, "instr")
                    .into_iter()
                    .filter(|i| is_dangerous_field(i))
                    .collect();
                if bad.is_empty() {
                    Ok(Action::Keep)
                } else {
                    simple_neutralized.extend(bad);
                    Ok(Action::Unwrap)
                }
            }
            _ => Ok(Action::Keep),
        }
    })
    .map_err(err)?;
    for s in &simple_neutralized {
        act(ActionKind::NeutralizedField, s.trim());
    }

    // Pass B: revisions, comments, rsids, anchors, dangling references.
    let mut revisions = 0usize;
    let mut comments = 0usize;
    let mut removed: Vec<&'static str> = Vec::new();
    let out = rewrite(&pass_a, limits, |item, _ctx: &Context<'_>| {
        let Some((e, empty)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        let local = xml::local_name(e);
        if opts.accept_revisions {
            match local {
                "ins" | "moveTo" => {
                    revisions += 1;
                    return Ok(Action::Unwrap);
                }
                "del" | "moveFrom" | "rPrChange" | "pPrChange" | "sectPrChange" | "tblPrChange"
                | "tblGridChange" | "trPrChange" | "tcPrChange" | "tblPrExChange"
                | "numberingChange" | "moveFromRangeStart" | "moveFromRangeEnd"
                | "moveToRangeStart" | "moveToRangeEnd" | "cellIns" | "cellDel" | "cellMerge" => {
                    revisions += 1;
                    return Ok(Action::Drop);
                }
                l if l.starts_with("customXmlIns")
                    || l.starts_with("customXmlDel")
                    || l.starts_with("customXmlMove") =>
                {
                    return Ok(Action::Drop);
                }
                _ => {}
            }
        }
        if opts.remove_comments
            && matches!(
                local,
                "commentRangeStart" | "commentRangeEnd" | "commentReference" | "annotationRef"
            )
        {
            comments += 1;
            return Ok(Action::Drop);
        }
        match local {
            "control" => {
                removed.push("ActiveX control anchor");
                return Ok(Action::Drop);
            }
            "OLEObject" => {
                removed.push("OLE object (preview picture kept)");
                return Ok(Action::Drop);
            }
            "altChunk" => {
                removed.push("altChunk import");
                return Ok(Action::Drop);
            }
            "subDoc" => {
                removed.push("sub-document link");
                return Ok(Action::Drop);
            }
            _ => {}
        }
        if refers(e, ids) && DROP_IF_REFS.contains(&local) {
            return Ok(Action::Drop);
        }
        let strip = opts.strip_metadata;
        Ok(
            match strip_attrs(e, empty, |p, l, v| {
                (strip && l.starts_with("rsid")) || (ids.contains(v) && is_rel_attr(p, l))
            }) {
                Some(t) => Action::Replace(t),
                None => Action::Keep,
            },
        )
    })
    .map_err(err)?;
    if revisions > 0 {
        act(ActionKind::AcceptedRevisions, &format!("{revisions} revision mark(s)"));
    }
    if comments > 0 {
        act(ActionKind::RemovedComments, &format!("{comments} comment anchor(s)"));
    }
    for r in removed {
        act(ActionKind::RemovedElement, r);
    }
    Ok(out)
}

fn word_settings(
    src: &str,
    ids: &BTreeSet<String>,
    opts: &SanitizeOptions,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    let mut removed: Vec<String> = Vec::new();
    let out = rewrite(src, limits, |item, _| {
        let Some((e, empty)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        let local = xml::local_name(e);
        match local {
            "attachedTemplate" | "docVars" | "mailMerge" => {
                removed.push(local.to_owned());
                return Ok(Action::Drop);
            }
            "rsids" if opts.strip_metadata => {
                removed.push("rsids".to_owned());
                return Ok(Action::Drop);
            }
            _ => {}
        }
        if refers(e, ids) && DROP_IF_REFS.contains(&local) {
            return Ok(Action::Drop);
        }
        let strip = opts.strip_metadata;
        Ok(
            match strip_attrs(e, empty, |p, l, v| {
                (strip && l.starts_with("rsid")) || (ids.contains(v) && is_rel_attr(p, l))
            }) {
                Some(t) => Action::Replace(t),
                None => Action::Keep,
            },
        )
    })
    .map_err(err)?;
    for r in removed {
        act(
            if r == "rsids" { ActionKind::StrippedMetadata } else { ActionKind::RemovedElement },
            &format!("settings: {r}"),
        );
    }
    Ok(out)
}

fn is_auto_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let n = n.strip_prefix("_xlnm.").unwrap_or(&n);
    ["auto_open", "auto_close", "auto_activate", "auto_deactivate"].iter().any(|p| n.starts_with(p))
}

fn workbook(
    src: &str,
    ids: &BTreeSet<String>,
    opts: &SanitizeOptions,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    // Pass 1: names of removed sheets and texts of defined names (including CDATA).
    let mut removed_sheets: Vec<String> = Vec::new();
    let mut names: Vec<(String, String, bool)> = Vec::new();
    {
        let mut r = SecureXmlReader::new(src, limits).map_err(err)?;
        let mut current: Option<(String, String, bool)> = None;
        while let Some(item) = r.next_item().map_err(err)? {
            match &item.event {
                XmlEvent::Start(e) | XmlEvent::Empty(e)
                    if xml::local_name(e) == "sheet" && refers(e, ids) =>
                {
                    removed_sheets.push(xml::attr(e, "name").unwrap_or_default());
                }
                XmlEvent::Start(e) if xml::local_name(e) == "definedName" => {
                    current =
                        Some((xml::attr(e, "name").unwrap_or_default(), String::new(), false));
                }
                XmlEvent::Empty(e) if xml::local_name(e) == "definedName" => {
                    names.push((xml::attr(e, "name").unwrap_or_default(), String::new(), false));
                }
                XmlEvent::End(e) if xml::local_of_name(e) == "definedName" => {
                    if let Some(c) = current.take() {
                        names.push(c);
                    }
                }
                XmlEvent::Text(_) | XmlEvent::CData(_) => {
                    if let Some((_, t, truncated)) = current.as_mut()
                        && push_event_capped(t, &item.event, MAX_FORMULA_BYTES)
                    {
                        *truncated = true;
                    }
                }
                _ => {}
            }
        }
    }
    let drop_reason: Vec<Option<&'static str>> = names
        .iter()
        .map(|(n, text, truncated)| {
            if *truncated {
                return Some("oversized defined name");
            }
            if !formulas::assess(text).is_empty() {
                return Some("defined name with dangerous formula");
            }
            let dangerous_url = formulas::url_uses(text).iter().any(|u| {
                let class = url::classify(&u.target);
                url::is_network(class)
                    || !matches!(
                        class,
                        TargetClass::Web | TargetClass::Mail | TargetClass::Relative
                    )
            });
            if dangerous_url {
                return Some("defined name with external URL");
            }
            if is_auto_name(n)
                || removed_sheets.iter().any(|s| {
                    !s.is_empty()
                        && (text.contains(&format!("{s}!")) || text.contains(&format!("'{s}'!")))
                })
                || text.contains('[')
            {
                return Some("defined name");
            }
            None
        })
        .collect();
    let mut name_idx = 0usize;
    let mut removed: Vec<String> = Vec::new();
    let out = rewrite(src, limits, |item, _| {
        let Some((e, _)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        let local = xml::local_name(e);
        match local {
            "sheet" if refers(e, ids) => {
                removed.push(format!("sheet {:?}", xml::attr(e, "name").unwrap_or_default()));
                return Ok(Action::Drop);
            }
            "definedName" => {
                let reason = drop_reason.get(name_idx).copied().flatten();
                name_idx += 1;
                if let Some(reason) = reason {
                    removed
                        .push(format!("{reason} {:?}", xml::attr(e, "name").unwrap_or_default()));
                    return Ok(Action::Drop);
                }
            }
            "externalReferences" => {
                removed.push("external workbook references".to_owned());
                return Ok(Action::Drop);
            }
            "fileSharing" | "absPath" if opts.strip_metadata => {
                removed.push(local.to_owned());
                return Ok(Action::Drop);
            }
            _ => {}
        }
        Ok(generic_action(item, ids))
    })
    .map_err(err)?;
    for r in removed {
        act(ActionKind::RemovedElement, &format!("workbook: {r}"));
    }
    Ok(out)
}

fn worksheet(
    src: &str,
    ids: &BTreeSet<String>,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    // Pass 1: which <f> elements are dangerous or exceed the formula length cap.
    let mut flags: Vec<(bool, bool, String)> = Vec::new();
    {
        let mut r = SecureXmlReader::new(src, limits).map_err(err)?;
        let mut current: Option<(String, bool)> = None;
        while let Some(item) = r.next_item().map_err(err)? {
            match &item.event {
                XmlEvent::Start(e) if xml::local_name(e) == "f" => {
                    current = Some((String::new(), false));
                }
                XmlEvent::Empty(e) if xml::local_name(e) == "f" => {
                    flags.push((false, false, String::new()));
                }
                XmlEvent::End(e) if xml::local_of_name(e) == "f" => {
                    if let Some((f, truncated)) = current.take() {
                        let dangerous = truncated || !formulas::assess(&f).is_empty();
                        flags.push((dangerous, truncated, f));
                    }
                }
                XmlEvent::Text(_) | XmlEvent::CData(_) => {
                    if let Some((f, truncated)) = current.as_mut()
                        && push_event_capped(f, &item.event, MAX_FORMULA_BYTES)
                    {
                        *truncated = true;
                    }
                }
                _ => {}
            }
        }
    }
    for (d, truncated, f) in &flags {
        if *d {
            if *truncated {
                act(
                    ActionKind::RemovedFormula,
                    &format!("oversized formula (>{MAX_FORMULA_BYTES} bytes): ={f}"),
                );
            } else {
                act(ActionKind::RemovedFormula, &format!("={f}"));
            }
        }
    }
    let mut idx = 0usize;
    let mut removed: Vec<&'static str> = Vec::new();
    let out = rewrite(src, limits, |item, _| {
        let Some((e, _)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        match xml::local_name(e) {
            "f" => {
                let d = flags.get(idx).is_some_and(|(d, _, _)| *d);
                idx += 1;
                if d {
                    return Ok(Action::Drop);
                }
            }
            "oleObjects" => {
                removed.push("OLE objects");
                return Ok(Action::Drop);
            }
            "controls" => {
                removed.push("ActiveX controls");
                return Ok(Action::Drop);
            }
            _ => {}
        }
        Ok(generic_action(item, ids))
    })
    .map_err(err)?;
    for r in removed {
        act(ActionKind::RemovedElement, r);
    }
    Ok(out)
}

fn dangerous_action(v: &str) -> bool {
    let a = v.to_ascii_lowercase();
    a.starts_with("ppaction://program")
        || a.starts_with("ppaction://macro")
        || a.starts_with("ppaction://ole")
}

fn slide(
    src: &str,
    ids: &BTreeSet<String>,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    // Pass 1: graphic frames that host an OLE object.
    let mut frames: Vec<bool> = Vec::new();
    {
        let mut r = SecureXmlReader::new(src, limits).map_err(err)?;
        let mut open: Vec<usize> = Vec::new();
        while let Some(item) = r.next_item().map_err(err)? {
            match &item.event {
                XmlEvent::Start(e) if xml::local_name(e) == "graphicFrame" => {
                    open.push(frames.len());
                    frames.push(false);
                }
                XmlEvent::Empty(e) if xml::local_name(e) == "graphicFrame" => frames.push(false),
                XmlEvent::End(e) if xml::local_of_name(e) == "graphicFrame" => {
                    open.pop();
                }
                XmlEvent::Start(e) | XmlEvent::Empty(e) if xml::local_name(e) == "oleObj" => {
                    for &i in &open {
                        if let Some(f) = frames.get_mut(i) {
                            *f = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut idx = 0usize;
    let mut removed: Vec<String> = Vec::new();
    let out = rewrite(src, limits, |item, _| {
        let Some((e, empty)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        let local = xml::local_name(e);
        match local {
            "graphicFrame" => {
                let d = frames.get(idx).copied().unwrap_or(false);
                idx += 1;
                if d {
                    removed.push("OLE object frame".to_owned());
                    return Ok(Action::Drop);
                }
            }
            "controls" => {
                removed.push("ActiveX controls".to_owned());
                return Ok(Action::Drop);
            }
            "embeddedFontLst" => {
                removed.push("embedded fonts".to_owned());
                return Ok(Action::Drop);
            }
            "hlinkClick" | "hlinkHover" | "hlinkMouseOver"
                if xml::attr(e, "action").is_some_and(|a| dangerous_action(&a)) =>
            {
                removed.push(format!("action {}", xml::attr(e, "action").unwrap_or_default()));
                return Ok(Action::Drop);
            }
            _ => {}
        }
        if let Some(a) = xml::attr(e, "action")
            && dangerous_action(&a)
        {
            removed.push(format!("action {a}"));
            return Ok(Action::Replace(rebuild_tag(e, empty, |_, l, _| {
                if l == "action" { AttrAction::Drop } else { AttrAction::Keep }
            })));
        }
        Ok(generic_action(item, ids))
    })
    .map_err(err)?;
    for r in removed {
        act(ActionKind::RemovedElement, &r);
    }
    Ok(out)
}

fn visio(
    src: &str,
    ids: &BTreeSet<String>,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    let mut removed: Vec<String> = Vec::new();
    let out = rewrite(src, limits, |item, _| {
        let Some((e, empty)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        match xml::local_name(e) {
            "EventItem" => {
                removed.push("document event".to_owned());
                return Ok(Action::Drop);
            }
            "Cell" => {
                if let Some(f) = xml::attr(e, "F")
                    && !crate::ooxml::visio_active_functions(&f).is_empty()
                {
                    removed.push(format!("ShapeSheet formula {f}"));
                    return Ok(Action::Replace(rebuild_tag(e, empty, |_, l, _| {
                        if l == "F" { AttrAction::Drop } else { AttrAction::Keep }
                    })));
                }
                // A hyperlink row: the address goes (the shape keeps its text).
                if xml::attr(e, "N").is_some_and(|n| n.eq_ignore_ascii_case("Address"))
                    && xml::attr(e, "V").is_some_and(|v| url::leaves_package(&v))
                {
                    removed.push("hyperlink address".to_owned());
                    return Ok(Action::Replace(rebuild_tag(e, empty, |_, l, _| {
                        if matches!(l, "V" | "F") { AttrAction::Drop } else { AttrAction::Keep }
                    })));
                }
            }
            _ => {}
        }
        Ok(generic_action(item, ids))
    })
    .map_err(err)?;
    for r in removed {
        act(ActionKind::RemovedElement, &r);
    }
    Ok(out)
}

fn core_props(
    src: &str,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    let mut removed: Vec<String> = Vec::new();
    let out = rewrite(src, limits, |item, ctx| {
        let Some((e, _)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        let local = xml::local_name(e);
        if ctx.ancestors.len() == 1
            && matches!(
                local,
                "creator" | "lastModifiedBy" | "lastPrinted" | "revision" | "created" | "modified"
            )
        {
            removed.push(local.to_owned());
            return Ok(Action::Drop);
        }
        Ok(Action::Keep)
    })
    .map_err(err)?;
    if !removed.is_empty() {
        act(ActionKind::StrippedMetadata, &format!("core properties: {}", removed.join(", ")));
    }
    Ok(out)
}

fn app_props(
    src: &str,
    limits: XmlLimits,
    act: &mut dyn FnMut(ActionKind, &str),
) -> Result<String, SanitizeError> {
    let mut removed: Vec<String> = Vec::new();
    let out = rewrite(src, limits, |item, ctx| {
        let Some((e, _)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        let local = xml::local_name(e);
        if ctx.ancestors.len() == 1
            && matches!(
                local,
                "Company"
                    | "Manager"
                    | "TotalTime"
                    | "Template"
                    | "HyperlinkBase"
                    | "HLinks"
                    | "Application"
                    | "AppVersion"
            )
        {
            removed.push(local.to_owned());
            return Ok(Action::Drop);
        }
        Ok(Action::Keep)
    })
    .map_err(err)?;
    if !removed.is_empty() {
        act(ActionKind::StrippedMetadata, &format!("extended properties: {}", removed.join(", ")));
    }
    Ok(out)
}

fn vml(
    src: &str,
    ids: &BTreeSet<String>,
    opts: &SanitizeOptions,
    limits: XmlLimits,
) -> Result<String, SanitizeError> {
    let mut ns_stack: Vec<Vec<(String, String)>> = Vec::new();
    rewrite(src, limits, |item, _| {
        if matches!(item.event, XmlEvent::End(_)) {
            ns_stack.pop();
            return Ok(Action::Keep);
        }
        let Some((e, empty)) = start_of(item) else {
            return Ok(Action::Keep);
        };
        if xml::local_name(e) == "OLEObject" {
            return Ok(Action::Drop);
        }
        if refers(e, ids) && DROP_IF_REFS.contains(&xml::local_name(e)) {
            return Ok(Action::Drop);
        }
        let elem_bindings = xmlns_bindings(e);
        let strip = opts.strip_metadata;
        let replaced = strip_attrs(e, empty, |p, l, v| {
            let office_href = l == "href" && is_office_prefix(&ns_stack, &elem_bindings, p);
            let external_href = l == "href" && url::leaves_package(v);
            (strip && office_href)
                || external_href
                || (l == "src" && url::leaves_package(v))
                || (ids.contains(v) && is_rel_attr(p, l))
        });
        if !empty {
            ns_stack.push(elem_bindings);
        }
        Ok(match replaced {
            Some(t) => Action::Replace(t),
            None => Action::Keep,
        })
    })
    .map_err(err)
}

/// `true` for standard OOXML media directories.
fn is_media_path(lname: &str) -> bool {
    lname.starts_with("word/media/")
        || lname.starts_with("xl/media/")
        || lname.starts_with("ppt/media/")
        || lname.starts_with("visio/media/")
}

/// Strips metadata from an embedded raster image (`PNG`, `JPEG`, `GIF`, `BMP`) in place
/// without changing its format or extension. Returns `Some(cleaned)` only when bytes
/// were actually removed or normalized; `None` if already clean or not safely parseable.
pub(super) fn strip_image_metadata(data: &[u8]) -> Option<Vec<u8>> {
    use arca_image::ImageFormat;
    let cleaned = match arca_image::sniff(data)? {
        ImageFormat::Jpeg => strip_jpeg_metadata(data)?,
        ImageFormat::Png => strip_png_metadata(data)?,
        ImageFormat::Gif => strip_gif_metadata(data)?,
        ImageFormat::Bmp => strip_bmp_metadata(data)?,
        ImageFormat::Raw | ImageFormat::Webp | ImageFormat::Tiff => return None,
    };
    (cleaned != data).then_some(cleaned)
}

/// Segment-level JPEG metadata stripper: drops APP1..APP15 (except the 12-byte Adobe
/// APP14 colour flag), APP0 thumbnail/extension data (preserving minimal 14-byte `JFIF\0`),
/// COM comments, and trailing bytes after EOI (`0xFFD9`).
fn strip_jpeg_metadata(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 4 || data.get(..2) != Some(&[0xFF, 0xD8]) {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut at = 2usize;
    while at < data.len() {
        if *data.get(at)? != 0xFF {
            return None;
        }
        while data.get(at) == Some(&0xFF) {
            at += 1;
        }
        let marker = *data.get(at)?;
        at += 1;
        match marker {
            0x00 | 0xD8 => return None,
            0xD9 => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                return Some(out);
            }
            0x01 | 0xD0..=0xD7 => {
                out.extend_from_slice(&[0xFF, marker]);
            }
            _ => {
                let len_bytes = data.get(at..at.checked_add(2)?)?;
                let seg_len =
                    usize::from(u16::from_be_bytes([*len_bytes.first()?, *len_bytes.get(1)?]));
                if seg_len < 2 {
                    return None;
                }
                let seg_end = at.checked_add(seg_len)?;
                let seg_body = data.get(at.checked_add(2)?..seg_end)?;
                let seg_all = data.get(at..seg_end)?;
                at = seg_end;
                match marker {
                    0xE0 => {
                        if seg_body.starts_with(b"JFIF\0") && seg_body.len() >= 14 {
                            // Keep only the 14-byte JFIF header with zeroed thumbnail dimensions.
                            out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
                            out.extend_from_slice(seg_body.get(..12)?);
                            out.extend_from_slice(&[0x00, 0x00]);
                        }
                    }
                    0xEE => {
                        if seg_body.starts_with(b"Adobe") && seg_body.len() >= 12 {
                            out.extend_from_slice(&[0xFF, 0xEE, 0x00, 0x0E]);
                            out.extend_from_slice(seg_body.get(..12)?);
                        }
                    }
                    0xE1..=0xEF | 0xFE => {
                        // Drop EXIF, XMP, ICC, MPF, IPTC/Photoshop, Ducky, COM and private APPn.
                    }
                    0xDA => {
                        out.extend_from_slice(&[0xFF, 0xDA]);
                        out.extend_from_slice(seg_all);
                        // Copy entropy-coded scan data until the next non-RST marker.
                        let mut scan_start = at;
                        while at < data.len() {
                            if *data.get(at)? != 0xFF {
                                at += 1;
                                continue;
                            }
                            out.extend_from_slice(data.get(scan_start..at)?);
                            let ff_start = at;
                            while data.get(at) == Some(&0xFF) {
                                at += 1;
                            }
                            match data.get(at).copied() {
                                Some(0x00 | 0xD0..=0xD7) => {
                                    out.extend_from_slice(data.get(ff_start..=at)?);
                                    at += 1;
                                    scan_start = at;
                                }
                                Some(_) => {
                                    at -= 1;
                                    break;
                                }
                                None => {
                                    out.extend_from_slice(data.get(ff_start..)?);
                                    return Some(out);
                                }
                            }
                        }
                        if at == data.len() && scan_start < at {
                            out.extend_from_slice(data.get(scan_start..at)?);
                        }
                    }
                    _ => {
                        out.extend_from_slice(&[0xFF, marker]);
                        out.extend_from_slice(seg_all);
                    }
                }
            }
        }
    }
    Some(out)
}

/// Chunk-level PNG metadata stripper: keeps only `IHDR`, `PLTE`, `tRNS`, `IDAT`, and `IEND`,
/// dropping `eXIf`, `tEXt`/`zTXt`/`iTXt` (XMP), `iCCP`, `tIME`, animation chunks, private
/// chunks, and any trailing bytes after `IEND`.
fn strip_png_metadata(data: &[u8]) -> Option<Vec<u8>> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    const MAX_PNG_CHUNKS: usize = 200_000;
    if data.get(..8) != Some(&PNG_SIG) {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&PNG_SIG);
    let mut at = 8usize;
    let mut seen_ihdr = false;
    for _ in 0..MAX_PNG_CHUNKS {
        let header = data.get(at..at.checked_add(8)?)?;
        let len = u32::from_be_bytes([
            *header.first()?,
            *header.get(1)?,
            *header.get(2)?,
            *header.get(3)?,
        ]);
        let kind = header.get(4..8)?;
        let total = 12usize.checked_add(usize::try_from(len).ok()?)?;
        let end = at.checked_add(total)?;
        let chunk = data.get(at..end)?;
        at = end;
        if !seen_ihdr {
            if kind != b"IHDR" || len != 13 {
                return None;
            }
            seen_ihdr = true;
            out.extend_from_slice(chunk);
            continue;
        }
        if kind == b"IEND" {
            if len != 0 {
                return None;
            }
            out.extend_from_slice(chunk);
            return Some(out);
        }
        if matches!(kind, b"PLTE" | b"tRNS" | b"IDAT") {
            out.extend_from_slice(chunk);
        }
    }
    None
}

/// Block-level GIF metadata stripper: keeps Graphic Control Extensions (`0xF9`), looping
/// application extensions (`NETSCAPE2.0` / `ANIMEXTS1.0`), image blocks, and the trailer
/// (`0x3B`), dropping comments (`0xFE`), XMP/unknown application extensions (`0xFF`),
/// plain-text extensions (`0x01`), unknown extensions, and trailing bytes after `0x3B`.
fn strip_gif_metadata(data: &[u8]) -> Option<Vec<u8>> {
    const MAX_GIF_BLOCKS: usize = 1_000_000;
    if data.len() < 13 || !(data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) {
        return None;
    }
    let packed = *data.get(10)?;
    let gct_len = if packed & 0x80 != 0 { 3usize << (usize::from(packed & 7) + 1) } else { 0 };
    let header_end = 13usize.checked_add(gct_len)?;
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(data.get(..header_end)?);
    let mut at = header_end;
    for _ in 0..MAX_GIF_BLOCKS {
        let block = *data.get(at)?;
        at += 1;
        match block {
            0x3B => {
                out.push(0x3B);
                return Some(out);
            }
            0x21 => {
                let label = *data.get(at)?;
                at += 1;
                let ext_start = at;
                loop {
                    let sub_len = usize::from(*data.get(at)?);
                    at += 1;
                    if sub_len == 0 {
                        break;
                    }
                    at = at.checked_add(sub_len)?;
                    if at > data.len() {
                        return None;
                    }
                }
                let keep = match label {
                    0xF9 => true,
                    0xFF => {
                        data.get(ext_start).copied() == Some(11)
                            && matches!(
                                data.get(ext_start.checked_add(1)?..ext_start.checked_add(12)?),
                                Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0")
                            )
                    }
                    _ => false,
                };
                if keep {
                    out.push(0x21);
                    out.push(label);
                    out.extend_from_slice(data.get(ext_start..at)?);
                }
            }
            0x2C => {
                let desc_end = at.checked_add(9)?;
                let desc = data.get(at..desc_end)?;
                let lct_packed = *desc.get(8)?;
                let lct_len = if lct_packed & 0x80 != 0 {
                    3usize << (usize::from(lct_packed & 7) + 1)
                } else {
                    0
                };
                let data_start = desc_end.checked_add(lct_len)?.checked_add(1)?;
                out.push(0x2C);
                out.extend_from_slice(data.get(at..data_start)?);
                at = data_start;
                loop {
                    let sub_len_byte = *data.get(at)?;
                    at += 1;
                    out.push(sub_len_byte);
                    if sub_len_byte == 0 {
                        break;
                    }
                    let sub_end = at.checked_add(usize::from(sub_len_byte))?;
                    out.extend_from_slice(data.get(at..sub_end)?);
                    at = sub_end;
                }
            }
            _ => return None,
        }
    }
    None
}

/// BMP trailing-byte and reserved-field stripper: truncates bytes past `bfSize` (or past the
/// computed uncompressed pixel array end if smaller) and zeroes non-zero reserved header bytes.
fn strip_bmp_metadata(data: &[u8]) -> Option<Vec<u8>> {
    let le16 = |off: usize| -> Option<u16> {
        let s = data.get(off..off.checked_add(2)?)?;
        Some(u16::from_le_bytes([*s.first()?, *s.get(1)?]))
    };
    let le32 = |off: usize| -> Option<u32> {
        let s = data.get(off..off.checked_add(4)?)?;
        Some(u32::from_le_bytes([*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?]))
    };
    if data.len() < 26 || !data.starts_with(b"BM") {
        return None;
    }
    let bf_size = le32(2)?;
    let reserved = data.get(6..10)?;
    let bf_off = le32(10)?;
    let dib_size = le32(14)?;
    if !matches!(dib_size, 12 | 40 | 52 | 56 | 64 | 108 | 124) {
        return None;
    }
    let min_off = 14usize.checked_add(usize::try_from(dib_size).ok()?)?;
    let bf_off_usize = usize::try_from(bf_off).ok()?;
    if bf_off_usize < min_off {
        return None;
    }
    let mut end = data.len();
    let bf_size_usize = usize::try_from(bf_size).ok()?;
    if bf_size_usize >= bf_off_usize && bf_size_usize < end {
        end = bf_size_usize;
    }
    let pixel_end = if dib_size == 12 {
        let (w, h, bpp) = (u64::from(le16(18)?), u64::from(le16(20)?), u64::from(le16(24)?));
        if w > 0 && h > 0 && bpp > 0 {
            let stride = w.checked_mul(bpp)?.checked_add(31)?.checked_div(32)?.checked_mul(4)?;
            u64::from(bf_off).checked_add(stride.checked_mul(h)?)
        } else {
            None
        }
    } else if data.len() >= 34 && le32(30)? == 0 {
        let w = i32::from_le_bytes(le32(18)?.to_le_bytes());
        let h = i32::from_le_bytes(le32(22)?.to_le_bytes());
        let bpp = u64::from(le16(28)?);
        if w > 0 && h != 0 && bpp > 0 {
            let stride = u64::from(w.unsigned_abs())
                .checked_mul(bpp)?
                .checked_add(31)?
                .checked_div(32)?
                .checked_mul(4)?;
            u64::from(bf_off).checked_add(stride.checked_mul(u64::from(h.unsigned_abs()))?)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(pe) = pixel_end
        && let Ok(pe_usize) = usize::try_from(pe)
        && pe_usize >= bf_off_usize
        && pe_usize < end
    {
        end = pe_usize;
    }
    let has_reserved = reserved.iter().any(|&b| b != 0);
    if end == data.len() && !has_reserved {
        return None;
    }
    let mut out = data.get(..end)?.to_vec();
    if let Some(slot) = out.get_mut(2..6)
        && let Ok(new_size) = u32::try_from(end)
        && bf_size > new_size
    {
        slot.copy_from_slice(&new_size.to_le_bytes());
    }
    if let Some(slot) = out.get_mut(6..10) {
        slot.fill(0);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 12);
        out.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let mut crc = arca_digest::crc32::Crc32::new();
        crc.update(kind);
        crc.update(body);
        out.extend_from_slice(&crc.finalize().to_be_bytes());
        out
    }

    #[test]
    fn jpeg_strips_app_com_thumbnail_and_tail_idempotently() {
        let mut jpg = vec![0xFF, 0xD8];
        // JFIF APP0 with fake 1x1 thumbnail (14 + 3 bytes).
        jpg.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x13]);
        jpg.extend_from_slice(b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x01\x01\xAA\xBB\xCC");
        // EXIF APP1.
        jpg.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x0A]);
        jpg.extend_from_slice(b"Exif\0\0XX");
        // XMP APP1.
        jpg.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x20]);
        jpg.extend_from_slice(b"http://ns.adobe.com/xap/1.0/\0Z");
        // ICC APP2.
        jpg.extend_from_slice(&[0xFF, 0xE2, 0x00, 0x0F]);
        jpg.extend_from_slice(b"ICC_PROFILE\0X");
        // Photoshop APP13.
        jpg.extend_from_slice(&[0xFF, 0xED, 0x00, 0x11]);
        jpg.extend_from_slice(b"Photoshop 3.0\0X");
        // Adobe APP14 with trailing garbage.
        jpg.extend_from_slice(&[0xFF, 0xEE, 0x00, 0x10]);
        jpg.extend_from_slice(b"Adobe\x00\x64\x00\x00\x00\x00\x00\xDE\xAD");
        // COM comment.
        jpg.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x07]);
        jpg.extend_from_slice(b"notes");
        // SOF0 + SOS + stuffed 0xFF00 + EOI + trailing payload.
        jpg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF,
            0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xFF, 0x00, 0x12, 0xFF, 0xD9,
            b'T', b'A', b'I', b'L',
        ]);
        let cleaned = strip_image_metadata(&jpg);
        assert!(cleaned.is_some());
        let cleaned = cleaned.unwrap_or_default();
        for gone in
            [b"Exif\0\0".as_slice(), b"xap/1.0", b"ICC_PROFILE", b"Photoshop", b"notes", b"TAIL"]
        {
            assert!(!contains_bytes(&cleaned, gone), "metadata survived");
        }
        assert!(contains_bytes(&cleaned, b"Adobe"));
        assert!(!contains_bytes(&cleaned, &[0xDE, 0xAD]));
        assert!(!contains_bytes(&cleaned, &[0xAA, 0xBB, 0xCC]));
        assert!(cleaned.ends_with(&[0xFF, 0xD9]));
        assert!(strip_image_metadata(&cleaned).is_none(), "must be idempotent");
    }

    #[test]
    fn png_strips_metadata_and_tail_idempotently() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&png_chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]));
        png.extend_from_slice(&png_chunk(b"eXIf", b"II*\0"));
        png.extend_from_slice(&png_chunk(b"tEXt", b"Author\0Alice"));
        png.extend_from_slice(&png_chunk(b"iCCP", b"prof\0\0"));
        png.extend_from_slice(&png_chunk(b"IDAT", &[0x78, 0x9C, 0x63, 0, 0, 0, 1, 0, 1]));
        png.extend_from_slice(&png_chunk(b"IEND", &[]));
        png.extend_from_slice(b"TRAILING");
        let cleaned = strip_image_metadata(&png);
        assert!(cleaned.is_some());
        let cleaned = cleaned.unwrap_or_default();
        for gone in [b"eXIf".as_slice(), b"Alice", b"iCCP", b"TRAILING"] {
            assert!(!contains_bytes(&cleaned, gone));
        }
        assert!(contains_bytes(&cleaned, b"IHDR"));
        assert!(contains_bytes(&cleaned, b"IDAT"));
        assert!(contains_bytes(&cleaned, b"IEND"));
        assert!(strip_image_metadata(&cleaned).is_none(), "must be idempotent");
    }

    #[test]
    fn gif_strips_comments_and_xmp_keeps_loop_and_gce() {
        let mut gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
        gif.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        // Comment extension.
        gif.extend_from_slice(&[0x21, 0xFE, 0x06]);
        gif.extend_from_slice(b"secret");
        gif.push(0);
        // XMP application extension.
        gif.extend_from_slice(&[0x21, 0xFF, 0x0B]);
        gif.extend_from_slice(b"XMP DataXMP");
        gif.extend_from_slice(&[0x03, b'x', b'm', b'p', 0x00]);
        // NETSCAPE2.0 looping extension (kept).
        gif.extend_from_slice(&[0x21, 0xFF, 0x0B]);
        gif.extend_from_slice(b"NETSCAPE2.0");
        gif.extend_from_slice(&[0x03, 0x01, 0x00, 0x00, 0x00]);
        // GCE (kept).
        gif.extend_from_slice(&[0x21, 0xF9, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00]);
        // Minimal 1x1 image + trailer + tail.
        gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0x02, 0x02, 0x44, 0x01, 0x00]);
        gif.extend_from_slice(&[0x3B, b'T', b'A', b'I', b'L']);
        let cleaned = strip_image_metadata(&gif);
        assert!(cleaned.is_some());
        let cleaned = cleaned.unwrap_or_default();
        assert!(!contains_bytes(&cleaned, b"secret"));
        assert!(!contains_bytes(&cleaned, b"XMP DataXMP"));
        assert!(!contains_bytes(&cleaned, b"TAIL"));
        assert!(contains_bytes(&cleaned, b"NETSCAPE2.0"));
        assert!(contains_bytes(&cleaned, &[0x21, 0xF9]));
        assert!(cleaned.ends_with(&[0x3B]));
        assert!(strip_image_metadata(&cleaned).is_none(), "must be idempotent");
    }

    #[test]
    fn bmp_truncates_tail_and_zeroes_reserved() {
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&66u32.to_le_bytes()); // inflated bfSize
        bmp.extend_from_slice(&[1, 2, 3, 4]); // non-zero reserved
        bmp.extend_from_slice(&54u32.to_le_bytes()); // bfOffBits
        bmp.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        bmp.extend_from_slice(&1i32.to_le_bytes()); // width
        bmp.extend_from_slice(&1i32.to_le_bytes()); // height
        bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp.extend_from_slice(&24u16.to_le_bytes()); // bpp
        bmp.extend_from_slice(&[0u8; 24]); // rest of DIB header
        bmp.extend_from_slice(&[0, 0, 255, 0]); // 1 pixel padded to 4 bytes
        bmp.extend_from_slice(b"HIDDEN_TAIL!");
        let cleaned = strip_image_metadata(&bmp);
        assert!(cleaned.is_some());
        let cleaned = cleaned.unwrap_or_default();
        assert_eq!(cleaned.len(), 58);
        assert_eq!(cleaned.get(2..6), Some(58u32.to_le_bytes().as_slice()));
        assert_eq!(cleaned.get(6..10), Some([0u8; 4].as_slice()));
        assert!(!contains_bytes(&cleaned, b"HIDDEN_TAIL"));
        assert!(strip_image_metadata(&cleaned).is_none(), "must be idempotent");
    }
}
