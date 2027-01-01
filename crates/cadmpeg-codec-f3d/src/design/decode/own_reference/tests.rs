// SPDX-License-Identifier: Apache-2.0

use super::precedes_closing_table;
use crate::design::decode::body::decode_stream;
use crate::test_support::push_marked_reference;
use crate::test_support::recipe_prefix::{grouped_recipe_prefix, recipe_prefix, Name};
use cadmpeg_test_support::bytes::push_lp;

const FAMILIES: [&str; 5] = [
    "body_recipe_data",
    "face_recipe_data",
    "bounded_face_recipe_data",
    "edge_recipe_data",
    "vertex_recipe_data",
];

/// The own references of the recipes of `family` with the prefixes `prefixes`,
/// each checked at its offset.
fn own_references(family: &str, prefixes: &[Vec<u8>]) -> Vec<i32> {
    let mut bytes = Vec::new();
    for prefix in prefixes {
        bytes.extend_from_slice(prefix);
        push_lp(&mut bytes, family);
        bytes.extend_from_slice(&[0xff; 8]);
    }
    let mut recipes = Vec::new();
    decode_stream(&bytes, "Design/BulkStream.dat", &mut recipes).unwrap();
    recipes.sort_by_key(|recipe| recipe.byte_offset);
    recipes
        .iter()
        .map(|recipe| {
            let own = recipe.record_index.unwrap();
            let at = usize::try_from(own.offset).unwrap();
            assert_eq!(bytes[at..at + 4], own.value.to_le_bytes());
            own.value
        })
        .collect()
}

#[test]
fn the_own_reference_is_the_last_one_before_the_closing_table() {
    let operands: &[&[Name<'_>]] = &[
        &[("4", &[501, -502]), ("11", &[503])],
        &[("-1", &[504]), ("77", &[505, 506])],
    ];
    let tables: [&[&[Name<'_>]]; 6] = [
        &[],
        &[&[("", &[601])]],
        &[&[("", &[601, 602])]],
        &[&[("", &[601]), ("", &[602, 603])]],
        &[&[("", &[601])], &[("", &[602])]],
        &[&[("4", &[501, -502]), ("11", &[503])]],
    ];
    for family in FAMILIES {
        for table in tables {
            let prefix = recipe_prefix(operands, table);
            assert_eq!(precedes_closing_table(&prefix), !table.is_empty());
            assert_eq!(own_references(family, &[prefix]), [506], "{table:?}");
        }
    }
}

#[test]
fn each_recipe_of_a_stream_reads_its_own_references() {
    let prefixes = [
        recipe_prefix(&[&[("4", &[501])]], &[&[("", &[601])]]),
        recipe_prefix(&[&[("5", &[502])]], &[]),
        recipe_prefix(&[&[("6", &[-503])]], &[&[("", &[602, 603])]]),
    ];
    assert_eq!(
        own_references("edge_recipe_data", &prefixes),
        [501, 502, -503]
    );
}

#[test]
fn the_references_to_the_recipes_of_adjacent_faces_precede_the_operands() {
    let operands: &[&[Name<'_>]] = &[&[("4", &[501])], &[("5", &[502])]];
    let table: &[&[Name<'_>]] = &[&[("", &[601, 602])]];
    for repeated in [0, 2] {
        let mut runs = Vec::new();
        for count in [repeated, 2u32] {
            runs.extend_from_slice(&count.to_le_bytes());
            for record in 0..count {
                push_marked_reference(&mut runs, 31 + record);
            }
        }
        for family in ["face_recipe_data", "bounded_face_recipe_data"] {
            let mut prefix = recipe_prefix(operands, table);
            prefix.splice(10..10, runs.iter().copied());
            assert!(precedes_closing_table(&prefix), "{repeated}");
            assert_eq!(own_references(family, &[prefix]), [502], "{repeated}");
        }
    }
}

/// The names of a grouped prefix have no discriminator.
#[test]
fn the_own_reference_of_a_grouped_prefix_is_the_last_one_of_its_groups() {
    let mut runs = Vec::new();
    for count in [0, 2u32] {
        runs.extend_from_slice(&count.to_le_bytes());
        for record in 0..count {
            push_marked_reference(&mut runs, 31 + record);
        }
    }
    let mut adjacent = grouped_recipe_prefix(&[&[("6", &[507])]], &[]);
    adjacent.splice(10..10, runs);
    let prefixes = [
        grouped_recipe_prefix(&[&[("4", &[501])]], &[]),
        grouped_recipe_prefix(&[&[("4", &[501]), ("11", &[502, -503])]], &[]),
        recipe_prefix(&[&[("5", &[504])]], &[]),
        grouped_recipe_prefix(&[&[("5", &[504])], &[("77", &[505, 506])]], &[]),
        adjacent,
    ];
    for family in FAMILIES {
        assert_eq!(
            own_references(family, &prefixes),
            [501, -503, 504, 506, 507],
            "{family}"
        );
    }
}

/// A name without a reference and the count and the length after it have the
/// bytes of a prologue.
#[test]
fn a_name_without_a_reference_starts_no_prefix() {
    let operands: &[&[Name<'_>]] = &[&[("58", &[])], &[("471", &[501])]];
    let table: &[&[Name<'_>]] = &[&[("", &[601])]];
    let prefix = recipe_prefix(operands, table);
    assert_eq!(own_references("edge_recipe_data", &[prefix]), [501]);
}

#[test]
fn two_zero_bytes_can_follow_a_table_of_one_name() {
    let operands: &[&[Name<'_>]] = &[&[("4", &[501])]];
    let mut one = recipe_prefix(operands, &[&[("", &[601, 602])]]);
    one.extend_from_slice(&[0, 0]);
    assert!(precedes_closing_table(&one));
    assert_eq!(own_references("face_recipe_data", &[one]), [501]);
    let mut two = recipe_prefix(operands, &[&[("", &[601]), ("", &[602])]]);
    two.extend_from_slice(&[0, 0]);
    assert!(!precedes_closing_table(&two));
}

#[test]
fn a_prefix_that_the_operands_and_the_table_do_not_fill_has_no_table() {
    let prefix = recipe_prefix(&[&[("4", &[501])]], &[&[("", &[601])]]);
    for end in 0..prefix.len() {
        assert!(!precedes_closing_table(&prefix[..end]), "{end}");
    }
    let mut long = prefix;
    long.extend_from_slice(&[0; 4]);
    assert!(!precedes_closing_table(&long));
}
