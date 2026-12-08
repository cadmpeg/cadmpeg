// SPDX-License-Identifier: Apache-2.0

use super::member_slots;

#[test]
fn a_member_keeps_the_selected_edge_that_it_states() {
    assert_eq!(
        member_slots(&[Some(7), Some(9)], &[7, 8], true),
        [Some(7), None]
    );
}

/// The order of the members does not give the edges that are left over.
#[test]
fn an_edge_that_no_member_states_belongs_to_the_set() {
    assert_eq!(
        member_slots(&[Some(7), None, None], &[7, 8], true),
        [Some(7), None, None]
    );
    assert_eq!(
        member_slots(&[None, None, None, None], &[7, 9, 8], true),
        [None, None, None, None]
    );
}

#[test]
fn one_member_takes_one_selected_edge() {
    assert_eq!(member_slots(&[None], &[8], true), [Some(8)]);
    assert_eq!(member_slots(&[None], &[8, 9], true), [None]);
    assert_eq!(member_slots(&[None], &[8], false), [None]);
}
