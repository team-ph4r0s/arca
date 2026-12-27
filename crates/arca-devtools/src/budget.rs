// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! `check-budget`: enforces the source file line-count ceiling across Rust, Java and Swift code,
//! with an explicit shrink-only allowlist for legacy monoliths awaiting modularisation.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use crate::util::{list_dir, parse_args, read_text, say};

/// Default maximum lines per non-allowlisted source file.
pub const DEFAULT_MAX_LINES: usize = 800;

/// Directories relative to the repository root scanned for production source files.
const SOURCE_ROOTS: &[&str] = &["crates", "android/app/src/main/java", "ios"];

/// Directory names skipped during traversal.
const SKIP_DIRS: &[&str] = &["target", "build", ".git", "tests"];

/// Shrink-only ceilings for pre-existing source files exceeding [`DEFAULT_MAX_LINES`].
/// Entries may only be lowered or removed; growing past a recorded ceiling fails the check.
pub const LEGACY_ALLOWLIST: &[(&str, usize)] = &[
    ("android/app/src/main/java/org/arca/viewer/Session.java", 1557),
    ("android/app/src/main/java/org/arca/viewer/core/Model.java", 994),
    ("android/app/src/main/java/org/arca/viewer/ui/PreviewScreen.java", 2015),
    ("android/app/src/main/java/org/arca/viewer/ui/ResultScreen.java", 1054),
    ("crates/arca-container/src/cfb/mod.rs", 810),
    ("crates/arca-container/src/jet/mod.rs", 1568),
    ("crates/arca-container/src/zip/mod.rs", 1023),
    ("crates/arca-devtools/src/resources.rs", 1123),
    ("crates/arca-engine/src/host.rs", 1418),
    ("crates/arca-engine/src/render.rs", 1255),
    ("crates/arca-ffi/src/ffi.rs", 922),
    ("crates/arca-guest-xray/src/lib.rs", 1204),
    ("crates/arca-image/src/jpeg.rs", 1342),
    ("crates/arca-image/src/tiff.rs", 1298),
    ("crates/arca-image/src/webp.rs", 1509),
    ("crates/arca-preview/src/access/er.rs", 1178),
    ("crates/arca-preview/src/access/mod.rs", 999),
    ("crates/arca-preview/src/doc.rs", 3897),
    ("crates/arca-preview/src/eml.rs", 1292),
    ("crates/arca-preview/src/msg.rs", 1287),
    ("crates/arca-preview/src/numfmt.rs", 1536),
    ("crates/arca-preview/src/odf.rs", 2542),
    ("crates/arca-preview/src/page.rs", 966),
    ("crates/arca-preview/src/pdf/ccitt.rs", 1251),
    ("crates/arca-preview/src/pdf/clean.rs", 1503),
    ("crates/arca-preview/src/pdf/content.rs", 2663),
    ("crates/arca-preview/src/pdf/file.rs", 966),
    ("crates/arca-preview/src/pdf/font.rs", 1035),
    ("crates/arca-preview/src/pdf/mod.rs", 1258),
    ("crates/arca-preview/src/plain.rs", 938),
    ("crates/arca-preview/src/ppt/draw.rs", 810),
    ("crates/arca-preview/src/pptx.rs", 1032),
    ("crates/arca-preview/src/rtf.rs", 2114),
    ("crates/arca-preview/src/sheet_draw/charts.rs", 879),
    ("crates/arca-preview/src/sheet_draw/model.rs", 995),
    ("crates/arca-preview/src/sheet_draw/ods.rs", 935),
    ("crates/arca-preview/src/sheet_draw/xlsx.rs", 1176),
    ("crates/arca-preview/src/sink.rs", 1373),
    ("crates/arca-preview/src/slide_draw.rs", 1483),
    ("crates/arca-preview/src/slide_draw/odp.rs", 2146),
    ("crates/arca-preview/src/slide_draw/ooxml/chart.rs", 1535),
    ("crates/arca-preview/src/svg.rs", 2024),
    ("crates/arca-preview/src/visio_draw/render.rs", 1478),
    ("crates/arca-preview/src/visio_draw/vsdx_read.rs", 940),
    ("crates/arca-preview/src/vsd/read.rs", 1132),
    ("crates/arca-preview/src/vsdx.rs", 805),
    ("crates/arca-preview/src/xls.rs", 1915),
    ("crates/arca-preview/src/xml.rs", 931),
    ("crates/arca-sandbox/src/lib.rs", 1120),
    ("crates/arca-xray/src/eml.rs", 1606),
    ("crates/arca-xray/src/explain.rs", 1443),
    ("crates/arca-xray/src/macro_analysis.rs", 1083),
    ("crates/arca-xray/src/ole/mod.rs", 1250),
    ("crates/arca-xray/src/ooxml/mod.rs", 1100),
    ("crates/arca-xray/src/pdf/mod.rs", 1163),
    ("crates/arca-xray/src/report.rs", 1022),
    ("crates/arca-xray/src/sanitize/opc.rs", 1933),
    ("crates/arca-xray/src/svg.rs", 970),
    ("crates/arca-xray/src/textfmt.rs", 911),
];

/// Summary of a passing line-budget check.
#[derive(Debug, PartialEq, Eq)]
pub struct BudgetReport {
    /// Total number of source files inspected.
    pub checked: usize,
    /// Allowlisted legacy files that are still above `max_lines`.
    pub legacy: usize,
    /// Allowlisted files that now fit within `max_lines`: `(path, lines, ceiling)`.
    pub shrunk: Vec<(String, usize, usize)>,
}

fn is_source_file(path: &Path) -> bool {
    matches!(path.extension().and_then(OsStr::to_str), Some("rs" | "java" | "swift"))
}

fn is_test_file(name: &str) -> bool {
    name.ends_with("_tests.rs") || (name.starts_with("tests") && name.ends_with(".rs"))
}

fn collect_sources(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, usize)>,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 {
        return Err(format!("{}: directory nesting too deep", dir.display()));
    }
    for (name, path) in list_dir(dir)? {
        let meta = fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_sources(root, &path, out, depth + 1)?;
        } else if meta.is_file() && is_source_file(&path) && !is_test_file(&name) {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            let lines = read_text(&path)?.lines().count();
            out.push((rel, lines));
        }
    }
    Ok(())
}

/// Checks all source files below `root` against `max_lines` and `allowlist`.
///
/// # Errors
/// One message per offending file (or an I/O error message if traversal fails).
pub fn check(
    root: &Path,
    max_lines: usize,
    allowlist: &[(&str, usize)],
) -> Result<BudgetReport, Vec<String>> {
    let mut files = Vec::new();
    for sub in SOURCE_ROOTS {
        let dir = root.join(sub);
        if dir.is_dir()
            && let Err(e) = collect_sources(root, &dir, &mut files, 0)
        {
            return Err(vec![e]);
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let ceilings: HashMap<&str, usize> = allowlist.iter().copied().collect();
    let mut errors = Vec::new();
    let mut legacy = 0usize;
    let mut shrunk = Vec::new();

    for (rel, lines) in &files {
        match ceilings.get(rel.as_str()) {
            Some(&ceiling) => {
                if *lines > ceiling {
                    errors.push(format!("{rel}: {lines} lines exceeds legacy ceiling {ceiling}"));
                } else if *lines <= max_lines {
                    shrunk.push((rel.clone(), *lines, ceiling));
                } else {
                    legacy += 1;
                }
            }
            None => {
                if *lines > max_lines {
                    errors.push(format!("{rel}: {lines} lines (limit {max_lines})"));
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(BudgetReport { checked: files.len(), legacy, shrunk })
    } else {
        Err(errors)
    }
}

/// Entry point: `check-budget <repo-root> [--max-lines N]`.
///
/// # Errors
/// Misuse, an unreadable directory or file, or one or more line-budget violations.
pub fn run(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args, &["max-lines"], &[])?;
    let [root_str] = parsed.pos.as_slice() else {
        return Err("usage: check-budget <repo-root> [--max-lines N]".into());
    };
    let max_lines = match parsed.opt("max-lines") {
        Some(raw) => {
            let value =
                raw.parse::<usize>().map_err(|_| format!("invalid --max-lines value: {raw}"))?;
            if value == 0 {
                return Err("--max-lines must be positive".into());
            }
            value
        }
        None => DEFAULT_MAX_LINES,
    };

    match check(Path::new(root_str), max_lines, LEGACY_ALLOWLIST) {
        Ok(report) => {
            for (rel, lines, ceiling) in &report.shrunk {
                say(&format!(
                    "note: {rel} is now {lines} lines (<= {max_lines}); remove from LEGACY_ALLOWLIST (ceiling {ceiling})"
                ));
            }
            say(&format!(
                "budget ok: {} files checked, {} legacy allowlisted, max {} lines",
                report.checked, report.legacy, max_lines
            ));
            Ok(())
        }
        Err(errors) => {
            let mut msg = String::from("source line budget exceeded:");
            for e in errors {
                msg.push_str("\n  - ");
                msg.push_str(&e);
            }
            Err(msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn lines_of(n: usize) -> String {
        let mut s = String::with_capacity(n * 8);
        for i in 0..n {
            s.push_str(&format!("// line {i}\n"));
        }
        s
    }

    #[test]
    fn pass_under_limit_and_reports_shrunk_legacy() -> Result<(), String> {
        let tmp = TempDir::new("budget-pass");
        tmp.write("crates/demo/src/ok.rs", &lines_of(10));
        tmp.write("android/app/src/main/java/A.java", &lines_of(15));
        tmp.write("ios/App.swift", &lines_of(8));
        tmp.write("crates/demo/src/shrunk.rs", &lines_of(5));
        let allow = [("android/app/src/main/java/A.java", 20), ("crates/demo/src/shrunk.rs", 25)];
        let report = check(&tmp.0, 10, &allow).map_err(|e| e.join("; "))?;
        assert_eq!(report.checked, 4);
        assert_eq!(report.legacy, 1);
        assert_eq!(report.shrunk, vec![("crates/demo/src/shrunk.rs".to_owned(), 5, 25)]);
        Ok(())
    }

    #[test]
    fn fail_new_monolith() -> Result<(), String> {
        let tmp = TempDir::new("budget-new");
        tmp.write("crates/demo/src/big.rs", &lines_of(12));
        let Err(errors) = check(&tmp.0, 10, &[]) else {
            return Err("expected budget failure for new monolith".into());
        };
        assert_eq!(errors.len(), 1);
        assert!(errors.iter().any(|e| e.contains("big.rs") && e.contains("12 lines")));
        Ok(())
    }

    #[test]
    fn fail_grown_allowlisted_file() -> Result<(), String> {
        let tmp = TempDir::new("budget-grown");
        tmp.write("crates/demo/src/legacy.rs", &lines_of(21));
        let allow = [("crates/demo/src/legacy.rs", 20)];
        let Err(errors) = check(&tmp.0, 10, &allow) else {
            return Err("expected budget failure for grown allowlisted file".into());
        };
        assert_eq!(errors.len(), 1);
        assert!(errors.iter().any(|e| e.contains("legacy.rs") && e.contains("ceiling 20")));
        Ok(())
    }

    #[test]
    fn skips_test_files_and_build_dirs() -> Result<(), String> {
        let tmp = TempDir::new("budget-skip");
        tmp.write("crates/demo/src/small.rs", &lines_of(5));
        tmp.write("crates/demo/src/foo_tests.rs", &lines_of(50));
        tmp.write("crates/demo/src/tests_bar.rs", &lines_of(50));
        tmp.write("crates/demo/src/tests.rs", &lines_of(50));
        tmp.write("crates/demo/tests/it.rs", &lines_of(50));
        tmp.write("crates/demo/target/gen.rs", &lines_of(50));
        tmp.write("crates/demo/build/gen.java", &lines_of(50));
        let report = check(&tmp.0, 10, &[]).map_err(|e| e.join("; "))?;
        assert_eq!(report.checked, 1);
        Ok(())
    }
}
