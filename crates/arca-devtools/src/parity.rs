// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! `check-parity`: verifies version, ABI, format, and preview notice-detail parity across the
//! Rust workspace, Android app, iOS tree (when present), and release docs.
//!
//! Without `--strict`, upcoming parity gaps (missing `app/`, missing release notes, or Wave 6
//! formats absent from Android labels/capabilities) are reported as pending items while invariant
//! mismatches fail immediately. With `--strict`, pending items also fail.
//!
//! Note: `core/Fmt.java` holds formatting helpers rather than a format registry, so Wave 6 format
//! parity checks `FileFormat` (Rust), `strings_labels.xml`, and `Capabilities.java`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::dom::{self, Element};
use crate::resources::snake;
use crate::util::{parse_args, read_file, read_text, say, walk_files};

const WAVE6_FORMATS: &[&str] =
    &["Svg", "Eml", "Webp", "Tiff", "Smil", "Vcard", "Icalendar", "MediaContainer"];
const SCAN_ONLY_FORMATS: &[&str] = &["MediaContainer"];
const APPLE_PLIST_DOCTYPE: &str =
    r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#;
const MAX_NOTICE_SLUG: usize = 56;
const ANDROID_MANIFEST: &str = "android/app/src/main/AndroidManifest.xml";
const ANDROID_LABELS_EN: &str = "android/app/src/main/res/values/strings_labels.xml";
const ANDROID_LABELS_RU: &str = "android/app/src/main/res/values-ru/strings_labels.xml";
const ANDROID_CAPABILITIES: &str =
    "android/app/src/main/java/org/arca/viewer/core/Capabilities.java";
const ANDROID_NOTICES_EN: &str = "android/app/src/main/res/values/strings_notices.xml";
const ANDROID_NOTICES_RU: &str = "android/app/src/main/res/values-ru/strings_notices.xml";
const NOTICE_DETAILS_LIST: &str = "android/core-test/notice_details.txt";
const ABI_LIB: &str = "crates/arca-abi/src/lib.rs";
const XRAY_FORMAT: &str = "crates/arca-xray/src/format.rs";

#[derive(Default)]
struct Report {
    problems: Vec<String>,
    pending: Vec<String>,
}

/// Runs `check-parity <repo-root> [--strict]`.
///
/// # Errors
/// Invalid arguments or a failed parity check.
pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &[], &["strict"])?;
    let [root_arg] = parsed.pos.as_slice() else {
        return Err("usage: check-parity <repo-root> [--strict]".to_owned());
    };
    let strict = parsed.flag("strict");
    let report = check_repo(Path::new(root_arg));
    let tag = if strict { "error (strict)" } else { "pending" };
    for item in &report.pending {
        say(&format!("{tag}: {item}"));
    }
    let mut errors = report.problems;
    if strict {
        errors.extend(report.pending.iter().cloned());
    }
    if errors.is_empty() {
        say(&format!("parity: ok ({} pending)", report.pending.len()));
        return Ok(());
    }
    Err(errors.join("\n"))
}

fn check_repo(root: &Path) -> Report {
    let mut report = Report::default();
    check_versions(root, &mut report);
    check_abi_version(root, &mut report);
    check_formats(root, &mut report);
    check_notice_details(root, &mut report);
    report
}

fn walk_or_push(dir: &Path, report: &mut Report) -> Vec<PathBuf> {
    walk_files(dir).unwrap_or_else(|e| {
        report.problems.push(e);
        Vec::new()
    })
}

fn read_or_push(path: &Path, report: &mut Report) -> Option<String> {
    read_text(path).map_err(|e| report.problems.push(e)).ok()
}

fn strings_or_push(path: &Path, report: &mut Report) -> Option<BTreeMap<String, String>> {
    parse_strings_file(path).map_err(|e| report.problems.push(e)).ok()
}

// ---- workspace / platform versions ----------------------------------------------------------

fn check_versions(root: &Path, report: &mut Report) {
    let Some(cargo_text) = read_or_push(&root.join("Cargo.toml"), report) else { return };
    let Some(ws_ver) = parse_workspace_version(&cargo_text) else {
        report.problems.push("Cargo.toml: [workspace.package] version not found".to_owned());
        return;
    };
    if let Some(e) = check_manifest_version(&root.join(ANDROID_MANIFEST), &ws_ver) {
        report.problems.push(e);
    }
    let ios_dir = root.join("app");
    if ios_dir.is_dir() {
        check_ios_versions(&ios_dir, &ws_ver, report);
    } else {
        report.pending.push("app/: directory not present yet".to_owned());
    }
    if !root.join(format!("docs/releases/v{ws_ver}.md")).is_file() {
        report.pending.push(format!("docs/releases/v{ws_ver}.md: release notes missing"));
    }
}

fn check_manifest_version(path: &Path, ws_ver: &str) -> Option<String> {
    let doc = match read_file(path).and_then(|b| dom::parse(&b)) {
        Ok(d) => d,
        Err(e) => return Some(e),
    };
    if doc.name != "manifest" {
        return Some(format!("{ANDROID_MANIFEST}: root is <{}>, not <manifest>", doc.name));
    }
    match doc.attr("android:versionName") {
        Some(v) if v == ws_ver => None,
        Some(v) => Some(format!("{ANDROID_MANIFEST}: android:versionName={v} != {ws_ver}")),
        None => Some(format!("{ANDROID_MANIFEST}: missing android:versionName")),
    }
}

fn check_ios_versions(ios_dir: &Path, ws_ver: &str, report: &mut Report) {
    let mut found = false;
    for path in walk_or_push(ios_dir, report) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let disp = path.display();
        if name == "Info.plist" {
            let Ok(doc) = read_file(&path)
                .map(strip_apple_plist_doctype)
                .and_then(|b| dom::parse(&b))
                .map_err(|e| report.problems.push(format!("{disp}: {e}")))
            else {
                continue;
            };
            if let Some(v) = plist_string(&doc, "CFBundleShortVersionString") {
                found = true;
                if !(v.starts_with("$(") && v.ends_with(')')) && v != ws_ver {
                    report
                        .problems
                        .push(format!("{disp}: CFBundleShortVersionString={v} != {ws_ver}"));
                }
            }
        } else if name == "project.yml"
            && let Some(text) = read_or_push(&path, report)
        {
            for v in yaml_values(&text, "MARKETING_VERSION") {
                found = true;
                if v != ws_ver {
                    report.problems.push(format!("{disp}: MARKETING_VERSION={v} != {ws_ver}"));
                }
            }
        }
    }
    if !found {
        report.pending.push("app/: no CFBundleShortVersionString or MARKETING_VERSION".to_owned());
    }
}

/// Removes at most one exact standard Apple plist `<!DOCTYPE ...>` line (no internal subset)
/// so `arca-container`'s strict XML reader can inspect `Info.plist` files without relaxing its
/// rejection of arbitrary `DOCTYPE` declarations.
fn strip_apple_plist_doctype(bytes: Vec<u8>) -> Vec<u8> {
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => return e.into_bytes(),
    };
    let mut out = String::with_capacity(text.len());
    let mut removed = false;
    for chunk in text.split_inclusive('\n') {
        if !removed && chunk.trim() == APPLE_PLIST_DOCTYPE {
            removed = true;
            if chunk.ends_with('\n') {
                out.push('\n');
            }
            continue;
        }
        out.push_str(chunk);
    }
    out.into_bytes()
}

fn parse_workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_section = false;
    for raw in cargo_toml.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == "[workspace.package]";
        } else if in_section
            && let Some((key, rest)) = line.split_once('=')
            && key.trim() == "version"
            && let Some(after) = rest.trim().strip_prefix('"')
            && let Some((ver, _)) = after.split_once('"')
        {
            return Some(ver.to_owned());
        }
    }
    None
}

fn plist_string<'a>(el: &'a Element, key: &str) -> Option<&'a str> {
    if el.name == "dict" {
        let mut iter = el.children.iter();
        while let Some(k) = iter.next() {
            if k.name == "key"
                && k.text.trim() == key
                && let Some(v) = iter.next()
                && v.name == "string"
            {
                return Some(v.text.trim());
            }
        }
    }
    el.children.iter().find_map(|c| plist_string(c, key))
}

fn yaml_values(text: &str, key: &str) -> Vec<String> {
    text.lines()
        .filter_map(|raw| {
            let (k, rest) = raw.split('#').next().unwrap_or_default().trim().split_once(':')?;
            let v = rest.trim().trim_matches('"').trim_matches('\'');
            (k.trim() == key && !v.is_empty()).then(|| v.to_owned())
        })
        .collect()
}

// ---- ABI_VERSION sync -----------------------------------------------------------------------

fn check_abi_version(root: &Path, report: &mut Report) {
    let Some(text) = read_or_push(&root.join(ABI_LIB), report) else { return };
    let Some(expected) = parse_rust_abi_version(&text) else {
        report.problems.push(format!("{ABI_LIB}: pub const ABI_VERSION not found"));
        return;
    };
    let targets: [(&str, &[&str]); 2] =
        [("android", &["java", "kt", "c", "h"]), ("app", &["swift", "h", "m", "mm", "c"])];
    for (dir_name, exts) in targets {
        let dir = root.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        for path in walk_or_push(&dir, report) {
            if !path.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e)) {
                continue;
            }
            let Ok(src) = read_text(&path) else { continue };
            for found in parse_platform_abi_versions(&src) {
                if found != expected {
                    report.problems.push(format!(
                        "{}: ABI_VERSION={found} != {ABI_LIB} ({expected})",
                        path.display()
                    ));
                }
            }
        }
    }
}

fn parse_rust_abi_version(text: &str) -> Option<u64> {
    text.lines().find_map(|raw| {
        let line = raw.split("//").next().unwrap_or_default().trim();
        let after = line.strip_prefix("pub const ABI_VERSION")?;
        if after.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        leading_uint(after.split_once('=')?.1.trim_start())
    })
}

fn parse_platform_abi_versions(src: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for raw in src.lines() {
        let line = raw.split("//").next().unwrap_or_default().trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("/*") {
            continue;
        }
        if let Some(after) = line.strip_prefix("#define")
            && let Some(rest) = after.trim_start().strip_prefix("ARCA_ABI_VERSION")
            && rest.chars().next().is_some_and(char::is_whitespace)
            && let Some(n) = leading_uint(rest.trim_start())
        {
            out.push(n);
            continue;
        }
        for name in ["ARCA_ABI_VERSION", "ABI_VERSION"] {
            let Some((before, after)) = line.split_once(name) else { continue };
            if before.chars().last().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                || before.contains('"')
            {
                continue;
            }
            let rest = after.trim_start();
            let rest = rest.strip_prefix(':').map_or(rest, |t| {
                t.trim_start()
                    .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
                    .trim_start()
            });
            let Some(rhs) = rest.strip_prefix('=') else { continue };
            if !rhs.starts_with('=')
                && let Some(n) = leading_uint(rhs.trim_start())
            {
                out.push(n);
                break;
            }
        }
    }
    out
}

fn leading_uint(s: &str) -> Option<u64> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit() || *c == '_').collect();
    (!digits.is_empty()).then(|| digits.replace('_', "").parse::<u64>().ok()).flatten()
}

// ---- Wave 6 format parity -------------------------------------------------------------------

fn check_formats(root: &Path, report: &mut Report) {
    let Some(text) = read_or_push(&root.join(XRAY_FORMAT), report) else { return };
    let variants = parse_enum_variants(&text, "pub enum FileFormat {");
    if variants.is_empty() {
        report.problems.push(format!("{XRAY_FORMAT}: pub enum FileFormat not found"));
        return;
    }
    for &fmt in WAVE6_FORMATS {
        if !variants.contains(fmt) {
            report.problems.push(format!("{XRAY_FORMAT}: missing FileFormat::{fmt}"));
        }
    }
    for rel in [ANDROID_LABELS_EN, ANDROID_LABELS_RU] {
        let Some(map) = strings_or_push(&root.join(rel), report) else { continue };
        for &fmt in WAVE6_FORMATS {
            let key = format!("format_{}", snake(fmt));
            if !map.contains_key(&key) {
                report.pending.push(format!("{rel}: missing string {key}"));
            }
        }
    }
    if let Some(src) = read_or_push(&root.join(ANDROID_CAPABILITIES), report) {
        let code: String = src.lines().filter_map(|l| l.split("//").next()).collect();
        for &fmt in WAVE6_FORMATS {
            if SCAN_ONLY_FORMATS.contains(&fmt) {
                continue;
            }
            let needle = format!("\"{fmt}\"");
            if !code.contains(&needle) {
                report.pending.push(format!("{ANDROID_CAPABILITIES}: missing entry {needle}"));
            }
        }
    }
}

fn parse_enum_variants(text: &str, header: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(at) = text.find(header) else { return out };
    let tail = text.get(at + header.len()..).unwrap_or_default();
    let mut depth = 1i64;
    let end = tail
        .char_indices()
        .find_map(|(i, c)| {
            depth += i64::from(c == '{') - i64::from(c == '}');
            (depth == 0).then_some(i)
        })
        .unwrap_or(tail.len());
    for raw in tail.get(..end).unwrap_or_default().lines() {
        let s = raw.trim();
        if s.is_empty() || s.starts_with("//") || s.starts_with('#') {
            continue;
        }
        let ident: String = s.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        let next = s.get(ident.len()..).and_then(|r| r.chars().next());
        if !ident.is_empty() && matches!(next, Some(',' | '=' | '(' | '{') | None) {
            out.insert(ident);
        }
    }
    out
}

// ---- notice_details parity ------------------------------------------------------------------

fn check_notice_details(root: &Path, report: &mut Report) {
    let en = strings_or_push(&root.join(ANDROID_NOTICES_EN), report);
    let ru = strings_or_push(&root.join(ANDROID_NOTICES_RU), report);
    let (Some(en), Some(ru)) = (en, ru) else { return };
    for key in en.keys().filter(|k| !ru.contains_key(*k)) {
        report.problems.push(format!("{ANDROID_NOTICES_RU}: missing {key}"));
    }
    for key in ru.keys().filter(|k| !en.contains_key(*k)) {
        report.problems.push(format!("{ANDROID_NOTICES_EN}: missing {key}"));
    }
    let Some(list_text) = read_or_push(&root.join(NOTICE_DETAILS_LIST), report) else { return };
    for raw in list_text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some((k, d)) = raw.split_once('|').map(|(a, b)| (a.trim(), b.trim())) else {
            report.problems.push(format!("{NOTICE_DETAILS_LIST}: invalid line {raw:?}"));
            continue;
        };
        if k.is_empty() || d.is_empty() {
            report.problems.push(format!("{NOTICE_DETAILS_LIST}: invalid line {raw:?}"));
            continue;
        }
        let key = notice_key(if k == "*" { "HiddenShown" } else { k }, d);
        let (ev, rv) = (en.get(&key), ru.get(&key));
        if ev.is_none() {
            report.problems.push(format!("{ANDROID_NOTICES_EN}: lacks {key} for {raw}"));
        }
        if rv.is_none() {
            report.problems.push(format!("{ANDROID_NOTICES_RU}: lacks {key} for {raw}"));
        }
        if d.contains("{}")
            && let (Some(e), Some(r)) = (ev, rv)
            && (!e.contains("%1$s") || !r.contains("%1$s"))
        {
            report.problems.push(format!("{key}: placeholder %1$s missing for {raw}"));
        }
    }
}

fn parse_strings_file(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let root = dom::parse(&read_file(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = BTreeMap::new();
    for el in &root.children {
        if el.name == "string"
            && let Some(name) = el.attr("name")
        {
            out.insert(name.to_owned(), el.text.clone());
        }
    }
    Ok(out)
}

/// Mirror of `org.arca.viewer.core.NoticeDetails.key`.
fn notice_key(kind: &str, detail: &str) -> String {
    let group = if matches!(kind, "HiddenShown" | "HiddenOmitted") {
        "hidden".to_owned()
    } else {
        snake(kind)
    };
    let (mut slug, mut gap) = (String::new(), false);
    for ch in detail.replace("{}", " n ").chars() {
        if slug.len() >= MAX_NOTICE_SLUG {
            break;
        }
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !slug.is_empty() {
                slug.push('_');
            }
            gap = false;
            slug.push(c);
        } else {
            gap = true;
        }
    }
    format!("notice_d_{group}_{slug}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn make_fixture(version: &str, android_ver: &str, abi_rust: u64, abi_plat: u64) -> TempDir {
        let t = TempDir::new("parity");
        t.write("Cargo.toml", &format!("[workspace.package]\nversion = \"{version}\"\n"));
        t.write(ANDROID_MANIFEST, &format!(r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" android:versionName="{android_ver}"/>"#));
        t.write("app/App/Info.plist", &format!(r#"<plist><dict><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"#));
        t.write(
            "app/ShareExtension/Info.plist",
            &format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{APPLE_PLIST_DOCTYPE}\n<plist><dict><key>CFBundleShortVersionString</key><string>$(MARKETING_VERSION)</string></dict></plist>\n"
            ),
        );
        t.write("app/project.yml", &format!("settings:\n  MARKETING_VERSION: \"{version}\"\n"));
        t.write(&format!("docs/releases/v{version}.md"), "# Notes\n");
        t.write(ABI_LIB, &format!("pub const ABI_VERSION: i32 = {abi_rust};\n"));
        t.write(
            "android/app/src/main/java/org/arca/viewer/Abi.java",
            &format!("final class Abi {{ static final int ABI_VERSION = {abi_plat}; }}\n"),
        );
        t.write("app/Bridge.h", &format!("#define ARCA_ABI_VERSION {abi_plat}\n"));
        t.write(
            XRAY_FORMAT,
            "pub enum FileFormat {\n    Png,\n    Svg,\n    Eml,\n    Webp,\n    Tiff,\n    Smil,\n    Vcard,\n    Icalendar,\n    MediaContainer,\n}\n",
        );
        let labels = r#"<resources><string name="format_svg">SVG</string><string name="format_eml">EML</string><string name="format_webp">WebP</string><string name="format_tiff">TIFF</string><string name="format_smil">SMIL</string><string name="format_vcard">vCard</string><string name="format_icalendar">ICS</string><string name="format_media_container">Media container</string></resources>"#;
        t.write(ANDROID_LABELS_EN, labels);
        t.write(ANDROID_LABELS_RU, labels);
        t.write(
            ANDROID_CAPABILITIES,
            "class Capabilities { String[] F = { \"Svg\", \"Eml\", \"Webp\", \"Tiff\", \"Smil\", \"Vcard\", \"Icalendar\" }; }\n",
        );
        t.write(NOTICE_DETAILS_LIST, "# comment\n*|text\nSkipped|table {}\n");
        t.write(ANDROID_NOTICES_EN, r#"<resources><string name="notice_d_hidden_text">text</string><string name="notice_d_skipped_table_n">table %1$s</string></resources>"#);
        t.write(ANDROID_NOTICES_RU, r#"<resources><string name="notice_d_hidden_text">текст</string><string name="notice_d_skipped_table_n">таблица %1$s</string></resources>"#);
        t
    }

    #[test]
    fn matching_fixture_passes_strict() {
        let t = make_fixture("1.0.0", "1.0.0", 9, 9);
        assert!(run(&[t.0.to_string_lossy().into_owned(), "--strict".to_owned()]).is_ok());
    }

    #[test]
    fn version_and_abi_drift_fail() {
        let v = make_fixture("1.0.0", "0.9.0", 9, 9);
        assert!(run(&[v.0.to_string_lossy().into_owned()]).unwrap_err().contains("0.9.0"));
        let ios = make_fixture("1.0.0", "1.0.0", 9, 9);
        ios.write("app/App/Info.plist", r#"<plist><dict><key>CFBundleShortVersionString</key><string>$(MARKETING_VERSION)</string></dict></plist>"#);
        assert!(run(&[ios.0.to_string_lossy().into_owned()]).is_ok());
        ios.write(
            "app/ShareExtension/Info.plist",
            "<!DOCTYPE plist [<!ENTITY x \"bad\">]><plist><dict/></plist>",
        );
        assert!(run(&[ios.0.to_string_lossy().into_owned()]).unwrap_err().contains("DOCTYPE"));
        ios.write(
            "app/ShareExtension/Info.plist",
            &format!("{APPLE_PLIST_DOCTYPE}\n<plist><dict><key>CFBundleShortVersionString</key><string>$(MARKETING_VERSION)</string></dict></plist>\n"),
        );
        ios.write("app/project.yml", "settings:\n  MARKETING_VERSION: \"0.8.1\"\n");
        assert!(run(&[ios.0.to_string_lossy().into_owned()]).unwrap_err().contains("0.8.1"));
        let a = make_fixture("1.0.0", "1.0.0", 9, 8);
        assert!(run(&[a.0.to_string_lossy().into_owned()]).unwrap_err().contains("ABI_VERSION=8"));
    }

    #[test]
    fn missing_notice_and_pending_strict_behave() {
        let n = make_fixture("1.0.0", "1.0.0", 9, 9);
        n.write(
            ANDROID_NOTICES_RU,
            r#"<resources><string name="notice_d_hidden_text">текст</string></resources>"#,
        );
        assert!(
            run(&[n.0.to_string_lossy().into_owned()])
                .unwrap_err()
                .contains("notice_d_skipped_table_n")
        );
        let p = make_fixture("1.0.0", "1.0.0", 9, 9);
        let _ = std::fs::remove_dir_all(p.0.join("app"));
        let _ = std::fs::remove_file(p.0.join("docs/releases/v1.0.0.md"));
        p.write(ANDROID_LABELS_EN, "<resources/>");
        p.write(ANDROID_LABELS_RU, "<resources/>");
        let root = p.0.to_string_lossy().into_owned();
        assert!(run(std::slice::from_ref(&root)).is_ok());
        let err = run(&[root, "--strict".to_owned()]).unwrap_err();
        assert!(
            err.contains("app/")
                && err.contains("format_svg")
                && err.contains("format_media_container"),
            "{err}"
        );
    }

    #[test]
    fn notice_key_matches_java_rules() {
        assert_eq!(notice_key("HiddenOmitted", "text"), "notice_d_hidden_text");
        assert_eq!(
            notice_key("BestEffort", "text-encoding=cp{}"),
            "notice_d_best_effort_text_encoding_cp_n"
        );
        assert_eq!(
            notice_key(
                "Skipped",
                "a polyline or curve formula that is not plain numbers is drawn as a line"
            ),
            "notice_d_skipped_a_polyline_or_curve_formula_that_is_not_plain_numbers_is"
        );
    }
}
