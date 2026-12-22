// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::SolvedCurveGeometry;

use std::io::Cursor;

use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;

use crate::test_support::test_owned::owned_test_file;
use crate::test_support::test_owned::owned_test_file_with_global_and_line_fonts;
use crate::test_support::test_owned::OwnedTestEntity;
use crate::test_support::test_procedural_surfaces::interval_certified_linear_bezier_ruled_surface_file;
use crate::test_support::test_surface_fixtures::circular_ruled_surface_file;
use crate::test_support::test_surface_fixtures::composite_ruled_surface_file;
use crate::test_support::test_surface_fixtures::composite_tabulated_cylinder_file;
use crate::test_support::test_surface_fixtures::ellipse_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::hyperbola_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::hyperbola_surface_of_revolution_file_with_global;
use crate::test_support::test_surface_fixtures::line_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::line_surface_of_revolution_file_with_global;
use crate::test_support::test_surface_fixtures::offset_nurbs_surface_file;
use crate::test_support::test_surface_fixtures::placed_surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::rational_ruled_surface_file;
use crate::test_support::test_surface_fixtures::ruled_surface_file;
use crate::test_support::test_surface_fixtures::ruled_surface_file_with_developable_flag;
use crate::test_support::test_surface_fixtures::surface_of_revolution_file;
use crate::test_support::test_surface_fixtures::trimmed_surface_of_revolution_file;

use crate::IgesCodec;

use crate::global::GlobalTable;

const EPS_RATIONAL_RULED: f64 = 1.0e-10;
const EPS_LINEAR_BEZIER_RULED: f64 = 1.0e-5;

use super::{angular_basis, offset_indicator_parameters, tabulated_directrix_type_allowed};

fn type128_surface_with_closure(
    global: &[u8],
    closed_u: i64,
    closed_v: i64,
    poles: &str,
) -> Vec<u8> {
    let parameters =
        format!("128,1,1,1,1,{closed_u},{closed_v},1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,{poles},0,1,0,1;");
    owned_test_file_with_global_and_line_fonts(
        &[OwnedTestEntity {
            entity_type: 128,
            form: 0,
            label: "SURFACE".into(),
            status: "00000000",
            parameters,
        }],
        global,
        &[(1, 1)],
    )
}

#[test]
fn tabulated_directrix_types_follow_the_declared_dialect() {
    assert!(tabulated_directrix_type_allowed(102, 0, GlobalTable::V4_0));
    assert!(tabulated_directrix_type_allowed(112, 0, GlobalTable::V4_0));
    assert!(!tabulated_directrix_type_allowed(112, 1, GlobalTable::V4_0));
    assert!(!tabulated_directrix_type_allowed(112, 3, GlobalTable::V5_0));
    assert!(!tabulated_directrix_type_allowed(130, 0, GlobalTable::V4_0));
    assert!(tabulated_directrix_type_allowed(130, 0, GlobalTable::V5_0));
    assert!(tabulated_directrix_type_allowed(
        142,
        0,
        GlobalTable::V5Later
    ));
}

#[test]
fn type_140_indicator_parameters_use_bounded_midpoint_or_unbounded_origin() {
    fn bounds(raw: [Option<f64>; 4]) -> Option<cadmpeg_ir::geometry::RecordBounds> {
        cadmpeg_ir::geometry::RecordBounds::try_new(raw).ok()
    }
    assert_eq!(
        offset_indicator_parameters(bounds([Some(-2.0), Some(6.0), Some(4.0), Some(8.0)])),
        [2.0, 6.0]
    );
    assert_eq!(
        offset_indicator_parameters(bounds([Some(-2.0), Some(6.0), None, Some(8.0)])),
        [0.0, 0.0]
    );
    assert_eq!(offset_indicator_parameters(None), [0.0, 0.0]);
}

#[test]
fn decode_type_140_uses_the_bounded_support_midpoint_normal() {
    // The midpoint normal admits the first indicator, which reaches the NURBS
    // support that has no exact offset carrier; it rejects the second.
    for (indicator, reason) in [
        (
            "-0.4082482904638631D0,-0.4082482904638631D0,0.8164965809277261D0",
            "support surface has no exact analytic offset carrier",
        ),
        (
            "0,0,1",
            "offset indicator is not the support normal at the designated parameters",
        ),
    ] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(offset_nurbs_surface_file(indicator)),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert!(result
            .ir()
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id.as_str() == "iges:model:surface#D1"));
        assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
        assert_eq!(
            result.report().losses.len(),
            1,
            "{:#?}",
            result.report().losses
        );
        assert!(crate::test_support::reports(
            &result.report().losses[0],
            IgesLossCode::GeometryNotProjected
        ));
        assert!(
            result.report().losses[0].message.contains(reason),
            "{}",
            result.report().losses[0].message
        );
        crate::test_support::assert_gives_up(result.report(), &[("entity", 3)]);
    }
}

#[test]
fn decode_skips_a_nurbs_surface_over_its_pole_limit() {
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 128,
                form: 0,
                label: "SURFACE".into(),
                status: "00000000",
                parameters: "128,1000,1000,1,1,0,0,0,0,0;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(decoded.ir().geometry.surfaces.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("surface pole count exceeds 1000000")
    }));
    crate::test_support::assert_gives_up(decoded.report(), &[("entity", 1)]);
}

#[test]
fn project_skips_a_revolution_surface_over_its_pole_limit() {
    // A full-circle angular basis has 9 controls; 111_112 generatrix poles
    // yield 1_000_008 surface poles, one above MAX_SURFACE_POLES. The poles
    // live on an in-memory NURBS so the skip does not parse a megabyte of
    // Type 126 Parameter Data.
    let pole_count = 111_112_usize;
    let last = u32::try_from(pole_count - 1).unwrap();
    assert!(super::revolution_pole_count_exceeds_limit(pole_count, 9));
    assert!(!super::revolution_pole_count_exceeds_limit(2, 9));

    let bytes = owned_test_file(&[
        OwnedTestEntity {
            entity_type: 110,
            form: 0,
            label: "AXIS".into(),
            status: "00010000",
            parameters: "110,0,0,0,0,0,1;".into(),
        },
        OwnedTestEntity {
            entity_type: 126,
            form: 0,
            label: "PROFILE".into(),
            status: "00010000",
            parameters: "126,1,1,1,0,1,0,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,0,1;".into(),
        },
        OwnedTestEntity {
            entity_type: 120,
            form: 0,
            label: "REVOLVE".into(),
            status: "00000000",
            parameters: "120,1,3,0,6.283185307179586;".into(),
        },
    ]);
    let scan = crate::card::scan(&bytes).unwrap();
    let (global, _) = crate::test_support::parse_global(&scan).unwrap();
    let (directory, parameters) = crate::test_support::with_service_context(&bytes, |ctx| {
        let (directory, quarantined) = crate::directory::parse(&scan, global.global_table(), ctx)?;
        let parameters = crate::parameter::assemble(&scan, &directory, &quarantined, &global)?;
        Ok::<_, CodecError>((directory, parameters))
    })
    .unwrap();

    let mut knots = vec![0.0, 0.0];
    for index in 1..last {
        knots.push(f64::from(index));
    }
    knots.push(f64::from(last));
    knots.push(f64::from(last));
    let mut points = Vec::new();
    for index in 0..pole_count {
        let x = f64::from(u32::try_from(index).unwrap());
        points.push(Point3::new(x, 0.0, 0.0));
    }
    let generatrix = NurbsCurve::from_lanes(1, knots, points, None, false).unwrap();
    let interval = [0.0, f64::from(last)];

    let axis_id = crate::ids::curve(&crate::ids::Stem::directory(1_u32));
    let generatrix_id = crate::ids::curve(&crate::ids::Stem::directory(3_u32));
    let generatrix_stem = crate::ids::Stem::directory(3_u32);
    let start_point = crate::ids::point(&generatrix_stem.tail(crate::ids::Word::Start));
    let end_point = crate::ids::point(&generatrix_stem.tail(crate::ids::Word::End));
    let start_vertex = crate::ids::vertex(&generatrix_stem.tail(crate::ids::Word::Start));
    let end_vertex = crate::ids::vertex(&generatrix_stem.tail(crate::ids::Word::End));
    let edge_id = crate::ids::edge(&generatrix_stem);

    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: axis_id,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: generatrix_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(generatrix)),
        source_object: None,
    });
    ir.geometry.points.extend([
        Point::new(
            start_point.clone(),
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            None,
        ),
        Point::new(
            end_point.clone(),
            FinitePoint3::new(Point3::new(f64::from(last), 0.0, 0.0)).unwrap(),
            None,
        ),
    ]);
    ir.geometry.vertices.extend([
        Vertex {
            id: start_vertex.clone(),
            point: start_point,
            tolerance: None,
        },
        Vertex {
            id: end_vertex.clone(),
            point: end_point,
            tolerance: None,
        },
    ]);
    ir.geometry.edges.push(Edge {
        id: edge_id,
        carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(generatrix_id), Some(interval))
            .unwrap(),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex,
            end_vertex,
        )),
        tolerance: None,
    });

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let outcome = super::project(
        &mut ir,
        &directory,
        &parameters.records,
        &global.length_context().unwrap(),
        &ctx,
        &mut super::super::geometry::SourceSequences::default(),
    )
    .unwrap();

    assert!(ir.geometry.surfaces.is_empty());
    assert!(!outcome.decoded.contains(&5_u32));
    assert!(outcome.losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss
                .message
                .contains("revolution pole count exceeds 1000000")
    }));
}

#[test]
fn angular_basis_canonicalizes_a_full_sweep_with_decimal_roundoff() {
    let basis = angular_basis(0.0, std::f64::consts::TAU + std::f64::consts::TAU * 5.0e-13)
        .expect("a near-full finite sweep has an exact rational basis");

    assert_eq!(basis.controls.len(), 9);
    assert_eq!(basis.knots.last(), Some(&std::f64::consts::TAU));
}

#[test]
fn ruled_carrier_keeps_a_resource_refusal_out_of_the_loss_text() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let refusal = ctx
        .retain_bytes(2, "iges ruled carrier")
        .expect_err("two bytes exceed the retained ceiling");
    let CodecError::ResourceLimit(limit) = refusal else {
        panic!("expected a retained limit refusal");
    };

    assert!(matches!(
        super::ruled_carrier_or_loss(Err(CodecError::ResourceLimit(limit))),
        Err(CodecError::ResourceLimit(actual)) if actual == limit
    ));
    assert_eq!(
        super::ruled_carrier_or_loss(Err(CodecError::Malformed("invalid rail".into())))
            .unwrap()
            .unwrap_err(),
        format!(
            "ruled rails state no NURBS carrier: {}",
            CodecError::Malformed("invalid rail".into())
        )
    );
    assert_eq!(
        super::ruled_carrier_or_loss(Ok(None)).unwrap().unwrap_err(),
        "ruled rails do not have a finite exact NURBS carrier"
    );
}

#[test]
fn decode_solves_a_parameter_matched_ruled_surface() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(ruled_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact NURBS ruled cache");
    };
    assert_eq!(
        cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            0.25,
            0.75
        )
        .map(cadmpeg_ir::units::FinitePoint3::get),
        Ok(cadmpeg_ir::math::Point3::new(0.25, 0.75, 0.0))
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::RuledDevelopabilityNotTransferred.kind()));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_projects_an_interval_certified_linear_bezier_ruled_surface() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(interval_certified_linear_bezier_ruled_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss.message.contains("entity type 118")
    }));
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .and_then(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(surface)) => Some(surface),
            _ => None,
        })
        .expect("linear Bezier ruled surface");
    let midpoint = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        0.5,
        0.5,
    )
    .expect("linear Bezier ruled midpoint");
    assert!(
        midpoint.distance(Point3::new(1.5, 0.5, 0.0)) <= EPS_LINEAR_BEZIER_RULED,
        "{midpoint:?}"
    );
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_reconciles_rational_ruled_rail_denominators_exactly() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(rational_ruled_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact rational ruled cache");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (4, 1));
    assert!(surface.weights().is_some());
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss.message.contains("entity type 118")
    }));
    let curve_point = |sequence: u32, parameter: f64| {
        let curve = result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == format!("iges:model:curve#D{sequence}"))
            .expect("rail curve");
        cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve.geometry,
            parameter,
        )
        .expect("rail point")
    };
    for (u, v) in [(0.2, 0.25), (0.5, 0.5), (0.8, 0.75)] {
        let first = curve_point(1, u);
        let second = curve_point(3, u);
        let expected = Point3::new(
            (1.0 - v) * first.x + v * second.x,
            (1.0 - v) * first.y + v * second.y,
            (1.0 - v) * first.z + v * second.z,
        );
        let actual = cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            u,
            v,
        )
        .expect("surface point");
        assert!(
            actual.distance(expected) <= EPS_RATIONAL_RULED,
            "{actual:?} vs {expected:?}"
        );
    }
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

/// De Casteljau's split that keeps every level.
fn split_keeping_levels(controls: &[[f64; 4]], parameter: f64) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let mut levels = vec![controls.to_vec()];
    while levels.last().unwrap().len() > 1 {
        let next = levels
            .last()
            .unwrap()
            .windows(2)
            .map(|pair| {
                std::array::from_fn(|axis| {
                    (1.0 - parameter) * pair[0][axis] + parameter * pair[1][axis]
                })
            })
            .collect();
        levels.push(next);
    }
    (
        levels.iter().map(|level| level[0]).collect(),
        levels
            .iter()
            .rev()
            .map(|level| *level.last().unwrap())
            .collect(),
    )
}

#[test]
fn ruled_span_split_of_a_high_degree_polygon_matches_the_level_split() {
    let span = cadmpeg_ir::geometry::nurbs::bezier::HomogeneousBezierSpan {
        domain: [2.0, 6.0],
        controls: (0..32_u32)
            .map(|index| {
                let t = f64::from(index);
                [t.sin(), t.cos(), 0.5 * t, 1.0 + f64::from(index % 5) / 8.0]
            })
            .collect(),
    };
    let (left, right) = super::split_homogeneous_bezier_span(&span, 3.0).unwrap();
    let (expected_left, expected_right) = split_keeping_levels(&span.controls, 0.25);
    assert_eq!(left.domain, [2.0, 3.0]);
    assert_eq!(right.domain, [3.0, 6.0]);
    assert_eq!(left.controls, expected_left);
    assert_eq!(right.controls, expected_right);
}

/// A clamped polynomial rail along `y` of `degree` with the spans that end
/// at each of `boundaries`.
fn ruled_rail(degree: u32, boundaries: &[f64], y: f64) -> NurbsCurve {
    let degree_index = cadmpeg_core::decode::index_from_u32(degree);
    let last = *boundaries.last().unwrap();
    let mut knots = vec![0.0; degree_index + 1];
    knots.extend(&boundaries[..boundaries.len() - 1]);
    knots.extend(vec![last; degree_index + 1]);
    let count = knots.len() - degree_index - 1;
    let points = (0..count)
        .map(|index| {
            let x = f64::from(u32::try_from(index).unwrap());
            Point3::new(x, y, f64::from(u32::try_from(index % 3).unwrap()))
        })
        .collect();
    NurbsCurve::from_lanes(degree, knots, points, None, false).unwrap()
}

#[test]
fn ruled_carrier_of_long_interleaved_rails_partitions_by_search() {
    let spans = 1_u32 << 14;
    let first_boundaries: Vec<f64> = (1..=spans).map(f64::from).collect();
    let mut second_boundaries: Vec<f64> = (1..spans).map(|knot| f64::from(knot) - 0.5).collect();
    second_boundaries.push(f64::from(spans));
    let first = ruled_rail(1, &first_boundaries, 0.0);
    let second = ruled_rail(2, &second_boundaries, 1.0);

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let surface = super::ruled_surface_carrier(&first, &second, &ctx)
        .expect("ruled lanes pair")
        .expect("partition-aligned ruled carrier");
    let aligned = 2 * cadmpeg_core::decode::index_from_u32(spans) - 1;
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 1));
    assert_eq!(surface.u_count(), 3 * aligned + 1);
}

#[test]
fn ruled_rails_over_the_blend_limit_are_skipped_with_a_loss() {
    use crate::test_support::test_curves_and_surfaces::planar_nurbs_parameters;

    // 129 + 129 - 1 aligned spans of degree 255 + 256 need 257 * 512² blends,
    // over 2^26.
    let rail = |label: &str, degree: u32, y: f64| OwnedTestEntity {
        entity_type: 126,
        form: 0,
        label: label.into(),
        status: "00010000",
        parameters: planar_nurbs_parameters(degree, 129, false, |index| {
            [f64::from(index) / f64::from(degree), y]
        }),
    };
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[
                rail("RAIL1", 255, 0.0),
                rail("RAIL2", 256, 1.0),
                OwnedTestEntity {
                    entity_type: 118,
                    form: 1,
                    label: "RULED".into(),
                    status: "00000000",
                    parameters: "118,1,3,0,0;".into(),
                },
            ])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(!result
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "iges:model:surface#D5"));
    assert!(
        result.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss.message.contains("MAX_BEZIER_BLENDS")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn homogeneous_ruled_carrier_splits_mismatched_knot_partitions() {
    let first = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("valid first rail");
    let second = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        Some(vec![1.0, 0.5]),
        false,
    )
    .expect("valid second rail");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let surface = super::ruled_surface_carrier(&first, &second, &ctx)
        .expect("ruled lanes pair")
        .expect("partition-aligned rational ruled carrier");
    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (5, 2));
    assert_eq!(
        surface.u_knots().as_slice(),
        [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]
    );
    for (u, v) in [(0.25, 0.4), (0.75, 0.6)] {
        let first_point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &first,
            u,
        )
        .expect("first rail point");
        let second_point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &second,
            u,
        )
        .expect("second rail point");
        let expected = Point3::new(
            (1.0 - v) * first_point.x + v * second_point.x,
            (1.0 - v) * first_point.y + v * second_point.y,
            (1.0 - v) * first_point.z + v * second_point.z,
        );
        let actual = cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            u,
            v,
        )
        .expect("ruled surface point");
        assert!(actual.distance(expected) <= EPS_RATIONAL_RULED);
    }
}

#[test]
fn decode_projects_rational_circular_arc_length_ruled_surface() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(circular_ruled_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact circular ruled cache");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert!(surface.weights().is_some());
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::GeometryNotProjected.kind()
            && loss.message.contains("entity type 118")
    }));
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_retains_both_ruled_surface_developability_values_in_native_parameters() {
    for developable_flag in [0, 1] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(ruled_surface_file_with_developable_flag(developable_flag)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let entity = result.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
            .iter()
            .find(|entity| entity.id() == "iges:entity:directory#5")
            .unwrap();
        assert_eq!(
            crate::test_support::native_parameters(&result, entity)[4]["value"]["value"],
            developable_flag
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::RuledDevelopabilityNotTransferred.kind()));
    }
}

#[test]
fn decode_projects_composite_ruled_and_tabulated_carriers() {
    let ruled = IgesCodec
        .decode(
            &mut Cursor::new(composite_ruled_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(ruled.ir().geometry.procedural_surfaces.len(), 1);
    assert!(ruled
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::RuledDevelopabilityNotTransferred.kind()));
    assert!(cadmpeg_ir::validate_neutral(ruled.ir())
        .expect("validate the neutral model")
        .is_ok());

    let tabulated = IgesCodec
        .decode(
            &mut Cursor::new(composite_tabulated_cylinder_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(tabulated.ir().geometry.procedural_surfaces.len(), 1);
    assert!(
        tabulated.report().losses.is_empty(),
        "{:#?}",
        tabulated.report().losses
    );
    assert!(cadmpeg_ir::validate_neutral(tabulated.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn decode_solves_a_surface_of_revolution_as_rational_quadratic_spans() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(surface_of_revolution_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact rational revolution cache");
    };
    assert_eq!(surface.v_degree(), 2);
    assert_eq!(surface.pole_weights().unwrap().len(), 6);
    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        0.5,
        std::f64::consts::FRAC_PI_4,
    )
    .unwrap();
    let expected = 0.5_f64.sqrt();
    assert!((point.x - expected).abs() < 1.0e-12);
    assert!((point.y - expected).abs() < 1.0e-12);
    assert!((point.z - 1.0).abs() < 1.0e-12);
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_solves_a_surface_of_revolution_from_an_ellipse_carrier() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(ellipse_surface_of_revolution_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact rational ellipse revolution cache");
    };
    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_4,
    )
    .expect("ellipse revolution evaluates");
    assert!((point.x - 0.5).abs() < 1.0e-12);
    assert!((point.y - 1.5).abs() < 1.0e-12);
    assert!(point.z.abs() < 1.0e-12);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_solves_a_surface_of_revolution_from_a_line_with_roundoff_endpoints() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(line_surface_of_revolution_file()),
            &DecodeOptions::default(),
        )
        .expect("line revolution fixture decodes");
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .expect("line revolution surface");
    let cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } = &surface.geometry
    else {
        panic!("expected an exact construction-backed revolution");
    };
    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
        .expect("line revolution construction");
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
        definition_payload_0,
    ) = procedural.definition()
    else {
        panic!("expected an exact revolution definition");
    };
    let directrix = definition_payload_0.directrix();
    let Some(parameter_interval) = &definition_payload_0
        .parameter_interval()
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        panic!("expected an exact revolution definition");
    };
    assert_eq!(directrix.as_str(), "iges:model:curve#D3");
    assert!(matches!(
        result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *directrix)
            .expect("line generatrix")
            .geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));
    assert_eq!(*parameter_interval, [0.0, 1.0]);
    assert_eq!(
        procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        Some([Some(0.0), Some(6.606_051_667_958_6), None, None])
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::GeometryNotProjected.kind()),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_uses_recovered_global_resolution_for_line_revolution_admission() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,2e-06.,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(line_surface_of_revolution_file_with_global(global)),
            &DecodeOptions::default(),
        )
        .expect("line revolution with recoverable Global syntax decodes");

    assert_eq!(result.ir().tolerances.linear.get(), 2e-6);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::GlobalNumericSyntaxRecovered.kind())
            .count(),
        1
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::GeometryNotProjected.kind()),
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
}

#[test]
fn decode_solves_a_surface_of_revolution_from_an_exact_hyperbola_carrier() {
    const EPS_REVOLUTION_POINT: f64 = 1.0e-12;

    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let fixtures = [
        ("5.3", hyperbola_surface_of_revolution_file()),
        (
            "4.0",
            hyperbola_surface_of_revolution_file_with_global(global_v4),
        ),
        (
            "5.0",
            hyperbola_surface_of_revolution_file_with_global(global_v5),
        ),
    ];
    for (version, bytes) in fixtures {
        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert_eq!(
            result.report().dialects().unwrap().primary().declared()["effective_version"],
            version
        );

        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
            .expect("hyperbola revolution surface");
        let cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } =
            &surface.geometry
        else {
            panic!("expected a construction-backed revolution surface");
        };
        let procedural = result
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| procedural.id == *construction)
            .expect("hyperbola revolution construction");
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
            definition_payload_0,
        ) = procedural.definition()
        else {
            panic!("expected an exact revolution definition");
        };
        let directrix = definition_payload_0.directrix();
        let Some(parameter_interval) = &definition_payload_0
            .parameter_interval()
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        else {
            panic!("expected an exact revolution definition");
        };
        let angular_interval = definition_payload_0.angular_interval().endpoints();
        assert_eq!(directrix.as_str(), "iges:model:curve#D3");
        assert_eq!(angular_interval, [0.0, std::f64::consts::FRAC_PI_2]);
        let directrix_geometry = &result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *directrix)
            .expect("hyperbola directrix")
            .geometry;
        assert!(matches!(
            directrix_geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_))
        ));
        let parameter = parameter_interval[0].midpoint(parameter_interval[1]);
        let source_point = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            directrix_geometry,
            parameter,
        )
        .expect("hyperbola directrix evaluates");
        let index = cadmpeg_ir::index::ModelIndex::build(result.ir());
        let quarter_turn = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            &surface.id,
            parameter,
            std::f64::consts::FRAC_PI_2,
        )
        .expect("hyperbola revolution evaluates");
        let expected = Point3::new(-source_point.y, source_point.x, source_point.z);
        assert!(quarter_turn.distance(expected) < EPS_REVOLUTION_POINT);
        assert!(
            result
                .report()
                .losses
                .iter()
                .all(|loss| loss.code != IgesLossCode::GeometryNotProjected.kind()),
            "{:#?}",
            result.report().losses
        );
        let validation =
            cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

#[test]
fn decode_projects_a_trimmed_revolution_at_an_intermediate_native_angle() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(trimmed_surface_of_revolution_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(
        result
            .ir()
            .geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == "iges:model:face#D13"),
        "losses={:#?}",
        result.report().losses
    );
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D5")
        .expect("trimmed revolution support");
    assert!(matches!(
        surface.geometry.solved_cache(),
        Some(SolvedSurfaceGeometry::Nurbs(_))
    ));
    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| {
            result
                .ir()
                .geometry
                .procedural_surface_owner(&procedural.id)
                == Some(&surface.id)
        })
        .expect("trimmed revolution construction");
    assert_eq!(
        procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        Some([Some(0.0), Some(2.0), None, None])
    );
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
        definition_payload_0,
    ) = procedural.definition()
    else {
        panic!("expected bounded trimmed revolution");
    };
    let Some(parameter_interval) = &definition_payload_0
        .parameter_interval()
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        panic!("expected bounded trimmed revolution");
    };
    assert_eq!(*parameter_interval, [0.0, 1.0]);
    assert!(
        matches!(
            result.report().losses.as_slice(),
            [loss] if loss.code == IgesLossCode::BoundaryWindingUnresolved.kind()
        ),
        "a boundary with no closed parameter-space image keeps its source traversal with one loss"
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_places_a_surface_of_revolution_and_its_procedural_carriers_once() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(placed_surface_of_revolution_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected an exact rational revolution cache");
    };
    assert_eq!(surface.poles().first().copied().unwrap().x, 11.0);
    let procedural = &result.ir().geometry.procedural_surfaces[0];
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
        definition_payload,
    ) = procedural.definition()
    else {
        panic!("expected a revolution definition");
    };
    let directrix = definition_payload.directrix();
    let axis_origin = definition_payload.axis_origin();
    assert_eq!(axis_origin.x, 10.0);
    assert_eq!(directrix.as_str(), "iges:model:curve#D7-placed-generatrix");
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

mod projection;

mod implicit_planes;

mod tabulated;

#[test]
fn ruled_developability_claim_does_not_hide_readable_rails() {
    for claim in ["2", "", "3Hbad", "1E999", "bad"] {
        let bytes = owned_test_file(&[
            OwnedTestEntity {
                entity_type: 110,
                form: 0,
                label: "FIRST".into(),
                status: "00000000",
                parameters: "110,0,0,0,1,0,0;".into(),
            },
            OwnedTestEntity {
                entity_type: 110,
                form: 0,
                label: "SECOND".into(),
                status: "00000000",
                parameters: "110,0,1,0,1,1,0;".into(),
            },
            OwnedTestEntity {
                entity_type: 118,
                form: 0,
                label: "RULED".into(),
                status: "00000000",
                parameters: format!("118,1,3,0,{claim};"),
            },
        ]);
        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert_eq!(result.ir().geometry.surfaces.len(), 1, "claim {claim}");
        let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
            result.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("exact ruled cache")
        };
        assert_eq!(
            cadmpeg_ir::eval::decode::nurbs_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                surface,
                0.25,
                0.75
            )
            .map(FinitePoint3::get),
            Ok(Point3::new(0.25, 0.75, 0.0))
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::RuledDevelopabilityRecovered.kind()));
    }
}

#[test]
fn type122_projection_keeps_rational_directrix_weights() {
    let bytes = owned_test_file(&[
        OwnedTestEntity {
            entity_type: 126,
            form: 0,
            label: "RATIONAL".into(),
            status: "00000000",
            parameters: "126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,2,0,0,0,1,0,0,1;".into(),
        },
        OwnedTestEntity {
            entity_type: 122,
            form: 0,
            label: "TABULATE".into(),
            status: "00000000",
            parameters: "122,1,0,0,2;".into(),
        },
    ]);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert!(result.ir().geometry.surfaces.iter().any(|surface| matches!(
        &surface.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ..
        } if nurbs.weights().is_some()
    )));
}

#[test]
fn a_directrix_pointer_to_no_directory_entry_is_unreadable() {
    // The Directory section is read in full and holds no D9, so the pointer
    // breaks the format.
    let bytes = owned_test_file(&[OwnedTestEntity {
        entity_type: 122,
        form: 0,
        label: "TABULATE".into(),
        status: "00000000",
        parameters: "122,9,0,0,2;".into(),
    }]);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
                && loss.message.contains("directrix entity is missing")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_projects_an_exact_placed_hyperbola_revolution() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(
                crate::test_support::test_surface_fixtures::placed_hyperbola_surface_of_revolution_file(),
            ),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(!result.ir().geometry.surfaces.is_empty());
}

#[test]
fn a_nonfinite_placed_carrier_gives_up_undecoded_and_a_pinned_decode_accepts_it() {
    for bytes in [
        crate::test_support::test_tabulated_surfaces::placed_tabulated_nurbs_overflow_file(),
        crate::test_support::test_surface_fixtures::placed_overflow_surface_of_revolution_file(),
    ] {
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.clone()),
                &crate::test_support::strict_options(),
            )
            .unwrap();
        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let losses = &result.report().losses;
        assert!(
            losses.iter().any(|loss| {
                loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                    && loss.message.contains("non-finite")
            }),
            "{losses:#?}"
        );
        assert!(
            !losses.iter().any(|loss| {
                loss.code == IgesLossCode::GeometryNotProjected.kind()
                    && loss.message.contains("non-finite")
            }),
            "{losses:#?}"
        );
    }
}

#[test]
fn reversed_ruled_rail_with_nonfinite_knots_reports_a_transform_loss() {
    let bytes = owned_test_file(&[
        OwnedTestEntity {
            entity_type: 110,
            form: 0,
            label: "RAIL1".into(),
            status: "00010000",
            parameters: "110,0,0,0,1,0,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 126,
            form: 0,
            label: "RAIL2".into(),
            status: "00010000",
            parameters:
                "126,1,1,1,0,1,0,8D307,8D307,1D308,1D308,1,1,0,1,0,1,1,0,8D307,1D308,0,0,1;".into(),
        },
        OwnedTestEntity {
            entity_type: 118,
            form: 1,
            label: "RULED".into(),
            status: "00000000",
            parameters: "118,1,3,1,1;".into(),
        },
    ]);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                && loss
                    .message
                    .contains("reversed second rail knots are non-finite")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn homogeneous_ruled_carrier_aligns_relative_parameter_partitions() {
    let first = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("valid first rail");
    let second = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
        vec![
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(2.0, 1.0, 0.0),
        ],
        Some(vec![1.0, 0.5, 1.0]),
        false,
    )
    .expect("valid second rail");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let surface = super::ruled_surface_carrier(&first, &second, &ctx)
        .expect("ruled lanes pair")
        .expect("relative-parameter rational ruled carrier");
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (4, 2));
    for (u, v) in [(0.2, 0.25), (0.6, 0.75), (0.9, 0.5)] {
        let first_point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &first,
            u,
        )
        .expect("first rail point");
        let second_point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &second,
            2.0 * u,
        )
        .expect("second rail point");
        let expected = Point3::new(
            (1.0 - v) * first_point.x + v * second_point.x,
            (1.0 - v) * first_point.y + v * second_point.y,
            (1.0 - v) * first_point.z + v * second_point.z,
        );
        let actual = cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            u,
            v,
        )
        .expect("ruled surface point");
        assert!(actual.distance(expected) <= EPS_RATIONAL_RULED);
    }
}

#[test]
fn type128_parallel_staging_matches_serial_and_refuses_deterministically() {
    use cadmpeg_core::decode::ResourceDimension;

    let mut entities = Vec::with_capacity(70);
    for i in 0..70 {
        let z = f64::from(i);
        entities.push(OwnedTestEntity {
            entity_type: 128,
            form: 0,
            label: format!("S{i}"),
            status: "00000000",
            parameters: format!(
                "128,1,1,1,1,0,0,1,0,0,0.0,0.0,1.0,1.0,0.0,0.0,1.0,1.0,1.0,1.0,1.0,1.0,\
                 0.0,0.0,{z},1.0,0.0,{z},0.0,1.0,{z},1.0,1.0,{z},0.0,1.0,0.0,1.0;"
            ),
        });
    }
    let bytes = owned_test_file(&entities);
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.surfaces.len(), 70);
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 70);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );

    // Directory parse charges 70 entities; each Type 128 surface charges 2 entities.
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 70 + 25 * 2 + 1;
    let err = IgesCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "iges_geometry_surfaces"
                    && limit.additional == 1
        ),
        "{err:?}"
    );
}
