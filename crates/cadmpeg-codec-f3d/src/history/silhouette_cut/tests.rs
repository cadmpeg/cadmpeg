// SPDX-License-Identifier: Apache-2.0
//! Planar cuts between two states, and outlines of surfaces.

use super::{is_planar_cut, outline, Outline};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalFaceSample,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalPlane, AsmHistoricalRelation,
    AsmHistoricalTopology, HistoricalFaceSurface,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::math::{Point3, Vector3};

/// A state of `bodies` bodies whose faces are given by the slot, the token and
/// Design reference of the name, and the height of a plane normal to z.
fn state(bodies: i64, faces: &[(i64, &str, i64, Option<f64>)]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        bodies: (1..=bodies).collect(),
        ..AsmHistoricalTopology::default()
    };
    for &(face, token, reference, height) in faces {
        topology.faces.push(face);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: 100 + face,
        });
        if let Some(height) = height {
            topology.surface_planes.push(AsmHistoricalPlane {
                surface: 100 + face,
                origin: Point3::new(0.0, 0.0, height),
                normal: Vector3::new(0.0, 0.0, 1.0),
            });
        }
        topology
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: face,
                selector: 1,
                token: token.into(),
                token_integer: 0,
                design_references: vec![reference].into(),
                discriminator: 0,
                ordinal: 0,
            });
    }
    topology
}

const SPHERE: (i64, &str, i64, Option<f64>) = (16, "3", 301, None);
const HALF: (i64, &str, i64, Option<f64>) = (20, "3", 301, None);

fn cap(face: i64, height: Option<f64>) -> (i64, &'static str, i64, Option<f64>) {
    (face, "1", 302, height)
}

const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const CENTER: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

fn ball() -> HistoricalFaceSurface {
    HistoricalFaceSurface::Sphere(SphereSurface::try_new(CENTER, Z, X, 8.0).unwrap())
}

fn rod() -> HistoricalFaceSurface {
    HistoricalFaceSurface::Cylinder(CylinderSurface::try_new(CENTER, Z, X, 8.0).unwrap())
}

/// A whole ring around `axis`.
fn ring(axis: Vector3, reference: Vector3) -> HistoricalFaceSurface {
    HistoricalFaceSurface::Torus(TorusSurface::try_new(CENTER, axis, reference, 10.0, 2.0).unwrap())
}

fn sample(face: i64, surface: HistoricalFaceSurface) -> AsmHistoricalFaceSample {
    AsmHistoricalFaceSample {
        face,
        surface,
        reversed: false,
    }
}

/// Two faces of `surface`, each bounded by the edge of a cap at one of
/// `heights`, in a state of `bodies` bodies.
fn capped(
    surface: &HistoricalFaceSurface,
    bodies: i64,
    heights: [Option<f64>; 2],
) -> AsmHistoricalTopology {
    let [first, second] = heights;
    let mut topology = state(bodies, &[SPHERE, HALF, cap(13, first), cap(14, second)]);
    for (face, edge) in [(16, 31), (13, 31), (20, 32), (14, 32)] {
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![200 + face],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 300 + face,
            owner_loop: 200 + face,
            edge,
            next: 300 + face,
            previous: 300 + face,
            radial_next: 300 + face,
        });
    }
    topology.face_samples = vec![sample(16, surface.clone()), sample(20, surface.clone())].into();
    topology
}

#[test]
fn two_bodies_with_caps_in_the_plane_of_the_outline_are_a_planar_cut() {
    let before = state(1, &[SPHERE]);
    let cut = |bodies, heights| is_planar_cut(&before, &capped(&ball(), bodies, heights), Z);
    assert!(cut(2, [Some(0.0), Some(0.0)]));
    assert!(!cut(1, [Some(0.0), Some(0.0)]));
    assert!(!cut(2, [Some(0.0), Some(1.0)]));
    assert!(!cut(2, [Some(0.0), None]));
    assert!(!is_planar_cut(&before, &state(2, &[SPHERE, HALF]), Z));
}

#[test]
fn caps_in_a_plane_that_does_not_hold_the_outline_are_no_planar_cut() {
    let before = state(1, &[SPHERE]);
    let center = capped(&ball(), 2, [Some(0.0); 2]);
    let above = capped(&ball(), 2, [Some(1.0); 2]);
    assert!(is_planar_cut(&before, &center, Z));
    assert!(!is_planar_cut(&before, &center, X));
    assert!(!is_planar_cut(&before, &above, Z));
}

#[test]
fn a_piece_must_fix_the_plane_and_have_a_read_outline() {
    let before = state(1, &[SPHERE]);
    let mut cut = capped(&rod(), 2, [Some(0.0); 2]);
    assert!(!is_planar_cut(&before, &cut, Z));
    cut.face_samples = vec![sample(16, ball()), sample(20, rod())].into();
    assert!(is_planar_cut(&before, &cut, Z));
    cut.face_samples = vec![sample(16, ball())].into();
    assert!(!is_planar_cut(&before, &cut, Z));
}

#[test]
fn a_ring_is_cut_by_the_plane_of_its_outline_along_its_axis_alone() {
    let before = state(1, &[SPHERE]);
    let along = capped(&ring(Z, X), 2, [Some(0.0); 2]);
    let across = capped(&ring(X, Z), 2, [Some(0.0); 2]);
    assert!(is_planar_cut(&before, &along, Z));
    assert!(!is_planar_cut(&before, &across, Z));
}

#[test]
fn an_inclined_flat_face_neither_fixes_nor_blocks_the_plane() {
    let before = state(1, &[SPHERE]);
    let normal = (X + Z).unit().unwrap();
    let reference = (X - Z).unit().unwrap();
    let flat =
        HistoricalFaceSurface::Plane(PlaneSurface::try_new(CENTER, normal, reference).unwrap());
    let mut cut = capped(&flat, 2, [Some(0.0); 2]);
    assert!(!is_planar_cut(&before, &cut, Z));
    cut.face_samples = vec![sample(16, ball()), sample(20, flat)].into();
    assert!(is_planar_cut(&before, &cut, Z));
}

/// `surface` has an outline along `direction` in the plane through `through`
/// with a normal along `along`.
fn assert_outline(
    surface: &HistoricalFaceSurface,
    direction: Vector3,
    through: Point3,
    along: Vector3,
) {
    let Outline::Plane {
        through: point,
        along: normal,
    } = outline(surface, direction.unit().unwrap())
    else {
        panic!("one plane: {surface:?}")
    };
    assert!(point.vector_from(through).norm() < 1.0e-9, "{point:?}");
    let error = normal.as_raw().cross(along.unit().unwrap()).norm();
    assert!(error < 1.0e-9, "{normal:?}");
}

#[test]
fn an_outline_lies_where_the_normal_is_perpendicular_to_the_direction() {
    let slanted = X + Z;
    let base = HistoricalFaceSurface::Plane(PlaneSurface::try_new(CENTER, Z, X).unwrap());
    assert_eq!(outline(&base, X), Outline::Everywhere);
    assert_eq!(outline(&base, Z), Outline::Nowhere);
    assert_eq!(outline(&base, slanted.unit().unwrap()), Outline::Nowhere);

    assert_outline(&ball(), slanted, CENTER, slanted);

    assert_eq!(outline(&rod(), Z), Outline::Everywhere);
    assert_outline(&rod(), slanted, CENTER, X);

    // Half angle 30 degrees, apex 1 below the origin of the frame. Along
    // (2, 0, 1) the normals (cos u, sin u, -tan 30) of the outline have
    // cos u = tan 30 / 2, so the plane goes through the apex with
    // x = z / 6 above it.
    let slope = 1.0 / 3.0_f64.sqrt();
    let cone = |ratio| {
        HistoricalFaceSurface::Cone(
            ConeSurface::try_new(CENTER, Z, X, slope, ratio, slope.atan()).unwrap(),
        )
    };
    let apex = Point3::new(0.0, 0.0, -1.0);
    assert_outline(&cone(1.0), X, apex, X);
    assert_outline(
        &cone(1.0),
        Vector3::new(2.0, 0.0, 1.0),
        apex,
        Vector3::new(6.0, 0.0, -1.0),
    );
    assert_eq!(outline(&cone(0.5), X), Outline::Unread);

    let ring = ring(Z, X);
    assert_outline(&ring, Z, CENTER, Z);
    assert_eq!(outline(&ring, X), Outline::Unread);
    assert_eq!(outline(&ring, slanted.unit().unwrap()), Outline::Unread);
}
