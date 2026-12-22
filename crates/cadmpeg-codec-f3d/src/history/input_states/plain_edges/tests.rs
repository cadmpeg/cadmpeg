// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{AsmHistoricalCoedge, AsmHistoricalFaceSample, AsmHistoricalRelation};
use cadmpeg_ir::geometry::analytic::CylinderSurface;

const EDGE: i64 = 7;
const LEVEL: i64 = 1;
const UPRIGHT: i64 = 2;

fn plane(origin: [f64; 3], normal: [f64; 3]) -> HistoricalFaceSurface {
    let [x, y, z] = origin;
    HistoricalFaceSurface::Plane(
        PlaneSurface::try_new(
            Point3::new(x, y, z),
            normal.into(),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    )
}

/// A face of one loop, its surface, and the points inside its boundary edges
/// other than the edge 7.
struct Face {
    face: i64,
    surface: HistoricalFaceSurface,
    reversed: bool,
    /// The number of coedges on the edge 7.
    uses: usize,
    points: Vec<[f64; 3]>,
}

/// The level face at z = 10 with the outward normal +Z, which reaches from
/// the edge 7 at x = 40 to `far`.
fn level(far: f64) -> Face {
    Face {
        face: LEVEL,
        surface: plane([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
        reversed: false,
        uses: 1,
        points: vec![[far, 5.0, 10.0]],
    }
}

/// The upright face at x = 40 with the outward normal +X, which reaches from
/// the edge 7 at z = 10 to `far`. Its surface looks the other way.
fn upright(far: f64) -> Face {
    Face {
        face: UPRIGHT,
        surface: plane([40.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        reversed: true,
        uses: 1,
        points: vec![[40.0, 5.0, far]],
    }
}

fn is_plain(faces: impl IntoIterator<Item = Face>) -> bool {
    let mut coedges = Vec::new();
    let mut loops = Vec::new();
    let mut surfaces = Vec::new();
    let mut edges = vec![(EDGE, [40.0, 5.0, 10.0])];
    for face in faces {
        let owner_loop = 100 + face.face;
        loops.push(AsmHistoricalRelation {
            owner_ref: face.face,
            member_refs: vec![owner_loop],
        });
        let mut own = vec![EDGE; face.uses];
        for point in face.points {
            let edge = 200 + i64::try_from(edges.len()).unwrap();
            edges.push((edge, point));
            own.push(edge);
        }
        for edge in own {
            let coedge = 300 + i64::try_from(coedges.len()).unwrap();
            coedges.push(AsmHistoricalCoedge {
                coedge,
                owner_loop,
                edge,
                next: coedge,
                previous: coedge,
                radial_next: coedge,
            });
        }
        surfaces.push(AsmHistoricalFaceSample {
            face: face.face,
            surface: face.surface,
            reversed: face.reversed,
        });
    }
    let samples = edges.into_iter().map(|(edge, [x, y, z])| {
        crate::test_support::history::edge_sample(edge, Point3::new(x, y, z), None)
    });
    let topology = AsmHistoricalTopology {
        edge_samples: samples.collect::<Vec<_>>().into(),
        coedge_topology: coedges.into(),
        face_loops: loops.into(),
        face_samples: surfaces.into(),
        ..AsmHistoricalTopology::default()
    };
    plain_edges(&topology, &BTreeSet::from([EDGE])).contains(&EDGE)
}

#[test]
fn a_convex_edge_between_two_plane_faces_is_plain() {
    assert!(is_plain([level(0.0), upright(0.0)]));
}

#[test]
fn a_concave_edge_is_not_plain() {
    assert!(!is_plain([level(80.0), upright(20.0)]));
}

/// A face that passes the plane of the other face does not show the side on
/// which it meets the edge.
#[test]
fn an_edge_whose_faces_pass_each_other_is_not_plain() {
    let mut passing = level(0.0);
    passing.points.push([80.0, 30.0, 10.0]);
    assert!(!is_plain([passing, upright(0.0)]));
}

/// Split Face leaves the parts of a face in one plane.
#[test]
fn an_edge_of_a_split_face_is_not_plain() {
    let part = |surface| Face {
        face: 3,
        surface,
        reversed: false,
        uses: 0,
        points: vec![[0.0, 60.0, 10.0]],
    };
    let coplanar = part(plane([5.0, 5.0, 10.0], [0.0, 0.0, 1.0]));
    assert!(!is_plain([level(0.0), upright(0.0), coplanar]));
    let below = part(plane([5.0, 5.0, 0.0], [0.0, 0.0, -1.0]));
    assert!(is_plain([level(0.0), upright(0.0), below]));
}

#[test]
fn an_edge_of_a_curved_face_or_of_one_face_is_not_plain() {
    let mut round = upright(0.0);
    round.surface = HistoricalFaceSurface::Cylinder(
        CylinderSurface::try_new(
            Point3::new(30.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .unwrap(),
    );
    assert!(!is_plain([level(0.0), round]));
    let mut slit = level(0.0);
    slit.uses = 2;
    assert!(!is_plain([slit]));
    assert!(!is_plain([level(0.0)]));
}
