// SPDX-License-Identifier: Apache-2.0
use crate::members::DistinctMembers;

#[test]
fn member_iterator_reconstruction_uses_the_shared_insertion_algorithm() {
    let mut members: DistinctMembers<_> = [2_u8, 1, 2].into_iter().collect();
    assert_eq!(members.as_slice(), [2, 1]);
    members.extend([1, 3, 2]);
    assert_eq!(members.as_slice(), [2, 1, 3]);
}

#[test]
fn long_member_runs_keep_the_first_place_of_each_member() {
    let run = (0..40_u8).chain((0..40).rev());
    let mut members: DistinctMembers<_> = run.collect();
    assert_eq!(members.as_slice(), (0..40).collect::<Vec<_>>());
    members.extend([39, 41, 0, 40, 41]);
    let expected = (0..40).chain([41, 40]).collect::<Vec<_>>();
    assert_eq!(members.as_slice(), expected);
    members.extend([]);
    assert_eq!(members.as_slice(), expected);
}
