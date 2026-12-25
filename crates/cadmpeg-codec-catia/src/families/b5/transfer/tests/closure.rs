// SPDX-License-Identifier: Apache-2.0

use super::super::super::graph::{
    B5Face, B5Graph, B5IncidenceLane, B5LogicalVertex, B5Loop, B5ParameterIncidence, B5Pcurve,
    B5PcurveParameterization, B5Surface,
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

/// A closed walk of the edges 30, 31, 32 along the line pcurve 20: to the
/// middle, on to the end, and back to the start.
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
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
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
    // Both ends pass the last knot and clamp to it.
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
