// SPDX-License-Identifier: Apache-2.0
use std::cell::Cell;

use super::{bind_extrude_profiles, LimitPlace, LimitPlaces, Reader};
use crate::design::decode::occurrence_path::PATH_WRAPPER_TYPE_GUID;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::layout::{
    assembly_typed_rigid_group_identity_locator as identity_locator,
    assembly_typed_rigid_group_matrix_locator as matrix_locator,
};
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::extrusion::{new_body, profile_group};
use crate::test_support::lp_utf16;
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::geometric_relationship::{LOCATOR_TYPE, SELECTION_TYPE};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const NIL: &str = "00000000-0000-0000-0000-000000000000";
const ASSET: &str = "11111111-1111-1111-1111-111111111111";
const ROOT: &str = "22222222-2222-2222-2222-222222222222";

const COMPONENT: &str = "33333333-3333-3333-3333-333333333333";
const KEYS: [&str; 2] = [
    "44444444-4444-4444-4444-444444444444",
    "55555555-5555-5555-5555-555555555555",
];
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

/// The locator 100 of type version 2, 3 or 5, its wrapper 102 and its path 101.
fn locator(version: u32, z: Option<f64>, keys: &[&str]) -> Vec<u8> {
    locator_at(100, version, z, keys)
}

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
    bytes.extend([0; 10]);
    bytes.push(1);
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
        refused: Cell::default(),
        bytes,
        offsets: IndexedRecordOffsets::build(bytes),
        types: TYPES
            .iter()
            .map(|(guid, version)| ((*guid).to_owned(), *version))
            .collect(),
    }
}

#[test]
fn a_locator_of_version_two_names_its_component_without_a_zero_byte_before_its_scope_reference() {
    for (z, scope_reference) in [
        (None, identity_locator::SCOPE_BACKLINK),
        (Some(0.7), matrix_locator::SCOPE_BACKLINK),
    ] {
        let mut bytes = locator(2, z, &KEYS);
        let place = reader(&bytes).place(SCOPE, 100).unwrap();
        assert_eq!(place.context.as_str(), COMPONENT);
        assert_eq!(place.place.keys.len(), KEYS.len());
        let height = place.place.placement.rows()[2][3];
        assert_eq!(height.to_bits(), z.unwrap_or(0.0).to_bits());
        assert_eq!(
            bytes[scope_reference..scope_reference + 5],
            [1, 40, 0, 0, 0]
        );
        bytes.insert(scope_reference, 0);
        assert_eq!(reader(&bytes).place(SCOPE, 100), None);
    }
}

#[test]
fn an_extrude_takes_the_places_of_its_sole_profile_group() {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#40",
        DesignScopePayload::Extrude(None),
        40,
    )
    .unwrap();
    let own = |keys: &[&str]| DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: SketchPlacementMatrix::IDENTITY,
    };
    let places = DesignProfilePlaces {
        group_record_index: 120,
        own: own(&[]),
        source: own(&["aaaaaaaa-1111-1111-1111-111111111111"]),
    };
    let groups = [
        profile_group(40, 120),
        profile_group(41, 130),
        profile_group(40, 140),
    ];
    let stored = [(groups[0].id.clone(), places.clone())];
    let bound = |groups: &[_]| {
        let native = PlanarProfileRef::Native(scope.id.clone());
        let mut extrusion = new_body(&scope, ProfileRef::Planar(native));
        bind_extrude_profiles(std::slice::from_mut(&mut extrusion), groups, &stored);
        extrusion.profile_places
    };
    assert_eq!(bound(&groups[..2]), Some(places));
    assert_eq!(bound(&groups[1..]), None);
    assert_eq!(bound(&groups), None);
}

#[test]
fn the_letter_case_of_a_key_makes_no_other_occurrence() {
    let place = |key: &str| LimitPlace {
        context: COMPONENT.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: vec![key.to_owned().try_into().unwrap()],
            placement: SketchPlacementMatrix::IDENTITY,
        },
    };
    let places = LimitPlaces {
        own: place("aaaaaaaa-1111-1111-1111-111111111111"),
        target: place("AAAAAAAA-1111-1111-1111-111111111111"),
        confirmed: None,
    };
    assert_ne!(places.own.place.keys, places.target.place.keys);
    assert!(!places.apart());
}

#[test]
fn malformed_wrapper_and_path_records_are_rejected() {
    let mut bad_zero = locator(3, None, &KEYS);
    let wrapper_at = bad_zero
        .windows(7)
        .position(|w| w == b"\x03\x00\x00\x00258")
        .unwrap();
    bad_zero[wrapper_at + 11] = 1;
    assert_eq!(reader(&bad_zero).place(SCOPE, 100), None);
    let mut bad_marker = locator(3, None, &KEYS);
    bad_marker[wrapper_at + 21] = 2;
    assert_eq!(reader(&bad_marker).place(SCOPE, 100), None);

    let mut bad_root = locator(3, None, &[]);
    let path_at = bad_root
        .windows(7)
        .position(|w| w == b"\x03\x00\x00\x00259")
        .unwrap();
    bad_root[path_at + 29] = b'1';
    assert_eq!(reader(&bad_root).place(SCOPE, 100), None);

    let mut bad_inline_type = locator(3, None, &KEYS);
    let ref_at = wrapper_at + 26;
    let mut typed = bad_inline_type[ref_at..ref_at + 9].to_vec();
    typed.extend_from_slice(&36_u32.to_le_bytes());
    typed.extend_from_slice(PATH_WRAPPER_TYPE_GUID.as_bytes());
    typed.extend_from_slice(&[0, 0]);
    bad_inline_type.splice(ref_at..ref_at + 11, typed);
    assert_eq!(reader(&bad_inline_type).place(SCOPE, 100), None);
}

#[test]
fn a_path_without_the_marker_behind_its_identity_pair_names_no_place() {
    let mut bytes = locator(3, None, &KEYS);
    let mut component = Vec::new();
    lp_utf16(&mut component, COMPONENT);
    let pair_end = bytes
        .windows(component.len())
        .position(|w| w == component)
        .unwrap()
        + component.len();
    let wrapper_at = bytes
        .windows(7)
        .position(|w| w == b"\x03\x00\x00\x00258")
        .unwrap();
    bytes.drain(pair_end..wrapper_at);
    let reader = reader(&bytes);
    assert_eq!(reader.place(SCOPE, 100), None);
    assert_eq!(reader.refused.take(), Some(101));
}

mod combine_tools;
mod profile_group;
