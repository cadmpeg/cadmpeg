// SPDX-License-Identifier: Apache-2.0

use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::test_support::empty_sketch;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use std::f64::consts::TAU;

use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::encloses;
use cadmpeg_ir::scalar::{DirectedParameterRange, Length, PositiveLength};

use crate::design::geometry::{signed_polygon_area, AtomicSketchRegion, ProfileGeometryWork};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalCylinder, AsmHistoricalEdge, AsmHistoricalEdgeSample,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalTopology,
};

use super::{
    changed_planes, face_outlines_cover_caps, oriented_loops, sample_regions, trimmed_selection,
    Agreement, Cap, HistoricalTopologyIndex, NetOutline, PlaneFrame, RemovedScope, Sampled,
};
use crate::design::profile_select::ResolvedProfileSelection;
use crate::design::profiles::SketchProfileRegion;
use crate::test_support::history::{cut_history, plane_faces, plane_faces_from};

const TOLERANCE: f64 = 1e-6;
const CAP: i64 = 100;

fn xy_sketch() -> Sketch {
    empty_sketch(SketchId::mint("synthetic:test:id#cap-sketch").unwrap())
}

fn xy_frame() -> PlaneFrame {
    PlaneFrame::of_sketch(&xy_sketch())
}

fn slot(index: usize) -> i64 {
    i64::try_from(index).unwrap()
}

fn face_cap(
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    super::face_cap(
        frame,
        &HistoricalTopologyIndex::new(topology),
        face,
        tolerance,
    )
}

fn face_cap_reading(
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    super::face_cap_reading(
        frame,
        &HistoricalTopologyIndex::new(topology),
        face,
        tolerance,
    )
}

fn loop_topology(corners: &[(f64, f64)], edges: &[(usize, usize)]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: CAP,
            member_refs: vec![200],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 200,
            member_refs: (0..edges.len()).map(|k| 300 + slot(k)).collect(),
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    for (k, (u, v)) in corners.iter().enumerate() {
        let k = slot(k);
        topology.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: 500 + k,
            carrier: 600 + k,
        });
        topology.point_positions.push(AsmHistoricalPoint {
            point: 600 + k,
            position: Point3::new(*u, *v, 2.0),
        });
    }
    for (k, (start, end)) in edges.iter().enumerate() {
        let k = slot(k);
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 300 + k,
            owner_loop: 200,
            edge: 400 + k,
            next: 0,
            previous: 0,
            radial_next: 0,
        });
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge: 400 + k,
            start_vertex: 500 + slot(*start),
            end_vertex: 500 + slot(*end),
        });
    }
    topology
}

fn straight_carriers(topology: &mut AsmHistoricalTopology) {
    for row in topology.edge_vertices.clone() {
        let at = |vertex: i64| {
            let point = topology
                .vertex_points
                .iter()
                .find(|binding| binding.entity == vertex)
                .unwrap()
                .carrier;
            topology
                .point_positions
                .iter()
                .find(|position| position.point == point)
                .unwrap()
                .position
        };
        let (start, end) = (at(row.start_vertex), at(row.end_vertex));
        topology
            .edge_curves
            .push(AsmHistoricalOptionalCarrierBinding {
                entity: row.edge,
                carrier: Some(row.edge + 1000),
            });
        topology.curve_axes.push(AsmHistoricalCurveAxis {
            curve: row.edge + 1000,
            origin: start,
            direction: end.vector_from(start),
        });
    }
}

fn unit_square_corners() -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
}

#[test]
fn a_loop_whose_first_edge_is_stored_backwards_keeps_every_corner() {
    let mut topology = loop_topology(&unit_square_corners(), &[(1, 0), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    let cap = face_cap(&xy_frame(), &topology, CAP, TOLERANCE).unwrap();
    assert_eq!(cap.loops[0].len(), 4);
    for corner in unit_square_corners() {
        assert!(
            cap.loops[0]
                .iter()
                .any(|point| (point.u - corner.0).hypot(point.v - corner.1) < 1e-12),
            "{corner:?} missing from {:?}",
            cap.loops[0]
        );
    }
    assert!((signed_polygon_area(&cap.loops[0]).abs() - 1.0).abs() < 1e-12);
}

#[test]
fn a_face_has_loops_only_when_each_of_its_rows_is_the_only_one() {
    let square = || loop_topology(&unit_square_corners(), &[(1, 0), (1, 2), (2, 3), (3, 0)]);
    let open = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 1)]);
    let mut two_points = square();
    two_points.vertex_points.push(AsmHistoricalCarrierBinding {
        entity: 502,
        carrier: 601,
    });
    let mut two_positions = square();
    two_positions.point_positions.push(AsmHistoricalPoint {
        point: 603,
        position: Point3::new(0.0, 1.0, 2.0),
    });
    let mut two_loop_rows = square();
    two_loop_rows.face_loops.push(AsmHistoricalRelation {
        owner_ref: CAP,
        member_refs: vec![200],
    });
    let mut two_edge_rows = square();
    two_edge_rows.edge_vertices.push(AsmHistoricalEdge {
        edge: 402,
        start_vertex: 502,
        end_vertex: 503,
    });
    let edges = |topology: &AsmHistoricalTopology, face| {
        oriented_loops(&HistoricalTopologyIndex::new(topology), face).map(|loops| {
            loops
                .into_iter()
                .map(|steps| steps.into_iter().map(|(edge, _, _)| edge).collect())
                .collect::<Vec<Vec<i64>>>()
        })
    };
    assert_eq!(edges(&square(), CAP), Some(vec![vec![400, 401, 402, 403]]));
    assert_eq!(edges(&square(), CAP + 1), None);
    for ambiguous in [
        open,
        two_points,
        two_positions,
        two_loop_rows,
        two_edge_rows,
    ] {
        assert_eq!(edges(&ambiguous, CAP), None);
    }
}

fn square_with_unproven_edge(bulge: Option<f64>) -> AsmHistoricalTopology {
    let mut topology = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    topology.curve_axes.remove(2);
    if let Some(bulge) = bulge {
        topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
            402,
            Point3::new(0.5, 1.0 + bulge, 2.0),
            None,
        ));
    }
    topology
}

#[test]
fn an_edge_without_a_proven_carrier_is_read_from_its_samples() {
    assert!(face_cap(
        &xy_frame(),
        &square_with_unproven_edge(None),
        CAP,
        TOLERANCE
    )
    .is_none());
    for bulge in [None, Some(0.0)] {
        let cap = face_cap_reading(
            &xy_frame(),
            &square_with_unproven_edge(bulge),
            CAP,
            TOLERANCE,
        )
        .unwrap();
        assert!(cap.assumed());
        assert_eq!(
            cap.measured
                .iter()
                .filter(|points| points.is_some())
                .count(),
            1
        );
        assert!(matches!(cap.pieces[2], super::PlanarSegment::Line { .. }));
        assert!((signed_polygon_area(&cap.loops[0]).abs() - 1.0).abs() < 1e-12);
    }

    let cap = face_cap_reading(
        &xy_frame(),
        &square_with_unproven_edge(Some(0.25)),
        CAP,
        TOLERANCE,
    )
    .unwrap();
    let super::PlanarSegment::Arc { center, radius, .. } = cap.pieces[2] else {
        panic!("an arc piece");
    };
    assert!((center.u - 0.5).abs() < 1e-12 && (center.v - 0.625).abs() < 1e-12);
    assert!((radius.get() - 0.625).abs() < 1e-12);
    let mut ring = Vec::new();
    super::push_polyline(&cap.pieces[2], &mut ring);
    assert!(ring.iter().all(|point| point.v >= 1.0 - 1e-12));

    let mut topology = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    assert!(!face_cap_reading(&xy_frame(), &topology, CAP, TOLERANCE)
        .unwrap()
        .assumed());
}

#[test]
fn rows_that_contradict_an_edge_reading_read_no_cap() {
    let mut topology = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    topology.curve_axes[2].direction = Vector3::new(0.0, 0.0, 1.0);
    assert!(face_cap(&xy_frame(), &topology, CAP, TOLERANCE).is_none());

    let mut topology = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
        402,
        Point3::new(0.5, 1.25, 2.0),
        None,
    ));
    assert!(face_cap(&xy_frame(), &topology, CAP, TOLERANCE).is_none());

    let mut topology = square_with_unproven_edge(Some(0.25));
    topology.curve_axes.push(AsmHistoricalCurveAxis {
        curve: 1402,
        origin: Point3::new(0.5, 0.625, 2.0),
        direction: Vector3::new(1.0, 0.0, 0.0),
    });
    assert!(face_cap(&xy_frame(), &topology, CAP, TOLERANCE).is_none());
}

/// The unit square whose side from (1, 1) to (0, 1) is stored on the line through
/// `origin` that rises by `rise` over a distance of one.
fn square_with_a_turned_line(origin: (f64, f64), rise: f64) -> AsmHistoricalTopology {
    let mut topology = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    topology.curve_axes[2].origin = Point3::new(origin.0, origin.1, 2.0);
    topology.curve_axes[2].direction = Vector3::new(-7.0, -7.0 * rise, 0.0);
    topology
}

#[test]
fn a_cap_edge_is_straight_when_its_ends_lie_at_its_stored_line() {
    let read = |origin, rise| {
        let topology = square_with_a_turned_line(origin, rise);
        face_cap(&xy_frame(), &topology, CAP, TOLERANCE)
    };
    for (origin, rise) in [
        ((1.0, 1.0), 1e-7),
        ((0.0, 1.0), -9e-7),
        ((0.5, 1.0), 1.8e-6),
    ] {
        let cap = read(origin, rise).unwrap();
        assert!(matches!(cap.pieces[2], super::PlanarSegment::Line { .. }));
        assert!((signed_polygon_area(&cap.loops[0]).abs() - 1.0).abs() < 1e-12);
    }
    for (origin, rise) in [
        ((1.0, 1.0), 2e-6),
        ((0.0, 1.0), 2e-6),
        ((0.5, 1.0 + 2e-6), 0.0),
    ] {
        assert!(read(origin, rise).is_none(), "{origin:?} {rise}");
    }
}

#[test]
fn a_circle_smaller_than_the_tolerance_is_no_stored_line() {
    let corners = [(0.0, 0.0), (1.5e-6, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let mut topology = loop_topology(&corners, &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    assert!(face_cap(&xy_frame(), &topology, CAP, TOLERANCE).is_some());
    topology.curve_axes[0].origin = Point3::new(0.75e-6, 0.0, 2.0);
    topology.curve_axes[0].direction = Vector3::new(0.0, 0.0, 1.0);
    assert!(face_cap(&xy_frame(), &topology, CAP, TOLERANCE).is_none());
}

fn circle_topology(center: (f64, f64), radius: f64, axis: Vector3) -> AsmHistoricalTopology {
    let mut topology = loop_topology(&[(center.0 + radius, center.1)], &[(0, 0)]);
    topology.face_loops.push(AsmHistoricalRelation {
        owner_ref: 101,
        member_refs: vec![201],
    });
    topology.coedge_topology.push(AsmHistoricalCoedge {
        coedge: 350,
        owner_loop: 201,
        edge: 400,
        next: 0,
        previous: 0,
        radial_next: 0,
    });
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: 101,
        carrier: 700,
    });
    topology.surface_cylinders.push(AsmHistoricalCylinder {
        surface: 700,
        origin: Point3::new(center.0, center.1, -5.0),
        axis,
        radius,
    });
    topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
        400,
        Point3::new(center.0 - radius, center.1, 2.0),
        None,
    ));
    topology
}

#[test]
fn a_closed_edge_is_a_circle_only_on_a_cylinder_about_the_cap_normal() {
    let cap = face_cap(
        &xy_frame(),
        &circle_topology((1.0, 1.0), 2.0, Vector3::new(0.0, 0.0, 1.0)),
        CAP,
        TOLERANCE,
    )
    .unwrap();
    let circle = std::f64::consts::PI * 4.0;
    assert!((signed_polygon_area(&cap.loops[0]).abs() - circle).abs() < 1e-2 * circle);
    let [super::PlanarSegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    }] = cap.pieces.as_slice()
    else {
        panic!("one arc piece");
    };
    assert!((center.u - 1.0).abs() < 1e-12 && (center.v - 1.0).abs() < 1e-12);
    assert!((radius.get() - 2.0).abs() < 1e-12);
    assert!(((end_angle - start_angle).abs() - TAU).abs() < 1e-12);
    assert!(face_cap(
        &xy_frame(),
        &circle_topology((1.0, 1.0), 2.0, Vector3::new(1.0, 0.0, 0.0)),
        CAP,
        TOLERANCE,
    )
    .is_none());
    let mut unbound = circle_topology((1.0, 1.0), 2.0, Vector3::new(0.0, 0.0, 1.0));
    unbound
        .face_surfaces
        .retain(|binding| binding.entity != 101);
    assert!(face_cap(&xy_frame(), &unbound, CAP, TOLERANCE).is_none());
}

fn ctx() -> cadmpeg_core::decode::DecodeContext<'static> {
    cadmpeg_core::decode::test_support::service_decode_context()
}

fn line(id: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{id}")).unwrap(),
        xy_sketch().id,
        SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
    )
}

fn circle(id: &str, center: (f64, f64), radius: f64) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{id}")).unwrap(),
        xy_sketch().id,
        SketchGeometry::circle(
            Point2::new(center.0, center.1),
            Length::new(radius).unwrap(),
        )
        .unwrap(),
    )
}

fn boundary_use(entity: &SketchEntity, range: [f64; 2]) -> SketchProfileBoundaryUse {
    SketchProfileBoundaryUse {
        entity: entity.id().clone(),
        parameter_range: DirectedParameterRange::new(range).unwrap(),
        reversed: false,
    }
}

fn region(entities: &[SketchEntity], ranges: &[[f64; 2]]) -> AtomicSketchRegion {
    AtomicSketchRegion {
        boundary: entities
            .iter()
            .zip(ranges)
            .map(|(entity, range)| boundary_use(entity, *range))
            .collect(),
        polyline: Vec::new(),
        holes: Some(Vec::new()),
        island_absence_assumed: false,
    }
}

fn sampled(region: &AtomicSketchRegion, point: (f64, f64)) -> Vec<Sampled<'_>> {
    vec![Sampled {
        region,
        point: Some(Point2::new(point.0, point.1)),
        nested: Vec::new(),
    }]
}

/// The agreement of a cap with the outline that the `chosen` samples leave.
fn agreement_of(
    cap: &Cap,
    samples: &[Sampled<'_>],
    chosen: &[usize],
    entities: &[SketchEntity],
) -> Agreement {
    let work = ProfileGeometryWork::new();
    let net = NetOutline::of(samples, chosen, entities, &work, TOLERANCE);
    super::outlines_agree(cap, &net, entities, &work, TOLERANCE, &ctx()).unwrap()
}

fn sampled_agrees(
    cap: &Cap,
    samples: &[Sampled<'_>],
    chosen: &[usize],
    entities: &[SketchEntity],
) -> bool {
    let work = ProfileGeometryWork::new();
    let net = NetOutline::of(samples, chosen, entities, &work, TOLERANCE);
    super::sampled_cap_outline_agrees(cap, &net, entities, &work, TOLERANCE, &ctx()).unwrap()
}

fn polygon(name: &str, corners: &[(f64, f64)]) -> Vec<SketchEntity> {
    (0..corners.len())
        .map(|k| {
            line(
                &format!("{name}-{k}"),
                corners[k],
                corners[(k + 1) % corners.len()],
            )
        })
        .collect()
}

#[test]
fn regions_and_cap_must_cover_each_others_outline() {
    let mut topology = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    let cap = face_cap(&xy_frame(), &topology, CAP, TOLERANCE).unwrap();
    let whole_lines = [[0.0, 1.0]; 4];

    let same = polygon("same", &unit_square_corners());
    let same_region = region(&same, &whole_lines);
    assert_eq!(
        agreement_of(&cap, &sampled(&same_region, (0.5, 0.5)), &[0], &same),
        Agreement::Exact
    );

    let shifted_corners: Vec<(f64, f64)> = unit_square_corners()
        .iter()
        .map(|(u, v)| (u + 0.4, *v))
        .collect();
    let shifted = polygon("shifted", &shifted_corners);
    let shifted_region = region(&shifted, &whole_lines);
    assert_eq!(
        agreement_of(&cap, &sampled(&shifted_region, (0.5, 0.5)), &[0], &shifted),
        Agreement::No
    );
}

#[test]
fn a_polygon_inscribed_in_a_small_circular_cap_does_not_match_it() {
    let radius = 0.01;
    let cap = face_cap(
        &xy_frame(),
        &circle_topology((0.0, 0.0), radius, Vector3::new(0.0, 0.0, 1.0)),
        CAP,
        TOLERANCE,
    )
    .unwrap();
    let square = polygon(
        "inscribed",
        &[(radius, 0.0), (0.0, radius), (-radius, 0.0), (0.0, -radius)],
    );
    let square_region = region(&square, &[[0.0, 1.0]; 4]);
    assert_eq!(
        agreement_of(&cap, &sampled(&square_region, (0.0, 0.0)), &[0], &square),
        Agreement::No
    );

    let disc = [circle("disc", (0.0, 0.0), radius)];
    for start in [0.0, 1.0] {
        let disc_region = region(&disc, &[[start, start + TAU]]);
        assert_eq!(
            agreement_of(&cap, &sampled(&disc_region, (0.0, 0.0)), &[0], &disc),
            Agreement::Exact
        );
    }
}

#[test]
fn a_cut_plane_compares_the_faces_it_deleted_with_the_faces_it_inserted() {
    let mut before = loop_topology(
        &[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)],
        &[(0, 1), (1, 2), (2, 3), (3, 0)],
    );
    straight_carriers(&mut before);
    let mut after = loop_topology(&unit_square_corners(), &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut after);
    for topology in [&mut before, &mut after] {
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: CAP,
            carrier: 800,
        });
        topology
            .surface_planes
            .push(cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
                surface: 800,
                origin: Point3::new(0.0, 0.0, 2.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
            });
    }
    let faces = cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta {
        inserted: vec![CAP],
        deleted: vec![CAP],
        updated: Vec::new(),
    };
    let planes = changed_planes(&xy_sketch(), (&before, &after), &faces, TOLERANCE).unwrap();
    let [plane] = planes.as_slice() else {
        panic!("one changed plane");
    };
    assert!((plane.offset - 2.0).abs() < 1e-12);
    let held = |point: Point2| plane.before.iter().any(|cap| cap.contains(point));
    let holds = |point: Point2| plane.after.iter().any(|cap| cap.contains(point));
    assert!(held(Point2::new(1.5, 0.5)) && !holds(Point2::new(1.5, 0.5)));
    assert!(held(Point2::new(0.5, 0.5)) && holds(Point2::new(0.5, 0.5)));

    let mut twice = before.clone();
    twice
        .surface_planes
        .push(cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
            surface: 800,
            origin: Point3::new(0.0, 0.0, 3.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
    assert!(changed_planes(&xy_sketch(), (&twice, &after), &faces, TOLERANCE).is_none());

    after.curve_axes.remove(1);
    assert!(
        changed_planes(&xy_sketch(), (&before, &after), &faces, TOLERANCE)
            .unwrap()
            .is_empty()
    );
}

struct BracedWindow {
    sketch: Sketch,
    entities: Vec<crate::design::sketches::SketchEntity>,
    openings: [Vec<(f64, f64)>; 4],
}

fn braced_window() -> BracedWindow {
    use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
    use cadmpeg_ir::design::ids::SketchEntityId;
    let mut sketch = xy_sketch();
    let lines = [
        ("bottom", (-10.0, -10.0), (10.0, -10.0)),
        ("right", (10.0, -10.0), (10.0, 10.0)),
        ("top", (10.0, 10.0), (-10.0, 10.0)),
        ("left", (-10.0, 10.0), (-10.0, -10.0)),
        ("rising-upper", (-10.0, -8.0), (8.0, 10.0)),
        ("rising-lower", (-8.0, -10.0), (10.0, 8.0)),
        ("falling-upper", (-8.0, 10.0), (10.0, -8.0)),
        ("falling-lower", (-10.0, 8.0), (8.0, -10.0)),
    ];
    let entities: Vec<SketchEntity> = lines
        .iter()
        .map(|(name, start, end)| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
                sketch.id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            )
        })
        .collect();
    let stored = entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect::<Vec<_>>();
    sketch.profiles = vec![stored];
    BracedWindow {
        sketch,
        entities,
        openings: [
            vec![(-8.0, -10.0), (8.0, -10.0), (0.0, -2.0)],
            vec![(10.0, -8.0), (10.0, 8.0), (2.0, 0.0)],
            vec![(8.0, 10.0), (-8.0, 10.0), (0.0, 2.0)],
            vec![(-10.0, 8.0), (-10.0, -8.0), (-2.0, 0.0)],
        ],
    }
}

fn cut_selection(
    window: &BracedWindow,
    cut: &[usize],
    work: &crate::design::geometry::ProfileGeometryWork,
) -> Option<super::ResolvedProfileSelection> {
    let plate = vec![(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)];
    let mut holed = vec![plate.clone()];
    holed.extend(cut.iter().map(|index| window.openings[*index].clone()));
    let before = plane_faces(&[(1, 0.0, vec![plate.clone()]), (2, -5.0, vec![plate])]);
    let after = plane_faces(&[(3, 0.0, holed.clone()), (4, -5.0, holed)]);
    cut_between(window, (before, after), work)
}

fn cut_between(
    window: &BracedWindow,
    (before, after): (AsmHistoricalTopology, AsmHistoricalTopology),
    work: &ProfileGeometryWork,
) -> Option<ResolvedProfileSelection> {
    let history = cut_history(before, after);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let resolution = super::super::ScopedExtrudeProfileResolution {
        entities: &window.entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: work,
        ctx: &ctx,
    };
    super::removed_regions(
        &window.sketch,
        resolution,
        (2, 1),
        Some(&super::ResolvedProfileSelection::Loops(vec![0])),
        RemovedScope::StoredProfile,
    )
    .unwrap()
}

/// The states around a cut of the four openings through a plate. An edge of the
/// upper face has no carrier. The step also makes the holes `beside` in this face.
fn cut_with_an_unread_face(
    window: &BracedWindow,
    beside: &[Vec<(f64, f64)>],
) -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let plate = vec![(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)];
    let lower = std::iter::once(plate.clone())
        .chain(window.openings.iter().cloned())
        .collect::<Vec<_>>();
    let upper = [lower.as_slice(), beside].concat();
    let mut before = plane_faces(&[(1, 0.0, vec![plate.clone()]), (2, -5.0, vec![plate])]);
    let mut after = plane_faces(&[(3, 0.0, upper), (4, -5.0, lower)]);
    for topology in [&mut before, &mut after] {
        topology.curve_axes.remove(1);
    }
    (before, after)
}

#[test]
fn an_unread_cut_face_that_gains_the_corners_of_the_regions_alone_is_a_loss() {
    use crate::loss::F3dLossCode;
    let window = braced_window();
    let work = ProfileGeometryWork::new();
    let states = cut_with_an_unread_face(&window, &[]);
    let Some(ResolvedProfileSelection::Regions(regions)) = cut_between(&window, states, &work)
    else {
        panic!("the regions of the other plane");
    };
    assert_eq!(regions.len(), 4);
    work.finish_selection();
    let losses = work.losses();
    for code in [
        F3dLossCode::FeatureProfileCutRegionsAssumed,
        F3dLossCode::FeatureProfileCutFaceUnread,
    ] {
        assert!(
            losses.iter().any(|loss| loss.code == code.kind()),
            "{losses:?}"
        );
    }
}

#[test]
fn an_unread_cut_face_that_gains_another_corner_refuses_the_regions() {
    let window = braced_window();
    let beside = [vec![(14.0, 14.0), (16.0, 14.0), (15.0, 16.0)]];
    let states = cut_with_an_unread_face(&window, &beside);
    assert!(cut_between(&window, states, &ProfileGeometryWork::new()).is_none());
}

#[test]
fn a_cut_through_an_x_braced_window_selects_its_four_openings() {
    use crate::loss::F3dLossCode;
    let window = braced_window();
    let work = crate::design::geometry::ProfileGeometryWork::new();
    let Some(super::ResolvedProfileSelection::Regions(regions)) =
        cut_selection(&window, &[0, 1, 2, 3], &work)
    else {
        panic!("sketch regions");
    };
    assert_eq!(regions.len(), 4);
    let mut sides = Vec::new();
    for region in &regions {
        let crate::design::profiles::SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("trimmed region");
        };
        assert!(hole_boundaries.is_empty());
        let names: Vec<String> = outer_boundary
            .iter()
            .map(|use_| {
                let id = use_.entity.to_string();
                id.rsplit('#').next().unwrap().to_owned()
            })
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
        let count = |prefix: &str| names.iter().filter(|name| name.starts_with(prefix)).count();
        assert_eq!((count("rising"), count("falling")), (1, 1), "{names:?}");
        sides.extend(
            names
                .into_iter()
                .filter(|name| ["bottom", "right", "top", "left"].contains(&name.as_str())),
        );
    }
    sides.sort();
    assert_eq!(sides, ["bottom", "left", "right", "top"]);
    work.finish_selection();
    let losses = work.losses();
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileCutRegionsAssumed.kind()
    );
    assert_eq!(work.count(ProfileNotes::CUT_REGIONS), 1);
}

#[test]
fn a_cut_beside_a_curve_that_no_region_excludes_reports_the_assumption() {
    use crate::loss::F3dLossCode;
    let mut window = braced_window();
    window.entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#reference").unwrap(),
        window.sketch.id.clone(),
        SketchGeometry::Curve(PlanarCurve::InfiniteLine {
            through: cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(100.0, 100.0)).unwrap(),
            direction: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
        }),
    ));
    let work = crate::design::geometry::ProfileGeometryWork::new();
    assert!(cut_selection(&window, &[0, 1, 2, 3], &work).is_some());
    work.finish_selection();
    let codes: Vec<_> = work.losses().into_iter().map(|loss| loss.code).collect();
    for code in [
        F3dLossCode::FeatureProfileCutRegionsAssumed,
        F3dLossCode::FeatureProfileIslandAbsenceAssumed,
    ] {
        assert!(codes.contains(&code.kind()), "{codes:?}");
    }
}

fn arch(id: &str, apex: f64) -> SketchEntity {
    let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(2.0, 0.0),
            Point2::new(0.0, 2.0 * apex),
            Point2::new(-2.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{id}")).unwrap(),
        xy_sketch().id,
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)),
    )
}

#[test]
fn a_curve_that_is_not_a_line_or_arc_agrees_with_its_cap_at_samples() {
    let mut topology = loop_topology(&[(2.0, 0.0), (-2.0, 0.0)], &[(0, 1), (1, 0)]);
    straight_carriers(&mut topology);
    topology.curve_axes.remove(0);
    topology.edge_curves.remove(0);
    topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
        400,
        Point3::new(0.0, 1.0, 2.0),
        None,
    ));
    let cap = face_cap_reading(&xy_frame(), &topology, CAP, TOLERANCE).unwrap();
    assert!(cap.assumed());

    let agreement = |apex: f64| {
        let entities = [arch("half", apex), line("chord", (-2.0, 0.0), (2.0, 0.0))];
        let half = region(&entities, &[[0.0, 1.0], [0.0, 1.0]]);
        agreement_of(&cap, &sampled(&half, (0.0, 0.5)), &[0], &entities)
    };
    assert_eq!(agreement(1.0), Agreement::Sampled);
    assert_eq!(agreement(1.5), Agreement::No);
}

#[test]
fn two_faces_cover_a_cap_by_their_shared_outline_and_not_their_shared_edge() {
    let cap = |corners: &[(f64, f64)]| {
        let mut topology = loop_topology(corners, &[(0, 1), (1, 2), (2, 3), (3, 0)]);
        straight_carriers(&mut topology);
        face_cap(&xy_frame(), &topology, CAP, TOLERANCE).unwrap()
    };
    let whole = cap(&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)]);
    let left = cap(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    let right = cap(&[(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0)]);
    assert!(face_outlines_cover_caps(
        std::slice::from_ref(&whole),
        &[left, right],
        TOLERANCE
    ));
    let left = cap(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    assert!(!face_outlines_cover_caps(
        std::slice::from_ref(&whole),
        std::slice::from_ref(&left),
        TOLERANCE
    ));
}

#[test]
fn a_cut_whose_regions_use_curves_outside_the_stored_profile_takes_the_proven_regions() {
    use crate::design::sketches::SketchEntityUse;
    use crate::loss::F3dLossCode;
    let mut window = braced_window();
    let frame = window
        .entities
        .iter()
        .filter(|entity| {
            let id = entity.id().to_string();
            ["bottom", "right", "top", "left"]
                .iter()
                .any(|side| id.ends_with(&format!("#{side}")))
        })
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect::<Vec<_>>();
    assert_eq!(frame.len(), 4);
    window.sketch.profiles = vec![frame];
    let plate = vec![(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)];
    let holed = vec![plate.clone(), window.openings[0].clone()];
    let before = plane_faces(&[(1, 0.0, vec![plate.clone()]), (2, -5.0, vec![plate])]);
    let after = plane_faces(&[(3, 0.0, holed.clone()), (4, -5.0, holed)]);
    let history = cut_history(before, after);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = crate::design::geometry::ProfileGeometryWork::new();
    let resolution = super::super::ScopedExtrudeProfileResolution {
        entities: &window.entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &ctx,
    };
    let current = super::ResolvedProfileSelection::Loops(vec![0]);
    assert!(super::removed_regions(
        &window.sketch,
        resolution,
        (2, 1),
        None,
        RemovedScope::BeyondProfile
    )
    .unwrap()
    .is_none());
    assert!(super::removed_regions(
        &window.sketch,
        resolution,
        (2, 1),
        Some(&current),
        RemovedScope::StoredProfile
    )
    .unwrap()
    .is_none());
    let Some(super::ResolvedProfileSelection::Regions(regions)) = super::removed_regions(
        &window.sketch,
        resolution,
        (2, 1),
        Some(&current),
        RemovedScope::BeyondProfile,
    )
    .unwrap() else {
        panic!("the removed opening");
    };
    assert_eq!(regions.len(), 1);
    let as_region = super::ResolvedProfileSelection::Regions(vec![
        crate::design::profiles::SketchProfileRegion::loops(0, Vec::new()).unwrap(),
    ]);
    let Some(super::ResolvedProfileSelection::Regions(from_region)) = super::removed_regions(
        &window.sketch,
        resolution,
        (2, 1),
        Some(&as_region),
        RemovedScope::BeyondProfile,
    )
    .unwrap() else {
        panic!("the removed opening from a whole-loop region reading");
    };
    assert_eq!(from_region, regions);
    work.finish_selection();
    let losses = work.losses();
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileCutRegionsAssumed.kind()
    );
    assert!(loss.message.contains("curves outside the stored profile"));
}
#[test]
fn compact_cut_certificate_checks_region_side_carriers_and_stored_travel() {
    use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use crate::design::sketches::SketchEntityUse;
    use crate::test_support::extrusion::distance;
    use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
    let plate = vec![(-2.0, -2.0), (5.0, -2.0), (5.0, 5.0), (-2.0, 5.0)];
    let square = unit_square_corners();
    let other: Vec<_> = square.iter().map(|(x, y)| (x + 3.0, *y)).collect();
    let mut sketch = xy_sketch();
    let mut entities = Vec::new();
    let mut profiles = Vec::new();
    let inner = vec![(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)];
    for ring in [&square, &other, &plate, &inner] {
        let mut profile = Vec::new();
        for k in 0..ring.len() {
            let id =
                SketchEntityId::mint(format!("synthetic:test:line#{}", entities.len())).unwrap();
            entities.push(SketchEntity::new(
                id.clone(),
                sketch.id.clone(),
                SketchGeometry::line(
                    Point2::new(ring[k].0, ring[k].1),
                    Point2::new(ring[(k + 1) % ring.len()].0, ring[(k + 1) % ring.len()].1),
                )
                .unwrap(),
            ));
            profile.push(SketchEntityUse {
                entity: id,
                reversed: false,
            });
        }
        profiles.push(profile);
    }
    sketch.profiles = profiles;
    let before = plane_faces_from(
        &[
            (1, 0.0, vec![plate.clone()]),
            (2, -2.0, vec![plate.clone()]),
        ],
        50_000,
    );
    let side = vec![(0.0, 0.0), (1.0, 0.0), (1.0, -2.0), (0.0, -2.0)];
    let holed = vec![plate.clone(), square];
    let mut after = plane_faces(&[
        (11, 0.0, holed.clone()),
        (12, -2.0, holed),
        (13, 0.0, vec![side.clone()]),
        (14, 0.0, vec![side.clone()]),
        (15, 0.0, vec![side.clone()]),
        (16, 0.0, vec![side]),
    ]);
    for (face, fixed_x, offset) in [
        (13, true, 0.0),
        (14, true, 1.0),
        (15, false, 0.0),
        (16, false, 1.0),
    ] {
        let transform = |point: Point3| {
            if fixed_x {
                Point3::new(offset, point.x, point.y)
            } else {
                Point3::new(point.x, offset, point.y)
            }
        };
        let transform_vector = |vector: Vector3| {
            if fixed_x {
                Vector3::new(0.0, vector.x, vector.y)
            } else {
                Vector3::new(vector.x, 0.0, vector.y)
            }
        };
        let edges: Vec<_> =
            cadmpeg_f3d_native::history_records::face_points::FaceBoundaries::new(&after)
                .stated_edges(face)
                .collect();
        let vertices: Vec<_> = after
            .edge_vertices
            .iter()
            .filter(|row| edges.contains(&row.edge))
            .flat_map(|row| [row.start_vertex, row.end_vertex])
            .collect();
        let points: Vec<_> = after
            .vertex_points
            .iter()
            .filter(|row| vertices.contains(&row.entity))
            .map(|row| row.carrier)
            .collect();
        for point in &mut after.point_positions {
            if points.contains(&point.point) {
                point.position = transform(point.position);
            }
        }
        let curves: Vec<_> = after
            .edge_curves
            .iter()
            .filter(|row| edges.contains(&row.entity))
            .filter_map(|row| row.carrier)
            .collect();
        for axis in &mut after.curve_axes {
            if curves.contains(&axis.curve) {
                axis.origin = transform(axis.origin);
                axis.direction = transform_vector(axis.direction);
            }
        }
        let surface = after
            .face_surfaces
            .iter()
            .find(|row| row.entity == face)
            .unwrap()
            .carrier;
        let plane = after
            .surface_planes
            .iter_mut()
            .find(|row| row.surface == surface)
            .unwrap();
        plane.origin = transform(Point3::new(0.0, 0.0, 0.0));
        plane.normal = if fixed_x {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
    }
    let selected =
        ProfileRef::Planar(PlanarProfileRef::sketch_profiles(sketch.id.clone(), vec![0]).unwrap());
    let wrong =
        ProfileRef::Planar(PlanarProfileRef::sketch_profiles(sketch.id.clone(), vec![1]).unwrap());
    let complement = ProfileRef::Planar(
        PlanarProfileRef::sketch_regions(
            sketch.id.clone(),
            vec![crate::design::profiles::SketchProfileRegion::loops(2, vec![0]).unwrap()],
        )
        .unwrap(),
    );
    let certify = |before: AsmHistoricalTopology,
                   after: AsmHistoricalTopology,
                   candidate: &ProfileRef,
                   length: f64| {
        let history = cut_history(before, after);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let resolution = super::super::ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            linear_tolerance: TOLERANCE,
            angular_tolerance: 1e-9,
            profile_work: &work,
            ctx: &ctx,
        };
        let extent = TravelSides::One(distance(length));
        super::compact::selection_agrees(
            &sketch,
            resolution,
            candidate,
            (2, 1),
            &ExtrudeTravel {
                operation: DesignExtrudeOperation::Cut,
                reversed: Some(true),
                start: TravelStart::ProfilePlane,
                sides: extent,
            },
        )
        .unwrap()
    };
    assert!(certify(before.clone(), after.clone(), &selected, 3.0));
    let annular_before = plane_faces_from(
        &[
            (1, 0.0, vec![plate.clone(), inner.clone()]),
            (2, -2.0, vec![plate, inner]),
        ],
        50_000,
    );
    let annulus = ProfileRef::Planar(
        PlanarProfileRef::sketch_regions(
            sketch.id.clone(),
            vec![crate::design::profiles::SketchProfileRegion::loops(0, vec![3]).unwrap()],
        )
        .unwrap(),
    );
    assert!(certify(
        annular_before.clone(),
        after.clone(),
        &annulus,
        3.0
    ));
    assert!(!certify(annular_before, after.clone(), &selected, 3.0));

    assert!(!certify(before.clone(), after.clone(), &wrong, 3.0));
    assert!(!certify(before.clone(), after.clone(), &complement, 3.0));
    assert!(!certify(before.clone(), after.clone(), &selected, 1.0));
    assert!(!certify(before.clone(), before.clone(), &selected, 3.0));
    let surface = after
        .face_surfaces
        .iter()
        .find(|row| row.entity == 13)
        .unwrap()
        .carrier;
    after
        .surface_planes
        .iter_mut()
        .find(|row| row.surface == surface)
        .unwrap()
        .origin
        .x = 9.0;
    assert!(!certify(before, after, &selected, 3.0));
}

#[test]
fn region_sampler_finds_a_band_between_grid_points() {
    let square = |low: f64, high: f64| {
        vec![
            Point2::new(low, low),
            Point2::new(high, low),
            Point2::new(high, high),
            Point2::new(low, high),
        ]
    };
    let ring = |polyline| AtomicSketchRegion {
        boundary: Vec::new(),
        polyline,
        holes: Some(Vec::new()),
        island_absence_assumed: false,
    };
    let regions = [ring(square(0.0, 100.0)), ring(square(1.0, 99.0))];
    let sampled = sample_regions(&regions, TOLERANCE, &ProfileGeometryWork::new());
    assert_eq!(sampled[0].nested, vec![1]);
    let point = sampled[0].point.expect("a clear interior point");
    let in_frame = |p: f64| (0.0..1.0).contains(&p) || (99.0..100.0).contains(&p);
    assert!((0.0..=100.0).contains(&point.u) && (0.0..=100.0).contains(&point.v));
    assert!(in_frame(point.u) || in_frame(point.v));
    let inner = sampled[1].point.expect("a clear interior point");
    assert!((1.0..=99.0).contains(&inner.u) && (1.0..=99.0).contains(&inner.v));
}

#[test]
fn a_narrow_region_with_a_clear_interior_point_keeps_its_certified_outline() {
    let width = 12.0 * TOLERANCE;
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, width), (0.0, width)];
    let entities = polygon("narrow-cap", &corners);
    let mut atomic = region(&entities, &[[0.0, 1.0]; 4]);
    atomic.polyline = corners.iter().map(|&(u, v)| Point2::new(u, v)).collect();
    let regions = [atomic];
    let samples = sample_regions(&regions, TOLERANCE, &ProfileGeometryWork::new());
    let point = samples[0].point.expect("a clear interior point");
    assert!(point.u > TOLERANCE && point.u < 1.0 - TOLERANCE);
    assert!(point.v > TOLERANCE && point.v < width - TOLERANCE);
    let mut topology = loop_topology(&corners, &[(0, 1), (1, 2), (2, 3), (3, 0)]);
    straight_carriers(&mut topology);
    let cap = face_cap(&xy_frame(), &topology, CAP, TOLERANCE).unwrap();
    let agreement = agreement_of(&cap, &samples, &[0], &entities);
    assert!(matches!(agreement, Agreement::Exact));
}

#[test]
fn selected_nested_interiors_without_a_hole_stay_native() {
    let corners = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
    let inner_corners = [(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)];
    let outer_entities = polygon("outer-overlap", &corners);
    let inner_entities = polygon("inner-overlap", &inner_corners);
    let mut outer = region(&outer_entities, &[[0.0, 1.0]; 4]);
    let mut inner = region(&inner_entities, &[[0.0, 1.0]; 4]);
    outer.polyline = corners.iter().map(|(u, v)| Point2::new(*u, *v)).collect();
    inner.polyline = inner_corners
        .iter()
        .map(|(u, v)| Point2::new(*u, *v))
        .collect();
    let regions = [outer, inner];
    let mut sampled = sample_regions(&regions, TOLERANCE, &ProfileGeometryWork::new());
    let Some(ResolvedProfileSelection::Regions(selected)) =
        trimmed_selection(&sampled, &[0, 1], TOLERANCE)
    else {
        panic!("nested region with a hole resolves");
    };
    let entities: Vec<_> = outer_entities.into_iter().chain(inner_entities).collect();
    crate::test_support::with_decode_context(|ctx| {
        assert!(super::overlap::regions_are_disjoint(
            &selected,
            &entities,
            TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx
        )
        .unwrap());
        let mut overlapping = selected.clone();
        let SketchProfileRegion::Trimmed {
            hole_boundaries, ..
        } = &mut overlapping[0]
        else {
            panic!("trimmed region");
        };
        hole_boundaries.clear();
        assert!(!super::overlap::regions_are_disjoint(
            &overlapping,
            &entities,
            TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx
        )
        .unwrap());
    });
    sampled[0].nested.clear();
    assert!(trimmed_selection(&sampled, &[0, 1], TOLERANCE).is_none());
}

#[test]
fn scan_bands_include_the_seam_and_the_edge_between_groups() {
    let mut ring = vec![Point2::new(0.0, -1.0); super::ScanRing::EDGES_PER_BAND];
    ring.push(Point2::new(2.0, 1.0));
    ring.push(Point2::new(0.0, 1.0));
    let scan = super::ScanRing::new(&ring);
    for v in [-1.0, -0.0, 0.0, 0.5, 1.0, 2.0] {
        for u in [-1.0, 0.0, 0.5, 1.0, 2.0] {
            let point = Point2::new(u, v);
            assert_eq!(scan.contains(point), encloses(ring.iter().copied(), point));
        }
    }
    assert!(scan.contains(Point2::new(0.5, 0.0)));
}

mod arrangement;
mod unread_cut;

/// The halves of the unit square on both sides of a line at u = 0.5, which the
/// second half traces over `range`, against it when `opposite`.
fn halves_agree_with_the_square(range: [f64; 2], opposite: bool) -> bool {
    let entities = [
        line("bottom", (0.0, 0.0), (1.0, 0.0)),
        line("right", (1.0, 0.0), (1.0, 1.0)),
        line("top", (1.0, 1.0), (0.0, 1.0)),
        line("left", (0.0, 1.0), (0.0, 0.0)),
        line("middle", (0.5, 0.0), (0.5, 1.0)),
    ];
    let use_ = |index: usize, range, reversed| SketchProfileBoundaryUse {
        reversed,
        ..boundary_use(&entities[index], range)
    };
    let half = |boundary| AtomicSketchRegion {
        boundary,
        ..region(&[], &[])
    };
    let regions = [
        half(vec![
            use_(0, [0.0, 0.5], false),
            use_(4, [0.0, 1.0], false),
            use_(2, [0.5, 1.0], false),
            use_(3, [0.0, 1.0], false),
        ]),
        half(vec![
            use_(0, [0.5, 1.0], false),
            use_(1, [0.0, 1.0], false),
            use_(2, [0.0, 0.5], false),
            use_(4, range, opposite),
        ]),
    ];
    let cap = face_cap_reading(
        &xy_frame(),
        &square_with_unproven_edge(None),
        CAP,
        TOLERANCE,
    )
    .unwrap();
    let mut halves = sampled(&regions[0], (0.25, 0.5));
    halves.extend(sampled(&regions[1], (0.75, 0.5)));
    sampled_agrees(&cap, &halves, &[0, 1], &entities)
}

#[test]
fn a_shared_edge_cancels_at_a_signed_zero_and_within_the_tolerance() {
    for range in [[0.0, 1.0], [-0.0, 1.0], [1.0e-15, 1.0]] {
        assert!(halves_agree_with_the_square(range, true), "{range:?}");
    }
    assert!(halves_agree_with_the_square([1.0, -0.0], false));
}

#[test]
fn two_uses_of_an_edge_in_one_direction_stay_on_the_outline() {
    assert!(!halves_agree_with_the_square([0.0, 1.0], false));
    assert!(!halves_agree_with_the_square([1.0, 0.0], true));
}

#[test]
fn a_region_without_an_interior_point_leaves_the_other_regions_sampled() {
    let ring = |corners: &[(f64, f64)]| AtomicSketchRegion {
        polyline: corners.iter().map(|&(u, v)| Point2::new(u, v)).collect(),
        ..region(&[], &[])
    };
    let regions = [
        ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]),
        ring(&[(20.0, 0.0), (30.0, 0.0), (30.0, 0.5 * TOLERANCE)]),
    ];
    let sampled = sample_regions(&regions, TOLERANCE, &ProfileGeometryWork::new());
    assert_eq!(
        sampled
            .iter()
            .map(|entry| entry.point.is_some())
            .collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn a_region_borders_another_whichever_way_their_shared_edge_is_stored() {
    let entities = [
        line("shared", (0.0, 0.0), (1.0, 0.0)),
        line("other", (0.0, 0.0), (0.0, 1.0)),
    ];
    let regions = [
        region(&entities[..1], &[[0.0, 1.0]]),
        region(&entities[..1], &[[1.0, -0.0]]),
        region(&entities[..1], &[[1.0, 2.0]]),
        region(&entities[1..], &[[0.0, 1.0]]),
    ];
    let mut samples: Vec<_> = regions
        .iter()
        .flat_map(|region| sampled(region, (0.5, 0.5)))
        .collect();
    let work = ProfileGeometryWork::new();
    let shares = |samples: &[Sampled<'_>], other| {
        super::share_a_piece(samples, &[0], &[other], &entities, &work, TOLERANCE)
    };
    assert!(shares(&samples, 1));
    assert!(!shares(&samples, 2) && !shares(&samples, 3));
    samples[0].nested = vec![3];
    assert!(shares(&samples, 3));
}

#[test]
fn an_overlap_between_two_heights_of_many_is_found() {
    let levels = 0..=600;
    let point = |u, level: i32| Point2::new(u, f64::from(level));
    let mut left = vec![point(-1.0, 600), point(-1.0, 0)];
    left.extend(levels.clone().map(|level| point(0.0, level)));
    let right = |bump: Option<i32>| {
        let mut ring = vec![point(1.0, 0), point(1.0, 600)];
        for level in levels.clone().rev() {
            if bump == Some(level) {
                ring.extend([point(-0.5, level + 1), point(-0.5, level)]);
            }
            ring.push(point(0.0, level));
        }
        ring
    };
    let disjoint = |right: &[Point2]| {
        super::overlap::interiors_are_disjoint(&[vec![&left], vec![right]], &[], TOLERANCE)
    };
    assert!(disjoint(&right(None)));
    for bump in [300, 301] {
        assert!(!disjoint(&right(Some(bump))), "{bump}");
    }
}

fn straight(start: (f64, f64), end: (f64, f64)) -> super::PlanarSegment {
    super::PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    }
}

#[test]
fn a_shallow_line_above_an_interior_point_is_inside() {
    let pieces = [
        straight((5.0, 0.9), (15.0, 1.1)),
        straight((15.0, 1.1), (-5.0, 1.5)),
        straight((-5.0, 1.5), (-5.0, -2.0)),
        straight((-5.0, -2.0), (5.0, -2.0)),
        straight((5.0, -2.0), (5.0, 0.9)),
    ];
    assert!(super::carrier_pieces_contain(
        &pieces,
        Point2::new(0.0, 0.0),
        1.0
    ));
    assert!(!super::carrier_pieces_contain(
        &pieces,
        Point2::new(100.0, 0.0),
        1.0
    ));
}

#[test]
fn a_shallow_arc_above_an_interior_point_is_inside() {
    let center = Point2::new(10.0, -100.0);
    let radius = 101.2;
    let shoulder = |height: f64| std::f64::consts::PI - ((height - center.v) / radius).asin();
    let start_angle = shoulder(1.15);
    let end_angle = shoulder(0.9);
    let at = |angle: f64| {
        Point2::new(
            center.u + radius * angle.cos(),
            center.v + radius * angle.sin(),
        )
    };
    let start = at(start_angle);
    let end = at(end_angle);
    let pieces = [
        super::PlanarSegment::Arc {
            center,
            radius: PositiveLength::new(radius).unwrap(),
            start_angle,
            end_angle,
        },
        straight((end.u, end.v), (end.u, -2.0)),
        straight((end.u, -2.0), (-5.0, -2.0)),
        straight((-5.0, -2.0), (-5.0, start.v)),
        straight((-5.0, start.v), (start.u, start.v)),
    ];
    assert!(super::carrier_pieces_contain(
        &pieces,
        Point2::new(0.0, 0.0),
        1.0
    ));
    assert!(!super::carrier_pieces_contain(
        &pieces,
        Point2::new(100.0, 0.0),
        1.0
    ));
}

#[test]
fn a_line_through_the_middle_of_a_long_rectangle_enters_it() {
    let work = ProfileGeometryWork::new();
    let context = ctx();
    let enters = |name: &str, height: f64| {
        let edges = polygon(
            name,
            &[(0.0, 0.0), (200.0, 0.0), (200.0, height), (0.0, height)],
        );
        let boundary = edges
            .iter()
            .map(|entity| boundary_use(entity, [0.0, 1.0]))
            .collect();
        let region = SketchProfileRegion::trimmed(boundary, Vec::new()).unwrap();
        let centre = line(name, (0.0, height / 2.0), (200.0, height / 2.0));
        super::overlap::curve_enters_region_interior(
            &centre,
            &[region],
            &edges,
            TOLERANCE,
            &work,
            &context,
        )
        .unwrap()
    };
    assert!(
        enters("wide", 20.0),
        "a centre line of a 200 by 20 rectangle is inside"
    );
    assert!(
        enters("thin", 2.0),
        "a centre line of a 200 by 2 rectangle is inside"
    );
}

#[test]
fn a_line_within_a_chord_of_a_sampled_circle_enters_it() {
    let work = ProfileGeometryWork::new();
    let context = ctx();
    let step = TAU / 64.0;
    let bisector = step / 2.0;
    let enters = |name: &str, gap: f64| {
        let disc = circle("disc", (0.0, 0.0), 1.0);
        let region =
            SketchProfileRegion::trimmed(vec![boundary_use(&disc, [0.0, TAU])], Vec::new())
                .unwrap();
        let radius = bisector.cos() - gap;
        let at = (radius * bisector.cos(), radius * bisector.sin());
        let tangent = (-bisector.sin(), bisector.cos());
        let curve = line(
            name,
            at,
            (at.0 + 1.0e-4 * tangent.0, at.1 + 1.0e-4 * tangent.1),
        );
        super::overlap::curve_enters_region_interior(
            &curve,
            &[region],
            std::slice::from_ref(&disc),
            TOLERANCE,
            &work,
            &context,
        )
        .unwrap()
    };
    assert!(
        !enters("sliver", 5.0e-4),
        "a line in the chord sliver of a sampled circle stays outside"
    );
    assert!(
        enters("deeper", 0.04),
        "a line deeper than the chord error of a sampled circle is inside"
    );
}

#[test]
fn a_clamped_spline_through_the_middle_of_a_wide_rectangle_enters_it() {
    let work = ProfileGeometryWork::new();
    let context = ctx();
    let edges = polygon(
        "wide",
        &[(0.0, 0.0), (200.0, 0.0), (200.0, 20.0), (0.0, 20.0)],
    );
    let boundary = edges
        .iter()
        .map(|entity| boundary_use(entity, [0.0, 1.0]))
        .collect();
    let region = SketchProfileRegion::trimmed(boundary, Vec::new()).unwrap();
    let enters = |name: &str, height: f64| {
        let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, height), Point2::new(200.0, height)],
            None,
            false,
        )
        .unwrap();
        let spline = SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            xy_sketch().id,
            SketchGeometry::Curve(PlanarCurve::Nurbs(curve)),
        );
        super::overlap::curve_enters_region_interior(
            &spline,
            std::slice::from_ref(&region),
            &edges,
            TOLERANCE,
            &work,
            &context,
        )
        .unwrap()
    };
    assert!(
        enters("inside", 10.0),
        "a clamped spline through the middle of a 200 by 20 rectangle is inside"
    );
    assert!(
        !enters("above", 40.0),
        "a clamped spline above a 200 by 20 rectangle stays outside"
    );
}

#[test]
fn a_short_open_edge_between_two_vertices_is_not_a_closed_circle() {
    let corners = [
        (0.0, 0.0),
        (1.0, 0.0),
        (1.0, 1.0),
        (0.0, 1.0),
        (0.5 * TOLERANCE, 0.0),
    ];
    let mut topology = loop_topology(&corners, &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 0)]);
    let full = topology.clone();
    straight_carriers(&mut topology);
    topology.edge_curves.retain(|row| row.entity != 404);
    topology.curve_axes.retain(|row| row.curve != 1404);
    assert!(
        face_cap(&xy_frame(), &topology, CAP, TOLERANCE).is_some(),
        "a short open edge beside a plane must not be treated as a closed edge"
    );

    let mut on_cylinder = full;
    straight_carriers(&mut on_cylinder);
    on_cylinder.edge_curves.retain(|row| row.entity != 404);
    on_cylinder.curve_axes.retain(|row| row.curve != 1404);
    on_cylinder.face_loops.push(AsmHistoricalRelation {
        owner_ref: 101,
        member_refs: vec![201],
    });
    on_cylinder.coedge_topology.push(AsmHistoricalCoedge {
        coedge: 350,
        owner_loop: 201,
        edge: 404,
        next: 0,
        previous: 0,
        radial_next: 0,
    });
    on_cylinder.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: 101,
        carrier: 700,
    });
    on_cylinder.surface_cylinders.push(AsmHistoricalCylinder {
        surface: 700,
        origin: Point3::new(0.25 * TOLERANCE, 0.5, -5.0),
        axis: Vector3::new(0.0, 0.0, 1.0),
        radius: (0.25 * TOLERANCE).hypot(0.5),
    });
    let cap = face_cap(&xy_frame(), &on_cylinder, CAP, TOLERANCE).expect("cap with short edge");
    assert!(
        !cap.pieces.iter().any(|piece| matches!(
            piece,
            super::PlanarSegment::Arc {
                start_angle,
                end_angle,
                ..
            } if ((end_angle - start_angle).abs() - TAU).abs() < 1e-6
        )),
        "a short open edge beside a cylinder must not become a full circle"
    );
}

#[test]
fn a_closed_edge_on_a_cone_about_the_cap_normal_is_a_circle() {
    let make = |axis: Vector3| {
        let mut topology = loop_topology(&[(3.0, 1.0)], &[(0, 0)]);
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: 101,
            member_refs: vec![201],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 350,
            owner_loop: 201,
            edge: 400,
            next: 0,
            previous: 0,
            radial_next: 0,
        });
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: 101,
            carrier: 700,
        });
        topology
            .surface_cones
            .push(cadmpeg_f3d_native::history_records::AsmHistoricalCone {
                surface: 700,
                apex: Point3::new(1.0, 1.0, 0.0),
                axis,
                half_angle: std::f64::consts::FRAC_PI_4,
            });
        topology
            .edge_curves
            .push(AsmHistoricalOptionalCarrierBinding {
                entity: 400,
                carrier: Some(1400),
            });
        topology.curve_axes.push(AsmHistoricalCurveAxis {
            curve: 1400,
            origin: Point3::new(1.0, 1.0, 2.0),
            direction: axis,
        });
        topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
            400,
            Point3::new(-1.0, 1.0, 2.0),
            None,
        ));
        topology
    };
    let cap = face_cap(
        &xy_frame(),
        &make(Vector3::new(0.0, 0.0, 1.0)),
        CAP,
        TOLERANCE,
    )
    .expect("closed edge on a cone about the cap normal");
    let [super::PlanarSegment::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    }] = cap.pieces.as_slice()
    else {
        panic!("one arc piece");
    };
    assert!((center.u - 1.0).abs() < 1e-12 && (center.v - 1.0).abs() < 1e-12);
    assert!((radius.get() - 2.0).abs() < 1e-12);
    assert!(((end_angle - start_angle).abs() - TAU).abs() < 1e-12);
    assert!(face_cap(
        &xy_frame(),
        &make(Vector3::new(1.0, 0.0, 0.0)),
        CAP,
        TOLERANCE,
    )
    .is_none());
}

#[test]
fn a_cap_selection_refuses_when_a_changed_face_at_its_height_has_no_cap() {
    let corners = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
    let sketch = xy_sketch();
    let entities = polygon("gap", &corners);
    let mut before = plane_faces(&[(1, 2.0, vec![corners.to_vec()])]);
    before.curve_axes.clear();
    before.edge_samples.push(AsmHistoricalEdgeSample::compact(
        before.edge_vertices[0].edge,
        Point3::new(1.0, 0.25, 2.0),
        None,
    ));
    let after = plane_faces_from(&[(2, 2.0, vec![corners.to_vec()])], 1000);
    let history = cut_history(before, after);
    let context = ctx();
    let work = ProfileGeometryWork::new();
    let resolution = super::super::ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &context,
    };
    assert!(
        super::cap_profile_selection(&sketch, resolution, (2, 1), None, super::CapPlane::At(2.0))
            .unwrap()
            .is_none(),
        "an unreadable deleted face at the cap height must refuse the selection"
    );
}

#[test]
fn a_cap_selection_compares_the_faces_before_when_a_new_cap_is_only_sampled() {
    let corners = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
    let sketch = xy_sketch();
    let entities = polygon("held", &corners);
    // The face at height 0 keeps the changed planes from being empty.
    let before = plane_faces(&[
        (1, 2.0, vec![corners.to_vec()]),
        (3, 0.0, vec![corners.to_vec()]),
    ]);
    let mut after = plane_faces_from(&[(2, 2.0, vec![corners.to_vec()])], 1000);
    after.curve_axes.clear();
    after.edge_samples.push(AsmHistoricalEdgeSample::compact(
        after.edge_vertices[0].edge,
        Point3::new(1.0, 0.25, 2.0),
        None,
    ));
    let history = cut_history(before, after);
    let context = ctx();
    let work = ProfileGeometryWork::new();
    let resolution = super::super::ScopedExtrudeProfileResolution {
        entities: &entities,
        spatial_entities: &[],
        histories: std::slice::from_ref(&history),
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1e-9,
        profile_work: &work,
        ctx: &context,
    };
    assert!(
        super::cap_profile_selection(&sketch, resolution, (2, 1), None, super::CapPlane::At(2.0))
            .unwrap()
            .is_none(),
        "a region that a face at the cap height held before is not new"
    );
}

#[test]
fn adjacent_arc_regions_with_one_ulp_range_difference_cancel_their_shared_piece() {
    let shared = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#shared-arc").unwrap(),
        xy_sketch().id,
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(2.0).unwrap()).unwrap(),
    );
    let chord = line("shared-chord", (0.0, -2.0), (0.0, 2.0));
    let outer = line("left-outer", (0.0, 2.0), (-2.0, 2.0));
    let shifted_end = f64::from_bits(std::f64::consts::FRAC_PI_2.to_bits() + 1);
    let entities = [shared.clone(), chord.clone(), outer.clone()];
    let mut left = region(
        &[shared.clone(), outer.clone(), chord.clone()],
        &[[0.0, std::f64::consts::FRAC_PI_2], [0.0, 1.0], [0.0, 1.0]],
    );
    let mut right = region(&[shared, chord], &[[0.0, shifted_end], [0.0, 1.0]]);
    right.boundary[0].reversed = true;
    left.boundary[0] = SketchProfileBoundaryUse {
        entity: entities[0].id().clone(),
        parameter_range: DirectedParameterRange::new([0.0, std::f64::consts::FRAC_PI_2]).unwrap(),
        reversed: false,
    };
    right.boundary[0] = SketchProfileBoundaryUse {
        entity: entities[0].id().clone(),
        parameter_range: DirectedParameterRange::new([0.0, shifted_end]).unwrap(),
        reversed: true,
    };
    let work = ProfileGeometryWork::new();
    let pair = [
        Sampled {
            region: &left,
            point: Some(Point2::new(-0.5, 0.5)),
            nested: Vec::new(),
        },
        Sampled {
            region: &right,
            point: Some(Point2::new(0.5, 0.5)),
            nested: Vec::new(),
        },
    ];
    let net = NetOutline::of(&pair, &[0, 1], &entities, &work, TOLERANCE);
    assert!(
        net.uses.iter().all(|use_| use_.entity != *entities[0].id()),
        "NetOutline must cancel shared arc pieces differing by one ulp"
    );
    assert!(
        super::share_a_piece(&pair, &[0], &[1], &entities, &work, TOLERANCE),
        "share_a_piece checked with 1-ulp arc difference"
    );
}
