// SPDX-License-Identifier: Apache-2.0
//! The ordinary Base Feature result-body form with inline-typed references.

use cadmpeg_core::serde_erase::json;

use crate::design::decode::scopes::base_feature::{
    exact_base_feature_construction, exact_base_feature_construction_flagged,
};
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::presentation::BODY_PRESENTATION_TYPE_GUID;

const OTHER_TYPE_GUID: &str = "11111111-2222-3333-4444-555555555555";
const REFERENCE_COUNT_OFFSET: usize = 600;
const FRAME_LENGTH: usize = 900;
/// Length of the fixed scope tail that follows a typed-reference scope's kind.
const TYPED_SCOPE_TAIL_LENGTH: u64 = 196;
/// Offset of the previous history state id within that tail.
const TYPED_SCOPE_PREVIOUS_HISTORY: u64 = 70;

fn typed(bytes: &mut [u8], at: usize, target: u64, guid: &str) {
    bytes[at] = 1;
    bytes[at + 1..at + 9].copy_from_slice(&target.to_le_bytes());
    bytes[at + 9..at + 13].copy_from_slice(&36u32.to_le_bytes());
    bytes[at + 13..at + 49].copy_from_slice(guid.as_bytes());
}

/// Two bodies: the runs of 55-byte entries, the expanded count, the repeated
/// references, the flag, the metadata reference, the count and the results.
fn frame(flag: u8) -> Vec<u8> {
    frame_of_runs(flag, [(101, 0), (102, 3), (301, 0), (302, 0)])
}

/// The frame whose two runs hold the entries `runs`, each a target and its
/// member. The repeated references are 301 and 302.
fn frame_of_runs(flag: u8, runs: [(u64, u32); 4]) -> Vec<u8> {
    let mut bytes = vec![0u8; FRAME_LENGTH];
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&4u32.to_le_bytes());
    let mut at = 24;
    for (target, member) in runs {
        typed(&mut bytes, at, target, BODY_PRESENTATION_TYPE_GUID);
        bytes[at + 51..at + 55].copy_from_slice(&member.to_le_bytes());
        at += 55;
    }
    bytes[at] = 1;
    bytes[at + 7..at + 11].copy_from_slice(&2u32.to_le_bytes());
    at += 11;
    for target in [301u64, 302] {
        typed(&mut bytes, at, target, BODY_PRESENTATION_TYPE_GUID);
        at += 51;
    }
    bytes[at] = flag;
    at += 1;
    typed(&mut bytes, at, 401, OTHER_TYPE_GUID);
    at += 51;
    bytes[at..at + 4].copy_from_slice(&2u32.to_le_bytes());
    at += 4;
    for target in [501u64, 502] {
        typed(&mut bytes, at, target, OTHER_TYPE_GUID);
        at += 51;
    }
    assert!(at <= REFERENCE_COUNT_OFFSET - 79);
    bytes
}

fn scope() -> DesignParameterScope {
    let mut draft = crate::records::feature::scope::DesignParameterScopeDraft {
        id: "f3d:Design/BulkStream.dat:design-parameter-scope#0".into(),
        byte_offset: 0,
        class_tag: crate::records::references::DesignClassTag::try_from("406".to_owned()).unwrap(),
        record_index: 1,
        frame_length: u64::try_from(FRAME_LENGTH).unwrap(),
        kind_offset: 0,
        feature_ordinal: std::num::NonZeroU32::MIN,
        feature_ordinal_offset: 0,
        label: None,
        history_state_id: Some(4),
        previous_history_state_id: Some(3),
        previous_history_state_id_offset: None,
        reference_count_offset: u64::try_from(REFERENCE_COUNT_OFFSET).unwrap(),
        reference_members: crate::records::identity::ReferenceRun::from_columns(
            vec![401],
            vec![u64::try_from(REFERENCE_COUNT_OFFSET).unwrap() + 5],
            "reference_members",
        )
        .unwrap(),
        payload: DesignFeatureKind::BaseFeature.try_into().unwrap(),
        unclosed_construction_operand_groups: Vec::new(),
        deleted_members: None,
        paired_class_tag: crate::records::references::DesignClassTag::try_from("258".to_owned())
            .unwrap(),
        paired_byte_offset: 0,
    }
    .with_fixture_layout();
    draft.kind_offset = draft.reference_count_offset + 12 + 51;
    draft.feature_ordinal_offset = draft.paired_byte_offset - TYPED_SCOPE_TAIL_LENGTH;
    draft.previous_history_state_id_offset =
        Some(draft.feature_ordinal_offset + TYPED_SCOPE_PREVIOUS_HISTORY);
    DesignParameterScope::try_new(draft).unwrap()
}

#[test]
fn typed_result_bodies_read_runs_metadata_and_results() {
    let bytes = frame(0);
    let scope = scope();
    let construction = exact_base_feature_construction(&bytes, &scope)
        .unwrap()
        .expect("typed result-body frame");
    let DesignBaseFeatureConstruction::ResultBodies {
        bodies,
        metadata_record,
        ..
    } = &construction
    else {
        panic!("typed result-body frame selected the wrong form");
    };
    assert!(bodies.iter().map(|body| body.entity.value).eq([101, 102]));
    assert!(bodies
        .iter()
        .map(|body| body.reference.value)
        .eq([301, 302]));
    assert!(bodies.iter().map(|body| body.result.value).eq([501, 502]));
    assert_eq!(
        bodies.iter().nth(1).unwrap().entity.field,
        [0, 0, 3, 0, 0, 0]
    );
    assert!(bodies.iter().map(|body| body.entity.offset).eq([25, 80]));
    assert_eq!(*metadata_record, 401);
    assert!(construction.body_entity_suffixes().eq([101, 102]));
    assert_eq!(
        json::from_value::<DesignBaseFeatureConstruction>(json::to_value(&construction).unwrap())
            .unwrap(),
        construction
    );
}

#[test]
fn typed_result_bodies_name_the_run_that_the_repeat_omits() {
    let bytes = frame_of_runs(0, [(301, 0), (302, 0), (101, 0), (102, 3)]);
    let construction = exact_base_feature_construction(&bytes, &scope())
        .unwrap()
        .expect("typed result-body frame with the passive run first");
    let DesignBaseFeatureConstruction::ResultBodies { bodies, .. } = &construction else {
        panic!("typed result-body frame selected the wrong form");
    };
    assert!(construction.body_entity_suffixes().eq([101, 102]));
    assert!(bodies.iter().map(|body| body.entity.offset).eq([135, 190]));
    assert!(bodies
        .iter()
        .map(|body| (body.reference.value, body.reference.offset))
        .eq([(301, 25), (302, 80)]));
    assert!(bodies.iter().map(|body| body.result.value).eq([501, 502]));
}

#[test]
fn typed_result_bodies_read_the_flag_of_the_count_field() {
    const FLAG: usize = 24 + 4 * 55 + 6;
    let scope = scope();
    let passive_first = [(301, 0), (302, 0), (101, 0), (102, 3)];
    let body_first = [(101, 0), (102, 3), (301, 0), (302, 0)];
    for runs in [passive_first, body_first] {
        for (flag, offset) in [(0, None), (1, Some(u64::try_from(FLAG).unwrap()))] {
            let mut bytes = frame_of_runs(0, runs);
            bytes[FLAG] = flag;
            let construction = exact_base_feature_construction(&bytes, &scope)
                .unwrap()
                .expect("typed result-body frame");
            assert!(construction.body_entity_suffixes().eq([101, 102]));
            assert_eq!(construction.null_reference_flag_offset(), offset);
        }
    }
    for at in [FLAG - 5, FLAG - 1, FLAG] {
        let mut bytes = frame_of_runs(0, passive_first);
        bytes[at] = 2;
        assert!(exact_base_feature_construction(&bytes, &scope)
            .unwrap()
            .is_none());
    }
}

/// Offset of the property block of [`tagged_frame`].
const PROPERTY: usize = 24 + 2 * 55;
const ENVELOPE_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// One body: the runs `[first, second]`, the `TagBodyBasedOnFaces` property
/// block, the marked count, the reference that repeats `repeated`, the
/// metadata reference, the count and the result.
fn tagged_frame([first, second]: [u64; 2], repeated: u64) -> Vec<u8> {
    let mut bytes = vec![0u8; FRAME_LENGTH];
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    typed(&mut bytes, 24, first, BODY_PRESENTATION_TYPE_GUID);
    typed(&mut bytes, 24 + 55, second, BODY_PRESENTATION_TYPE_GUID);
    let mut block = vec![1u8];
    block.extend_from_slice(&1u32.to_le_bytes());
    for text in ["TagBodyBasedOnFaces", "IntrinsicMetaTypebool"] {
        block.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
        block.extend_from_slice(text.as_bytes());
    }
    block.extend_from_slice(&1u16.to_le_bytes());
    block.push(1);
    block.extend_from_slice(&1u32.to_le_bytes());
    let mut at = PROPERTY + block.len();
    bytes[PROPERTY..at].copy_from_slice(&block);
    typed(&mut bytes, at, repeated, BODY_PRESENTATION_TYPE_GUID);
    at += 51 + 1;
    typed(&mut bytes, at, 401, OTHER_TYPE_GUID);
    at += 51;
    bytes[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
    at += 4;
    typed(&mut bytes, at, 501, OTHER_TYPE_GUID);
    let guid = crate::bytes::lp_utf16_bytes(ENVELOPE_GUID).unwrap();
    let guid_at = REFERENCE_COUNT_OFFSET - 79;
    assert!(at + 51 <= guid_at);
    bytes[guid_at..guid_at + guid.len()].copy_from_slice(&guid);
    bytes
}

#[test]
fn a_typed_body_based_on_faces_names_its_body() {
    for (runs, body_offset, reference_offset) in [([301, 101], 80, 25), ([101, 301], 25, 80)] {
        let (construction, flagged) =
            exact_base_feature_construction_flagged(&tagged_frame(runs, 301), &scope())
                .unwrap()
                .expect("typed frame with a property block");
        assert!(!flagged);
        assert!(construction.body_entity_suffixes().eq([101]));
        assert_eq!(construction.null_reference_flag_offset(), None);
        let DesignBaseFeatureConstruction::BodyBasedOnFaces {
            body,
            parameter_body_record,
            parameter_body_record_offset,
            auxiliary_record,
            envelope_guid,
            tag_body_based_on_faces_offset,
            ..
        } = &construction
        else {
            panic!("typed frame with a property block selected the wrong form");
        };
        assert_eq!((body.value, body.offset), (101, body_offset));
        assert_eq!(
            (*parameter_body_record, *parameter_body_record_offset),
            (301, reference_offset)
        );
        assert_eq!(*auxiliary_record, 501);
        assert_eq!(envelope_guid.as_str(), ENVELOPE_GUID);
        assert_eq!(
            *tag_body_based_on_faces_offset,
            u64::try_from(PROPERTY + 53).unwrap()
        );
        assert_eq!(
            json::from_value::<DesignBaseFeatureConstruction>(
                json::to_value(&construction).unwrap()
            )
            .unwrap(),
            construction
        );
    }
}

#[test]
fn a_typed_body_based_on_faces_refuses_other_values() {
    let scope = scope();
    let read = |bytes: &[u8]| exact_base_feature_construction(bytes, &scope).unwrap();
    // The repeated reference names neither run.
    assert!(read(&tagged_frame([301, 101], 302)).is_none());
    // The entry count, the value, the count marker and the count.
    for at in [1, 53, 55, 56] {
        let mut bytes = tagged_frame([301, 101], 301);
        bytes[PROPERTY + at] = 2;
        assert!(read(&bytes).is_none(), "{at}");
    }
}

#[test]
fn typed_result_bodies_report_the_result_run_flag() {
    let scope = scope();
    assert_eq!(
        exact_base_feature_construction_flagged(&frame(0), &scope)
            .unwrap()
            .map(|(_, flagged)| flagged),
        Some(false)
    );
    assert_eq!(
        exact_base_feature_construction_flagged(&frame(1), &scope)
            .unwrap()
            .map(|(_, flagged)| flagged),
        Some(true)
    );
    assert!(exact_base_feature_construction(&frame(2), &scope)
        .unwrap()
        .is_none());
}

#[test]
fn typed_result_bodies_require_matching_repeats_and_metadata() {
    use crate::layout::base_feature_legacy_zero_body as zero_body;

    let scope = scope();
    let mut repeat = frame(0);
    repeat[24 + 55 * 4 + 11 + 1] = 9;
    assert!(exact_base_feature_construction(&repeat, &scope)
        .unwrap()
        .is_none());
    let mut other_metadata = scope.clone();
    other_metadata
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                vec![402],
                vec![u64::try_from(REFERENCE_COUNT_OFFSET).unwrap() + 5],
                "reference_members",
            )
            .unwrap();
        })
        .unwrap();
    assert!(exact_base_feature_construction(&frame(0), &other_metadata)
        .unwrap()
        .is_none());

    let mut short_tail = scope.clone();
    short_tail
        .try_edit(|draft| {
            draft.frame_length = 257;
            draft.paired_byte_offset = 257;
            draft.kind_offset = 157;
            draft.feature_ordinal_offset = 181;
            draft.previous_history_state_id_offset = Some(211);
            draft.reference_count_offset = 134;
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                vec![401],
                vec![139],
                "reference_members",
            )
            .unwrap();
        })
        .unwrap();
    let mut zero_body_bytes = vec![0; 257];
    zero_body_bytes[zero_body::ZERO_BODY_MARKER] = 1;
    zero_body_bytes[zero_body::SHARED_METADATA_MARKER] = 1;
    zero_body_bytes[zero_body::SHARED_METADATA_RECORD..zero_body::SHARED_METADATA_RECORD + 8]
        .copy_from_slice(&401u64.to_le_bytes());
    assert!(
        exact_base_feature_construction(&zero_body_bytes, &short_tail)
            .unwrap()
            .is_some()
    );
    let mut moved_kind = short_tail.clone();
    moved_kind
        .try_edit(|draft| {
            draft.reference_count_offset += 1;
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                vec![401],
                vec![draft.reference_count_offset + 5],
                "reference_members",
            )
            .unwrap();
            draft.kind_offset += 1;
        })
        .unwrap();
    assert!(
        exact_base_feature_construction(&zero_body_bytes, &moved_kind)
            .unwrap()
            .is_none()
    );

    let mut grown_run = scope.clone();
    grown_run
        .try_edit(|draft| {
            let stride = u64::try_from(crate::bytes::TYPED_LOCAL_REFERENCE_LEN).unwrap();
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                vec![401, 402],
                vec![
                    draft.reference_count_offset + 5,
                    draft.reference_count_offset + 5 + stride,
                ],
                "reference_members",
            )
            .unwrap();
            draft.kind_offset += stride;
            draft.feature_ordinal_offset += stride;
            draft.previous_history_state_id_offset = draft
                .previous_history_state_id_offset
                .map(|offset| offset + stride);
            draft.frame_length += stride;
            draft.paired_byte_offset += stride;
        })
        .unwrap();
    assert!(exact_base_feature_construction(&frame(0), &grown_run)
        .unwrap()
        .is_none());
}
