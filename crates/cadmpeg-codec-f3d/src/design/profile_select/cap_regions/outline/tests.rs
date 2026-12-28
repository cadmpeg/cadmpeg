// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalEdgeSample, AsmHistoricalPlane, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalTopology,
};

const DISC: i64 = 1;
const WALL: i64 = 2;
const EDGE: i64 = 10;
const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

/// A disc at height zero whose edge is one end of a cylinder of the radius 2.
/// The other end is at `far`.
fn disc_on_a_cylinder(far: f64) -> AsmHistoricalTopology {
    let binding = |entity, carrier| AsmHistoricalCarrierBinding { entity, carrier };
    let mut topology = AsmHistoricalTopology {
        faces: vec![DISC, WALL].into(),
        face_surfaces: vec![binding(DISC, 101), binding(WALL, 102)].into(),
        surface_planes: vec![AsmHistoricalPlane {
            surface: 101,
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: UP,
        }]
        .into(),
        surface_cylinders: vec![AsmHistoricalCylinder {
            surface: 102,
            origin: Point3::new(0.0, 0.0, 7.0),
            axis: UP,
            radius: 2.0,
        }]
        .into(),
        face_loops: vec![
            AsmHistoricalRelation {
                owner_ref: DISC,
                member_refs: vec![21],
            },
            AsmHistoricalRelation {
                owner_ref: WALL,
                member_refs: vec![22, 23],
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    for (loop_, coedge, edge) in [(21, 31, EDGE), (22, 32, EDGE), (23, 33, EDGE + 1)] {
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: vec![coedge],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge,
            owner_loop: loop_,
            edge,
            next: coedge,
            previous: coedge,
            radial_next: coedge,
        });
    }
    for (edge, height) in [(EDGE, 0.0), (EDGE + 1, far)] {
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge,
            start_vertex: edge + 30,
            end_vertex: edge + 30,
        });
        topology.vertex_points.push(binding(edge + 30, edge + 50));
        topology.point_positions.push(AsmHistoricalPoint {
            point: edge + 50,
            position: Point3::new(2.0, 0.0, height),
        });
        topology.edge_samples.push(AsmHistoricalEdgeSample::compact(
            edge,
            Point3::new(-2.0, 0.0, height),
            None,
        ));
    }
    topology
}

fn runs_up(far: f64) -> Option<bool> {
    let topology = disc_on_a_cylinder(far);
    wall_runs_along(
        &HistoricalTopologyIndex::new(&topology),
        (DISC, EDGE),
        UP,
        1e-6,
    )
}

#[test]
fn a_cylinder_lies_on_the_side_of_its_other_end() {
    assert_eq!(runs_up(5.0), Some(true));
    assert_eq!(runs_up(-5.0), Some(false));
}

#[test]
fn a_cylinder_across_the_direction_is_no_wall() {
    let topology = disc_on_a_cylinder(5.0);
    let index = HistoricalTopologyIndex::new(&topology);
    let across = Vector3::new(1.0, 0.0, 0.0);
    assert_eq!(wall_runs_along(&index, (DISC, EDGE), across, 1e-6), None);
}

#[test]
fn the_outline_of_a_disc_is_one_circle() {
    let topology = disc_on_a_cylinder(5.0);
    let frame =
        SketchFrame::new(Point3::new(0.0, 0.0, 3.0), UP, Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let loops = outline(frame, &HistoricalTopologyIndex::new(&topology), DISC, 1e-6).unwrap();
    let [ring] = &loops[..] else {
        panic!("one loop")
    };
    let [OutlineEdge {
        edge: EDGE,
        piece: piece @ PlanarSegment::Arc { radius, .. },
    }] = &ring[..]
    else {
        panic!("one arc")
    };
    assert!((radius.get() - 2.0).abs() < 1e-12);
    let area = [vec![*piece]];
    assert!(within(Point2::new(1.0, 1.0), &area));
    assert!(!within(Point2::new(3.0, 0.0), &area));
}

#[test]
fn an_edge_with_its_middle_beside_zero_crosses_it_once() {
    let points = [-15.0, 0.0, 15.0].map(|x| Point3::new(x, 0.0, 0.0));
    let plane = Across::Plane {
        origin: Point3::new(0.0, 0.0, 0.0),
        along: Vector3::new(1.0, 0.0, 0.0),
    };
    let cylinder = Across::Cylinder {
        origin: Point3::new(0.0, 0.0, 0.0),
        axes: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)],
        from: 0.0,
    };
    for middle in [-4.0e-17, 0.0, 4.0e-17] {
        for (across, end) in [(&plane, 15.0), (&cylinder, 1.25)] {
            for sign in [-1.0, 1.0] {
                let placed = [(-end * sign, -3.0), (middle, -3.0), (end * sign, -3.0)];
                assert_eq!(
                    across.crossings(points, placed, 1e-6),
                    [-3.0],
                    "{middle} {end}"
                );
            }
        }
    }
    let behind = [(2.5, -3.0), (-3.0, -3.0), (-2.5, -3.0)];
    assert!(cylinder.crossings(points, behind, 1e-6).is_empty());
}
