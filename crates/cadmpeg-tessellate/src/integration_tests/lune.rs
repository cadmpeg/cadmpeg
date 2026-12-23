// SPDX-License-Identifier: Apache-2.0
//! The sphere less a thin lune: a face whose loop runs up one meridian and
//! down a neighbouring one, with both junctions on poles.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{FaceLoops, Sense};
use cadmpeg_ir::CadIr;

use super::face_records::{push_corners, push_face, push_loop, push_side, push_surface};
use super::{area, facing, FACETED_AREA_RATIO};
use crate::plane::dot;
use crate::{Options, Tessellator};

const LUNE_RADIUS: f64 = 2.0;
const LUNE_GAP: f64 = 0.05;

/// The sphere of radius `LUNE_RADIUS` about the origin less the thin lune
/// between the meridians at `u = -LUNE_GAP` and `u = 0`: its one loop runs
/// up the first meridian and down the second, with both junctions on poles.
pub(super) fn sphere_less_a_lune() -> (CadIr, FaceId) {
    use std::f64::consts::{FRAC_PI_2, PI};

    let r = LUNE_RADIUS;
    let mut ir = CadIr::empty();
    let sphere = SphereSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        r,
    )
    .unwrap();
    push_surface(&mut ir, "sphere", SolvedSurfaceGeometry::Sphere(sphere));
    let poles = [Point3::new(0.0, 0.0, -r), Point3::new(0.0, 0.0, r)];
    push_corners(&mut ir, &poles);
    // A meridian at longitude `u` is the circle in the plane through `z`
    // at that longitude, whose parameter runs from the south pole at
    // `3π/2` to the north pole at `5π/2`.
    let meridian = |u: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(u.sin(), -u.cos(), 0.0),
                Vector3::new(u.cos(), u.sin(), 0.0),
                r,
            )
            .unwrap(),
        )
    };
    let sides = [
        (meridian(-LUNE_GAP), Sense::Forward),
        (meridian(0.0), Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, sense)) in sides.into_iter().enumerate() {
        let key = index.to_string();
        ring.push(push_side(
            &mut ir,
            &key,
            "lune",
            geometry,
            [PI + FRAC_PI_2, 2.0 * PI + FRAC_PI_2],
            [0, 1],
            sense,
        ));
    }
    let loop_id = push_loop(&mut ir, "lune", "lune", ring);
    let loops = FaceLoops::unspecified(vec![loop_id]);
    let face = push_face(&mut ir, "lune", "sphere", Sense::Forward, loops);
    (ir, face)
}

/// Going up the meridian at `-LUNE_GAP` and down the one at zero keeps
/// the wide side on the left: the face is the lune of angle
/// `2π - LUNE_GAP`, of area `2 r² (2π - LUNE_GAP)`.
#[test]
fn a_loop_between_two_meridians_bounds_the_side_its_direction_selects() {
    let (ir, face) = sphere_less_a_lune();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face(&face).unwrap();
    let expected = 2.0 * LUNE_RADIUS * LUNE_RADIUS * (std::f64::consts::TAU - LUNE_GAP);
    assert!(
        (area(&mesh) - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {}, expected {expected}",
        area(&mesh)
    );
}

/// Work units that trace the lune's loop and run out during refinement.
const SHORT_WORK: usize = 10_000;

/// A face whose work runs out keeps the mesh refinement reached while that
/// mesh stays on its surface: every triangle of the sphere faces outward.
#[test]
fn a_face_whose_work_runs_out_keeps_an_unfolded_mesh() {
    let (ir, face) = sphere_less_a_lune();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face_within(&face, SHORT_WORK).unwrap();
    for triangle in &mesh.triangles {
        let corner = mesh.positions[triangle[0]];
        let outward = Vector3::new(corner.x, corner.y, corner.z);
        assert!(dot(facing(&mesh, *triangle), outward) > 0.0, "{triangle:?}");
    }
}

/// Under limits so loose that the face takes no interior grid, each first
/// triangle between the two meridians has corners within the chord limit
/// of one another while it spans the far side of the sphere. Refinement
/// still covers the face.
#[test]
fn a_triangle_whose_corners_meet_across_a_thin_gap_still_refines() {
    let (ir, face) = sphere_less_a_lune();
    let options = Options {
        chord: 1.5 * LUNE_RADIUS,
        angle: std::f64::consts::PI,
        ..Options::default()
    };
    let mut tessellator = Tessellator::new(&ir, options);
    let mesh = tessellator.face(&face).unwrap();
    let expected = 2.0 * LUNE_RADIUS * LUNE_RADIUS * (std::f64::consts::TAU - LUNE_GAP);
    assert!(
        area(&mesh) >= 0.25 * expected,
        "area {}, expected {expected}",
        area(&mesh)
    );
}
