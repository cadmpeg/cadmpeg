// SPDX-License-Identifier: Apache-2.0

use super::{claimed_twice, joint_claims, names_paths, JointClaims, JOINT_VERSION, TYPE_GUID};
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink,
};
use cadmpeg_f3d_native::records::identity::Located;

const JOINT: u32 = 40;
const SCOPE: u32 = 50;
const OTHER_SCOPE: u32 = 60;
const OCCURRENCE: u32 = 5;
const KEY: &str = "11111111-1111-1111-1111-111111111111";

fn header(bytes: &mut Vec<u8>, record: u32) {
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(b"301");
    bytes.extend(record.to_le_bytes());
}

fn ascii(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
    bytes.extend(text.as_bytes());
}

fn reference(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend(u64::from(record).to_le_bytes());
    bytes.extend([0; 2]);
}

/// A version-5 joint record whose two connectors each name one occurrence.
fn joint_record(properties: &[(&str, &str, [u8; 8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, JOINT);
    bytes.extend([0; 8]);
    bytes.push(0);
    bytes.push(u8::from(!properties.is_empty()));
    if !properties.is_empty() {
        bytes.extend(u32::try_from(properties.len()).unwrap().to_le_bytes());
    }
    for (key, kind, value) in properties {
        ascii(&mut bytes, key);
        ascii(&mut bytes, kind);
        bytes.extend(value);
    }
    bytes.extend([0; 6 * 4]);
    bytes.extend([0; 2 * 4]);
    bytes.push(0);
    bytes.extend(2_u32.to_le_bytes());
    for _ in 0..2 {
        bytes.push(1);
        bytes.extend(1_u32.to_le_bytes());
        reference(&mut bytes, OCCURRENCE);
        reference(&mut bytes, OCCURRENCE + 1);
    }
    bytes
}

fn path() -> DesignAssemblyOperandPath {
    DesignAssemblyOperandPath::try_new_typed(
        DesignAssemblyOperandPathLink {
            locator_reference_offset: 0,
            locator_record_index: 64,
            locator_class_tag: "304".to_owned().try_into().unwrap(),
            locator_byte_offset: 0,
            locator_scope_reference_offset: 0,
            wrapper_record_index: 66,
            wrapper_reference_offset: 0,
            wrapper_class_tag: "382".to_owned().try_into().unwrap(),
            wrapper_byte_offset: 0,
            path_reference_offset: 0,
        },
        65,
        "329".to_owned().try_into().unwrap(),
        None,
        0,
        vec![Located {
            value: KEY.to_owned().try_into().unwrap(),
            offset: 4,
        }],
        Vec::new(),
    )
    .unwrap()
}

#[test]
fn a_joint_record_names_its_paths_with_and_without_properties() {
    let types = [(u64::from(JOINT), (JOINT_TYPE_GUID, JOINT_VERSION))]
        .into_iter()
        .collect::<StreamTypes<'_>>();
    for properties in [&[][..], &[("key", "Double", [0; 8])][..]] {
        let bytes = joint_record(properties);
        let records = indexed_record_offsets_for_test(&bytes);
        let named = names_paths(
            &bytes,
            &records,
            &types,
            JOINT,
            &[path(), path()],
            |record, key| record == OCCURRENCE && key == KEY,
        );
        assert_eq!(named, Some(()), "{} properties", properties.len());
    }
}

/// The claims of two scopes whose bytes both refer to `JOINT` and whose
/// grammars name the joints `stated`.
fn claims_of_two_scopes(stated: [u32; 2]) -> JointClaims {
    let types = [
        (u64::from(JOINT), (JOINT_TYPE_GUID, JOINT_VERSION)),
        (u64::from(OTHER_SCOPE - 1), (JOINT_TYPE_GUID, JOINT_VERSION)),
        (u64::from(SCOPE), (TYPE_GUID, 3)),
        (u64::from(OTHER_SCOPE), (TYPE_GUID, 3)),
    ]
    .into_iter()
    .collect::<StreamTypes<'_>>();
    let mut bytes = Vec::new();
    for scope in [SCOPE, OTHER_SCOPE] {
        header(&mut bytes, scope);
        reference(&mut bytes, JOINT);
    }
    let records = indexed_record_offsets_for_test(&bytes);
    joint_claims(&bytes, &records, &types, |scope, _| {
        Some(stated[usize::from(scope == OTHER_SCOPE)])
    })
}

#[test]
fn a_reference_beside_the_stated_joint_claims_no_joint() {
    let claims = claims_of_two_scopes([JOINT, OTHER_SCOPE - 1]);
    assert_eq!(claims.get(&JOINT), Some(&Some(SCOPE)));
    assert_eq!(claimed_twice(&claims, JOINT, SCOPE), None);
}

#[test]
fn a_joint_that_two_scopes_state_is_one_loss_for_each() {
    let claims = claims_of_two_scopes([JOINT, JOINT]);
    for scope in [SCOPE, OTHER_SCOPE] {
        assert_eq!(
            claimed_twice(&claims, JOINT, scope).map(|loss| loss.code),
            Some(F3dLossCode::AssemblyJointClaimedTwice.kind())
        );
    }
}
