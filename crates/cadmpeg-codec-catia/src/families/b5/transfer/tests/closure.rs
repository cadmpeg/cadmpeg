// SPDX-License-Identifier: Apache-2.0

use super::super::super::graph::{
    B5Face, B5Graph, B5IncidenceLane, B5LogicalVertex, B5Loop, B5OpaquePcurve,
    B5ParameterIncidence, B5Pcurve, B5PcurveParameterization, B5SphereGreatCirclePcurve, B5Surface,
};
use super::super::surfaces::{rational_arc, revolve_nurbs};
use crate::families::b5::graph::vertex_refs::B5VertexRef;
use crate::families::b5::tests::{test_loop_members, test_loop_metadata};
use crate::families::b5::transfer::transfer;
use crate::test_support::test_geometry::assert_pcurve_uses_follow_their_coedges;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::BTreeMap;

fn walk_along_one_pcurve() -> B5Graph {
    let mut graph = B5Graph {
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
                members: test_loop_members(&[20, 20, 20], &[30, 31, 32]),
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
                distinct_knots: crate::test_support::test_b5::finite_lane(&[0.0, 1.0]),
                multiplicities: vec![2, 2],
                control_points: vec![
                    crate::test_support::test_b5::finite_vector([0.0, 0.0]),
                    crate::test_support::test_b5::finite_vector([1.0, 0.0]),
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
            B5Surface::Plane {
                origin: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
                frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
                u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
                v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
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
                        parameter: crate::test_support::test_b5::finite(0.0),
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
                        parameter: crate::test_support::test_b5::finite(0.5),
                        control: 0,
                    }],
                },
            ),
            (
                42,
                B5ParameterIncidence {
                    object_id: 42,
                    lanes: vec![B5IncidenceLane {
                        curve: 20,
                        parameter: crate::test_support::test_b5::finite(1.0),
                        control: 0,
                    }],
                },
            ),
        ]),
        edges: BTreeMap::new(),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            Vec::new(),
            vec![
                B5LogicalVertex {
                    object_id: 50,
                    point: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
                },
                B5LogicalVertex {
                    object_id: 51,
                    point: crate::test_support::test_b5::point([0.5, 0.0, 0.0]),
                },
                B5LogicalVertex {
                    object_id: 52,
                    point: crate::test_support::test_b5::point([1.0, 0.0, 0.0]),
                },
            ],
            BTreeMap::from([
                (30, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)]),
                (31, [B5VertexRef::Logical(1), B5VertexRef::Logical(2)]),
                (32, [B5VertexRef::Logical(2), B5VertexRef::Logical(0)]),
            ]),
        )
        .expect("valid vertex bindings"),
        edge_parameter_incidences: BTreeMap::from([(30, [40, 41]), (31, [41, 42]), (32, [42, 40])]),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    graph.loops.get_mut(&2).expect("required loop").members[2].controls[2] = -1;
    graph
}

fn transferred(graph: &B5Graph) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut ir = CadIr::empty();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        assert!(transfer(
            &mut ir,
            &mut AnnotationBuilder::new(),
            graph,
            &UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
                .expect("identity grammar"),
            &mut refusal,
            &mut admission,
        )
        .expect("transfer the B5 topology"));
    });
    (ir, refusal.take_notes())
}

#[test]
fn a_pcurve_without_a_span_loses_only_its_own_use() {
    let mut graph = walk_along_one_pcurve();
    let mut unspanned = graph.pcurves[&20].clone();
    unspanned.object_id = 21;
    unspanned.parameter_range = Some(crate::test_support::test_b5::finite_pair([
        1.0 + 1.0e-12,
        1.0 + 2.0e-12,
    ]));
    graph.pcurves.insert(21, unspanned);
    graph.loops.get_mut(&2).expect("required loop").members[1].pcurve = 21;

    let (ir, notes) = transferred(&graph);
    assert_eq!(
        ir.geometry
            .coedges
            .iter()
            .map(|coedge| coedge.pcurves.len())
            .collect::<Vec<_>>(),
        [1, 0, 1]
    );
    assert_eq!(
        assert_pcurve_uses_follow_their_coedges(&ir.geometry, 1.0e-9),
        2
    );
    let [note] = notes.as_slice() else {
        panic!("one loss note: {notes:?}");
    };
    assert_eq!(
        note.code.local_code(),
        "geometry.pcurve-source-use-untransferred"
    );
    assert!(note.message.contains("object id: 21."));
}

#[test]
fn exact_revolution_builders_reject_unbounded_subdivision_counts() {
    assert!(rational_arc(
        [0.0; 3],
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        1.0e-300,
        [0.0, 1.0],
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_none());
    let profile = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0)],
        None,
        false,
    )
    .expect("valid revolution profile");
    let axis = (Point3::new(0.0, 0.0, 0.0), UnitVector3::Z_AXIS);
    let quarters = |count: f64| {
        crate::nurbs::bounded_arc([0.0, count * std::f64::consts::FRAC_PI_2], [0.0, 1.0])
    };
    assert!(crate::nurbs::bounded_arc([0.0, 1.0e300], [0.0, 1.0]).is_none());
    let turn = quarters(4096.0).expect("a turn of the most spans");
    assert!(revolve_nurbs(
        &profile,
        axis,
        turn,
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_some());
    let mut wide_knots = vec![0.0; 123];
    wide_knots.extend([1.0, 1.0]);
    let wide_profile = NurbsCurve::from_lanes(
        1,
        wide_knots,
        vec![Point3::new(1.0, 0.0, 0.0); 123],
        None,
        false,
    )
    .expect("valid wide revolution profile");
    assert!(revolve_nurbs(
        &wide_profile,
        axis,
        turn,
        &"test record",
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_none());
}

#[test]
fn reversed_principal_sphere_great_circle_passes_neutral_validation() {
    let chart_scale = 8.0;
    let radius = 5.0;
    let sphere = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(radius),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        latitude_range: crate::test_support::test_b5::increasing([
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        ]),
        construction_radius: crate::test_support::test_b5::positive_length(chart_scale),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    let make_pcurve = |object_id, bounds, shift, direction| B5OpaquePcurve {
        object_id,
        surface: 2,
        class: 0x1d,
        payload: Vec::new(),
        sphere_great_circle: Some(B5SphereGreatCirclePcurve {
            u_bounds: crate::test_support::test_b5::increasing(bounds),
            v_bounds: crate::test_support::test_b5::finite_pair([
                0.0,
                std::f64::consts::TAU * chart_scale,
            ]),
            chart_shift: crate::test_support::test_b5::finite(shift),
            direction: crate::test_support::test_b5::finite(direction),
            chart_scale: crate::test_support::test_b5::positive(chart_scale),
            slope: crate::test_support::test_b5::finite(0.0),
            phase: crate::test_support::test_b5::finite(0.0),
            reflected: None,
        }),
    };
    let mut members = test_loop_members(&[4, 8, 9], &[5, 6, 7]);
    members[0].controls[2] = -1;
    members[2].controls[2] = -1;
    let point_at = |angle: f64| {
        crate::test_support::test_b5::point([radius * angle.cos(), radius * angle.sin(), 0.0])
    };
    let graph = B5Graph {
        complete: true,
        faces: vec![B5Face {
            object_id: 1,
            surface: 2,
            loops: vec![3],
            terminal_control: None,
        }],
        face_records: BTreeMap::new(),
        loops: BTreeMap::from([(
            3,
            B5Loop {
                object_id: 3,
                members,
                metadata: test_loop_metadata(),
                surface: 2,
            },
        )]),
        pcurves: BTreeMap::new(),
        opaque_pcurves: BTreeMap::from([
            (4, make_pcurve(4, [8.0, 16.0], 24.0, -1.0)),
            (8, make_pcurve(8, [16.0, 24.0], 0.0, 1.0)),
            (9, make_pcurve(9, [8.0, 24.0], 0.0, 1.0)),
        ]),
        implicit_pcurves: BTreeMap::new(),
        surfaces: BTreeMap::from([(2, sphere)]),
        surface_aliases: BTreeMap::new(),
        placed_surfaces: std::collections::BTreeSet::new(),
        chart_senses: BTreeMap::new(),
        offset_surfaces: BTreeMap::new(),
        extrusion_surfaces: BTreeMap::new(),
        revolution_profiles: BTreeMap::new(),
        supported_surfaces: BTreeMap::new(),
        parameter_incidences: BTreeMap::new(),
        edges: BTreeMap::new(),
        vertex_incidence_links: BTreeMap::new(),
        vertices: crate::families::b5::graph::vertex_refs::B5Vertices::try_new(
            vec![point_at(1.0), point_at(2.0), point_at(3.0)],
            Vec::new(),
            BTreeMap::from([
                (5, [B5VertexRef::Raw(0), B5VertexRef::Raw(1)]),
                (6, [B5VertexRef::Raw(1), B5VertexRef::Raw(2)]),
                (7, [B5VertexRef::Raw(2), B5VertexRef::Raw(0)]),
            ]),
        )
        .expect("valid vertex bindings"),
        edge_parameter_incidences: BTreeMap::new(),
        vertex_residuals: BTreeMap::new(),
        vertex_gaps: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    let payload = UnknownId::mint("catia:test:unknown#catia:test-payload".to_string())
        .expect("identity grammar");
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        assert!(transfer(
            &mut ir,
            &mut AnnotationBuilder::new(),
            &graph,
            &payload,
            &mut crate::nurbs::LaneRefusals::new(),
            &mut admission,
        )
        .expect("transfer the B5 topology"));
    });
    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validate neutral model");
    let geometry_errors: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.rule.as_str(),
                "geometry_consistency.pcurve-interval-runs-against-coedge"
                    | "geometry_consistency.pcurve-mapped-through-face-surface-misses"
            )
        })
        .map(|finding| (finding.rule.as_str(), finding.entity.as_deref()))
        .collect();
    assert_eq!(geometry_errors, Vec::<(&str, Option<&str>)>::new());
}
