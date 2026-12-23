// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::geometry::{
    atomic_sketch_regions, closed_sketch_profiles, point_in_polygon, profile_nesting,
    signed_polygon_area, trimmed_sketch_region, AtomicSketchRegion, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileBoundaryUse;
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};
use std::f64::consts::{FRAC_PI_2, PI};

const TOLERANCE: f64 = 1.0e-6;
const ROUNDING_TOLERANCE: f64 = 1.0e-9;
/// Bound of the area between an ellipse and the polyline that samples it.
const SAMPLED_AREA_TOLERANCE: f64 = 0.1;
const NODE_ANGLE_TOLERANCE: f64 = 1.0e-5;

/// An ellipse about `center` with radii 10 and 5 whose major axis has the
/// angle `turn`.
fn ellipse(center: (f64, f64), turn: f64, range: Option<[f64; 2]>) -> SketchGeometry {
    SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(center.0, center.1)).unwrap(),
        major: UnitVector2::new([turn.cos(), turn.sin()]).unwrap(),
        radii: [10.0, 5.0].map(|radius| PositiveLength::try_from(radius).unwrap()),
        range: range.map(|range| range.map(|angle| Angle::new(angle).unwrap())),
    })
}

fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

/// A Sketch of `curves` with its closed loops. Curve `n` has the identity `n`.
fn sketch(curves: Vec<SketchGeometry>) -> (Sketch, Vec<SketchEntity>) {
    let id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entities = curves
        .into_iter()
        .enumerate()
        .map(|(index, geometry)| SketchEntity::new(curve(index), id.clone(), geometry))
        .collect::<Vec<_>>();
    let profiles = crate::test_support::with_decode_context(|ctx| {
        closed_sketch_profiles(ctx, &id, &entities, TOLERANCE)
    })
    .unwrap()
    .profiles;
    let sketch = Sketch {
        id,
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles,
        native_ref: None,
    };
    (sketch, entities)
}

fn curve(index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#curve-{index}")).unwrap()
}

/// The curves of each loop of `sketch`.
fn loops(sketch: &Sketch) -> Vec<Vec<SketchEntityId>> {
    let ids = |profile: &Vec<crate::design::sketches::SketchEntityUse>| {
        let mut ids = profile
            .iter()
            .map(|use_| use_.entity.clone())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    };
    sketch.profiles.iter().map(ids).collect()
}

fn faces(sketch: &Sketch, entities: &[SketchEntity]) -> Vec<AtomicSketchRegion> {
    crate::test_support::with_decode_context(|ctx| {
        atomic_sketch_regions(
            sketch,
            entities,
            TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .expect("an arrangement of the Sketch")
}

fn assert_near(left: Point2, right: Point2, tolerance: f64) {
    assert!(
        point_distance(left, right) <= tolerance,
        "{left:?} is not {right:?}"
    );
}

#[test]
fn a_whole_ellipse_and_a_half_ellipse_with_its_chord_are_loops() {
    let (whole, _) = sketch(vec![ellipse((0.0, 0.0), 0.0, None)]);
    assert_eq!(loops(&whole), [[curve(0)]]);
    let (half, _) = sketch(vec![
        ellipse((0.0, 0.0), 0.0, Some([0.0, PI])),
        line((-10.0, 0.0), (10.0, 0.0)),
    ]);
    assert_eq!(loops(&half), [[curve(0), curve(1)]]);
}

/// A bulge on one side of a rectangle shares two corners with it. The
/// rectangle stays a loop, and the bulge is a second one.
#[test]
fn an_elliptical_arc_divides_a_branched_component() {
    let (sketch, _) = sketch(vec![
        line((-10.0, 0.0), (10.0, 0.0)),
        line((10.0, 0.0), (10.0, -4.0)),
        line((10.0, -4.0), (-10.0, -4.0)),
        line((-10.0, -4.0), (-10.0, 0.0)),
        ellipse((0.0, 0.0), 0.0, Some([0.0, PI])),
    ]);
    let mut loops = loops(&sketch);
    loops.sort_by_key(Vec::len);
    assert_eq!(
        loops,
        [
            vec![curve(0), curve(4)],
            vec![curve(0), curve(1), curve(2), curve(3)],
        ]
    );
}

/// Loop 1 lies inside the rectangle, and loop 0 lies beside it.
#[test]
fn an_ellipse_nests_in_a_rectangle_and_lies_apart_from_another() {
    let mut curves = vec![
        ellipse((40.0, 0.0), 0.3, None),
        ellipse((0.0, 0.0), 0.3, None),
    ];
    curves.extend([
        line((-12.0, -8.0), (12.0, -8.0)),
        line((12.0, -8.0), (12.0, 8.0)),
        line((12.0, 8.0), (-12.0, 8.0)),
        line((-12.0, 8.0), (-12.0, -8.0)),
    ]);
    let (sketch, entities) = sketch(curves);
    let rectangle = vec![curve(2), curve(3), curve(4), curve(5)];
    assert_eq!(loops(&sketch), [vec![curve(0)], vec![curve(1)], rectangle]);
    assert_eq!(
        profile_nesting(&sketch, &entities, TOLERANCE),
        Some(vec![vec![], vec![], vec![1]])
    );
}

/// A line that crosses a turned ellipse through its centre along the minor
/// axis divides it into two halves.
#[test]
fn a_line_divides_a_whole_ellipse_into_two_faces() {
    let turn = 0.4_f64;
    let far = Point2::new(-8.0 * turn.sin(), 8.0 * turn.cos());
    let center = (3.0, -2.0);
    let (sketch, entities) = sketch(vec![
        ellipse(center, turn, None),
        line(
            (center.0 - far.u, center.1 - far.v),
            (center.0 + far.u, center.1 + far.v),
        ),
    ]);
    let faces = faces(&sketch, &entities);
    let half = 25.0 * PI;
    let sides = [6.0, -6.0].map(|along| {
        let point = Point2::new(center.0 + along * turn.cos(), center.1 + along * turn.sin());
        let held = faces
            .iter()
            .filter(|face| point_in_polygon(point, &face.polyline))
            .collect::<Vec<_>>();
        let [face] = held.as_slice() else {
            panic!("one face holds {point:?}");
        };
        let area = signed_polygon_area(&face.polyline);
        assert!((area - half).abs() < SAMPLED_AREA_TOLERANCE, "{area}");
        face.boundary
            .iter()
            .find(|use_| use_.entity == curve(0))
            .expect("the ellipse bounds each face")
            .clone()
    });
    assert_eq!(faces.len(), 2);
    for use_ in sides {
        for angle in use_.parameter_range.endpoints() {
            assert!(angle.cos().abs() < NODE_ANGLE_TOLERANCE, "{angle}");
        }
    }
}

#[test]
fn an_ellipse_beside_a_rectangle_leaves_its_face_certain() {
    let (sketch, entities) = sketch(vec![
        ellipse((40.0, 0.0), 0.0, None),
        line((-2.0, -2.0), (2.0, -2.0)),
        line((2.0, -2.0), (2.0, 2.0)),
        line((2.0, 2.0), (-2.0, 2.0)),
        line((-2.0, 2.0), (-2.0, -2.0)),
    ]);
    let faces = faces(&sketch, &entities);
    assert_eq!(faces.len(), 2);
    assert!(faces
        .iter()
        .all(|face| !face.encloses_island && !face.island_absence_assumed));
}

#[test]
fn a_trimmed_region_names_a_whole_ellipse_once() {
    let (sketch, entities) = sketch(vec![ellipse((0.0, 0.0), 0.0, None)]);
    let boundary = [SketchProfileBoundaryUse {
        entity: curve(0),
        parameter_range: DirectedParameterRange::new([0.0, TAU]).unwrap(),
        reversed: false,
    }];
    let region =
        trimmed_sketch_region(&sketch, &entities, &boundary, &[], TOLERANCE).expect("a region");
    let [only] = region.outer.as_slice() else {
        panic!("one use: {region:?}");
    };
    assert_eq!(only.entity, curve(0));
    assert!(only.fragment.is_none());
}

#[test]
fn a_point_takes_the_angle_of_the_nearest_point_of_the_ellipse() {
    let arc = EllipseArc::of(&ellipse((1.0, 2.0), 0.7, Some([0.2, 1.4]))).unwrap();
    for angle in [0.2, 0.9, 1.4] {
        let point = arc.point(angle);
        let found = arc.angle_of(point, TOLERANCE).unwrap();
        assert!((found - angle).abs() < ROUNDING_TOLERANCE, "{found}");
        assert!(arc.holds(point, TOLERANCE));
    }
    assert!(!arc.holds(arc.point(3.0), TOLERANCE));
    let beside = Point2::new(1.0, 2.0);
    assert_eq!(arc.angle_of(beside, TOLERANCE), None);
}

/// The rational spans lie on the ellipse, and each chord tube holds the part
/// between its ends.
#[test]
fn the_spans_and_the_tubes_follow_the_part() {
    for range in [[0.0, TAU], [0.3, 2.9], [2.9, 0.3]] {
        let arc = EllipseArc::of(&ellipse((1.0, 2.0), 0.7, None))
            .unwrap()
            .part(range);
        let spans = arc.spans().unwrap();
        let [low, high] = spans.domain();
        assert_near(
            spans.eval_point(low).unwrap(),
            arc.point(range[0].min(range[1])),
            ROUNDING_TOLERANCE,
        );
        for step in 0..=16 {
            let at = low + (high - low) * f64::from(step) / 16.0;
            let point = spans.eval_point(at).unwrap();
            assert!(arc.holds(point, TOLERANCE), "{point:?}");
        }
        let tubes = arc.tubes(0.01).unwrap();
        let count = f64_from_index(tubes.len()).unwrap();
        for (index, tube) in tubes.iter().enumerate() {
            let middle =
                range[0] + (range[1] - range[0]) * (f64_from_index(index).unwrap() + 0.5) / count;
            let distance = crate::design::geometry::point_segment_distance(
                arc.point(middle),
                (tube.start, tube.end),
            );
            assert!(distance <= tube.error, "{distance}");
            assert!(tube.error <= 0.011, "{}", tube.error);
        }
    }
}

#[test]
fn a_part_leaves_its_ends_along_its_tangent() {
    let arc = EllipseArc::of(&ellipse((0.0, 0.0), 0.0, Some([0.0, FRAC_PI_2]))).unwrap();
    let (direction, curvature) = arc.ray(true);
    assert!((direction - FRAC_PI_2).abs() < ROUNDING_TOLERANCE);
    assert!((curvature - 10.0 / 25.0).abs() < ROUNDING_TOLERANCE);
    let (direction, curvature) = arc.ray(false);
    assert!(direction.abs() < ROUNDING_TOLERANCE);
    assert!((curvature + 5.0 / 100.0).abs() < ROUNDING_TOLERANCE);
    assert!(
        (arc.doubled_area(0.0, FRAC_PI_2, Point2::new(0.0, 0.0)) - 25.0 * PI).abs() < TOLERANCE
    );
}
