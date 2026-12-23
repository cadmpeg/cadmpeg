// SPDX-License-Identifier: Apache-2.0

use crate::assemble::quintic_jet_pcurve;
use crate::families::e5::decode::{
    e5_ascending_occurrence, e5_oriented_occurrence_pcurve, e5_pcurve_on_surface,
    parameter_range_agreement_tolerance, EPS_E5_DECODE_EXACT_GEOMETRY, EPS_E5_DECODE_POSITION,
};

use super::{e5_lift_chart_point, line_nurbs, plane_surface};
use crate::families::e5::decode::{
    e5_occurrence_range, e5_stored_pcurve_reversed, E5OccurrenceSite, E5_ENDPOINT_MATCH_TOLERANCE,
};
use crate::families::e5::graph::{E5BoundEntry, E5Bounds, E5Edge, E5Pcurve, E5Topology};
use crate::families::e5::records::E5Surface;
use crate::families::e5::support::E5EdgeSupport;
use crate::test_support::test_b5::{finite, finite_pair};
use crate::test_support::test_e5::affine_support;
use cadmpeg_ir::geometry::{
    nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

/// The upper half of a unit cylinder's rim as p-curve 20, whose stored range is
/// the lower half. `named` is the p-curve or the support that the end bounds
/// name.
fn half_rim(named: [Option<u32>; 2]) -> (E5Topology, E5Surface) {
    let line = E5Pcurve::Line {
        surface: 1,
        origin: finite_pair([0.0, 0.0]),
        direction: finite_pair([1.0, 0.0]),
        range: finite_pair([0.0, PI]),
    };
    let bound = |representation: Option<u32>, parameter| E5Bounds {
        entries: representation
            .map(|representation| E5BoundEntry {
                representation,
                parameter: finite(parameter),
                code: 1,
            })
            .into_iter()
            .collect(),
    };
    let topology = E5Topology {
        bodies: Vec::new(),
        faces: Vec::new(),
        edges: BTreeMap::from([(
            1,
            E5Edge {
                support: 30,
                start_vertex: 2,
                end_vertex: 3,
                parameter_start: 10,
                parameter_end: 11,
            },
        )]),
        pcurves: BTreeMap::from([(20, line.clone()), (21, line)]),
        bounds: BTreeMap::from([(10, bound(named[0], PI)), (11, bound(named[1], TAU))]),
        curve_supports: BTreeMap::from([(
            30,
            E5EdgeSupport::Read(affine_support([20, 21], finite_pair([0.0, TAU]))),
        )]),
        vertex_refs: Vec::new(),
    };
    let surface = E5Surface {
        pos: 0,
        record_id: 1,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("valid CylinderSurface fixture"),
        )),
        uv_scale: finite_pair([1.0, 1.0]),
        procedure: None,
        assumed_form: false,
    };
    (topology, surface)
}

#[test]
fn a_stored_edge_end_fixes_the_branch_of_an_occurrence() {
    // The two halves of the rim have the same end points.
    for (named, range) in [
        ([Some(21), Some(21)], [PI, TAU]),
        ([Some(20), Some(21)], [PI, TAU]),
        ([None, Some(20)], [PI, TAU]),
        ([Some(30), Some(30)], [PI, TAU]),
        ([None, None], [0.0, PI]),
    ] {
        let (topology, surface) = half_rim(named);
        let occurrence = crate::test_support::with_service_context(|ctx| {
            e5_occurrence_range(
                ctx,
                &topology,
                E5OccurrenceSite {
                    edge_ref: 1,
                    pcurve_ref: 20,
                    ends: [Point3::new(-1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                    tolerance: E5_ENDPOINT_MATCH_TOLERANCE,
                },
                &topology.pcurves[&20],
                &surface,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget")
        .expect("occurrence range");
        for (actual, expected) in occurrence.into_iter().zip(range) {
            assert!((actual - expected).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        }
        let stored = named.iter().any(Option::is_some);
        assert_eq!(
            e5_stored_pcurve_reversed(&topology, 1, 20, occurrence, [0.0, PI]),
            stored.then_some(false)
        );
    }
}

#[test]
fn a_bound_that_names_the_support_states_the_first_facet() {
    let (mut topology, _) = half_rim([Some(30), None]);
    let named =
        |topology: &E5Topology, pcurve| topology.edge_representation_parameter(1, pcurve, true);
    assert_eq!(named(&topology, 20), Some(finite(PI)));
    assert_eq!(named(&topology, 21), None);
    let image = topology.edge_corresponding_parameter(1, 21, true);
    assert_eq!(image, Some(finite(PI)));

    let entries = &mut topology.bounds.get_mut(&10).expect("start bound").entries;
    entries.extend_from_within(..);
    assert_eq!(named(&topology, 20), Some(finite(PI)));
    let entries = &mut topology.bounds.get_mut(&10).expect("start bound").entries;
    entries[1].parameter = finite(TAU);
    assert_eq!(named(&topology, 20), None);
}

#[test]
fn a_support_that_the_edge_support_names_maps_a_named_end() {
    let (mut topology, _) = half_rim([Some(21), None]);
    let inner = topology
        .curve_supports
        .remove(&30)
        .expect("fixture support");
    topology.curve_supports.insert(31, inner);
    topology.curve_supports.insert(
        30,
        E5EdgeSupport::Read(affine_support([31, 22], finite_pair([0.0, TAU]))),
    );
    let image = topology.edge_corresponding_parameter(1, 20, true);
    assert_eq!(image, Some(finite(PI)));
    assert_eq!(topology.edge_corresponding_parameter(1, 23, true), None);
}

#[test]
fn an_inverted_edge_end_takes_the_turn_inside_the_stored_range() {
    let ends = [Point3::new(-1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    for (native, end) in [([PI, 2.5 * PI], TAU), ([-0.5 * PI, PI], 0.0)] {
        let (mut topology, surface) = half_rim([Some(20), None]);
        let Some(E5Pcurve::Line { range, .. }) = topology.pcurves.get_mut(&20) else {
            panic!("line fixture");
        };
        *range = finite_pair(native);
        let occurrence = crate::test_support::with_service_context(|ctx| {
            e5_occurrence_range(
                ctx,
                &topology,
                E5OccurrenceSite {
                    edge_ref: 1,
                    pcurve_ref: 20,
                    ends,
                    tolerance: E5_ENDPOINT_MATCH_TOLERANCE,
                },
                &topology.pcurves[&20],
                &surface,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget")
        .expect("occurrence range");
        for (actual, expected) in occurrence.into_iter().zip([PI, end]) {
            assert!((actual - expected).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        }
    }
}

#[test]
fn support_range_agreement_requires_matching_endpoints() {
    assert!(parameter_range_agreement_tolerance([0.0, 5.0], [0.0, 5.0]).is_some());
    assert!(parameter_range_agreement_tolerance([0.0, 5.0], [1.0, 6.0]).is_none());
}

#[test]
fn quintic_jet_reproduces_endpoint_second_order_data() {
    let curve = quintic_jet_pcurve(
        5,
        &[0.0, 2.0],
        &[[0.0, 0.0], [2.0, 0.0]],
        (&[[1.0, 0.0], [1.0, 0.0]], &[[0.0, 0.0], [0.0, 0.0]]),
        &mut crate::nurbs::LaneRefusals::new(),
        "test record",
    )
    .expect("linear quintic segment");
    for parameter in [0.0, 0.5, 1.0, 2.0] {
        let point = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve,
            parameter,
        )
        .expect("jet evaluation");
        assert!((point.u - parameter).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        assert!(point.v.abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
    }
}

#[test]
fn reversing_nurbs_preserves_tiny_knot_domain() {
    let tiny = 1e-200;
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            1,
            vec![tiny, tiny, 2.0 * tiny, 2.0 * tiny],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("valid tiny-domain NURBS"),
    ));
    let (reversed, range) = crate::nurbs::reverse_curve_geometry(
        &curve,
        [tiny, 2.0 * tiny],
        &mut crate::nurbs::LaneRefusals::new(),
        "test record",
    )
    .expect("reversed NURBS");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(reversed)) = reversed else {
        panic!("expected NURBS");
    };
    assert_eq!(range, [tiny, 2.0 * tiny]);
    assert_eq!(
        reversed.knots().as_slice(),
        [tiny, tiny, 2.0 * tiny, 2.0 * tiny]
    );
    assert_eq!(
        reversed.control_points(),
        [Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)]
    );
}

#[test]
fn a_descending_spline_occurrence_lifts_to_an_ascending_range() {
    let surface = plane_surface();
    let pcurve = line_nurbs();
    crate::test_support::with_service_context(|ctx| {
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let descending = [0.4, 0.1];
        let (geometry, range, endpoints) =
            e5_pcurve_on_surface(ctx, &pcurve, &surface, Some(descending), &[], &mut refusal)?
                .expect("NURBS pcurve geometry");
        assert_eq!(range, descending);
        let (range, swapped, reversed) = e5_ascending_occurrence((range, endpoints, false));
        assert_eq!(range, [0.1, 0.4]);
        assert!(reversed);
        assert_eq!(swapped, [endpoints[1], endpoints[0]]);
        let (oriented, mapped) = e5_oriented_occurrence_pcurve(
            &pcurve,
            &surface,
            &geometry,
            range,
            reversed,
            &mut refusal,
            "e5 descending occurrence",
        )
        .expect("orient the NURBS occurrence");
        assert!(mapped[0] < mapped[1]);
        for (parameter, endpoint) in mapped.into_iter().zip(endpoints) {
            let lifted = e5_lift_chart_point(ctx, &surface.geometry, &oriented, parameter)?
                .expect("finite lift");
            assert!(lifted.distance(endpoint) <= EPS_E5_DECODE_POSITION);
        }
        assert_eq!(
            e5_ascending_occurrence((range, swapped, reversed)),
            (range, swapped, reversed)
        );
        Ok::<_, cadmpeg_core::CodecError>(())
    })
    .expect("lift the occurrence");
}
