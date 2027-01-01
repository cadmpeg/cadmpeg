// SPDX-License-Identifier: Apache-2.0
//! Grouped recipe prefixes and their closing tables.

use super::super::{
    decode_recipe_references, is_grouped_recipe_reference_frame,
    is_standard_recipe_reference_frame, one_reference_per_operand,
};
use crate::design::decode::own_reference::precedes_closing_table;
use crate::test_support::recipe_prefix::{grouped_recipe_prefix, Name};
use cadmpeg_f3d_native::records::topology::face::prefix_operand_ordinals;

const GROUPS: &[&[Name<'_>]] = &[
    &[("9", &[71])],
    &[("2", &[52]), ("26", &[53, -54])],
    &[("3", &[52])],
    &[("7", &[52]), ("4", &[71])],
];

#[test]
fn each_group_is_one_operand_with_or_without_a_closing_table() {
    let tables: [&[&[Name<'_>]]; 4] = [
        &[],
        &[&[("", &[61])]],
        &[&[("", &[61]), ("", &[62, 63])]],
        &[&[("", &[61])], &[("", &[61]), ("", &[62])]],
    ];
    for table in tables {
        let prefix = grouped_recipe_prefix(GROUPS, table);
        assert!(is_grouped_recipe_reference_frame(&prefix), "{table:?}");
        assert_eq!(precedes_closing_table(&prefix), !table.is_empty());
        let references = decode_recipe_references(&prefix, 1_000);
        let names = references
            .iter()
            .map(|reference| (reference.token.as_str(), reference.design_reference))
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                ("9", 71),
                ("2", 52),
                ("26", 53),
                ("26", -54),
                ("3", 52),
                ("7", 52),
                ("4", 71),
            ],
            "{table:?}"
        );
        assert_eq!(references[0].operand_offset, Some(1_018));
        assert_eq!(
            prefix_operand_ordinals(&references),
            Some(vec![0, 1, 1, 1, 2, 3, 3]),
            "{table:?}"
        );
    }
}

/// The group counts 2 and 3 are also the form numbers of the paired and the
/// standard prefix.
#[test]
fn a_grouped_prefix_can_have_fewer_than_four_groups() {
    let cases: [&[&[Name<'_>]]; 4] = [
        &[&[("12", &[71])]],
        &[&[("8", &[71]), ("10", &[52, -53])]],
        &[&[("2", &[71])], &[("13", &[52])]],
        &[
            &[("8", &[71]), ("4", &[73])],
            &[("1", &[52])],
            &[("3", &[71])],
        ],
    ];
    let tables: [&[&[Name<'_>]]; 2] = [&[], &[&[("", &[61])]]];
    for groups in cases {
        let mut stored = Vec::new();
        for (ordinal, names) in groups.iter().enumerate() {
            for (token, keys) in *names {
                for key in *keys {
                    stored.push((ordinal, *token, i64::from(*key)));
                }
            }
        }
        for table in tables {
            let prefix = grouped_recipe_prefix(groups, table);
            assert_eq!(precedes_closing_table(&prefix), !table.is_empty());
            let references = decode_recipe_references(&prefix, 1_000);
            let names = prefix_operand_ordinals(&references)
                .unwrap()
                .into_iter()
                .zip(&references)
                .map(|(ordinal, name)| (ordinal, name.token.as_str(), name.design_reference))
                .collect::<Vec<_>>();
            assert_eq!(names, stored, "{table:?}");
            assert!(!is_standard_recipe_reference_frame(&prefix));
            assert!(!one_reference_per_operand(&prefix, &references));
            for end in 0..prefix.len() {
                assert!(
                    decode_recipe_references(&prefix[..end], 0).is_empty(),
                    "{end}"
                );
            }
        }
    }
}

#[test]
fn a_grouped_prefix_that_the_groups_and_the_table_do_not_fill_gives_no_name() {
    let prefix = grouped_recipe_prefix(GROUPS, &[&[("", &[61]), ("", &[62])]]);
    for end in 0..prefix.len() {
        assert!(
            decode_recipe_references(&prefix[..end], 0).is_empty(),
            "{end}"
        );
        assert!(!precedes_closing_table(&prefix[..end]), "{end}");
    }
    for extra in [2, 4] {
        let mut long = prefix.clone();
        long.resize(prefix.len() + extra, 0);
        assert!(decode_recipe_references(&long, 0).is_empty(), "{extra}");
        assert!(!precedes_closing_table(&long), "{extra}");
    }
}

#[test]
fn a_name_of_the_closing_table_has_no_token_and_a_reference() {
    let names: [Name<'_>; 3] = [("4", &[61]), ("", &[0]), ("", &[])];
    for name in names {
        let prefix = grouped_recipe_prefix(GROUPS, &[&[name]]);
        assert!(decode_recipe_references(&prefix, 0).is_empty(), "{name:?}");
    }
}
