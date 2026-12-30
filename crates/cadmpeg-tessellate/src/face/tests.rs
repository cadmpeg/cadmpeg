// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{finish, FaceMesh};
use crate::refine::Mesh;
use crate::surface::Carrier;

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
    finish(&carrier, mesh, 1.0, Vec::new(), 0.0, false, false)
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

#[test]
fn opposing_triangles_without_surface_normals_must_not_silently_fabricate_z() {
    let result = finish_on_cube_face(
        vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
        ],
        vec![None; 3],
        vec![[0, 1, 2], [0, 2, 1]],
    );
    assert!(
        result.fallback_normals,
        "fallback normal flag must be set when a vertex has zero accumulated normal"
    );
    assert_eq!(result.normals[0], Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn a_face_with_reversed_stored_sense_relative_to_its_outer_loop_reports_reversal() {
    use cadmpeg_ir::topology::{FaceLoops, Sense};

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let face = &mut ir.geometry.faces[0];
    let outer = face
        .loops
        .boundary()
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .clone();
    face.loops = FaceLoops::classified(outer, Vec::new());
    let stored_sense = face.sense;
    face.sense = match stored_sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    };
    let face_id = face.id.clone();
    let expected_normal = match ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id == ir.geometry.faces[0].surface)
        .unwrap()
        .geometry
        .solved()
        .unwrap()
    {
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(p) => {
            let n = *p.frame().axis().as_raw();
            if ir.geometry.faces[0].sense == Sense::Reversed {
                Vector3::new(-n.x, -n.y, -n.z)
            } else {
                n
            }
        }
        _ => panic!("expected plane"),
    };
    let mut tessellator = crate::Tessellator::new(&ir, crate::Options::default());
    let mesh = tessellator
        .face(&face_id)
        .expect("retried flipped pass succeeds");
    let dot = mesh.normals[0].x * expected_normal.x
        + mesh.normals[0].y * expected_normal.y
        + mesh.normals[0].z * expected_normal.z;
    assert!(
        mesh.sense_reversed,
        "sense_reversed must be set when the stored face sense was overturned"
    );
    assert!(dot < 0.0);
}
