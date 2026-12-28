// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Integration tests for Wave 6 formats: WebP, TIFF, SVG, and EML.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration tests")]

use arca_abi::envelope::{self, PayloadKind};
use arca_abi::request::{self, Op, flags};
use arca_abi::status;
use arca_abi::wire::{self, DecodeLimits};
use arca_guest_xray::{decode_page, decode_preview, decode_report, decode_sanitized, process};
use arca_xray::format::{Magic, classify_text, sniff};
use arca_xray::sanitize::{SanitizeOptions, sanitize};
use arca_xray::{Family, FileFormat, ScanPolicy, ThreatKind, Verdict, scan_default};

fn ask(op: Op, req_flags: u32, doc: &[u8]) -> (i32, Vec<u8>) {
    let mut v = request::header(op, req_flags).to_vec();
    v.extend_from_slice(doc);
    process(&v)
}

#[test]
fn wire_roundtrip_new_formats() {
    let limits = DecodeLimits { max_string_bytes: 1024, max_items: 16, max_depth: 4 };
    for fmt in [FileFormat::Svg, FileFormat::Eml, FileFormat::Webp, FileFormat::Tiff] {
        let raw = wire::to_bytes(&fmt).unwrap();
        let back: FileFormat = wire::from_bytes(&raw, limits).unwrap();
        assert_eq!(back, fmt);
    }
    assert_eq!(FileFormat::Svg.family(), Family::Image);
    assert_eq!(FileFormat::Webp.family(), Family::Image);
    assert_eq!(FileFormat::Tiff.family(), Family::Image);
    assert_eq!(FileFormat::Eml.family(), Family::Text);
}

#[test]
fn classify_text_distinguishes_eml_mhtml_and_svg() {
    let eml_html = concat!(
        "From: alice@example.com\r\n",
        "To: bob@example.com\r\n",
        "Subject: Quarterly report\r\n",
        "Date: Mon, 27 Dec 2026 04:00:00 +0000\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: text/html; charset=utf-8\r\n",
        "\r\n",
        "<html><body><p>Hello</p></body></html>\r\n",
    );
    assert_eq!(classify_text(eml_html), FileFormat::Eml);

    let mhtml = concat!(
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/related; boundary=\"m\"\r\n",
        "Snapshot-Content-Location: https://example.com/\r\n",
        "\r\n",
        "--m\r\n",
        "Content-Type: text/html\r\n",
        "\r\n",
        "<html><body>Saved page</body></html>\r\n",
        "--m--\r\n",
    );
    assert_eq!(classify_text(mhtml), FileFormat::Html);

    let svg_plain = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="teal"/></svg>"#;
    assert_eq!(classify_text(svg_plain), FileFormat::Svg);

    let svg_xml = r#"<?xml version="1.0" encoding="UTF-8"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>"#;
    assert_eq!(classify_text(svg_xml), FileFormat::Svg);

    let svg_foreign = r#"<svg xmlns="http://www.w3.org/2000/svg"><foreignObject><html><body><script>x</script></body></html></foreignObject></svg>"#;
    assert_eq!(classify_text(svg_foreign), FileFormat::Svg);
}

#[test]
fn svg_xray_sanitize_preview_and_render() {
    let hostile_svg = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" onload="alert(1)">"#,
        r##"<rect x="10" y="10" width="40" height="30" fill="#0B6B63"/>"##,
        r#"<script>alert(2)</script>"#,
        r#"<foreignObject x="0" y="0" width="50" height="50"><body xmlns="http://www.w3.org/1999/xhtml"><p>hi</p></body></foreignObject>"#,
        r#"<a href="javascript:alert(3)"><text x="10" y="60">Link</text></a>"#,
        r#"</svg>"#,
    )
    .as_bytes();

    // X-Ray detects active SVG content.
    let report = scan_default(hostile_svg);
    assert_eq!(report.format, FileFormat::Svg);
    assert_ne!(report.verdict, Verdict::Clean, "{:?}", report.findings);
    assert!(
        report.has(ThreatKind::HtmlActiveContent),
        "expected HtmlActiveContent, got {:?}",
        report.findings
    );

    // Direct sanitize produces a clean sterile SVG copy.
    let clean = sanitize(hostile_svg, &ScanPolicy::default(), &SanitizeOptions::default()).unwrap();
    assert_eq!(clean.format, FileFormat::Svg);
    assert_eq!(clean.verification.verdict, Verdict::Clean, "{:?}", clean.verification.findings);
    let out_text = std::str::from_utf8(&clean.bytes).unwrap();
    assert!(!out_text.contains("<script"), "{out_text}");
    assert!(!out_text.contains("onload"), "{out_text}");
    assert!(!out_text.contains("foreignObject"), "{out_text}");
    assert!(!out_text.contains("javascript:"), "{out_text}");
    assert!(out_text.contains("rect"), "{out_text}");

    // Guest Sanitize agrees.
    let (code, env) = ask(Op::Sanitize, flags::SANITIZE_ALL, hostile_svg);
    assert_eq!(code, status::OK);
    let (kind, payload) = envelope::open(&env).unwrap();
    let sd = decode_sanitized(kind, payload).unwrap();
    assert_eq!(sd.format, FileFormat::Svg);
    assert_eq!(sd.verification.verdict, Verdict::Clean);

    // Guest Preview works on the sterile SVG.
    let (code, env) = ask(Op::Preview, 0, &clean.bytes);
    assert_eq!(code, status::OK);
    let (kind, payload) = envelope::open(&env).unwrap();
    let prev = decode_preview(kind, payload).unwrap();
    assert_eq!(prev.format, FileFormat::Svg);
    assert!(!prev.sections.is_empty());

    // Guest Render emits 1 page with drawing primitives.
    let (code, env) = ask(Op::Render, 0, &clean.bytes);
    assert_eq!(code, status::OK);
    let (kind, payload) = envelope::open(&env).unwrap();
    let page = decode_page(kind, payload).unwrap();
    assert_eq!(page.pages, 1);
    assert!(!page.prims.is_empty(), "expected primitives in rendered SVG page");
}

#[test]
fn eml_xray_and_preview_detect_script_and_executable_attachment() {
    // Base64 for "MZ\x90\x00\x03\x00\x00\x00" is "TVqQAAMAAAA=".
    let eml = concat!(
        "From: sender@example.com\r\n",
        "To: reader@example.com\r\n",
        "Subject: Check attachment\r\n",
        "Date: Mon, 27 Dec 2026 04:05:00 +0000\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"bnd42\"\r\n",
        "\r\n",
        "--bnd42\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Plain message body.\r\n",
        "--bnd42\r\n",
        "Content-Type: text/html; charset=utf-8\r\n",
        "\r\n",
        "<html><body><script>alert(1)</script><p>HTML part</p></body></html>\r\n",
        "--bnd42\r\n",
        "Content-Type: application/octet-stream; name=\"evil.exe\"\r\n",
        "Content-Disposition: attachment; filename=\"evil.exe\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "TVqQAAMAAAA=\r\n",
        "--bnd42--\r\n",
    )
    .as_bytes();

    // X-Ray identifies EML, flags active HTML script and embedded executable.
    let report = scan_default(eml);
    assert_eq!(report.format, FileFormat::Eml);
    assert_ne!(report.verdict, Verdict::Clean, "{:?}", report.findings);
    assert!(
        report.has(ThreatKind::HtmlActiveContent),
        "expected HtmlActiveContent, got {:?}",
        report.findings
    );
    assert!(
        report.has(ThreatKind::EmbeddedExecutable),
        "expected EmbeddedExecutable, got {:?}",
        report.findings
    );

    // Guest Scan matches direct scan.
    let (code, env) = ask(Op::Scan, 0, eml);
    assert_eq!(code, status::OK);
    let (kind, payload) = envelope::open(&env).unwrap();
    let guest_report = decode_report(kind, payload).unwrap();
    assert_eq!(guest_report.format, FileFormat::Eml);

    // Guest Preview extracts headers, body, and attachment metadata.
    let (code, env) = ask(Op::Preview, 0, eml);
    assert_eq!(code, status::OK);
    let (kind, payload) = envelope::open(&env).unwrap();
    assert_eq!(kind, PayloadKind::Preview);
    let prev = decode_preview(kind, payload).unwrap();
    assert_eq!(prev.format, FileFormat::Eml);
    let dump = format!("{:?}", prev.sections);
    assert!(dump.contains("Check attachment"), "{dump}");
    assert!(dump.contains("Plain message body"), "{dump}");
    assert!(dump.contains("evil.exe"), "{dump}");
}

#[test]
fn webp_and_tiff_sniff_as_magic_images() {
    let mut webp = Vec::from(&b"RIFF"[..]);
    webp.extend_from_slice(&12u32.to_le_bytes());
    webp.extend_from_slice(b"WEBPVP8 ");
    webp.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(sniff(&webp), Magic::Image(FileFormat::Webp));

    let tiff_le = b"II*\0\x08\0\0\0\0\0";
    assert_eq!(sniff(tiff_le), Magic::Image(FileFormat::Tiff));

    let tiff_be = b"MM\0*\0\0\0\x08\0\0";
    assert_eq!(sniff(tiff_be), Magic::Image(FileFormat::Tiff));

    assert_eq!(scan_default(&webp).format, FileFormat::Webp);
    assert_eq!(scan_default(tiff_le).format, FileFormat::Tiff);
    assert_eq!(scan_default(tiff_be).format, FileFormat::Tiff);
}
