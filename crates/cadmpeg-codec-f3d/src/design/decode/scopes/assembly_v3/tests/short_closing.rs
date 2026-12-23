// SPDX-License-Identifier: Apache-2.0
//! The version-3 grammar of an `Assemble` tail in the short closing form: two
//! associated references, the zero separator, the two flag bytes and a
//! closing reference to the scope.

use super::*;
use crate::records::feature::scope_layout::OptionalTailReference;
use cadmpeg_core::serde_erase::json;

pub(super) const SCOPE: u32 = 30;
/// The construction record of the fixture's second connector.
pub(super) const SECOND_CONSTRUCTION: u32 = 20;

/// The record that a reference in the tail's reference slot names.
const SLOT_TARGET: u32 = 63;

/// The plain version-3 fixture with its tail replaced by the short closing
/// form whose associated references are `associated`.
fn short_closing_fixture(
    associated: [u32; 2],
) -> (Vec<u8>, DesignParameterScope, StreamTypes<'static>) {
    short_closing_fixture_with_slot(associated, OptionalTailReference::Null)
}

/// The short closing form with the reference slot form `slot`. A present
/// slot names [`SLOT_TARGET`], a record of the registered slot type.
fn short_closing_fixture_with_slot(
    associated: [u32; 2],
    slot: OptionalTailReference,
) -> (Vec<u8>, DesignParameterScope, StreamTypes<'static>) {
    let (bytes, scope, _, types) = short_closing_fixture_with_owners(associated, slot);
    (bytes, scope, types)
}

/// [`short_closing_fixture_with_slot`] with the alignment owners of the scope.
pub(super) fn short_closing_fixture_with_owners(
    associated: [u32; 2],
    slot: OptionalTailReference,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignParameterOwner>,
    StreamTypes<'static>,
) {
    let (bytes, mut scope, owners, mut types) = fixture(false, false, false, 8);
    let ordinal_at = usize::try_from(scope.feature_ordinal_offset()).unwrap();
    let mut out = bytes[..ordinal_at].to_vec();
    out.extend(1_u32.to_le_bytes());
    out.extend([0; 8]);
    out.extend(2_u32.to_le_bytes());
    for index in associated {
        reference(&mut out, index, false);
    }
    out.extend([0; 3]);
    reference(&mut out, 60, false);
    match slot {
        OptionalTailReference::Absent => {}
        OptionalTailReference::Null => out.push(0),
        OptionalTailReference::Present => {
            reference(&mut out, SLOT_TARGET, false);
            types.insert(u64::from(SLOT_TARGET), (ADDITIONAL_TAIL_TYPE_GUID, 1));
        }
    }
    out.extend(0_u32.to_le_bytes());
    out.extend(7_u32.to_le_bytes());
    out.extend(0_f64.to_le_bytes());
    out.extend(9_u32.to_le_bytes());
    reference(&mut out, 61, false);
    out.extend([0, 0]);
    reference(&mut out, 62, false);
    reference(&mut out, SCOPE, false);
    out.push(0);
    let end = out.len();
    assert_eq!(end - ordinal_at, 108 + slot.width());
    indexed_header(&mut out, *b"498", SCOPE);
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(end);
            draft.paired_byte_offset = u64_from_index(end);
        })
        .unwrap();
    (out, scope, owners, types)
}

#[test]
fn the_short_closing_tail_names_the_scope_and_the_second_connector_construction() {
    let (bytes, scope, types) = short_closing_fixture([SCOPE, SECOND_CONSTRUCTION]);
    let grammar = parse(&bytes, &scope, &types).unwrap();
    assert_eq!(
        grammar.frames[1].reference_record_index,
        SECOND_CONSTRUCTION
    );
    let links = grammar.tail_links.unwrap();
    assert_eq!(links.count.value, 2);
    assert_eq!(
        links
            .references
            .iter()
            .map(|reference| reference.value)
            .collect::<Vec<_>>(),
        [SCOPE, SECOND_CONSTRUCTION]
    );
}

#[test]
fn the_short_closing_tail_refuses_associated_references_to_other_records() {
    for associated in [
        [SCOPE, SECOND_CONSTRUCTION + 1],
        [SECOND_CONSTRUCTION, SCOPE],
        [SCOPE, 10],
    ] {
        let (bytes, scope, types) = short_closing_fixture(associated);
        assert!(parse(&bytes, &scope, &types).is_none(), "{associated:?}");
    }
}

/// The tail offset of the reference slot: the ordinal, eight zero bytes, the
/// associated count, two associated references, three zero bytes and the
/// first tail reference.
const SLOT_AT: u64 = 4 + 8 + 4 + 2 * 11 + 3 + 11;

fn parse_scope(bytes: &[u8], scope: &DesignParameterScope) -> Option<DesignParameterScope> {
    super::super::super::parameter_scope::parse_parameter_scope_with_type_guid(
        bytes,
        &IndexedRecordOffsets::build(bytes),
        SCOPE,
        &scope.class_tag,
        0,
        Some(TYPE_GUID),
    )
    .unwrap()
}

#[test]
fn the_short_closing_tail_reads_each_reference_slot_form() {
    for (slot, previous_history) in [
        (OptionalTailReference::Absent, SLOT_AT),
        (OptionalTailReference::Null, SLOT_AT + 1),
        (OptionalTailReference::Present, SLOT_AT + 11),
    ] {
        let (bytes, scope, owners, types) =
            short_closing_fixture_with_owners([SCOPE, SECOND_CONSTRUCTION], slot);
        let grammar = parse(&bytes, &scope, &types).unwrap();
        assert_eq!(
            grammar.additional_tail_reference,
            (slot == OptionalTailReference::Present).then(|| Located {
                value: SLOT_TARGET,
                offset: scope.feature_ordinal_offset() + SLOT_AT,
            }),
            "{slot:?}"
        );
        assert_eq!(grammar.tail_links.unwrap().count.value, 2, "{slot:?}");

        let mut parsed = parse_scope(&bytes, &scope).expect("the Assemble scope");
        parsed.id.clone_from(&scope.id);
        assert_eq!(parsed.paired_byte_offset(), scope.paired_byte_offset());
        assert_eq!(
            parsed.previous_history_state_id_offset(),
            Some(scope.feature_ordinal_offset() + previous_history),
            "{slot:?}"
        );
        assert_eq!(short_closing_slot(&parsed), Some(slot));
        assert!(
            unverified_slot_reference(&bytes, &parsed, Some(TYPE_GUID), &types).is_none(),
            "{slot:?}"
        );
        let alignment = crate::test_support::with_decode_context(|ctx| {
            super::super::super::assembly_alignment::exact_assembly_alignment_with_types(
                ctx,
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &parsed,
                &owners,
                &types,
            )
        })
        .unwrap()
        .unwrap_or_else(|| panic!("the joint alignment of the {slot:?} slot form"));
        assert!(
            valid_alignment(&parsed, &alignment, &types, &owners),
            "{slot:?}"
        );
        assert_eq!(
            alignment.additional_tail_reference, grammar.additional_tail_reference,
            "{slot:?}"
        );
        let wire = json::to_value(&parsed).unwrap();
        let round_trip: DesignParameterScope = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(round_trip).unwrap(), wire, "{slot:?}");
    }
}

#[test]
fn a_slot_reference_needs_a_target_of_the_registered_slot_type() {
    for (what, row) in [
        ("other type", Some((JOINT_TYPE_GUID, 1))),
        ("other version", Some((ADDITIONAL_TAIL_TYPE_GUID, 2))),
        ("no type row", None),
    ] {
        let (bytes, scope, mut types) = short_closing_fixture_with_slot(
            [SCOPE, SECOND_CONSTRUCTION],
            OptionalTailReference::Present,
        );
        types.remove(&u64::from(SLOT_TARGET));
        if let Some(row) = row {
            types.insert(u64::from(SLOT_TARGET), row);
        }
        assert!(parse(&bytes, &scope, &types).is_none(), "{what}");
        let parsed = parse_scope(&bytes, &scope).expect("the scope envelope");
        assert_eq!(
            unverified_slot_reference(&bytes, &parsed, Some(TYPE_GUID), &types)
                .map(|loss| loss.code),
            Some(crate::loss::F3dLossCode::AssemblyTailSlotUnverified.kind()),
            "{what}"
        );
    }
}

#[test]
fn an_omitted_or_referenced_slot_needs_the_registered_assemble_type() {
    for slot in [
        OptionalTailReference::Absent,
        OptionalTailReference::Present,
    ] {
        let (bytes, scope, _) = short_closing_fixture_with_slot([SCOPE, SECOND_CONSTRUCTION], slot);
        assert!(
            super::super::super::parameter_scope::parse_parameter_scope_with_type_guid(
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                SCOPE,
                &scope.class_tag,
                0,
                None,
            )
            .unwrap()
            .is_none(),
            "{slot:?}"
        );
    }
}

#[test]
fn a_slot_reference_without_its_marker_is_refused() {
    let (mut bytes, scope, types) = short_closing_fixture_with_slot(
        [SCOPE, SECOND_CONSTRUCTION],
        OptionalTailReference::Present,
    );
    bytes[usize::try_from(scope.feature_ordinal_offset() + SLOT_AT).unwrap()] = 2;
    assert!(parse(&bytes, &scope, &types).is_none());
    assert!(parse_scope(&bytes, &scope).is_none());
}

#[test]
fn only_a_slot_reference_that_the_grammar_does_not_read_reports_a_loss() {
    for (slot, unverified) in [
        (OptionalTailReference::Absent, false),
        (OptionalTailReference::Null, false),
        (OptionalTailReference::Present, true),
    ] {
        for row in [None, Some((TYPE_GUID, 6))] {
            let (bytes, scope, mut types) =
                short_closing_fixture_with_slot([SCOPE, SECOND_CONSTRUCTION], slot);
            types.remove(&u64::from(SCOPE));
            if let Some(row) = row {
                types.insert(u64::from(SCOPE), row);
            }
            assert!(parse(&bytes, &scope, &types).is_none(), "{slot:?} {row:?}");
            let parsed = parse_scope(&bytes, &scope).expect("the scope envelope");
            assert_eq!(short_closing_slot(&parsed), Some(slot));
            assert_eq!(
                unverified_slot_reference(&bytes, &parsed, Some(TYPE_GUID), &types)
                    .map(|loss| loss.code),
                unverified.then(|| crate::loss::F3dLossCode::AssemblyTailSlotUnverified.kind()),
                "{slot:?} {row:?}"
            );
        }
    }
}

#[test]
fn the_slot_loss_needs_the_registered_assemble_class_type() {
    let (bytes, scope, mut types) = short_closing_fixture_with_slot(
        [SCOPE, SECOND_CONSTRUCTION],
        OptionalTailReference::Present,
    );
    types.remove(&u64::from(SCOPE));
    let parsed = parse_scope(&bytes, &scope).expect("the scope envelope");
    for type_guid in [None, Some(JOINT_TYPE_GUID)] {
        assert!(
            unverified_slot_reference(&bytes, &parsed, type_guid, &types).is_none(),
            "{type_guid:?}"
        );
    }
}

/// Label units that make a labeled 78-byte tail as long as the tail that
/// omits its slot: `78 + 2 * 15 = 108`.
const LABEL_UNITS: usize = 15;

#[test]
fn a_labeled_tail_of_the_omitted_slot_length_has_no_slot_form() {
    let (bytes, scope, _, _) = fixture(false, false, false, 8);
    let ordinal_at = usize::try_from(scope.feature_ordinal_offset()).unwrap();
    let mut out = bytes[..ordinal_at].to_vec();
    out.extend(1_u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(u32::try_from(LABEL_UNITS).unwrap().to_le_bytes());
    for unit in "ABCDEFGHIJKLMNO".encode_utf16() {
        out.extend(unit.to_le_bytes());
    }
    out.extend(0_u32.to_le_bytes());
    out.extend([0; 3]);
    reference(&mut out, 60, false);
    out.push(0);
    out.extend(0_u32.to_le_bytes());
    out.extend(7_u32.to_le_bytes());
    out.extend(0_f64.to_le_bytes());
    out.extend(9_u32.to_le_bytes());
    reference(&mut out, 61, false);
    out.extend([1, 0, 0]);
    reference(&mut out, 62, false);
    out.push(0);
    out.push(0);
    let end = out.len();
    assert_eq!(end - ordinal_at, 108);
    indexed_header(&mut out, *b"498", SCOPE);
    let mut scope = scope;
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(end);
            draft.paired_byte_offset = u64_from_index(end);
        })
        .unwrap();
    let parsed = parse_scope(&out, &scope).expect("the labeled Assemble scope");
    assert_eq!(
        parsed.previous_history_state_id_offset(),
        Some(
            scope.feature_ordinal_offset()
                + u64_from_index(
                    crate::layout::named_parameter_scope_tail::PREVIOUS_HISTORY_STATE_ID
                        + 2 * LABEL_UNITS
                )
        )
    );
    assert_eq!(short_closing_slot(&parsed), None);
}
