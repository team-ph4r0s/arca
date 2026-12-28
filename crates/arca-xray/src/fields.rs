//! Word field-code analysis (shared by OOXML, RTF and Word binary scanners).
//!
//! Field instructions are the vector behind DDE command execution
//! (`DDEAUTO cmd "/c calc"`), tracking pixels (`INCLUDEPICTURE "http://..." \d`),
//! remote content (`INCLUDETEXT`, `IMPORT`), OLE links (`LINK`), database
//! connections (`DATABASE`) and macro triggers (`MACROBUTTON`).
//!
//! Fields nest, and a nested field's *result* becomes part of the enclosing instruction, so
//! `{ {QUOTE 68 68 69} cmd }` is a DDE field whose keyword no text of the file spells out.
//! [`Tracker`] follows the nesting for every scanner (and the sanitizer), so that all of them
//! see the instruction Word would see.

use crate::report::{RefKind, Severity, ThreatKind};
use crate::{Ctx, ooxml};

/// Maximum number of tokens kept when splitting a field instruction.
const MAX_TOKENS: usize = 4_096;

/// The arguments of a field instruction, each with whether it was written in quotes,
/// plus `true` if more than [`MAX_TOKENS`] tokens were present and parsing stopped early.
fn split_tokens_checked(instr: &str) -> (Vec<(String, bool)>, bool) {
    let mut out = Vec::new();
    let mut chars = instr.chars().peekable();
    let mut truncated = false;
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        let Some(&first) = chars.peek() else { break };
        if out.len() >= MAX_TOKENS {
            truncated = true;
            break;
        }
        let mut arg = String::new();
        let quoted = first == '"' || first == '\u{201C}' || first == '\u{201D}';
        if quoted {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '"' | '\u{201C}' | '\u{201D}' => break,
                    '\\' => {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        arg.push('\\');
                    }
                    _ => arg.push(c),
                }
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                chars.next();
                // `\\` is an escaped backslash; `\d` stays a switch.
                if c == '\\' && chars.peek() == Some(&'\\') {
                    chars.next();
                }
                arg.push(c);
            }
        }
        out.push((arg, quoted));
    }
    (out, truncated)
}

/// The arguments of a field instruction, each with whether it was written in quotes.
fn split_tokens(instr: &str) -> Vec<(String, bool)> {
    split_tokens_checked(instr).0
}

fn floor_char_boundary(s: &str, max: usize) -> usize {
    let mut i = max.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Splits a field instruction into arguments (quotes and doubled backslashes
/// are interpreted the way Word does).
pub(crate) fn split_args(instr: &str) -> Vec<String> {
    split_tokens(instr).into_iter().map(|(a, _)| a).collect()
}

/// The text a `QUOTE` field produces: quoted arguments are copied, unquoted numbers are
/// character codes (`QUOTE 68 68 69` is "DDE"), other unquoted words are copied too.
pub(crate) fn decode_quote_codes(instr: &str) -> Option<String> {
    let tokens = split_tokens(instr);
    let ((kw, _), rest) = tokens.split_first()?;
    if !kw.eq_ignore_ascii_case("QUOTE") || rest.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut last_literal = false;
    for (a, quoted) in rest {
        match a.parse::<u32>().ok().and_then(char::from_u32) {
            Some(c) if !quoted => {
                out.push(c);
                last_literal = false;
            }
            _ => {
                if last_literal {
                    out.push(' ');
                }
                out.push_str(a);
                last_literal = true;
            }
        }
    }
    Some(out)
}

/// `true` for a field switch (`\l`, `\m`, `\d`): a backslash and one letter. A longer argument
/// that starts with a backslash is a path — a UNC path among them.
pub(crate) fn is_switch(arg: &str) -> bool {
    let mut chars = arg.chars();
    chars.next() == Some('\\')
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next().is_none()
}

/// What a finished nested field does to the instruction that encloses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nested {
    /// A `QUOTE` field: its text was appended to the enclosing instruction.
    Merged,
    /// Another field, standing where the enclosing instruction's *keyword* is: what the
    /// enclosing field is cannot be told without evaluating the nested one.
    Keyword,
    /// Another field in an argument position: harmless to the keyword.
    Argument,
}

/// Folds the finished nested field `child` into the instruction `parent` of its enclosing
/// field.
pub(crate) fn nest(parent: &mut String, child: &str) -> Nested {
    if let Some(decoded) = decode_quote_codes(child) {
        parent.push_str(&decoded);
        return Nested::Merged;
    }
    // Still inside the first word of the instruction (no whitespace before or after it): the
    // keyword is being built out of the nested field.
    if parent.trim_start().contains(char::is_whitespace) {
        Nested::Argument
    } else {
        Nested::Keyword
    }
}

/// A field that has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finished {
    /// Position among all fields, in the order they began.
    pub(crate) index: usize,
    /// The instruction, with nested `QUOTE` results folded in.
    pub(crate) instr: String,
    /// The keyword was supplied by a nested field that could not be evaluated.
    pub(crate) computed_keyword: bool,
    /// This was a `QUOTE` nested in another field: its text is part of that field's instruction.
    pub(crate) merged: bool,
}

struct Open {
    index: usize,
    instr: String,
    in_instr: bool,
    computed_keyword: bool,
    in_quote: bool,
    truncated: bool,
}

/// Follows `begin` / `separate` / `end` markers of nested fields.
#[derive(Default)]
pub(crate) struct Tracker {
    stack: Vec<Open>,
    begun: usize,
    /// Fields beyond the depth limit whose markers are being skipped.
    overflow: usize,
    /// `true` once a field nested deeper than [`Tracker::MAX_DEPTH`] was seen.
    pub(crate) too_deep: bool,
    /// `true` once a field instruction exceeded [`Tracker::MAX_INSTR`] and was truncated.
    pub(crate) truncated: bool,
}

impl Tracker {
    /// Deepest nesting followed.
    pub(crate) const MAX_DEPTH: usize = 64;
    /// Longest instruction kept.
    const MAX_INSTR: usize = 8192;

    /// A field begins. Returns its index, or `None` beyond the depth limit.
    pub(crate) fn begin(&mut self) -> Option<usize> {
        if self.stack.len() >= Self::MAX_DEPTH {
            self.overflow += 1;
            self.too_deep = true;
            return None;
        }
        let index = self.begun;
        self.begun += 1;
        self.stack.push(Open {
            index,
            instr: String::new(),
            in_instr: true,
            computed_keyword: false,
            in_quote: false,
            truncated: false,
        });
        Some(index)
    }

    /// Instruction text of the innermost field (ignored once its result has started).
    ///
    /// Leading whitespace is skipped and runs of unquoted whitespace are collapsed to a
    /// single space so padding cannot push a keyword or target past [`Tracker::MAX_INSTR`].
    pub(crate) fn push_text(&mut self, text: &str) {
        if self.overflow > 0 {
            return;
        }
        let Some(f) = self.stack.last_mut() else {
            return;
        };
        if !f.in_instr || f.truncated {
            return;
        }
        for c in text.chars() {
            if c.is_whitespace() && !f.in_quote {
                if f.instr.is_empty() || f.instr.ends_with(' ') {
                    continue;
                }
                if f.instr.len() < Self::MAX_INSTR {
                    f.instr.push(' ');
                }
                continue;
            }
            if !f.in_quote {
                if (c == '"' || c == '\u{201C}' || c == '\u{201D}')
                    && (f.instr.is_empty() || f.instr.ends_with(' '))
                {
                    f.in_quote = true;
                }
            } else if c == '"' || c == '\u{201C}' || c == '\u{201D}' {
                f.in_quote = false;
            }
            if f.instr.len() + c.len_utf8() > Self::MAX_INSTR {
                f.truncated = true;
                self.truncated = true;
                return;
            }
            f.instr.push(c);
        }
    }

    /// The instruction of the innermost field ends and its result begins.
    pub(crate) fn separate(&mut self) {
        if self.overflow == 0
            && let Some(f) = self.stack.last_mut()
        {
            f.in_instr = false;
        }
    }

    /// `true` while the innermost open field is still reading its instruction.
    pub(crate) fn in_instruction(&self) -> bool {
        self.overflow == 0 && self.stack.last().is_some_and(|f| f.in_instr)
    }

    /// The innermost field ends.
    pub(crate) fn end(&mut self) -> Option<Finished> {
        if self.overflow > 0 {
            self.overflow -= 1;
            return None;
        }
        let f = self.stack.pop()?;
        let mut merged = false;
        if let Some(parent) = self.stack.last_mut()
            && parent.in_instr
        {
            match nest(&mut parent.instr, &f.instr) {
                Nested::Merged => {
                    merged = true;
                    if parent.instr.len() > Self::MAX_INSTR {
                        let cut = floor_char_boundary(&parent.instr, Self::MAX_INSTR);
                        parent.instr.truncate(cut);
                        parent.truncated = true;
                        self.truncated = true;
                    }
                }
                Nested::Keyword => parent.computed_keyword = true,
                Nested::Argument => {}
            }
        }
        Some(Finished {
            index: f.index,
            instr: f.instr,
            computed_keyword: f.computed_keyword,
            merged,
        })
    }

    /// Fields still open at the end of the text, innermost first.
    pub(crate) fn finish(&mut self) -> Vec<Finished> {
        self.overflow = 0;
        let mut out = Vec::new();
        while let Some(f) = self.end() {
            out.push(f);
        }
        out
    }
}

/// Analyses a finished field: its instruction, and the fact that its keyword is computed.
pub(crate) fn analyze_finished(ctx: &mut Ctx<'_>, f: &Finished, loc: &str) {
    if f.merged {
        return;
    }
    if f.computed_keyword {
        ctx.report.add_with(
            ThreatKind::DdeField,
            Severity::High,
            loc,
            format!(
                "the keyword of this field is produced by a nested field, so what it does cannot be told without evaluating it: {}",
                arca_container::text::display_safe(f.instr.trim(), 200)
            ),
        );
    }
    analyze(ctx, &f.instr, loc);
}

fn record_include_targets(
    ctx: &mut Ctx<'_>,
    args: &[String],
    kind: RefKind,
    loc: &str,
    display: &str,
) {
    let mut recorded_primary = false;
    let mut remote_added = false;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if is_switch(arg) {
            if matches!(arg.as_str(), "\\c" | "\\C")
                && let Some(val) = iter.next()
                && crate::url::leaves_package(val)
            {
                ooxml::record_external(ctx, val, kind, true, loc);
                if !remote_added && crate::url::is_network(crate::url::classify(val)) {
                    ctx.report.add(ThreatKind::RemoteFieldInclude, loc, display);
                    remote_added = true;
                }
            }
            continue;
        }
        if !recorded_primary {
            ooxml::record_external(ctx, arg, kind, true, loc);
            if !remote_added && crate::url::is_network(crate::url::classify(arg)) {
                ctx.report.add(ThreatKind::RemoteFieldInclude, loc, display);
                remote_added = true;
            }
            recorded_primary = true;
        } else if crate::url::leaves_package(arg) {
            ooxml::record_external(ctx, arg, kind, true, loc);
            if !remote_added && crate::url::is_network(crate::url::classify(arg)) {
                ctx.report.add(ThreatKind::RemoteFieldInclude, loc, display);
                remote_added = true;
            }
        }
    }
}

fn record_hyperlink_targets(ctx: &mut Ctx<'_>, args: &[String], loc: &str) {
    let mut recorded_primary = false;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if is_switch(arg) {
            // In Word, `\l` (bookmark), `\o` (ScreenTip), and `\t` (frame) take one argument.
            if matches!(arg.as_str(), "\\l" | "\\L" | "\\o" | "\\O" | "\\t" | "\\T")
                && let Some(val) = iter.next()
                && crate::url::leaves_package(val)
            {
                ooxml::record_external(ctx, val, RefKind::Hyperlink, false, loc);
            }
            continue;
        }
        if !recorded_primary {
            ooxml::record_external(ctx, arg, RefKind::Hyperlink, false, loc);
            recorded_primary = true;
        } else if crate::url::leaves_package(arg) {
            ooxml::record_external(ctx, arg, RefKind::Hyperlink, false, loc);
        }
    }
}

/// Analyses one complete field instruction.
pub(crate) fn analyze(ctx: &mut Ctx<'_>, instr: &str, loc: &str) {
    let (tokens, truncated) = split_tokens_checked(instr);
    if truncated {
        ctx.report.add(
            ThreatKind::ScanLimitReached,
            loc,
            format!(
                "field instruction exceeded the {MAX_TOKENS}-token analysis limit and was truncated"
            ),
        );
    }
    let args: Vec<String> = tokens.into_iter().map(|(a, _)| a).collect();
    let Some(keyword) = args.first() else { return };
    let kw = keyword.trim_start_matches('\\').to_ascii_uppercase();
    let display = arca_container::text::display_safe(instr.trim(), 300);
    match kw.as_str() {
        "DDE" | "DDEAUTO" => {
            let sev = if kw == "DDEAUTO" { Severity::Critical } else { Severity::High };
            ctx.report.add_with(ThreatKind::DdeField, sev, loc, display);
        }
        "INCLUDEPICTURE" | "INCLUDETEXT" | "IMPORT" | "INCLUDE" => {
            let kind = if kw == "INCLUDEPICTURE" || kw == "IMPORT" {
                RefKind::Image
            } else {
                RefKind::Field
            };
            record_include_targets(ctx, &args, kind, loc, &display);
        }
        "LINK" => {
            let mut non_switch = args.iter().skip(1).filter(|a| !is_switch(a));
            if let Some(class) = non_switch.next()
                && crate::url::leaves_package(class)
            {
                ooxml::record_external(ctx, class, RefKind::ObjectLink, true, loc);
            }
            if let Some(target) = non_switch.next() {
                ooxml::record_external(ctx, target, RefKind::ObjectLink, true, loc);
            }
            for extra in non_switch {
                if crate::url::leaves_package(extra) {
                    ooxml::record_external(ctx, extra, RefKind::ObjectLink, true, loc);
                }
            }
            ctx.report.add_with(ThreatKind::ExternalObjectLink, Severity::Medium, loc, display);
        }
        "DATABASE" => {
            ctx.report.add(ThreatKind::ExternalDataConnection, loc, display);
        }
        "MACROBUTTON" => {
            ctx.report.add(ThreatKind::MacroButtonField, loc, display);
        }
        "HYPERLINK" => {
            record_hyperlink_targets(ctx, &args, loc);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_splitting() {
        assert_eq!(
            split_args(r#" DDEAUTO c:\\windows\\system32\\cmd.exe "/k calc.exe"  "#),
            vec![
                "DDEAUTO".to_owned(),
                r"c:\windows\system32\cmd.exe".to_owned(),
                "/k calc.exe".to_owned()
            ]
        );
        assert_eq!(
            split_args(r#"INCLUDEPICTURE "http://t.example/p.gif" \d"#),
            vec![
                "INCLUDEPICTURE".to_owned(),
                "http://t.example/p.gif".to_owned(),
                "\\d".to_owned()
            ]
        );
    }

    #[test]
    fn quote_obfuscation() {
        assert_eq!(decode_quote_codes("QUOTE 68 68 69 65 85 84 79").as_deref(), Some("DDEAUTO"));
        assert_eq!(decode_quote_codes("QUOTE abc").as_deref(), Some("abc"));
        assert_eq!(decode_quote_codes("QUOTE \"DDEAUTO\"").as_deref(), Some("DDEAUTO"));
        assert_eq!(decode_quote_codes("QUOTE"), None);
        assert_eq!(decode_quote_codes("PAGE"), None);
    }

    #[test]
    fn nested_fields_are_folded_into_the_enclosing_instruction() {
        let mut t = Tracker::default();
        t.begin();
        t.push_text(" DD");
        t.begin();
        t.push_text("QUOTE \"EAUTO\"");
        t.separate();
        let inner = t.end().unwrap();
        assert!(inner.merged);
        t.push_text(" cmd");
        t.separate();
        let outer = t.end().unwrap();
        assert_eq!(outer.instr, "DDEAUTO cmd");
        assert!(!outer.computed_keyword);
    }

    #[test]
    fn a_field_in_the_keyword_position_makes_the_keyword_computed() {
        let mut t = Tracker::default();
        t.begin();
        t.begin();
        t.push_text("REF x");
        t.end();
        t.push_text(" cmd");
        assert!(t.end().unwrap().computed_keyword);
        // In an argument position it does not.
        t.begin();
        t.push_text(" IF ");
        t.begin();
        t.push_text("PAGE");
        t.end();
        assert!(!t.end().unwrap().computed_keyword);
    }

    #[test]
    fn fields_nested_beyond_the_limit_are_counted_not_followed() {
        let mut t = Tracker::default();
        for _ in 0..Tracker::MAX_DEPTH + 5 {
            t.begin();
        }
        assert!(t.too_deep);
        assert_eq!(t.finish().len(), Tracker::MAX_DEPTH);
    }

    #[test]
    fn switches_are_told_from_paths() {
        assert!(is_switch(r"\l"));
        assert!(!is_switch(r"\\host\share"));
        assert!(!is_switch(r"\attacker"));
    }

    fn test_ctx(policy: &crate::ScanPolicy) -> Ctx<'_> {
        Ctx {
            policy,
            budget: arca_container::InflateBudget::new(
                policy.inflate_budget,
                policy.aggregate_ratio,
                16 << 20,
            ),
            report: crate::report::ReportBuilder::new(policy.max_findings),
            depth: 0,
            top_format: crate::FileFormat::Docx,
            attr_collisions: false,
        }
    }

    #[test]
    fn leading_whitespace_does_not_truncate_dde_or_includepicture() {
        let policy = crate::ScanPolicy::default();
        let mut ctx = test_ctx(&policy);

        // Single-chunk leading whitespace before DDEAUTO.
        let mut t = Tracker::default();
        t.begin();
        t.push_text(&format!("{}DDEAUTO cmd \"/c calc\"", " ".repeat(9_000)));
        t.separate();
        let f = t.end();
        assert!(!t.truncated);
        assert!(f.is_some());
        if let Some(f) = f {
            assert_eq!(f.instr, r#"DDEAUTO cmd "/c calc""#);
            analyze_finished(&mut ctx, &f, "word/document.xml");
        }
        assert!(ctx.report.has(ThreatKind::DdeField));

        // Chunked leading whitespace before INCLUDEPICTURE.
        let mut t = Tracker::default();
        t.begin();
        for _ in 0..10 {
            t.push_text(&" ".repeat(1_000));
        }
        t.push_text(r#"INCLUDEPICTURE "https://example.invalid/px.png" \d"#);
        t.separate();
        let f = t.end();
        assert!(!t.truncated);
        if let Some(f) = f {
            analyze_finished(&mut ctx, &f, "word/document.xml");
        }
        assert!(ctx.report.has(ThreatKind::RemoteFieldInclude));
        assert!(!ctx.report.has(ThreatKind::ScanLimitReached));
    }

    #[test]
    fn interior_whitespace_does_not_hide_includepicture_target() {
        let policy = crate::ScanPolicy::default();
        let mut ctx = test_ctx(&policy);
        let mut t = Tracker::default();
        t.begin();
        t.push_text("INCLUDEPICTURE");
        t.push_text(&" ".repeat(9_000));
        t.push_text(r#""https://example.invalid/px.png" \d"#);
        t.separate();
        let f = t.end();
        assert!(!t.truncated);
        if let Some(f) = f {
            analyze_finished(&mut ctx, &f, "word/document.xml");
        }
        assert!(ctx.report.has(ThreatKind::RemoteFieldInclude));
        assert!(
            ctx.report.external_refs.iter().any(|r| r.target == "https://example.invalid/px.png")
        );
    }

    #[test]
    fn overlong_instruction_sets_truncated_and_stays_valid_utf8() {
        // A 3-byte UTF-8 char straddling MAX_INSTR must truncate safely.
        let mut t = Tracker::default();
        t.begin();
        t.push_text(&"a".repeat(Tracker::MAX_INSTR - 1));
        assert!(!t.truncated);
        t.push_text("€");
        assert!(t.truncated);
        let f = t.end();
        assert!(f.is_some_and(|f| f.instr.len() == Tracker::MAX_INSTR - 1));

        // Trailing spaces alone at MAX_INSTR must not mark truncated.
        let mut t2 = Tracker::default();
        t2.begin();
        t2.push_text(&"a".repeat(Tracker::MAX_INSTR));
        t2.push_text("   ");
        assert!(!t2.truncated);
        assert!(t2.end().is_some_and(|f| f.instr.len() == Tracker::MAX_INSTR));

        // Non-whitespace bytes past MAX_INSTR must mark truncated.
        let mut t3 = Tracker::default();
        t3.begin();
        t3.push_text(&"x".repeat(Tracker::MAX_INSTR + 500));
        assert!(t3.truncated);
        let f3 = t3.end();
        assert!(f3.is_some_and(|f| f.instr.len() == Tracker::MAX_INSTR));
    }

    #[test]
    fn nested_quote_overflow_sets_truncated() {
        let mut t = Tracker::default();
        t.begin();
        t.push_text(&"a".repeat(Tracker::MAX_INSTR - 2));
        t.begin();
        t.push_text("QUOTE \"bcdef\"");
        t.separate();
        let inner = t.end();
        assert!(inner.is_some_and(|f| f.merged));
        assert!(t.truncated);
        let outer = t.end();
        assert!(outer.is_some_and(|f| f.instr.len() == Tracker::MAX_INSTR));
    }

    #[test]
    fn hyperlink_with_many_switches_keeps_target_uri() {
        let policy = crate::ScanPolicy::default();
        let mut ctx = test_ctx(&policy);
        let switches = "\\m ".repeat(70);
        let instr = format!(r#"HYPERLINK {switches}"https://example.invalid/target""#);
        analyze(&mut ctx, &instr, "word/document.xml");
        assert!(ctx.report.external_refs.iter().any(|r| {
            r.kind == RefKind::Hyperlink && r.target == "https://example.invalid/target"
        }));
        assert!(!ctx.report.has(ThreatKind::ScanLimitReached));
    }

    #[test]
    fn hyperlink_exceeding_token_cap_reports_scan_limit() {
        let policy = crate::ScanPolicy::default();
        let mut ctx = test_ctx(&policy);
        let switches = "\\m ".repeat(MAX_TOKENS + 10);
        let instr = format!(r#"HYPERLINK {switches}"https://example.invalid/target""#);
        analyze(&mut ctx, &instr, "word/document.xml");
        assert!(ctx.report.has(ThreatKind::ScanLimitReached));
    }

    #[test]
    fn switches_with_arguments_do_not_hide_targets() {
        let policy = crate::ScanPolicy::default();
        let mut ctx = test_ctx(&policy);

        analyze(
            &mut ctx,
            r#"HYPERLINK \l bookmark "https://example.invalid/after-l""#,
            "word/document.xml",
        );
        assert!(
            ctx.report.external_refs.iter().any(|r| r.target == "https://example.invalid/after-l")
        );

        analyze(
            &mut ctx,
            r#"HYPERLINK \o "Click" "ms-msdt:/id PCWDiagnostic""#,
            "word/document.xml",
        );
        assert!(ctx.report.has(ThreatKind::DangerousProtocolUri));

        analyze(
            &mut ctx,
            r#"INCLUDEPICTURE \d \d "https://example.invalid/pic.png""#,
            "word/document.xml",
        );
        assert!(ctx.report.has(ThreatKind::RemoteFieldInclude));

        analyze(
            &mut ctx,
            r#"INCLUDETEXT \c HTML "https://example.invalid/doc.html""#,
            "word/document.xml",
        );
        assert!(
            ctx.report
                .external_refs
                .iter()
                .any(|r| r.kind == RefKind::Field && r.target == "https://example.invalid/doc.html")
        );

        analyze(
            &mut ctx,
            r#"LINK \a \a Excel.Sheet.12 "https://example.invalid/x.xlsx""#,
            "word/document.xml",
        );
        assert!(ctx.report.external_refs.iter().any(|r| {
            r.kind == RefKind::ObjectLink && r.target == "https://example.invalid/x.xlsx"
        }));
        assert!(ctx.report.has(ThreatKind::ExternalObjectLink));
    }
}
