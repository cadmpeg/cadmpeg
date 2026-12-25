// SPDX-License-Identifier: Apache-2.0
use super::{LimitPlaces, Reader, PATH_WRAPPER_TYPE_GUID};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use crate::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use crate::records::mesh::DesignOccurrenceKey;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::test_support::lp_utf16;

const NIL: &str = "00000000-0000-0000-0000-000000000000";
const ASSET: &str = "11111111-1111-1111-1111-111111111111";
const ROOT: &str = "22222222-2222-2222-2222-222222222222";
const COMPONENT: &str = "33333333-3333-3333-3333-333333333333";
const KEYS: [&str; 2] = [
    "44444444-4444-4444-4444-444444444444",
    "55555555-5555-5555-5555-555555555555",
];
/// The types of the record classes 256, 257 and so on.
const TYPES: [(&str, u32); 6] = [
    (LOCATOR_TYPE, 3),
    (LOCATOR_TYPE, 5),
    (PATH_WRAPPER_TYPE_GUID, 1),
    (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4),
    (SELECTION_TYPE, 2),
    (SELECTION_TYPE, 3),
];
const SCOPE: u32 = 40;

fn header(bytes: &mut Vec<u8>, class: &str, index: u32) {
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(class.as_bytes());
    bytes.extend(index.to_le_bytes());
}

fn reference(bytes: &mut Vec<u8>, index: u32) {
    bytes.push(1);
    bytes.extend(u64::from(index).to_le_bytes());
    bytes.extend([0; 2]);
}

/// The locator 100 of type version 3 or 5, its wrapper 102 and its path 101
/// through the occurrences `keys`.
fn locator(version: u32, z: Option<f64>, keys: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (class, prefix) = if version == 3 {
        ("256", 10)
    } else {
        ("257", 45)
    };
    header(&mut bytes, class, 100);
    bytes.extend(std::iter::repeat_n(0, prefix));
    reference(&mut bytes, 415);
    match z {
        None => bytes.push(1),
        Some(z) => {
            bytes.push(0);
            let mut rows = SketchPlacementMatrix::IDENTITY.rows();
            rows[2][3] = z;
            for value in rows.iter().flatten() {
                bytes.extend(value.to_le_bytes());
            }
        }
    }
    bytes.push(0);
    reference(&mut bytes, SCOPE);
    reference(&mut bytes, 102);
    bytes.extend([0; 6]);
    header(&mut bytes, "259", 101);
    bytes.extend([0; 10]);
    bytes.extend(u32::try_from(keys.len()).unwrap().to_le_bytes());
    if keys.is_empty() {
        lp_utf16(&mut bytes, NIL);
        bytes.extend([0; 4]);
        bytes.extend(1_u64.to_le_bytes());
    } else {
        for key in keys {
            lp_utf16(&mut bytes, key);
        }
        lp_utf16(&mut bytes, ASSET);
        lp_utf16(&mut bytes, COMPONENT);
        bytes.extend(2_u64.to_le_bytes());
    }
    lp_utf16(&mut bytes, ASSET);
    lp_utf16(&mut bytes, ROOT);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 8]);
    header(&mut bytes, "258", 102);
    bytes.extend([0; 11]);
    bytes.extend(1_u32.to_le_bytes());
    reference(&mut bytes, 101);
    bytes
}

fn reader(bytes: &[u8]) -> Reader<'_> {
    Reader {
        bytes,
        offsets: IndexedRecordOffsets::build(bytes),
        types: TYPES
            .iter()
            .map(|(guid, version)| ((*guid).to_owned(), *version))
            .collect(),
    }
}

#[test]
fn a_locator_of_each_version_names_the_component_at_the_end_of_its_path() {
    for version in [3, 5] {
        for z in [None, Some(0.7)] {
            let bytes = locator(version, z, &KEYS);
            let found = reader(&bytes).place(SCOPE, 100).expect("a component");
            assert_eq!(found.context.as_str(), COMPONENT);
            let keys: Vec<_> = found
                .place
                .keys
                .iter()
                .map(DesignOccurrenceKey::as_str)
                .collect();
            assert_eq!(keys, KEYS);
            let height = found.place.placement.rows()[2][3];
            assert_eq!(height.to_bits(), z.unwrap_or(0.0).to_bits());
        }
    }
}

#[test]
fn a_path_without_occurrences_names_the_root_component() {
    let bytes = locator(5, None, &[]);
    let found = reader(&bytes).place(SCOPE, 100).expect("a component");
    assert_eq!(found.context.as_str(), ROOT);
    assert!(found.place.keys.is_empty());
}

#[test]
fn a_locator_of_another_scope_or_with_another_flag_names_no_component() {
    let mut bytes = locator(5, None, &KEYS);
    assert_eq!(reader(&bytes).place(SCOPE + 1, 100), None);
    assert_eq!(bytes[67], 1);
    bytes[67] = 2;
    assert_eq!(reader(&bytes).place(SCOPE, 100), None);
}

#[test]
fn a_recipe_selection_of_each_version_names_its_context() {
    for (class, prefix) in [("260", 11), ("261", 12)] {
        let mut bytes = Vec::new();
        header(&mut bytes, class, 110);
        bytes.extend(std::iter::repeat_n(0, prefix));
        reference(&mut bytes, 113);
        bytes.extend(1_u32.to_le_bytes());
        lp_utf16(&mut bytes, ASSET);
        lp_utf16(&mut bytes, COMPONENT);
        let context = reader(&bytes).member_context(110).expect("a context");
        assert_eq!(context.as_str(), COMPONENT);
    }
}

#[test]
fn two_occurrences_of_one_component_are_two_places() {
    let place = |context: &str, key: &str| {
        let mut found = reader(&locator(5, None, &[key]))
            .place(SCOPE, 100)
            .expect("a component");
        found.context = context.to_owned().try_into().unwrap();
        found
    };
    let own = || place(COMPONENT, KEYS[0]);
    for (target, same_component, apart) in [
        (own(), true, false),
        (place(COMPONENT, KEYS[1]), true, true),
        (place(ROOT, KEYS[1]), false, true),
    ] {
        let places = LimitPlaces { own: own(), target };
        assert_eq!(
            (places.same_component(), places.apart()),
            (same_component, apart),
            "{places:?}"
        );
    }
}

#[test]
fn the_letter_case_of_a_key_makes_no_other_occurrence() {
    let place = |key: &str| {
        reader(&locator(5, None, &[key]))
            .place(SCOPE, 100)
            .expect("a component")
    };
    let places = LimitPlaces {
        own: place("aaaaaaaa-1111-1111-1111-111111111111"),
        target: place("AAAAAAAA-1111-1111-1111-111111111111"),
    };
    assert_ne!(places.own.place.keys, places.target.place.keys);
    assert!(!places.apart());
}
