// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::body::decode_stream;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;
use cadmpeg_test_support::bytes::push_lp;

type Entry<'a> = (&'a str, u32, &'a [u32]);

fn push(out: &mut Vec<u8>, words: &[u32]) {
    for word in words {
        out.extend_from_slice(&word.to_le_bytes());
    }
}

fn push_entries(out: &mut Vec<u8>, entries: &[Entry<'_>]) {
    push(out, &[u32::try_from(entries.len()).unwrap()]);
    for (identity, key, identities) in entries {
        push_lp(out, identity);
        push(out, &[*key, u32::try_from(identities.len()).unwrap()]);
        push(out, identities);
        push(out, &[0]);
    }
}

/// A recipe record of `entries` and the further items `items`, and the indexed
/// header of record 2001 after it.
fn recipe(entries: &[Entry<'_>], items: &[&[Entry<'_>]]) -> Vec<u8> {
    let mut out = Vec::new();
    push(&mut out, &[3]);
    out.extend_from_slice(b"111");
    push(&mut out, &[2000]);
    out.extend_from_slice(&[0; 10]);
    push(&mut out, &[1, 3, 1]);
    push_entries(&mut out, entries);
    push(&mut out, &[u32::try_from(items.len()).unwrap()]);
    for item in items {
        push_entries(&mut out, item);
    }
    push(&mut out, &[16]);
    out.extend_from_slice(b"body_recipe_data");
    out.extend_from_slice(&[0; 8]);
    push(&mut out, &[3]);
    out.extend_from_slice(b"222");
    push(&mut out, &[2001]);
    out
}

fn decoded(bytes: &[u8]) -> Vec<ConstructionRecipe> {
    let mut recipes = Vec::new();
    decode_stream(bytes, "Design/BulkStream.dat", &mut recipes).unwrap();
    recipes.sort_by_key(|recipe| recipe.byte_offset);
    recipes
}

/// The Design id and the selector of `recipe`, checked at their offsets.
fn design(bytes: &[u8], recipe: &ConstructionRecipe) -> (String, u32) {
    let design = recipe.design.as_ref().unwrap();
    let selector = design.selector.unwrap();
    let id_at = usize::try_from(design.id.offset).unwrap();
    let selector_at = usize::try_from(selector.byte_offset).unwrap();
    assert_eq!(&bytes[id_at..selector_at], design.id.value.as_bytes());
    assert_eq!(
        bytes[selector_at..selector_at + 4],
        selector.value.to_le_bytes()
    );
    (design.id.value.clone(), selector.value)
}

#[test]
fn a_recipe_with_a_further_item_names_the_body_of_its_last_entry() {
    let entries: &[Entry<'_>] = &[("1001", 1, &[]), ("1002", 2, &[]), ("1003", 3, &[])];
    let items: [&[Entry<'_>]; 5] = [
        &[("", 0, &[9000])],
        &[("", 0, &[9001, 9002, 9003, 9004, 9005, 9006])],
        &[("", 0, &[9007]), ("", 0, &[9008])],
        &[("1001", 1, &[]), ("1002", 2, &[]), ("1003", 3, &[])],
        &[("1004", 4, &[])],
    ];
    for item in items {
        let bytes = recipe(entries, &[item]);
        let recipes = decoded(&bytes);
        assert_eq!(recipes.len(), 1);
        assert_eq!(
            design(&bytes, &recipes[0]),
            ("1003".to_owned(), 3),
            "{item:?}"
        );
    }
}

#[test]
fn each_recipe_of_a_stream_reads_its_own_table() {
    let item: &[Entry<'_>] = &[("", 0, &[9000])];
    let mut bytes = recipe(&[("1001", 1, &[])], &[item]);
    bytes.extend_from_slice(&recipe(&[("222", 4, &[])], &[]));
    bytes.extend_from_slice(&recipe(&[("10001", 5, &[]), ("77", 6, &[])], &[item]));
    let designs = decoded(&bytes)
        .iter()
        .map(|recipe| design(&bytes, recipe))
        .collect::<Vec<_>>();
    assert_eq!(
        designs,
        [
            ("1001".to_owned(), 1),
            ("222".to_owned(), 4),
            ("77".to_owned(), 6)
        ]
    );
}

#[test]
fn a_table_that_does_not_end_at_the_family_name_names_no_entry() {
    let item: &[Entry<'_>] = &[("", 0, &[9000])];
    let mut bytes = recipe(&[("1001", 1, &[])], &[item]);
    let name_at = bytes
        .windows(16)
        .position(|window| window == b"body_recipe_data")
        .unwrap();
    assert!(super::last_entry(&bytes, 0, name_at).is_some());
    assert!(super::last_entry(&bytes, 12, name_at).is_none());
    // The zero word that ends the entry of the further item.
    bytes[name_at - 8] = 1;
    assert!(super::last_entry(&bytes, 0, name_at).is_none());
}

#[test]
fn the_entries_before_the_last_one_give_the_earlier_links() {
    let item: &[Entry<'_>] = &[("1009", 9, &[])];
    let entries: [Entry<'_>; 3] = [("1001", 1, &[]), ("1002", 2, &[]), ("1003", 3, &[])];
    let cases: [(usize, usize, &[&[Entry<'_>]]); 4] =
        [(3, 2, &[item]), (3, 2, &[]), (1, 0, &[item]), (0, 0, &[])];
    for (count, earlier, items) in cases {
        let bytes = recipe(&entries[..count], items);
        let name_at = bytes
            .windows(16)
            .position(|window| window == b"body_recipe_data")
            .unwrap();
        let links = super::earlier_links(&bytes, 0, name_at);
        let expected = [("1001", 1), ("1002", 2)];
        assert_eq!(
            links
                .iter()
                .map(|link| (link.design_id.as_str(), link.design_reference))
                .collect::<Vec<_>>(),
            expected[..earlier]
        );
        assert!(super::earlier_links(&bytes, 12, name_at).is_empty());
    }
}
