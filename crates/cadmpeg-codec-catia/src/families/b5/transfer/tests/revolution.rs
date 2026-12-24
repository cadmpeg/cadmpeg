// SPDX-License-Identifier: Apache-2.0
//! Surfaces of revolution and the curves on them.

use super::super::super::graph::{
    B5Face, B5Graph, B5IncidenceLane, B5LogicalVertex, B5Loop, B5ParameterIncidence, B5Pcurve,
    B5PcurveParameterization, B5Profile, B5Surface,
};
use super::super::surfaces::{profile_nurbs, revolution_surface};
use crate::families::b5::graph::vertex_refs::B5VertexRef;
use crate::families::b5::tests::{test_loop_members, test_loop_metadata};
use crate::families::b5::transfer::{
    build_plan, resolved_surface_carrier_in_graph, ResolvedPcurveSurface,
};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::math::Point3;
use std::collections::BTreeMap;

#[test]
fn revolution_cache_preserves_native_profile_and_arc_length_chart() {
    let profile = B5Profile::Line {
        point: crate::test_support::test_b5::point([2.0, 0.0, 0.0]),
        direction: crate::test_support::test_b5::exact_unit([0.0, 0.0, 1.0]),
        parameter_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let (surface, plan) = revolution_surface(
        profile_nurbs(
            &profile,
            [-1.0, 1.0],
            &"test record",
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .map(|curve| (curve, None)),
        (
            crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
            crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
        ),
        crate::test_support::test_b5::positive(2.0),
        [[-1.0, 1.0], [0.0, 2.0 * std::f64::consts::PI]],
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("exact revolution cache");
    assert_eq!(plan.parameter_interval, [-1.0, 1.0]);
    assert_eq!(plan.turn.range(), [0.0, std::f64::consts::PI]);
    assert_eq!(plan.turn.domain(), [0.0, 2.0 * std::f64::consts::PI]);
    let evaluated = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        0.5,
        std::f64::consts::PI,
    )
    .expect("surface point");
    assert!(evaluated.x.abs() < 1.0e-12);
    assert!((evaluated.y - 2.0).abs() < 1.0e-12);
    assert!((evaluated.z - 0.5).abs() < 1.0e-12);
    for (profile_range, admitted) in [([-0.5, 1.0], true), ([-1.5, 1.0], false)] {
        assert_eq!(
            profile_nurbs(
                &profile,
                profile_range,
                &"test record",
                &mut crate::nurbs::LaneRefusals::new(),
            )
            .is_some(),
            admitted,
            "profile range {profile_range:?}"
        );
    }
}

#[test]
fn a_conic_profile_revolves_with_its_native_parameter_at_the_range_ends() {
    let vector = |x, z| {
        cadmpeg_ir::units::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, 0.0, z))
            .expect("finite")
    };
    let half_turn = 2.0 * std::f64::consts::PI;
    let profile = B5Profile::Conic {
        center: crate::test_support::test_b5::point([10.0, 0.0, 0.0]),
        directions: [vector(1.5, 0.0), vector(0.0, 0.5)],
        scale: crate::test_support::test_b5::positive(2.0),
        parameter_range: crate::test_support::test_b5::increasing([0.0, half_turn]),
    };
    let (surface, _) = revolution_surface(
        profile_nurbs(
            &profile,
            [0.0, 0.5 * half_turn],
            &"test record",
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .map(|curve| (curve, None)),
        (
            crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
            crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
        ),
        crate::test_support::test_b5::positive(1.0),
        [[0.0, 0.5 * half_turn], [0.0, std::f64::consts::PI]],
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("exact revolution cache");
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface));
    for (parameter, [x, z]) in [(0.0, [13.0, 0.0]), (0.5 * half_turn, [10.0, 1.0])] {
        let point = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface,
            parameter,
            0.0,
        )
        .expect("surface point");
        assert!((point.x - x).abs() < 1.0e-12);
        assert!(point.y.abs() < 1.0e-12);
        assert!((point.z - z).abs() < 1.0e-12);
    }
}

#[test]
fn revolution_isocurve_keeps_its_native_trim_range() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("build the decode context");
    let angular_range = [0.0, std::f64::consts::TAU];
    let graph = B5Graph {
        complete: true,
        faces: vec![B5Face {
            object_id: 1,
            surface: 10,
            loops: vec![2],
            terminal_control: None,
        }],
        face_records: BTreeMap::new(),
        loops: BTreeMap::from([(
            2,
            B5Loop {
                object_id: 2,
                members: test_loop_members(&[20], &[30]),
                metadata: test_loop_metadata(),
                surface: 10,
            },
        )]),
        pcurves: BTreeMap::from([(
            20,
            B5Pcurve {
                object_id: 20,
                surface: 10,
                degree: 1,
                distinct_knots: crate::test_support::test_b5::finite_lane(&angular_range),
                multiplicities: vec![2, 2],
                control_points: vec![
                    crate::test_support::test_b5::finite_vector([0.5, angular_range[0]]),
                    crate::test_support::test_b5::finite_vector([0.5, angular_range[1]]),
                ],
                weights: None,
                parameter_range: None,
                parameterization: B5PcurveParameterization::Native,
                class_21_suffix_scalar: None,
                lifted_endpoints: None,
            },
        )]),
        opaque_pcurves: BTreeMap::new(),
        implicit_pcurves: BTreeMap::new(),
        surfaces: BTreeMap::from([(
            10,
            B5Surface::Revolution {
                profile_curve: 110,
                axis_origin: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
                axis_direction: crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
                profile_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
                angular_range: crate::test_support::test_b5::increasing(angular_range),
                angular_scale: crate::test_support::test_b5::positive(1.0),
            },
        )]),
        surface_aliases: BTreeMap::new(),
        placed_surfaces: std::collections::BTreeSet::new(),
        chart_senses: BTreeMap::new(),
        offset_surfaces: BTreeMap::new(),
        extrusion_surfaces: BTreeMap::new(),
        revolution_profiles: BTreeMap::new(),
        supported_surfaces: BTreeMap::new(),
        parameter_incidences: BTreeMap::from([
            (
                40,
                B5ParameterIncidence {
                    object_id: 40,
                    lanes: vec![B5IncidenceLane {
                        curve: 20,
                        parameter: crate::test_support::test_b5::finite(angular_range[0]),
                        control: 0,
                    }],
                },
            ),
            (
                41,
                B5ParameterIncidence {
                    object_id: 41,
                    lanes: vec![B5IncidenceLane {
                        curve: 20,
                        parameter: crate::test_support::test_b5::finite(angular_range[1]),
                        control: 0,
                    }],
                },
            ),
        ]),
        edges: BTreeMap::new(),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            Vec::new(),
            vec![B5LogicalVertex {
                object_id: 50,
                point: crate::test_support::test_b5::point([2.0, 0.0, 0.5]),
            }],
            BTreeMap::from([(30, [B5VertexRef::Logical(0), B5VertexRef::Logical(0)])]),
        )
        .expect("valid vertex bindings"),
        edge_parameter_incidences: BTreeMap::from([(30, [40, 41])]),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::from([(
            110,
            B5Profile::Line {
                point: crate::test_support::test_b5::point([2.0, 0.0, 0.0]),
                direction: crate::test_support::test_b5::exact_unit([0.0, 0.0, 1.0]),
                parameter_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
            },
        )]),
    };
    assert!(matches!(
        crate::test_support::with_service_context(|ctx| resolved_surface_carrier_in_graph(
            ctx,
            &graph,
            10,
            &mut crate::nurbs::LaneRefusals::new()
        ))
        .expect("compute the resolved surface carrier in graph"),
        Some((
            ResolvedPcurveSurface::Geometry(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                _
            ))),
            _
        ))
    ));
    let plan = build_plan(
        &ctx,
        &graph,
        &UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
            .expect("identity grammar"),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("build the topology transfer plan")
    .expect("closed revolution graph");
    let curve = plan.edge_curve_plan.get(&30).expect("revolution isocurve");
    assert_eq!(curve.parameter_range, Some(angular_range));
    assert!(matches!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
    ));
}

#[test]
fn a_revolution_boundary_inside_a_span_keeps_its_native_angle() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("build the decode context");
    let (radius, height) = (100.0, 0.5);
    let (angular_scale, turn) = (radius, radius * std::f64::consts::TAU);
    let split = radius * std::f64::consts::FRAC_PI_8;
    let rim = |v: f64| {
        let (sin, cos) = (v / angular_scale).sin_cos();
        [radius * cos, radius * sin, height]
    };
    let pcurve = |object_id, ends: [f64; 2]| B5Pcurve {
        object_id,
        surface: 10,
        degree: 1,
        distinct_knots: crate::test_support::test_b5::finite_lane(&ends),
        multiplicities: vec![2, 2],
        control_points: ends
            .map(|v| crate::test_support::test_b5::finite_vector([height, v]))
            .to_vec(),
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Native,
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    };
    let incidence = |object_id, curve, parameter| {
        (
            object_id,
            B5ParameterIncidence {
                object_id,
                lanes: vec![B5IncidenceLane {
                    curve,
                    parameter: crate::test_support::test_b5::finite(parameter),
                    control: 0,
                }],
            },
        )
    };
    let ranges = [(20, 30, [0.0, split]), (21, 31, [split, turn])];
    let graph = B5Graph {
        complete: true,
        faces: vec![B5Face {
            object_id: 1,
            surface: 10,
            loops: vec![2],
            terminal_control: None,
        }],
        face_records: BTreeMap::new(),
        loops: BTreeMap::from([(
            2,
            B5Loop {
                object_id: 2,
                members: test_loop_members(&[20, 21], &[30, 31]),
                metadata: test_loop_metadata(),
                surface: 10,
            },
        )]),
        pcurves: ranges
            .iter()
            .map(|(curve, _, ends)| (*curve, pcurve(*curve, *ends)))
            .collect(),
        opaque_pcurves: BTreeMap::new(),
        implicit_pcurves: BTreeMap::new(),
        surfaces: BTreeMap::from([(
            10,
            B5Surface::Revolution {
                profile_curve: 110,
                axis_origin: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
                axis_direction: crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
                profile_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
                angular_range: crate::test_support::test_b5::increasing([0.0, turn]),
                angular_scale: crate::test_support::test_b5::positive(angular_scale),
            },
        )]),
        surface_aliases: BTreeMap::new(),
        placed_surfaces: std::collections::BTreeSet::new(),
        chart_senses: BTreeMap::new(),
        offset_surfaces: BTreeMap::new(),
        extrusion_surfaces: BTreeMap::new(),
        revolution_profiles: BTreeMap::new(),
        supported_surfaces: BTreeMap::new(),
        parameter_incidences: BTreeMap::from([
            incidence(40, 20, 0.0),
            incidence(41, 20, split),
            incidence(42, 21, split),
            incidence(43, 21, turn),
        ]),
        edges: BTreeMap::new(),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            Vec::new(),
            [(50, 0.0), (51, split)]
                .map(|(object_id, v)| B5LogicalVertex {
                    object_id,
                    point: crate::test_support::test_b5::point(rim(v)),
                })
                .to_vec(),
            BTreeMap::from([
                (30, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)]),
                (31, [B5VertexRef::Logical(1), B5VertexRef::Logical(0)]),
            ]),
        )
        .expect("valid vertex bindings"),
        edge_parameter_incidences: BTreeMap::from([(30, [40, 41]), (31, [42, 43])]),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::from([(
            110,
            B5Profile::Line {
                point: crate::test_support::test_b5::point([radius, 0.0, 0.0]),
                direction: crate::test_support::test_b5::exact_unit([0.0, 0.0, 1.0]),
                parameter_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
            },
        )]),
    };
    let plan = build_plan(
        &ctx,
        &graph,
        &UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
            .expect("identity grammar"),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("build the topology transfer plan")
    .expect("closed revolution graph");
    let distance = |actual: Point3, v: f64| actual.vector_from(Point3::from(rim(v))).norm();
    for (curve, edge, ends) in ranges {
        let edge = &plan.edge_curve_plan[&edge];
        for (parameter, v) in edge
            .parameter_range
            .expect("bounded edge")
            .into_iter()
            .zip(ends)
        {
            let point = cadmpeg_ir::eval::decode::curve_point(&ctx, &edge.geometry, parameter)
                .expect("edge point");
            assert!(distance(point.get(), v) < 1.0e-9, "edge end at {v}");
        }
        let (geometry, _, range) = &plan.pcurve_plan[&curve];
        for fraction in [0.0, 0.1, 0.37, 0.5, 0.82, 1.0] {
            let at = |[start, end]: [f64; 2]| start + fraction * (end - start);
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                &ctx,
                geometry,
                at(range.map(cadmpeg_ir::scalar::FiniteReal::get)),
            )
            .expect("pcurve point");
            // The construction states the coordinates of the source.
            assert!((uv.u - height).abs() < 1.0e-9, "pcurve at {fraction}");
            assert!((uv.v - at(ends)).abs() < 1.0e-9, "pcurve at {fraction}");
        }
    }
}
