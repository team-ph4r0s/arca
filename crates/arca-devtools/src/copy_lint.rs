// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! `lint-copy`: anti-slop checks for UI copy and documentation.
//!
//! Rules checked across `android/app/src/main/res/values*/strings*.xml`, `app/**/*.strings`,
//! `README.md`, `README.en.md`, and `docs/**/*.md`:
//!
//! * `emoji`: rejects `U+1F300..=U+1FAFF` and `U+2600..=U+27BF` except `✓`, `✔`, `✗`, `✘`;
//! * `support-msg-key`: rejects `support_msg_*` keys (warning unless `--strict`);
//! * `stale-repo-url`: rejects `Johnny-Wickky/arca` outside `docs/releases/v0.*.md` / `moved from`;
//! * `broken-link`: rejects relative markdown links/images missing on disk;
//! * `all-caps-eyebrow`: rejects headings or UI labels of >= 3 ALL-CAPS non-acronym words.

use std::path::{Path, PathBuf};

use crate::dom;
use crate::util::{list_dir, parse_args, read_file, read_text, say, walk_files, warn};

const STALE_REPO: &str = "johnny-wickky/arca";
const EXTERNAL_SCHEMES: &[&str] = &["http://", "https://", "mailto:", "tel:", "data:", "ftp://"];
const ACRONYMS: &[&str] = &[
    "PDF", "DOCX", "XLSX", "PPTX", "ODT", "ODS", "ODP", "RTF", "DOC", "XLS", "PPT", "MDB", "ACCDB",
    "VSD", "VSDX", "PUB", "CSV", "TSV", "TXT", "MD", "DOCM", "XLSM", "PPTM", "OOXML", "CFB", "ZIP",
    "DEFLATE", "EML", "MSG", "MBOX", "SVG", "TIFF", "TIF", "PNG", "JPEG", "JPG", "GIF", "BMP",
    "WEBP", "AVIF", "HEIC", "HEIF", "ICO", "HTML", "XHTML", "XML", "JSON", "YAML", "TOML", "CSS",
    "SHA", "SHA-256", "SHA256", "SHA-512", "CRC", "CRC32", "MD5", "AGPL", "GPL", "MIT", "BSD",
    "SPDX", "FOSS", "OSS", "API", "ABI", "FFI", "JNI", "CLI", "GUI", "UI", "UX", "SDK", "NDK",
    "JDK", "JVM", "APK", "AAB", "IPA", "ELF", "WASM", "FAQ", "OLED", "LCD", "WCAG", "RGB", "ARGB",
    "DPI", "PPI", "URL", "URI", "HTTP", "HTTPS", "SMB", "NTLM", "DNS", "TLS", "SSL", "TCP", "UDP",
    "UTF", "UTF-8", "UTF-16", "ASCII", "OS", "CPU", "GPU", "RAM", "ROM", "ID", "UUID", "GUID",
    "CVE", "CWE", "CI", "CD", "PR", "OK", "SQL", "OLE", "OLE2", "VBA", "DDE", "XXE", "XSS", "MTE",
    "SAF",
];

/// A single lint finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Repository-relative path using `/` separators.
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// Short rule identifier.
    pub rule: &'static str,
    /// Human-readable description of the problem.
    pub message: String,
    /// Reported as a warning unless `--strict` is set.
    pub strict_only: bool,
}

fn push(out: &mut Vec<Finding>, rel: &str, line: usize, rule: &'static str, msg: String, s: bool) {
    out.push(Finding { path: rel.to_owned(), line, rule, message: msg, strict_only: s });
}

/// Returns true for disallowed pictographic emoji characters.
#[must_use]
pub fn is_disallowed_emoji(c: char) -> bool {
    match c {
        '\u{1F300}'..='\u{1FAFF}' => true,
        '\u{2600}'..='\u{27BF}' => !matches!(c, '\u{2713}' | '\u{2714}' | '\u{2717}' | '\u{2718}'),
        _ => false,
    }
}

fn check_line_common(rel: &str, line_no: usize, line: &str, out: &mut Vec<Finding>) {
    let mut seen = Vec::new();
    for c in line.chars().filter(|&c| is_disallowed_emoji(c)) {
        if !seen.contains(&c) {
            seen.push(c);
            let msg = format!("disallowed emoji '{c}' (U+{:04X})", u32::from(c));
            push(out, rel, line_no, "emoji", msg, false);
        }
    }
    if !(rel.starts_with("docs/releases/v0.") && rel.ends_with(".md")) {
        let lower = line.to_ascii_lowercase();
        if lower.contains(STALE_REPO) && !lower.contains("moved from") {
            let msg = format!("stale repository reference `{STALE_REPO}`");
            push(out, rel, line_no, "stale-repo-url", msg, false);
        }
    }
}

/// Returns true when `raw` consists strictly of >= 3 ALL-CAPS non-acronym words.
#[must_use]
pub fn is_all_caps_eyebrow(raw: &str) -> bool {
    let cleaned = strip_link_targets(raw);
    let mut caps_words = 0usize;
    for part in cleaned.split_whitespace().filter(|p| !p.starts_with('%')) {
        let token = part.trim_matches(|c: char| ".,!?;:'\"«»„“()[]{}*_`—–-·•|/&:#".contains(c));
        if token.is_empty() || !token.chars().any(char::is_alphabetic) || ACRONYMS.contains(&token)
        {
            continue;
        }
        if !token.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase) {
            return false;
        }
        caps_words += 1;
    }
    caps_words >= 3
}

fn strip_link_targets(s: &str) -> String {
    let (mut out, mut chars) = (String::with_capacity(s.len()), s.chars().peekable());
    while let Some(c) = chars.next() {
        if c == ']' && chars.peek() == Some(&'(') {
            let _ = chars.next();
            let mut depth = 1usize;
            for inner in chars.by_ref() {
                depth += usize::from(inner == '(');
                depth = depth.saturating_sub(usize::from(inner == ')'));
                if depth == 0 {
                    break;
                }
            }
        } else if c != '[' {
            out.push(c);
        }
    }
    out
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let t = line
        .strip_prefix("   ")
        .or_else(|| line.strip_prefix("  "))
        .or_else(|| line.strip_prefix(' '))
        .unwrap_or(line);
    let first = t.chars().next().filter(|&c| c == '`' || c == '~')?;
    let count = t.chars().take_while(|&c| c == first).count();
    (count >= 3).then_some((first, count))
}

fn strip_md_heading(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    let rest = (1..=6).contains(&hashes).then(|| trimmed.get(hashes..))??;
    let body = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))?;
    Some(body.trim_end().trim_end_matches('#').trim())
}

fn count_ticks(bytes: &[u8], i: usize) -> usize {
    bytes.get(i..).map_or(0, |s| s.iter().take_while(|&&c| c == b'`').count())
}

fn skip_code_span(bytes: &[u8], start: usize, ticks: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let run = count_ticks(bytes, i);
        if run == ticks {
            return i + run;
        }
        i += run.max(1);
    }
    bytes.len()
}

fn find_closing_bracket(bytes: &[u8], start: usize) -> Option<usize> {
    let (mut depth, mut i) = (1usize, start);
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i += 2;
        } else if b == b'`' {
            let n = count_ticks(bytes, i);
            i = skip_code_span(bytes, i + n, n);
        } else if b == b'[' {
            depth += 1;
            i += 1;
        } else if b == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    None
}

fn parse_link_dest(line: &str, mut i: usize) -> Option<(&str, usize)> {
    let bytes = line.as_bytes();
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    if bytes.get(i) == Some(&b'<') {
        let (dest_start, mut j) = (i + 1, i + 1);
        while let Some(&b) = bytes.get(j) {
            if b == b'\\' {
                j += 2;
            } else if b == b'>' {
                let tail = bytes.get(j + 1..).and_then(|s| s.iter().position(|&c| c == b')'));
                let end = tail.map_or(bytes.len(), |p| j + 2 + p);
                return Some((line.get(dest_start..j)?.trim(), end));
            } else {
                j += 1;
            }
        }
        return None;
    }
    let (dest_start, mut depth, mut dest_end) = (i, 0usize, None);
    while let Some(&b) = bytes.get(i) {
        match b {
            b'\\' => i += 2,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' if depth == 0 => {
                let end = dest_end.unwrap_or(i);
                return Some((line.get(dest_start..end)?, i + 1));
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            b' ' | b'\t' if dest_end.is_none() => {
                dest_end = Some(i);
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// Extracts inline markdown link/image destinations, skipping backtick code spans.
#[must_use]
pub fn extract_md_links(line: &str) -> Vec<&str> {
    let (mut out, bytes, mut i) = (Vec::new(), line.as_bytes(), 0);
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i += 2;
        } else if b == b'`' {
            let n = count_ticks(bytes, i);
            i = skip_code_span(bytes, i + n, n);
        } else if b == b'['
            && let Some(close) = find_closing_bracket(bytes, i + 1)
            && bytes.get(close + 1) == Some(&b'(')
            && let Some((dest, end)) = parse_link_dest(line, close + 2)
        {
            if !dest.is_empty() {
                out.push(dest);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

fn resolve_link_target(root: &Path, md_path: &Path, target: &str) -> Option<PathBuf> {
    let lower = target.to_ascii_lowercase();
    if target.is_empty()
        || target.starts_with('#')
        || EXTERNAL_SCHEMES.iter().any(|s| lower.starts_with(s))
    {
        return None;
    }
    let clean = target.split_once('#').map_or(target, |(p, _)| p);
    let clean = clean.split_once('?').map_or(clean, |(p, _)| p);
    if clean.is_empty() {
        return None;
    }
    let decoded = clean.replace("%20", " ");
    match decoded.strip_prefix('/') {
        Some(r) => Some(root.join(r)),
        None => md_path.parent().map(|p| p.join(&decoded)),
    }
}

fn check_markdown(
    root: &Path,
    path: &Path,
    rel: &str,
    out: &mut Vec<Finding>,
) -> Result<(), String> {
    let text = read_text(path)?;
    let mut open_fence: Option<(char, usize)> = None;
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        check_line_common(rel, line_no, line, out);
        if let Some((ch, len)) = fence_marker(line) {
            match open_fence {
                Some((o_ch, o_len)) if o_ch == ch && len >= o_len => open_fence = None,
                None => open_fence = Some((ch, len)),
                _ => {}
            }
            continue;
        }
        if open_fence.is_some() {
            continue;
        }
        if let Some(heading) = strip_md_heading(line)
            && is_all_caps_eyebrow(heading)
        {
            let msg = format!("ALL-CAPS heading `{heading}`");
            push(out, rel, line_no, "all-caps-eyebrow", msg, false);
        }
        for target in extract_md_links(line) {
            if let Some(resolved) = resolve_link_target(root, path, target)
                && !resolved.exists()
            {
                let msg = format!("broken relative link `{target}`");
                push(out, rel, line_no, "broken-link", msg, false);
            }
        }
    }
    Ok(())
}

fn find_xml_key_line(text: &str, key: &str) -> usize {
    let (dq, sq) = (format!("name=\"{key}\""), format!("name='{key}'"));
    text.lines().position(|l| l.contains(&dq) || l.contains(&sq)).map_or(1, |i| i + 1)
}

fn check_android_xml(path: &Path, rel: &str, out: &mut Vec<Finding>) -> Result<(), String> {
    let bytes = read_file(path)?;
    let root = dom::parse(&bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    for (idx, line) in text.lines().enumerate() {
        check_line_common(rel, idx + 1, line, out);
    }
    for el in root.descendants() {
        if matches!(el.name.as_str(), "string" | "plurals" | "string-array")
            && let Some(name) = el.attr("name")
            && name.starts_with("support_msg_")
        {
            let msg = format!("leftover support message key `{name}`");
            push(out, rel, find_xml_key_line(&text, name), "support-msg-key", msg, true);
        }
        if el.name == "string" && is_all_caps_eyebrow(&el.text) {
            let line = el.attr("name").map_or(1, |n| find_xml_key_line(&text, n));
            let msg = format!("ALL-CAPS UI label `{}`", el.text.trim());
            push(out, rel, line, "all-caps-eyebrow", msg, false);
        }
    }
    Ok(())
}

fn parse_quoted(s: &str) -> Option<(String, &str)> {
    let rest = s.strip_prefix('"')?;
    let (mut out, mut escaped) = (String::new(), false);
    for (idx, c) in rest.char_indices() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some((out, rest.get(idx + 1..)?));
        } else {
            out.push(c);
        }
    }
    None
}

fn strip_c_comments(line: &str, in_block: &mut bool) -> String {
    let (mut out, mut in_str, mut esc) = (String::with_capacity(line.len()), false, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if *in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                let _ = chars.next();
                *in_block = false;
            }
        } else if in_str {
            out.push(c);
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            let _ = chars.next();
            *in_block = true;
        } else if c == '/' && chars.peek() == Some(&'/') {
            break;
        } else {
            in_str = c == '"';
            out.push(c);
        }
    }
    out
}

fn check_ios_strings(path: &Path, rel: &str, out: &mut Vec<Finding>) -> Result<(), String> {
    let text = read_text(path)?;
    let mut in_block = false;
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        check_line_common(rel, line_no, line, out);
        let stripped = strip_c_comments(line, &mut in_block);
        if let Some((key, rest)) = parse_quoted(stripped.trim_start())
            && let Some(rhs) = rest.trim_start().strip_prefix('=')
            && let Some((val, _)) = parse_quoted(rhs.trim_start())
        {
            if key.starts_with("support_msg_") {
                let msg = format!("leftover support message key `{key}`");
                push(out, rel, line_no, "support-msg-key", msg, true);
            }
            if is_all_caps_eyebrow(&val) {
                let msg = format!("ALL-CAPS UI label `{val}`");
                push(out, rel, line_no, "all-caps-eyebrow", msg, false);
            }
        }
    }
    Ok(())
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// Scans `root` and returns `(files_scanned, findings)`.
///
/// # Errors
/// File read errors or malformed Android resource XML.
pub fn scan_repo(root: &Path) -> Result<(usize, Vec<Finding>), String> {
    let (mut findings, mut scanned) = (Vec::new(), 0usize);
    let res_dir = root.join("android/app/src/main/res");
    if res_dir.is_dir() {
        for (_, dir) in
            list_dir(&res_dir)?.into_iter().filter(|(n, d)| n.starts_with("values") && d.is_dir())
        {
            for (fname, path) in list_dir(&dir)? {
                if fname.starts_with("strings") && fname.ends_with(".xml") {
                    check_android_xml(&path, &rel_path(root, &path), &mut findings)?;
                    scanned += 1;
                }
            }
        }
    }
    let ios_dir = root.join("app");
    if ios_dir.is_dir() {
        for path in walk_files(&ios_dir)? {
            if path.extension().and_then(|e| e.to_str()) == Some("strings") {
                check_ios_strings(&path, &rel_path(root, &path), &mut findings)?;
                scanned += 1;
            }
        }
    }
    for name in ["README.md", "README.en.md"] {
        let path = root.join(name);
        if path.is_file() {
            check_markdown(root, &path, name, &mut findings)?;
            scanned += 1;
        }
    }
    let docs_dir = root.join("docs");
    if docs_dir.is_dir() {
        for path in walk_files(&docs_dir)? {
            if path.extension().and_then(|e| e.to_str()) == Some("md") {
                check_markdown(root, &path, &rel_path(root, &path), &mut findings)?;
                scanned += 1;
            }
        }
    }
    Ok((scanned, findings))
}

/// Entry point: `lint-copy <repo-root> [--strict]`.
///
/// # Errors
/// Misuse, unreadable/invalid files, or lint failures (`support_msg_*` fails only with `--strict`).
pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &[], &["strict"])?;
    let [root_arg] = parsed.pos.as_slice() else {
        return Err("usage: lint-copy <repo-root> [--strict]".into());
    };
    let strict = parsed.flag("strict");
    let (scanned, findings) = scan_repo(Path::new(root_arg))?;
    let (mut errors, mut warnings) = (0usize, 0usize);
    for f in &findings {
        let is_err = !f.strict_only || strict;
        let level = if is_err { "error" } else { "warning" };
        warn(&format!("{}:{}: {level} [{}]: {}", f.path, f.line, f.rule, f.message));
        if is_err {
            errors += 1;
        } else {
            warnings += 1;
        }
    }
    if errors > 0 {
        return Err(format!(
            "{errors} error(s) found ({warnings} warning(s)) in {scanned} file(s)"
        ));
    }
    say(&format!("ok: {scanned} file(s) scanned, {warnings} warning(s)"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn emoji_detection_allows_technical_glyphs() {
        for bad in ['✨', '🚀', '🔒', '⚠', '💡', '🎉', '🔥', '💎', '✅', '⛔'] {
            assert!(is_disallowed_emoji(bad), "expected {bad} to be rejected");
        }
        let ok = ['—', '–', '•', '→', '©', '§', '×', '≤', '≥', '≠', '∞', '▣', '✓', '✔', '✗', '✘'];
        for ch in ok {
            assert!(!is_disallowed_emoji(ch), "expected {ch} to be allowed");
        }
    }

    #[test]
    fn all_caps_eyebrow_excludes_acronyms() {
        assert!(is_all_caps_eyebrow("ZERO TRUST SECURITY"));
        assert!(is_all_caps_eyebrow("ПОЛНАЯ ЗАЩИТА ДОКУМЕНТОВ"));
        assert!(is_all_caps_eyebrow("[OPEN SAFE COPY](docs/a.md)"));
        assert!(!is_all_caps_eyebrow("PDF DOCX XLSX"));
        assert!(!is_all_caps_eyebrow("SHA-256 API FFI JNI CLI FAQ"));
        assert!(!is_all_caps_eyebrow("PDF DOCX XLSX REPORT"));
        assert!(!is_all_caps_eyebrow("Security X-Ray Overview"));
        assert!(!is_all_caps_eyebrow("OPEN FILE"));
    }

    #[test]
    fn broken_relative_links_ignore_urls_anchors_and_fences() -> Result<(), String> {
        let t = TempDir::new("copy-links");
        t.write("docs/real.md", "# Real\n");
        t.write("docs/img.png", "png");
        t.write(
            "README.md",
            concat!(
                "# Title\n[ok](docs/real.md) ![img](docs/img.png)\n",
                "[ext](https://example.com) [mail](mailto:a@b.c) [sec](#top)\n",
                "Inline `[code](docs/missing-inline.md)`\n",
                "```md\n[fenced](docs/missing-fenced.md)\n# ALL CAPS COMMENT\n```\n",
                "[broken](docs/missing.md) ![bad](docs/nope.png)\n",
            ),
        );
        let (_, findings) = scan_repo(&t.0)?;
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().all(|f| f.rule == "broken-link" && f.line == 9));
        Ok(())
    }

    #[test]
    fn stale_repo_url_skips_v0_releases_and_moved_from() -> Result<(), String> {
        let t = TempDir::new("copy-stale");
        t.write("docs/releases/v0.5.0.md", "See https://github.com/Johnny-Wickky/arca\n");
        t.write("docs/history.md", "Moved from https://github.com/Johnny-Wickky/arca\n");
        t.write("README.md", "Clone https://github.com/Johnny-Wickky/arca.git\n");
        let (_, findings) = scan_repo(&t.0)?;
        let rules: Vec<_> = findings.iter().map(|f| (f.path.as_str(), f.rule)).collect();
        assert_eq!(rules, [("README.md", "stale-repo-url")]);
        Ok(())
    }

    #[test]
    fn support_msg_keys_warn_by_default_and_fail_strict() -> Result<(), String> {
        let t = TempDir::new("copy-support");
        let xml = "<resources><string name=\"support_msg_01\">Buy coffee</string>\
                   <string name=\"ok\">OK</string></resources>\n";
        t.write("android/app/src/main/res/values/strings.xml", xml);
        let ios = "/* c */ \"support_msg_02\" = \"Tip jar\";\n\
                   \"home\" = \"https://example.com\";\n";
        t.write("app/Sources/ArcaKit/Resources/en.lproj/Localizable.strings", ios);
        let (_, findings) = scan_repo(&t.0)?;
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().all(|f| f.rule == "support-msg-key" && f.strict_only));
        let root = t.0.to_string_lossy().into_owned();
        assert!(run(std::slice::from_ref(&root)).is_ok());
        assert!(run(&[root, "--strict".to_owned()]).is_err());
        Ok(())
    }
}
