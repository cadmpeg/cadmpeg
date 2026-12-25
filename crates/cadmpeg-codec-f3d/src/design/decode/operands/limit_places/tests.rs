// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;

use super::{state_profiles, GroupPlaces, LimitPlaces, Reader, PATH_WRAPPER_TYPE_GUID};
use crate::layout::{
    assembly_typed_rigid_group_identity_locator as identity_locator,
    assembly_typed_rigid_group_matrix_locator as matrix_locator,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use crate::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::Located;
use crate::records::mesh::DesignOccurrenceKey;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::DesignConstructionOperandGroup;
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
const TYPES: [(&str, u32); 7] = [
    (LOCATOR_TYPE, 3),
    (LOCATOR_TYPE, 5),
    (PATH_WRAPPER_TYPE_GUID, 1),
    (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4),
    (SELECTION_TYPE, 2),
    (SELECTION_TYPE, 3),
    (LOCATOR_TYPE, 2),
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

/// A reference in the spelling of the records beside a locator of `version`: with
/// the type of its target for version 2.
fn versioned_reference(bytes: &mut Vec<u8>, version: u32, index: u32, guid: &str) {
    if version != 2 {
        reference(bytes, index);
        return;
    }
    bytes.push(1);
    bytes.extend(u64::from(index).to_le_bytes());
    bytes.extend(36_u32.to_le_bytes());
    bytes.extend(guid.as_bytes());
    bytes.extend([0; 2]);
}

/// The locator 100 of type version 2, 3 or 5, its wrapper 102 and its path 101
/// through the occurrences `keys`.
fn locator(version: u32, z: Option<f64>, keys: &[&str]) -> Vec<u8> {
    locator_at(100, version, z, keys)
}

/// The locator `index`, its path `index + 1` and its wrapper `index + 2`.
fn locator_at(index: u32, version: u32, z: Option<f64>, keys: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (class, prefix) = match version {
        2 => ("262", 10),
        3 => ("256", 10),
        _ => ("257", 45),
    };
    header(&mut bytes, class, index);
    bytes.extend(std::iter::repeat_n(0, prefix));
    versioned_reference(&mut bytes, version, 415, ASSET);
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
    if version != 2 {
        bytes.push(0);
    }
    versioned_reference(&mut bytes, version, SCOPE, ASSET);
    versioned_reference(&mut bytes, version, index + 2, PATH_WRAPPER_TYPE_GUID);
    bytes.extend([0; 6]);
    header(&mut bytes, "259", index + 1);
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
    header(&mut bytes, "258", index + 2);
    bytes.extend([0; 11]);
    bytes.extend(1_u32.to_le_bytes());
    versioned_reference(
        &mut bytes,
        version,
        index + 1,
        TYPED_OCCURRENCE_PATH_TYPE_GUID,
    );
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
    for version in [2, 3, 5] {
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
fn a_locator_of_version_two_stores_no_zero_byte_before_its_scope_reference() {
    for (z, scope_reference) in [
        (None, identity_locator::SCOPE_BACKLINK),
        (Some(0.7), matrix_locator::SCOPE_BACKLINK),
    ] {
        let mut bytes = locator(2, z, &KEYS);
        assert_eq!(
            bytes[scope_reference..scope_reference + 5],
            [1, 40, 0, 0, 0]
        );
        bytes.insert(scope_reference, 0);
        assert_eq!(reader(&bytes).place(SCOPE, 100), None);
    }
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

/// The places that the group 43 of the scope reads from a locator through
/// `KEYS`, 7 mm above the root, and a locator through `source`.
fn profile_places(role: u64, source: &[&str]) -> (DesignConstructionOperandGroup, GroupPlaces) {
    group_places(role, source, false)
}

/// As [`profile_places`], for an operand group of a scope that places all of
/// them where `operand`.
fn group_places(
    role: u64,
    source: &[&str],
    operand: bool,
) -> (DesignConstructionOperandGroup, GroupPlaces) {
    let mut bytes = locator_at(100, 5, Some(0.7), &KEYS);
    bytes.extend(locator_at(103, 5, None, source));
    let mut wire =
        crate::test_support::history::operand_group_wire("f3d:test:group#43", SCOPE, &[110]);
    wire["role"] = role.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.frame.auxiliary_records = [100, 103]
        .map(|value| Located { value, offset: 0 })
        .to_vec();
    let mut places = GroupPlaces::default();
    reader(&bytes).group(&group, operand, &mut places);
    (group, places)
}

#[test]
fn a_profile_group_names_the_component_of_its_extrude_and_the_one_of_its_sketch() {
    let (group, places) = profile_places(0x41 << 32, &[]);
    assert!(places.limits.is_empty());
    let mut scopes = [DesignParameterScope::empty(
        "f3d:test:scope#40",
        DesignFeatureKind::Extrude,
        SCOPE,
    )];
    let DesignScopePayloadMut::Extrude(payload) = scopes[0].payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope::default());
    state_profiles(&mut scopes, &[group], places.profiles);
    let [held] = scopes[0].extrude_profile_places() else {
        panic!("the places of one group")
    };
    assert_eq!(held.group_record_index, 43);
    let keys: Vec<_> = held
        .own
        .keys
        .iter()
        .map(DesignOccurrenceKey::as_str)
        .collect();
    assert_eq!(keys, KEYS);
    assert_eq!(held.own.placement.rows()[2][3].to_bits(), 0.7_f64.to_bits());
    assert!(held.source.keys.is_empty());
    assert_eq!(held.source.placement, SketchPlacementMatrix::IDENTITY);
}

#[test]
fn a_profile_of_the_component_of_its_extrude_and_a_body_group_name_no_places() {
    for (role, source) in [(0x41 << 32, &KEYS[..]), (0x8 << 32, &[][..])] {
        let (_, places) = profile_places(role, source);
        assert!(places.limits.is_empty() && places.profiles.is_empty());
    }
}

#[test]
fn an_axis_group_names_its_components_on_a_revolve_alone() {
    let axis = 0x21 << 32;
    let (group, places) = group_places(axis, &[], true);
    let states = |kind: DesignFeatureKind| {
        let mut scopes = [DesignParameterScope::empty(
            "f3d:test:scope#40",
            kind,
            SCOPE,
        )];
        let profiles = places.profiles.clone();
        state_profiles(&mut scopes, std::slice::from_ref(&group), profiles);
        scopes[0].operand_places.clone()
    };
    let held = states(DesignFeatureKind::Revolve);
    let [held] = held.as_slice() else {
        panic!("the places of one group")
    };
    assert_eq!(held.group_record_index, 43);
    assert_eq!((held.own.keys.len(), held.source.keys.len()), (2, 0));
    assert!(states(DesignFeatureKind::Fillet).is_empty());
    assert!(profile_places(axis, &[]).1.profiles.is_empty());
}

#[test]
fn two_locators_of_one_occurrence_path_name_no_places() {
    let mut bytes = locator_at(100, 5, Some(0.7), &KEYS);
    let own = reader(&bytes).place(SCOPE, 100).unwrap();
    let mut second = locator_at(103, 5, None, &KEYS);
    let [old, new] = [COMPONENT, ROOT].map(|text| {
        let mut held = Vec::new();
        lp_utf16(&mut held, text);
        held
    });
    let at = second
        .windows(old.len())
        .position(|held| held == old)
        .unwrap();
    second[at..at + new.len()].copy_from_slice(&new);
    bytes.extend(second);
    let source = reader(&bytes).place(SCOPE, 103).unwrap();
    assert_ne!(own.context, source.context);
    assert_eq!(own.place.keys, source.place.keys);

    let (mut group, _) = profile_places(0x41 << 32, &[]);
    group.frame.auxiliary_records = [100, 103]
        .map(|value| Located { value, offset: 0 })
        .to_vec();
    let mut places = GroupPlaces::default();
    reader(&bytes).group(&group, false, &mut places);
    assert!(places.limits.is_empty() && places.profiles.is_empty());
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
