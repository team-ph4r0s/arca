// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

use super::*;
use crate::report::{ReportBuilder, Verdict, XRayReport};
use crate::{FileFormat, ScanPolicy};
use arca_container::InflateBudget;

fn run_scanner(
    data: &[u8],
    f: impl FnOnce(&mut Ctx<'_>, &[u8], &str) -> Result<(), Abort>,
) -> XRayReport {
    let policy = ScanPolicy::default();
    let mut ctx = Ctx {
        policy: &policy,
        budget: InflateBudget::new(policy.inflate_budget, policy.aggregate_ratio, 16 << 20)
            .with_original_input(data.len() as u64),
        report: ReportBuilder::new(policy.max_findings),
        depth: 0,
        top_format: FileFormat::PlainText,
        attr_collisions: true,
    };
    let outcome = f(&mut ctx, data, "");
    let rejection = outcome.err().map(|a| {
        ctx.report.add(a.kind, &a.location, a.reason.clone());
        a.reason
    });
    let facts = ctx.report.facts();
    let (verdict, rejection_msg) = match rejection {
        Some(r) => (Verdict::Rejected, r),
        None if facts.active => (Verdict::ActiveContentNeutralized, String::new()),
        None if facts.coverage_gap => (Verdict::Unverified, String::new()),
        None if facts.tracker => (Verdict::HiddenTrackers, String::new()),
        None => (Verdict::Clean, String::new()),
    };
    let (findings, rest) = ctx.report.into_parts();
    XRayReport {
        format: FileFormat::PlainText,
        verdict,
        rejection: rejection_msg,
        sha256: String::new(),
        findings,
        macros: rest.macros,
        external_refs: rest.external_refs,
        metadata: rest.metadata,
        embedded: rest.embedded,
        stats: rest.stats,
    }
}

#[test]
fn detection_handles_prolog_and_headers() {
    assert!(looks_like_smil("\u{FEFF}<?xml version=\"1.0\"?><!-- c --><s:SMIL/>"));
    assert!(looks_like_smil("<!DOCTYPE smil [<!ENTITY x \"y\">]><smil/>"));
    assert!(!looks_like_smil("<svg><animate/></svg>"));
    assert!(looks_like_vcard(b"\xEF\xBB\xBFbegin:vcard\r\nVERSION:3.0\r\nEND:VCARD\r\n"));
    assert!(!looks_like_vcard(b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n"));
    assert!(looks_like_icalendar(b"BEGIN:VCALENDAR\nVERSION:2.0\nEND:VCALENDAR\n"));
    assert!(!looks_like_icalendar(b"plain text"));
}

#[test]
fn smil_benign_cid_is_clean() {
    let smil = br#"<smil><body><par><img src="cid:pic1@mms"/><text src="cid:txt1@mms"/></par></body></smil>"#;
    let r = run_scanner(smil, scan_smil);
    assert_eq!(r.verdict, Verdict::Clean, "{:#?}", r.findings);
}

#[test]
fn smil_remote_url_is_hidden_trackers() {
    let smil =
        br#"<smil><body><par><img src="https://tracker.invalid/p.png"/></par></body></smil>"#;
    let r = run_scanner(smil, scan_smil);
    assert_eq!(r.verdict, Verdict::HiddenTrackers, "{:#?}", r.findings);
    assert!(r.external_refs.iter().any(|e| e.target.contains("tracker.invalid")));
}

#[test]
fn smil_script_events_and_dangerous_schemes_are_active() {
    let smil = br#"<smil><body><script>alert(1)</script><img src="file:///etc/passwd" onClick="x()"/><ref src="data:image/svg+xml,&lt;svg onload=1/&gt;"/><video src="smb://host/share"/><a href="javascript:void(0)"/></body></smil>"#;
    let r = run_scanner(smil, scan_smil);
    assert_eq!(r.verdict, Verdict::ActiveContentNeutralized, "{:#?}", r.findings);
    assert!(r.has(ThreatKind::HtmlActiveContent));
    assert!(r.has(ThreatKind::DangerousProtocolUri));
}

#[test]
fn smil_doctype_is_rejected() {
    let smil = br#"<!DOCTYPE smil [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><smil>&xxe;</smil>"#;
    let r = run_scanner(smil, scan_smil);
    assert_eq!(r.verdict, Verdict::Rejected);
    assert!(r.has(ThreatKind::XmlEntityAttack));
}

#[test]
fn vcard_benign_is_clean() {
    let vcf = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Alice Example\r\nTEL:+15550100\r\nURL:https://example.org\r\nEND:VCARD\r\n";
    let r = run_scanner(vcf, scan_vcard);
    assert_eq!(r.verdict, Verdict::Clean, "{:#?}", r.findings);
}

#[test]
fn vcard_remote_photo_is_external_image() {
    let vcf = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Bob\r\nPHOTO;VALUE=URI:https://tracker.invalid/p.jpg\r\nEND:VCARD\r\n";
    let r = run_scanner(vcf, scan_vcard);
    assert_eq!(r.verdict, Verdict::HiddenTrackers, "{:#?}", r.findings);
    assert!(r.has(ThreatKind::ExternalImage));
}

#[test]
fn vcard_base64_executables_are_caught() {
    // Folded "MZ\x90\x00" stub.
    let mz = b"BEGIN:VCARD\r\nVERSION:3.0\r\nPHOTO;ENCODING=b;TYPE=JPEG:\r\n TVqQ\r\n AA==\r\nEND:VCARD\r\n";
    let r = run_scanner(mz, scan_vcard);
    assert_eq!(r.verdict, Verdict::ActiveContentNeutralized, "{:#?}", r.findings);
    assert!(r.has(ThreatKind::EmbeddedExecutable));

    // Base64 "dex\n035\0" stub.
    let dex =
        b"BEGIN:VCARD\r\nVERSION:3.0\r\nPHOTO;ENCODING=BASE64;JPEG:ZGV4CjAzNQA=\r\nEND:VCARD\r\n";
    let r2 = run_scanner(dex, scan_vcard);
    assert!(r2.has(ThreatKind::EmbeddedExecutable), "{:#?}", r2.findings);
}

#[test]
fn icalendar_dangerous_url_outlook_prop_and_bidi() {
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nSUMMARY:Hi \u{202E}txt.exe\r\nURL:ms-msdt:/id PCWDiagnostic /skip force\r\nX-MS-OLK-FORCEINSPECTOROPEN:TRUE\r\nDESCRIPTION:See <script>alert(1)</script>\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let r = run_scanner(ics.as_bytes(), scan_icalendar);
    assert_eq!(r.verdict, Verdict::ActiveContentNeutralized, "{:#?}", r.findings);
    assert!(r.has(ThreatKind::DangerousProtocolUri));
    assert!(r.has(ThreatKind::BidiOverride));
    assert!(r.has(ThreatKind::HtmlActiveContent));
}
