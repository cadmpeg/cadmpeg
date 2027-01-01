// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the transfer of wire bodies.

use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_test_support::ids::mint;

use super::{
    attach_wire_topology, whole_curve, StreamWire, WireBodyFact, WireShellFact, WireVertexFact,
};
use crate::test_support::with_decode_context;
use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};
use crate::xt::issue::XtLoss;

#[test]
fn a_stream_that_transfers_no_wire_reports_what_it_drops() {
    let mut ir = CadIr::empty();
    let identity = ParasolidIdentityProfile::new("test");
    let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
    let losses = attach_wire_topology(
        &mut ir,
        &mut AnnotationBuilder::new(),
        profiles,
        &[(
            StreamHandle::new(cadmpeg_ir::stream_name!("test:container")),
            StreamWire {
                ordinal: 0,
                bodies: Vec::new(),
                dropped_bodies: 1,
                dropped_edges: 2,
                dropped_vertices: 0,
            },
        )],
    )
    .expect("the wires attach");
    assert_eq!(losses.len(), 1);
    assert!(matches!(
        losses[0],
        XtLoss::WireTopologyNotTransferred {
            stream: 0,
            bodies: 1,
            edges: 2,
            vertices: 0,
        }
    ));
    assert!(ir.geometry.bodies.is_empty());
}

/// The SHELL names no REGION, so the stream stores no record of the region.
#[test]
fn the_region_around_a_shell_that_names_none_has_no_source_record() {
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let identity = ParasolidIdentityProfile::new("test");
    attach_wire_topology(
        &mut ir,
        &mut annotations,
        XtProfiles::new(&identity, &ParasolidAnnotationProfile),
        &[(
            StreamHandle::new(cadmpeg_ir::stream_name!("test:container")),
            StreamWire {
                ordinal: 0,
                bodies: vec![WireBodyFact {
                    body: mint("test:s0:body#3"),
                    offset: 10,
                    shells: vec![WireShellFact {
                        shell: mint("test:s0:shell#4"),
                        shell_xmt: 4,
                        region: None,
                        offset: 20,
                        edges: Vec::new(),
                        vertices: vec![WireVertexFact {
                            vertex: mint("test:s0:vertex#5"),
                            point: mint("test:s0:point#6"),
                            position: FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
                                .expect("a finite point"),
                            tolerance: None,
                            offset: 30,
                        }],
                    }],
                }],
                dropped_bodies: 0,
                dropped_edges: 0,
                dropped_vertices: 0,
            },
        )],
    )
    .expect("the wire attaches");
    let annotations = annotations.build();
    let region = ir.geometry.regions[0].id.as_str();
    assert_eq!(
        annotations.exactness()[region].entity(),
        cadmpeg_ir::Exactness::Derived
    );
    assert!(!annotations.provenance.contains_key(region));
    for (stored, offset) in [
        (ir.geometry.bodies[0].id.as_str(), 10),
        (ir.geometry.shells[0].id.as_str(), 20),
        (ir.geometry.vertices[0].id.as_str(), 30),
    ] {
        assert_eq!(
            annotations.provenance[stored].offset,
            Some(offset),
            "{stored}"
        );
        assert!(!annotations.exactness().contains_key(stored), "{stored}");
    }
}

/// The first knot is where the curve starts (`parasolid.md` §5.3).
#[test]
fn a_ring_edge_on_a_closed_b_curve_starts_at_its_first_knot() {
    let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
    let start = Point3::new(1.0, 2.0, 0.0);
    let triangle = NurbsCurve::from_lanes(
        1,
        vec![3.0, 3.0, 4.0, 5.0, 6.0, 6.0],
        vec![
            start,
            Point3::new(4.0, 2.0, 0.0),
            Point3::new(4.0, 6.0, 0.0),
            start,
        ],
        None,
        false,
    )
    .expect("valid closed test curve");
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(triangle));
    let whole = |limits| {
        with_decode_context(|ctx| whole_curve(ctx, &curve, &geometry, limits))
            .expect("evaluation stays within the limits")
    };
    assert!(whole(Some([3.0, 5.0])).is_none());
    assert_eq!(whole(Some([6.0, 3.0])), whole(None));
    let (carrier, position) = whole(None).expect("the curve closes");
    let range = carrier
        .param_range()
        .map(cadmpeg_ir::scalar::FiniteVector::get);
    assert_eq!(range, Some([3.0, 6.0]));
    assert_eq!(position.get(), start);
}

#[test]
fn standalone_wire_ring_edge_with_two_null_loop_partner_fins_is_recognized() {
    use crate::test_support::fixed_record::{put_ref, record};
    use crate::xt::layout_profile::ParasolidFixedLayout;
    use crate::xt::topology::Graph;

    let mut stream = Vec::new();
    let mut edge = record(16, 32);
    put_ref(&mut edge, 2, 15);
    put_ref(&mut edge, 18, 19);
    stream.extend(edge);

    let make_fin = |xmt: u16, other: u16, sense: u8| {
        let mut fin = record(17, 23);
        put_ref(&mut fin, 2, xmt);
        for field in [6, 8, 10, 12, 18] {
            put_ref(&mut fin, field, 1);
        }
        put_ref(&mut fin, 14, other);
        put_ref(&mut fin, 16, 15);
        fin[22] = sense;
        fin
    };

    let mut paired = stream.clone();
    paired.extend(make_fin(19, 24, b'+'));
    paired.extend(make_fin(24, 19, b'-'));
    let graph = Graph::parse(&paired, &ParasolidFixedLayout);
    assert!(graph.closed_wire_ring_edge(19));
    assert!(graph.closed_wire_ring_edge(24));

    let mut same_sense = stream.clone();
    same_sense.extend(make_fin(19, 24, b'+'));
    same_sense.extend(make_fin(24, 19, b'+'));
    let graph = Graph::parse(&same_sense, &ParasolidFixedLayout);
    assert!(!graph.closed_wire_ring_edge(19));

    let mut looped = stream.clone();
    let mut fin = make_fin(19, 24, b'+');
    put_ref(&mut fin, 6, 9);
    looped.extend(fin);
    looped.extend(make_fin(24, 19, b'-'));
    let graph = Graph::parse(&looped, &ParasolidFixedLayout);
    assert!(!graph.closed_wire_ring_edge(19));

    let mut null_edges = stream.clone();
    let mut f1 = make_fin(19, 24, b'+');
    let mut f2 = make_fin(24, 19, b'-');
    put_ref(&mut f1, 16, 1);
    put_ref(&mut f2, 16, 1);
    null_edges.extend(f1);
    null_edges.extend(f2);
    let graph = Graph::parse(&null_edges, &ParasolidFixedLayout);
    assert!(!graph.closed_wire_ring_edge(19));

    let mut mismatched_edge = stream.clone();
    let f1 = make_fin(19, 24, b'+');
    let mut f2 = make_fin(24, 19, b'-');
    put_ref(&mut f2, 16, 99);
    mismatched_edge.extend(f1);
    mismatched_edge.extend(f2);
    let graph = Graph::parse(&mismatched_edge, &ParasolidFixedLayout);
    assert!(!graph.closed_wire_ring_edge(19));

    for bad_sense in *b"?!" {
        let mut invalid = stream.clone();
        invalid.extend(make_fin(19, 24, b'+'));
        invalid.extend(make_fin(24, 19, bad_sense));
        let graph = Graph::parse(&invalid, &ParasolidFixedLayout);
        assert!(!graph.closed_wire_ring_edge(19), "{bad_sense}");
    }
}

#[test]
fn a_fin_whose_named_partner_is_not_in_the_stream_gives_no_wire_end() {
    use crate::test_support::xt_nodes::XtNodes;
    use crate::xt::layout_profile::ParasolidFixedLayout;
    use crate::xt::project::ordered_point_candidates;
    use crate::xt::topology::Graph;

    let ends = |partner: u16| {
        let mut nodes = XtNodes::new();
        nodes
            .fin(19, 1, 24, 24, 31, partner, 15, true)
            .fin(24, 1, 19, 19, 30, 19, 15, false)
            .vertex(30, 24, 40)
            .vertex(31, 19, 41)
            .point(40, [0.0; 3])
            .point(41, [0.001, 0.0, 0.0]);
        let graph = Graph::parse(&nodes.plain_nodes(), &ParasolidFixedLayout);
        let identity = ParasolidIdentityProfile::new("test");
        let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
        let scope = profiles
            .identity
            .scope(crate::xt::identity::XtScopeRole::Stream(0))
            .expect("the scope");
        let points = ordered_point_candidates(&graph)
            .into_iter()
            .map(|(position, node)| {
                let id = cadmpeg_ir::ids::PointId::mint(format!("test:s0:point#{}", node.xmt()))
                    .expect("identity grammar");
                (node.xmt(), (id, position))
            })
            .collect();
        let sense = Some(cadmpeg_ir::topology::Sense::Forward);
        super::stored_wire_ends(&graph, &scope, profiles, &points, 19, sense)
            .map(|ends| ends.map(|end| end.position.get()))
    };
    let stated = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    assert_eq!(ends(24), Some(stated));
    assert_eq!(
        ends(1),
        Some(stated),
        "without a partner the previous FIN opens"
    );
    assert_eq!(ends(99), None);
}
