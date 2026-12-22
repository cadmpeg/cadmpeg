use super::*;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::math::{Point3, Vector3};

const WIDTH: f64 = 40.0;
const DEPTH: f64 = 30.0;
const THICKNESS: f64 = 1.5;

fn rectangle() -> Vec<Vec3> {
    vec![
        [0.0, 0.0, 0.0],
        [WIDTH, 0.0, 0.0],
        [WIDTH, DEPTH, 0.0],
        [0.0, DEPTH, 0.0],
    ]
}

fn sheet() -> Sheet {
    Sheet::new(&rectangle(), [0.0, 0.0, THICKNESS]).expect("a prism")
}

#[test]
fn the_pick_points_of_a_top_edge_select_that_edge_only() {
    let top = THICKNESS;
    let found = sheet().picked(
        [[20.0, DEPTH - 5.5, top], [20.0, DEPTH, top - 0.2]],
        [20.0, DEPTH, top],
    );
    assert_eq!(found.len(), 1);
    assert!(!found[0].is_vertical());
    let ends = [found[0].start, found[0].end];
    assert!(ends.contains(&[WIDTH, DEPTH, top]));
    assert!(ends.contains(&[0.0, DEPTH, top]));
}

#[test]
fn the_face_points_may_come_in_either_order() {
    let top = THICKNESS;
    let found = sheet().picked(
        [[20.0, DEPTH, top - 0.2], [20.0, DEPTH - 5.5, top]],
        [20.0, DEPTH, top],
    );
    assert_eq!(found.len(), 1);
}

#[test]
fn the_same_edge_of_the_other_layer_is_another_edge() {
    let found = sheet().picked(
        [[20.0, DEPTH - 5.5, 0.0], [20.0, DEPTH, 0.2]],
        [20.0, DEPTH, 0.0],
    );
    assert_eq!(found.len(), 1);
    assert!((found[0].start[2]).abs() < PICK_TOLERANCE);
}

#[test]
fn a_point_off_every_edge_selects_none() {
    let top = THICKNESS;
    assert!(sheet()
        .picked(
            [[20.0, DEPTH - 5.5, top], [20.0, DEPTH, top - 0.2]],
            [20.0, DEPTH - 1.0, top],
        )
        .is_empty());
}

#[test]
fn face_points_on_the_wrong_faces_select_none() {
    let top = THICKNESS;
    assert!(sheet()
        .picked(
            [[20.0, DEPTH - 5.5, top], [20.0, 0.0, top - 0.2]],
            [20.0, DEPTH, top],
        )
        .is_empty());
}

#[test]
fn a_corner_point_on_two_side_faces_selects_the_vertical_edge() {
    let top = THICKNESS;
    let found = sheet().picked(
        [[WIDTH, DEPTH, top - 0.2], [WIDTH, DEPTH, top - 0.2]],
        [WIDTH, DEPTH, top],
    );
    assert_eq!(found.len(), 1);
    assert!(found[0].is_vertical());
}

#[test]
fn a_ring_of_fewer_than_three_corners_makes_no_sheet() {
    assert!(Sheet::new(&rectangle()[..2], [0.0, 0.0, THICKNESS]).is_none());
    assert!(Sheet::new(&rectangle(), [0.0, 0.0, 0.0]).is_none());
}

#[test]
fn a_thickness_against_the_normal_puts_the_second_layer_below() {
    let found = Sheet::new(&rectangle(), [0.0, 0.0, -THICKNESS])
        .expect("a prism")
        .picked(
            [
                [20.0, DEPTH - 5.5, -THICKNESS],
                [20.0, DEPTH, -THICKNESS + 0.2],
            ],
            [20.0, DEPTH, -THICKNESS],
        );
    assert_eq!(found.len(), 1);
}

/// The cube of the shared example, 10 on a side, with its first two faces
/// carried by the cylinders `(radius, origin)` about axes along `axis`.
fn cube_with_cylinders(axis: Vector3, cylinders: [(f64, Point3); 2]) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    for (face, (radius, origin)) in ir.geometry.faces.clone().iter().zip(cylinders) {
        let reference = if axis.x.abs() > 0.5 {
            Vector3::new(0.0, 1.0, 0.0)
        } else {
            Vector3::new(1.0, 0.0, 0.0)
        };
        let carrier =
            CylinderSurface::try_new(origin, axis, reference, radius).expect("a cylinder");
        let surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == face.surface)
            .expect("the face's surface");
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(carrier));
    }
    ir
}

fn brep(ir: &cadmpeg_ir::CadIr) -> Brep<'_> {
    Brep {
        surfaces: &ir.geometry.surfaces,
        faces: &ir.geometry.faces,
        loops: &ir.geometry.loops,
        coedges: &ir.geometry.coedges,
        edges: &ir.geometry.edges,
        vertices: &ir.geometry.vertices,
        points: &ir.geometry.points,
    }
}

const EDGE_START: Vec3 = [0.0, 0.0, 0.0];
const EDGE_END: Vec3 = [10.0, 0.0, 0.0];

#[test]
fn two_coaxial_cylinders_over_the_whole_edge_are_its_bend() {
    let ir = cube_with_cylinders(
        Vector3::new(1.0, 0.0, 0.0),
        [
            (2.0, Point3::new(0.0, 0.0, 0.0)),
            (3.5, Point3::new(0.0, 0.0, 0.0)),
        ],
    );
    assert!(
        bend_span(&brep(&ir), EDGE_START, EDGE_END, 2.0, 1.5).is_some_and(|span| span.is_full())
    );
}

#[test]
fn a_cylinder_of_another_radius_is_no_bend() {
    let ir = cube_with_cylinders(
        Vector3::new(1.0, 0.0, 0.0),
        [
            (2.0, Point3::new(0.0, 0.0, 0.0)),
            (3.0, Point3::new(0.0, 0.0, 0.0)),
        ],
    );
    assert_eq!(bend_span(&brep(&ir), EDGE_START, EDGE_END, 2.0, 1.5), None);
}

#[test]
fn a_bend_shorter_than_the_edge_states_the_part_it_covers() {
    let ir = cube_with_cylinders(
        Vector3::new(1.0, 0.0, 0.0),
        [
            (2.0, Point3::new(0.0, 0.0, 0.0)),
            (3.5, Point3::new(0.0, 0.0, 0.0)),
        ],
    );
    let span = bend_span(&brep(&ir), [-1.0, 0.0, 0.0], [12.0, 0.0, 0.0], 2.0, 1.5).expect("a bend");
    assert!(!span.is_full());
    assert!((span.length - 13.0).abs() < BEND_TOLERANCE);
    assert!((span.low - 1.0).abs() < BEND_TOLERANCE);
    assert!((span.high - 11.0).abs() < BEND_TOLERANCE);
}

#[test]
fn a_cylinder_across_the_edge_is_no_bend() {
    let ir = cube_with_cylinders(
        Vector3::new(0.0, 1.0, 0.0),
        [
            (2.0, Point3::new(0.0, 0.0, 0.0)),
            (3.5, Point3::new(0.0, 0.0, 0.0)),
        ],
    );
    assert_eq!(bend_span(&brep(&ir), EDGE_START, EDGE_END, 2.0, 1.5), None);
}

#[test]
fn a_cylinder_far_from_the_edge_is_no_bend() {
    let ir = cube_with_cylinders(
        Vector3::new(1.0, 0.0, 0.0),
        [
            (2.0, Point3::new(0.0, 0.0, 0.0)),
            (3.5, Point3::new(0.0, 40.0, 0.0)),
        ],
    );
    assert_eq!(bend_span(&brep(&ir), EDGE_START, EDGE_END, 2.0, 1.5), None);
}
