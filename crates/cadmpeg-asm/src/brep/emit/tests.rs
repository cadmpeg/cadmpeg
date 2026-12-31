// SPDX-License-Identifier: Apache-2.0

use super::{
    clamp_to_knot_domain, emit_carrier_curve, emit_coedges, emit_edges, emit_faces, emit_vertices,
    CoedgeDecodeInputs, CurveSenseRefs,
};
use crate::brep::records::{FaceSidedness, TolerantCoedgeExtension};
use crate::brep::{AsmBrep, Carriers, Reachable};
use crate::fast_hash::FastSet;
use crate::nurbs;
use crate::nurbs::proc_curve::{
    EmbeddedSurfaceOffset, EmbeddedSurfaceOffsetLayout, ProceduralCurveConstruction,
};
use crate::sab::{Record, Token};
use cadmpeg_ir::geometry::{
    nurbs::NurbsCurve, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::topology::Sense;

fn subtype_table(records: &[Record]) -> nurbs::toks::SubtypeTable {
    nurbs::toks::SubtypeTable::from_records(records)
}

#[test]
fn face_sidedness_retains_the_decode_time_carrier_flip() {
    for (cosine, native, normalized) in [
        (1.0, Sense::Forward, Sense::Forward),
        (-1.0, Sense::Forward, Sense::Reversed),
        (1.0, Sense::Reversed, Sense::Reversed),
        (-1.0, Sense::Reversed, Sense::Forward),
    ] {
        let record = |index, name: &str, tokens: Vec<Token>| Record {
            index,
            name: name.into(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        };
        let records = [
            record(
                0,
                "face",
                vec![
                    Token::Ref(-1),
                    Token::Long(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(2),
                    Token::Ref(-1),
                    Token::Ref(1),
                    if native == Sense::Forward {
                        Token::False
                    } else {
                        Token::True
                    },
                    Token::False,
                ],
            ),
            record(
                1,
                "cone",
                vec![
                    Token::Position([0.0; 3]),
                    Token::Vector3([0.0, 0.0, 1.0]),
                    Token::Vector3([1.0, 0.0, 0.0]),
                    Token::Double(1.0),
                    Token::False,
                    Token::False,
                    Token::Double(0.0),
                    Token::Double(cosine),
                    Token::Double(1.0),
                ],
            ),
        ];
        let by_index = records
            .iter()
            .map(|record| {
                (
                    i64::try_from(record.index).expect("test value fits"),
                    record,
                )
            })
            .collect();
        let (_, inward) = super::super::topology::decode_analytic_carriers(&records).unwrap();
        let reach = Reachable {
            faces: FastSet::from_iter([0]),
            ..Reachable::default()
        };
        let mut out = AsmBrep::default();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        emit_faces(
            &ctx,
            &mut out,
            &records,
            &by_index,
            &reach,
            &inward,
            crate::asm_format!("f3d"),
        )
        .unwrap();
        assert_eq!(out.faces.len(), 1);
        assert_eq!(out.face_sidedness.len(), 1);
        assert_eq!(out.faces[0].sense, normalized);
        assert_eq!(out.face_sidedness[0].native_sense, native);
        let wire = serde_value::to_value(&out.face_sidedness[0]).unwrap();
        let serde_value::Value::Map(fields) = &wire else {
            panic!("record object")
        };
        assert_eq!(
            fields.get(&serde_value::Value::String("normalized_sense".into())),
            Some(&serde_value::to_value(normalized).unwrap())
        );
        let restored: FaceSidedness = serde::Deserialize::deserialize(wire).unwrap();
        assert_eq!(restored, out.face_sidedness[0]);
        assert_eq!(out.face_sidedness[0].carrier_flipped, native != normalized);
        out.faces[0].sense = match normalized {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
        assert_eq!(out.face_sidedness[0].carrier_flipped, native != normalized);
    }
}

fn emit_one_tcoedge(
    out: &mut AsmBrep,
    tokens: Vec<Token>,
    save_format_major: u32,
    format: crate::ids::IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let records = [Record {
        index: 0,
        name: "tcoedge".into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }];
    let table = subtype_table(&records);
    let reach = Reachable {
        coedges: FastSet::from_iter([0]),
        edges: FastSet::from_iter([1]),
        loops: FastSet::from_iter([2]),
        ..Reachable::default()
    };
    emit_coedges(
        out,
        &records,
        CoedgeDecodeInputs {
            ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
            token_table: &table,
            save_format_major: Some(save_format_major),
        },
        &Carriers::default(),
        &reach,
        format,
    )
}

#[test]
fn tolerant_coedge_source_refuses_nonfinite_interval() {
    let tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(0),
        Token::Ref(0),
        Token::Ref(-1),
        Token::Ref(1),
        Token::False,
        Token::Ref(2),
        Token::Long(0),
        Token::Ref(-1),
        Token::Double(f64::INFINITY),
        Token::Double(1.0),
    ];
    let mut out = AsmBrep::default();
    let error = emit_one_tcoedge(&mut out, tokens, 214, crate::asm_format!("f3d")).unwrap_err();
    assert!(error
        .to_string()
        .contains("tolerant coedge parameter interval must be finite"));
}

#[test]
fn tolerant_vertex_uses_the_third_double_for_evaluation_and_unset_state() {
    for width in [
        crate::kernel_header::RefWidth::Four,
        crate::kernel_header::RefWidth::Eight,
    ] {
        for (evaluated, tolerance, slot) in [
            (
                0.125f64,
                Some(1.25),
                crate::brep::records::EvaluatedToleranceSlot::Evaluated { trailing: None },
            ),
            (
                -1.0,
                None,
                crate::brep::records::EvaluatedToleranceSlot::Unset { trailing: None },
            ),
        ] {
            let mut bytes = b"\x0d\x07tvertex".to_vec();
            for (tag, value) in [
                (0x0c, -1i64),
                (0x04, -1),
                (0x0c, -1),
                (0x0c, -1),
                (0x04, 0),
                (0x0c, 1),
            ] {
                bytes.push(tag);
                bytes.extend_from_slice(&value.to_le_bytes()[..width.bytes()]);
            }
            for value in [0.03f64, 0.07, evaluated] {
                bytes.push(0x06);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.push(0x11);
            let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
            assert_eq!(records[0].chunk(6), Some(&Token::Double(0.03)));
            assert_eq!(records[0].chunk(7), Some(&Token::Double(0.07)));
            let by_index = records
                .iter()
                .map(|record| {
                    (
                        i64::try_from(record.index).expect("test value fits"),
                        record,
                    )
                })
                .collect();
            let reach = Reachable {
                vertices: FastSet::from_iter([0]),
                points: FastSet::from_iter([1]),
                ..Reachable::default()
            };
            let mut out = AsmBrep::default();
            emit_vertices(
                &mut out,
                &records,
                &by_index,
                &reach,
                crate::asm_format!("f3d"),
            )
            .expect("valid tolerant vertex fixture");
            assert_eq!(out.vertices.len(), 1);
            assert_eq!(
                out.vertices[0]
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
                tolerance
            );
            assert_eq!(out.tolerant_vertex_tails.len(), 1);
            assert_eq!(
                out.tolerant_vertex_tails[0]
                    .leading_tolerances
                    .map(cadmpeg_ir::scalar::FiniteReal::get),
                [0.03, 0.07]
            );
            assert_eq!(out.tolerant_vertex_tails[0].evaluated_slot, slot);
        }
    }
}

#[test]
fn tolerant_vertex_refuses_nonfinite_leading_tolerance_at_read() {
    let width = crate::kernel_header::RefWidth::Four;
    let mut bytes = b"\x0d\x07tvertex".to_vec();
    for (tag, value) in [
        (0x0c, -1i64),
        (0x04, -1),
        (0x0c, -1),
        (0x0c, -1),
        (0x04, 0),
        (0x0c, 1),
    ] {
        bytes.push(tag);
        bytes.extend_from_slice(&value.to_le_bytes()[..width.bytes()]);
    }
    for value in [f64::INFINITY, 0.07, -1.0] {
        bytes.push(0x06);
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0x11);
    let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), width).unwrap();
    let by_index = records
        .iter()
        .map(|record| {
            (
                i64::try_from(record.index).expect("test value fits"),
                record,
            )
        })
        .collect();
    let reach = Reachable {
        vertices: FastSet::from_iter([0]),
        points: FastSet::from_iter([1]),
        ..Reachable::default()
    };
    let error = emit_vertices(
        &mut AsmBrep::default(),
        &records,
        &by_index,
        &reach,
        crate::asm_format!("f3d"),
    )
    .expect_err("a native record with an infinite tolerance must be refused");
    assert!(error
        .to_string()
        .contains("vertex leading tolerance must be finite"));
}

#[test]
fn reversed_intcurve_context_uses_the_parsed_cache_domain() {
    use crate::nurbs::proc_curve::nurbs_curve_parameter_domain;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::SpringLayout;

    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");

    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    for (periodic, record_reversed, edge_reversed) in [
        (false, false, false),
        (false, true, false),
        (false, false, true),
        (false, true, true),
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
    ] {
        let knots: &[f64] = if periodic {
            &[1.0, 2.0, 3.0, 4.0]
        } else {
            &[2.0, 5.0]
        };
        let range = [knots[0], knots[knots.len() - 1]];
        let reversed_range = [-range[1], -range[0]];
        let points: &[[f64; 3]] = if periodic {
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
            ]
        } else {
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]
        };
        let closure = if periodic { 2 } else { 0 };
        let reversed = record_reversed != edge_reversed;
        let mut curve_tokens = vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            if record_reversed {
                Token::True
            } else {
                Token::False
            },
            Token::SubtypeOpen,
            Token::Ident("spring_int_cur".into()),
            Token::Long(23_100),
            Token::Enum(0),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(closure),
            Token::Long(i64::try_from(knots.len()).expect("knot count")),
        ];
        for knot in knots {
            curve_tokens.extend([Token::Double(*knot), Token::Long(1)]);
        }
        for point in points {
            curve_tokens.extend(point.map(Token::Double));
        }
        curve_tokens.extend([
            Token::Double(0.0004),
            Token::Ident("plane".into()),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::False,
            Token::Ident("null_surface".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(closure),
            Token::Long(i64::try_from(knots.len()).expect("knot count")),
        ]);
        for knot in knots {
            curve_tokens.extend([Token::Double(*knot), Token::Long(1)]);
        }
        for [u, v, _] in points {
            curve_tokens.extend([Token::Double(*u), Token::Double(*v)]);
        }
        curve_tokens.extend([
            Token::Ident("nullbs".into()),
            Token::False,
            Token::False,
            Token::Long(0),
            Token::Long(0),
            Token::Long(0),
            Token::Long(7),
            Token::Enum(4),
            Token::SubtypeClose,
        ]);
        let refs = |values: &[i64]| values.iter().copied().map(Token::Ref).collect();
        let records = [
            record(0, "face", refs(&[-1, -1, -1, -1, 1])),
            record(1, "loop", refs(&[-1, -1, -1, -1, 2, 0])),
            record(2, "coedge", refs(&[-1, -1, -1, 2, -1, -1, 3, -1, 1])),
            record(3, "edge", refs(&[-1, -1, -1, -1, -1, -1, -1, -1, 4])),
            record(4, "intcurve", curve_tokens),
        ];
        let by_index = records
            .iter()
            .map(|record| {
                (
                    i64::try_from(record.index).expect("test value fits"),
                    record,
                )
            })
            .collect();
        let table = subtype_table(&records);
        let parsed = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
            &asm_decode_ctx,
            &records[4].tokens,
            &table,
        )
        .transpose()
        .expect("decode the procedural curve")
        .unwrap();
        assert_eq!(nurbs_curve_parameter_domain(&parsed.curve), Some(range));
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        let mut reach = Reachable {
            faces: FastSet::from_iter([0]),
            ..Reachable::default()
        };
        super::super::topology::walk_reachable_topology(
            super::super::topology::TopologyContext {
                ctx: &asm_decode_ctx,
                by_index: &by_index,
                token_table: &table,
                shared: None,
                predecoded: None,
                purpose: super::super::DecodePurpose::Model,
                format: crate::asm_format!("f3d"),
            },
            &mut out,
            &mut carriers,
            &mut reach,
        )
        .expect("generated topology is within resource limits");
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(normalized)) = &carriers.curve_geo[&4]
        else {
            panic!("solved curve")
        };
        assert_eq!(
            nurbs_curve_parameter_domain(normalized),
            Some(if record_reversed {
                reversed_range
            } else {
                range
            })
        );
        let reversed_refs = if edge_reversed {
            FastSet::from_iter([4])
        } else {
            FastSet::default()
        };
        emit_carrier_curve(
            &mut out,
            4,
            &mut carriers,
            &reversed_refs,
            &FastSet::default(),
            crate::asm_format!("f3d"),
        )
        .expect("carrier emission succeeds");
        let ProceduralCurveDefinition::Spring(definition_payload) =
            out.procedural_curves[0].1.definition()
        else {
            panic!("cache-first spring")
        };
        let (SpringLayout::CacheFirst { context, .. },) = (definition_payload.layout(),) else {
            panic!("cache-first spring")
        };
        assert_eq!(definition_payload.direction(), &4);

        assert_eq!(
            context.parameter_range().endpoints(),
            if reversed { reversed_range } else { range }
        );
        let mut ir = cadmpeg_ir::CadIr::empty();
        super::super::transfer::transfer_into_ir(
            &asm_decode_ctx,
            &mut ir,
            crate::test_support::native_token(),
            out,
        )
        .expect("transfer the decoded curve and its support");
        let ProceduralCurveDefinition::Spring(spring) =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("spring")
        };
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        assert!(
            cadmpeg_ir::eval::carrier_ends::cache_support_endpoint_failures(
                &asm_decode_ctx,
                &index,
                &ir.geometry.curves[0],
                spring.support_context(),
                None,
            )
            .expect("evaluate decoded support endpoints")
            .is_empty()
        );
    }
}

fn decode_one_edge(curve_tokens: Vec<Token>) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let refs = |values: &[i64]| values.iter().copied().map(Token::Ref).collect();
    let records = [
        record(0, "face", refs(&[-1, -1, -1, -1, 1, 6, -1, 5])),
        record(1, "loop", refs(&[-1, -1, -1, -1, 2, 0])),
        record(2, "coedge", refs(&[-1, -1, -1, 2, -1, -1, 3, -1, 1])),
        record(3, "edge", refs(&[-1, -1, -1, -1, -1, -1, -1, -1, 4])),
        record(4, "intcurve", curve_tokens),
        record(5, "unknown-surface", vec![]),
        record(6, "shell", refs(&[-1, -1, -1, -1, -1, 0, -1, 7])),
        record(7, "lump", refs(&[-1, -1, -1, -1, 6, 8])),
        record(8, "body", refs(&[-1, -1, -1, 7])),
    ];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("empty source is within the service limit");
    super::super::decode_with_header(
        &ctx,
        &records,
        &[],
        None,
        "context",
        crate::asm_format!("f3d"),
        super::super::DecodePurpose::Model,
    )
}

#[test]
fn invalid_cache_first_context_keeps_the_decoded_curve() {
    let mut curve_tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::False,
        Token::SubtypeOpen,
        Token::Ident("spring_int_cur".into()),
        Token::Long(23_100),
        Token::Enum(0),
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
        Token::Double(2.0),
        Token::Long(1),
        Token::Double(5.0),
        Token::Long(1),
    ];
    curve_tokens.extend([0.0, 0.0, 0.0, 1.0, 0.0, 0.0].map(Token::Double));
    curve_tokens.extend([
        Token::Double(0.0004),
        Token::Ident("null_surface".into()),
        Token::Ident("null_surface".into()),
        Token::Ident("nullbs".into()),
        Token::Ident("nullbs".into()),
        Token::True,
        Token::Double(5.0),
        Token::True,
        Token::Double(2.0),
        Token::Long(0),
        Token::Long(0),
        Token::Long(0),
        Token::Long(7),
        Token::Enum(4),
        Token::SubtypeClose,
    ]);
    let result = decode_one_edge(curve_tokens);
    let out = result.expect("invalid construction must retain its cache");
    assert!(out
        .curves
        .iter()
        .any(|curve| curve.id.as_str() == "f3d:brep:entity#4"));
    assert!(out.procedural_curves.is_empty());
    assert_eq!(
        out.stats
            .procedural_curve_kinds
            .get("support context parameter_range must be finite and ordered"),
        Some(&1)
    );
}

#[test]
fn procedural_curve_admission_failures_keep_the_carrier() {
    use super::super::ProceduralCurveSource;
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::surface_curves::SilhouetteKind;
    use cadmpeg_ir::math::{Point3, Vector3};

    for (source, cause) in [
        (
            ProceduralCurveSource::Cached {
                construction: Box::new(ProceduralCurveConstruction::Exact),
                cache_fit_tolerance: Some(-1.0),
                parsed_domain: Some([0.0, 1.0]),
                reversed: false,
            },
            "invalid procedural curve cache tolerance",
        ),
        (
            ProceduralCurveSource::Cached {
                construction: Box::new(ProceduralCurveConstruction::Subset((
                    NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                        None,
                        false,
                    )
                    .unwrap(),
                    [2.0, 1.0],
                ))),
                cache_fit_tolerance: None,
                parsed_domain: Some([0.0, 1.0]),
                reversed: false,
            },
            "subset-curve range is not finite and ordered",
        ),
    ] {
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        carriers.curve_geo.insert(
            4,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        );
        carriers.procedural_curve_defs.insert(4, source);
        emit_carrier_curve(
            &mut out,
            4,
            &mut carriers,
            &FastSet::default(),
            &FastSet::default(),
            crate::asm_format!("f3d"),
        )
        .expect("carrier emission succeeds");
        assert_eq!(out.curves.len(), 1);
        assert_eq!(out.curves[0].id.as_str(), "f3d:brep:entity#4");
        assert!(out.procedural_curves.is_empty());
        assert_eq!(out.stats.procedural_curve_kinds.get(cause), Some(&1));
    }
    assert!(matches!(
        cadmpeg_ir::geometry::curve_payloads::SilhouetteCurveConstruction::try_new(
            IntcurveSupportContext::try_new(
                std::array::from_fn(|_| IntcurveSupportSide::new()),
                [0.0, 1.0],
                std::array::from_fn(|_| Vec::new()),
            )
            .unwrap(),
            SilhouetteKind::Standard {},
            SurfaceId::mint("f3d:brep:entity#support").unwrap(),
            Vector3::new(0.0, 0.0, 0.0),
            None,
        ),
        Err(
            cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError::Payload(
                "silhouette fields are not finite or the light direction is degenerate"
            )
        )
    ));
}

#[test]
fn failed_procedural_curves_discard_only_their_candidate_children() {
    use super::super::ProceduralCurveSource;
    use crate::nurbs::proc_curve::{EmbeddedIntersection, SupportSlot};
    use cadmpeg_ir::math::Point3;

    for (parameter_range, distance, tolerance, cause) in [
        (
            [2.0, 1.0],
            1.0,
            None,
            "support context parameter_range must be finite and ordered",
        ),
        (
            [0.0, 1.0],
            f64::NAN,
            None,
            "surface-offset fields are not finite and ordered",
        ),
        (
            [0.0, 1.0],
            1.0,
            Some(-1.0),
            "invalid procedural curve cache tolerance",
        ),
    ] {
        let mut out = AsmBrep::default();
        out.surfaces.push(Surface::new(
            SurfaceId::mint("f3d:brep:entity#existing-surface").unwrap(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        out.curves.push(Curve::new(
            CurveId::mint("f3d:brep:entity#existing-curve").unwrap(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
        let mut carriers = Carriers::default();
        carriers.curve_geo.insert(
            4,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        );
        carriers.procedural_curve_defs.insert(
            4,
            ProceduralCurveSource::Cached {
                construction: Box::new(ProceduralCurveConstruction::SurfaceOffset(
                    EmbeddedSurfaceOffset {
                        layout: EmbeddedSurfaceOffsetLayout::ContextFirst {
                            context: Box::new(EmbeddedIntersection {
                                surfaces: std::array::from_fn(|_| {
                                    SupportSlot::Surface(SurfaceGeometry::Solved(
                                        SolvedSurfaceGeometry::Unknown { record: None },
                                    ))
                                }),
                                pcurves: [None, None],
                                parameter_range,
                                discontinuities: std::array::from_fn(|_| Vec::new()),
                            }),
                            discontinuity_flag: false,
                        },
                        base_u_range: [0.0, 1.0],
                        base_v_range: [0.0, 1.0],
                        base_range: [0.0, 1.0],
                        base: NurbsCurve::from_lanes(
                            1,
                            vec![0.0, 0.0, 1.0, 1.0],
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                            None,
                            false,
                        )
                        .unwrap(),
                        distance,
                        shift: 0.0,
                        scale: 1.0,
                    },
                )),
                cache_fit_tolerance: tolerance,
                parsed_domain: Some([0.0, 1.0]),
                reversed: false,
            },
        );
        emit_carrier_curve(
            &mut out,
            4,
            &mut carriers,
            &FastSet::from_iter([4]),
            &FastSet::from_iter([4]),
            crate::asm_format!("f3d"),
        )
        .expect("carrier emission succeeds");
        assert_eq!(
            out.surfaces
                .iter()
                .map(|surface| surface.id.as_str())
                .collect::<Vec<_>>(),
            ["f3d:brep:entity#existing-surface"]
        );
        assert_eq!(
            out.curves
                .iter()
                .map(|curve| curve.id.as_str())
                .collect::<Vec<_>>(),
            [
                "f3d:brep:entity#existing-curve",
                "f3d:brep:entity#4:reversed",
                "f3d:brep:entity#4"
            ]
        );
        assert!(out.procedural_curves.is_empty());
        assert_eq!(out.stats.procedural_curve_kinds.get(cause), Some(&1));
    }
}

mod tcoedge_extension;
mod tspline;

#[test]
fn invalid_embedded_use_curve_interval_keeps_independent_coedges() {
    let record = |index: usize, carrier_range: Option<[f64; 2]>| {
        let coedge = i64::try_from(index).unwrap();
        let mut tokens = vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(coedge),
            Token::Ref(coedge),
            Token::Ref(-1),
            Token::Ref(1),
            Token::False,
            Token::Ref(2),
            Token::Long(0),
            Token::Ref(-1),
            Token::Double(0.0),
            Token::Double(1.0),
            Token::Ref(-1),
            Token::Long(1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("exact_int_cur".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
        ];
        for point in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.push(Token::SubtypeClose);
        match carrier_range {
            Some([start, end]) => tokens.extend([
                Token::True,
                Token::Double(start),
                Token::True,
                Token::Double(end),
                Token::Long(0),
            ]),
            None => tokens.extend([Token::False, Token::False, Token::Long(0)]),
        }
        Record {
            index,
            name: "tcoedge".into(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
    };
    let records = [
        record(0, Some([1.0, 0.0])),
        record(3, Some([0.0, 1.0])),
        record(4, None),
    ];
    let table = subtype_table(&records);
    let reach = Reachable {
        coedges: FastSet::from_iter([0, 3, 4]),
        edges: FastSet::from_iter([1]),
        loops: FastSet::from_iter([2]),
        ..Reachable::default()
    };
    let mut out = AsmBrep::default();
    emit_coedges(
        &mut out,
        &records,
        CoedgeDecodeInputs {
            ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
            token_table: &table,
            save_format_major: Some(225),
        },
        &Carriers::default(),
        &reach,
        crate::asm_format!("sat"),
    )
    .unwrap();
    assert_eq!(out.coedges.len(), 3);
    assert!(out.coedges[0].use_curve.is_none());
    assert_eq!(out.curves.len(), 2);
    assert!(out
        .curves
        .iter()
        .all(|curve| curve.id.as_str() != "sat:brep:tolerant-coedge-curve#0"));
    for coedge in &out.coedges[1..] {
        assert_eq!(
            coedge
                .use_curve
                .as_ref()
                .unwrap()
                .parameter_range
                .endpoints(),
            [0.0, 1.0]
        );
    }
    assert_eq!(
        out.stats
            .other_record_kinds
            .get(crate::brep::stats::INVALID_USE_CURVE_INTERVAL),
        Some(&1)
    );
    assert_eq!(out.tolerant_coedge_parameters.len(), 3);
    assert!(matches!(out.tolerant_coedge_parameters[0].extension,
        TolerantCoedgeExtension::EmbeddedCurve { parameter_range: Some(range), .. } if range.get() == [1.0, 0.0]));
}

#[test]
fn legacy_tolerant_edge_tolerance_does_not_require_a_revision_field() {
    use crate::fast_hash::FastMap;
    for continuity in [false, true] {
        for value in [0.02, 0.0, -1.0] {
            let mut tokens = vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Double(0.0),
                Token::Ref(2),
                Token::Double(1.0),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::False,
            ];
            if continuity {
                tokens.push(Token::Str("unknown".into()));
            }
            tokens.push(Token::Double(value));
            let records = [Record {
                index: 0,
                name: "tedge".into(),
                tokens: tokens.into(),
                offset: 0,
                len: 0,
            }];
            let reach = Reachable {
                edges: FastSet::from_iter([0]),
                vertices: FastSet::from_iter([1, 2]),
                ..Reachable::default()
            };
            let mut out = AsmBrep::default();
            emit_edges(
                &mut out,
                &records,
                &FastMap::default(),
                &reach,
                CurveSenseRefs {
                    reversed_curve_refs: &FastSet::default(),
                    forward_curve_refs: &FastSet::default(),
                },
                crate::asm_format!("sat"),
            )
            .unwrap();
            assert_eq!(out.edges.len(), 1);
            assert_eq!(
                out.edges[0]
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
                (value > 0.0).then_some(0.2)
            );
            assert!(out.tolerant_edge_tails.is_empty());
        }
    }
}

#[test]
fn faces_sharing_one_name_record_charge_each_name_copy() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    const FACES: usize = 1 << 7;
    const NAME: usize = 1 << 10;
    let name = FACES;
    let name_ref = i64::try_from(name).unwrap();
    let mut records = (0..FACES)
        .map(|index| Record {
            index,
            name: "face".into(),
            tokens: [name_ref, -1, -1, -1, -1, 1_000_000, -1, 1_000_001]
                .map(Token::Ref)
                .to_vec()
                .into(),
            offset: 0,
            len: 0,
        })
        .collect::<Vec<_>>();
    records.push(Record {
        index: name,
        name: "string_attrib-name_attrib-gen-attrib".into(),
        tokens: vec![Token::Str("name".into()), Token::Str("n".repeat(NAME))].into(),
        offset: 0,
        len: 0,
    });
    let by_index = records
        .iter()
        .map(|record| (i64::try_from(record.index).unwrap(), record))
        .collect();
    let reach = Reachable {
        faces: (0..FACES)
            .map(|face| i64::try_from(face).unwrap())
            .collect(),
        ..Reachable::default()
    };
    let emit = |policy: &DecodePolicy| {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).unwrap();
        let mut out = AsmBrep::default();
        let result = emit_faces(
            &ctx,
            &mut out,
            &records,
            &by_index,
            &reach,
            &FastSet::default(),
            crate::asm_format!("f3d"),
        );
        result.map(|()| out)
    };
    let out = emit(&DecodePolicy::service()).unwrap();
    assert_eq!(out.faces.len(), FACES);
    assert!(out
        .faces
        .iter()
        .all(|face| face.name.as_deref().is_some_and(|name| name.len() == NAME)));

    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(FACES * NAME / 2);
    let Err(CodecError::ResourceLimit(limit)) = emit(&policy) else {
        panic!("expected a retained-bytes refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
}

#[test]
fn unknown_carrier_source_copy_refuses_retained_limit_before_emission() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    let bytes = b"opaque";
    let records = [Record {
        index: 0,
        name: "unknown".into(),
        tokens: Vec::<Token>::new().into(),
        offset: 0,
        len: bytes.len(),
    }];
    let reach = Reachable {
        undecoded_carriers: FastSet::from_iter([0]),
        ..Reachable::default()
    };
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(bytes.len() - 1);
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let mut out = AsmBrep::default();
    let error = super::emit_passthrough_unknowns(
        &ctx,
        &mut out,
        &records,
        bytes,
        &reach,
        crate::asm_format!("f3d"),
    )
    .expect_err("unknown source exceeds retained limit");
    let CodecError::ResourceLimit(limit) = error else {
        panic!("expected resource refusal, got {error:?}");
    };
    assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
    assert!(out.unknowns.is_empty());

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    super::emit_passthrough_unknowns(
        &ctx,
        &mut out,
        &records,
        bytes,
        &reach,
        crate::asm_format!("f3d"),
    )
    .expect("emit the passthrough unknown record");
    assert_eq!(out.unknowns.len(), 1);
}

#[test]
fn a_tolerant_coedge_interval_off_its_knot_domain_by_noise_names_the_domain_end() {
    let lower = 0.995_674_133_300_779;
    let upper = 1.0;
    let curve = NurbsCurve::from_lanes(
        1,
        vec![lower, lower, upper, upper],
        vec![
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let interval =
        |start: f64, end: f64| cadmpeg_ir::scalar::ParameterInterval::new([start, end]).unwrap();
    let noisy = interval(0.995_674_133_300_731_2, upper + 2.0e-13);
    assert_eq!(
        clamp_to_knot_domain(noisy, &curve).endpoints(),
        [lower, upper]
    );
    let inside = interval(0.996, 0.999);
    assert_eq!(
        clamp_to_knot_domain(inside, &curve).endpoints(),
        [0.996, 0.999]
    );
    let outside = interval(0.99, 1.001);
    assert_eq!(
        clamp_to_knot_domain(outside, &curve).endpoints(),
        [0.99, 1.001]
    );
}

#[test]
fn a_reversed_intcurve_cache_reverses_its_support_pcurves() {
    use crate::brep::ProceduralCurveSource;
    use crate::nurbs::proc_curve::{EmbeddedIntersection, SupportSlot};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::math::{Point2, Point3};

    for (record_reversed, edge_reversed, expected) in [
        (false, false, [0.0, 2.0]),
        (true, false, [-2.0, -0.0]),
        (true, true, [0.0, 2.0]),
    ] {
        let pcurve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 2.0, 2.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 3.0)],
            None,
            false,
        )
        .expect("pcurve");
        let cache = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 2.0, 2.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 3.0, 0.0)],
            None,
            false,
        )
        .expect("cache");
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        carriers
            .curve_geo
            .insert(4, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cache)));
        carriers.procedural_curve_defs.insert(
            4,
            ProceduralCurveSource::Cached {
                construction: Box::new(ProceduralCurveConstruction::Intersection(
                    EmbeddedIntersection {
                        surfaces: [
                            SupportSlot::Surface(SurfaceGeometry::Solved(
                                SolvedSurfaceGeometry::Unknown { record: None },
                            )),
                            SupportSlot::Absent,
                        ],
                        pcurves: [Some(pcurve), None],
                        parameter_range: [0.0, 2.0],
                        discontinuities: std::array::from_fn(|_| Vec::new()),
                    },
                    None,
                )),
                cache_fit_tolerance: None,
                parsed_domain: Some([0.0, 2.0]),
                reversed: record_reversed,
            },
        );
        let edge_reversed_refs = if edge_reversed {
            FastSet::from_iter([4])
        } else {
            FastSet::default()
        };
        emit_carrier_curve(
            &mut out,
            4,
            &mut carriers,
            &edge_reversed_refs,
            &FastSet::default(),
            crate::asm_format!("f3d"),
        )
        .expect("carrier emission succeeds");
        let [(_, procedural)] = out.procedural_curves.as_slice() else {
            panic!("one procedural curve")
        };
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            panic!("intersection definition")
        };
        assert_eq!(
            context.parameter_range().endpoints(),
            expected,
            "record {record_reversed}, edge {edge_reversed}"
        );
    }
}

#[test]
fn a_reversed_subset_record_localizes_its_cache_and_edge_ranges() {
    use crate::brep::ProceduralCurveSource;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::curve_point;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::ids::{EdgeId, VertexId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    let line = |knots: [f64; 2], start: Point3, end: Point3| {
        NurbsCurve::from_lanes(
            1,
            vec![knots[0], knots[0], knots[1], knots[1]],
            vec![start, end],
            None,
            false,
        )
        .expect("line spline")
    };
    let at = |geometry: &CurveGeometry, parameter: f64| {
        curve_point(EvaluationAdmission::Standard, geometry, parameter)
            .expect("finite point")
            .get()
    };
    let parent = line(
        [0.0, 2.0],
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 4.0, 0.0),
    );
    let parent_geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(parent.clone()));
    for record_reversed in [false, true] {
        for edge_reversed in [false, true] {
            let mut cache = line(
                [0.5, 1.5],
                Point3::new(0.5, 1.0, 0.0),
                Point3::new(1.5, 3.0, 0.0),
            );
            if record_reversed {
                cache.reverse_parameterization();
            }
            let mut out = AsmBrep::default();
            let mut carriers = Carriers::default();
            carriers
                .curve_geo
                .insert(4, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cache)));
            carriers.procedural_curve_defs.insert(
                4,
                ProceduralCurveSource::Cached {
                    construction: Box::new(ProceduralCurveConstruction::Subset((
                        parent.clone(),
                        [0.5, 1.5],
                    ))),
                    cache_fit_tolerance: None,
                    parsed_domain: None,
                    reversed: record_reversed,
                },
            );
            let edge_reversed_refs = if edge_reversed {
                FastSet::from_iter([4])
            } else {
                FastSet::default()
            };
            emit_carrier_curve(
                &mut out,
                4,
                &mut carriers,
                &edge_reversed_refs,
                &FastSet::default(),
                crate::asm_format!("f3d"),
            )
            .expect("carrier emission succeeds");
            let label = format!("record {record_reversed}, edge {edge_reversed}");
            let [(owner, procedural)] = out.procedural_curves.as_slice() else {
                panic!("one procedural curve")
            };
            let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
                panic!("subset definition")
            };
            let forward = record_reversed == edge_reversed;
            assert_eq!(*subset.sense(), forward, "{label}");
            let native = if forward { [0.6, 1.0] } else { [-1.0, -0.6] };
            let mut edges = vec![Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    VertexId::mint("test:asm:vertex#0").unwrap(),
                    VertexId::mint("test:asm:vertex#1").unwrap(),
                )),
                ..Edge::new(
                    EdgeId::mint("test:asm:edge#0").unwrap(),
                    EdgeCarrier::new(Some(owner.clone()), Some(native)).unwrap(),
                )
            }];
            let owner = owner.clone();
            let procedurals = out.procedural_curves.clone();
            crate::brep::subsets::localize_subsets(
                &mut out.curves,
                &mut edges,
                &mut [],
                &procedurals,
            )
            .expect("localization succeeds");
            let expected = if forward { [0.1, 0.5] } else { [0.5, 0.9] };
            let local = edges[0].param_range().unwrap().get();
            for (actual, expected) in local.iter().zip(expected) {
                assert!((actual - expected).abs() < 1.0e-12, "{label}: {local:?}");
            }
            let curve = out.curves.iter().find(|curve| curve.id == owner).unwrap();
            for local in [0.0, 0.25, 1.0] {
                let parent_parameter = if forward { 0.5 + local } else { 1.5 - local };
                let distance = Point3::distance(
                    at(&curve.geometry, local),
                    at(&parent_geometry, parent_parameter),
                );
                assert!(distance < 1.0e-12, "{label} at {local}: {distance}");
            }
        }
    }
}

/// asm.md §5.2 and §5.5: an edge that uses its curve reversed runs on
/// `C(-t)`, the helix of the negated interval, minor vector, pitch and apex
/// factor. A reversed record negates the parameter once more.
#[test]
fn a_helix_follows_the_sense_of_the_edges_that_use_it() {
    use super::super::ProceduralCurveSource;
    use crate::nurbs::proc_curve::HelixDefinition;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::math::{Point3, Vector3};

    const RANGE: [f64; 2] = [0.25, 1.5];
    let helix = || HelixDefinition {
        angle_range: RANGE,
        center: Point3::new(1.0, 2.0, 3.0),
        major: Vector3::new(4.0, 0.0, 0.0),
        minor: Vector3::new(0.0, 4.0, 0.0),
        pitch: Vector3::new(0.0, 0.0, 2.0),
        apex_factor: 0.5,
        axis: Vector3::new(0.0, 0.0, 1.0),
    };
    let cacheless = || {
        let definition = helix().into_definition().expect("the helix is admitted");
        (
            CurveGeometry::Procedural {
                construction: cadmpeg_ir::ids::ProceduralCurveId::mint(
                    "f3d:brep:procedural_curve#4",
                )
                .unwrap(),
                cache: None,
            },
            ProceduralCurveSource::Cacheless(Box::new(definition)),
        )
    };
    let cached = |reversed| {
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            ProceduralCurveSource::Cached {
                construction: Box::new(ProceduralCurveConstruction::Helix(helix())),
                cache_fit_tolerance: Some(1e-6),
                parsed_domain: Some(RANGE),
                reversed,
            },
        )
    };
    let (curve, reversed_curve) = ("f3d:brep:entity#4", "f3d:brep:entity#4:reversed");
    for ((geometry, source), reversed_use, forward_use, expected) in [
        (cacheless(), false, true, vec![(curve, false)]),
        (cacheless(), true, false, vec![(curve, true)]),
        (
            cacheless(),
            true,
            true,
            vec![(reversed_curve, true), (curve, false)],
        ),
        (cached(false), false, true, vec![(curve, false)]),
        (cached(false), true, false, vec![(curve, true)]),
        (cached(true), false, true, vec![(curve, true)]),
        (cached(true), true, false, vec![(curve, false)]),
    ] {
        let uses = |used| {
            if used {
                FastSet::from_iter([4])
            } else {
                FastSet::default()
            }
        };
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        carriers.curve_geo.insert(4, geometry);
        carriers.procedural_curve_defs.insert(4, source);
        emit_carrier_curve(
            &mut out,
            4,
            &mut carriers,
            &uses(reversed_use),
            &uses(forward_use),
            crate::asm_format!("f3d"),
        )
        .expect("carrier emission succeeds");
        let read = out
            .procedural_curves
            .iter()
            .map(|(owner, procedural)| {
                let ProceduralCurveDefinition::Helix(helix) = procedural.definition() else {
                    panic!("a helix construction");
                };
                if let Some(CurveGeometry::Procedural { construction, .. }) = (out.curves.iter())
                    .find(|curve| &curve.id == owner)
                    .map(|curve| &curve.geometry)
                {
                    assert_eq!(construction, &procedural.id);
                }
                let fields = (
                    helix.angle_range().get(),
                    helix.minor().get(),
                    helix.pitch().get(),
                    helix.apex_factor().get(),
                );
                let reversed = helix.angle_range()[0] < 0.0;
                let sign = if reversed { -1.0 } else { 1.0 };
                let [start, end] = if reversed {
                    [-RANGE[1], -RANGE[0]]
                } else {
                    RANGE
                };
                assert_eq!(
                    fields,
                    (
                        [start, end],
                        Vector3::new(sign * 0.0, sign * 4.0, sign * 0.0),
                        Vector3::new(sign * 0.0, sign * 0.0, sign * 2.0),
                        sign * 0.5
                    )
                );
                (owner.as_str(), reversed)
            })
            .collect::<Vec<_>>();
        assert_eq!(read, expected, "{reversed_use} {forward_use}");
    }
}

#[test]
fn a_cached_helix_with_a_zero_axis_counts_the_assumed_axis_when_it_is_emitted() {
    use super::super::ProceduralCurveSource;
    use crate::nurbs::proc_curve::HelixDefinition;
    use cadmpeg_ir::math::{Point3, Vector3};

    for (axis, cache_fit_tolerance, emitted, assumed) in [
        (Vector3::new(0.0, 0.0, 0.0), Some(1e-6), 1, 1),
        (Vector3::new(0.0, 1.0, 0.0), Some(1e-6), 1, 0),
        (Vector3::new(0.0, 0.0, 0.0), Some(-1.0), 0, 0),
    ] {
        let mut out = AsmBrep::default();
        let mut carriers = Carriers::default();
        carriers.curve_geo.insert(
            4,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        );
        carriers.procedural_curve_defs.insert(
            4,
            ProceduralCurveSource::Cached {
                construction: Box::new(ProceduralCurveConstruction::Helix(HelixDefinition {
                    angle_range: [0.0, std::f64::consts::FRAC_PI_4],
                    center: Point3::new(1.0, 2.0, 3.0),
                    major: Vector3::new(-0.4, 0.0, 0.0),
                    minor: Vector3::new(0.0, 0.0, 0.4),
                    pitch: Vector3::new(0.0, -1e-9, 0.0),
                    apex_factor: 0.0,
                    axis,
                })),
                cache_fit_tolerance,
                parsed_domain: Some([0.0, std::f64::consts::FRAC_PI_4]),
                reversed: false,
            },
        );
        emit_carrier_curve(
            &mut out,
            4,
            &mut carriers,
            &FastSet::default(),
            &FastSet::default(),
            crate::asm_format!("f3d"),
        )
        .expect("carrier emission succeeds");
        assert_eq!(out.procedural_curves.len(), emitted);
        assert_eq!(out.stats.helix_axes_assumed, assumed);
    }
}

#[test]
fn a_decode_counts_one_zero_axis_helix_record_once() {
    let curve_tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::False,
        Token::SubtypeOpen,
        Token::Ident("helix_int_cur".into()),
        Token::Long(22_800),
        Token::True,
        Token::Double(0.0),
        Token::True,
        Token::Double(std::f64::consts::FRAC_PI_4),
        Token::Position([1.0, 2.0, 3.0]),
        Token::Vector3([-0.5, 0.0, 0.0]),
        Token::Vector3([0.0, 0.0, 0.5]),
        Token::Vector3([0.0, -1e-10, 0.0]),
        Token::Double(0.0),
        Token::Vector3([0.0, 0.0, 0.0]),
        Token::SubtypeClose,
    ];
    let out = decode_one_edge(curve_tokens).expect("one helix edge decodes");
    assert_eq!(out.procedural_curves.len(), 1);
    assert_eq!(out.stats.helix_axes_assumed, 1);
    assert!(out.stats.procedural_curve_kinds.is_empty());
}

#[test]
fn split_line_edges_keep_the_new_vertex_and_its_parameter() {
    use crate::fast_hash::FastMap;
    use cadmpeg_ir::ids::VertexId;

    let format = crate::asm_format!("f3d");
    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let line = record(
        10,
        "straight",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([1.0, 0.0, 0.0]),
            Token::Vector3([2.0, 0.0, 0.0]),
        ],
    );
    let edge = |start, a, end, b, reversed| {
        record(
            20,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(start),
                Token::Double(a),
                Token::Ref(end),
                Token::Double(b),
                Token::Ref(-1),
                Token::Ref(10),
                if reversed { Token::True } else { Token::False },
            ],
        )
    };
    for reversed in [false, true] {
        let revisions = if reversed {
            [
                (edge(31, -1.0, 30, 0.0, true), [31, 30], [-20.0, 0.0]),
                (edge(32, -0.25, 30, 0.0, true), [32, 30], [-5.0, 0.0]),
                (edge(31, -1.0, 32, -0.25, true), [31, 32], [-20.0, -5.0]),
            ]
        } else {
            [
                (edge(30, 0.0, 31, 1.0, false), [30, 31], [0.0, 20.0]),
                (edge(30, 0.0, 32, 0.25, false), [30, 32], [0.0, 5.0]),
                (edge(32, 0.25, 31, 1.0, false), [32, 31], [5.0, 20.0]),
            ]
        };
        for (revision, ends, expected) in revisions {
            let records = [line.clone(), revision];
            let by_index = records
                .iter()
                .map(|r| (i64::try_from(r.index).unwrap(), r))
                .collect::<FastMap<_, _>>();
            let reach = Reachable {
                edges: FastSet::from_iter([20]),
                vertices: FastSet::from_iter([30, 31, 32]),
                curves: FastSet::from_iter([10]),
                ..Reachable::default()
            };
            let mut out = AsmBrep::default();
            let reversed_refs = if reversed {
                FastSet::from_iter([10])
            } else {
                FastSet::default()
            };
            emit_edges(
                &mut out,
                &records,
                &by_index,
                &reach,
                CurveSenseRefs {
                    reversed_curve_refs: &reversed_refs,
                    forward_curve_refs: &FastSet::default(),
                },
                format,
            )
            .unwrap();
            let [emitted] = out.edges.as_slice() else {
                panic!("one edge revision")
            };
            assert_eq!(emitted.param_range().unwrap().get(), expected);
            assert_eq!(
                emitted.ends,
                Some(cadmpeg_ir::topology::EdgeEnds::new(
                    VertexId::from(super::id(format, ends[0])),
                    VertexId::from(super::id(format, ends[1])),
                ))
            );
            let mut geometry = crate::brep::geometry::decode_curve(&line).unwrap();
            if reversed {
                crate::brep::geometry::reverse_curve_geometry(&mut geometry);
            }
            let CurveGeometry::Solved(SolvedCurveGeometry::Line(carrier)) = geometry else {
                panic!("line carrier")
            };
            for (parameter, vertex) in expected.into_iter().zip(ends) {
                let expected_x = match vertex {
                    30 => 10.0,
                    31 => 30.0,
                    32 => 15.0,
                    _ => panic!("unexpected branch"),
                };
                let x = carrier.origin().get().x + parameter * carrier.direction().as_raw().x;
                assert!((x - expected_x).abs() < 1.0e-12);
            }
        }
    }
}

#[test]
fn a_cacheless_sum_of_a_conic_and_a_line_can_be_fitted() {
    let bounds = |bounds: Option<[f64; 2]>| match bounds {
        Some([low, high]) => vec![
            Token::True,
            Token::Double(low),
            Token::True,
            Token::Double(high),
        ],
        None => vec![Token::False, Token::False],
    };
    let turn = std::f64::consts::TAU;
    for (angles, range) in [(Some([0.25, 1.5]), [0.25, 1.5]), (None, [0.0, turn])] {
        let mut tokens = vec![
            Token::SubtypeOpen,
            Token::Ident("sum_spl_sur".into()),
            Token::Long(23_100),
            Token::Ident("ellipse".into()),
            Token::Position([0.0; 3]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([2.0, 0.0, 0.0]),
            Token::Double(0.5),
        ];
        tokens.extend(bounds(angles));
        tokens.extend([
            Token::Ident("straight".into()),
            Token::Position([0.0; 3]),
            Token::Vector3([0.0, 0.0, 1.0]),
        ]);
        tokens.extend(bounds(Some([0.0, 3.0])));
        tokens.extend([Token::Position([0.0; 3]), Token::Enum(2)]);
        tokens.extend([Token::False, Token::False, Token::False, Token::False]);
        tokens.extend([
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
        ]);
        tokens.extend(std::iter::repeat_n(Token::Long(0), 6));
        tokens.extend([Token::False, Token::SubtypeClose]);
        let record = Record {
            index: 4,
            name: "spline-surface".into(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        };
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("test decode context");
        let decoded = nurbs::proc_surface::procedural_surface_resolving_refs(
            &ctx,
            &record.tokens,
            &subtype_table(std::slice::from_ref(&record)),
        )
        .transpose()
        .expect("the construction decodes")
        .expect("a sum surface");

        let mut out = AsmBrep::default();
        let construction =
            super::construct_surface(&mut out, &record, 4, decoded, crate::asm_format!("f3d"))
                .expect("the neutral type admits the sum");
        let [conic, line] = out.curves.as_slice() else {
            panic!("a sum has two curves");
        };
        assert_eq!(
            conic
                .parameter_range
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
            Some(range)
        );
        assert_eq!(line.parameter_range, None);

        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry.surfaces = vec![Surface::new(
            SurfaceId::mint("f3d:brep:entity#4").unwrap(),
            SurfaceGeometry::Procedural {
                construction: construction.id.clone(),
                cache: None,
            },
        )];
        ir.geometry.curves = out.curves;
        ir.geometry.procedural_surfaces = vec![construction];
        let fitted = cadmpeg_ir::eval::approximation::Approximator::new(&ir, &ctx)
            .surface("f3d:brep:entity#4");
        let Some(SolvedSurfaceGeometry::Nurbs(fitted)) = fitted else {
            panic!("the sum has a fit over its ranges");
        };
        let u_knots = fitted.u_knots();
        assert_eq!([u_knots[0], u_knots[u_knots.len() - 1]], range);
    }
}

#[test]
fn a_refused_blend_is_not_counted_as_partial() {
    use cadmpeg_ir::geometry::blends::BlendCrossSection;

    let mut out = AsmBrep::default();
    let mut emit = |radius: f64| {
        super::emit_blend_surface(
            &mut out,
            4,
            super::BlendSurfaceParts {
                supports: Box::new([
                    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    })),
                    None,
                ]),
                spine: None,
                radius_offsets: [radius; 2],
                cross_section: BlendCrossSection::Circular,
                native: None,
            },
            crate::asm_format!("f3d"),
        )
        .map(|_| out.stats.partial_procedural_supports)
        .ok()
    };
    assert_eq!(emit(f64::INFINITY), None);
    assert_eq!(emit(2.0), Some(1));
}

#[test]
fn partial_inline_pcurve_metadata_reports_dropped_tail_flags() {
    use crate::brep::dense::{IdCache, ReachableBits, RecordTableView, R_PCURVE};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};

    let pcurve = Record {
        index: 1,
        name: "pcurve".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Long(0),
            Token::True,
            Token::True,
            Token::False,
            Token::True,
            Token::False,
            Token::Long(0),
            Token::Long(0),
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    let records = [pcurve];
    let view = RecordTableView::new(None, &records).unwrap();
    let mut reach = ReachableBits::new(&view, false);
    reach.insert(0, R_PCURVE);
    let mut carriers = Carriers::default();
    carriers.pcurve_geo.insert(
        crate::brep::PcurveRecordIndex(1),
        PcurveGeometry::Line(LinePcurve::U_AXIS),
    );
    let mut id_cache = IdCache::new(crate::asm_format!("f3d"), &view);
    let mut out = AsmBrep::default();
    super::emit_pcurves_dense(
        &mut out,
        &records,
        &view,
        &mut carriers,
        &mut reach,
        &mut id_cache,
    )
    .unwrap();
    assert_eq!(out.pcurves.len(), 1);
    let losses = out.losses();
    assert!(
        !losses.is_empty(),
        "four inline pcurve tail flags were dropped without a loss: {:?}",
        out.pcurves[0].metadata
    );
}

#[test]
fn body_with_undecodable_transform_reports_a_loss() {
    let source = String::from_utf8(crate::brep::tests::CONE_WITH_POINT_APEX_SAT.to_vec())
        .unwrap()
        .replace(
            "body $-1 -1 $-1 $1 $-1 $-1 #",
            "body $-1 -1 $-1 $1 $-1 $20 #",
        )
        .replace(
            "End-of-ASM-data \n",
            "transform $-1 -1 1 0 0 0 1 0 0 0 1 0 0 0 0 no_rotate no_reflect no_shear #\nEnd-of-ASM-data \n",
        );
    let bytes = source.as_bytes();
    let brep = crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        crate::brep::decode_with_header(
            ctx,
            &parsed.records,
            bytes,
            Some(&header),
            "stream",
            crate::asm_format!("f3d"),
            crate::brep::DecodePurpose::Model,
        )
        .expect("decode succeeds")
    })
    .expect("service context");
    assert_eq!(brep.bodies.len(), 1);
    assert!(brep.bodies[0].transform.is_none());
    assert!(
        brep.transform_hints.is_empty(),
        "undecodable body transform must not emit transform_hints: {:?}",
        brep.transform_hints
    );
    assert!(
        !brep.losses().is_empty() || !brep.unknowns.is_empty(),
        "undecodable body transform (scale=0) was silently dropped with no loss or retained record"
    );
}

mod cached_blends;

#[test]
fn an_ellipse_with_the_larger_second_semiaxis_keeps_its_points_at_the_edge_ends() {
    use crate::fast_hash::FastMap;

    let format = crate::asm_format!("f3d");
    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let ellipse = record(
        10,
        "ellipse",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([1.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([2.0, 0.0, 0.0]),
            Token::Double(1.5),
        ],
    );
    for reversed in [false, true] {
        let edge = record(
            20,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(30),
                Token::Double(0.3),
                Token::Ref(31),
                Token::Double(1.2),
                Token::Ref(-1),
                Token::Ref(10),
                if reversed { Token::True } else { Token::False },
            ],
        );
        let records = [ellipse.clone(), edge];
        let by_index = records
            .iter()
            .map(|r| (i64::try_from(r.index).unwrap(), r))
            .collect::<FastMap<_, _>>();
        let reach = Reachable {
            edges: FastSet::from_iter([20]),
            vertices: FastSet::from_iter([30, 31]),
            curves: FastSet::from_iter([10]),
            ..Reachable::default()
        };
        let mut out = AsmBrep::default();
        let reversed_refs = if reversed {
            FastSet::from_iter([10])
        } else {
            FastSet::default()
        };
        emit_edges(
            &mut out,
            &records,
            &by_index,
            &reach,
            CurveSenseRefs {
                reversed_curve_refs: &reversed_refs,
                forward_curve_refs: &FastSet::default(),
            },
            format,
        )
        .unwrap();
        let [emitted] = out.edges.as_slice() else {
            panic!("one edge")
        };
        let mut geometry =
            crate::brep::geometry::decode_curve(&ellipse).expect("the ellipse is read");
        if reversed {
            crate::brep::geometry::reverse_curve_geometry(&mut geometry);
        }
        let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(carrier)) = geometry else {
            panic!("ellipse carrier")
        };
        let frame = carrier.frame();
        let [x, y] = [*frame.reference(), frame.binormal()].map(cadmpeg_ir::math::Vector3::from);
        let sense = if reversed { -1.0 } else { 1.0 };
        for (parameter, stored) in emitted
            .param_range()
            .unwrap()
            .get()
            .into_iter()
            .zip([0.3, 1.2])
        {
            let got = carrier
                .center()
                .get()
                .translated(x, carrier.major_radius().get() * parameter.cos());
            let got = got.translated(y, carrier.minor_radius().get() * parameter.sin());
            let t: f64 = sense * stored;
            // center + major cos t + ratio (axis x major) sin t, in millimetres
            let want = cadmpeg_ir::math::Point3::new(10.0 + 20.0 * t.cos(), 30.0 * t.sin(), 0.0);
            assert!(got.distance(want) < 1e-9, "{reversed} {got:?} {want:?}");
        }
    }
}
