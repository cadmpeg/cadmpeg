// SPDX-License-Identifier: Apache-2.0

use super::super::{PlaneFrame, Wall};
use super::{surface_hull, Section};
use crate::design::test_support::empty_sketch;
use cadmpeg_f3d_native::history_records::{HistoricalFaceSurface, SharedHistoricalNurbsSurface};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use std::rc::Rc;

const TOLERANCE: f64 = 1.0e-6;

fn frame() -> PlaneFrame {
    PlaneFrame::of_sketch(&empty_sketch(
        SketchId::mint("synthetic:test:sketch#curved-wall").unwrap(),
    ))
}

/// A surface from the parabola with the poles (0, 0), (1, 2), (2, 0) at height 0
/// to its copy at height 3, moved by `lean` along x there. `weights` are those of
/// the two rows of poles.
fn arched(lean: f64, weights: Option<[[f64; 3]; 2]>) -> HistoricalFaceSurface {
    let poles = [(0.0, 0.0), (1.0, 2.0), (2.0, 0.0)];
    let rows = poles.map(|(x, y)| vec![Point3::new(x, y, 0.0), Point3::new(x + lean, y, 3.0)]);
    let weights = weights.map(|[low, high]| {
        low.into_iter()
            .zip(high)
            .map(|(low, high)| vec![low, high])
            .collect()
    });
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows.to_vec(), weights),
        false,
    )
    .unwrap();
    HistoricalFaceSurface::Nurbs(SharedHistoricalNurbsSurface(std::sync::Arc::new(surface)))
}

fn section(surface: &HistoricalFaceSurface) -> Option<Section> {
    Section::of(surface, &frame(), TOLERANCE)
}

/// The ends and the farthest y of the chords between two points.
fn way(section: &Section, ends: [(f64, f64); 2], interior: Option<(f64, f64)>) -> Option<f64> {
    let point = |(u, v): (f64, f64)| Point2::new(u, v);
    let chords = section.chords_between(ends.map(point), interior.map(point), TOLERANCE, 10_000)?;
    chords
        .iter()
        .map(|chord| chord.ends().0.v)
        .reduce(|a, b| if a.abs() > b.abs() { a } else { b })
}

#[test]
fn a_spline_surface_along_the_normal_has_a_section() {
    let wall = section(&arched(0.0, None)).unwrap();
    assert!(wall.passes(Point2::new(1.0, 1.0), TOLERANCE));
    assert!(!wall.passes(Point2::new(1.0, 1.1), TOLERANCE));
    let top = way(&wall, [(2.0, 0.0), (0.0, 0.0)], None).unwrap();
    assert!((top - 1.0).abs() < 1.0e-2, "{top}");
    assert_eq!(way(&wall, [(0.0, 0.0), (5.0, 0.0)], None), None);
}

/// A plane wall or a cylinder wall whose corners lie on the section is another
/// wall.
#[test]
fn a_curved_wall_holds_another_curved_wall_alone() {
    let wall = || Wall::Curved(Rc::new(section(&arched(0.0, None)).unwrap()));
    let corners = [(0.0, 0.0), (2.0, 0.0)].map(|(u, v)| Point2::new(u, v));
    let plane = Wall::Plane {
        at: corners[0],
        normal: Vector3::new(0.0, 1.0, 0.0),
    };
    let cylinder = Wall::Cylinder {
        center: Point2::new(1.0, 0.0),
        radius: 1.0,
    };
    assert!(wall().holds_curved(&wall(), &corners, TOLERANCE));
    let off = [corners[0], Point2::new(2.0, 0.1)];
    assert!(!wall().holds_curved(&wall(), &off, TOLERANCE));
    for new in [plane, cylinder] {
        assert!(!wall().holds_curved(&new, &corners, TOLERANCE));
    }
}

#[test]
fn a_spline_surface_that_leans_has_no_section() {
    assert!(section(&arched(1.0e-3, None)).is_none());
}

#[test]
fn the_rows_of_a_wall_have_proportional_weights() {
    let low = [1.0, 0.5, 1.0];
    assert!(section(&arched(0.0, Some([low, low.map(|weight| 3.0 * weight)]))).is_some());
    assert!(section(&arched(0.0, Some([low, [1.0, 0.6, 1.0]]))).is_none());
}

/// The cylinder with the radii 2 along y and 1 along x.
fn elliptical(half_angle: f64) -> HistoricalFaceSurface {
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        2.0,
        0.5,
        half_angle,
    );
    HistoricalFaceSurface::Cone(cone.unwrap())
}

#[test]
fn an_edge_on_an_elliptical_cylinder_runs_through_its_interior_point() {
    let wall = section(&elliptical(0.0)).unwrap();
    assert!(wall.passes(Point2::new(-1.0, 0.0), TOLERANCE));
    let ends = [(1.0, 0.0), (0.0, 2.0)];
    let inner = (0.5_f64.sqrt(), 2.0_f64.sqrt());
    let short = way(&wall, ends, Some(inner)).unwrap();
    assert!((0.0..=2.0 + TOLERANCE).contains(&short), "{short}");
    assert!(section(&elliptical(0.1)).is_none());
}

/// The section starts at (0, 2), so the long way and the whole turn run over its
/// start.
#[test]
fn an_edge_runs_over_the_start_of_a_closed_section() {
    let wall = section(&elliptical(0.0)).unwrap();
    let ends = [(1.0, 0.0), (-1.0, 0.0)];
    let farthest = |interior| way(&wall, ends, Some(interior)).unwrap();
    assert!((farthest((0.0, 2.0)) - 2.0).abs() < TOLERANCE);
    assert!((farthest((0.0, -2.0)) + 2.0).abs() < 1.0e-2);
    assert_eq!(way(&wall, ends, None), None);
    let whole = way(&wall, [(1.0, 0.0); 2], None).unwrap();
    assert!((whole.abs() - 2.0).abs() < 1.0e-2);
}

#[test]
fn the_poles_of_a_spline_surface_bound_it_when_their_weights_are_positive() {
    let hull = surface_hull(&arched(0.5, None)).unwrap();
    let highest = hull.iter().map(|point| point.y).fold(0.0, f64::max);
    assert_eq!((hull.len(), highest), (6, 2.0));
    let low = [1.0, -0.5, 1.0];
    assert_eq!(surface_hull(&arched(0.0, Some([low, low]))), None);
    assert_eq!(surface_hull(&elliptical(0.0)), None);
}
