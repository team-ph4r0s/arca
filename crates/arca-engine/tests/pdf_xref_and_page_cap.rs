// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Security regression tests for `page_json` output capping, non-finite float
//! handling in `PageModel`/`Prim` wire decoding, and PDF sparse-object xref
//! table expansion during decryption.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration tests")]

use arca_abi::wire::{self, DecodeLimits};
use arca_engine::render::{MAX_PAGE_JSON_BYTES, page_json};
use arca_preview::decrypt;
use arca_preview::page::{PageModel, Prim};

const ENC_OPEN_PDF: &[u8] = include_bytes!("../../../tests/fixtures/enc-open.pdf");

fn all_floats_finite(page: &PageModel) -> bool {
    if !page.width.is_finite() || !page.height.is_finite() {
        return false;
    }
    for prim in &page.prims {
        let ok = match prim {
            Prim::Path { ops, width, .. } => width.is_finite() && ops.iter().all(|v| v.is_finite()),
            Prim::Text { x, y, size, angle, width, .. } => {
                [x, y, size, angle, width].iter().all(|v| v.is_finite())
            }
            Prim::Image { m, .. } => m.iter().all(|v| v.is_finite()),
            Prim::Save | Prim::Restore => true,
            Prim::Clip { x, y, w, h } => [x, y, w, h].iter().all(|v| v.is_finite()),
            Prim::ClipPath { ops, .. } => ops.iter().all(|v| v.is_finite()),
            Prim::PathEx { ops, width, dash, dash_offset, miter_limit, gradient, .. } => {
                width.is_finite()
                    && dash_offset.is_finite()
                    && miter_limit.is_finite()
                    && ops.iter().all(|v| v.is_finite())
                    && dash.iter().all(|v| v.is_finite())
                    && gradient.as_ref().is_none_or(|g| {
                        g.coords.iter().all(|v| v.is_finite())
                            && g.stops.iter().all(|s| s.offset.is_finite())
                    })
            }
        };
        if !ok {
            return false;
        }
    }
    true
}

fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn parse_ascii_usize(bytes: &[u8]) -> Option<usize> {
    let text = core::str::from_utf8(bytes).ok()?;
    let digits = text.split_ascii_whitespace().next()?;
    digits.parse().ok()
}

fn strip_size_entry(dict_body: &str) -> String {
    let tokens: Vec<&str> = dict_body.split_ascii_whitespace().collect();
    let mut kept = Vec::with_capacity(tokens.len());
    let mut skip_next = false;
    for tok in tokens {
        if skip_next {
            skip_next = false;
            continue;
        }
        if tok == "/Size" {
            skip_next = true;
            continue;
        }
        kept.push(tok);
    }
    kept.join(" ")
}

fn append_sparse_object_update(pdf: &[u8], sparse_obj_num: u32) -> Vec<u8> {
    let base = pdf
        .get(..pdf.len().min(1024))
        .and_then(|head| head.windows(5).position(|w| w == b"%PDF-"))
        .unwrap_or(0);
    let prev_pos = find_last(pdf, b"startxref").expect("startxref in fixture");
    let prev_tail = pdf.get(prev_pos + b"startxref".len()..).expect("startxref tail");
    let prev_off = parse_ascii_usize(prev_tail).expect("numeric startxref offset");

    let trailer_pos = find_last(pdf, b"trailer").expect("trailer in fixture");
    let trailer_tail = pdf.get(trailer_pos..).expect("trailer tail");
    let dict_start =
        trailer_tail.windows(2).position(|w| w == b"<<").expect("trailer dict open") + trailer_pos;
    let dict_end = find_last(pdf, b">>").expect("trailer dict close");
    let orig_dict = String::from_utf8_lossy(pdf.get(dict_start + 2..dict_end).expect("dict body"));
    let base_dict = strip_size_entry(&orig_dict);

    let mut out = pdf.to_vec();
    out.push(b'\n');
    let obj_off = out.len().saturating_sub(base);
    out.extend_from_slice(format!("{sparse_obj_num} 0 obj\n42\nendobj\n").as_bytes());
    let xref_off = out.len().saturating_sub(base);
    let new_size = sparse_obj_num.saturating_add(1);
    out.extend_from_slice(
        format!(
            "xref\n{sparse_obj_num} 1\n{obj_off:010} 00000 n \ntrailer\n<< {base_dict} /Size {new_size} /Prev {prev_off} >>\nstartxref\n{xref_off}\n%%EOF\n"
        )
        .as_bytes(),
    );
    out
}

#[test]
fn page_json_sanitizes_non_finite_floats() {
    let page = PageModel {
        width: f32::NAN,
        height: f32::INFINITY,
        index: 0,
        pages: 1,
        truncated: false,
        approximate: false,
        prims: vec![
            Prim::Text {
                x: f32::NEG_INFINITY,
                y: f32::NAN,
                size: f32::INFINITY,
                angle: f32::NAN,
                width: f32::NEG_INFINITY,
                style: 0,
                color: 0xFF00_0000,
                text: "ok".to_owned(),
            },
            Prim::Clip { x: f32::NAN, y: f32::INFINITY, w: f32::NEG_INFINITY, h: f32::NAN },
        ],
    };
    let json = String::from_utf8(page_json(&page)).expect("valid utf8 json");
    assert!(!json.contains("NaN"), "non-finite NaN leaked: {json}");
    assert!(!json.contains("Infinity"), "non-finite Infinity leaked: {json}");
    assert!(!json.contains("inf"), "non-finite inf leaked: {json}");
}

#[test]
fn page_json_rejects_oversized_or_bounded_output() {
    let chunk = "a".repeat(600);
    let prims = (0..16_384)
        .map(|_| Prim::Text {
            x: 10.0,
            y: 20.0,
            size: 12.0,
            angle: 0.0,
            width: 100.0,
            style: 0,
            color: 0xFF00_0000,
            text: chunk.clone(),
        })
        .collect();
    let page = PageModel {
        width: 595.0,
        height: 842.0,
        index: 0,
        pages: 1,
        truncated: false,
        approximate: false,
        prims,
    };
    let out = page_json(&page);
    assert!(
        out.len() <= MAX_PAGE_JSON_BYTES,
        "page_json emitted {} bytes, exceeding cap {MAX_PAGE_JSON_BYTES}",
        out.len()
    );
}

#[test]
fn non_finite_page_prim_is_sanitized_or_rejected() {
    let page = PageModel {
        width: f32::NAN,
        height: f32::INFINITY,
        index: 0,
        pages: 1,
        truncated: false,
        approximate: false,
        prims: vec![
            Prim::Path {
                ops: vec![0.0, f32::NAN, f32::INFINITY],
                fill: 0xFF00_0000,
                stroke: 0,
                width: f32::NEG_INFINITY,
                even_odd: false,
            },
            Prim::Text {
                x: f32::INFINITY,
                y: f32::NEG_INFINITY,
                size: f32::NAN,
                angle: f32::INFINITY,
                width: f32::NAN,
                style: 0,
                color: 0xFF00_0000,
                text: "t".to_owned(),
            },
            Prim::Image {
                m: [f32::NAN, 0.0, 0.0, f32::INFINITY, 0.0, f32::NEG_INFINITY],
                label: "img".to_owned(),
                id: 0,
            },
            Prim::Clip { x: f32::NAN, y: f32::INFINITY, w: f32::NEG_INFINITY, h: f32::NAN },
        ],
    };
    let encoded = wire::to_bytes(&page).expect("encode PageModel");
    if let Ok(decoded) = wire::from_bytes::<PageModel>(&encoded, DecodeLimits::default()) {
        assert!(
            all_floats_finite(&decoded),
            "decoded PageModel still contains non-finite floats: {decoded:?}"
        );
    }
}

#[test]
fn pdf_sparse_object_num_does_not_allocate_320mb() {
    let crafted = append_sparse_object_update(ENC_OPEN_PDF, 15_999_999);
    if let Ok(decrypted) = decrypt(&crafted, b"") {
        assert!(
            decrypted.bytes.len() < (2 << 20),
            "decrypted PDF expanded to {} bytes from a sparse object number",
            decrypted.bytes.len()
        );
    }
}
