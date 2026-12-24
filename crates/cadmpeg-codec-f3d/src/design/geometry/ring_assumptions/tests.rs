// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_set_lies_within_the_sets_that_hold_its_assumptions() {
    let both = RingAssumptions {
        coincident: true,
        ..RingAssumptions::PIECES
    };
    assert!(RingAssumptions::default().within(RingAssumptions::default()));
    assert!(RingAssumptions::PIECES.within(both));
    assert!(!both.within(RingAssumptions::PIECES));
}

#[test]
fn each_assumption_charges_its_own_loss() {
    let none = RingAssumptions::default();
    let mut codes = std::collections::BTreeSet::new();
    for one in [
        RingAssumptions {
            crossing_runs: true,
            ..none
        },
        RingAssumptions {
            coincident: true,
            ..none
        },
        RingAssumptions {
            island_absence: true,
            ..none
        },
        RingAssumptions {
            coincident_circle_piece: true,
            ..none
        },
        RingAssumptions {
            piece_partition: true,
            ..none
        },
    ] {
        let work = ProfileGeometryWork::new();
        one.charge(&work);
        work.finish_selection();
        let losses = work.losses();
        assert_eq!(losses.len(), 1);
        codes.insert(format!("{:?}", losses[0].code));
    }
    assert_eq!(codes.len(), 5);
}
