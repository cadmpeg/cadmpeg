// SPDX-License-Identifier: Apache-2.0

use super::{arc, arrange, line, Border, Face, Faces};

#[test]
fn disjoint_single_loop_parts_do_not_need_face_masks() {
    let count = 4096;
    let faces = Faces {
        bounded: (0..count).map(|_| Face::new(false)).collect(),
        pinched_outside: false,
        edges: (0..count)
            .map(|i| Border {
                sides: [None, Some(i)],
                joints: [i, i],
            })
            .collect(),
        pieces: (0..count).map(|i| vec![Some(i)]).collect(),
        ends: (0..count).map(|i| [i, i]).collect(),
    };
    assert!(!faces.met_inside(&(0..count).collect(), &(0..count).collect::<Vec<_>>()));
}

#[test]
fn pieces_that_leave_a_joint_with_one_heading_are_not_ordered() {
    // The arc leaves (0, 0) upwards, as the line does, and its turn over the
    // probed length, half the stub, is below the resolution of its centre.
    const RADIUS: f64 = 1.0e18;
    const SWEEP: f64 = 1.0e-7;
    let end = (-RADIUS + RADIUS * SWEEP.cos(), RADIUS * SWEEP.sin());
    let top = (0.0, end.1);
    let entities = [
        line("straight", (0.0, 0.0), top),
        arc("bent", (-RADIUS, 0.0), RADIUS, 0.0, SWEEP),
        line("closing", end, top),
        line("stub", (0.0, 0.0), (1.0, 0.0)),
    ];
    let mut reversed = entities.clone();
    reversed.swap(0, 1);
    for entities in [entities, reversed] {
        assert!(arrange(&entities).faces().is_err());
    }
}
