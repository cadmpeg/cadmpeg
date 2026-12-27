// SPDX-License-Identifier: Apache-2.0
use super::compute_missing_normals;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::ShadedVertex;

#[test]
fn a_long_strip_takes_the_normal_of_its_one_triangle() {
    const LEN: usize = 1 << 20;
    let mut vertices = vec![
        ShadedVertex {
            position: Point3::new(0.0, 0.0, 0.0),
            normal: Vector3::new(0.0, 0.0, 0.0),
        };
        LEN
    ];
    vertices[LEN - 2].position = Point3::new(1.0, 0.0, 0.0);
    vertices[LEN - 1].position = Point3::new(0.0, 1.0, 0.0);
    assert_eq!(compute_missing_normals(&mut vertices), Some(LEN));
    // The winding of a strip turns with each triangle, and this one is odd.
    assert!(vertices
        .iter()
        .all(|vertex| vertex.normal == Vector3::new(0.0, 0.0, -1.0)));
}
