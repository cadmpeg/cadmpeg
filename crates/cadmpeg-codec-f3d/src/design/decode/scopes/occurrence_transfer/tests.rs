// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::lp_utf16;
use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;

fn header(out: &mut Vec<u8>, index: u32) {
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"333");
    out.extend_from_slice(&index.to_le_bytes());
}
fn reference(out: &mut Vec<u8>, index: u32) {
    out.push(1);
    out.extend_from_slice(&index.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
}
fn matrix(out: &mut Vec<u8>, translation: f64) {
    let mut rows: [[f64; 4]; 4] = SketchPlacementMatrix::IDENTITY.into();
    rows[0][3] = translation;
    for value in rows.into_iter().flatten() {
        out.extend_from_slice(&value.to_le_bytes());
    }
}
fn relation(out: &mut Vec<u8>, index: u32, scope: u32, owner: u32, marked_gap: bool) {
    header(out, index);
    out.extend_from_slice(&[0; 10]);
    reference(out, 10);
    if marked_gap {
        out.push(1);
    }
    out.extend_from_slice(&[0; 2]);
    reference(out, 99);
    out.push(0);
    reference(out, scope);
    header(out, index);
    out.extend_from_slice(&[0; 8]);
    reference(out, owner);
}
fn types() -> crate::design::decode::meta::StreamTypes<'static> {
    [
        (10, (OCCURRENCE_PLACEMENT_TYPE_GUID, 0)),
        (11, (COMPONENT_TYPE, 0)),
        (2, (COMPONENT_TYPE, 0)),
        (3, (COMPONENT_TYPE, 0)),
        (5, (CONTEXT_TYPE, 0)),
        (6, (CONTEXT_TYPE, 0)),
        (7, (OWNER_TYPE, 0)),
        (8, (OWNER_TYPE, 0)),
    ]
    .into_iter()
    .collect()
}
fn context(out: &mut Vec<u8>, component: u32, context: u32, collection: u32) {
    header(out, component);
    header(out, context);
    reference(out, collection);
    reference(out, 90);
    header(out, context);
    out.extend_from_slice(&[0; 8]);
    reference(out, component);
    header(out, collection);
}
const PASTE_TYPE: &str = "D57B1A22-9D5A-4D7D-A909-E08C579612CA";

fn fixture(cut: bool, identity: bool, shift: usize) -> (Vec<u8>, DesignParameterScope) {
    fixture_with(cut, identity, shift, false)
}
fn parse(bytes: &[u8], start: u64, localized: bool) -> Option<DesignParameterScope> {
    let records = IndexedRecordOffsets::build(bytes);
    crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid(
        bytes,
        &records,
        21,
        &"333".to_owned().try_into().unwrap(),
        start,
        localized.then_some(PASTE_TYPE),
    )
    .unwrap()
}
fn fixture_with(
    cut: bool,
    identity: bool,
    shift: usize,
    localized: bool,
) -> (Vec<u8>, DesignParameterScope) {
    let key = "11111111-2222-3333-4444-555555555555";
    let mut bytes = Vec::new();
    context(&mut bytes, 2, 5, 7);
    context(&mut bytes, 3, 6, 8);
    header(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 11);
    header(&mut bytes, 11);
    relation(&mut bytes, 12, 20, 7, false);
    relation(&mut bytes, 14, 21, 8, localized && !cut);
    header(&mut bytes, 13);
    if cut {
        bytes.extend_from_slice(&[0; 22]);
        reference(&mut bytes, 12);
        lp_utf16(&mut bytes, key);
        bytes.extend_from_slice(&[0; 7]);
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        lp_utf16(&mut bytes, "RemoveInstance");
        header(&mut bytes, 13);
        bytes.extend_from_slice(&[0; 8]);
        reference(&mut bytes, 7);
    }
    let start = bytes.len();
    header(&mut bytes, 21);
    if cut {
        if shift == 4 {
            bytes.extend_from_slice(&[0; 9]);
            bytes.push(1);
            bytes.extend_from_slice(&[0; 4]);
        } else {
            bytes.extend_from_slice(&[0; 10]);
        }
        reference(&mut bytes, 13);
        reference(&mut bytes, 22);
        bytes.push(1);
        reference(&mut bytes, 23);
        bytes.extend_from_slice(&[0; 4]);
        reference(&mut bytes, 14);
        bytes.push(1);
        bytes.push(u8::from(identity));
        if !identity {
            matrix(&mut bytes, 3.0);
        }
        lp_utf16(&mut bytes, key);
    } else {
        bytes.resize(bytes.len() + 11 + shift, 0);
        reference(&mut bytes, 22);
        bytes.push(0);
        matrix(&mut bytes, 2.0);
        reference(&mut bytes, 23);
        bytes.extend_from_slice(&[0; 4]);
        reference(&mut bytes, 14);
        bytes.extend_from_slice(&[1, 0]);
        matrix(&mut bytes, 3.0);
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    }
    bytes.extend_from_slice(&[0; 3]);
    let count_at = bytes.len();
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 14);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    let kind = match (cut, localized) {
        (true, false) => "CutPaste",
        (false, false) => "CopyPaste",
        (true, true) => "CouperColler",
        (false, true) => "CopierColler",
    };
    lp_utf16(&mut bytes, kind);
    let ordinal_at = bytes.len();
    bytes.resize(ordinal_at + if localized { 88 } else { 87 }, 0);
    bytes[ordinal_at..ordinal_at + 4].copy_from_slice(&1u32.to_le_bytes());
    let paired = bytes.len();
    header(&mut bytes, 21);
    let scope = parse(&bytes, u64::try_from(start).unwrap(), localized).unwrap();
    assert_eq!(scope.paired_byte_offset(), u64::try_from(paired).unwrap());
    assert_eq!(
        scope.reference_count_offset(),
        u64::try_from(count_at).unwrap()
    );
    (bytes, scope)
}

/// The relation of a suppressed or rolled-back paste stores the state flags of
/// the item before its companion reference.
#[test]
fn a_suppressed_or_rolled_back_paste_names_its_occurrence() {
    for member_byte in [false, true] {
        for flags in [[1, 0], [0, 1], [1, 1], [2, 0]] {
            let (mut bytes, scope) = fixture(false, false, 0);
            let relation_at = IndexedRecordOffsets::build(&bytes)
                .first_at_or_after(0, 14)
                .unwrap();
            bytes[relation_at + 32..relation_at + 34].copy_from_slice(&flags);
            if member_byte {
                bytes.insert(relation_at + 32, 1);
            }
            let start = scope.byte_offset() + u64::from(member_byte);
            let scope = parse(&bytes, start, false).unwrap();
            let records = IndexedRecordOffsets::build(&bytes);
            let admitted = flags[0] < 2;
            let transfer = exact_occurrence_transfer(&bytes, &records, &scope, &types());
            assert_eq!(transfer.is_some(), admitted, "{flags:?}");
            let intent = occurrence_transfer_intent(&bytes, &records, &scope, &types()).unwrap();
            assert_eq!(
                intent.occurrence_record_index,
                admitted.then_some(10),
                "{flags:?}"
            );
        }
    }
}
