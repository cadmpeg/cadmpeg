// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

#[test]
fn long_identity_selection_preserves_source_order_without_sorting_keys() {
    let prefix = "x".repeat(512);
    let mut rows = (0..2_000)
        .rev()
        .map(|index| format!("{prefix}#{index:04}"))
        .collect::<Vec<_>>();
    let reachable = rows
        .iter()
        .enumerate()
        .filter(|(index, _)| index % 3 != 0)
        .map(|(_, id)| id.clone())
        .collect::<HashSet<_>>();
    let expected = rows
        .iter()
        .enumerate()
        .filter(|(index, _)| index % 3 != 0)
        .map(|(_, id)| id.clone())
        .collect::<Vec<_>>();
    let mask = super::row_mask(&rows, |row| reachable.contains(row));
    super::retain_masked(&mut rows, mask);
    assert_eq!(rows, expected);
}
