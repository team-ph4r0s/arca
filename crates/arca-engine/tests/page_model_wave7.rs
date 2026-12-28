// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

//! Wave 7 regression tests for extended `PageModel` primitives (`ClipPath`, `PathEx`,
//! `Gradient`) wire validation and Option A `page_json` array serialization.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration tests")]

use arca_abi::wire::{self, DecodeLimits, WireError};
use arca_engine::render::{MAX_PAGE_JSON_BYTES, page_json, page_json_within};
use arca_preview::page::{
    Gradient, GradientKind, GradientStop, MAX_DASH_LEN, MAX_GRADIENT_STOPS, PageModel, Prim, cap,
    join, op,
};

fn page_with(prims: Vec<Prim>) -> PageModel {
    PageModel {
        width: 612.0,
        height: 792.0,
        index: 0,
        pages: 1,
        prims,
        truncated: false,
        approximate: false,
    }
}

fn roundtrip(page: &PageModel) -> Result<PageModel, WireError> {
    let bytes = wire::to_bytes(page).expect("encode PageModel");
    wire::from_bytes::<PageModel>(&bytes, DecodeLimits::default())
}

#[test]
fn clip_path_and_path_ex_wire_roundtrip() {
    let page = page_with(vec![
        Prim::Save,
        Prim::ClipPath {
            ops: vec![op::MOVE, 0.0, 0.0, op::LINE, 100.0, 20.0, op::LINE, 80.0, 120.0, op::CLOSE],
            even_odd: false,
        },
        Prim::ClipPath {
            ops: vec![op::MOVE, 10.0, 10.0, op::LINE, 50.0, 10.0, op::CLOSE],
            even_odd: true,
        },
        Prim::PathEx {
            ops: vec![op::MOVE, 1.0, 2.0, op::LINE, 3.0, 4.0],
            fill: 0,
            stroke: 0xFF11_2233,
            width: 2.0,
            even_odd: false,
            dash: vec![4.0, 2.0],
            dash_offset: 1.0,
            cap: cap::ROUND,
            join: join::BEVEL,
            miter_limit: 6.0,
            gradient: None,
        },
        Prim::PathEx {
            ops: vec![op::MOVE, 0.0, 0.0, op::LINE, 100.0, 100.0],
            fill: 0,
            stroke: 0,
            width: 0.0,
            even_odd: false,
            dash: Vec::new(),
            dash_offset: 0.0,
            cap: cap::BUTT,
            join: join::MITER,
            miter_limit: 10.0,
            gradient: Some(Gradient {
                kind: GradientKind::Linear,
                coords: [0.0, 0.0, 100.0, 100.0, 0.0, 0.0],
                stops: vec![
                    GradientStop { offset: 0.0, color: 0xFFFF_0000 },
                    GradientStop { offset: 1.0, color: 0xFF00_00FF },
                ],
            }),
        },
        Prim::PathEx {
            ops: vec![op::MOVE, 50.0, 50.0, op::LINE, 60.0, 60.0],
            fill: 0,
            stroke: 0,
            width: 1.0,
            even_odd: true,
            dash: vec![3.0, 1.5],
            dash_offset: 0.5,
            cap: cap::SQUARE,
            join: join::ROUND,
            miter_limit: 4.0,
            gradient: Some(Gradient {
                kind: GradientKind::Radial,
                coords: [50.0, 50.0, 50.0, 50.0, 0.0, 40.0],
                stops: vec![
                    GradientStop { offset: 0.0, color: 0xFFFF_FFFF },
                    GradientStop { offset: 0.5, color: 0xFF00_FF00 },
                    GradientStop { offset: 1.0, color: 0xFF00_0000 },
                ],
            }),
        },
        Prim::Restore,
    ]);

    let bytes = wire::to_bytes(&page).expect("encode PageModel");
    let decoded = wire::from_bytes::<PageModel>(&bytes, DecodeLimits::default())
        .expect("decode Wave 7 PageModel");
    assert_eq!(decoded, page);

    for cut in 0..bytes.len() {
        assert!(
            wire::from_bytes::<PageModel>(&bytes[..cut], DecodeLimits::default()).is_err(),
            "truncated buffer of length {cut} must fail"
        );
    }
}

#[test]
fn clip_path_and_path_ex_wire_reject_non_finite_floats() {
    let base_path_ex = Prim::PathEx {
        ops: vec![op::MOVE, 0.0, 0.0],
        fill: 0,
        stroke: 0xFF00_0000,
        width: 1.0,
        even_odd: false,
        dash: vec![2.0, 2.0],
        dash_offset: 0.0,
        cap: cap::BUTT,
        join: join::MITER,
        miter_limit: 10.0,
        gradient: Some(Gradient {
            kind: GradientKind::Linear,
            coords: [0.0, 0.0, 10.0, 10.0, 0.0, 0.0],
            stops: vec![
                GradientStop { offset: 0.0, color: 0xFF00_0000 },
                GradientStop { offset: 1.0, color: 0xFFFF_FFFF },
            ],
        }),
    };

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let cases = vec![
            ("clip_path.ops", Prim::ClipPath { ops: vec![op::MOVE, bad, 0.0], even_odd: false }),
            ("path_ex.ops", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { ops, .. } = &mut p {
                    ops[1] = bad;
                }
                p
            }),
            ("path_ex.width", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { width, .. } = &mut p {
                    *width = bad;
                }
                p
            }),
            ("path_ex.dash", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { dash, .. } = &mut p {
                    dash[0] = bad;
                }
                p
            }),
            ("path_ex.dash_offset", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { dash_offset, .. } = &mut p {
                    *dash_offset = bad;
                }
                p
            }),
            ("path_ex.miter_limit", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { miter_limit, .. } = &mut p {
                    *miter_limit = bad;
                }
                p
            }),
            ("gradient.coords", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { gradient: Some(g), .. } = &mut p {
                    g.coords[5] = bad;
                }
                p
            }),
            ("gradient.stop.offset", {
                let mut p = base_path_ex.clone();
                if let Prim::PathEx { gradient: Some(g), .. } = &mut p {
                    g.stops[0].offset = bad;
                }
                p
            }),
        ];

        for (label, prim) in cases {
            let err = roundtrip(&page_with(vec![prim])).expect_err(label);
            assert!(
                matches!(err, WireError::InvalidTag(_)),
                "{label} with {bad} returned unexpected error: {err:?}"
            );
        }
    }
}

#[test]
fn path_ex_wire_enforces_dash_stop_and_enum_caps() {
    let make_path = |dash_len: usize, stop_len: usize, c: u8, j: u8| {
        page_with(vec![Prim::PathEx {
            ops: vec![op::MOVE, 0.0, 0.0],
            fill: 0,
            stroke: 0,
            width: 1.0,
            even_odd: false,
            dash: vec![1.0; dash_len],
            dash_offset: 0.0,
            cap: c,
            join: j,
            miter_limit: 4.0,
            gradient: if stop_len == 0 {
                None
            } else {
                Some(Gradient {
                    kind: GradientKind::Radial,
                    coords: [0.0, 0.0, 0.0, 0.0, 0.0, 10.0],
                    stops: (0..stop_len)
                        .map(|i| GradientStop {
                            offset: f32::from(u8::try_from(i).unwrap_or(0))
                                / f32::from(u8::try_from(stop_len.max(1)).unwrap_or(1)),
                            color: 0xFF00_0000,
                        })
                        .collect(),
                })
            },
        }])
    };

    assert!(
        roundtrip(&make_path(MAX_DASH_LEN, MAX_GRADIENT_STOPS, cap::SQUARE, join::BEVEL)).is_ok()
    );
    assert!(matches!(
        roundtrip(&make_path(MAX_DASH_LEN + 1, 0, cap::BUTT, join::MITER)),
        Err(WireError::LengthLimit)
    ));
    assert!(matches!(
        roundtrip(&make_path(0, MAX_GRADIENT_STOPS + 1, cap::BUTT, join::MITER)),
        Err(WireError::LengthLimit)
    ));
    assert!(matches!(
        roundtrip(&make_path(0, 0, cap::SQUARE + 1, join::MITER)),
        Err(WireError::InvalidTag(_))
    ));
    assert!(matches!(
        roundtrip(&make_path(0, 0, cap::BUTT, join::BEVEL + 1)),
        Err(WireError::InvalidTag(_))
    ));
}

#[test]
fn page_json_emits_option_a_arrays_and_keeps_path_unchanged() {
    let red = 0xFFFF_0000u32;
    let blue = 0xFF00_00FFu32;
    let green = 0xFF00_FF00u32;
    let white = 0xFFFF_FFFFu32;
    let black = 0xFF00_0000u32;
    let slate = 0xFF11_2233u32;

    let path_only = page_with(vec![Prim::Path {
        ops: vec![op::MOVE, 1.0, 2.0, op::LINE, 3.0, 4.0, op::CLOSE],
        fill: red,
        stroke: 0,
        width: 1.5,
        even_odd: true,
    }]);
    let expected_path = format!(
        r#"{{"w":612,"h":792,"index":0,"pages":1,"truncated":false,"approx":false,"p":[["P",{red},0,1.5,1,[0,1,2,1,3,4,3]]]}}"#
    );
    let path_json = String::from_utf8(page_json(&path_only)).expect("valid utf8");
    assert_eq!(path_json, expected_path);
    assert!(!path_json.contains(r#""t":"#));
    assert!(!path_json.contains(r#"["X""#));

    let wave7 = page_with(vec![
        Prim::ClipPath {
            ops: vec![op::MOVE, 0.0, 0.0, op::LINE, 10.0, 0.0, op::LINE, 10.0, 20.0, op::CLOSE],
            even_odd: true,
        },
        Prim::PathEx {
            ops: vec![op::MOVE, 1.0, 2.0, op::LINE, 5.0, 6.0],
            fill: 0,
            stroke: slate,
            width: 2.0,
            even_odd: false,
            dash: vec![4.0, 2.0],
            dash_offset: 1.0,
            cap: cap::ROUND,
            join: join::BEVEL,
            miter_limit: 6.0,
            gradient: None,
        },
        Prim::PathEx {
            ops: vec![op::MOVE, 0.0, 0.0, op::LINE, 100.0, 100.0],
            fill: 0,
            stroke: 0,
            width: 0.0,
            even_odd: false,
            dash: Vec::new(),
            dash_offset: 0.0,
            cap: cap::BUTT,
            join: join::MITER,
            miter_limit: 10.0,
            gradient: Some(Gradient {
                kind: GradientKind::Linear,
                coords: [0.0, 0.0, 100.0, 100.0, 0.0, 0.0],
                stops: vec![
                    GradientStop { offset: 0.0, color: red },
                    GradientStop { offset: 1.0, color: blue },
                ],
            }),
        },
        Prim::PathEx {
            ops: vec![op::MOVE, 50.0, 50.0, op::LINE, 60.0, 60.0],
            fill: 0,
            stroke: 0,
            width: 1.0,
            even_odd: true,
            dash: vec![3.0, 1.5],
            dash_offset: 0.5,
            cap: cap::SQUARE,
            join: join::ROUND,
            miter_limit: 4.0,
            gradient: Some(Gradient {
                kind: GradientKind::Radial,
                coords: [50.0, 50.0, 50.0, 50.0, 0.0, 40.0],
                stops: vec![
                    GradientStop { offset: 0.0, color: white },
                    GradientStop { offset: 0.5, color: green },
                    GradientStop { offset: 1.0, color: black },
                ],
            }),
        },
    ]);
    let expected_wave7 = format!(
        r#"{{"w":612,"h":792,"index":0,"pages":1,"truncated":false,"approx":false,"p":[["K",1,[0,0,0,1,10,0,1,10,20,3]],["X",0,{slate},2,0,[0,1,2,1,5,6],[4,2],1,1,2,6],["X",0,0,0,0,[0,0,0,1,100,100],[],0,0,0,10,{{"t":"l","c":[0,0,100,100,0,0],"s":[[0,{red}],[1,{blue}]]}}],["X",0,0,1,1,[0,50,50,1,60,60],[3,1.5],0.5,2,1,4,{{"t":"r","c":[50,50,50,50,0,40],"s":[[0,{white}],[0.5,{green}],[1,{black}]]}}]]}}"#
    );
    let wave7_json = String::from_utf8(page_json(&wave7)).expect("valid utf8");
    assert_eq!(wave7_json, expected_wave7);
}

#[test]
fn page_json_sanitizes_non_finite_wave7_prims() {
    let page = page_with(vec![
        Prim::ClipPath { ops: vec![op::MOVE, f32::NAN, f32::INFINITY], even_odd: false },
        Prim::PathEx {
            ops: vec![op::MOVE, f32::NEG_INFINITY, f32::NAN],
            fill: 0,
            stroke: 0,
            width: f32::INFINITY,
            even_odd: false,
            dash: vec![f32::NAN, f32::NEG_INFINITY],
            dash_offset: f32::INFINITY,
            cap: cap::ROUND,
            join: join::ROUND,
            miter_limit: f32::NAN,
            gradient: Some(Gradient {
                kind: GradientKind::Radial,
                coords: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, 0.0, f32::NAN],
                stops: vec![GradientStop { offset: f32::INFINITY, color: 0xFF00_0000 }],
            }),
        },
    ]);
    let json = String::from_utf8(page_json(&page)).expect("valid utf8");
    assert!(!json.contains("NaN"), "NaN leaked: {json}");
    assert!(!json.contains("Infinity"), "Infinity leaked: {json}");
    assert!(!json.contains("inf"), "inf leaked: {json}");
}

#[test]
fn page_json_respects_byte_budget_for_path_ex() {
    let over_capped = page_with(vec![Prim::PathEx {
        ops: vec![op::MOVE, 0.0, 0.0],
        fill: 0,
        stroke: 0xFF00_0000,
        width: 1.0,
        even_odd: false,
        dash: vec![2.0; MAX_DASH_LEN + 20],
        dash_offset: 0.0,
        cap: cap::BUTT,
        join: join::MITER,
        miter_limit: 4.0,
        gradient: Some(Gradient {
            kind: GradientKind::Linear,
            coords: [0.0, 0.0, 10.0, 10.0, 0.0, 0.0],
            stops: vec![GradientStop { offset: 0.5, color: 0xFF11_2233 }; MAX_GRADIENT_STOPS + 10],
        }),
    }]);
    let json = String::from_utf8(page_json(&over_capped)).expect("valid utf8");
    assert_eq!(json.matches("[0.5,").count(), MAX_GRADIENT_STOPS);
    let dash_marker = "[0,0,0],[";
    let dash_start = json.find(dash_marker).expect("dash array start") + dash_marker.len();
    let tail = json.get(dash_start..).expect("dash tail");
    let dash_end = tail.find(']').expect("dash array end");
    let dash_count =
        tail.get(..dash_end).expect("dash slice").split(',').filter(|s| *s == "2").count();
    assert_eq!(dash_count, MAX_DASH_LEN);
    assert!(page_json_within(&over_capped, 64).is_none());

    let huge_ops = vec![1.25f32; 2_000];
    let prims = (0..1_200)
        .map(|_| Prim::PathEx {
            ops: huge_ops.clone(),
            fill: 0,
            stroke: 0xFF00_0000,
            width: 1.0,
            even_odd: false,
            dash: vec![4.0, 2.0],
            dash_offset: 0.0,
            cap: cap::ROUND,
            join: join::BEVEL,
            miter_limit: 4.0,
            gradient: None,
        })
        .collect();
    let out = page_json(&page_with(prims));
    assert!(
        out.len() <= MAX_PAGE_JSON_BYTES,
        "page_json emitted {} bytes, exceeding cap {MAX_PAGE_JSON_BYTES}",
        out.len()
    );
    let text = String::from_utf8(out).expect("valid utf8");
    assert!(text.contains(r#""truncated":true"#), "expected truncated envelope: {text}");
    assert!(text.contains(r#""p":[]"#), "expected empty prims in truncated envelope: {text}");
}
