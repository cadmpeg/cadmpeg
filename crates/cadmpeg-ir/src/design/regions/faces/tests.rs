// SPDX-License-Identifier: Apache-2.0

use super::{Border, Face, Faces};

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
