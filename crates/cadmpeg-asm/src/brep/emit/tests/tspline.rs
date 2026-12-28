// SPDX-License-Identifier: Apache-2.0

use crate::brep::AsmBrep;
use crate::sab::Record;
use crate::sab::Token;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;

fn record(revision: bool, ranges: [f64; 4], subtransform: Vec<Token>, knot: f64) -> Record {
    let mut tokens = vec![Token::SubtypeOpen, Token::Ident("t_spl_sur".into())];
    if revision {
        tokens.extend([Token::Long(23_100), Token::Enum(2)]);
        tokens.extend([Token::False, Token::False, Token::False, Token::False]);
        tokens.extend([
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
        ]);
    } else {
        tokens.extend([Token::Ident("nubs".into()), Token::Long(1), Token::Long(1)]);
        tokens.extend([
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
        ]);
        tokens.extend([Token::Long(2), Token::Long(2)]);
        for _ in 0..2 {
            for value in [0.0, 1.0] {
                tokens.extend([Token::Double(value), Token::Long(1)]);
            }
        }
        for point in [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.push(Token::Double(0.125));
    }
    tokens.extend([Token::Long(1), Token::Double(knot)]);
    for _ in 0..5 {
        tokens.push(Token::Long(0));
    }
    tokens.push(Token::False);
    tokens.extend(ranges.map(Token::Double));
    tokens.push(if revision {
        Token::Enum(7)
    } else {
        Token::Long(7)
    });
    tokens.push(Token::SubtypeOpen);
    tokens.extend(subtransform);
    tokens.extend([Token::SubtypeClose, Token::Long(9), Token::SubtypeClose]);
    Record {
        index: 0,
        name: "spline".into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

fn inline(program: &str) -> Vec<Token> {
    vec![
        Token::Ident("t_spl_subtrans_object".into()),
        Token::Str(program.into()),
        Token::False,
        Token::Str("100verts 1 2\n".into()),
    ]
}

const NATIVE: &[u8] = b"native";

fn decode_face_on(mut spline: Record) -> AsmBrep {
    spline.index = 1;
    spline.len = NATIVE.len();
    let face = Record {
        index: 0,
        name: "face".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Ref(-1),
            Token::Ref(1),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let container = |index, name: &str, refs: &[i64]| Record {
        index,
        name: name.into(),
        tokens: refs
            .iter()
            .copied()
            .map(Token::Ref)
            .collect::<Vec<_>>()
            .into(),
        offset: 0,
        len: 0,
    };
    let records = [
        face,
        spline,
        container(2, "shell", &[-1, -1, -1, -1, -1, 0, -1, 3]),
        container(3, "region", &[-1, -1, -1, -1, 2, 4]),
        container(4, "body", &[-1, -1, -1, 3]),
    ];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        NATIVE,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    crate::brep::decode_with_header(
        &ctx,
        &records,
        NATIVE,
        None,
        "synthetic",
        crate::asm_format!("f3d"),
        crate::brep::DecodePurpose::Model,
    )
    .expect("an unreadable construction omits only itself")
}

fn assert_untyped(out: &AsmBrep, form_has_no_cache: bool) {
    assert_eq!(out.bodies.len(), 1);
    assert_eq!(out.regions.len(), 1);
    assert_eq!(out.shells.len(), 1);
    assert_eq!(out.faces.len(), 1);
    assert_eq!(out.surfaces.len(), 1);
    assert_eq!(out.unknowns.len(), 1);
    assert_eq!(out.unknowns[0].data().unwrap(), NATIVE);
    if form_has_no_cache {
        assert!(matches!(
            out.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ));
        assert_eq!(out.stats.unknown_surface_faces(), 1);
    } else {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(cache)) =
            &out.surfaces[0].geometry
        else {
            panic!("an untyped spline keeps its NURBS cache");
        };
        assert_eq!(
            cache
                .cache_fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            Some(0.125 * crate::units::LEN_TO_MM)
        );
        assert_eq!(out.procedural_surfaces.len(), 1);
        assert_eq!(
            out.stats
                .other_record_kinds
                .get("cached-procedural-surface-untyped:t_spl_sur"),
            Some(&1)
        );
        assert!(matches!(
            out.procedural_surfaces[0].1.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Unknown { .. }
        ));
    }
}

#[test]
fn a_construction_the_neutral_type_refuses_leaves_the_face_and_its_record() {
    let ranges = [0.0, 1.0, 0.0, 1.0];
    let reference = |index| vec![Token::Ident("ref".into()), Token::Long(index)];
    for revision in [false, true] {
        for (subtransform, knot) in [
            (reference(1), 0.25),
            (reference(999), 0.25),
            (inline(""), 0.25),
            (inline("program"), f64::INFINITY),
        ] {
            let spline = record(revision, ranges, subtransform, knot);
            assert_untyped(&decode_face_on(spline), revision);
        }
        let typed = decode_face_on(record(revision, ranges, inline("v 1 0 0 0\n"), 0.25));
        assert!(matches!(
            typed.procedural_surfaces[0].1.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::TSpline { .. }
        ));
    }
}

fn tspline(out: &AsmBrep) -> &cadmpeg_ir::geometry::tsplines::TSplineSurfaceConstruction {
    match out.procedural_surfaces[0].1.definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::TSpline {
            construction,
        } => construction,
        other => panic!("not a T-spline: {other:?}"),
    }
}

#[test]
fn decreasing_tspline_ranges_keep_face_and_native_construction() {
    for ranges in [[2.0, 0.5, 0.0, 1.0], [0.0, 1.0, 2.0, 0.5]] {
        let spline = record(false, ranges, inline("program"), 0.25);
        assert_untyped(&decode_face_on(spline), false);
    }
}

/// The pair `(1.0, 0.0)` states that a direction records no range
/// (`asm.md` §6.2, `t_spl_sur`).
#[test]
fn a_tspline_direction_without_a_recorded_range_has_no_interval() {
    for revision in [false, true] {
        for (ranges, recorded) in [
            ([1.0, 0.0, 0.0, 1.0], [false, true]),
            ([0.0, 1.0, 1.0, 0.0], [true, false]),
        ] {
            let typed = decode_face_on(record(revision, ranges, inline("program"), 0.25));
            let stored = tspline(&typed).parameter_ranges();
            assert_eq!(stored.map(|range| range.is_some()), recorded);
        }
    }
}
