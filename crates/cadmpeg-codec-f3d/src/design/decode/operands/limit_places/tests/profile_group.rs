// SPDX-License-Identifier: Apache-2.0
//! The components that the locators and the members of a profile group name.

use cadmpeg_core::serde_erase::json;
use std::cell::Cell;

use super::super::{GroupPlaces, Reader, BODY_SELECTION_TYPE};
use crate::design::decode::occurrence_path::PATH_WRAPPER_TYPE_GUID;
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::history::operand_group_wire;
use crate::test_support::{lp_utf16, push_typed_path_suffix};
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

const ASSET: &str = "11111111-1111-1111-1111-111111111111";
const OWN: &str = "22222222-2222-2222-2222-222222222222";
const OTHER: &str = "aaaaaaaa-3333-3333-3333-333333333333";
const OTHER_IN_CAPITALS: &str = "AAAAAAAA-3333-3333-3333-333333333333";
const OWN_KEY: &str = "44444444-4444-4444-4444-444444444444";
const OTHER_KEY: &str = "55555555-5555-5555-5555-555555555555";
/// The types of the class tags `256` and up, with their versions.
const TYPES: [(&str, u32); 6] = [
    (LOCATOR_TYPE, 3),
    (PATH_WRAPPER_TYPE_GUID, 1),
    (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4),
    (SELECTION_TYPE, 2),
    (SELECTION_TYPE, 3),
    (BODY_SELECTION_TYPE, 1),
];
/// The profile role `0x0000004100000000`.
const PROFILE: u64 = 0x41 << 32;
const SCOPE: u32 = 40;
const GROUP: &str = "f3d:Design/BulkStream.dat:group#43";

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

/// The identity locator `index`, its wrapper and its path to `context`.
fn locator(bytes: &mut Vec<u8>, index: u32, key: &str, context: &str) {
    header(bytes, "256", index);
    bytes.extend([0; 10]);
    reference(bytes, 415);
    bytes.extend([1, 0]);
    reference(bytes, SCOPE);
    reference(bytes, index + 1);
    bytes.extend([0; 6]);
    header(bytes, "257", index + 1);
    bytes.extend([0; 10]);
    bytes.push(1);
    bytes.extend(1_u32.to_le_bytes());
    reference(bytes, index + 2);
    header(bytes, "258", index + 2);
    bytes.extend([0; 10]);
    bytes.extend(1_u32.to_le_bytes());
    lp_utf16(bytes, key);
    push_typed_path_suffix(bytes, [ASSET, context]);
}

/// The recipe selection `index` of type `version` in the component of
/// `context`.
fn selection(bytes: &mut Vec<u8>, index: u32, version: u32, context: &str) {
    let (class, prefix) = if version == 2 {
        ("259", 11)
    } else {
        ("260", 12)
    };
    header(bytes, class, index);
    bytes.extend(std::iter::repeat_n(0, prefix));
    reference(bytes, 416);
    bytes.extend(1_u32.to_le_bytes());
    lp_utf16(bytes, ASSET);
    lp_utf16(bytes, context);
}

fn reader(bytes: &[u8]) -> Reader<'_> {
    Reader {
        refused: Cell::default(),
        bytes,
        offsets: IndexedRecordOffsets::build(bytes),
        types: TYPES
            .iter()
            .map(|(guid, version)| ((*guid).to_owned(), *version))
            .collect(),
    }
}

fn read(second: &str, contexts: [&str; 2], operand: bool) -> GroupPlaces {
    let mut bytes = Vec::new();
    locator(&mut bytes, 100, OWN_KEY, OWN);
    locator(&mut bytes, 110, OTHER_KEY, second);
    for ((index, version), context) in [(120, 2), (130, 3)].into_iter().zip(contexts) {
        selection(&mut bytes, index, version, context);
    }
    let reader = reader(&bytes);
    let mut wire = operand_group_wire(GROUP, SCOPE, &[120, 130]);
    wire["role"] = PROFILE.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.frame.auxiliary_records = [100, 110]
        .map(|value| Located { value, offset: 0 })
        .to_vec();
    let mut places = GroupPlaces::default();
    reader.group(&group, operand, &mut places);
    places
}

#[test]
fn a_profile_group_selects_recipes_in_the_component_of_its_second_locator() {
    let places = read(OTHER, [OTHER, OTHER_IN_CAPITALS], false);
    let found = &places.recipe_profiles[GROUP];
    assert_eq!(found.own.context.as_str(), OWN);
    assert_eq!(found.own.place.keys[0].as_str(), OWN_KEY);
    assert_eq!(found.target.context.as_str(), OTHER);
    assert_eq!(found.target.place.keys[0].as_str(), OTHER_KEY);
    assert!(places.limits.is_empty());

    for contexts in [[OTHER, OWN], [OWN, OTHER]] {
        let places = read(OTHER, contexts, false);
        assert!(places.recipe_profiles.is_empty(), "{contexts:?}");
        assert_eq!(places.profiles.len(), 1, "{contexts:?}");
    }
    let of_another_feature = read(OTHER, [OTHER, OTHER], true);
    assert!(of_another_feature.recipe_profiles.is_empty());
    assert_eq!(of_another_feature.profiles.len(), 1);
    assert!(read(OWN, [OWN, OWN], false).recipe_profiles.is_empty());
}

/// f3d.md §3.1: a whole-body member stores the body context of its component
/// after its persistent references.
#[test]
fn a_whole_body_member_names_the_component_of_its_context() {
    let mut bytes = Vec::new();
    locator(&mut bytes, 110, OTHER_KEY, OTHER);
    let braced = format!("{{{OTHER}}}");
    let longer = format!("{OTHER}A");
    let members = [
        (120, 0, OTHER_IN_CAPITALS),
        (130, 2, OWN),
        (150, 1, braced.as_str()),
        (160, 0, &braced[..37]),
        (165, 0, longer.as_str()),
    ];
    for (index, pairs, context) in members {
        header(&mut bytes, "261", index);
        bytes.extend([0; 10]);
        bytes.extend(u32::to_le_bytes(pairs));
        for pair in 0..pairs {
            bytes.extend(u64::from(pair + 1).to_le_bytes());
            bytes.extend(3_u32.to_le_bytes());
        }
        reference(&mut bytes, index + 3);
        bytes.extend(1_u32.to_le_bytes());
        lp_utf16(&mut bytes, ASSET);
        lp_utf16(&mut bytes, context);
        bytes.extend(2_u32.to_le_bytes());
    }
    header(&mut bytes, "259", 170);
    let reader = reader(&bytes);
    let place = reader.place(SCOPE, 110).unwrap();
    let names = |member: u32| {
        let wire = operand_group_wire(GROUP, SCOPE, &[member]);
        let group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
        assert!(!reader.selects_in(&group, &place));
        reader.names(&group, &place)
    };
    assert_eq!(names(120), Some(true));
    assert_eq!(names(130), Some(false));
    assert_eq!(names(150), Some(true));
    assert_eq!(names(170), None);
    assert_eq!(names(160), None);
    assert_eq!(names(165), None);
}
