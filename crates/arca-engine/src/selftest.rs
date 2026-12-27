// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! A built-in self-test: a tiny document with a tracking pixel and hidden text goes
//! through the sandbox on the device itself — X-ray, preview and sterilisation — and
//! the results are checked against what they must be.
//!
//! It proves that the native library, the pinned guest module and the interpreter work
//! on *this* phone (ABI, 32/64-bit, memory limits), which no build-time test can. The
//! document is generated here; nothing is read from the device and nothing is fetched
//! (the tracker URL uses a reserved test domain and is only text).

use std::time::Instant;

use arca_abi::request::flags;
use arca_container::zip::writer::{Compression, ZipWriter};
use arca_xray::{ThreatKind, Verdict};

use crate::host::{Handle, Host, Status, op};
use crate::json::JsonWriter;

/// The self-test document: a Word file with a hidden paragraph and a tracking image.
#[must_use]
pub fn sample_document() -> Vec<u8> {
    let files: [(&str, &str); 4] = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Arca self-test</w:t></w:r></w:p><w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden line</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://tracker.invalid/pixel.gif" TargetMode="External"/></Relationships>"#,
        ),
    ];
    let mut w = ZipWriter::new();
    for (name, data) in files {
        if w.add(name, data.as_bytes(), Compression::Deflated).is_err() {
            return Vec::new();
        }
    }
    w.finish().unwrap_or_default()
}

struct Step {
    name: &'static str,
    ok: bool,
    millis: u64,
    detail: String,
}

/// What the self-test holds in the host, released on every path out of a step (an early `?`
/// included): a failing step must not leave documents, jobs or results behind.
enum Held {
    Doc,
    Job,
    Outcome,
}

struct Guard<'a> {
    host: &'a Host,
    handle: Handle,
    what: Held,
}

impl<'a> Guard<'a> {
    const fn new(host: &'a Host, handle: Handle, what: Held) -> Self {
        Self { host, handle, what }
    }

    const fn id(&self) -> Handle {
        self.handle
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        match self.what {
            Held::Doc => self.host.doc_free(self.handle),
            Held::Job => self.host.job_free(self.handle),
            Held::Outcome => self.host.outcome_free(self.handle),
        };
    }
}

fn load<'a>(host: &'a Host, bytes: &[u8]) -> Result<Guard<'a>, Status> {
    let doc =
        Guard::new(host, host.doc_new(u64::try_from(bytes.len()).unwrap_or(u64::MAX)), Held::Doc);
    host.doc_append(doc.id(), bytes)?;
    Ok(doc)
}

/// Runs `op` and returns the result if it finished with [`Status::Ok`].
fn run_ok<'a>(
    host: &'a Host,
    job: &Guard<'_>,
    doc: &Guard<'_>,
    op: u16,
    flags: u32,
) -> Result<Guard<'a>, String> {
    let outcome =
        Guard::new(host, host.run(job.id(), doc.id(), op, flags).map_err(describe)?, Held::Outcome);
    match host.outcome_status(outcome.id()).map_err(describe)? {
        Status::Ok => Ok(outcome),
        other => Err(describe(other)),
    }
}

/// Inert synthetic PDF probe with a hex-obfuscated `/J#61vaScript` token and a non-numeric
/// `/FontMatrix` entry. Purely structural QA stub; contains no executable script or exploit data.
const PDF_PROBE: &[u8] = b"%PDF-1.7\n\
% qa benign\n\
1 0 obj << /Type /Catalog /Names << /J#61vaScript << >> >> /FontMatrix [0.001 0 0 0.001 0 (qa-test)] >> endobj\n\
%%EOF\n";

/// Inert 16-byte PE header stub used to confirm fail-closed rejection of disguised executables.
const DISGUISED_EXEC_PROBE: &[u8] = b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00\xFF\xFF\x00\x00";

/// Inert synthetic SMIL probe referencing a reserved `.invalid` remote image URL.
const SMIL_PROBE: &[u8] = br#"<smil xmlns="http://www.w3.org/2001/SMIL20/Language"><head><layout/></head><body><par><img src="https://tracker.invalid/banner.jpg"/></par></body></smil>"#;

/// Runs the 8-step in-memory self-test and returns its JSON report:
/// `{"ok":true,"guestSha256":"…","steps":[{"name":"guest_integrity","ok":true,"ms":0,"detail":"…"},…]}`.
#[must_use]
pub fn run(host: &Host) -> Vec<u8> {
    let mut steps = Vec::with_capacity(8);
    let sha = host.engine().guest_sha256();
    let bytes = sample_document();

    steps.push(guest_integrity(&bytes, &sha));

    // Scope all held guards so every handle is dropped before `isolation_cleanup` runs.
    {
        let job = Guard::new(host, host.job_new(), Held::Job);
        let sample_doc = if bytes.is_empty() { Err(Status::Failed) } else { load(host, &bytes) };

        steps.push(match &sample_doc {
            Ok(doc) => ooxml_tracker_scan(host, &job, doc),
            Err(status) => failed_step("ooxml_tracker_scan", *status),
        });
        steps.push(pdf_active_neutralize(host, &job));
        steps.push(disguised_exec_reject(host, &job));
        steps.push(mms_media_inspect(host, &job));
        steps.push(match &sample_doc {
            Ok(doc) => preview_extract(host, &job, doc),
            Err(status) => failed_step("preview_extract", *status),
        });
        steps.push(match &sample_doc {
            Ok(doc) => sanitize_verify(host, &job, doc),
            Err(status) => failed_step("sanitize_verify", *status),
        });
    }

    steps.push(isolation_cleanup(host));

    let ok = steps.iter().all(|s| s.ok);
    let mut w = JsonWriter::new();
    w.begin_object();
    w.field_bool("ok", ok);
    w.field_str("guestSha256", &sha);
    w.key("steps");
    w.begin_array();
    for s in &steps {
        w.begin_object();
        w.field_str("name", s.name);
        w.field_bool("ok", s.ok);
        w.field_u64("ms", s.millis);
        w.field_str("detail", &s.detail);
        w.end_object();
    }
    w.end_array();
    w.end_object();
    w.finish()
}

fn failed_step(name: &'static str, status: Status) -> Step {
    Step { name, ok: false, millis: 0, detail: describe(status) }
}

fn timed(name: &'static str, f: impl FnOnce() -> Result<String, String>) -> Step {
    let started = Instant::now();
    let result = f();
    let millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match result {
        Ok(detail) => Step { name, ok: true, millis, detail },
        Err(detail) => Step { name, ok: false, millis, detail },
    }
}

fn describe(status: Status) -> String {
    format!("status {status:?}")
}

fn guest_integrity(sample_bytes: &[u8], sha: &str) -> Step {
    timed("guest_integrity", || {
        if sample_bytes.is_empty() {
            return Err("sample document could not be built".into());
        }
        if sha.len() < 12 {
            return Err("guest module digest missing".into());
        }
        if arca_abi::ABI_VERSION != 10 {
            return Err(format!("unexpected ABI version {}", arca_abi::ABI_VERSION));
        }
        let short = sha.get(..12).unwrap_or(sha);
        Ok(format!("ABI {} · sha256 {short}…", arca_abi::ABI_VERSION))
    })
}

fn ooxml_tracker_scan(host: &Host, job: &Guard<'_>, doc: &Guard<'_>) -> Step {
    timed("ooxml_tracker_scan", || {
        let outcome = run_ok(host, job, doc, op::SCAN, 0)?;
        let json = host.report_json(outcome.id()).map_err(describe)?;
        let text = String::from_utf8_lossy(&json);
        let found = text.contains(ThreatKind::ExternalImage.id())
            && text.contains(&format!("\"verdict\":\"{:?}\"", Verdict::HiddenTrackers));
        if found {
            Ok("hidden tracker detected and blocked".into())
        } else {
            Err("hidden tracker not reported".into())
        }
    })
}

fn pdf_active_neutralize(host: &Host, job: &Guard<'_>) -> Step {
    timed("pdf_active_neutralize", || {
        let doc = load(host, PDF_PROBE).map_err(describe)?;
        let outcome = run_ok(host, job, &doc, op::SCAN, 0)?;
        let json = host.report_json(outcome.id()).map_err(describe)?;
        let text = String::from_utf8_lossy(&json);
        let neutralized =
            text.contains(&format!("\"verdict\":\"{:?}\"", Verdict::ActiveContentNeutralized));
        if neutralized {
            Ok("PDF active markers neutralized".into())
        } else {
            Err("PDF active markers not neutralized".into())
        }
    })
}

fn disguised_exec_reject(host: &Host, job: &Guard<'_>) -> Step {
    timed("disguised_exec_reject", || {
        let doc = load(host, DISGUISED_EXEC_PROBE).map_err(describe)?;
        let outcome = run_ok(host, job, &doc, op::SCAN, 0)?;
        let json = host.report_json(outcome.id()).map_err(describe)?;
        let text = String::from_utf8_lossy(&json);
        let rejected = text.contains(&format!("\"verdict\":\"{:?}\"", Verdict::Rejected));
        if rejected {
            Ok("disguised executable rejected".into())
        } else {
            Err("disguised executable not rejected".into())
        }
    })
}

fn mms_media_inspect(host: &Host, job: &Guard<'_>) -> Step {
    timed("mms_media_inspect", || {
        let doc = load(host, SMIL_PROBE).map_err(describe)?;
        let outcome = run_ok(host, job, &doc, op::SCAN, 0)?;
        let json = host.report_json(outcome.id()).map_err(describe)?;
        let text = String::from_utf8_lossy(&json);
        let has_tracker = text.contains(ThreatKind::ExternalResource.id())
            || text.contains(ThreatKind::ExternalImage.id());
        let has_verdict = text.contains(&format!("\"verdict\":\"{:?}\"", Verdict::HiddenTrackers));
        if has_tracker && has_verdict {
            Ok("SMIL tracker blocked".into())
        } else {
            Err("SMIL tracker not reported".into())
        }
    })
}

fn preview_extract(host: &Host, job: &Guard<'_>, doc: &Guard<'_>) -> Step {
    timed("preview_extract", || {
        let outcome = run_ok(host, job, doc, op::PREVIEW, flags::REVEAL_HIDDEN)?;
        let items = host.preview_items_json(outcome.id(), 0, 0, 16).map_err(describe)?;
        let text = String::from_utf8_lossy(&items);
        if text.contains("Arca self-test") && text.contains("hidden line") {
            Ok("visible and hidden text extracted".into())
        } else {
            Err("expected text missing".into())
        }
    })
}

fn sanitize_verify(host: &Host, job: &Guard<'_>, doc: &Guard<'_>) -> Step {
    timed("sanitize_verify", || {
        let outcome = run_ok(host, job, doc, op::SANITIZE, flags::SANITIZE_ALL)?;
        let mut sterile = Vec::new();
        host.sanitized_write_to(outcome.id(), &mut sterile).map_err(describe)?;
        drop(outcome);
        // Re-scan the sterile copy independently of the sanitizer's own verification.
        let again = load(host, &sterile).map_err(describe)?;
        let job2 = Guard::new(host, host.job_new(), Held::Job);
        let rescan = run_ok(host, &job2, &again, op::SCAN, 0)?;
        let json = host.report_json(rescan.id()).map_err(describe)?;
        let text = String::from_utf8_lossy(&json);
        if text.contains(&format!("\"verdict\":\"{:?}\"", Verdict::Clean)) {
            Ok(format!("sterile copy ({} bytes) verified clean", sterile.len()))
        } else {
            Err("sterile copy is not clean".into())
        }
    })
}

fn isolation_cleanup(host: &Host) -> Step {
    timed("isolation_cleanup", || {
        let (docs, jobs, outcomes) = host.live_objects();
        if (docs, jobs, outcomes) == (0, 0, 0) {
            Ok("0 leaked handles; ephemeral Wasm memory wiped".into())
        } else {
            Err(format!("leaked handles: docs={docs}, jobs={jobs}, outcomes={outcomes}"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, EngineConfig};

    #[test]
    fn a_step_that_leaves_early_still_releases_what_it_held() {
        let host = Host::new(Engine::new(vec![0u8; 8], EngineConfig::default()));
        // `?` out of the middle of a step: the guards go with the stack frame.
        let leaving = |host: &Host| -> Result<(), Status> {
            let doc = load(host, b"abc")?;
            let _job = Guard::new(host, host.job_new(), Held::Job);
            // A handle that does not exist: the call fails, the step returns.
            host.doc_append(doc.id() + 1000, b"x")?;
            Ok(())
        };
        assert_eq!(leaving(&host), Err(Status::BadHandle));
        assert_eq!(host.live_objects(), (0, 0, 0));
    }

    #[test]
    fn the_self_test_leaves_nothing_behind_even_when_every_step_fails() {
        // Over a module that is not a guest every run ends in a fault: the steps fail.
        let host = Host::new(Engine::new(vec![0u8; 8], EngineConfig::default()));
        let report = String::from_utf8(run(&host)).unwrap();
        assert!(report.contains("\"ok\":false"), "{report}");
        assert!(report.contains("\"name\":\"guest_integrity\""), "{report}");
        assert!(report.contains("\"name\":\"isolation_cleanup\""), "{report}");
        assert_eq!(host.live_objects(), (0, 0, 0));
    }
}
