//! Standalone SVG security scanner and sterile SVG sanitizer.
//!
//! Used both for standalone `.svg` documents and (via the XML walker) for SVG
//! parts. All parsing goes through [`arca_container::xml`], so `DOCTYPE`
//! declarations, external entities, entity expansion, invalid control
//! characters, mismatched encoding declarations and excessive nesting are
//! rejected before any SVG-specific check runs.

use arca_container::xml::rewrite::{Action, AttrAction, rebuild_tag, rewrite};
use arca_container::xml::{self, SecureXmlReader, StartTag, XmlError, XmlEvent};

use crate::report::{RefKind, ThreatKind};
use crate::sanitize::{ActionKind, SanitizeAction, SanitizeError};
use crate::xmlwalk::{self, Ancestors, Visitor};
use crate::{Abort, Ctx, ScanPolicy, ooxml, url};

/// Upper bound on bytes inspected inside a single `<metadata>` subtree.
const MAX_METADATA_SNIPPET: usize = 4_096;
/// Upper bound on URLs extracted from a CSS block or attribute.
const MAX_CSS_URLS: usize = 32;
/// Upper bound on prolog constructs skipped by [`looks_like_svg`].
const MAX_PROLOG_STEPS: usize = 64;
/// Upper bound on recorded sanitize actions.
const MAX_SANITIZE_ACTIONS: usize = 4_096;

/// Elements dropped unconditionally by [`sanitize`] and flagged by [`scan`].
const ACTIVE_ELEMENTS: &[&str] =
    &["script", "foreignobject", "iframe", "object", "embed", "handler", "listener"];

/// SMIL animation elements that can mutate attributes or fire event triggers.
const SMIL_ELEMENTS: &[&str] =
    &["animate", "set", "animatetransform", "animatemotion", "animatecolor"];

/// Elements whose `href` / `xlink:href` / `src` may pull external resources.
const REF_ELEMENTS: &[&str] = &["use", "image", "feimage", "a", "script", "animate", "set"];

/// Safe inline raster image media types allowed in `data:` URIs (never SVG).
const SAFE_DATA_IMAGE_TYPES: &[&str] =
    &["image/png", "image/jpeg", "image/jpg", "image/gif", "image/webp", "image/bmp", "image/avif"];

/// Metadata element local names that indicate author/provenance metadata.
const METADATA_MARKERS: &[&str] = &[
    "rdf",
    "work",
    "agent",
    "creator",
    "author",
    "contributor",
    "publisher",
    "rights",
    "owner",
    "producer",
    "software",
    "date",
    "source",
    "relation",
    "license",
    "description",
    "subject",
    "title",
    "identifier",
    "format",
    "copyright",
    "email",
    "person",
];

/// Real HTML/SVG/SMIL event-handler attribute names (lowercase).
const EVENT_ATTRS: &[&str] = &[
    "onabort",
    "onactivate",
    "onafterprint",
    "onanimationcancel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "onauxclick",
    "onbeforeinput",
    "onbeforeprint",
    "onbeforetoggle",
    "onbeforeunload",
    "onbegin",
    "onblur",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncontextmenu",
    "oncopy",
    "oncut",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onend",
    "onended",
    "onerror",
    "onfocus",
    "onfocusin",
    "onfocusout",
    "onformdata",
    "ongotpointercapture",
    "onhashchange",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onlostpointercapture",
    "onmessage",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onmousewheel",
    "onpaste",
    "onpause",
    "onplay",
    "onplaying",
    "onpointercancel",
    "onpointerdown",
    "onpointerenter",
    "onpointerleave",
    "onpointermove",
    "onpointerout",
    "onpointerover",
    "onpointerup",
    "onpopstate",
    "onprogress",
    "onratechange",
    "onrepeat",
    "onreset",
    "onresize",
    "onscroll",
    "onsearch",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onselectionchange",
    "onselectstart",
    "onshow",
    "onslotchange",
    "onstalled",
    "onstorage",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    "ontouchcancel",
    "ontouchend",
    "ontouchmove",
    "ontouchstart",
    "ontransitioncancel",
    "ontransitionend",
    "ontransitionrun",
    "ontransitionstart",
    "onunload",
    "onvolumechange",
    "onwaiting",
    "onwheel",
    "onzoom",
];

/// Returns `true` if `text` is an XML document whose root element's local name
/// is `svg` (case-insensitive).
///
/// Skips an optional UTF-8 BOM, whitespace, XML declarations, processing
/// instructions, comments and a leading `DOCTYPE` (so SVG files carrying a
/// `DOCTYPE` are still routed to the SVG scanner and rejected as
/// `XmlEntityAttack`). HTML documents that merely embed an `<svg>` element
/// return `false` because their root element is `html`.
pub(crate) fn looks_like_svg(text: &str) -> bool {
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for _ in 0..MAX_PROLOG_STEPS {
        rest = rest.trim_start();
        let Some(after_lt) = rest.strip_prefix('<') else {
            return false;
        };
        if after_lt.starts_with('?') {
            let Some(end) = after_lt.find("?>") else {
                return false;
            };
            rest = after_lt.get(end + 2..).unwrap_or("");
            continue;
        }
        if let Some(comment) = after_lt.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                return false;
            };
            rest = comment.get(end + 3..).unwrap_or("");
            continue;
        }
        if after_lt.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("!doctype")) {
            let Some(next) = skip_doctype(after_lt) else {
                return false;
            };
            rest = next;
            continue;
        }
        if after_lt.starts_with('/') || after_lt.starts_with('!') {
            return false;
        }
        let name_end = after_lt
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(after_lt.len());
        let Some(qname) = after_lt.get(..name_end) else {
            return false;
        };
        if qname.is_empty()
            || !qname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return false;
        }
        let local = xml::local_of_name(qname);
        return local.eq_ignore_ascii_case("svg");
    }
    false
}

/// Skips past a `<!DOCTYPE ...>` declaration (including a quoted or bracketed
/// internal subset) so the root element after it can be inspected.
fn skip_doctype(after_lt: &str) -> Option<&str> {
    let mut i = 8usize;
    let bytes = after_lt.as_bytes();
    let mut in_subset = false;
    let mut quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => in_subset = true,
                b']' => in_subset = false,
                b'>' if !in_subset => return after_lt.get(i + 1..),
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Scans an SVG document (standalone or embedded as a package part).
pub(crate) fn scan(ctx: &mut Ctx<'_>, bytes: &[u8], loc: &str) -> Result<(), Abort> {
    let mut visitor = SvgVisitor {
        location: loc.to_owned(),
        metadata_depth: 0,
        metadata_has_marker: false,
        metadata_text: String::new(),
    };
    xmlwalk::walk(ctx, bytes, loc, &mut visitor)?;
    Ok(())
}

struct SvgVisitor {
    location: String,
    metadata_depth: usize,
    metadata_has_marker: bool,
    metadata_text: String,
}

impl SvgVisitor {
    fn check_uri(
        &self,
        ctx: &mut Ctx<'_>,
        attr: &str,
        value: &str,
        kind: RefKind,
        auto_load: bool,
    ) {
        let trimmed = value.trim();
        if trimmed.is_empty() || is_internal_fragment(trimmed) || is_safe_data_image_uri(trimmed) {
            return;
        }
        if is_dangerous_uri(trimmed) {
            ctx.report.add(
                ThreatKind::HtmlActiveContent,
                &self.location,
                format!("active or unsafe URI in SVG {attr} attribute"),
            );
            return;
        }
        if url::leaves_package(trimmed) {
            ooxml::record_external(ctx, trimmed, kind, auto_load, &self.location);
        }
    }

    fn check_css(&self, ctx: &mut Ctx<'_>, css: &str, source: &str) {
        let cleaned = strip_css_comments(css);
        let lower_compact = compact_ascii_lower(&cleaned);
        if lower_compact.contains("@import")
            || lower_compact.contains("expression(")
            || lower_compact.contains("behavior:")
            || lower_compact.contains("-moz-binding:")
            || lower_compact.contains("javascript:")
            || lower_compact.contains("vbscript:")
        {
            ctx.report.add(
                ThreatKind::HtmlActiveContent,
                &self.location,
                format!("active CSS construct in SVG {source}"),
            );
        }
        for target in extract_css_urls(&cleaned, MAX_CSS_URLS) {
            self.check_uri(ctx, source, &target, RefKind::Image, true);
        }
    }
}

impl Visitor for SvgVisitor {
    fn start(&mut self, ctx: &mut Ctx<'_>, e: &StartTag<'_>, _empty: bool, _anc: &Ancestors) {
        let local = xml::local_name(e).to_ascii_lowercase();

        if local == "metadata" {
            self.metadata_depth = self.metadata_depth.saturating_add(1);
            if self.metadata_depth == 1 {
                self.metadata_has_marker = false;
                self.metadata_text.clear();
            }
        } else if self.metadata_depth > 0 && METADATA_MARKERS.contains(&local.as_str()) {
            self.metadata_has_marker = true;
        }

        if ACTIVE_ELEMENTS.contains(&local.as_str()) {
            ctx.report.add(
                ThreatKind::HtmlActiveContent,
                &self.location,
                format!("<{local}> inside SVG image"),
            );
        }

        let is_smil = SMIL_ELEMENTS.contains(&local.as_str());
        let is_anchor = local == "a";
        let is_ref_elem = REF_ELEMENTS.contains(&local.as_str());

        for (k, v) in xml::attrs(e) {
            let lk = xml::split_qname(&k).1.to_ascii_lowercase();
            if is_event_attr(&lk) {
                ctx.report.add(
                    ThreatKind::HtmlActiveContent,
                    &self.location,
                    format!("event handler {lk} in SVG"),
                );
            }
            if is_smil && lk == "attributename" {
                let target = xml::local_of_name(v.trim()).to_ascii_lowercase();
                if matches!(target.as_str(), "href" | "src" | "action" | "formaction" | "style")
                    || is_event_attr(&target)
                {
                    ctx.report.add(
                        ThreatKind::HtmlActiveContent,
                        &self.location,
                        format!("SMIL <{local}> targets {target}"),
                    );
                }
            }
            if matches!(lk.as_str(), "href" | "src" | "action" | "formaction") {
                let (kind, auto_load) =
                    if is_anchor { (RefKind::Hyperlink, false) } else { (RefKind::Image, true) };
                if is_ref_elem || is_dangerous_uri(&v) || url::leaves_package(&v) {
                    self.check_uri(ctx, &lk, &v, kind, auto_load);
                }
            } else if matches!(lk.as_str(), "values" | "to" | "from") {
                for part in v.split(';') {
                    let p = part.trim();
                    if p.is_empty() {
                        continue;
                    }
                    if is_dangerous_uri(p) {
                        ctx.report.add(
                            ThreatKind::HtmlActiveContent,
                            &self.location,
                            format!("active or unsafe URI in SVG {lk} attribute"),
                        );
                    } else if is_smil
                        && !is_internal_fragment(p)
                        && !is_safe_data_image_uri(p)
                        && url::leaves_package(p)
                    {
                        ooxml::record_external(ctx, p, RefKind::Image, true, &self.location);
                    }
                }
            } else if lk == "style" {
                self.check_css(ctx, &v, "style attribute");
            } else if contains_script_scheme(&v) {
                ctx.report.add(
                    ThreatKind::HtmlActiveContent,
                    &self.location,
                    format!("script URL in the {lk} attribute of an SVG element"),
                );
            }
        }
    }

    fn text(&mut self, ctx: &mut Ctx<'_>, text: &str, anc: &Ancestors) {
        if self.metadata_depth > 0 && self.metadata_text.len() < MAX_METADATA_SNIPPET {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                let room = MAX_METADATA_SNIPPET.saturating_sub(self.metadata_text.len());
                self.metadata_text.push_str(arca_container::text::truncate_utf8(trimmed, room));
                self.metadata_text.push(' ');
            }
        }
        if anc.last().is_some_and(|a| a.eq_ignore_ascii_case("style")) {
            self.check_css(ctx, text, "<style> element");
        }
    }

    fn end(&mut self, ctx: &mut Ctx<'_>, local: &str, _anc: &Ancestors) {
        if local.eq_ignore_ascii_case("metadata") && self.metadata_depth > 0 {
            self.metadata_depth = self.metadata_depth.saturating_sub(1);
            if self.metadata_depth == 0 {
                let text = self.metadata_text.trim();
                let lower = text.to_ascii_lowercase();
                let looks_like_author = self.metadata_has_marker && !text.is_empty()
                    || lower.contains("creator")
                    || lower.contains("author")
                    || lower.contains("rdf:")
                    || lower.contains("copyright")
                    || lower.contains("inkscape")
                    || lower.contains("illustrator")
                    || lower.contains("figma")
                    || lower.contains('@');
                if looks_like_author {
                    let detail = arca_container::text::display_safe(text, 256);
                    ctx.report.add(
                        ThreatKind::AuthorMetadata,
                        &self.location,
                        if detail.is_empty() { "SVG <metadata> block".to_owned() } else { detail },
                    );
                }
                self.metadata_has_marker = false;
                self.metadata_text.clear();
            }
        }
    }
}

/// Produces a sterile UTF-8 copy of an SVG image using the span-preserving XML
/// rewriter.
///
/// Drops active elements (`<script>`, `<foreignObject>`, `<iframe>`, `<object>`,
/// `<embed>`, `<handler>`, `<listener>`), `<metadata>`, unsafe `<style>` blocks,
/// `xml-stylesheet` processing instructions, comments, dangerous SMIL
/// animations, all `on*` attributes, external/script/non-image-`data:` URI
/// attributes and unsafe CSS `style` declarations.
///
/// # Errors
/// Returns [`SanitizeError::Rejected`] if the input fails hardened XML
/// validation (such as `DOCTYPE`, undefined entities or bad encoding),
/// [`SanitizeError::Rebuild`] if rewriting fails, or
/// [`SanitizeError::Verification`] if the rebuilt XML fails re-validation.
pub fn sanitize(
    bytes: &[u8],
    policy: &ScanPolicy,
) -> Result<(Vec<u8>, Vec<SanitizeAction>), SanitizeError> {
    let decoded = xml::decode_xml_bytes(bytes, &policy.xml)
        .map_err(|e| SanitizeError::Rejected(e.to_string()))?;
    let unsafe_styles = collect_unsafe_styles(&decoded, policy.xml)
        .map_err(|e| SanitizeError::Rejected(e.to_string()))?;

    let mut actions: Vec<SanitizeAction> = Vec::new();
    let mut style_index = 0usize;

    let rewritten = rewrite(&decoded, policy.xml, |item, _| match &item.event {
        XmlEvent::DocType => Err(XmlError::DoctypeForbidden),
        XmlEvent::PI(pi) if pi.target().eq_ignore_ascii_case("xml-stylesheet") => {
            push_action(&mut actions, ActionKind::RemovedExternalReference, "xml-stylesheet");
            Ok(Action::Drop)
        }
        XmlEvent::Comment(_) => {
            push_action(&mut actions, ActionKind::StrippedMetadata, "XML comment");
            Ok(Action::Drop)
        }
        XmlEvent::Start(e) => {
            let local = xml::local_name(e).to_ascii_lowercase();
            if is_dropped_element(&local) {
                let kind = if local == "metadata" {
                    ActionKind::StrippedMetadata
                } else {
                    ActionKind::RemovedElement
                };
                push_action(&mut actions, kind, format!("<{local}>"));
                return Ok(Action::Drop);
            }
            if local == "style" {
                let drop_style = unsafe_styles.get(style_index).copied().unwrap_or(true);
                style_index = style_index.saturating_add(1);
                if drop_style {
                    push_action(&mut actions, ActionKind::RemovedElement, "<style>");
                    return Ok(Action::Drop);
                }
            }
            if is_unsafe_smil(e, &local) {
                push_action(&mut actions, ActionKind::RemovedElement, format!("<{local}>"));
                return Ok(Action::Drop);
            }
            Ok(rewrite_tag_action(e, false, &mut actions))
        }
        XmlEvent::Empty(e) => {
            let local = xml::local_name(e).to_ascii_lowercase();
            if is_dropped_element(&local) {
                let kind = if local == "metadata" {
                    ActionKind::StrippedMetadata
                } else {
                    ActionKind::RemovedElement
                };
                push_action(&mut actions, kind, format!("<{local}>"));
                return Ok(Action::Drop);
            }
            if is_unsafe_smil(e, &local) {
                push_action(&mut actions, ActionKind::RemovedElement, format!("<{local}>"));
                return Ok(Action::Drop);
            }
            Ok(rewrite_tag_action(e, true, &mut actions))
        }
        _ => Ok(Action::Keep),
    })
    .map_err(|e| SanitizeError::Rebuild(e.to_string()))?;

    let final_xml = xml::declare_utf8(&rewritten).into_owned();
    xml::validate_document(&final_xml, policy.xml)
        .map_err(|e| SanitizeError::Verification(e.to_string()))?;
    Ok((final_xml.into_bytes(), actions))
}

/// First pass: identifies which `<style>` elements (outside dropped subtrees)
/// carry unsafe CSS constructs or non-fragment `url(...)` references.
fn collect_unsafe_styles(src: &str, limits: xml::XmlLimits) -> Result<Vec<bool>, XmlError> {
    let mut reader = SecureXmlReader::new(src, limits)?;
    let mut out = Vec::new();
    let mut drop_depth: Option<usize> = None;
    let mut style_depth: Option<usize> = None;
    let mut buf = String::new();
    while let Some(item) = reader.next_item()? {
        if let Some(d) = drop_depth {
            if matches!(item.event, XmlEvent::End(_)) && item.depth == d {
                drop_depth = None;
            }
            continue;
        }
        match &item.event {
            XmlEvent::Start(e) => {
                let local = xml::local_name(e).to_ascii_lowercase();
                if is_dropped_element(&local) || is_unsafe_smil(e, &local) {
                    drop_depth = Some(item.depth);
                } else if local == "style" {
                    style_depth = Some(item.depth);
                    buf.clear();
                }
            }
            XmlEvent::End(_) => {
                if style_depth == Some(item.depth) {
                    out.push(css_is_unsafe(&buf));
                    style_depth = None;
                    buf.clear();
                }
            }
            XmlEvent::Text(_) | XmlEvent::CData(_)
                if style_depth.is_some() && buf.len() < 1 << 20 =>
            {
                xml::push_text(&item.event, &mut buf);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn is_dropped_element(local: &str) -> bool {
    ACTIVE_ELEMENTS.contains(&local) || local == "metadata"
}

fn is_unsafe_smil(e: &StartTag<'_>, local: &str) -> bool {
    if !SMIL_ELEMENTS.contains(&local) {
        return false;
    }
    for (k, v) in xml::attrs(e) {
        let lk = xml::split_qname(&k).1.to_ascii_lowercase();
        if lk == "attributename" {
            let target = xml::local_of_name(v.trim()).to_ascii_lowercase();
            if matches!(target.as_str(), "href" | "src" | "action" | "formaction" | "style")
                || is_event_attr(&target)
            {
                return true;
            }
        }
        if matches!(lk.as_str(), "href" | "src" | "to" | "from" | "values") {
            for part in v.split(';') {
                let p = part.trim();
                if !p.is_empty() && is_unsafe_attr_uri(p) {
                    return true;
                }
            }
        }
    }
    false
}

fn rewrite_tag_action(e: &StartTag<'_>, empty: bool, actions: &mut Vec<SanitizeAction>) -> Action {
    let mut changed = false;
    let rebuilt = rebuild_tag(e, empty, |_prefix, local, val| {
        let lk = local.to_ascii_lowercase();
        if lk.len() > 2 && lk.starts_with("on") {
            changed = true;
            push_action(actions, ActionKind::RemovedElement, format!("attribute {lk}"));
            return AttrAction::Drop;
        }
        if matches!(lk.as_str(), "href" | "src" | "action" | "formaction")
            && is_unsafe_attr_uri(val)
        {
            changed = true;
            push_action(actions, ActionKind::RemovedExternalReference, format!("attribute {lk}"));
            return AttrAction::Drop;
        }
        if matches!(lk.as_str(), "values" | "to" | "from")
            && val.split(';').any(|part| is_dangerous_uri(part.trim()))
        {
            changed = true;
            push_action(actions, ActionKind::RemovedElement, format!("attribute {lk}"));
            return AttrAction::Drop;
        }
        if lk == "style" && css_is_unsafe(val) {
            changed = true;
            match filter_safe_style(val) {
                Some(cleaned) => {
                    push_action(actions, ActionKind::RemovedElement, "unsafe style property");
                    return AttrAction::Set(cleaned);
                }
                None => {
                    push_action(actions, ActionKind::RemovedElement, "attribute style");
                    return AttrAction::Drop;
                }
            }
        }
        if contains_script_scheme(val) {
            changed = true;
            push_action(actions, ActionKind::RemovedElement, format!("attribute {lk}"));
            return AttrAction::Drop;
        }
        AttrAction::Keep
    });
    if changed { Action::Replace(rebuilt) } else { Action::Keep }
}

fn push_action(actions: &mut Vec<SanitizeAction>, kind: ActionKind, target: impl Into<String>) {
    if actions.len() < MAX_SANITIZE_ACTIONS {
        actions.push(SanitizeAction { kind, target: target.into() });
    }
}

fn is_event_attr(local_lower: &str) -> bool {
    EVENT_ATTRS.contains(&local_lower)
}

fn is_internal_fragment(val: &str) -> bool {
    let t = val.trim();
    t.starts_with('#') && !t.bytes().any(|b| b < 0x20 || b == 0x7F)
}

fn is_safe_data_image_uri(val: &str) -> bool {
    let compact = compact_ascii_lower(val);
    let Some(rest) = compact.strip_prefix("data:") else {
        return false;
    };
    SAFE_DATA_IMAGE_TYPES.iter().any(|mime| {
        rest.strip_prefix(mime)
            .is_some_and(|after| after.starts_with(';') || after.starts_with(','))
    })
}

fn is_dangerous_uri(val: &str) -> bool {
    let compact = compact_ascii_lower(val);
    if compact.starts_with("javascript:")
        || compact.starts_with("vbscript:")
        || compact.starts_with("livescript:")
        || compact.starts_with("mocha:")
        || compact.contains("javascript:")
        || compact.contains("vbscript:")
    {
        return true;
    }
    if compact.starts_with("data:") && !is_safe_data_image_uri(val) {
        return true;
    }
    false
}

fn is_unsafe_attr_uri(val: &str) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() || is_internal_fragment(trimmed) || is_safe_data_image_uri(trimmed) {
        return false;
    }
    is_dangerous_uri(trimmed) || url::leaves_package(trimmed)
}

fn contains_script_scheme(val: &str) -> bool {
    let compact = compact_ascii_lower(val);
    compact.contains("javascript:") || compact.contains("vbscript:")
}

fn compact_ascii_lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !c.is_ascii_control() && !c.is_ascii_whitespace() {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        if let Some(before) = rest.get(..start) {
            out.push_str(before);
        }
        let after = rest.get(start + 2..).unwrap_or("");
        match after.find("*/") {
            Some(end) => {
                out.push(' ');
                rest = after.get(end + 2..).unwrap_or("");
            }
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn extract_css_urls(css: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let lower = css.to_ascii_lowercase();
    let mut pos = 0usize;
    while out.len() < max {
        let Some(rel) = lower.get(pos..).and_then(|s| s.find("url(")) else {
            break;
        };
        let at = pos + rel + 4;
        let Some(tail) = css.get(at..) else {
            break;
        };
        let Some(close) = tail.find(')') else {
            break;
        };
        let inner =
            tail.get(..close).unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if !inner.is_empty() && !out.iter().any(|u| u == inner) {
            out.push(inner.to_owned());
        }
        pos = at + close + 1;
    }
    let mut ipos = 0usize;
    while out.len() < max {
        let Some(rel) = lower.get(ipos..).and_then(|s| s.find("@import")) else {
            break;
        };
        let at = ipos + rel + 7;
        let Some(tail) = css.get(at..).map(str::trim_start) else {
            break;
        };
        if let Some(q) = tail.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let body = tail.get(1..).unwrap_or("");
            if let Some(end) = body.find(q)
                && let Some(target) = body.get(..end).map(str::trim)
                && !target.is_empty()
                && !out.iter().any(|u| u == target)
            {
                out.push(target.to_owned());
            }
        }
        ipos = at;
    }
    out
}

fn css_is_unsafe(css: &str) -> bool {
    let cleaned = strip_css_comments(css);
    let compact = compact_ascii_lower(&cleaned);
    if compact.contains("@import")
        || compact.contains("expression(")
        || compact.contains("behavior:")
        || compact.contains("-moz-binding:")
        || compact.contains("javascript:")
        || compact.contains("vbscript:")
    {
        return true;
    }
    extract_css_urls(&cleaned, MAX_CSS_URLS).iter().any(|u| is_unsafe_attr_uri(u))
}

fn filter_safe_style(css: &str) -> Option<String> {
    let cleaned = strip_css_comments(css);
    let mut kept = Vec::new();
    for decl in cleaned.split(';') {
        let d = decl.trim();
        if d.is_empty() {
            continue;
        }
        if !css_is_unsafe(d) {
            kept.push(d);
        }
    }
    if kept.is_empty() { None } else { Some(kept.join("; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Verdict;

    fn scan_svg_bytes(bytes: &[u8]) -> crate::report::XRayReport {
        let policy = ScanPolicy::default();
        let mut ctx = Ctx {
            policy: &policy,
            budget: arca_container::InflateBudget::new(
                policy.inflate_budget,
                policy.aggregate_ratio,
                16 << 20,
            ),
            report: crate::report::ReportBuilder::new(policy.max_findings),
            depth: 0,
            top_format: crate::format::FileFormat::PlainText,
            attr_collisions: true,
        };
        let rejection = match scan(&mut ctx, bytes, "test.svg") {
            Ok(()) => None,
            Err(abort) => {
                ctx.report.add_with(
                    abort.kind,
                    crate::report::Severity::High.max(abort.kind.default_severity()),
                    &abort.location,
                    abort.reason.clone(),
                );
                Some(abort.reason)
            }
        };
        crate::finish(ctx, crate::format::FileFormat::PlainText, rejection, String::new())
    }

    #[test]
    fn looks_like_svg_distinguishes_svg_from_html() {
        assert!(looks_like_svg(r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#));
        assert!(looks_like_svg(
            "\u{FEFF}  <?xml version=\"1.0\"?>\n<!-- c -->\n<SVG width=\"10\"></SVG>"
        ));
        assert!(looks_like_svg(r#"<?xml-stylesheet type="text/xsl" href="x.xsl"?><svg/>"#));
        assert!(looks_like_svg(r#"<!DOCTYPE svg [<!ENTITY x "y">]><svg>&x;</svg>"#));
        assert!(looks_like_svg(r#"<svg:svg xmlns:svg="http://www.w3.org/2000/svg"/>"#));

        assert!(!looks_like_svg(""));
        assert!(!looks_like_svg("plain text <svg/>"));
        assert!(!looks_like_svg("<!DOCTYPE html><html><body><svg/></body></html>"));
        assert!(!looks_like_svg("<html><svg/></html>"));
        assert!(!looks_like_svg("<svgfoo/>"));
    }

    #[test]
    fn scan_detects_script_events_and_foreign_object() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)">
            <script>alert(2)</script>
            <foreignObject><div>hi</div></foreignObject>
            <a href="javascript:alert(3)"><text>click</text></a>
        </svg>"#;
        let report = scan_svg_bytes(svg);
        assert_eq!(report.verdict, Verdict::ActiveContentNeutralized);
        let active =
            report.findings.iter().filter(|f| f.kind == ThreatKind::HtmlActiveContent).count();
        assert!(active >= 4, "expected >= 4 active findings, got {active}");
    }

    #[test]
    fn scan_rejects_doctype_xxe() {
        let svg = br#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg><text>&xxe;</text></svg>"#;
        let report = scan_svg_bytes(svg);
        assert_eq!(report.verdict, Verdict::Rejected);
        assert!(report.findings.iter().any(|f| f.kind == ThreatKind::XmlEntityAttack));
    }

    #[test]
    fn scan_detects_external_refs_and_css_urls() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
            <style>.bg { background: url(https://evil.example/t.png); }</style>
            <image xlink:href="https://evil.example/p.png" width="10" height="10"/>
            <use href="#local-icon"/>
            <rect width="10" height="10" style="fill: url(#grad); stroke: #0B6B63"/>
        </svg>"##;
        let report = scan_svg_bytes(svg);
        assert_eq!(report.verdict, Verdict::HiddenTrackers);
        assert!(report.external_refs.len() >= 2);
    }

    #[test]
    fn scan_detects_smil_and_metadata() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg">
            <metadata><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><dc:creator>Alice</dc:creator></rdf:RDF></metadata>
            <animate attributeName="href" to="javascript:alert(1)"/>
            <title>Chart Title</title>
        </svg>"#;
        let report = scan_svg_bytes(svg);
        assert!(report.findings.iter().any(|f| f.kind == ThreatKind::HtmlActiveContent));
        assert!(report.findings.iter().any(|f| f.kind == ThreatKind::AuthorMetadata));
    }

    #[test]
    fn sanitize_strips_active_content_and_preserves_shapes() {
        let svg = br##"<?xml version="1.0" encoding="UTF-8"?>
<!-- author comment -->
<?xml-stylesheet type="text/xsl" href="https://evil.example/s.xsl"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" onload="alert(1)" viewBox="0 0 100 100">
  <metadata><dc:creator>Alice</dc:creator></metadata>
  <script>alert(2)</script>
  <foreignObject><div>bad</div></foreignObject>
  <style>.x { background: url(https://evil.example/bg.png); }</style>
  <style>.ok { fill: #0B6B63; }</style>
  <rect x="10" y="10" width="80" height="80" style="fill: #0B6B63; background: url(https://evil.example/p.png)" onclick="x()"/>
  <image xlink:href="https://evil.example/t.png" width="5" height="5"/>
  <image href="data:image/png;base64,iVBORw0KGgo=" width="5" height="5"/>
  <image href="data:image/svg+xml,&lt;svg onload=alert(1)/&gt;" width="5" height="5"/>
  <use href="#shape"/>
  <animate attributeName="href" to="javascript:alert(9)"/>
</svg>"##;
        let (clean, actions) = sanitize(svg, &ScanPolicy::default()).unwrap();
        let out = core::str::from_utf8(&clean).unwrap();
        assert!(!actions.is_empty());
        assert!(!out.contains("<script"));
        assert!(!out.contains("<foreignObject"));
        assert!(!out.contains("<metadata"));
        assert!(!out.contains("author comment"));
        assert!(!out.contains("xml-stylesheet"));
        assert!(!out.contains("onload"));
        assert!(!out.contains("onclick"));
        assert!(!out.contains("evil.example"));
        assert!(!out.contains("image/svg+xml"));
        assert!(!out.contains("javascript:"));
        assert!(out.contains(".ok { fill: #0B6B63; }"));
        assert!(out.contains("fill: #0B6B63"));
        assert!(out.contains("data:image/png;base64,iVBORw0KGgo="));
        assert!(out.contains("href=\"#shape\""));
        assert!(out.contains("<rect"));
    }

    #[test]
    fn sanitize_rejects_doctype() {
        let svg = br#"<!DOCTYPE svg [<!ENTITY a "b">]><svg/>"#;
        let err = sanitize(svg, &ScanPolicy::default()).unwrap_err();
        assert!(matches!(err, SanitizeError::Rejected(_)));
    }
}
