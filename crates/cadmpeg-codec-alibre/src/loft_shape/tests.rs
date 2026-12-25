// SPDX-License-Identifier: Apache-2.0
//! Lofts of a square of 20 mm on z = 0 to a square of 10 mm on z = 20, with
//! one condition of the comparison changed in each.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{distance_between, prove, End, LoftShape, Section};
use crate::history::{Curve, Frame, Primitive, Sketch, Support, Vec2};
use crate::stored_body::{StoredFace, Unproven};

const LOW: f64 = 10.0;
const HIGH: f64 = 5.0;
const HEIGHT: f64 = 20.0;
const RESOLUTION: f64 = 1.0e-6;
const AGREE: f64 = 1.0e-9;

/// The corners of a square and the middles of its sides, from the corner at
/// (half, half) counterclockwise.
fn ring(half: f64) -> [Vec2; 8] {
    [
        [half, half],
        [0.0, half],
        [-half, half],
        [-half, 0.0],
        [-half, -half],
        [0.0, -half],
        [half, -half],
        [half, 0.0],
    ]
}

fn square(half: f64, z: f64) -> Sketch {
    let ring = ring(half);
    Sketch {
        record: 1,
        name: "S".to_owned(),
        frame: Frame {
            origin: [0.0, 0.0, z],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        },
        support: Support::Plane(0),
        primitives: [0, 2, 4, 6]
            .into_iter()
            .map(|at| Primitive {
                record: 2,
                curve: Curve::Line {
                    start: ring[at],
                    end: ring[(at + 2) % 8],
                },
                number: None,
            })
            .collect(),
        points: Vec::new(),
        constraints: Vec::new(),
    }
}

/// The four poles of a row between a point of each section.
type Row = fn(Point3, Point3) -> [Point3; 4];

fn straight(low: Point3, high: Point3) -> [Point3; 4] {
    let chord = high.vector_from(low);
    [
        low,
        low.translated(chord, 1.0 / 3.0),
        low.translated(chord, 2.0 / 3.0),
        high,
    ]
}

/// A row that leaves both sections along their normal with a derivative of
/// the height.
fn normal(low: Point3, high: Point3) -> [Point3; 4] {
    let up = Vector3::new(0.0, 0.0, HEIGHT);
    [
        low,
        low.translated(up, 1.0 / 3.0),
        high.translated(up, -1.0 / 3.0),
        high,
    ]
}

/// The four side faces between the ring of the first section and `top`.
fn sides(top: [Vec2; 8], row: impl Fn(usize, Point3, Point3) -> [Point3; 4]) -> Vec<Surface> {
    let bottom = ring(LOW);
    [0, 2, 4, 6]
        .into_iter()
        .map(|first| {
            let rows = (first..=first + 2)
                .map(|at| {
                    let ([x, y], [u, v]) = (bottom[at % 8], top[at % 8]);
                    row(at % 8, Point3::new(x, y, 0.0), Point3::new(u, v, HEIGHT)).to_vec()
                })
                .collect();
            Surface::Nurbs(patch(rows))
        })
        .collect()
}

fn patch(rows: Vec<Vec<Point3>>) -> NurbsSurface {
    NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .unwrap()
}

type Surface = SolvedSurfaceGeometry;

fn flat(z: f64) -> Surface {
    Surface::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

fn closed(mut sides: Vec<Surface>) -> Vec<Surface> {
    sides.extend([flat(0.0), flat(HEIGHT)]);
    sides
}

fn compare(surfaces: &[Surface], high: f64) -> Result<LoftShape, Unproven> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let faces = surfaces
        .iter()
        .map(|surface| StoredFace { surface, fit: 0.0 })
        .collect::<Vec<_>>();
    let sections = [square(LOW, 0.0), square(high, HEIGHT)];
    prove(&ctx, &faces, [&sections[0], &sections[1]], RESOLUTION)
}

fn refusal(surfaces: &[Surface]) -> &'static str {
    match compare(surfaces, HIGH) {
        Err(Unproven::Reason(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

fn every(row: Row) -> impl Fn(usize, Point3, Point3) -> [Point3; 4] {
    move |_, low, high| row(low, high)
}

/// The end is normal, with a derivative between these multiples of the height.
fn assert_normal(end: End, expected: [f64; 2]) {
    let End::Normal { least, greatest } = end else {
        panic!("{end:?}");
    };
    assert!((least - expected[0] * HEIGHT).abs() <= AGREE, "{least}");
    assert!(
        (greatest - expected[1] * HEIGHT).abs() <= AGREE,
        "{greatest}"
    );
}

#[test]
fn straight_rows_in_different_directions_have_no_end_condition() {
    let shape = compare(&closed(sides(ring(HIGH), every(straight))), HIGH).unwrap();
    assert!(shape.straight);
    assert_eq!(shape.ends, [End::Free, End::Free]);
    assert_eq!(shape.joints.len(), 4);
    assert_eq!(shape.inside, 0);
    assert_eq!(shape.shifted, 0);
    assert!(!shape.is_unmatched());
    assert!((shape.distance.unwrap() - HEIGHT).abs() <= AGREE);
    assert!((shape.outlines[0] - 8.0 * LOW).abs() <= AGREE);
    assert!((shape.outlines[1] - 8.0 * HIGH).abs() <= AGREE);
}

#[test]
fn a_normal_end_is_told_by_the_height_and_by_the_size_of_its_section() {
    let shape = compare(&closed(sides(ring(HIGH), every(normal))), HIGH).unwrap();
    let text = shape.describe();
    for part in [
        "a derivative of 20.0000 to 20.0000 mm",
        "1.0000 to 1.0000 times the distance between the planes",
        "0.2500 to 0.2500 times the length of the curves of the section",
        "0.5000 to 0.5000 times the length of the curves of the section",
    ] {
        assert!(text.contains(part), "{text}");
    }
}

#[test]
fn sections_that_are_not_parallel_have_no_distance() {
    let low = square(LOW, 0.0);
    let mut tilted = square(HIGH, HEIGHT);
    tilted.frame.x = [0.8, 0.0, 0.6];
    tilted.frame.z = [-0.6, 0.0, 0.8];
    assert_eq!(distance_between([&low, &tilted], RESOLUTION), None);
    assert_eq!(distance_between([&low, &low], RESOLUTION), None);
}

#[test]
fn straight_rows_in_one_direction_do_not_tell_an_end_condition_from_none() {
    let shape = compare(&closed(sides(ring(LOW), every(straight))), LOW).unwrap();
    assert!(shape.straight);
    assert_eq!(shape.ends, [End::OneDirection, End::OneDirection]);
}

#[test]
fn rows_along_the_normals_prove_a_normal_end_with_its_length() {
    let shape = compare(&closed(sides(ring(HIGH), every(normal))), HIGH).unwrap();
    assert!(!shape.straight);
    for end in shape.ends {
        assert_normal(end, [1.0, 1.0]);
    }
}

#[test]
fn a_length_that_changes_along_the_section_is_stated_as_its_bounds() {
    let uneven = |at: usize, low: Point3, high: Point3| {
        let mut row = normal(low, high);
        if at == 0 {
            row[1] = low.translated(Vector3::new(0.0, 0.0, HEIGHT), 2.0 / 3.0);
        }
        row
    };
    let shape = compare(&closed(sides(ring(HIGH), uneven)), HIGH).unwrap();
    assert_normal(shape.ends[0], [1.0, 2.0]);
    assert_normal(shape.ends[1], [1.0, 1.0]);
}

#[test]
fn one_row_off_the_normal_proves_no_condition_at_its_section() {
    let slanted = |at: usize, low: Point3, high: Point3| {
        let mut row = normal(low, high);
        if at == 3 {
            row[1] = row[1].translated(Vector3::new(1.0, 0.0, 0.0), 0.1);
        }
        row
    };
    let shape = compare(&closed(sides(ring(HIGH), slanted)), HIGH).unwrap();
    assert_eq!(shape.ends[0], End::Other);
    assert_normal(shape.ends[1], [1.0, 1.0]);
}

#[test]
fn rows_in_one_slanted_direction_prove_no_condition() {
    let slanted = |_: usize, low: Point3, high: Point3| {
        let mut row = normal(low, high);
        row[1] = low.translated(Vector3::new(1.0, 0.0, 3.0), 1.0);
        row
    };
    let shape = compare(&closed(sides(ring(HIGH), slanted)), HIGH).unwrap();
    assert_eq!(shape.ends[0], End::Slanted);
    assert_normal(shape.ends[1], [1.0, 1.0]);
}

#[test]
fn rows_that_leave_a_section_to_both_sides_prove_no_condition() {
    let folded = |at: usize, low: Point3, high: Point3| {
        let mut row = normal(low, high);
        if at == 3 {
            row[1] = low.translated(Vector3::new(0.0, 0.0, HEIGHT), -1.0 / 3.0);
        }
        row
    };
    let shape = compare(&closed(sides(ring(HIGH), folded)), HIGH).unwrap();
    assert_eq!(shape.ends[0], End::Other);
}

#[test]
fn joints_that_go_to_a_farther_corner_are_counted() {
    let mut turned = ring(HIGH);
    turned.rotate_left(2);
    let shape = compare(&closed(sides(turned, every(straight))), HIGH).unwrap();
    assert!(shape.straight);
    assert_eq!(shape.inside, 0);
    assert_eq!(shape.shifted, 4);
    assert!(shape.is_unmatched());
    assert!(shape.describe().contains("nearest curve end"));
}

#[test]
fn joints_inside_the_curves_of_a_section_are_counted() {
    let mut turned = ring(HIGH);
    turned.rotate_left(1);
    let shape = compare(&closed(sides(turned, every(straight))), HIGH).unwrap();
    assert!(shape.straight);
    assert_eq!(shape.inside, 4);
    assert_eq!(shape.shifted, 0);
    assert!(shape.is_unmatched());
}

#[test]
fn a_surface_from_the_last_section_to_the_first_gives_the_same_shape() {
    let uneven = |at: usize, low: Point3, high: Point3| {
        let mut row = normal(low, high);
        if at == 0 {
            row[1] = low.translated(Vector3::new(0.0, 0.0, HEIGHT), 2.0 / 3.0);
        }
        row
    };
    let backwards = move |at: usize, low: Point3, high: Point3| {
        let mut row = uneven(at, low, high);
        row.reverse();
        row
    };
    let shape = compare(&closed(sides(ring(HIGH), backwards)), HIGH).unwrap();
    assert_normal(shape.ends[0], [1.0, 2.0]);
    assert_normal(shape.ends[1], [1.0, 1.0]);
}

#[test]
fn a_missing_cap_proves_nothing() {
    let mut surfaces = closed(sides(ring(HIGH), every(straight)));
    surfaces.pop();
    assert!(refusal(&surfaces).contains("one flat face on each section"));
}

#[test]
fn a_missing_side_proves_nothing() {
    let mut surfaces = closed(sides(ring(HIGH), every(straight)));
    surfaces.remove(0);
    assert!(refusal(&surfaces).contains("do not close round the sections"));
}

#[test]
fn a_border_off_the_curves_of_its_section_proves_nothing() {
    let surfaces = closed(sides(ring(HIGH + 0.1), every(straight)));
    assert!(refusal(&surfaces).contains("does not lie on the curves of its section"));
}

#[test]
fn a_side_that_ends_off_the_section_plane_proves_nothing() {
    let short = |_: usize, low: Point3, high: Point3| {
        straight(low, high.translated(Vector3::new(0.0, 0.0, 1.0), -1.0))
    };
    let surfaces = closed(sides(ring(HIGH), short));
    assert!(refusal(&surfaces).contains("to the plane of the other"));
}

#[test]
fn a_flat_face_off_both_sections_proves_nothing() {
    let mut surfaces = closed(sides(ring(HIGH), every(straight)));
    surfaces.push(flat(HEIGHT / 2.0));
    assert!(refusal(&surfaces).contains("neither section"));
}

#[test]
fn a_face_of_another_kind_proves_nothing() {
    let mut surfaces = closed(sides(ring(HIGH), every(straight)));
    surfaces.push(Surface::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            LOW,
        )
        .unwrap(),
    ));
    assert!(refusal(&surfaces).contains("neither flat nor a spline surface"));
}

#[test]
fn a_section_holds_the_points_of_its_arcs_and_not_those_of_their_circles() {
    let mut sketch = square(LOW, 0.0);
    sketch.primitives.truncate(1);
    // The quarter turn from (2, 0) to (0, 2).
    sketch.primitives[0].curve = Curve::Arc {
        center: [0.0, 0.0],
        radius: 2.0,
        start: [2.0, 0.0],
        end: [0.0, 2.0],
    };
    let section = Section::new(&sketch).expect("a section");
    let holds = |x: f64, y: f64| section.holds(Point3::new(x, y, 0.0), RESOLUTION);
    let half = 2.0_f64.sqrt();
    assert!(holds(half, half));
    assert!(holds(2.0, 0.0));
    assert!(holds(0.0, 2.0));
    assert!(!holds(half, -half));
    assert!(!holds(1.0, 1.0));
    assert!((section.outline() - std::f64::consts::PI).abs() <= AGREE);
}
