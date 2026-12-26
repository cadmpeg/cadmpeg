// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::math::Point3;

#[test]
fn sketch_nurbs_refuses_nonpositive_weight_before_projection() {
    let error = cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles::from_wire(
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        vec![1.0, 0.0],
    )
    .expect_err("nonpositive weight must be refused at admission");
    assert!(
        error.contains("weight is not positive and finite"),
        "{error}"
    );
}
