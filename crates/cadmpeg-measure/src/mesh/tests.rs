// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::math::Point3;

use super::{mesh_facts, MeshFacts};
use crate::budget::{PassAllowance, WorkProfile};
use crate::canonical::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;
use crate::test_support::builders::service_context;

/// Rounding allowance of closed-form sums over a few unit triangles.
const EXACT: f64 = 1.0e-12;

/// The corners of the unit cube, index `x + 2y + 4z`.
fn cube_vertices() -> Vec<Point3> {
    (0..8)
        .map(|index| {
            let bit = |shift: u32| f64::from((index >> shift) & 1);
            Point3::new(bit(0), bit(1), bit(2))
        })
        .collect()
}

/// The twelve triangles of the unit cube, counterclockwise about the
/// outward normal.
const CUBE: [[u32; 3]; 12] = [
    [0, 2, 3],
    [0, 3, 1],
    [4, 5, 7],
    [4, 7, 6],
    [0, 1, 5],
    [0, 5, 4],
    [2, 6, 7],
    [2, 7, 3],
    [0, 4, 6],
    [0, 6, 2],
    [1, 3, 7],
    [1, 7, 5],
];

fn facts(mesh: &PolygonalSurface, origin: Point3, allowance: usize) -> Measure<MeshFacts> {
    let ir = cadmpeg_ir::CadIr::empty();
    let ctx = service_context();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let pass = PassAllowance::new(allowance);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &index,
        work: &slice,
    };
    mesh_facts(&eval, mesh, Placement::identity(), Some(origin))
}

fn measured(mesh: &PolygonalSurface, origin: Point3) -> MeshFacts {
    facts(
        mesh,
        origin,
        WorkProfile::Desktop.pass_allowance(1).expect("allowance"),
    )
    .expect("measured")
}

fn cube() -> PolygonalSurface {
    PolygonalSurface::new(cube_vertices(), CUBE.to_vec(), 0.0).expect("mesh")
}

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= EXACT,
        "{what}: {actual} against {expected}"
    );
}

#[test]
fn the_unit_cube_mesh_has_area_six_volume_one_and_centroid_one_half() {
    let facts = measured(&cube(), Point3::new(0.0, 0.0, 0.0));
    assert!(facts.closed);
    assert_close(facts.area, 6.0, "area");
    // Each triangle has two unit sides and one diagonal.
    assert_close(facts.area_lever, 12.0 + 6.0 * 2.0_f64.sqrt(), "area lever");
    assert_eq!(facts.aabb.min_point(), Point3::new(0.0, 0.0, 0.0));
    assert_eq!(facts.aabb.max_point(), Point3::new(1.0, 1.0, 1.0));
    let flux = facts.flux.expect("flux");
    assert_close(flux.volume(), 1.0, "volume");
    for axis in 0..3 {
        assert_close(flux.moment()[axis] / flux.volume(), 0.5, "centroid");
        assert_close(flux.closure()[axis], 0.0, "closure");
        assert_close(flux.area_moment()[axis] / facts.area, 0.5, "area centroid");
    }
    let (second, _) = flux.second_moments();
    let expected = [
        1.0 / 3.0,
        1.0 / 3.0,
        1.0 / 3.0,
        1.0 / 4.0,
        1.0 / 4.0,
        1.0 / 4.0,
    ];
    for (actual, expected) in second.into_iter().zip(expected) {
        assert_close(actual, expected, "second moment about the origin");
    }
    assert!(flux.volume_error() > 0.0);
    assert!(flux.volume_error() <= EXACT);
}

#[test]
fn second_moments_about_the_centre_are_one_twelfth() {
    let flux = measured(&cube(), Point3::new(0.5, 0.5, 0.5))
        .flux
        .expect("flux");
    assert_close(flux.volume(), 1.0, "volume");
    let (second, _) = flux.second_moments();
    for (actual, expected) in
        second
            .into_iter()
            .zip([1.0 / 12.0, 1.0 / 12.0, 1.0 / 12.0, 0.0, 0.0, 0.0])
    {
        assert_close(actual, expected, "second moment about the centre");
    }
}

#[test]
fn reversed_winding_flips_the_oriented_fluxes_and_keeps_the_area() {
    let reversed: Vec<[u32; 3]> = CUBE.iter().map(|[a, b, c]| [*a, *c, *b]).collect();
    let mesh = PolygonalSurface::new(cube_vertices(), reversed, 0.0).expect("mesh");
    let facts = measured(&mesh, Point3::new(0.0, 0.0, 0.0));
    assert!(facts.closed);
    assert_close(facts.area, 6.0, "area");
    let flux = facts.flux.expect("flux");
    assert_close(flux.volume(), -1.0, "volume");
    for axis in 0..3 {
        assert_close(flux.moment()[axis], -0.5, "first moment");
        assert_close(flux.area_moment()[axis], 3.0, "area moment");
    }
}

#[test]
fn the_unit_tetrahedron_has_volume_one_sixth() {
    let vertices = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
    ];
    let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let mesh = PolygonalSurface::new(vertices, triangles, 0.0).expect("mesh");
    let facts = measured(&mesh, Point3::new(0.25, 0.25, 0.25));
    assert!(facts.closed);
    assert_close(facts.area, 1.5 + 3.0_f64.sqrt() / 2.0, "area");
    let flux = facts.flux.expect("flux");
    assert_close(flux.volume(), 1.0 / 6.0, "volume");
    for axis in 0..3 {
        assert_close(flux.moment()[axis], 0.0, "first moment about the centroid");
    }
}

#[test]
fn a_missing_triangle_opens_the_mesh() {
    let mesh = PolygonalSurface::new(cube_vertices(), CUBE[1..].to_vec(), 0.0).expect("mesh");
    let facts = measured(&mesh, Point3::new(0.0, 0.0, 0.0));
    assert!(!facts.closed);
    assert_close(facts.area, 5.5, "area");
}

#[test]
fn a_side_two_triangles_traverse_in_one_direction_opens_the_mesh() {
    let mut triangles = CUBE.to_vec();
    triangles[0] = [0, 3, 2];
    let mesh = PolygonalSurface::new(cube_vertices(), triangles, 0.0).expect("mesh");
    assert!(!measured(&mesh, Point3::new(0.0, 0.0, 0.0)).closed);
}

#[test]
fn coincident_vertices_are_one_vertex() {
    let mut vertices = cube_vertices();
    vertices.push(Point3::new(1.0, 1.0, 1.0));
    let triangles: Vec<[u32; 3]> = CUBE
        .iter()
        .enumerate()
        .map(|(position, triangle)| {
            if position % 2 == 0 {
                triangle.map(|index| if index == 7 { 8 } else { index })
            } else {
                *triangle
            }
        })
        .collect();
    let mesh = PolygonalSurface::new(vertices, triangles, 0.0).expect("mesh");
    let facts = measured(&mesh, Point3::new(0.0, 0.0, 0.0));
    assert!(facts.closed);
    assert_close(facts.flux.expect("flux").volume(), 1.0, "volume");
}

#[test]
fn a_slice_smaller_than_the_mesh_stops_with_work_exhausted() {
    let stopped = facts(&cube(), Point3::new(0.0, 0.0, 0.0), 8);
    assert!(matches!(
        stopped,
        Err(MeasureFailure::Unavailable {
            reason: UnavailableReason::EvaluationWorkExhausted,
            ..
        })
    ));
}
