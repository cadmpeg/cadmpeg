// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_member_scope_binding_selects_its_base_feature_history() {
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 5],
        },
        Stored {
            name: "BREP.y",
            states: &[3, 5],
        },
    ]);
    let tail = Tail {
        state: Some(5),
        previous: Some(3),
        flags: None,
        history: Some("f3d:member@Breps/BREP.y:asm-history#0"),
    };
    assert_eq!(bind(&histories, &tail, 5), bound(1, 5, Some(3)));
}

#[test]
fn a_member_history_binding_matches_an_encoded_blob_name() {
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 5],
        },
        Stored {
            name: "BREP.y z",
            states: &[3, 5],
        },
    ]);
    let tail = Tail {
        state: Some(5),
        previous: Some(3),
        flags: None,
        history: Some("f3d:member@Breps/BREP.y%20z:asm-history#0"),
    };
    assert_eq!(bind(&histories, &tail, 5), bound(1, 5, Some(3)));
}
