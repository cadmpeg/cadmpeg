// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::{Point3, Vector3};

use super::*;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalFaceSense,
    AsmHistoricalPlane, AsmHistoricalPoint, AsmHistoricalRelation,
};

const TOLERANCES: (f64, f64) = (1.0e-6, 1.0e-9);

fn point(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn relation(owner_ref: i64, member_refs: &[i64]) -> AsmHistoricalRelation {
    AsmHistoricalRelation {
        owner_ref,
        member_refs: member_refs.to_vec(),
    }
}

/// A triangular face `face` on the plane through the origin with the normal
/// `normal`. Its vertices are `corners`; vertex `n` is point `n + 100`.
fn add_face(
    topology: &mut AsmHistoricalTopology,
    face: i64,
    normal: Vector3,
    forward: bool,
    corners: [Point3; 3],
) {
    let surface = face + 1000;
    let face_loop = face + 2000;
    topology.faces.push(face);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: face,
        carrier: surface,
    });
    topology.surface_planes.push(AsmHistoricalPlane {
        surface,
        origin: point(0.0, 0.0, 0.0),
        normal,
    });
    topology
        .face_senses
        .push(AsmHistoricalFaceSense { face, forward });
    topology.face_loops.push(relation(face, &[face_loop]));
    let coedges = [face + 3000, face + 3001, face + 3002];
    topology.loop_coedges.push(relation(face_loop, &coedges));
    for (index, corner) in corners.into_iter().enumerate() {
        let offset = i64::try_from(index).unwrap();
        let vertex = face + 4000 + offset;
        let next = face + 4000 + (offset + 1) % 3;
        let edge = face + 5000 + offset;
        let carrier = vertex + 100;
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: coedges[index],
            owner_loop: face_loop,
            edge,
            next: coedges[(index + 1) % 3],
            previous: coedges[(index + 2) % 3],
            radial_next: coedges[index],
        });
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge,
            start_vertex: vertex,
            end_vertex: next,
        });
        topology.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: vertex,
            carrier,
        });
        topology.point_positions.push(AsmHistoricalPoint {
            point: carrier,
            position: corner,
        });
    }
}

fn plane_z() -> Vector3 {
    Vector3::new(0.0, 0.0, 1.0)
}

fn along_x() -> (Point3, Vector3) {
    (point(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
}

fn above_axis() -> [Point3; 3] {
    [
        point(0.0, 1.0, 0.0),
        point(2.0, 1.0, 0.0),
        point(2.0, 3.0, 0.0),
    ]
}

fn below_axis() -> [Point3; 3] {
    [
        point(0.0, -1.0, 0.0),
        point(2.0, -1.0, 0.0),
        point(2.0, -3.0, 0.0),
    ]
}

fn topology(normal: Vector3, forward: bool, corners: [Point3; 3]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    add_face(&mut topology, 10, normal, forward, corners);
    topology
}

#[test]
fn a_face_on_the_positive_side_is_turned_by_the_axis_as_stored() {
    // A right-handed turn about +x carries +y toward +z, the outward normal.
    let topology = topology(plane_z(), true, above_axis());
    assert_eq!(
        against(&topology, &[10], along_x(), false, TOLERANCES),
        Some(false)
    );
}

#[test]
fn a_face_on_the_negative_side_runs_against_the_axis() {
    let topology = topology(plane_z(), true, below_axis());
    assert_eq!(
        against(&topology, &[10], along_x(), false, TOLERANCES),
        Some(true)
    );
}

#[test]
fn a_reversed_turn_exchanges_the_sides() {
    let topology = topology(plane_z(), true, above_axis());
    assert_eq!(
        against(&topology, &[10], along_x(), true, TOLERANCES),
        Some(true)
    );
}

#[test]
fn a_reversed_face_sense_turns_toward_the_other_side_of_the_plane() {
    let topology = topology(plane_z(), false, above_axis());
    assert_eq!(
        against(&topology, &[10], along_x(), false, TOLERANCES),
        Some(true)
    );
}

#[test]
fn an_axis_through_the_plane_gives_no_side() {
    let topology = topology(plane_z(), true, above_axis());
    let axis = (point(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(against(&topology, &[10], axis, false, TOLERANCES), None);
}

#[test]
fn a_face_that_crosses_the_axis_gives_no_side() {
    let topology = topology(
        plane_z(),
        true,
        [
            point(0.0, -1.0, 0.0),
            point(2.0, 1.0, 0.0),
            point(2.0, 3.0, 0.0),
        ],
    );
    assert_eq!(
        against(&topology, &[10], along_x(), false, TOLERANCES),
        None
    );
}

#[test]
fn a_face_that_touches_the_axis_takes_its_side_from_its_other_points() {
    let topology = topology(
        plane_z(),
        true,
        [
            point(0.0, 0.0, 0.0),
            point(2.0, 0.0, 0.0),
            point(2.0, 2.0, 0.0),
        ],
    );
    assert_eq!(
        against(&topology, &[10], along_x(), false, TOLERANCES),
        Some(false)
    );
}

#[test]
fn faces_with_different_normals_give_no_side() {
    let mut topology = topology(plane_z(), true, above_axis());
    add_face(
        &mut topology,
        11,
        Vector3::new(0.0, 1.0, 0.0),
        true,
        [
            point(0.0, 0.0, 1.0),
            point(2.0, 0.0, 1.0),
            point(2.0, 0.0, 3.0),
        ],
    );
    assert_eq!(
        against(&topology, &[10, 11], along_x(), false, TOLERANCES),
        None
    );
}

#[test]
fn a_face_that_is_not_in_the_state_gives_no_side() {
    let topology = topology(plane_z(), true, above_axis());
    assert_eq!(
        against(&topology, &[99], along_x(), false, TOLERANCES),
        None
    );
}
