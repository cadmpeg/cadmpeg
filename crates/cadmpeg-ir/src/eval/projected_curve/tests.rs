// SPDX-License-Identifier: Apache-2.0
use super::*;

fn close(actual: Option<FinitePoint3>, expected: Point3) {
    assert!(actual.unwrap().get().distance(expected) < 1.0e-12);
}

#[test]
fn planar_line_and_circle_offsets() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    for t in [0.0_f64, 0.25, 1.0, 2.0] {
        close(
            offset(
                Point3::new(t, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                normal,
                2.0,
            ),
            Point3::new(t, 2.0, 0.0),
        );
        close(
            offset(
                Point3::new(3.0 * t.cos(), 3.0 * t.sin(), 0.0),
                Vector3::new(-t.sin(), t.cos(), 0.0),
                normal,
                1.0,
            ),
            Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 0.0),
        );
    }
    assert!(offset(Point3::new(0.0, 0.0, 0.0), normal, normal, 1.0).is_none());
}
