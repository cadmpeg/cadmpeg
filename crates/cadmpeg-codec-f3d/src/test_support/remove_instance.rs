// SPDX-License-Identifier: Apache-2.0
//! `RemoveInstance` records and their occurrence relations.

use crate::design::decode::scope_tables::SCOPE_MEMBER_TYPE;
use crate::design::decode::scopes::position::OPERATION_BASE_TYPE_GUID;
use crate::test_support::{indexed_header, local_reference, lp_utf16};
use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use cadmpeg_test_support::bytes::push_lp;

/// Class tag of a `RemoveInstance` record.
pub(crate) const REMOVE_TAG: [u8; 3] = *b"256";
/// Class tag of an occurrence relation.
pub(crate) const RELATION_TAG: [u8; 3] = *b"257";
pub(crate) const REMOVE: u32 = 40;
pub(crate) const RELATION: u32 = 41;
const COMPANION: u64 = 90;
/// The timeline item that placed the occurrence.
const PLACING_ITEM: u64 = 42;
pub(crate) const NEW_COMPONENT_GROUP_TYPE_GUID: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
pub(crate) const COMPANION_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";

pub(crate) fn typed_reference(target: u64, guid: &str) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(target.to_le_bytes());
    push_lp(&mut out, guid);
    out.extend([0; 2]);
    out
}

/// The item tail forms of `f3d.md` "Feature item tail".
#[derive(Debug, Clone, Copy)]
pub(crate) enum Tail {
    Plain78,
    Plain77,
    /// The 77-byte form without the zero byte of the null reference slot.
    Plain76,
    Typed196,
}

/// The type rows, with their versions and add-ins, of the two base types whose
/// versions select the item tail and the relation.
pub(crate) type BaseRows = &'static [(&'static str, u32, &'static str)];
/// The versions of the 78-byte tail and the 58-byte relation.
pub(crate) const MARKED: BaseRows = &[
    (OPERATION_BASE_TYPE_GUID, 4, "Fusion"),
    (SCOPE_MEMBER_TYPE, 2, "Fusion"),
];
/// The versions of the 77-byte tail and the 57-byte relation.
pub(crate) const SLOTTED: BaseRows = &[
    (OPERATION_BASE_TYPE_GUID, 4, "Fusion"),
    (SCOPE_MEMBER_TYPE, 1, "Fusion"),
];
/// The versions of the 76-byte and 196-byte tails and of the 57-byte and
/// 177-byte relations.
pub(crate) const UNSLOTTED: BaseRows = &[
    (OPERATION_BASE_TYPE_GUID, 3, "Fusion"),
    (SCOPE_MEMBER_TYPE, 1, "Fusion"),
];

/// The state of an item tail: state bytes, no-result flag, rolled-back flag.
pub(crate) type State = ([u8; 3], u8, u8);

pub(crate) const APPLIED: State = ([0; 3], 0, 0);

pub(crate) fn tail_reference(form: Tail, target: u64, guid: &str) -> Vec<u8> {
    match form {
        Tail::Plain78 | Tail::Plain77 | Tail::Plain76 => local_reference(target),
        Tail::Typed196 => typed_reference(target, guid),
    }
}

pub(crate) fn item_tail(form: Tail, (state, no_result, rolled_back): State) -> Vec<u8> {
    let mut out = 1_u32.to_le_bytes().to_vec();
    out.extend([0; 12]);
    out.extend(state);
    out.extend(tail_reference(
        form,
        COMPANION,
        "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA",
    ));
    if matches!(form, Tail::Plain78 | Tail::Plain77) {
        out.push(0);
    }
    out.extend(u32::MAX.to_le_bytes());
    out.extend(132_u32.to_le_bytes());
    out.extend(0.5_f64.to_le_bytes());
    out.extend(132_u32.to_le_bytes());
    out.extend(tail_reference(
        form,
        COMPANION,
        "5FBE538E-139B-46D4-BCAF-CC796D1E1F78",
    ));
    if matches!(form, Tail::Plain78) {
        out.push(1);
    }
    out.extend([no_result, rolled_back]);
    out.extend(tail_reference(
        form,
        COMPANION,
        "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
    ));
    out.extend([0; 2]);
    let length = match form {
        Tail::Plain78 => 78,
        Tail::Plain77 => 77,
        Tail::Plain76 => 76,
        Tail::Typed196 => 196,
    };
    assert_eq!(out.len(), length, "{form:?}");
    out
}

/// A `RemoveInstance` record up to its paired header: `captured` bytes after
/// the indexed header, the relation reference, the key, the history state, the
/// kind and the item tail.
pub(crate) fn removal(
    captured: &[u8],
    relation: &[u8],
    key: &str,
    kind: &str,
    tail: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, REMOVE_TAG, REMOVE);
    out.extend(captured);
    out.extend(relation);
    lp_utf16(&mut out, key);
    out.extend([0; 7]);
    out.extend(u32::MAX.to_le_bytes());
    lp_utf16(&mut out, kind);
    out.extend(tail);
    out
}

/// The forms of the occurrence relation.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RelationForm {
    Plain57,
    Plain58,
    Typed177,
}

pub(crate) fn relation_record(form: RelationForm, carrier: u64) -> Vec<u8> {
    let reference = |target: u64, guid: &str| match form {
        RelationForm::Typed177 => typed_reference(target, guid),
        RelationForm::Plain57 | RelationForm::Plain58 => local_reference(target),
    };
    let mut out = Vec::new();
    indexed_header(&mut out, RELATION_TAG, RELATION);
    out.extend([0; 10]);
    out.extend(reference(carrier, OCCURRENCE_PLACEMENT_TYPE_GUID));
    if matches!(form, RelationForm::Plain58) {
        out.push(1);
    }
    out.extend([0; 2]);
    out.extend(reference(COMPANION, COMPANION_TYPE_GUID));
    out.push(0);
    out.extend(reference(PLACING_ITEM, NEW_COMPONENT_GROUP_TYPE_GUID));
    let length = match form {
        RelationForm::Plain57 => 57,
        RelationForm::Plain58 => 58,
        RelationForm::Typed177 => 177,
    };
    assert_eq!(out.len(), length, "{form:?}");
    out
}

pub(crate) fn paired(tag: [u8; 3], index: u32, owner: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, tag, index);
    out.extend([0; 8]);
    out.extend(owner);
    out
}

/// `record` with the class tag `tag`.
pub(crate) fn retagged(mut record: Vec<u8>, tag: [u8; 3]) -> Vec<u8> {
    record[4..7].copy_from_slice(&tag);
    record
}
