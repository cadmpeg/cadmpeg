// SPDX-License-Identifier: Apache-2.0

use super::{table, LIST};

#[test]
fn every_list_line_is_one_pair() {
    assert!(LIST
        .lines()
        .all(|line| line.split_whitespace().count() == 2));
}

#[test]
fn each_short_name_names_one_entity() {
    assert!(table().windows(2).all(|pair| pair[0].0 < pair[1].0));
}

#[test]
fn no_short_name_is_another_entity_name() {
    for (short, entity) in table() {
        assert!(
            table().iter().all(|(_, other)| other != short),
            "{short} {entity}"
        );
    }
}
