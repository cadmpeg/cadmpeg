// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::serde_erase::json;

use std::collections::HashMap;

use super::{
    exact_base_feature_construction, exact_timeline_owned_base_feature, timeline_body_owners,
    timeline_owned_base_feature, PasteNodes, TimelineBodyOwner,
};
use crate::design::test_support::{base_feature_result_body_frame, base_feature_scope};
use crate::loss::F3dLossCode;
use crate::records::feature::base_feature::{DesignBaseFeatureConstruction, DesignPasteSource};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::records::references::DesignClassTag;
use crate::test_support::write_marked_reference;
use cadmpeg_ir::report::loss::LossKind;

fn result_body_frame() -> (Vec<u8>, DesignParameterScope) {
    base_feature_result_body_frame(3, "f3d:scope#base-feature-result", 70, ("409", "262"))
}

fn snapshot_frame() -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = vec![0u8; 485];
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    let mut cursor = 24;
    for (value, field) in [(101u64, [0u8, 0, 3, 4, 5, 6]), (202, [0u8, 0, 4, 3, 2, 1])] {
        bytes[cursor] = 1;
        bytes[cursor + 1..cursor + 9].copy_from_slice(&value.to_le_bytes());
        bytes[cursor + 9..cursor + 15].copy_from_slice(&field);
        cursor += 15;
    }
    bytes[cursor..cursor + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[cursor + 4..cursor + 8].copy_from_slice(&1u32.to_le_bytes());
    cursor += 8;
    for guid in [
        "11111111-2222-3333-4444-555555555555",
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
    ] {
        let encoded =
            crate::bytes::lp_utf16_bytes(guid).expect("fixture UTF-16 code-unit count fits u32");
        bytes[cursor..cursor + encoded.len()].copy_from_slice(&encoded);
        cursor += encoded.len();
    }
    bytes[cursor..cursor + 7].copy_from_slice(&[0, 0, 1, 1, 0, 0, 0]);
    cursor += 7;
    bytes[cursor] = 1;
    cursor += 1;
    bytes[cursor..cursor + 8].copy_from_slice(&101u64.to_le_bytes());
    cursor += 11;
    bytes[cursor] = 1;
    cursor += 1;
    bytes[cursor..cursor + 8].copy_from_slice(&301u64.to_le_bytes());
    cursor += 14;
    bytes[cursor..cursor + 4].copy_from_slice(&1u32.to_le_bytes());
    cursor += 4;
    bytes[cursor] = 1;
    cursor += 1;
    bytes[cursor..cursor + 8].copy_from_slice(&401u64.to_le_bytes());
    cursor += 18;
    let encoded = crate::bytes::lp_utf16_bytes("00000000-0000-0000-0000-000000000000")
        .expect("fixture UTF-16 code-unit count fits u32");
    bytes[cursor..cursor + encoded.len()].copy_from_slice(&encoded);
    cursor += encoded.len();
    cursor += 3;
    bytes[cursor..cursor + 4].copy_from_slice(&1u32.to_le_bytes());
    cursor += 4;
    bytes[cursor] = 1;
    cursor += 1;
    bytes[cursor..cursor + 4].copy_from_slice(&301u32.to_le_bytes());
    cursor += 10;
    bytes[cursor..cursor + 4].copy_from_slice(&7u32.to_le_bytes());
    cursor += 4;
    let encoded = crate::bytes::lp_utf16_bytes("Base Feature")
        .expect("fixture UTF-16 code-unit count fits u32");
    bytes[cursor..cursor + encoded.len()].copy_from_slice(&encoded);
    cursor += encoded.len();
    bytes[cursor..cursor + 4].copy_from_slice(&1u32.to_le_bytes());
    cursor += 4;
    assert_eq!(cursor, 401);

    let mut scope = DesignParameterScope::empty(
        "f3d:scope#base-feature-snapshot",
        DesignFeatureKind::BaseFeature,
        70,
    );
    scope.class_tag = DesignClassTag::try_from("314".to_owned()).unwrap();
    scope.paired_class_tag = DesignClassTag::try_from("259".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 485;
            draft.paired_byte_offset = 485;
            draft.kind_offset = 373;
            draft.feature_ordinal_offset = 397;
            draft.history_state_id = Some(7);
            draft.previous_history_state_id = None;
            draft.previous_history_state_id_offset = None;
            draft.reference_count_offset = 350;
            draft.reference_members =
                ReferenceRun::from_columns(vec![301], vec![355], "reference_members").unwrap();
        })
        .unwrap();
    (bytes, scope)
}

#[test]
fn local_base_feature_entries_preserve_per_element_members() {
    let mut bytes = Vec::new();
    for (target, member) in [(2485u64, 0u32), (2493, 1), (2494, u32::MAX)] {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&member.to_le_bytes());
    }
    let mut cursor = 0;
    for (target, member) in [(2485u64, 0u32), (2493, 1), (2494, u32::MAX)] {
        let entry = super::read_base_feature_entry_at(&bytes, &mut cursor).unwrap();
        assert_eq!(entry.value, target);
        assert_eq!(&entry.field[2..], &member.to_le_bytes());
    }
    assert_eq!(cursor, bytes.len());
    for (slot, value) in [(9, 1), (10, 1), (9, 2), (10, 2), (9, 36)] {
        let mut widened = bytes.clone();
        widened[slot] = value;
        let mut cursor = 0;
        assert!(super::read_base_feature_entry_at(&widened, &mut cursor).is_none());
        assert_eq!(cursor, 0);
    }
}

#[test]
fn base_feature_fixed_body_runs_refuse_nonlocal_reference_flags() {
    let (snapshot, snapshot_scope) = snapshot_frame();
    let (result, result_scope) = result_body_frame();
    for (bytes, scope, marker_offsets) in [
        (snapshot, snapshot_scope, vec![24, 39]),
        (result, result_scope, vec![24, 39, 54, 69, 84, 99]),
    ] {
        for marker in marker_offsets {
            for (flag, value) in [(9, 1), (10, 1), (9, 36)] {
                let mut widened = bytes.clone();
                widened[marker + flag] = value;
                assert!(exact_base_feature_construction(&widened, &scope)
                    .unwrap()
                    .is_none());
            }
        }
    }
}

const PASTE_OBJECT: &str = "BA3059E4-4B23-4D02-9D18-E7BB95C991F3";
const BODY_TO_COMPONENT_OBJECT: &str = "56225BC7-69B7-446A-9AEA-6AA25BC7806E";

/// A timeline object for record 50 that places `bodies.len()` bodies, followed
/// by the owned Base Feature scope for record 51. The object's first counted
/// reference sits where a one-body object stores its scope reference.
fn owned_frames(bodies: &[(u32, u32)], scope_count: u32) -> (Vec<u8>, DesignParameterScope) {
    owned_frames_with_prefix(bodies, scope_count, &[0; 10])
}

fn owned_frames_with_prefix(
    bodies: &[(u32, u32)],
    scope_count: u32,
    prefix: &[u8],
) -> (Vec<u8>, DesignParameterScope) {
    let pairs = vec![(SOURCE_A, PARAMETER_A); bodies.len()];
    let trailer = source_pairs(u32::try_from(bodies.len()).unwrap(), &pairs);
    owned_frames_with(
        bodies,
        scope_count,
        prefix,
        &owner_paired_header(),
        &trailer,
    )
}

/// The paired header that closes the envelope of timeline object 50.
fn owner_paired_header() -> Vec<u8> {
    let mut header = Vec::new();
    crate::test_support::indexed_header(&mut header, *b"259", 50);
    header
}

/// `owned_frames_with_prefix`, with `after_reference` after the object's
/// reference to the scope and `trailer` after the scope's body runs; the
/// scope's reference table follows the trailer.
fn owned_frames_with(
    bodies: &[(u32, u32)],
    scope_count: u32,
    prefix: &[u8],
    after_reference: &[u8],
    trailer: &[u8],
) -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, *b"300", 50);
    bytes.extend_from_slice(prefix);
    bytes.extend_from_slice(&u32::try_from(bodies.len()).unwrap().to_le_bytes());
    for (parameter, _) in bodies {
        push_owner_reference(&mut bytes, u64::from(*parameter));
    }
    push_owner_reference(&mut bytes, 51);
    bytes.extend_from_slice(after_reference);
    let start = bytes.len();
    crate::test_support::indexed_header(&mut bytes, *b"301", 51);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&scope_count.to_le_bytes());
    for value in bodies
        .iter()
        .map(|(parameter, _)| parameter)
        .chain(bodies.iter().map(|(_, body)| body))
    {
        crate::test_support::push_marked_reference(&mut bytes, *value);
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes.extend_from_slice(trailer);
    let reference_count = bytes.len();
    bytes.resize(bytes.len() + 128, 0);
    (bytes, owned_scope(start, reference_count))
}

fn owned_scope(start: usize, reference_count: usize) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design1/BulkStream.dat:scope#owned",
        DesignFeatureKind::BaseFeature,
        51,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = u64_from_index(start);
            draft.reference_count_offset = u64_from_index(reference_count);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.kind_offset + 96;
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn push_owner_reference(bytes: &mut Vec<u8>, target: u64) {
    bytes.push(1);
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
}

fn owner_types(guid: &str) -> Vec<crate::records::entity_header::SegmentType> {
    vec![crate::records::entity_header::SegmentType::try_new(
        "f3d:Design1/MetaStream.dat:design-type#0".to_owned(),
        crate::design::test_support::design_type(guid, None, 1, "Fusion", vec![50]),
    )
    .unwrap()]
}

fn owned_body_runs(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owner: TimelineBodyOwner,
) -> Option<(
    DesignBaseFeatureConstruction,
    Vec<cadmpeg_ir::report::loss::LossNote>,
)> {
    crate::test_support::with_decode_context(|ctx| {
        exact_timeline_owned_base_feature(
            ctx,
            View::over_retained(bytes),
            scope,
            owner,
            &PasteNodes::default(),
        )
        .unwrap()
    })
}

#[test]
fn timeline_object_names_its_scope_after_the_counted_references() {
    let (bytes, scope) = owned_frames(&[(71, 61), (72, 62)], 4);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = owner_types(PASTE_OBJECT);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    assert_eq!(owners.keys().copied().collect::<Vec<_>>(), [51]);
    let (construction, losses) =
        owned_body_runs(&bytes, &scope, owners[&51][0]).expect("owned two-body scope");
    // The object stores no removal key and no moved bodies.
    assert_eq!(
        losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
        [F3dLossCode::FeaturePasteSourcesUnresolved.kind()]
    );
    assert_eq!(construction.timeline_owner(), Some(50));
    assert_eq!(
        construction.body_entity_suffixes().collect::<Vec<_>>(),
        [61, 62]
    );
    let DesignBaseFeatureConstruction::TimelineOwnedBodies {
        parameter_bodies, ..
    } = &construction
    else {
        panic!("owned Base Feature form");
    };
    assert_eq!(
        parameter_bodies
            .iter()
            .map(|row| row.value)
            .collect::<Vec<_>>(),
        [71, 72]
    );
}

#[test]
fn paired_body_to_component_owner_reads_typed_body_runs() {
    fn typed_reference(bytes: &mut Vec<u8>, target: u64, guid: &str) {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        bytes.extend_from_slice(guid.as_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }

    let body_type = crate::records::presentation::BODY_PRESENTATION_TYPE_GUID;
    let wide_parameter_body = u64::from(u32::MAX) + 72;
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, *b"300", 50);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    typed_reference(&mut bytes, 71, body_type);
    typed_reference(&mut bytes, wide_parameter_body, body_type);
    let owner_reference_offset = u64_from_index(bytes.len() + 1);
    typed_reference(&mut bytes, 51, "D7015B81-AB4D-4C89-BED7-AA4411E1964A");
    bytes.extend_from_slice(&owner_paired_header());
    let start = bytes.len();
    crate::test_support::indexed_header(&mut bytes, *b"301", 51);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    let mut offsets = Vec::new();
    for (target, source_field) in [(71, 0_u32), (wide_parameter_body, 1), (61, 0), (62, 0)] {
        offsets.push(u64_from_index(bytes.len() + 1));
        typed_reference(&mut bytes, target, body_type);
        bytes.extend_from_slice(&source_field.to_le_bytes());
    }
    let count_at = bytes.len();
    bytes.resize(count_at + 128, 0);
    let scope = owned_scope(start, count_at);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let owners = timeline_body_owners(
        &bytes,
        &records,
        owner_types(BODY_TO_COMPONENT_OBJECT).iter(),
    );
    let owner = owners[&51][0];
    let (construction, losses) = owned_body_runs(&bytes, &scope, owner).unwrap();
    assert_eq!(
        losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
        [F3dLossCode::FeatureOwnedBodyPairingAssumed.kind()]
    );
    let mut paste_owner = owner;
    paste_owner.keeps_sources = true;
    let (_, paste_losses) = owned_body_runs(&bytes, &scope, paste_owner).unwrap();
    assert_eq!(
        paste_losses
            .into_iter()
            .map(|loss| loss.code)
            .collect::<Vec<_>>(),
        [
            F3dLossCode::FeatureOwnedBodyPairingAssumed.kind(),
            F3dLossCode::FeaturePasteSourcesUnresolved.kind(),
        ]
    );
    let DesignBaseFeatureConstruction::TimelineOwnedBodies {
        owner_record,
        owner_reference_offset: stored_owner_reference_offset,
        parameter_bodies,
        bodies,
        ..
    } = &construction
    else {
        panic!("expected timeline-owned bodies");
    };
    assert_eq!(*owner_record, 50);
    assert_eq!(*stored_owner_reference_offset, owner_reference_offset);
    assert!(parameter_bodies
        .iter()
        .map(|row| row.value)
        .eq([71, wide_parameter_body]));
    assert_eq!(parameter_bodies[1].field, [0, 0, 1, 0, 0, 0]);
    assert!(bodies.iter().map(|row| row.value).eq([61, 62]));
    assert!(parameter_bodies
        .iter()
        .chain(bodies)
        .map(|row| row.offset)
        .eq(offsets.iter().copied()));
    assert_eq!(
        json::from_value::<DesignBaseFeatureConstruction>(json::to_value(&construction).unwrap())
            .unwrap(),
        construction
    );

    for offset in [count_at - 55 + 9, count_at - 55 + 13, count_at - 55 + 49] {
        let mut malformed = bytes.clone();
        malformed[offset] ^= 1;
        assert!(
            owned_body_runs(&malformed, &scope, owner).is_none(),
            "{offset}"
        );
    }
    let misplaced_count = owned_scope(start, count_at - 1);
    assert!(owned_body_runs(&bytes, &misplaced_count, owner).is_none());
    let unpaired_owner = TimelineBodyOwner {
        paired: false,
        ..owner
    };
    assert!(owned_body_runs(&bytes, &scope, unpaired_owner).is_none());
    let paste_owners = timeline_body_owners(&bytes, &records, owner_types(PASTE_OBJECT).iter());
    assert!(owned_body_runs(&bytes, &scope, paste_owners[&51][0]).is_none());
}

#[test]
fn timeline_body_owners_admit_each_owner_type() {
    let (bytes, _) = owned_frames(&[(55, 65)], 2);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    for (guid, owned) in [
        (PASTE_OBJECT, true),
        (BODY_TO_COMPONENT_OBJECT, true),
        ("00000000-0000-0000-0000-00000000ABCD", false),
    ] {
        let types = owner_types(guid);
        let owners = timeline_body_owners(&bytes, &records, types.iter());
        assert_eq!(owners.contains_key(&51), owned, "{guid}");
    }
}

#[test]
fn owned_scope_requires_two_references_per_placed_body() {
    let (bytes, scope) = owned_frames(&[(71, 61), (72, 62)], 2);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = owner_types(PASTE_OBJECT);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    assert!(owned_body_runs(&bytes, &scope, owners[&51][0]).is_none());
}

#[test]
fn timeline_object_admits_the_marked_count_prefix() {
    for (prefix, owned) in [
        (&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0][..], true),
        (&[0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0][..], false),
        (&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 9][..], false),
    ] {
        let (bytes, _) = owned_frames_with_prefix(&[(71, 61)], 2, prefix);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let types = owner_types(BODY_TO_COMPONENT_OBJECT);
        let owners = timeline_body_owners(&bytes, &records, types.iter());
        assert_eq!(owners.contains_key(&51), owned, "{prefix:?}");
    }
}

const NULL_KEY: &str = "00000000-0000-0000-0000-000000000000";
const SOURCE_A: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
const SOURCE_B: &str = "bbbbbbbb-0000-4000-8000-00000000000b";
const PARAMETER_A: &str = "cccccccc-0000-4000-8000-00000000000c";
const PARAMETER_B: &str = "dddddddd-0000-4000-8000-00000000000d";

/// `zeros` zero bytes, then the LP-UTF16 removal key.
fn removal_key(zeros: usize, key: &str) -> Vec<u8> {
    let mut bytes = vec![0; zeros];
    crate::test_support::lp_utf16(&mut bytes, key);
    bytes
}

/// Byte `1`, four zero bytes, u32 `count`, then each GUID pair, source
/// first.
fn source_pairs(count: u32, pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = vec![1, 0, 0, 0, 0];
    bytes.extend_from_slice(&count.to_le_bytes());
    for (source, parameter) in pairs {
        crate::test_support::lp_utf16(&mut bytes, source);
        crate::test_support::lp_utf16(&mut bytes, parameter);
    }
    bytes
}

fn two_source_pairs() -> Vec<u8> {
    source_pairs(2, &[(SOURCE_A, PARAMETER_A), (SOURCE_B, PARAMETER_B)])
}

/// Sources 41 and 42; the copies' parameter-body presentations 71 and 72
/// store the scene-node GUIDs `PARAMETER_A` and `PARAMETER_B`.
fn source_nodes() -> PasteNodes {
    PasteNodes {
        sources: HashMap::from([
            (SOURCE_A.to_owned(), Some(41)),
            (SOURCE_B.to_owned(), Some(42)),
        ]),
        copies: HashMap::from([(71, PARAMETER_A.to_owned()), (72, PARAMETER_B.to_owned())]),
        groups: HashMap::new(),
    }
}

/// The owned construction of `scope` among `owners`, and the loss codes its
/// reading adds.
fn owned_with_losses(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owners: &[TimelineBodyOwner],
    nodes: &PasteNodes,
) -> (Option<DesignBaseFeatureConstruction>, Vec<LossKind>) {
    let mut losses = Vec::new();
    let construction = crate::test_support::with_decode_context(|ctx| {
        timeline_owned_base_feature(
            ctx,
            View::over_retained(bytes),
            scope,
            owners,
            nodes,
            &mut losses,
        )
        .unwrap()
    });
    (
        construction,
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

/// The owned construction of a two-body timeline object of type `owner_type`
/// when `owner_tail` follows its reference to the owned scope, and the loss
/// codes its reading adds.
fn owned_construction(
    owner_type: &str,
    owner_tail: &[u8],
    trailer: &[u8],
    nodes: &PasteNodes,
) -> (Option<DesignBaseFeatureConstruction>, Vec<LossKind>) {
    let (bytes, scope) = owned_frames_with(&[(71, 61), (72, 62)], 4, &[0; 10], owner_tail, trailer);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = owner_types(owner_type);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    owned_with_losses(&bytes, &scope, &owners[&51], nodes)
}

/// The copy sources a two-body paste object names when `after_reference` and
/// then the object's paired header close its envelope.
fn copy_sources(after_reference: &[u8], trailer: &[u8], nodes: &PasteNodes) -> Vec<u64> {
    let mut owner_tail = after_reference.to_vec();
    owner_tail.extend(owner_paired_header());
    owner_tail_copy_sources(PASTE_OBJECT, &owner_tail, trailer, nodes)
}

/// The copy sources a two-body timeline object of type `owner_type` names
/// when `owner_tail` follows its reference to the owned scope.
fn owner_tail_copy_sources(
    owner_type: &str,
    owner_tail: &[u8],
    trailer: &[u8],
    nodes: &PasteNodes,
) -> Vec<u64> {
    let construction = owned_construction(owner_type, owner_tail, trailer, nodes)
        .0
        .expect("owned two-body scope");
    assert_eq!(
        construction.body_entity_suffixes().collect::<Vec<_>>(),
        [61, 62]
    );
    construction.copy_source_suffixes().collect()
}

#[test]
fn a_paste_with_a_null_removal_key_names_the_source_of_each_copy() {
    for zeros in [29, 48] {
        assert_eq!(
            copy_sources(
                &removal_key(zeros, NULL_KEY),
                &two_source_pairs(),
                &source_nodes()
            ),
            [41, 42],
            "{zeros}"
        );
    }
    let upper = source_pairs(
        2,
        &[
            (&SOURCE_A.to_ascii_uppercase(), PARAMETER_A),
            (SOURCE_B, PARAMETER_B),
        ],
    );
    assert_eq!(
        copy_sources(&removal_key(29, NULL_KEY), &upper, &source_nodes()),
        [41, 42]
    );
}

#[test]
fn a_paste_that_stores_a_removal_key_names_no_copy_source() {
    let mut path = removal_key(29, NULL_KEY);
    path[12] = 1;
    for after_reference in [
        removal_key(29, "eeeeeeee-0000-4000-8000-00000000000e"),
        path,
        Vec::new(),
    ] {
        assert!(
            copy_sources(&after_reference, &two_source_pairs(), &source_nodes()).is_empty(),
            "{after_reference:?}"
        );
    }
}

#[test]
fn a_removal_key_outside_the_owner_envelope_is_refused() {
    let mut beyond_paired_header = vec![0; 29];
    beyond_paired_header.extend(owner_paired_header());
    beyond_paired_header.extend(removal_key(0, NULL_KEY));
    beyond_paired_header.extend(owner_paired_header());
    assert!(owner_tail_copy_sources(
        PASTE_OBJECT,
        &beyond_paired_header,
        &two_source_pairs(),
        &source_nodes()
    )
    .is_empty());
}

#[test]
fn a_timeline_object_without_its_paired_header_owns_its_scope_without_a_copy_form() {
    let (bytes, scope) = owned_frames_with(
        &[(71, 61), (72, 62)],
        4,
        &[0; 10],
        &removal_key(29, NULL_KEY),
        &two_source_pairs(),
    );
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = owner_types(PASTE_OBJECT);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    let (construction, losses) = owned_with_losses(&bytes, &scope, &owners[&51], &source_nodes());
    let construction = construction.expect("owned two-body scope");
    assert_eq!(
        construction.body_entity_suffixes().collect::<Vec<_>>(),
        [61, 62]
    );
    assert_eq!(construction.copy_source_suffixes().len(), 0);
    assert_eq!(losses, [F3dLossCode::FeatureTimelineOwnerUnpaired.kind()]);
    let types = owner_types(BODY_TO_COMPONENT_OBJECT);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    assert_eq!(
        owned_with_losses(&bytes, &scope, &owners[&51], &source_nodes()).1,
        []
    );
}

#[test]
fn a_timeline_object_registered_twice_is_one_owner() {
    let (bytes, scope) = owned_frames(&[(71, 61), (72, 62)], 4);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = [crate::records::entity_header::SegmentType::try_new(
        "f3d:Design1/MetaStream.dat:design-type#0".to_owned(),
        crate::design::test_support::design_type(PASTE_OBJECT, None, 1, "Fusion", vec![50, 50]),
    )
    .unwrap()];
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    assert_eq!(owners[&51].len(), 1);
    assert_eq!(
        owned_with_losses(&bytes, &scope, &owners[&51], &PasteNodes::default()).1,
        [F3dLossCode::FeaturePasteSourcesUnresolved.kind()]
    );
}

#[test]
fn a_body_to_component_object_with_a_null_key_names_no_copy_source() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    assert!(owner_tail_copy_sources(
        BODY_TO_COMPONENT_OBJECT,
        &owner_tail,
        &two_source_pairs(),
        &source_nodes()
    )
    .is_empty());
}

#[test]
fn source_pairs_end_before_the_scope_reference_table() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    let (bytes, mut scope) = owned_frames_with(
        &[(71, 61), (72, 62)],
        4,
        &[0; 10],
        &owner_tail,
        &two_source_pairs(),
    );
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = owner_types(PASTE_OBJECT);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    let pairs_end = scope.reference_count_offset();
    // The last pair's second GUID ends at `pairs_end`.
    for (reference_table, read) in [(pairs_end, true), (pairs_end - 1, false)] {
        scope
            .try_edit(|draft| {
                draft.reference_count_offset = reference_table;
                draft.layout_fixture_references();
            })
            .unwrap();
        let (construction, losses) =
            owned_with_losses(&bytes, &scope, &owners[&51], &source_nodes());
        assert_eq!(
            construction
                .expect("owned two-body scope")
                .copy_source_suffixes()
                .collect::<Vec<_>>(),
            if read { vec![41, 42] } else { Vec::new() },
            "{reference_table}"
        );
        assert_eq!(
            losses,
            if read {
                Vec::new()
            } else {
                vec![F3dLossCode::FeaturePasteSourcesUnresolved.kind()]
            },
            "{reference_table}"
        );
    }
}

#[test]
fn every_copy_source_needs_one_browser_node() {
    let key = removal_key(29, NULL_KEY);
    let mut missing = source_nodes();
    missing.sources.remove(SOURCE_B);
    let mut ambiguous = source_nodes();
    ambiguous.sources.insert(SOURCE_B.to_owned(), None);
    let mut owner_tail = key.clone();
    owner_tail.extend(owner_paired_header());
    for nodes in [missing, ambiguous] {
        assert!(copy_sources(&key, &two_source_pairs(), &nodes).is_empty());
        assert_eq!(
            owned_construction(PASTE_OBJECT, &owner_tail, &two_source_pairs(), &nodes).1,
            [F3dLossCode::FeaturePasteSourcesUnresolved.kind()]
        );
    }
}

#[test]
fn a_paste_owned_scope_keeps_its_bodies_when_its_guid_pairs_do_not_read() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    let mut marker = two_source_pairs();
    marker[0] = 0;
    let mut padding = two_source_pairs();
    padding[3] = 1;
    let not_a_guid = "aaaaaaaa-0000-4000-8000-00000000000g";
    for trailer in [
        marker,
        padding,
        Vec::new(),
        source_pairs(1, &[(SOURCE_A, PARAMETER_A), (SOURCE_B, PARAMETER_B)]),
        source_pairs(3, &[(SOURCE_A, PARAMETER_A), (SOURCE_B, PARAMETER_B)]),
        source_pairs(2, &[(SOURCE_A, PARAMETER_A)]),
        source_pairs(2, &[(not_a_guid, PARAMETER_A), (SOURCE_B, PARAMETER_B)]),
        source_pairs(2, &[(SOURCE_A, PARAMETER_A), (SOURCE_B, not_a_guid)]),
    ] {
        for (owner_type, expected_losses) in [
            (
                PASTE_OBJECT,
                vec![F3dLossCode::FeaturePasteSourcesUnresolved.kind()],
            ),
            (BODY_TO_COMPONENT_OBJECT, Vec::new()),
        ] {
            let (construction, losses) =
                owned_construction(owner_type, &owner_tail, &trailer, &source_nodes());
            let construction = construction.expect("owned two-body scope");
            assert_eq!(
                construction.body_entity_suffixes().collect::<Vec<_>>(),
                [61, 62],
                "{trailer:?}"
            );
            assert_eq!(construction.copy_source_suffixes().len(), 0, "{trailer:?}");
            assert_eq!(losses, expected_losses, "{owner_type} {trailer:?}");
        }
        let mut cut_tail = removal_key(29, "eeeeeeee-0000-4000-8000-00000000000e");
        cut_tail.extend(owner_paired_header());
        assert_eq!(
            owned_construction(PASTE_OBJECT, &cut_tail, &trailer, &source_nodes()).1,
            [F3dLossCode::FeaturePasteSourcesUnresolved.kind()],
            "{trailer:?}"
        );
    }
}

/// A zero-body Base Feature frame whose shared-metadata marker is at
/// `metadata_marker`, under the stream-local class pair `class_tags`.
fn zero_body_frame(
    frame_length: usize,
    metadata_marker: usize,
    class_tags: (&str, &str),
) -> (Vec<u8>, DesignParameterScope) {
    zero_body_frame_with_kind(
        frame_length,
        frame_length - 101,
        metadata_marker,
        class_tags,
    )
}

/// As `zero_body_frame`, with the kind payload at `kind_offset`.
fn zero_body_frame_with_kind(
    frame_length: usize,
    kind_offset: usize,
    metadata_marker: usize,
    class_tags: (&str, &str),
) -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = vec![0u8; frame_length];
    bytes[20] = 1;
    bytes[metadata_marker] = 1;
    bytes[metadata_marker + 1..metadata_marker + 9].copy_from_slice(&77u64.to_le_bytes());
    bytes[metadata_marker + 23..metadata_marker + 27].copy_from_slice(&36u32.to_le_bytes());
    let mut scope = DesignParameterScope::empty(
        "f3d:scope#base-feature-zero-body",
        DesignFeatureKind::BaseFeature,
        70,
    );
    scope.class_tag = DesignClassTag::try_from(class_tags.0.to_owned()).unwrap();
    scope.paired_class_tag = DesignClassTag::try_from(class_tags.1.to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(frame_length);
            draft.kind_offset = u64_from_index(kind_offset);
            draft.paired_byte_offset = u64_from_index(frame_length);
            draft.reference_members = ReferenceRun::unlocated(vec![77]);
            draft.reference_count_offset =
                draft.kind_offset - 12 - 11 * u64_from_index(draft.reference_members.len());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    (bytes, scope)
}

fn zero_body_metadata(bytes: &[u8], scope: &DesignParameterScope) -> Option<(usize, u32)> {
    match exact_base_feature_construction(bytes, scope).unwrap()? {
        DesignBaseFeatureConstruction::ResultBodies {
            bodies,
            metadata_record,
            ..
        } => Some((bodies.iter().count(), metadata_record)),
        _ => None,
    }
}

#[test]
fn zero_body_frame_is_read_under_any_class_pair() {
    for class_tags in [("409", "262"), ("339", "264")] {
        let (bytes, scope) = zero_body_frame(258, 32, class_tags);
        assert_eq!(
            zero_body_metadata(&bytes, &scope),
            Some((0, 77)),
            "{class_tags:?}"
        );
    }
}

/// A 257-byte zero-body frame: kind at offset 157, 76-byte scope tail, and the
/// previous history-state identity at offset 211.
fn short_tail_zero_body_frame(class_tags: (&str, &str)) -> (Vec<u8>, DesignParameterScope) {
    short_tail_zero_body_frame_with_kind(157, class_tags)
}

fn short_tail_zero_body_frame_with_kind(
    kind_offset: usize,
    class_tags: (&str, &str),
) -> (Vec<u8>, DesignParameterScope) {
    let (bytes, mut scope) = zero_body_frame_with_kind(257, kind_offset, 32, class_tags);
    scope
        .try_edit(|draft| {
            draft.feature_ordinal_offset = 181;
            draft.history_state_id = Some(5);
            draft.previous_history_state_id = Some(5);
            draft.previous_history_state_id_offset = Some(211);
        })
        .unwrap();
    (bytes, scope)
}

#[test]
fn short_tail_zero_body_frame_is_read_under_any_class_pair() {
    for class_tags in [("341", "263"), ("409", "262"), ("339", "264")] {
        let (bytes, scope) = short_tail_zero_body_frame(class_tags);
        assert_eq!(
            zero_body_metadata(&bytes, &scope),
            Some((0, 77)),
            "{class_tags:?}"
        );
    }
}

#[test]
fn short_tail_zero_body_frame_requires_its_kind_and_previous_state_offsets() {
    let (bytes, scope) = short_tail_zero_body_frame(("341", "263"));
    let (shifted_bytes, shifted_kind) = short_tail_zero_body_frame_with_kind(156, ("341", "263"));
    assert_eq!(zero_body_metadata(&shifted_bytes, &shifted_kind), None);

    let mut shifted_previous = scope.clone();
    shifted_previous
        .try_edit(|draft| {
            draft.feature_ordinal_offset = 185;
            draft.previous_history_state_id_offset = Some(215);
        })
        .unwrap();
    assert_eq!(zero_body_metadata(&bytes, &shifted_previous), None);

    let mut flagged = bytes;
    flagged[31] = 1;
    assert_eq!(zero_body_metadata(&flagged, &scope), None);
}

#[test]
fn a_zero_body_frame_length_follows_the_length_of_its_kind_name() {
    // A kind name of seven code units shortens the 258-byte frame by ten bytes.
    let (mut bytes, mut scope) = zero_body_frame_with_kind(248, 157, 32, ("336", "260"));
    assert_eq!(zero_body_metadata(&bytes, &scope), None);
    bytes[153..157].copy_from_slice(&7u32.to_le_bytes());
    scope
        .try_edit(|draft| draft.feature_ordinal_offset = 171)
        .unwrap();
    assert_eq!(zero_body_metadata(&bytes, &scope), Some((0, 77)));

    let (mut bytes, mut scope) = zero_body_frame_with_kind(247, 157, 32, ("336", "260"));
    bytes[153..157].copy_from_slice(&7u32.to_le_bytes());
    for (previous, expected) in [(Some(5), Some((0, 77))), (None, None)] {
        scope
            .try_edit(|draft| {
                draft.feature_ordinal_offset = 171;
                draft.history_state_id = Some(5);
                draft.previous_history_state_id = previous;
                draft.previous_history_state_id_offset = previous.map(|_| 201);
            })
            .unwrap();
        assert_eq!(zero_body_metadata(&bytes, &scope), expected);
    }
}

#[test]
fn a_267_byte_frame_with_another_kind_name_keeps_its_own_form() {
    // The zero-body frame with the 76-byte scope tail and 17 code units.
    let (mut bytes, mut scope) = zero_body_frame_with_kind(267, 157, 32, ("336", "260"));
    bytes[153..157].copy_from_slice(&17u32.to_le_bytes());
    scope
        .try_edit(|draft| {
            draft.feature_ordinal_offset = 191;
            draft.history_state_id = Some(5);
            draft.previous_history_state_id = Some(5);
            draft.previous_history_state_id_offset = Some(221);
        })
        .unwrap();
    assert_eq!(zero_body_metadata(&bytes, &scope), Some((0, 77)));

    // The ordinary frame with a zero body count and 11 code units.
    let (mut bytes, mut scope) = ordinary_frame(&[], &[], &[], 0);
    bytes.truncate(267);
    bytes[165..169].copy_from_slice(&11u32.to_le_bytes());
    scope
        .try_edit(|draft| {
            draft.frame_length = 267;
            draft.paired_byte_offset = 267;
            draft.feature_ordinal_offset = 191;
        })
        .unwrap();
    assert_eq!(zero_body_metadata(&bytes, &scope), Some((0, 206)));
}

#[test]
fn wide_zero_body_frame_reads_its_metadata_at_offset_37() {
    let (bytes, scope) = zero_body_frame(262, 36, ("284", "259"));
    assert_eq!(zero_body_metadata(&bytes, &scope), Some((0, 77)));

    let mut flagged = bytes.clone();
    flagged[29] = 1;
    assert_eq!(zero_body_metadata(&flagged, &scope), None);

    let mut unmarked = bytes;
    unmarked[36] = 0;
    assert_eq!(zero_body_metadata(&unmarked, &scope), None);
}

/// A zero-body frame of 316 bytes with a `TagBodyBasedOnFaces` property block
/// and the null history state.
fn property_zero_body_frame() -> (Vec<u8>, DesignParameterScope) {
    let (mut bytes, scope) = zero_body_frame_with_kind(316, 214, 85, ("427", "261"));
    let key = b"TagBodyBasedOnFaces";
    let kind = b"IntrinsicMetaTypebool";
    let mut block = vec![1u8];
    block.extend(1u32.to_le_bytes());
    for text in [&key[..], &kind[..]] {
        block.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
        block.extend(text);
    }
    block.push(1);
    bytes[20..74].copy_from_slice(&block);
    bytes[78] = 1;
    // The shared fixture stores the GUID count of the 258-byte form.
    bytes[108] = 0;
    for (offset, value) in [
        (112, 36u32),
        (191, 1),
        (196, 77),
        (206, u32::MAX),
        (210, 12),
        (238, scope.feature_ordinal.get()),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[195] = 1;
    (bytes, scope)
}

#[test]
fn a_zero_body_frame_with_a_property_block_states_an_empty_result_set() {
    let (bytes, scope) = property_zero_body_frame();
    let construction = exact_base_feature_construction(&bytes, &scope)
        .unwrap()
        .expect("the property zero-body frame is read");
    let DesignBaseFeatureConstruction::ResultBodies {
        bodies,
        metadata_record,
        metadata_record_offset,
        metadata_field,
        ..
    } = construction
    else {
        panic!("the property zero-body frame selected another form");
    };
    assert_eq!(bodies.iter().count(), 0);
    assert_eq!((metadata_record, metadata_record_offset), (77, 86));
    assert_eq!(metadata_field, [0; 6]);

    // Each byte that the form fixes refuses another value: the zero runs, the
    // property name and value, the markers, the GUID count, the repeated
    // reference, the state and the ordinal.
    for offset in [
        11, 19, 30, 73, 74, 77, 78, 79, 84, 85, 86, 100, 111, 112, 188, 191, 195, 196, 200, 206,
        238,
    ] {
        let mut changed = bytes.clone();
        changed[offset] ^= 2;
        assert_eq!(zero_body_metadata(&changed, &scope), None, "byte {offset}");
    }
    let mut other_state = scope.clone();
    other_state
        .try_edit(|draft| draft.history_state_id = Some(5))
        .unwrap();
    assert_eq!(zero_body_metadata(&bytes, &other_state), None);
    let mut stated = bytes;
    stated[206..210].copy_from_slice(&5u32.to_le_bytes());
    assert_eq!(
        zero_body_metadata(&stated, &other_state),
        Some((0, 77)),
        "a frame that commits a state"
    );
}

/// Whether the frame decodes, and the flag offset its construction keeps.
fn null_reference_flag(bytes: &[u8], scope: &DesignParameterScope) -> (bool, Option<u64>) {
    exact_base_feature_construction(bytes, scope)
        .unwrap()
        .map_or((false, None), |construction| {
            (true, construction.null_reference_flag_offset())
        })
}

/// Ordinary form with one body per entry of `entities`: the entity and
/// passive-reference runs, the marked null reference with `flag`, the
/// repeated run of `repeated`, the metadata record with a six-byte field, and
/// the result run; the kind starts at `169 + 52N`.
fn ordinary_frame(
    entities: &[u32],
    passives: &[u32],
    repeated: &[u32],
    flag: u8,
) -> (Vec<u8>, DesignParameterScope) {
    let (bytes, kind_offset) = marked_null_frame(entities, passives, repeated, flag, (206, 220));
    let frame_length = bytes.len();
    let scope = base_feature_scope(
        "f3d:scope#base-feature-ordinary",
        202,
        ("324", "258"),
        kind_offset,
        frame_length,
        206,
    );
    (bytes, scope)
}

/// The bytes and the kind offset of a result-body frame whose count follows a
/// marked null reference: one 15-byte run of `entities` and `passives`, the
/// `flag` and body count, the `repeated` references, the metadata record and
/// one result per body from `first_result`.
fn marked_null_frame(
    entities: &[u32],
    passives: &[u32],
    repeated: &[u32],
    flag: u8,
    (metadata_record, first_result): (u64, u32),
) -> (Vec<u8>, usize) {
    let count = entities.len();
    let count_u32 = u32::try_from(count).expect("fixture count fits u32");
    let run_length = count + passives.len();
    let kind_offset = 169 + 15 * run_length + 22 * count;
    let mut bytes = vec![0u8; kind_offset + 110];
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(
        &u32::try_from(run_length)
            .expect("fixture count fits u32")
            .to_le_bytes(),
    );
    let mut cursor = 24;
    for value in entities.iter().chain(passives) {
        bytes[cursor] = 1;
        bytes[cursor + 1..cursor + 9].copy_from_slice(&u64::from(*value).to_le_bytes());
        cursor += 15;
    }
    bytes[cursor] = 1;
    bytes[cursor + 9] = flag;
    bytes[cursor + 11..cursor + 15].copy_from_slice(&count_u32.to_le_bytes());
    cursor += 15;
    for value in repeated {
        write_marked_reference(&mut bytes, cursor, *value);
        cursor += 11;
    }
    cursor += 1;
    bytes[cursor] = 1;
    bytes[cursor + 1..cursor + 9].copy_from_slice(&metadata_record.to_le_bytes());
    cursor += 15;
    bytes[cursor..cursor + 4].copy_from_slice(&count_u32.to_le_bytes());
    cursor += 4;
    for ordinal in 0..count_u32 {
        write_marked_reference(&mut bytes, cursor, first_result + ordinal);
        cursor += 11;
    }
    bytes[kind_offset - 102..kind_offset - 98].copy_from_slice(&36u32.to_le_bytes());
    (bytes, kind_offset)
}

/// The repeat source of a decoded ordinary frame.
fn repeats_body_suffixes(bytes: &[u8], scope: &DesignParameterScope) -> Option<bool> {
    exact_base_feature_construction(bytes, scope)
        .unwrap()
        .map(|construction| match construction {
            DesignBaseFeatureConstruction::ResultBodies {
                repeats_body_suffixes,
                ..
            } => repeats_body_suffixes,
            _ => panic!("ordinary frame reads result bodies"),
        })
}

#[test]
fn an_ordinary_frame_with_a_zero_body_count_states_an_empty_result_set() {
    let (bytes, scope) = ordinary_frame(&[], &[], &[], 0);
    assert_eq!(zero_body_metadata(&bytes, &scope), Some((0, 206)));
    // The body count, the repeated count, the result count, and the padding
    // before the scope tail.
    for (offset, value) in [(20, 2), (35, 1), (55, 1), (60, 1)] {
        let mut changed = bytes.clone();
        changed[offset] = value;
        assert_eq!(zero_body_metadata(&changed, &scope), None, "byte {offset}");
    }
    // The two-byte metadata field moves the kind payload to offset 165.
    let (mut narrow, mut narrow_scope) = ordinary_frame(&[], &[], &[], 0);
    narrow.drain(49..53);
    narrow_scope
        .try_edit(|draft| {
            draft.frame_length -= 4;
            draft.paired_byte_offset -= 4;
            draft.kind_offset -= 4;
            draft.reference_count_offset -= 4;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    assert_eq!(zero_body_metadata(&narrow, &narrow_scope), Some((0, 206)));
    // The suffix form with a zero count is the same frame.
    let (suffix, suffix_scope) = suffix_frame(&[], &[], 0);
    assert_eq!(zero_body_metadata(&suffix, &suffix_scope), Some((0, 215)));
    let mut other_metadata = bytes;
    other_metadata[41] ^= 1;
    assert_eq!(zero_body_metadata(&other_metadata, &scope), None);
}

#[test]
fn an_ordinary_frame_repeats_its_passive_references_or_its_body_suffixes() {
    for (repeated, expected) in [
        (&[215, 216][..], Some(false)),
        (&[209, 210][..], Some(true)),
        (&[215, 210][..], None),
        (&[300, 301][..], None),
    ] {
        let (bytes, scope) = ordinary_frame(&[209, 210], &[215, 216], repeated, 0);
        assert_eq!(
            repeats_body_suffixes(&bytes, &scope),
            expected,
            "repeated {repeated:?}"
        );
    }
}

#[test]
fn an_ordinary_frame_whose_first_suffix_equals_its_first_passive_reference_repeats_the_run_that_matches(
) {
    let (bytes, scope) = ordinary_frame(&[215, 300], &[215, 216], &[215, 300], 1);
    assert_eq!(repeats_body_suffixes(&bytes, &scope), Some(true));
}

#[test]
fn an_ordinary_frame_reads_the_flag_of_its_marked_null_reference() {
    let (bytes, scope) = ordinary_frame(&[209], &[215], &[209], 0);
    assert_eq!(null_reference_flag(&bytes, &scope), (true, None));
    for (offset, value, expected) in [
        (63, 1, (true, Some(63))),
        (63, 2, (false, None)),
        (64, 1, (false, None)),
        (58, 1, (false, None)),
    ] {
        let mut flagged = bytes.clone();
        flagged[offset] = value;
        assert_eq!(
            null_reference_flag(&flagged, &scope),
            expected,
            "byte {offset} = {value}"
        );
        if expected.0 {
            let Some(DesignBaseFeatureConstruction::ResultBodies {
                bodies,
                metadata_record,
                repeats_body_suffixes,
                ..
            }) = exact_base_feature_construction(&flagged, &scope).unwrap()
            else {
                panic!("flagged ordinary frame reads its result bodies");
            };
            let body = bodies.iter().next().unwrap();
            assert_eq!(
                (body.entity.value, body.reference.value, body.result.value),
                (209, 215, 220)
            );
            assert_eq!((metadata_record, repeats_body_suffixes), (206, true));
        }
    }
}

/// The result-run flag of a decoded ordinary frame; `None` when it is refused.
fn result_run_flag(bytes: &[u8], scope: &DesignParameterScope) -> Option<bool> {
    super::exact_base_feature_construction_flagged(bytes, scope)
        .unwrap()
        .map(|(_, flagged)| flagged)
}

#[test]
fn an_ordinary_frame_reads_the_byte_before_its_metadata_record() {
    let (bytes, scope) = ordinary_frame(&[209], &[215], &[209], 0);
    assert_eq!(result_run_flag(&bytes, &scope), Some(false));
    // The byte follows the one repeated entry that ends at offset 80.
    for (value, expected) in [(1, Some(true)), (2, None)] {
        let mut changed = bytes.clone();
        changed[80] = value;
        assert_eq!(result_run_flag(&changed, &scope), expected, "byte {value}");
    }
    let mut changed = bytes;
    changed[80] = 1;
    let Some(DesignBaseFeatureConstruction::ResultBodies {
        bodies,
        metadata_record,
        ..
    }) = exact_base_feature_construction(&changed, &scope).unwrap()
    else {
        panic!("flagged ordinary frame reads its result bodies");
    };
    let body = bodies.iter().next().unwrap();
    assert_eq!(
        (body.entity.value, body.result.value, metadata_record),
        (209, 220, 206)
    );
}

#[test]
fn a_flagged_ordinary_frame_of_65536_bodies_keeps_the_ordinary_reading() {
    let entities = (0..65_536u32)
        .map(|value| 1_000_000 + value)
        .collect::<Vec<_>>();
    let passives = (0..65_536u32)
        .map(|value| 2_000_000 + value)
        .collect::<Vec<_>>();
    let (bytes, scope) = ordinary_frame(&entities, &passives, &passives, 1);
    let construction = exact_base_feature_construction(&bytes, &scope)
        .unwrap()
        .expect("flagged ordinary frame decodes");
    assert_eq!(construction.body_entity_suffixes().len(), 65_536);
    assert!(construction.null_reference_flag_offset().is_some());
}

/// Suffix result-body form with one body per entry of `entities`: the
/// entity run, the marked null reference with `flag`, the repeated run of
/// `repeated`, the metadata record with a six-byte field, and the result run;
/// the kind starts at `169 + 37N`.
fn suffix_frame(entities: &[u32], repeated: &[u32], flag: u8) -> (Vec<u8>, DesignParameterScope) {
    let (bytes, kind_offset) = marked_null_frame(entities, &[], repeated, flag, (215, 229));
    let frame_length = bytes.len();
    let scope = base_feature_scope(
        "f3d:scope#base-feature-suffix",
        211,
        ("368", "258"),
        kind_offset,
        frame_length,
        215,
    );
    (bytes, scope)
}

#[test]
fn a_suffix_result_body_frame_reads_its_body_and_result_runs() {
    for (entities, flag, flag_offset) in [(&[218][..], 1, Some(48)), (&[218, 219][..], 0, None)] {
        let (bytes, scope) = suffix_frame(entities, entities, flag);
        let Some(DesignBaseFeatureConstruction::SuffixResultBodies {
            bodies,
            results,
            metadata_record,
            null_reference_flag_offset,
            ..
        }) = exact_base_feature_construction(&bytes, &scope).unwrap()
        else {
            panic!("suffix result-body frame decodes: {entities:?}");
        };
        assert_eq!(
            bodies.iter().map(|body| body.value).collect::<Vec<_>>(),
            entities
                .iter()
                .map(|value| u64::from(*value))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            results
                .iter()
                .map(|result| result.value)
                .collect::<Vec<_>>(),
            (229..).take(entities.len()).collect::<Vec<_>>()
        );
        assert_eq!(
            (metadata_record, null_reference_flag_offset),
            (215, flag_offset)
        );
    }
}

#[test]
fn a_suffix_result_body_frame_refuses_a_broken_run() {
    for (entities, repeated) in [(&[218][..], &[300][..]), (&[0][..], &[0][..])] {
        let (bytes, scope) = suffix_frame(entities, repeated, 1);
        assert!(
            exact_base_feature_construction(&bytes, &scope)
                .unwrap()
                .is_none(),
            "{entities:?} repeated as {repeated:?}"
        );
    }

    let (bytes, scope) = suffix_frame(&[218], &[218], 1);
    for (offset, value) in [
        (11, 1),
        (19, 0),
        (20, 2),
        (24, 0),
        (33, 1),
        (39, 0),
        (40, 1),
        (48, 2),
        (49, 1),
        (50, 2),
        (54, 0),
        (65, 1),
        (66, 0),
        (71, 1),
        (81, 2),
        (85, 0),
        (100, 1),
    ] {
        let mut broken = bytes.clone();
        broken[offset] = value;
        assert!(
            exact_base_feature_construction(&broken, &scope)
                .unwrap()
                .is_none(),
            "byte {offset} = {value}"
        );
    }
}

#[test]
fn a_one_body_suffix_frame_reads_at_its_layout_record_offsets() {
    use crate::layout::base_feature_suffix_result_body as layout;
    let (bytes, scope) = suffix_frame(&[218], &[218], 1);
    let Some(DesignBaseFeatureConstruction::SuffixResultBodies {
        bodies,
        results,
        metadata_record_offset,
        null_reference_flag_offset,
        ..
    }) = exact_base_feature_construction(&bytes, &scope).unwrap()
    else {
        panic!("one-body suffix result-body frame decodes");
    };
    assert_eq!(
        (
            bodies[0].offset,
            null_reference_flag_offset,
            metadata_record_offset,
            results[0].offset
        ),
        (
            u64_from_index(layout::BODY_ENTITY_SUFFIX),
            Some(u64_from_index(layout::NULL_REFERENCE_FLAG)),
            u64_from_index(layout::METADATA_RECORD),
            u64_from_index(layout::RESULT_RECORD)
        )
    );
    assert_eq!(
        bytes[layout::REPEATED_BODY_ENTITY_SUFFIX..layout::REPEATED_BODY_ENTITY_SUFFIX + 4],
        218u32.to_le_bytes()
    );
    assert!(bytes[layout::ZERO_TAIL..layout::LEN]
        .iter()
        .all(|byte| *byte == 0));
}

#[test]
fn a_scope_that_two_timeline_objects_name_belongs_to_the_lowest_readable_record() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    let (mut bytes, scope) = owned_frames_with(
        &[(71, 61), (72, 62)],
        4,
        &[0; 10],
        &owner_tail,
        &two_source_pairs(),
    );
    crate::test_support::indexed_header(&mut bytes, *b"302", 52);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for target in [71, 72, 51] {
        push_owner_reference(&mut bytes, target);
    }
    crate::test_support::indexed_header(&mut bytes, *b"260", 52);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let owner_type = |guid: &str, entity: u64| {
        crate::records::entity_header::SegmentType::try_new(
            "f3d:Design1/MetaStream.dat:design-type#0".to_owned(),
            crate::design::test_support::design_type(guid, None, 1, "Fusion", vec![entity]),
        )
        .unwrap()
    };
    for types in [
        [
            owner_type(PASTE_OBJECT, 50),
            owner_type(BODY_TO_COMPONENT_OBJECT, 52),
        ],
        [
            owner_type(BODY_TO_COMPONENT_OBJECT, 52),
            owner_type(PASTE_OBJECT, 50),
        ],
    ] {
        let owners = timeline_body_owners(&bytes, &records, types.iter());
        assert_eq!(
            owners[&51]
                .iter()
                .map(|owner| owner.record)
                .collect::<Vec<_>>(),
            [50, 52]
        );
        let (construction, losses) =
            owned_with_losses(&bytes, &scope, &owners[&51], &source_nodes());
        let construction = construction.expect("owned two-body scope");
        assert_eq!(construction.timeline_owner(), Some(50));
        assert_eq!(construction.copy_source_suffixes().len(), 0);
        assert_eq!(losses, [F3dLossCode::FeatureTimelineOwnerCompeting.kind()]);
        assert_eq!(
            owned_with_losses(&bytes, &scope, &owners[&51][..1], &source_nodes())
                .0
                .expect("owned two-body scope")
                .copy_source_suffixes()
                .collect::<Vec<_>>(),
            [41, 42]
        );
        let single = timeline_body_owners(&bytes, &records, types[..1].iter());
        assert_eq!(
            owned_with_losses(&bytes, &scope, &single[&51], &source_nodes()).1,
            []
        );
    }
    let owners = timeline_body_owners(
        &bytes,
        &records,
        [owner_type(BODY_TO_COMPONENT_OBJECT, 52)].iter(),
    );
    let unreadable = TimelineBodyOwner {
        record: 49,
        body_count: 3,
        ..owners[&51][0]
    };
    let (construction, losses) = owned_with_losses(
        &bytes,
        &scope,
        &[unreadable, owners[&51][0]],
        &source_nodes(),
    );
    assert_eq!(construction.and_then(|c| c.timeline_owner()), Some(52));
    assert_eq!(losses, [F3dLossCode::FeatureTimelineOwnerCompeting.kind()]);
}

#[test]
fn each_pair_names_its_copy_through_the_copy_guid() {
    let key = removal_key(29, NULL_KEY);
    // Stored in the reverse of body order, the pairs still give each copy
    // its own source.
    let reversed = source_pairs(2, &[(SOURCE_B, PARAMETER_B), (SOURCE_A, PARAMETER_A)]);
    assert_eq!(copy_sources(&key, &reversed, &source_nodes()), [41, 42]);
    let upper = source_pairs(
        2,
        &[
            (SOURCE_A, &PARAMETER_A.to_ascii_uppercase()),
            (SOURCE_B, PARAMETER_B),
        ],
    );
    assert_eq!(copy_sources(&key, &upper, &source_nodes()), [41, 42]);
    // A copy GUID that names no copy, two pairs naming one copy, and a copy
    // GUID that two presentations store name no source.
    let unknown = source_pairs(2, &[(SOURCE_A, PARAMETER_A), (SOURCE_B, NULL_KEY)]);
    let repeated = source_pairs(2, &[(SOURCE_A, PARAMETER_A), (SOURCE_B, PARAMETER_A)]);
    let mut shared = source_nodes();
    shared.copies.insert(72, PARAMETER_A.to_owned());
    for (trailer, nodes) in [
        (&unknown, source_nodes()),
        (&repeated, source_nodes()),
        (&two_source_pairs(), shared),
    ] {
        assert!(copy_sources(&key, trailer, &nodes).is_empty());
    }
}

#[test]
fn a_paste_object_names_its_timeline_item() {
    // The null removal key, three zero bytes, an empty reference table,
    // u32 0xffffffff, the kind, and the ordinal.
    let tail = |kind: &str, sentinel: u32, ordinal: &[u8]| {
        let mut owner_tail = removal_key(29, NULL_KEY);
        owner_tail.extend_from_slice(&[0, 0, 0]);
        owner_tail.extend_from_slice(&0u32.to_le_bytes());
        owner_tail.extend_from_slice(&sentinel.to_le_bytes());
        crate::test_support::lp_utf16(&mut owner_tail, kind);
        owner_tail.extend_from_slice(ordinal);
        owner_tail.extend(owner_paired_header());
        owned_construction(
            PASTE_OBJECT,
            &owner_tail,
            &two_source_pairs(),
            &source_nodes(),
        )
        .0
        .expect("owned two-body scope")
    };
    let construction = tail("CopyPasteBodies", u32::MAX, &3u32.to_le_bytes());
    let name = construction.owner_timeline_name().expect("timeline name");
    assert_eq!(
        (name.kind.value.as_str(), name.ordinal.value),
        ("CopyPasteBodies", 3)
    );
    assert_eq!(name.label, None);
    // A custom label follows the ordinal and a zero word.
    let mut labeled = 3u32.to_le_bytes().to_vec();
    labeled.extend([0; 4]);
    crate::test_support::lp_utf16(&mut labeled, "Spare parts");
    let construction = tail("CopyPasteBodies", u32::MAX, &labeled);
    let label = construction
        .owner_timeline_name()
        .and_then(|name| name.label.as_ref())
        .expect("a custom label");
    assert_eq!(label.value, "Spare parts");
    // Another value in place of 0xffffffff names nothing.
    assert!(tail("CopyPasteBodies", 0, &3u32.to_le_bytes())
        .owner_timeline_name()
        .is_none());
    // An ordinal that the paired header would supply names nothing.
    assert!(tail("CopyPasteBodies", u32::MAX, &[])
        .owner_timeline_name()
        .is_none());
    // Without the tail after the key, the paste names nothing.
    let mut bare = removal_key(29, NULL_KEY);
    bare.extend(owner_paired_header());
    let construction =
        owned_construction(PASTE_OBJECT, &bare, &two_source_pairs(), &source_nodes()).0;
    assert!(construction
        .expect("owned two-body scope")
        .owner_timeline_name()
        .is_none());
}

#[test]
fn the_one_pair_of_a_one_body_paste_belongs_to_its_body() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    let mut unjoined = source_nodes();
    unjoined.copies.clear();
    for nodes in [source_nodes(), unjoined] {
        let (bytes, scope) = owned_frames_with(
            &[(71, 61)],
            2,
            &[0; 10],
            &owner_tail,
            &source_pairs(1, &[(SOURCE_B, NULL_KEY)]),
        );
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let types = owner_types(PASTE_OBJECT);
        let owners = timeline_body_owners(&bytes, &records, types.iter());
        let (construction, losses) = owned_with_losses(&bytes, &scope, &owners[&51], &nodes);
        assert_eq!(
            construction
                .expect("owned one-body scope")
                .copy_source_suffixes()
                .collect::<Vec<_>>(),
            [42]
        );
        assert_eq!(losses, []);
    }
}

/// `source_nodes`, with the body groups 71 and 72 that `owned_frames_with`
/// counts in the object, which select bodies 43 and 44.
fn grouped_nodes() -> PasteNodes {
    let source = |entity_suffix| DesignPasteSource {
        entity_suffix,
        node_guid_offset: 0,
    };
    PasteNodes {
        groups: HashMap::from([(71, source(43)), (72, source(44))]),
        ..source_nodes()
    }
}

#[test]
fn a_paste_without_source_pairs_takes_the_sources_of_its_body_groups() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    let unknown_source = source_pairs(2, &[(SOURCE_A, PARAMETER_A), (NULL_KEY, PARAMETER_B)]);
    let mut partial = grouped_nodes();
    partial.groups.remove(&72);
    for (trailer, nodes, sources, losses) in [
        // The pairs decide where they read.
        (two_source_pairs(), grouped_nodes(), vec![41, 42], vec![]),
        (
            Vec::new(),
            grouped_nodes(),
            vec![43, 44],
            vec![F3dLossCode::FeatureOwnedBodyPairingAssumed.kind()],
        ),
        (
            unknown_source,
            grouped_nodes(),
            vec![43, 44],
            vec![F3dLossCode::FeatureOwnedBodyPairingAssumed.kind()],
        ),
        // One group without a source leaves every source unread.
        (
            Vec::new(),
            partial,
            Vec::new(),
            vec![F3dLossCode::FeaturePasteSourcesUnresolved.kind()],
        ),
    ] {
        let (construction, read_losses) =
            owned_construction(PASTE_OBJECT, &owner_tail, &trailer, &nodes);
        assert_eq!(
            construction
                .expect("owned two-body scope")
                .copy_source_suffixes()
                .collect::<Vec<u64>>(),
            sources
        );
        assert_eq!(read_losses, losses);
    }
}

#[test]
fn the_one_body_group_of_a_one_body_paste_needs_no_pairing() {
    let mut owner_tail = removal_key(29, NULL_KEY);
    owner_tail.extend(owner_paired_header());
    let (bytes, scope) = owned_frames_with(&[(71, 61)], 2, &[0; 10], &owner_tail, &[]);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let types = owner_types(PASTE_OBJECT);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    let (construction, losses) = owned_with_losses(&bytes, &scope, &owners[&51], &grouped_nodes());
    assert_eq!(
        construction
            .expect("owned one-body scope")
            .copy_source_suffixes()
            .collect::<Vec<_>>(),
        [43]
    );
    assert_eq!(losses, []);
}

#[test]
fn a_paste_that_stores_a_removal_key_takes_no_source_from_its_groups() {
    let cut = removal_key(29, "eeeeeeee-0000-4000-8000-00000000000e");
    assert!(copy_sources(&cut, &[], &grouped_nodes()).is_empty());
}

#[test]
fn only_the_object_of_a_paste_that_keeps_its_sources_is_a_copy_paste() {
    for (key, copies) in [
        (NULL_KEY, true),
        ("eeeeeeee-0000-4000-8000-00000000000e", false),
    ] {
        let mut owner_tail = removal_key(29, key);
        owner_tail.extend(owner_paired_header());
        let (bytes, _) = owned_frames_with(&[(71, 61)], 2, &[0; 10], &owner_tail, &[]);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let types = owner_types(PASTE_OBJECT);
        let owners = timeline_body_owners(&bytes, &records, types.iter());
        assert_eq!(owners[&51][0].is_copy_paste(50), copies, "{key}");
        assert!(!owners[&51][0].is_copy_paste(51), "{key}");
    }
}

/// The placement of the bodies stands between the owned-scope reference and
/// the removal key of an object that moves them.
#[test]
fn an_object_that_moves_its_bodies_names_its_timeline_item() {
    for (owner, kind) in [
        (PASTE_OBJECT, "CutPasteBodies"),
        (BODY_TO_COMPONENT_OBJECT, "Body->Comp"),
    ] {
        let mut owner_tail = vec![0, 0, 0, 0, 1, 0, 0, 0, 3];
        owner_tail.extend(removal_key(24, SOURCE_A));
        owner_tail.extend([0, 0, 0]);
        owner_tail.extend(2u32.to_le_bytes());
        for member in [80, 81] {
            crate::test_support::push_marked_reference(&mut owner_tail, member);
        }
        owner_tail.extend(u32::MAX.to_le_bytes());
        crate::test_support::lp_utf16(&mut owner_tail, kind);
        owner_tail.extend(2u32.to_le_bytes());
        owner_tail.extend(owner_paired_header());
        let construction =
            owned_construction(owner, &owner_tail, &two_source_pairs(), &source_nodes())
                .0
                .expect("owned two-body scope");
        assert_eq!(construction.copy_source_suffixes().len(), 0);
        let name = construction.owner_timeline_name().expect("timeline name");
        assert_eq!((name.kind.value.as_str(), name.ordinal.value), (kind, 2));
    }
}
