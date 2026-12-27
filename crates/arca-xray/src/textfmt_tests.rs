// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

use super::*;

#[test]
fn base64_roundtrip() {
    assert_eq!(base64_decode("SGVsbG8=").as_deref(), Some(&b"Hello"[..]));
    assert_eq!(base64_decode("SGVs\nbG8").as_deref(), Some(&b"Hello"[..]));
    assert_eq!(base64_decode("!!"), None);
}

#[test]
fn fields_follow_rfc_4180() {
    let mut got = Vec::new();
    for_each_field("a,\"b,c\",\"d\"\"e\"\n=x;y\n", Sep::Commas, |l, f| {
        got.push((l, f.to_owned()))
    });
    assert_eq!(got[1].1, "b,c");
    assert_eq!(got[2].1, "d\"e");
    assert_eq!(got[3], (2, "=x".to_owned()));
}

#[test]
fn first_element_skips_the_prolog() {
    assert_eq!(
        first_element("<?xml version=\"1.0\"?><!-- c --><!DOCTYPE x><a:b x='1'/>"),
        Some("a:b")
    );
    assert_eq!(first_element("no markup"), None);
}

#[test]
fn ordinary_on_words_are_clean() {
    let r = crate::scan_default(b"only=1 online=true ongoing=yes once=2 ones=3\n");
    assert_eq!(r.verdict, crate::report::Verdict::Clean, "{:#?}", r.findings);
    assert!(!r.has(ThreatKind::HtmlActiveContent));
}

#[test]
fn markdown_fenced_script_is_clean() {
    let backticks = "# Guide\n\n```html\n<script>alert(1)</script>\n```\n\nDone.\n";
    let r = crate::scan_default(backticks.as_bytes());
    assert_eq!(r.verdict, crate::report::Verdict::Clean, "{:#?}", r.findings);
    assert!(!r.has(ThreatKind::HtmlActiveContent));

    let tildes = "# Guide\n\n~~~html\n<script>alert(1)</script>\n~~~\n\nDone.\n";
    let r2 = crate::scan_default(tildes.as_bytes());
    assert_eq!(r2.verdict, crate::report::Verdict::Clean, "{:#?}", r2.findings);
    assert!(!r2.has(ThreatKind::HtmlActiveContent));
}

#[test]
fn markdown_inline_script_outside_fence_is_flagged() {
    let md = "# Guide\n\n```html\n<p>ok</p>\n```\n\n<img src=x onerror=alert(1)>\n";
    let r = crate::scan_default(md.as_bytes());
    assert!(r.has(ThreatKind::HtmlActiveContent), "{:#?}", r.findings);
}

#[test]
fn real_html_event_handler_is_flagged() {
    let r = crate::scan_default(b"<img src=x onerror=alert(1)>");
    assert!(r.has(ThreatKind::HtmlActiveContent), "{:#?}", r.findings);

    let r2 = crate::scan_default(b"plain text onclick=alert(1)");
    assert!(!r2.has(ThreatKind::HtmlActiveContent), "{:#?}", r2.findings);
}
