//! Performance and linear-scaling tests for XML tokenization and multi-sheet
//! workbook rendering through the real `arca_guest_xray.wasm` guest (Issue #21).
//!
//! Build the guest first, then point the test at it:
//!
//! ```text
//! cargo build -p arca-guest-xray --target wasm32-unknown-unknown --profile guest
//! ARCA_GUEST_WASM=target/wasm32-unknown-unknown/guest/arca_guest_xray.wasm \
//!     cargo test -p arca-guest-xray --test perf_xml_and_sheets -- --include-ignored --nocapture
//! ```
//!
//! Without `ARCA_GUEST_WASM` (or `ARCA_GUEST_XRAY_WASM`) the tests skip
//! silently **unless** `ARCA_REQUIRE_E2E` is set, in which case a missing guest
//! module is a hard failure.

#![allow(clippy::print_stderr, clippy::unwrap_used, clippy::panic, reason = "integration test")]

use std::fmt::Write as _;

use arca_abi::request::{Op, flags, header};
use arca_abi::status;
use arca_container::zip::writer::{Compression, ZipWriter};
use arca_guest_xray::{decode_page, decode_preview, decode_report, decode_sanitized};
use arca_sandbox::{GuestModule, GuestOutput, RunOptions, Sandbox, SandboxError, SandboxPolicy};
use arca_xray::Verdict;

/// Upper bound on `Op::Scan` fuel per *compressed* input byte for the synthetic
/// 400-row spreadsheet (whose XML compresses ~8–10× in DEFLATE).
///
/// Post-Wave-5 zero-alloc tokenizer measures ~5,500 fuel/compressed byte here
/// (and drops `sheet.xlsx` `Scan` 4,197 -> 3,526 fuel/B, `Render` 3.16×, and
/// `sheet.ods` `Render` 4.10×); 6,500 leaves headroom against compiler churn
/// while catching regressions.
const MAX_SCAN_FUEL_PER_BYTE: u64 = 6_500;

fn run_op(
    sandbox: &Sandbox,
    m: &GuestModule,
    op: Op,
    op_flags: u32,
    doc: &[u8],
) -> Result<GuestOutput, SandboxError> {
    sandbox.run_request(m, &header(op, op_flags), doc, &RunOptions::new())
}

fn e2e_required() -> bool {
    std::env::var_os("ARCA_REQUIRE_E2E").is_some_and(|v| !v.is_empty() && v != "0")
}

fn guest() -> Option<GuestModule> {
    let Some(path) =
        std::env::var_os("ARCA_GUEST_WASM").or_else(|| std::env::var_os("ARCA_GUEST_XRAY_WASM"))
    else {
        assert!(
            !e2e_required(),
            "ARCA_REQUIRE_E2E is set but ARCA_GUEST_WASM is not: the perf tests would verify nothing"
        );
        return None;
    };
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {path:?}: {e}"));
    Some(GuestModule::new("arca-guest-xray", bytes))
}

fn build_shared_strings(count: usize) -> String {
    let mut strings = String::new();
    write!(
        strings,
        r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{count}" uniqueCount="{count}">"#
    )
    .unwrap();
    for i in 0..count {
        write!(strings, "<si><t>Item {i} description</t></si>").unwrap();
    }
    strings.push_str("</sst>");
    strings
}

fn build_worksheet(rows: usize, shared_count: u64, seed: u64) -> String {
    let mut sheet = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    let mut x = seed;
    for r in 1..=rows {
        write!(sheet, r#"<row r="{r}">"#).unwrap();
        for c in 0..12u8 {
            let col = char::from(b'A'.saturating_add(c));
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            match c % 3 {
                0 => {
                    write!(sheet, r#"<c r="{col}{r}" t="s"><v>{}</v></c>"#, x % shared_count)
                        .unwrap();
                }
                1 => write!(
                    sheet,
                    r#"<c r="{col}{r}" s="1"><v>{}.{:04}</v></c>"#,
                    x % 10_000,
                    x % 9_973
                )
                .unwrap(),
                _ => write!(sheet, r#"<c r="{col}{r}"><v>{}</v></c>"#, x % 1_000_000).unwrap(),
            }
        }
        write!(sheet, r#"<c r="M{r}"><f>SUM(B{r}:D{r})</f><v>0</v></c></row>"#).unwrap();
    }
    sheet.push_str("</sheetData></worksheet>");
    sheet
}

/// Builds a single-sheet XLSX workbook with `rows` × 12 data cells plus one
/// formula column per row.
fn xlsx_single_sheet(rows: usize) -> Vec<u8> {
    xlsx_multi_sheet(1, rows)
}

/// Builds an XLSX workbook with `sheet_count` sheets, each holding
/// `rows_per_sheet` × 12 data cells plus one formula column per row.
fn xlsx_multi_sheet(sheet_count: usize, rows_per_sheet: usize) -> Vec<u8> {
    const SHARED_COUNT: usize = 2_000;
    let strings = build_shared_strings(SHARED_COUNT);
    let shared_mod = u64::try_from(SHARED_COUNT).unwrap();

    let mut content_types = String::from(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#,
    );
    let mut wb_sheets = String::new();
    let mut wb_rels = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut sheet_parts: Vec<(String, String)> = Vec::with_capacity(sheet_count);

    for i in 0..sheet_count {
        let num = i.saturating_add(1);
        write!(
            content_types,
            r#"<Override PartName="/xl/worksheets/sheet{num}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        )
        .unwrap();
        write!(wb_sheets, r#"<sheet name="Sheet{num}" sheetId="{num}" r:id="rId{num}"/>"#).unwrap();
        write!(
            wb_rels,
            r#"<Relationship Id="rId{num}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{num}.xml"/>"#
        )
        .unwrap();
        let seed = 0x9E37_79B9_7F4A_7C15_u64.wrapping_add(u64::try_from(num).unwrap());
        sheet_parts.push((
            format!("xl/worksheets/sheet{num}.xml"),
            build_worksheet(rows_per_sheet, shared_mod, seed),
        ));
    }
    content_types.push_str("</Types>");
    let workbook = format!(
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{wb_sheets}</sheets></workbook>"#
    );
    wb_rels.push_str(
        r#"<Relationship Id="rId1000" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#,
    );
    let root_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

    let mut w = ZipWriter::new();
    w.add("[Content_Types].xml", content_types.as_bytes(), Compression::Deflated).unwrap();
    w.add("_rels/.rels", root_rels.as_bytes(), Compression::Deflated).unwrap();
    w.add("xl/workbook.xml", workbook.as_bytes(), Compression::Deflated).unwrap();
    w.add("xl/_rels/workbook.xml.rels", wb_rels.as_bytes(), Compression::Deflated).unwrap();
    w.add("xl/sharedStrings.xml", strings.as_bytes(), Compression::Deflated).unwrap();
    for (name, xml) in &sheet_parts {
        w.add(name, xml.as_bytes(), Compression::Deflated).unwrap();
    }
    w.finish().unwrap()
}

fn log_stats(label: &str, input_bytes: usize, out: &GuestOutput) {
    let bytes_u64 = u64::try_from(input_bytes).unwrap().max(1);
    let fuel_per_byte = out.stats.fuel_consumed / bytes_u64;
    let peak_mib_x100 =
        u64::try_from(out.stats.peak_memory_bytes).unwrap().saturating_mul(100) / (1 << 20);
    eprintln!(
        "{label:<22} bytes={input_bytes:>8} fuel={:>12} fuel/B={fuel_per_byte:>5} peak={}.{:02} MiB wall={} ms",
        out.stats.fuel_consumed,
        peak_mib_x100 / 100,
        peak_mib_x100 % 100,
        out.stats.wall_time.as_millis()
    );
}

#[test]
#[ignore = "needs the built guest: set ARCA_GUEST_WASM and run with --include-ignored"]
fn xml_tokenizer_fuel_budget_on_large_spreadsheet() {
    let Some(m) = guest() else {
        eprintln!("skipped: ARCA_GUEST_WASM not set");
        return;
    };
    let sandbox = Sandbox::new(SandboxPolicy::default(), [m.pin()]);
    let doc = xlsx_single_sheet(400);
    let bytes_u64 = u64::try_from(doc.len()).unwrap().max(1);

    let scan_out = run_op(&sandbox, &m, Op::Scan, 0, &doc)
        .unwrap_or_else(|e| panic!("Scan failed within default budget: {e}"));
    assert_eq!(scan_out.status, status::OK);
    let report = decode_report(scan_out.kind, &scan_out.payload).unwrap();
    assert_eq!(report.verdict, Verdict::Clean);
    log_stats("xlsx400 Scan", doc.len(), &scan_out);
    let scan_fuel_per_byte = scan_out.stats.fuel_consumed / bytes_u64;
    assert!(
        scan_fuel_per_byte < MAX_SCAN_FUEL_PER_BYTE,
        "Scan used {scan_fuel_per_byte} fuel/B (ceiling {MAX_SCAN_FUEL_PER_BYTE})"
    );

    let preview_out = run_op(&sandbox, &m, Op::Preview, flags::REVEAL_HIDDEN, &doc)
        .unwrap_or_else(|e| panic!("Preview failed within default budget: {e}"));
    assert_eq!(preview_out.status, status::OK);
    let preview = decode_preview(preview_out.kind, &preview_out.payload).unwrap();
    assert!(!preview.sections.is_empty());
    log_stats("xlsx400 Preview", doc.len(), &preview_out);

    let sanitize_out = run_op(&sandbox, &m, Op::Sanitize, flags::SANITIZE_ALL, &doc)
        .unwrap_or_else(|e| panic!("Sanitize failed within default budget: {e}"));
    assert_eq!(sanitize_out.status, status::OK);
    let sanitized = decode_sanitized(sanitize_out.kind, &sanitize_out.payload).unwrap();
    assert_eq!(sanitized.verification.verdict, Verdict::Clean);
    log_stats("xlsx400 Sanitize", doc.len(), &sanitize_out);

    let render_out = run_op(&sandbox, &m, Op::Render, 0, &doc)
        .unwrap_or_else(|e| panic!("Render failed within default budget: {e}"));
    assert_eq!(render_out.status, status::OK);
    let page = decode_page(render_out.kind, &render_out.payload).unwrap();
    assert!(page.pages >= 1 && !page.prims.is_empty());
    log_stats("xlsx400 Render p0", doc.len(), &render_out);
}

#[test]
#[ignore = "needs the built guest: set ARCA_GUEST_WASM and run with --include-ignored"]
fn multi_sheet_workbook_render_stays_within_fuel_budget() {
    let Some(m) = guest() else {
        eprintln!("skipped: ARCA_GUEST_WASM not set");
        return;
    };
    let sandbox = Sandbox::new(SandboxPolicy::default(), [m.pin()]);
    let doc = xlsx_multi_sheet(12, 40);

    let first_out = run_op(&sandbox, &m, Op::Render, 0, &doc)
        .unwrap_or_else(|e| panic!("Render page 0 failed within default budget: {e}"));
    assert_eq!(first_out.status, status::OK);
    let first = decode_page(first_out.kind, &first_out.payload).unwrap();
    assert_eq!(first.index, 0);
    assert!(first.pages >= 12, "expected at least 12 pages across 12 sheets, got {}", first.pages);
    assert!(!first.prims.is_empty());
    log_stats("xlsx12x40 Render p0", doc.len(), &first_out);

    let last_idx = first.pages.checked_sub(1).unwrap();
    let last_out = run_op(&sandbox, &m, Op::Render, last_idx, &doc)
        .unwrap_or_else(|e| panic!("Render last page failed within default budget: {e}"));
    assert_eq!(last_out.status, status::OK);
    let last = decode_page(last_out.kind, &last_out.payload).unwrap();
    assert_eq!(last.index, last_idx);
    assert_eq!(last.pages, first.pages);
    assert!(!last.prims.is_empty());
    log_stats(&format!("xlsx12x40 Render p{last_idx}"), doc.len(), &last_out);
    eprintln!("xlsx12x40 total_pages={}", first.pages);
}
