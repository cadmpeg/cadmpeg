// SPDX-License-Identifier: Apache-2.0
//! Standard Thread scopes whose trailer has typed owner references.

mod counted_groups;

use super::*;
use crate::design::test_support::parameter_owner_wire;
use crate::test_support::{indexed_header, lp_utf16, typed_local_reference};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 40;
const OFFSET: u32 = 50;
const LENGTH: u32 = 60;
/// Two pairs of a face-selection group and its member.
const PAIRS: [u32; 4] = [70, 71, 80, 81];

/// The scope record up to the end of its trailer, which names the `length` and
/// `offset` owners and `groups`.
fn scope_bytes([length, offset]: [u32; 2], groups: &[u32]) -> Vec<u8> {
    let mut bytes = scope_bytes_to_trailer([0, 2, 0, 0, 0]);
    bytes.push(0);
    typed_local_reference(&mut bytes, u64::from(length), PARAMETER_OWNER_TYPE_GUID);
    typed_local_reference(&mut bytes, u64::from(offset), PARAMETER_OWNER_TYPE_GUID);
    bytes.push(1);
    bytes.extend(u32::try_from(groups.len()).unwrap().to_le_bytes());
    for group in groups {
        typed_local_reference(&mut bytes, u64::from(*group), OPERAND_GROUP_TYPE_GUID);
    }
    bytes
}

/// The scope record with the construction `marker` up to its trailer.
fn scope_bytes_to_trailer(marker: [u8; 5]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", SCOPE);
    bytes.extend([0; 10]);
    bytes.extend(60.0_f64.to_le_bytes());
    bytes.push(1);
    for text in ["6g", "M10x1.5", "10.0", "ISO Metric profile"] {
        lp_utf16(&mut bytes, text);
    }
    bytes.extend(marker);
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend(0.8_f64.to_le_bytes());
    bytes.push(0);
    bytes.extend(0.15_f64.to_le_bytes());
    bytes.extend(0.9_f64.to_le_bytes());
    bytes
}

fn read(references: &[u32], groups: &[u32]) -> Result<(DesignThreadForm, Vec<u32>), ThreadRefusal> {
    read_owners(references, [LENGTH, OFFSET], groups)
}

fn read_owners(
    references: &[u32],
    named: [u32; 2],
    groups: &[u32],
) -> Result<(DesignThreadForm, Vec<u32>), ThreadRefusal> {
    read_bytes(&scope_bytes(named, groups), references)
}

fn read_bytes(
    bytes: &[u8],
    references: &[u32],
) -> Result<(DesignThreadForm, Vec<u32>), ThreadRefusal> {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#0"),
        scope::DesignFeatureKind::Thread,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = u64::try_from(bytes.len()).unwrap();
            draft.reference_members = ReferenceRun::unlocated(references.to_vec());
            draft.layout_fixture_frame();
        })
        .unwrap();
    let owners = [(OFFSET, 0, 0.4), (LENGTH, 1, 0.9)].map(|(record, local_ordinal, value)| {
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            local_ordinal,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(value).unwrap(),
            ..parameter_owner_wire(STREAM, SCOPE, record)
        })
        .unwrap()
    });
    exact_thread_construction(bytes, &scope, &owners).map(|construction| {
        assert!(construction.form.face_groups_hold(
            &construction.face_group_record_indices,
            &scope,
            &owners
        ));
        assert_eq!(construction.designation.as_str(), "M10x1.5");
        assert!(!construction.modeled);
        (construction.form, construction.face_group_record_indices)
    })
}

#[test]
fn typed_owners_stand_before_or_after_the_face_group_pairs() {
    let [first, first_member, second, second_member] = PAIRS;
    let groups = [first, second];
    assert_eq!(
        read(
            &[OFFSET, LENGTH, first, first_member, second, second_member],
            &groups
        ),
        Ok((DesignThreadForm::StandardOwnersLeading, groups.to_vec()))
    );
    assert_eq!(
        read(
            &[first, first_member, second, second_member, OFFSET, LENGTH],
            &groups
        ),
        Ok((DesignThreadForm::StandardOwnersTrailing, groups.to_vec()))
    );
    assert_eq!(
        read(&[first, first_member, OFFSET, LENGTH], &[first]),
        Ok((DesignThreadForm::StandardOwnersTrailing, vec![first]))
    );
}

#[test]
fn a_zero_block_can_stand_before_the_count_of_typed_face_groups() {
    let [first, first_member, second, second_member] = PAIRS;
    let references = [OFFSET, LENGTH, first, first_member, second, second_member];
    let groups = [first, second];
    let with_block = |zeros: usize| {
        let mut bytes = scope_bytes([LENGTH, OFFSET], &groups);
        let count_at = bytes.len() - groups.len() * TYPED_LOCAL_REFERENCE_LEN - 4;
        bytes.splice(count_at..count_at, std::iter::repeat_n(0, zeros));
        bytes
    };
    let read_form = Ok((DesignThreadForm::StandardOwnersLeading, groups.to_vec()));
    let mut block = with_block(40);
    assert_eq!(read_bytes(&block, &references), read_form);
    for zeros in [4, 39, 41, 80] {
        assert_eq!(
            read_bytes(&with_block(zeros), &references),
            Err(ThreadRefusal::Payload),
            "{zeros}"
        );
    }
    let trailing = [first, first_member, second, second_member, OFFSET, LENGTH];
    assert_eq!(
        read_bytes(&block, &trailing),
        Ok((DesignThreadForm::StandardOwnersTrailing, groups.to_vec()))
    );
    let mut marked = block.clone();
    let block_end = marked.len() - groups.len() * TYPED_LOCAL_REFERENCE_LEN - 4;
    marked[block_end - 1] = 1;
    assert_eq!(
        read_bytes(&marked, &references),
        Err(ThreadRefusal::Payload)
    );

    // The owner-marked prologue.
    block.splice(20..21, [1, 0, 0, 0, 0]);
    assert_eq!(read_bytes(&block, &references), read_form);
}

#[test]
fn typed_owners_in_another_place_or_order_are_refused() {
    let [first, first_member, second, second_member] = PAIRS;
    for references in [
        [first, first_member, second, second_member, LENGTH, OFFSET],
        [LENGTH, OFFSET, first, first_member, second, second_member],
        [first, first_member, OFFSET, LENGTH, second, second_member],
        [first, first_member, second, OFFSET, LENGTH, second_member],
    ] {
        assert_eq!(
            read(&references, &[first, second]),
            Err(ThreadRefusal::References)
        );
    }
}

#[test]
fn each_owner_that_the_trailer_names_stands_at_its_place() {
    let [group, member, ..] = PAIRS;
    let other = 90;
    for references in [
        [OFFSET, LENGTH, group, member],
        [group, member, OFFSET, LENGTH],
    ] {
        assert!(read(&references, &[group]).is_ok());
        for named in [[other, OFFSET], [LENGTH, other]] {
            assert_eq!(
                read_owners(&references, named, &[group]),
                Err(ThreadRefusal::References)
            );
        }
    }
}

#[test]
fn the_trailer_names_the_face_groups_of_the_pairs_before_typed_owners() {
    let [first, first_member, second, second_member] = PAIRS;
    let references = [first, first_member, second, second_member, OFFSET, LENGTH];
    for groups in [
        &[first][..],
        &[second, first],
        &[first, second_member],
        &[first_member, second],
    ] {
        assert_eq!(read(&references, groups), Err(ThreadRefusal::References));
    }
}
