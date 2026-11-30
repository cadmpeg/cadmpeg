// SPDX-License-Identifier: Apache-2.0

use super::{member_slots, Member};

fn member(own: Option<i64>, id: &str) -> Member<'_> {
    Member { own, ids: vec![id] }
}

const COMPLETE: [&str; 0] = [];

#[test]
fn a_member_keeps_the_selected_edge_that_it_states() {
    let members = [member(Some(7), "a"), member(Some(9), "b")];
    assert_eq!(member_slots(&members, &[7, 8], &COMPLETE), [Some(7), None]);
}

#[test]
fn the_edge_left_over_belongs_to_the_member_that_the_selection_does_not_leave_out() {
    let members = [member(Some(7), "a"), member(None, "b"), member(None, "c")];
    assert_eq!(
        member_slots(&members, &[7, 8], &["b"]),
        [Some(7), None, Some(8)]
    );
    assert_eq!(
        member_slots(&members, &[7, 8], &COMPLETE),
        [Some(7), None, None]
    );
}

#[test]
fn one_member_takes_one_selected_edge() {
    let members = [member(None, "a")];
    assert_eq!(member_slots(&members, &[8], &COMPLETE), [Some(8)]);
    assert_eq!(member_slots(&members, &[8, 9], &COMPLETE), [None]);
}
