// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`IdfCodec`].

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::ContainerKind;

use crate::loss::IdfLossCode;
use crate::test_support::{
    build_idf2_board_thou, build_idf2_library_tnm, build_idf3_board_mm, build_idf3_library,
    build_idf4_board,
};
use crate::IdfCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = IdfCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

fn find_sketch_by_feature_name<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::ops::sketch::Sketch {
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing feature {name}"));
    ir.design
        .sketches
        .iter()
        .find(|s| s.owner == feature.id)
        .unwrap_or_else(|| panic!("missing sketch for feature {name}"))
}

fn assert_valid_ir(ir: &cadmpeg_ir::CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "CADIR validation produced errors: {errors:#?}"
    );
}

#[test]
fn detects_idf_board_panel_and_library_and_rejects_unrelated_formats() {
    assert_eq!(detect_bytes(&build_idf3_board_mm()), Confidence::High);
    assert_eq!(detect_bytes(&build_idf2_board_thou()), Confidence::High);
    assert_eq!(detect_bytes(&build_idf3_library()), Confidence::High);
    assert_eq!(detect_bytes(&build_idf2_library_tnm()), Confidence::High);
    assert_eq!(detect_bytes(&build_idf4_board()), Confidence::High);

    let with_bom = [b"\xEF\xBB\xBF".as_slice(), build_idf3_library().as_slice()].concat();
    assert_eq!(detect_bytes(&with_bom), Confidence::High);

    let panel = b".HEADER\nPANEL_FILE 3.0 \"ECAD\" 2026/01/01.00:00:00 1\nP1 MM\n.END_HEADER\n";
    assert_eq!(detect_bytes(panel), Confidence::High);

    // Reject unrelated text and binary inputs.
    assert_eq!(detect_bytes(b""), Confidence::No);
    assert_eq!(
        detect_bytes(b"ISO-10303-21;\nHEADER;\nENDSEC;\n"),
        Confidence::No
    );
    assert_eq!(
        detect_bytes(b"0\nSECTION\n2\nHEADER\n0\nENDSEC\n0\nEOF\n"),
        Confidence::No
    );
    assert_eq!(
        detect_bytes(b"{\"header\": \"BOARD_FILE\"}"),
        Confidence::No
    );
    assert_eq!(detect_bytes(b".HEADER\nNOT_A_BOARD 3.0\n"), Confidence::No);
    assert_eq!(
        detect_bytes(b".HEADER\nBOARD_FILE notaversion\n"),
        Confidence::No
    );
    assert_eq!(
        detect_bytes(b".HEADER\nBOARD_FILE 3.0\0binary"),
        Confidence::No
    );
}

#[test]
fn decodes_idf3_board_with_cutouts_arcs_keepouts_holes_and_placements() {
    let data = build_idf3_board_mm();
    let summary = IdfCodec
        .inspect(&mut Cursor::new(&data), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "idf:board-3.0"
    );
    assert_eq!(summary.entries.len(), 12);

    let decoded = IdfCodec
        .decode(
            &mut Cursor::new(&data),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_ir(ir);

    let source = ir.source.as_ref().unwrap();
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "idf:board-3.0"
    );
    let attr = |k: &str| source.attributes.get(k).map(String::as_str);
    assert_eq!(attr("idf.file_type"), Some("BOARD_FILE"));
    assert_eq!(attr("idf.version"), Some("3.0"));
    assert_eq!(attr("idf.source_system"), Some("Synthetic ECAD 1.0"));
    assert_eq!(attr("idf.board_name"), Some("MAIN_CTRL_PCB"));
    assert_eq!(attr("idf.units"), Some("MM"));
    assert_eq!(attr("idf.drilled_hole_count"), Some("4"));
    assert_eq!(attr("idf.placement_count"), Some("4"));
    assert_eq!(attr("idf.note_count"), Some("1"));

    // Board outline sketch has 3 loops: outer (5 segments: 4 lines + 1 arc),
    // rectangular cutout (4 lines), circular cutout (1 circle).
    let board_sketch = find_sketch_by_feature_name(ir, "BOARD_OUTLINE");
    assert_eq!(board_sketch.loops.len(), 3);
    let board_entities: Vec<_> = ir
        .design
        .sketch_entities
        .iter()
        .filter(|e| e.sketch == board_sketch.id)
        .collect();
    assert_eq!(board_entities.len(), 10);
    assert!(board_entities
        .iter()
        .any(|e| matches!(e.definition.solved_curve(), Some(PlanarCurve::Arc { .. }))));
    assert!(board_entities.iter().any(|e| matches!(
        e.definition.solved_curve(),
        Some(PlanarCurve::Circle { .. })
    )));

    // Drilled holes sketch has 4 circles.
    let holes_sketch = find_sketch_by_feature_name(ir, "DRILLED_HOLES");
    assert_eq!(holes_sketch.loops.len(), 4);

    // 1 root assembly + 3 distinct external component prototypes (QFP64, R0603, CONN_4P).
    assert_eq!(ir.model.product_definitions.len(), 4);
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(root.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root.occurrences.len(), 4);
    assert_eq!(ir.model.occurrences.len(), 4);

    // U1 is TOP at (50, 30, 1.6 + 0.2 = 1.8) rotated 90 deg and grounded (MCAD).
    let u1 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("U1"))
        .unwrap();
    let u1_origin = u1
        .transform
        .unwrap()
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .unwrap()
        .get();
    assert!((u1_origin.x - 50.0).abs() < 1e-9);
    assert!((u1_origin.y - 30.0).abs() < 1e-9);
    assert!((u1_origin.z - 1.8).abs() < 1e-9);
    assert_eq!(
        ir.design.scopes[0]
            .occurrences
            .get(&u1.id)
            .and_then(|d| d.grounded),
        Some(true)
    );

    // R2 is BOTTOM at (15, 40, -0.1).
    let r2 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("R2"))
        .unwrap();
    let r2_origin = r2
        .transform
        .unwrap()
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .unwrap()
        .get();
    assert!((r2_origin.z + 0.1).abs() < 1e-9);

    // J1 is UNPLACED -> suppressed = Some(true).
    let j1 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("J1"))
        .unwrap();
    assert_eq!(j1.suppressed, Some(true));

    // Board and .OTHER_OUTLINE synthesize exact B-rep solids with 0 extrusion-pending losses.
    assert_eq!(ir.geometry.bodies.len(), 2);
    // Explicit losses for ECAD constraints, holes metadata, external library, notes.
    let losses = &decoded.report().losses;
    assert!(!losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::EcadConstraintsUnmodeled.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::HolesMetadataUnmodeled.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::ExternalLibraryUnresolved.matches(l)));
    assert!(losses.iter().any(|l| IdfLossCode::NotesPending.matches(l)));
}

#[test]
fn decodes_idf2_board_in_thou_units_with_exact_mm_scaling() {
    let data = build_idf2_board_thou();
    let decoded = IdfCodec
        .decode(
            &mut Cursor::new(&data),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_ir(ir);

    let source = ir.source.as_ref().unwrap();
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "idf:board-2.0"
    );
    assert_eq!(
        source.attributes.get("idf.units").map(String::as_str),
        Some("THOU")
    );

    // 1000 THOU = 25.4 mm, 500 THOU = 12.7 mm, 62 THOU = 1.5748 mm.
    let u1 = &ir.model.occurrences[0];
    let p = u1
        .transform
        .unwrap()
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .unwrap()
        .get();
    assert!((p.x - 25.4).abs() < 1e-9);
    assert!((p.y - 12.7).abs() < 1e-9);
    assert!((p.z - 62.0 * 0.0254).abs() < 1e-9);

    // Hole diameter 100 THOU -> radius 50 THOU = 1.27 mm at (12.7, 12.7).
    let hole_sketch = find_sketch_by_feature_name(ir, "DRILLED_HOLES");
    let hole_ent = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| e.sketch == hole_sketch.id)
        .unwrap();
    match hole_ent.definition.solved_curve() {
        Some(PlanarCurve::Circle { center, radius }) => {
            assert!((center.get().u - 12.7).abs() < 1e-9);
            assert!((center.get().v - 12.7).abs() < 1e-9);
            assert!((radius.get() - 1.27).abs() < 1e-9);
        }
        other => panic!("expected Circle, got {other:?}"),
    }
}

#[test]
fn decodes_idf3_and_idf2_library_footprints_with_mm_thou_and_tnm_units() {
    let data3 = build_idf3_library();
    let decoded3 = IdfCodec
        .decode(
            &mut Cursor::new(&data3),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir3 = decoded3.ir();
    assert_valid_ir(ir3);
    assert_eq!(
        ir3.source
            .as_ref()
            .unwrap()
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "idf:library-3.0"
    );
    // Root group + 2 embedded footprints (R0603, STANDOFF_M3).
    assert_eq!(ir3.model.product_definitions.len(), 3);
    assert_eq!(ir3.design.sketches.len(), 2);
    assert_eq!(ir3.design.scopes.len(), 2);
    // Both footprints have positive height and synthesize exact B-rep solids.
    assert_eq!(ir3.geometry.bodies.len(), 2);
    assert!(!decoded3
        .report()
        .losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));
    assert!(decoded3
        .report()
        .losses
        .iter()
        .any(|l| IdfLossCode::EcadConstraintsUnmodeled.matches(l)));

    // Mechanical footprint radius 100 THOU = 2.54 mm.
    let mech_sketch = find_sketch_by_feature_name(ir3, "STANDOFF_M3");
    let mech_circle = ir3
        .design
        .sketch_entities
        .iter()
        .find(|e| e.sketch == mech_sketch.id)
        .unwrap();
    match mech_circle.definition.solved_curve() {
        Some(PlanarCurve::Circle { radius, .. }) => {
            assert!((radius.get() - 2.54).abs() < 1e-9);
        }
        other => panic!("expected Circle, got {other:?}"),
    }

    // IDF 2.0 TNM library: 50000 TNM = 0.5 mm.
    let data2 = build_idf2_library_tnm();
    let decoded2 = IdfCodec
        .decode(
            &mut Cursor::new(&data2),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir2 = decoded2.ir();
    assert_valid_ir(ir2);
    assert_eq!(
        ir2.source
            .as_ref()
            .unwrap()
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "idf:library-2.0"
    );
    assert_eq!(ir2.design.sketch_entities.len(), 4);
    match ir2.design.sketch_entities[0].definition.solved_curve() {
        Some(PlanarCurve::Line { start, end }) => {
            assert!((start.get().u + 0.5).abs() < 1e-9);
            assert!((end.get().u - 0.5).abs() < 1e-9);
        }
        other => panic!("expected Line, got {other:?}"),
    }
}

#[test]
fn decodes_idf4_and_handles_container_only_unknown_version_and_malformed_inputs() {
    let v4 = build_idf4_board();
    let decoded4 = IdfCodec
        .decode(
            &mut Cursor::new(&v4),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_valid_ir(decoded4.ir());
    assert_eq!(
        decoded4
            .ir()
            .source
            .as_ref()
            .unwrap()
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "idf:board-4.0"
    );

    // Container-only decode populates metadata without lowering design records.
    let container = IdfCodec
        .decode(
            &mut Cursor::new(&v4),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert!(container.ir().design.sketches.is_empty());
    assert!(container.ir().model.product_definitions.is_empty());

    // Unknown IDF version (5.0), open outline loop, unknown section, malformed hole, unpaired placement.
    let noncanonical = concat!(
        ".HEADER\n",
        "BOARD_FILE 5.0 \"FutureECAD\" 2030/01/01.00:00:00 1\n",
        "\"FUTURE\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "0 0.0 0.0 0.0\n",
        "0 10.0 0.0 0.0\n",
        "0 10.0 10.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
        ".DRILLED_HOLES\n",
        "-1.0 5.0 5.0 PTH BOARD\n",
        ".END_DRILLED_HOLES\n",
        ".PLACEMENT\n",
        "PKG1 PN1 U1\n",
        ".END_PLACEMENT\n",
        ".CUSTOM_VENDOR_EXT\n",
        "foo bar\n",
        ".END_CUSTOM_VENDOR_EXT\n",
    );
    let recovered = IdfCodec
        .decode(
            &mut Cursor::new(noncanonical.as_bytes()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_valid_ir(recovered.ir());
    assert_eq!(
        recovered
            .ir()
            .source
            .as_ref()
            .unwrap()
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "idf:unknown"
    );
    let losses = &recovered.report().losses;
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::HeaderUnknownVersion.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::ContainerNoncanonical.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::SectionUnknown.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IdfLossCode::ExtrusionPending.matches(l)));

    // Wrong format refused cleanly.
    let err = IdfCodec
        .decode(
            &mut Cursor::new(b"not an idf file"),
            &DecodeOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn survives_truncation_damaged_header_and_propagates_session_limit() {
    use cadmpeg_core::decode::LimitScope;

    let sample = b".HEADER\nBOARD_FILE 3.0 \"Test\" 2026/01/01 1\nBOARD\n.END_HEADER\n.BOARD_OUTLINE\n1.6\n0 0 0 0\n0 10 0 0\n0 10 10 0\n0 0 10 0\n0 0 0 0\n.END_BOARD_OUTLINE\n";
    let decoded = IdfCodec
        .decode(&mut Cursor::new(&sample[..]), &DecodeOptions::default())
        .expect("damaged header record 3 must survive");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| IdfLossCode::ContainerNoncanonical.matches(l)));

    let len = sample.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = IdfCodec.inspect(&mut Cursor::new(&sample[..cut]), &InspectOptions::default());
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = IdfCodec.decode(&mut Cursor::new(&sample[..cut]), &DecodeOptions::default());
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_entities = 0;
    let err = IdfCodec
        .decode(&mut Cursor::new(&sample[..]), &session_opts)
        .expect_err("max_entities=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
