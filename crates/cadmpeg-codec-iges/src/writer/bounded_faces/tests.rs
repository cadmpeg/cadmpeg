// SPDX-License-Identifier: Apache-2.0
//! Which loop of an unclassified face becomes the outer loop.

use super::{classified_loops, doubled_area, encloses, joined};
use crate::test_support::test_drawing_and_trimming::trimmed_plane_with_inner_loop_file;
use crate::test_support::test_surface_fixtures::bounded_plane_file;
use crate::test_support::{decode, with_desktop_context};
use crate::IgesVersion;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::LoopId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{FaceBoundary, FaceLoops};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::losses::charged;
use std::f64::consts::TAU;

const ASSUMED: &str = "iges/writer.loop-classification-assumed";

fn classified(ir: &CadIr, version: IgesVersion) -> (CadIr, Vec<LossNote>) {
    with_desktop_context(|ctx| {
        let (classified, losses) =
            classified_loops(ctx, ir, version).expect("the loops are classified");
        (classified.into_owned(), losses)
    })
}

/// The unit square face with a square hole, whose loops are unclassified and
/// stored inner loop first, and its outer and inner loop.
fn unclassified_annulus() -> (CadIr, LoopId, LoopId) {
    let mut ir = decode(trimmed_plane_with_inner_loop_file()).ir().clone();
    let face = &mut ir.geometry.faces[0];
    let Some(FaceBoundary::Classified { outer, inner }) = face.loops.boundary() else {
        panic!("the source classifies its loops");
    };
    let (outer, inner) = (outer.clone(), inner[0].clone());
    face.loops = FaceLoops::unspecified(vec![inner.clone(), outer.clone()]);
    (ir, outer, inner)
}

#[test]
fn the_only_loop_of_a_face_is_its_outer_loop() {
    let ir = decode(bounded_plane_file()).ir().clone();
    let only = ir.geometry.loops[0].id.clone();
    assert_eq!(
        ir.geometry.faces[0].loops,
        FaceLoops::unspecified(vec![only.clone()])
    );
    let (written, losses) = classified(&ir, IgesVersion::V4_0);
    assert_eq!(
        written.geometry.faces[0].loops,
        FaceLoops::classified(only, Vec::new())
    );
    let notes = charged(&losses, ASSUMED);
    assert_eq!(notes.len(), 1, "{losses:#?}");
    assert!(
        notes[0].contains(ir.geometry.faces[0].id.as_str()),
        "{notes:?}"
    );
}

#[test]
fn the_loop_that_encloses_the_rest_on_a_plane_is_the_outer_loop() {
    let (ir, outer, inner) = unclassified_annulus();
    let (written, losses) = classified(&ir, IgesVersion::V4_0);
    assert_eq!(
        written.geometry.faces[0].loops,
        FaceLoops::classified(outer, vec![inner])
    );
    assert_eq!(charged(&losses, ASSUMED).len(), 1, "{losses:#?}");
}

/// The annulus of [`unclassified_annulus`] with its parameter curves on a
/// cylinder.
fn annulus_on_a_cylinder() -> (CadIr, LoopId, LoopId) {
    let (mut ir, outer, inner) = unclassified_annulus();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("a cylinder"),
    ));
    (ir, outer, inner)
}

#[test]
fn parameter_curves_name_the_outer_loop_on_a_curved_support() {
    let (ir, outer, inner) = annulus_on_a_cylinder();
    let (written, losses) = classified(&ir, IgesVersion::V4_0);
    assert_eq!(
        written.geometry.faces[0].loops,
        FaceLoops::classified(outer, vec![inner])
    );
    assert_eq!(charged(&losses, ASSUMED).len(), 1, "{losses:#?}");
}

#[test]
fn several_loops_on_a_curved_support_without_parameter_curves_stay_unclassified() {
    let (mut ir, _, _) = annulus_on_a_cylinder();
    for coedge in &mut ir.geometry.coedges {
        coedge.pcurves.clear();
    }
    let (written, losses) = classified(&ir, IgesVersion::V4_0);
    assert_eq!(written.geometry.faces[0].loops, ir.geometry.faces[0].loops);
    assert!(losses.is_empty(), "{losses:#?}");
}

/// The axis-parallel square of side `side` with its low corner at
/// `(low, low)`.
fn square(low: f64, side: f64) -> Vec<Point2> {
    let high = low + side;
    vec![
        Point2::new(low, low),
        Point2::new(high, low),
        Point2::new(high, high),
        Point2::new(low, high),
    ]
}

#[test]
fn a_larger_polygon_encloses_only_the_polygons_in_it() {
    let large = square(0.0, 4.0);
    assert!(encloses(&large, &square(1.0, 1.0)));
    assert!(!encloses(&large, &square(5.0, 1.0)));
    assert!(!encloses(&square(1.0, 1.0), &large));
}

#[test]
fn a_polygon_that_touches_another_one_at_a_corner_is_not_in_it() {
    assert!(!encloses(&square(0.0, 4.0), &square(4.0, 1.0)));
    assert!(encloses(&square(0.0, 4.0), &square(0.0, 1.0)));
}

/// The first chain runs against the loop, and the rest follow it.
#[test]
fn chains_join_from_either_end_into_one_closed_polygon() {
    let corners = square(0.0, 2.0);
    let side = |from: usize, to: usize| vec![corners[from], corners[to]];
    let chains = [side(1, 0), side(1, 2), side(2, 3), side(0, 3)];
    assert_eq!(joined(&chains, false), None);
    let polygon = joined(&chains, true).expect("the chains close");
    assert!((doubled_area(&polygon) - 8.0).abs() <= f64::EPSILON * 8.0);
}

/// A loop once about a periodic support ends a turn after its start.
#[test]
fn a_chain_about_a_periodic_support_does_not_close() {
    let about = vec![Point2::new(0.0, 1.0), Point2::new(TAU, 1.0)];
    assert_eq!(joined(&[about], false), None);
}

#[test]
fn a_version_with_bounded_surfaces_keeps_the_loops_unclassified() {
    let (ir, _, _) = unclassified_annulus();
    for version in IgesVersion::ALL
        .into_iter()
        .filter(|version| *version != IgesVersion::V4_0)
    {
        let (written, losses) = classified(&ir, version);
        assert_eq!(written, ir, "{version:?}");
        assert!(losses.is_empty(), "{version:?}: {losses:#?}");
    }
}

#[test]
fn a_loop_with_most_of_its_boundary_inside_still_crosses_the_outer_loop() {
    let outer = square(0.0, 4.0);
    let crossing = vec![
        Point2::new(1.0, 1.0),
        Point2::new(3.0, 1.0),
        Point2::new(3.0, 3.0),
        Point2::new(4.1, 3.0),
        Point2::new(3.0, 3.1),
        Point2::new(1.0, 3.0),
    ];
    assert!(!encloses(&outer, &crossing));
}

#[test]
fn sides_that_cross_a_concavity_are_not_enclosed() {
    let outer = vec![
        Point2::new(0.0, 0.0),
        Point2::new(4.0, 0.0),
        Point2::new(4.0, 4.0),
        Point2::new(2.0, 2.0),
        Point2::new(0.0, 4.0),
    ];
    assert!(!encloses(&outer, &square(0.5, 3.0)));
    assert!(!encloses(&outer, &outer));
}
