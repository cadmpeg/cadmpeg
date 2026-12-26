// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::topology::FaceLoops;

use super::{import, unit};
use crate::brep::primitive::{plane, sphere, Axis};

#[test]
fn a_face_whose_loops_are_all_dropped_is_partial() {
    let mut brep = plane(2.0, 2.0, Axis::Z);
    let loop_ = brep.faces[0].loops[0];
    brep.loops[loop_].oriented_edges.clear();
    brep.loops[loop_].vertex = None;
    let imported = import(&brep, "p", 1.0).unwrap();
    let [face] = imported.faces.as_slice() else {
        panic!("one face");
    };
    assert_eq!(
        face.loops,
        FaceLoops::PartialUnspecified { loops: Vec::new() }
    );
    let [reason] = imported.unstated.as_slice() else {
        panic!("one unstated face: {:?}", imported.unstated);
    };
    assert_eq!(
        reason,
        &format!(
            "{}: no loop with an edge or vertex on a plane, which no face covers whole",
            face.id
        )
    );
}

#[test]
fn a_sphere_whose_pole_loop_is_dropped_is_whole() {
    let imported = import(&sphere(1.0), "s", 1.0).unwrap();
    let [face] = imported.faces.as_slice() else {
        panic!("one face");
    };
    assert_eq!(face.loops, FaceLoops::unspecified(Vec::new()));
    assert!(imported.unstated.is_empty(), "{:?}", imported.unstated);
}

#[test]
fn a_direction_of_any_finite_length_is_a_direction() {
    for length in [1e200, 1e-200, 1.0] {
        assert_eq!(unit([length, 0.0, 0.0]), Some([1.0, 0.0, 0.0]));
    }
    assert_eq!(unit([0.0; 3]), None);
    assert_eq!(unit([f64::NAN, 0.0, 1.0]), None);
}
