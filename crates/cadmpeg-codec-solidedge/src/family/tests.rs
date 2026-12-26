// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::select;
use crate::test_support::{family_info, member_table, member_table_of, RecordSpec};

fn listed(table: &[u8], name: &str) -> Option<std::collections::BTreeSet<u32>> {
    select(table, name).map(|selection| selection.listed)
}

#[test]
fn record_lists_its_entries_by_member_name() {
    let table = member_table(&[("alpha", &[7, 9]), ("beta", &[]), ("gamma", &[9])]);
    assert_eq!(
        listed(&table, "alpha")
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        [7, 9]
    );
    assert!(listed(&table, "BETA").unwrap().is_empty());
    assert_eq!(
        listed(&table, "gamma")
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        [9]
    );
    assert_eq!(listed(&table, "delta"), None);
}

fn two(first_word: u32, excluded: &[u32]) -> Vec<u8> {
    member_table_of(&[
        RecordSpec {
            name: "alpha",
            excluded: &[],
            listed: &[7, 8, 9],
            word: first_word,
        },
        RecordSpec {
            name: "beta",
            excluded,
            listed: &[7, 8, 9],
            word: 3,
        },
    ])
}

fn ids(set: &std::collections::BTreeSet<u32>) -> Vec<u32> {
    set.iter().copied().collect()
}

#[test]
fn first_word_without_the_active_bit_selects_the_second_record() {
    let selection = select(&two(1, &[8]), "alpha").unwrap();
    assert_eq!(ids(&selection.excluded), [8]);
    assert_eq!(ids(&selection.listed), [7, 8, 9]);
    assert!(!selection.unresolved);
    let selection = select(&two(1, &[7, 9]), "alpha").unwrap();
    assert_eq!(ids(&selection.excluded), [7, 9]);
}

#[test]
fn named_second_member_with_an_active_first_record_is_unresolved() {
    let selection = select(&two(3, &[8]), "beta").unwrap();
    assert_eq!(ids(&selection.excluded), [8]);
    assert!(selection.unresolved);
}

#[test]
fn first_word_without_the_active_bit_among_three_records_is_unresolved() {
    let table = member_table_of(&[
        RecordSpec {
            name: "alpha",
            excluded: &[],
            listed: &[7],
            word: 1,
        },
        RecordSpec {
            name: "beta",
            excluded: &[7],
            listed: &[7],
            word: 3,
        },
        RecordSpec {
            name: "gamma",
            excluded: &[],
            listed: &[7],
            word: 3,
        },
    ]);
    let selection = select(&table, "alpha").unwrap();
    assert!(selection.unresolved);
    assert!(selection.excluded.is_empty());
}

#[test]
fn replacement_triples_preserve_the_occurrence_and_exclusion_lists() {
    use crate::test_support::member_table_with_replacements;

    let records = [RecordSpec {
        name: "delta",
        excluded: &[41],
        listed: &[40, 41],
        word: 3,
    }];
    for replacements in [&[[40, 52, 53]][..], &[[40, 52, 53], [41, 60, 61]][..]] {
        let table = member_table_with_replacements(&records, replacements);
        let selection = select(&table, "delta").unwrap();
        assert_eq!(ids(&selection.listed), [40, 41]);
        assert_eq!(ids(&selection.excluded), [41]);
        assert!(selection.has_replacements);
        assert!(!selection.unresolved);
    }
}

#[test]
fn replacement_count_must_fit_the_record() {
    use crate::test_support::member_table_with_replacements;

    let records = [RecordSpec {
        name: "delta",
        excluded: &[],
        listed: &[40],
        word: 3,
    }];
    let mut table = member_table_with_replacements(&records, &[[40, 52, 53]]);
    let at = table.windows(4).position(|tag| tag == b"QQQ\0").unwrap()
        + 8
        + family_info("delta").len()
        + 4;
    table[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(select(&table, "delta").is_none());
}
