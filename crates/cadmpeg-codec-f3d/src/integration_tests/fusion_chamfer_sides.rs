// SPDX-License-Identifier: Apache-2.0
//! The reference side and the angle of Chamfer sets on edges between two plane
//! faces, against the setbacks that Fusion states for each save.

use cadmpeg_ir::math::Vector3;
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, rows, scalar, wire};

/// Allowance on a setback that the source states to six decimals, in mm.
const SETBACK_TOLERANCE: f64 = 1e-5;

const SIDE_LOSS: &str = "f3d/feature.chamfer-reference-face-assumed";
const ANGLE_LOSS: &str = "f3d/feature.chamfer-angle-reference-assumed";

/// One set with a reference side.
struct Sided {
    /// The position of the set in the Chamfer.
    set: usize,
    /// The outward normals of the two faces of the edge.
    normals: [[f64; 3]; 2],
    /// The way from the edge to the end of the chamfer face on the reference
    /// side and on the other side.
    setbacks: [[f64; 3]; 2],
}

fn vector(value: &Value) -> Vector3 {
    let [x, y, z] = ["x", "y", "z"].map(|axis| value[axis].as_f64().expect("a coordinate"));
    Vector3::new(x, y, z)
}

/// The setbacks of `set` on the reference side and on the other side. The
/// reference side is the face whose loop runs with the edge, or the other face
/// where the set is flipped.
fn setbacks(ir: &Value, set: &Value, normals: [[f64; 3]; 2]) -> [Vector3; 2] {
    let [term] = rows(&set["edges"]["picks"]["value"]["terms"]) else {
        panic!("one term: {set}")
    };
    let [seed] = rows(&term["seeds"]) else {
        panic!("one edge: {set}")
    };
    let [start, end] = rows(&seed["witness"]["endpoints"]) else {
        panic!("the ends of the edge: {seed}")
    };
    let along = (vector(end) - vector(start)).unit().expect("a direction");
    let [one, other] = normals.map(|[x, y, z]| Vector3::new(x, y, z).unit().expect("a normal"));
    // The material is on the left of a coedge seen from outside, and each face
    // of a convex edge lies behind the other.
    let (with, against) = if one.cross(along).dot(other) < 0.0 {
        (one, other)
    } else {
        (other, one)
    };
    let ways = [with.cross(along), along.cross(against)];
    let [reference, second] = match set["flip"]["value"].as_bool() {
        Some(false) => ways,
        Some(true) => [ways[1], ways[0]],
        None => panic!("the flip of {set}"),
    };
    let size = &set["size"]["value"];
    let (first, last) = match set["size"]["kind"].as_str() {
        Some("distances") => (scalar(ir, &size["first"]), scalar(ir, &size["second"])),
        Some("distance_angle") => {
            let distance = scalar(ir, &size["distance"]);
            let angle = scalar(ir, &size["angle"]);
            let between = reference.dot(second).acos();
            (distance, distance * angle.sin() / (angle + between).sin())
        }
        other => panic!("size of kind {other:?}"),
    };
    [reference.scale(first), second.scale(last)]
}

fn assert_sides(bytes: &[u8], expected: &[Sided]) {
    let result = super::decode(bytes.to_vec());
    super::assert_valid(&result);
    for loss in &result.report().losses {
        let code = loss.code.to_string();
        assert!(
            code != SIDE_LOSS && code != ANGLE_LOSS,
            "{code}: {}",
            loss.message
        );
    }
    let ir = wire(result.ir());
    let sets = rows(&operation(feature(&ir, "Chamfer1"), "chamfer")["sets"]);
    for sided in expected {
        let stated = setbacks(&ir, &sets[sided.set], sided.normals);
        for (stated, expected) in stated.into_iter().zip(sided.setbacks) {
            let [x, y, z] = expected;
            assert!(
                (stated - Vector3::new(x, y, z)).norm() < SETBACK_TOLERANCE,
                "set {}: {stated:?}, expected {expected:?}",
                sided.set
            );
        }
    }
}

#[test]
fn the_first_distance_lies_on_the_face_whose_loop_runs_with_the_edge() {
    assert_sides(
        include_bytes!("../../../../corpus/f3d/chamfer_two_distances.f3d"),
        &[Sided {
            set: 0,
            normals: [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
            setbacks: [[0.0, 2.0, 0.0], [4.0, 0.0, 0.0]],
        }],
    );
}

#[test]
fn each_set_of_one_chamfer_has_its_own_reference_side() {
    assert_sides(
        include_bytes!("../../../../corpus/f3d/chamfer_mixed_sets.f3d"),
        &[
            Sided {
                set: 1,
                normals: [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
                setbacks: [[-1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
            },
            Sided {
                set: 2,
                normals: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                setbacks: [[0.0, -2.0, 0.0], [-1.154_701, 0.0, 0.0]],
            },
        ],
    );
}

#[test]
fn a_reversed_set_has_its_distance_on_the_other_face() {
    assert_sides(
        include_bytes!("../../../../corpus/f3d/chamfer_distance_angle_reversed.f3d"),
        &[Sided {
            set: 0,
            normals: [[0.0, -1.0, 0.0], [0.0, 0.0, 1.0]],
            setbacks: [[0.0, 0.0, -3.0], [0.0, 1.732_051, 0.0]],
        }],
    );
}

/// The faces meet at 45 degrees. The distance times the tangent of the angle
/// would give a second setback of 1.1547 mm.
#[test]
fn a_rotate_angle_is_the_angle_at_the_reference_face_of_an_oblique_edge() {
    assert_sides(
        include_bytes!("../../../../corpus/f3d/chamfer_distance_angle_oblique.f3d"),
        &[Sided {
            set: 0,
            normals: [[1.0, 0.0, 0.0], [-1.0, 0.0, 1.0]],
            setbacks: [[0.0, 0.0, -2.0], [-0.732_051, 0.0, -0.732_051]],
        }],
    );
}
