// SPDX-License-Identifier: Apache-2.0
use super::Names;

#[test]
fn each_name_is_given_once() {
    let mut names = Names::default();
    let given = ["a", "a_2", "a", "a", "a b", "a_b", "é", "", "a_2"]
        .map(|stated| names.unique(Some(stated), "link"));
    let expected = [
        "a", "a_2", "a_3", "a_4", "a_b", "a_b_2", "link", "link_2", "a_2_2",
    ];
    assert_eq!(given, expected);
}
