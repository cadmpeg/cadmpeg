// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for [`VdaCodec`].

use std::io::Cursor;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;

use crate::loss::VdaLossCode;
use crate::VdaCodec;

fn decode_default(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    VdaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds")
}

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    VdaCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = VdaCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn assert_cadir_valid(ir: &cadmpeg_ir::CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(report.is_ok(), "CADIR validation failed: {report:#?}");
}

const VDA_V1_SAMPLE: &[u8] = concat!(
    "H1      = HEADER / 5                                                    00000010\n",
    "VDA-FS 1.0 SAMPLE FILE                                                  00000020\n",
    "AUTHOR = ADA LOVELACE                                                   00000030\n",
    "SYSTEM = CADMPEG SYNTHETIC                                              00000040\n",
    "DATE = 2026-01-15                                                       00000050\n",
    "TOLERANCE = 0.005                                                       00000060\n",
    "$$ Comment line in VDA-FS 1.0                                           00000070\n",
    "P1      = POINT / 1.0, 2.0, 3.0                                         00000080\n",
    "PS1     = PSET / 2, 0.0, 0.0, 0.0, 10.0, 20.0, 30.0                     00000090\n",
    "M1      = MDI / 2, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,                        00000100\n",
    "          5.0, 5.0, 0.0, 0.0, 0.0, 1.0                                  00000110\n",
    "C1      = CURVE / 1, 0.0, 1.0, 4,                                       00000120\n",
    "          0.0, 10.0, 0.0, 0.0,                                          00000130\n",
    "          0.0, 0.0, 5.0, 0.0,                                           00000140\n",
    "          0.0, 0.0, 0.0, 2.0                                            00000150\n",
    "S1      = SURF / 1, 1, 0.0, 1.0, 0.0, 1.0, 2, 2,                        00000160\n",
    "          0.0, 10.0, 0.0, 0.0,                                          00000170\n",
    "          0.0, 0.0, 20.0, 0.0,                                          00000180\n",
    "          1.0, 0.0, 0.0, 2.0                                            00000190\n",
    "GRP1    = GROUP / P1, PS1, C1, S1                                       00000200\n",
    "END                                                                     00000210\n",
)
.as_bytes();

const VDA_V2_SAMPLE: &[u8] = concat!(
    "HDR2    = HEADER / 5                                                    00000010\n",
    "FORMAT = VDA-FS 2.0                                                     00000020\n",
    "AUTHOR = GRACE HOPPER                                                   00000030\n",
    "UNIT = MM                                                               00000040\n",
    "DATE = 2026-02-20                                                       00000050\n",
    "PROJECT = BODY_PANEL                                                    00000060\n",
    "SET1    = BEGINSET                                                      00000070\n",
    "CIR1    = CIRCLE / 5.0, 6.0, 0.0, 10.0,                                 00000080\n",
    "          1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 180.0                      00000090\n",
    "CIR2    = CIRCLE / 0.0, 0.0, 0.0, 4.0,                                  00000100\n",
    "          1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 360.0                      00000110\n",
    "S1      = SURF / 1, 1, 0.0, 1.0, 0.0, 1.0, 2, 2,                        00000120\n",
    "          0.0, 20.0, 0.0, 0.0,                                          00000130\n",
    "          0.0, 0.0, 20.0, 0.0,                                          00000140\n",
    "          0.0, 0.0, 0.0, 0.0                                            00000150\n",
    "CONS1   = CONS / S1, 1, 0.0, 1.0, 2, 0.1, 0.8, 0.1, 0.0                 00000160\n",
    "CONS2   = CONS / S1, 1, 0.0, 1.0, 2, 0.9, 0.0, 0.1, 0.8                 00000170\n",
    "CONS3   = CONS / S1, 1, 0.0, 1.0, 2, 0.9, -0.8, 0.9, 0.0                00000180\n",
    "CONS4   = CONS / S1, 1, 0.0, 1.0, 2, 0.1, 0.0, 0.9, -0.8                00000190\n",
    "FACE1   = FACE / S1, 1, 4,                                              00000200\n",
    "          CONS1, 0.0, 1.0, CONS2, 0.0, 1.0,                             00000210\n",
    "          CONS3, 0.0, 1.0, CONS4, 0.0, 1.0                              00000220\n",
    "CONSX   = CONS / S1, 1, 0.0, 1.0, 2, 0.2, 0.5, 0.2, 0.5                 00000230\n",
    "TOP1    = TOP / FACE1, CONS1, 0.0, 1.0, FACE1, CONS3, 0.0, 1.0          00000240\n",
    "TM1     = TMAT / 1.0, 0.0, 0.0, 100.0,                                  00000250\n",
    "          0.0, 1.0, 0.0, 200.0,                                         00000260\n",
    "          0.0, 0.0, 1.0, 300.0                                          00000270\n",
    "TM2     = TMAT / 1.0, 0.0, 0.0, 5.0,                                    00000280\n",
    "          0.0, 1.0, 0.0, 0.0,                                           00000290\n",
    "          0.0, 0.0, 1.0, 0.0                                            00000300\n",
    "TR1     = TRANS / CIR1, TM1                                             00000310\n",
    "ENDSET                                                                  00000320\n",
    "SET2    = SET / FACE1, CIR2                                             00000330\n",
    "END                                                                     00000340\n",
)
.as_bytes();

#[test]
fn detects_vda_and_rejects_foreign_ascii_formats() {
    assert_eq!(confidence(&VdaCodec, VDA_V1_SAMPLE), Confidence::High);
    assert_eq!(detect_whole(VDA_V1_SAMPLE), Confidence::High);
    assert_eq!(confidence(&VdaCodec, VDA_V2_SAMPLE), Confidence::High);
    assert_eq!(detect_whole(VDA_V2_SAMPLE), Confidence::High);

    let foreign: &[(&str, &[u8])] = &[
        (
            "iges",
            concat!(
                "                                                                        S      1\n",
                "1H,,1H;,4Htest,8Htest.igs,4Hnone,4Hnone,32,38,6,308,15,,1.0,2,2HMM,1,   G      1\n",
            )
            .as_bytes(),
        ),
        (
            "step",
            b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP214'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
        ),
        (
            "dxf",
            b"  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1027\n  0\nENDSEC\n  0\nEOF\n",
        ),
        (
            "idf",
            b".HEADER\nBOARD_FILE 3.0 \"CAD\" 2026/01/01.00:00:00 1\n.END_HEADER\n",
        ),
        (
            "openscad",
            b"module part() {\n  cube([10, 20, 30]);\n}\npart();\n",
        ),
        ("brep", b"DBRep_DrawableShape\n\nCASCADE Topology V1\n"),
        ("empty", b""),
        ("binary", b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"),
    ];

    for (label, bytes) in foreign {
        assert_eq!(
            confidence(&VdaCodec, bytes),
            Confidence::No,
            "prefix detection must reject {label}"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "whole detection must reject {label}"
        );
        let err = VdaCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect_err("foreign decode must fail");
        assert!(
            matches!(err, DecodeFailure::Codec(CodecError::WrongFormat(_))),
            "expected WrongFormat for {label}, got {err:?}"
        );
    }
}

#[test]
fn decodes_vda_v1_header_points_clouds_curves_surfaces_and_groups_cleanly() {
    let summary = VdaCodec
        .inspect(&mut Cursor::new(VDA_V1_SAMPLE), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::FixedAscii);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "vda:v1"
    );

    let decoded = decode_default(VDA_V1_SAMPLE);
    assert_cadir_valid(decoded.ir());
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "vda:v1"
    );
    assert_eq!(
        source.attributes.get("vda.author").map(String::as_str),
        Some("ADA LOVELACE")
    );
    assert_eq!(
        source.attributes.get("vda.system").map(String::as_str),
        Some("CADMPEG SYNTHETIC")
    );
    assert_eq!(
        source.attributes.get("vda.date").map(String::as_str),
        Some("2026-01-15")
    );
    assert!((decoded.ir().tolerances.linear.get() - 0.005).abs() < 1.0e-12);

    // Bodies: P1 (Wire), C1 (Wire), S1 (Sheet)
    assert_eq!(decoded.ir().geometry.bodies.len(), 3);
    assert_eq!(
        decoded
            .ir()
            .geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Wire)
            .count(),
        2
    );
    assert_eq!(
        decoded
            .ir()
            .geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Sheet)
            .count(),
        1
    );

    // Point clouds: PS1 (2 points, 0 normals) and M1 (2 points, 2 normals)
    assert_eq!(decoded.ir().model.point_clouds.len(), 2);
    let ps1 = decoded
        .ir()
        .model
        .point_clouds
        .iter()
        .find(|pc| {
            pc.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("PS1")
        })
        .expect("PS1 point cloud");
    assert_eq!(ps1.positions.len(), 2);
    assert!(ps1.normals.is_empty());

    let m1 = decoded
        .ir()
        .model
        .point_clouds
        .iter()
        .find(|pc| {
            pc.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("M1")
        })
        .expect("M1 point cloud");
    assert_eq!(m1.positions.len(), 2);
    assert_eq!(m1.normals.len(), 2);

    // Curve C1 lowered to exact degree-3 NURBS curve
    assert_eq!(decoded.ir().geometry.curves.len(), 1);
    match &decoded.ir().geometry.curves[0].geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            assert_eq!(nurbs.degree(), 3);
            assert_eq!(nurbs.pole_count(), 4);
        }
        other => panic!("expected NURBS curve, got {other:?}"),
    }

    let source = decoded.ir().geometry.curves[0].source_object.as_ref();
    assert_eq!(
        source.and_then(|source| source.geometry_role),
        Some(cadmpeg_ir::SourceGeometryRole::Independent)
    );

    // Surface S1 lowered to exact NURBS surface
    assert_eq!(decoded.ir().geometry.surfaces.len(), 1);
    match &decoded.ir().geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            assert_eq!(nurbs.u_degree(), 1);
            assert_eq!(nurbs.v_degree(), 1);
            assert_eq!(nurbs.u_count(), 2);
            assert_eq!(nurbs.v_count(), 2);
        }
        other => panic!("expected NURBS surface, got {other:?}"),
    }

    // Group GRP1 lowered to PresentationLayer containing P1, PS1, C1, S1
    assert_eq!(decoded.ir().model.presentation_layers.len(), 1);
    let grp = &decoded.ir().model.presentation_layers[0];
    assert_eq!(grp.name, "GRP1");
    assert_eq!(grp.items.len(), 4);
}

#[test]
fn decodes_vda_v2_circles_faces_sets_transforms_and_explicit_losses() {
    let decoded = decode_default(VDA_V2_SAMPLE);
    assert_cadir_valid(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "vda:v2"
    );
    assert_eq!(
        source.attributes.get("vda.author").map(String::as_str),
        Some("GRACE HOPPER")
    );
    assert_eq!(
        source.attributes.get("vda.project").map(String::as_str),
        Some("BODY_PANEL")
    );

    // CIR1 (arc), CIR2 (full circle), FACE1 (trimmed sheet body from S1 with 4 NURBS edge curves)
    assert_eq!(decoded.ir().geometry.bodies.len(), 3);
    assert_eq!(decoded.ir().geometry.curves.len(), 6);
    assert_eq!(
        decoded
            .ir()
            .geometry
            .curves
            .iter()
            .filter(|c| matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
            ))
            .count(),
        2
    );
    assert_eq!(
        decoded
            .ir()
            .geometry
            .curves
            .iter()
            .filter(|c| matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            ))
            .count(),
        4
    );

    // TR1 applied TM1 translation (100, 200, 300) onto CIR1
    let cir1_body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|b| b.name.as_deref() == Some("CIR1"))
        .expect("CIR1 body");
    let tf = cir1_body.transform.expect("CIR1 transform applied");
    let rows = tf.rows();
    assert!((rows[0][3] - 100.0).abs() < 1.0e-12);
    assert!((rows[1][3] - 200.0).abs() < 1.0e-12);
    assert!((rows[2][3] - 300.0).abs() < 1.0e-12);

    // Layers: SET1 (BEGINSET) and SET2 (SET)
    assert_eq!(decoded.ir().model.presentation_layers.len(), 2);
    assert!(decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "SET1" && !l.items.is_empty()));
    assert!(decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "SET2" && l.items.len() == 2));

    // Explicit typed losses for standalone CONS, out-of-tolerance TOP adjacency, and unused TM2.
    // FACE1 now reconstructs cleanly as a trimmed face with no trimming loss.
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::FaceTrimmingNotTransferred.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::ConsNotTransferred.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::TopAdjacencyNotTransferred.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::StandaloneTransformNotTransferred.matches(n)));
}

#[test]
fn container_only_depth_skips_geometry_lowering_and_preserves_metadata() {
    let decoded = decode_with_depth(VDA_V2_SAMPLE, DecodeDepth::Container);
    assert_cadir_valid(decoded.ir());
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().model.point_clouds.is_empty());
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "vda:v2"
    );
}

#[test]
fn handles_fortran_d_exponents_unit_scaling_and_malformed_entities_gracefully() {
    let sample = b"\
H1 = HEADER / 2\n\
UNIT = INCH\n\
AUTHOR = UNIT TEST\n\
P1 = POINT / 1.0D+00, 2.0D+00, 0.0\n\
BADPT = POINT / 1.0, NAN_VAL, 3.0\n\
BADCIR = CIRCLE / 0, 0, 0, -5.0, 1, 0, 0, 0, 1, 0, 0, 90\n\
CURDISC = CURVE / 2, 0.0, 1.0, 2.0, 2, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2, 5.0, 1.0, 0.0, 0.0, 0.0, 0.0\n\
UNK1 = MYCUSTOM / 1, 2, 3\n\
END\n";

    let decoded = decode_default(sample);
    assert_cadir_valid(decoded.ir());

    // P1 scaled from 1 inch -> 25.4 mm, 2 inch -> 50.8 mm
    let p1 = decoded
        .ir()
        .geometry
        .points
        .first()
        .expect("P1 point")
        .position()
        .get();
    assert!((p1.x - 25.4).abs() < 1.0e-9);
    assert!((p1.y - 50.8).abs() < 1.0e-9);

    // Discontinuous curve split into 2 edges with explicit CurveDiscontinuous loss
    assert_eq!(decoded.ir().geometry.curves.len(), 2);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::CurveDiscontinuous.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::EntityInvalid.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::UnsupportedEntity.matches(n)));
}

#[test]
fn damaged_header_huge_counts_and_truncations_survive_without_panic() {
    use cadmpeg_core::decode::LimitScope;

    // Damaged header declaring huge line count still emits geometry or HeaderUnreadable loss.
    let huge_hdr = b"\
H1 = HEADER / 999999999\n\
VDA-FS 2.0\n\
P1 = POINT / 1.0, 2.0, 3.0\n\
END\n";
    let decoded_hdr = decode_default(huge_hdr);
    assert_cadir_valid(decoded_hdr.ir());
    assert!(decoded_hdr
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::HeaderUnreadable.matches(n)));

    // Bogus huge counts in PSET, CURVE, SURF, and FACE are rejected per entity while P1 survives.
    let bogus = b"\
H1 = HEADER / 1\n\
VDA-FS 2.0\n\
PS1 = PSET / 500000, 0.0, 0.0, 0.0\n\
C1 = CURVE / 100000, 0.0, 1.0\n\
S1 = SURF / 500, 500, 0.0, 1.0, 0.0, 1.0\n\
F1 = FACE / S1, 4096, 1000, CONS1, 0.0, 1.0\n\
P1 = POINT / 3.0, 4.0, 5.0\n\
END\n";
    let decoded = decode_default(bogus);
    assert_cadir_valid(decoded.ir());
    assert_eq!(decoded.ir().geometry.points.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| VdaLossCode::EntityInvalid.matches(n)));

    // Truncated prefixes never panic.
    let full = VDA_V2_SAMPLE;
    for cut in [
        0_usize,
        1,
        8,
        32,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(full);
        drop(VdaCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default()));
        drop(VdaCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default()));
    }

    // Session-scoped max_input_bytes = 0 escapes ctx.run_part instead of being swallowed.
    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = VdaCodec
        .decode(
            &mut Cursor::new(b"H1 = HEADER / 1\nVDA-FS 2.0\nP1 = POINT / 1.0, 2.0, 3.0\nEND\n"),
            &strict,
        )
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
