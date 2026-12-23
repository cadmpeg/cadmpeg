// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{finish, FaceMesh};
use crate::refine::Mesh;
use crate::surface::Carrier;

/// [`finish`] on the carrier of the first face of the unit cube, for a mesh
/// of unit scales in which every vertex is free.
fn finish_on_cube_face(
    uv: Vec<[f64; 2]>,
    points: Vec<Point3>,
    normals: Vec<Option<Vector3>>,
    triangles: Vec<[usize; 3]>,
) -> FaceMesh {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let index = ModelIndex::new_model_only(&ir);
    let work = WorkBudget::new(1000);
    let carrier = Carrier::new(
        &index,
        &work,
        EvaluationAdmission::Standard,
        &ir.geometry.faces[0].surface,
    )
    .unwrap();
    let count = uv.len();
    let mesh = Mesh {
        uv,
        points,
        normals,
        scales: vec![[1.0, 1.0]; count],
        triangles: crate::refine::adjacency(triangles, &vec![None; count]).unwrap(),
        anisotropy: [1.0, 1.0],
    };
    finish(&carrier, mesh, 1.0, Vec::new(), 0.0, false)
}

#[test]
fn surface_normals_follow_the_winding_without_losing_their_direction() {
    let result = finish_on_cube_face(
        vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        vec![Some(Vector3::new(0.6, 0.0, -0.8)); 3],
        vec![[0, 1, 2]],
    );
    for normal in result.normals {
        assert!((normal.x + 0.6).abs() < 1e-12);
        assert!((normal.z - 0.8).abs() < 1e-12);
    }
}

/// Three corners on the parameter line `u = 1`, which the unit sphere maps
/// onto its meridian: their triangle stands in the meridian plane, covers
/// no part of the face, and is left out.
#[test]
fn a_triangle_on_one_parameter_line_is_left_out() {
    let meridian = |v: f64| Point3::new(v.cos(), 0.0, v.sin());
    let result = finish_on_cube_face(
        vec![[1.0, 0.0], [1.0, 0.5], [1.0, 1.0], [0.5, 0.5]],
        vec![
            meridian(0.0),
            meridian(0.5),
            meridian(1.0),
            Point3::new(0.0, -1.0, 0.0),
        ],
        vec![None; 4],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    assert_eq!(result.triangles, vec![[0, 2, 3]]);
}

/// Three corners on a diagonal parameter line: the chord between two
/// boundary samples stands for a trace the surface bends, and their
/// triangle keeps the area between that trace and the chord.
#[test]
fn a_triangle_on_a_diagonal_parameter_line_stays() {
    let result = finish_on_cube_face(
        vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 0.5, 0.1),
            Point3::new(1.0, 1.0, 0.0),
        ],
        vec![None; 3],
        vec![[0, 1, 2]],
    );
    assert_eq!(result.triangles, vec![[0, 1, 2]]);
}
