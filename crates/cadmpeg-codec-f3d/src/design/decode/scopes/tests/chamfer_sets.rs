// SPDX-License-Identifier: Apache-2.0
use super::super::chamfer_set::{
    chamfer_set_conflict_loss, chamfer_set_conflicts, chamfer_set_list, ChamferVersions,
};
use crate::records::feature::chamfer_set::DesignChamferSetSpec;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 282;
const GROUP: u32 = 283;
const FACE_GROUP: u32 = 284;
const SET: u32 = 290;
const FIRST_OWNER: u32 = 292;
const SECOND_OWNER: u32 = 295;
const AUXILIARY: u32 = 294;

fn header(class: &[u8; 3], record_index: u32) -> Vec<u8> {
    let mut out = 3_u32.to_le_bytes().to_vec();
    out.extend_from_slice(class);
    out.extend_from_slice(&record_index.to_le_bytes());
    out
}

fn reference(record_index: u32) -> Vec<u8> {
    let mut out = vec![1];
    out.extend_from_slice(&record_index.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out
}

#[derive(Clone, Copy)]
enum Form {
    Equal,
    EqualFaceGroup,
    TwoDistances,
    DistanceAngle,
    CompactEqual,
}

struct SetLayout {
    len: usize,
    kind_at: usize,
    kind: u32,
    group: usize,
    word: usize,
    byte: Option<usize>,
    auxiliary: usize,
    scope: usize,
    owners: &'static [usize],
}

fn set_frame(form: Form) -> Vec<u8> {
    let layout = |len, kind_at, kind, group, word, byte, auxiliary, scope, owners| SetLayout {
        len,
        kind_at,
        kind,
        group,
        word,
        byte,
        auxiliary,
        scope,
        owners,
    };
    let SetLayout {
        len,
        kind_at,
        kind,
        group,
        word,
        byte,
        auxiliary,
        scope,
        owners,
    } = match form {
        Form::Equal => layout(83, 36, 1, 40, 53, Some(57), 60, 72, &[24]),
        Form::EqualFaceGroup => layout(93, 36, 1, 40, 63, Some(67), 70, 82, &[24]),
        Form::TwoDistances => layout(93, 46, 2, 50, 63, Some(67), 70, 82, &[24, 35]),
        Form::DistanceAngle => layout(93, 46, 3, 50, 63, Some(67), 70, 82, &[34, 23]),
        Form::CompactEqual => layout(82, 36, 1, 40, 53, None, 59, 71, &[24]),
    };
    let mut frame = header(b"366", SET);
    frame.resize(len, 0);
    frame[21] = 1;
    frame[kind_at..kind_at + 4].copy_from_slice(&kind.to_le_bytes());
    frame[group..group + 11].copy_from_slice(&reference(GROUP));
    if matches!(form, Form::EqualFaceGroup) {
        frame[51..62].copy_from_slice(&reference(FACE_GROUP));
    }
    frame[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    if let Some(byte) = byte {
        frame[byte] = 1;
    }
    frame[auxiliary..auxiliary + 11].copy_from_slice(&reference(AUXILIARY));
    frame[scope..scope + 11].copy_from_slice(&reference(SCOPE));
    for (at, owner) in owners.iter().zip([FIRST_OWNER, SECOND_OWNER]) {
        frame[*at..at + 11].copy_from_slice(&reference(owner));
    }
    frame
}

fn stream(form: Form, compact: bool) -> (Vec<u8>, DesignParameterScope) {
    stream_with(form, compact, 1, DesignFeatureKind::Chamfer)
}

fn stream_with(
    form: Form,
    compact: bool,
    set_count: u32,
    kind: DesignFeatureKind,
) -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = header(b"261", SCOPE);
    bytes.extend_from_slice(&[0; 9]);
    if compact {
        bytes.push(1);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    } else {
        bytes.push(0);
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    if compact {
        bytes.push(1);
    } else {
        bytes.extend_from_slice(&[0, 1]);
    }
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for ordinal in 1_u64..=2 {
        bytes.extend_from_slice(&ordinal.to_le_bytes());
        bytes.extend_from_slice(&[1, 0]);
    }
    bytes.extend_from_slice(&set_count.to_le_bytes());
    for _ in 0..set_count {
        bytes.extend(reference(SET));
    }
    bytes.extend_from_slice(&set_count.to_le_bytes());
    for _ in 0..set_count {
        bytes.extend(reference(GROUP));
    }
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    let mut scope =
        DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#0"), kind, SCOPE);
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                GROUP,
                FIRST_OWNER,
                SECOND_OWNER,
            ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    let frame_length = usize::try_from(scope.frame_length()).unwrap();
    assert!(frame_length > bytes.len());
    bytes.resize(frame_length, 0);
    bytes.extend(header(b"257", SCOPE));
    bytes.extend(set_frame(form));
    bytes.extend(header(b"267", SET));
    bytes.extend(header(b"285", AUXILIARY));
    bytes.resize(bytes.len() + 47, 0);
    (bytes, scope)
}

fn owner(owner_record_index: u32, local_ordinal: u32) -> DesignParameterOwner {
    let base = u64::from(owner_record_index) * 200;
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#{owner_record_index}"),
        byte_offset: base + 100,
        frame_length: 99,
        class_tag: "296".to_owned().try_into().unwrap(),
        record_index: owner_record_index,
        scope_record_index: SCOPE,
        local_ordinal,
        evaluated_value: 1.0,
        evaluated_value_offset: base + 140,
        parameter_record_index: owner_record_index - 1,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: owner_record_index + 1,
    })
    .unwrap()
}

fn decode_bytes(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<crate::records::feature::chamfer_set::DesignChamferSetList> {
    chamfer_set_list(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
        ChamferVersions::default(),
        &mut Vec::new(),
    )
}

fn decode(
    form: Form,
    compact: bool,
) -> Option<crate::records::feature::chamfer_set::DesignChamferSetList> {
    let (bytes, scope) = stream(form, compact);
    decode_bytes(&bytes, &scope)
}

#[test]
fn each_set_form_names_its_group_owners_and_auxiliary_record() {
    let list = decode(Form::Equal, false).unwrap();
    assert!(list.flag);
    assert_eq!(list.entry_count(), Some(2));
    let [set] = list.sets.as_slice() else {
        panic!("one set");
    };
    assert_eq!(
        (set.record_index, set.frame_length, set.group_record_index),
        (SET, 83, Some(GROUP))
    );
    assert_eq!(set.auxiliary_record_index, AUXILIARY);
    assert!(set.tangent_chain);
    assert_eq!(set.entry_count, 2);
    assert_eq!(
        list.corner_type,
        crate::records::feature::chamfer_set::DesignChamferCornerType::Chamfer
    );
    assert_eq!(
        set.spec,
        DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index: FIRST_OWNER
        }
    );
    let two = decode(Form::TwoDistances, false).unwrap();
    assert_eq!(
        two.sets[0].spec,
        DesignChamferSetSpec::TwoDistances {
            first_owner_record_index: FIRST_OWNER,
            second_owner_record_index: SECOND_OWNER
        }
    );
    let angle = decode(Form::DistanceAngle, false).unwrap();
    assert_eq!(
        angle.sets[0].spec,
        DesignChamferSetSpec::DistanceAngle {
            distance_owner_record_index: FIRST_OWNER,
            angle_owner_record_index: SECOND_OWNER
        }
    );
    let compact = decode(Form::CompactEqual, true).unwrap();
    assert!(compact.flag);
    assert_eq!(compact.sets[0].frame_length, 82);
}

#[test]
fn each_unadmitted_byte_rejects_the_set_list() {
    let (bytes, scope) = stream(Form::Equal, false);
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    let cases = [
        (15, 1),
        (20, 2),
        (21, 4),
        (39, 2),
        (40, 1),
        (25, 2),
        (31, 3),
        (39, 0),
        (41, 1),
        (51, 2),
        (27, 0),
        (66, 2),
        (81, 35),
        (71, 0x30),
        (set_start + 41, 0x30),
        (set_start + 21, 2),
        (set_start + 22, 1),
        (set_start + 36, 2),
        (set_start + 53, 2),
        (set_start + 57, 0),
        (set_start + 73, 9),
    ];
    for (at, value) in cases {
        let mut bytes = bytes.clone();
        bytes[at] = value;
        assert!(
            decode_bytes(&bytes, &scope).is_none(),
            "byte {at} = {value}"
        );
    }
}

#[test]
fn each_form_rejects_a_nonzero_unnamed_byte_and_a_second_frame() {
    for form in [Form::TwoDistances, Form::DistanceAngle, Form::CompactEqual] {
        let (bytes, scope) = stream(form, matches!(form, Form::CompactEqual));
        assert!(decode_bytes(&bytes, &scope).is_some());
        let set_start =
            crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
        let mut mutated = bytes.clone();
        mutated[set_start + 22] = if matches!(form, Form::TwoDistances | Form::DistanceAngle) {
            2
        } else {
            1
        };
        assert!(decode_bytes(&mutated, &scope).is_none());
        let mut third = bytes.clone();
        third.extend(header(b"268", SET));
        third.resize(third.len() + 16, 0);
        assert!(decode_bytes(&third, &scope).is_none());
    }
}

#[test]
fn prologue_kind_and_duplicate_references_reject_the_set_list() {
    let (mut bytes, scope) = stream(Form::CompactEqual, true);
    bytes[21] = 1;
    assert!(decode_bytes(&bytes, &scope).is_none());
    let (bytes, scope) = stream_with(Form::Equal, false, 1, DesignFeatureKind::Fillet);
    assert!(decode_bytes(&bytes, &scope).is_none());
    let (bytes, scope) = stream_with(Form::Equal, false, 2, DesignFeatureKind::Chamfer);
    assert!(decode_bytes(&bytes, &scope).is_none());
}

fn crossed_sets(crossed: bool) -> (DesignParameterScope, [DesignParameterOwner; 2]) {
    use crate::records::feature::chamfer_set::{DesignChamferSet, DesignChamferSetList};
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#0"),
        DesignFeatureKind::Chamfer,
        SCOPE,
    );
    crate::design::test_support::name_scope_references(&mut scope, [GROUP, GROUP + 1]);
    let owners = [owner(FIRST_OWNER, 0), owner(SECOND_OWNER, 1)];
    let (first, second) = if crossed {
        (SECOND_OWNER, FIRST_OWNER)
    } else {
        (FIRST_OWNER, SECOND_OWNER)
    };
    let set = |group_record_index: u32, distance_owner_record_index: u32| DesignChamferSet {
        record_index: SET,
        byte_offset: 0,
        frame_length: 83,
        group_record_index: Some(group_record_index),
        face_group_record_index: None,
        spec: DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index,
        },
        auxiliary_record_index: AUXILIARY,
        entry_count: 1,
        tangent_chain: true,
        distance_reversed: Some(false),
        no_result: false,
        rolled_back: false,
    };
    if let crate::records::feature::scope::DesignScopePayloadMut::Chamfer(slot) =
        scope.payload_mut()
    {
        slot.sets = Some(DesignChamferSetList {
            corner_type: crate::records::feature::chamfer_set::DesignChamferCornerType::Chamfer,
            flag: true,
            entry_keys: vec![1],
            sets: vec![set(GROUP, first), set(GROUP + 1, second)],
        });
    }
    (scope, owners)
}

#[test]
fn a_set_list_in_owner_order_is_kept() {
    let (scope, owners) = crossed_sets(false);
    let scopes = vec![scope];
    let conflicts = chamfer_set_conflicts(&scopes, &owners);
    assert!(conflicts.is_empty());
    assert!(scopes[0].chamfer_sets().is_some());
    assert!(chamfer_set_conflict_loss(&conflicts).is_none());
}

#[test]
fn a_set_list_against_owner_order_is_retained_and_reported() {
    let (scope, owners) = crossed_sets(true);
    let scopes = vec![scope];
    let conflicts = chamfer_set_conflicts(&scopes, &owners);
    assert_eq!(conflicts, [scopes[0].id.clone()]);
    assert!(scopes[0].chamfer_sets().is_some());
    assert!(!scopes[0].payload().is_uninterpreted());
    let loss = chamfer_set_conflict_loss(&conflicts).unwrap();
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureChamferSetConflict.kind()
    );
}

#[test]
fn an_ungrouped_set_list_is_retained_without_a_false_order_conflict() {
    let (bytes, mut scope) = stream(Form::Equal, false);
    let list = decode_bytes(&bytes, &scope);
    assert!(list.is_some());
    if let crate::records::feature::scope::DesignScopePayloadMut::Chamfer(slot) =
        scope.payload_mut()
    {
        slot.sets = list;
    }
    let scopes = vec![scope];
    assert!(!scopes[0].payload().is_uninterpreted());
    let conflicts = chamfer_set_conflicts(&scopes, &[]);
    assert!(conflicts.is_empty());
    assert!(scopes[0].chamfer_sets().is_some());
    assert!(!scopes[0].payload().is_uninterpreted());
}

#[test]
fn corner_type_and_tangent_chain_read_from_their_bytes() {
    use crate::records::feature::chamfer_set::DesignChamferCornerType;
    let (bytes, scope) = stream(Form::Equal, false);
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    for (value, corner_type) in [
        (2, DesignChamferCornerType::Miter),
        (3, DesignChamferCornerType::Blend),
    ] {
        let mut bytes = bytes.clone();
        bytes[21] = value;
        bytes[set_start + 21] = 0;
        let list = decode_bytes(&bytes, &scope).unwrap();
        assert_eq!(list.corner_type, corner_type);
        assert!(!list.sets[0].tangent_chain);
    }
}

#[test]
fn every_entry_names_a_set_and_every_set_has_an_entry() {
    use super::super::chamfer_set::set_entry_counts;
    assert_eq!(set_entry_counts(&[1, 2, 2], 2), Some(vec![1, 2]));
    assert_eq!(set_entry_counts(&[1, 1], 2), None);
    assert_eq!(set_entry_counts(&[1, 3], 2), None);
    assert_eq!(set_entry_counts(&[0, 1], 1), None);
}

#[test]
fn a_scope_can_name_equal_and_two_distance_set_frames_together() {
    let (_, mut scope) = stream(Form::Equal, false);
    let other_set = SET + 20;
    let other_group = GROUP + 20;
    let mut bytes = header(b"261", SCOPE);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for (ordinal, set_number) in [(1_u64, 1_u8), (2, 2)] {
        bytes.extend_from_slice(&ordinal.to_le_bytes());
        bytes.extend_from_slice(&[set_number, 0]);
    }
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend(reference(SET));
    bytes.extend(reference(other_set));
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend(reference(GROUP));
    bytes.extend(reference(other_group));
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    crate::design::test_support::name_scope_references(&mut scope, [GROUP, other_group]);
    bytes.resize(usize::try_from(scope.frame_length()).unwrap(), 0);
    bytes.extend(header(b"257", SCOPE));
    bytes.extend(set_frame(Form::Equal));
    bytes.extend(header(b"267", SET));
    let mut second = set_frame(Form::TwoDistances);
    second[7..11].copy_from_slice(&other_set.to_le_bytes());
    second[24..35].copy_from_slice(&reference(FIRST_OWNER + 20));
    second[35..46].copy_from_slice(&reference(SECOND_OWNER + 20));
    second[50..61].copy_from_slice(&reference(other_group));
    second[63..67].copy_from_slice(&2_u32.to_le_bytes());
    bytes.extend(second);
    bytes.extend(header(b"267", other_set));
    bytes.extend(header(b"285", AUXILIARY));
    bytes.resize(bytes.len() + 47, 0);
    let list = chamfer_set_list(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        ChamferVersions::default(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(list.sets.len(), 2);
    assert!(matches!(
        list.sets[0].spec,
        DesignChamferSetSpec::EqualDistance { .. }
    ));
    assert!(matches!(
        list.sets[1].spec,
        DesignChamferSetSpec::TwoDistances { .. }
    ));
    for end in 0..usize::try_from(scope.frame_length()).unwrap() {
        assert!(chamfer_set_list(
            &bytes[..end],
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes[..end]),
            &scope,
            ChamferVersions::default(),
            &mut Vec::new(),
        )
        .is_none());
    }
}

#[test]
fn recognized_sets_keep_references_whose_definitions_or_generic_members_are_missing() {
    let (mut bytes, mut scope) = stream(Form::Equal, false);
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    bytes[set_start + 60..set_start + 71].copy_from_slice(&reference(900_000));
    crate::design::test_support::name_scope_references(&mut scope, []);
    let list = decode_bytes(&bytes, &scope).unwrap();
    assert_eq!(list.sets[0].auxiliary_record_index, 900_000);
    assert_eq!(
        list.sets[0].spec,
        DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index: FIRST_OWNER
        }
    );
}

/// The chamfer set of `form` reads its two flag bytes independently and keeps
/// `spec`.
#[track_caller]
fn assert_reversal_is_independent_of_tangent_chain(form: Form, spec: DesignChamferSetSpec) {
    let (bytes, scope) = stream(form, false);
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    for tangent in [0, 1] {
        for reversed in [0, 1] {
            let mut changed = bytes.clone();
            changed[set_start + 21] = tangent;
            changed[set_start + 22] = reversed;
            let list = decode_bytes(&changed, &scope).unwrap();
            let [set] = list.sets.as_slice() else {
                panic!("one set");
            };
            assert_eq!(set.tangent_chain, tangent == 1);
            assert_eq!(set.distance_reversed, Some(reversed == 1));
            assert_eq!(set.group_record_index, Some(GROUP));
            assert_eq!(set.spec, spec);
        }
    }
    for invalid in 2..=u8::MAX {
        let mut changed = bytes.clone();
        changed[set_start + 22] = invalid;
        assert!(decode_bytes(&changed, &scope).is_none());
    }
}

#[test]
fn two_distances_reversal_is_independent_of_tangent_chain_and_keeps_its_owners() {
    assert_reversal_is_independent_of_tangent_chain(
        Form::TwoDistances,
        DesignChamferSetSpec::TwoDistances {
            first_owner_record_index: FIRST_OWNER,
            second_owner_record_index: SECOND_OWNER,
        },
    );
}

#[test]
fn distance_angle_reversal_is_independent_of_tangent_chain_and_keeps_its_owners() {
    assert_reversal_is_independent_of_tangent_chain(
        Form::DistanceAngle,
        DesignChamferSetSpec::DistanceAngle {
            distance_owner_record_index: FIRST_OWNER,
            angle_owner_record_index: SECOND_OWNER,
        },
    );
}

#[test]
fn a_reversed_distance_angle_set_keeps_all_four_mixed_sets() {
    let (_, mut scope) = stream(Form::Equal, false);
    let set_indices = [SET, SET + 20, SET + 40, SET + 60];
    let group_indices = [GROUP, GROUP + 20, GROUP + 40, GROUP + 60];
    let mut bytes = header(b"261", SCOPE);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    for (ordinal, set_number) in [(1_u64, 1_u8), (2, 3), (3, 4), (4, 2)] {
        bytes.extend_from_slice(&ordinal.to_le_bytes());
        bytes.extend_from_slice(&[set_number, 0]);
    }
    for indices in [set_indices, group_indices] {
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        for index in indices {
            bytes.extend(reference(index));
        }
    }
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    crate::design::test_support::name_scope_references(&mut scope, group_indices);
    bytes.resize(usize::try_from(scope.frame_length()).unwrap(), 0);
    bytes.extend(header(b"257", SCOPE));
    for (ordinal, form) in [
        Form::DistanceAngle,
        Form::DistanceAngle,
        Form::TwoDistances,
        Form::TwoDistances,
    ]
    .into_iter()
    .enumerate()
    {
        let mut frame = set_frame(form);
        frame[7..11].copy_from_slice(&set_indices[ordinal].to_le_bytes());
        frame[50..61].copy_from_slice(&reference(group_indices[ordinal]));
        frame[63..67].copy_from_slice(&u32::try_from(ordinal + 1).unwrap().to_le_bytes());
        if ordinal == 1 {
            frame[22] = 1;
        }
        bytes.extend(frame);
        bytes.extend(header(b"267", set_indices[ordinal]));
    }
    let list = decode_bytes(&bytes, &scope).unwrap();
    assert_eq!(list.entry_count(), Some(4));
    assert_eq!(list.sets.len(), 4);
    for (ordinal, set) in list.sets.iter().enumerate() {
        assert_eq!(set.record_index, set_indices[ordinal]);
        assert_eq!(set.group_record_index, Some(group_indices[ordinal]));
        assert_eq!(set.entry_count, 1);
        assert_eq!(set.distance_reversed, Some(ordinal == 1));
        assert_eq!(
            set.spec,
            if ordinal < 2 {
                DesignChamferSetSpec::DistanceAngle {
                    distance_owner_record_index: FIRST_OWNER,
                    angle_owner_record_index: SECOND_OWNER,
                }
            } else {
                DesignChamferSetSpec::TwoDistances {
                    first_owner_record_index: FIRST_OWNER,
                    second_owner_record_index: SECOND_OWNER,
                }
            }
        );
    }
}

#[test]
fn a_set_names_its_face_group_after_its_edge_group_and_entry_keys_can_skip() {
    let (_, mut scope) = stream(Form::Equal, false);
    let other_set = SET + 20;
    let other_group = GROUP + 20;
    let prefix = |groups: &[u32]| {
        let mut bytes = header(b"261", SCOPE);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 1]);
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        for (key, set_number) in [(1_u64, 1_u8), (5, 1), (70, 2)] {
            bytes.extend_from_slice(&key.to_le_bytes());
            bytes.extend_from_slice(&[set_number, 0]);
        }
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend(reference(SET));
        bytes.extend(reference(other_set));
        bytes.extend_from_slice(&u32::try_from(groups.len()).unwrap().to_le_bytes());
        for group in groups {
            bytes.extend(reference(*group));
        }
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        bytes
    };
    crate::design::test_support::name_scope_references(&mut scope, [FACE_GROUP, other_group]);
    let with_sets = |mut bytes: Vec<u8>| {
        assert!(bytes.len() < usize::try_from(scope.frame_length()).unwrap());
        bytes.resize(usize::try_from(scope.frame_length()).unwrap(), 0);
        bytes.extend(header(b"257", SCOPE));
        bytes.extend(set_frame(Form::EqualFaceGroup));
        bytes.extend(header(b"267", SET));
        let mut second = set_frame(Form::Equal);
        second[7..11].copy_from_slice(&other_set.to_le_bytes());
        second[24..35].copy_from_slice(&reference(SECOND_OWNER));
        second[40..51].copy_from_slice(&reference(other_group));
        second[53..57].copy_from_slice(&2_u32.to_le_bytes());
        bytes.extend(second);
        bytes.extend(header(b"267", other_set));
        bytes.extend(header(b"285", AUXILIARY));
        bytes.resize(bytes.len() + 47, 0);
        bytes
    };
    let bytes = with_sets(prefix(&[GROUP, FACE_GROUP, other_group]));
    let list = decode_bytes(&bytes, &scope).unwrap();
    assert_eq!(list.entry_keys, [1, 5, 70]);
    let [first, second] = list.sets.as_slice() else {
        panic!("two sets");
    };
    assert_eq!(
        (
            first.frame_length,
            first.group_record_index,
            first.face_group_record_index,
            first.entry_count
        ),
        (93, Some(GROUP), Some(FACE_GROUP), 2)
    );
    assert_eq!(
        first.spec,
        DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index: FIRST_OWNER
        }
    );
    assert!(first.tangent_chain);
    assert_eq!(
        (
            second.group_record_index,
            second.face_group_record_index,
            second.entry_count
        ),
        (Some(other_group), None, 1)
    );
    for groups in [
        &[FACE_GROUP, GROUP, other_group][..],
        &[GROUP, other_group][..],
        &[GROUP, FACE_GROUP, other_group, GROUP + 30][..],
    ] {
        assert!(decode_bytes(&with_sets(prefix(groups)), &scope).is_none());
    }
}

/// The parts of one chamfer scope and its one set that the versions, the
/// groups, and the entry run select.
#[derive(Clone, Copy)]
struct Stored {
    versions: (u32, u32, u32),
    flag: u8,
    entries: u32,
    kind: u32,
    groups: (Option<u32>, Option<u32>),
    chain: u8,
    level_flags: [u8; 2],
}

impl Stored {
    const BASE: Self = Self {
        versions: (2, 2, 1),
        flag: 1,
        entries: 2,
        kind: 1,
        groups: (Some(GROUP), None),
        chain: 1,
        level_flags: [0, 0],
    };

    fn versions(self) -> ChamferVersions {
        let (scope, set, item) = self.versions;
        ChamferVersions {
            scope: Some(scope),
            set: Some(set),
            item: Some(item),
        }
    }

    /// The set frame in the order of `f3d.md`, "A chamfer set is one indexed
    /// record".
    fn set(self) -> Vec<u8> {
        let nullable = |record: Option<u32>| record.map_or(vec![0], reference);
        let mut out = header(b"366", SET);
        out.extend([0; 10]);
        out.push(self.chain);
        if self.versions.1 == 2 {
            out.push(0);
        }
        out.extend(nullable((self.kind == 3).then_some(SECOND_OWNER)));
        out.extend(reference(FIRST_OWNER));
        out.extend(nullable((self.kind == 2).then_some(SECOND_OWNER)));
        out.extend(self.kind.to_le_bytes());
        out.extend(nullable(self.groups.0));
        out.extend(nullable(self.groups.1));
        out.push(0);
        out.extend(u32::from(self.entries != 0).to_le_bytes());
        if self.versions.2 == 2 {
            out.push(1);
        }
        out.extend(self.level_flags);
        out.extend(reference(AUXILIARY));
        out.push(0);
        out.extend(reference(SCOPE));
        out
    }

    fn stream(self) -> (Vec<u8>, DesignParameterScope) {
        let (_, scope) = stream(Form::Equal, false);
        let mut bytes = header(b"261", SCOPE);
        bytes.extend([0; 10]);
        bytes.extend(1_u32.to_le_bytes());
        if self.versions.0 == 3 {
            bytes.push(0);
        }
        bytes.push(self.flag);
        bytes.extend(self.entries.to_le_bytes());
        for key in 1..=u64::from(self.entries) {
            bytes.extend(key.to_le_bytes());
            bytes.extend([1, 0]);
        }
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(reference(SET));
        let groups = [self.groups.0, self.groups.1];
        let groups = groups.into_iter().flatten().collect::<Vec<_>>();
        bytes.extend(u32::try_from(groups.len()).unwrap().to_le_bytes());
        for group in groups {
            bytes.extend(reference(group));
        }
        bytes.extend(36_u32.to_le_bytes());
        bytes.resize(usize::try_from(scope.frame_length()).unwrap(), 0);
        bytes.extend(header(b"257", SCOPE));
        bytes.extend(self.set());
        bytes.extend(header(b"267", SET));
        bytes.extend(header(b"285", AUXILIARY));
        bytes.resize(bytes.len() + 47, 0);
        (bytes, scope)
    }

    fn read(
        self,
        versions: ChamferVersions,
    ) -> Option<crate::records::feature::chamfer_set::DesignChamferSetList> {
        let (bytes, scope) = self.stream();
        chamfer_set_list(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            versions,
            &mut Vec::new(),
        )
    }

    fn losses(self, versions: ChamferVersions) -> Vec<String> {
        let (bytes, scope) = self.stream();
        let mut losses = Vec::new();
        chamfer_set_list(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            versions,
            &mut losses,
        );
        losses
            .into_iter()
            .map(|loss| {
                assert_eq!(loss.code.local_code(), "feature.chamfer-set-layout-assumed");
                loss.message
            })
            .collect()
    }
}

#[test]
fn the_type_rows_give_the_versions_of_the_scope_the_set_and_the_item_base() {
    use crate::design::test_support::fusion_segment_type;
    let (_, scope) = Stored::BASE.stream();
    let scope_row = fusion_segment_type("11111111-2222-3333-4444-555555555555", 3);
    let set_row = |version| fusion_segment_type("0D383DB2-A6E5-48C7-82D5-ED3DD0C275C5", version);
    let item_row = |version| fusion_segment_type("A0A15D26-1F3B-4120-A3F1-9CDDA189AB74", version);
    let code = scope.class_tag.code();
    let (set, other_set, item) = (set_row(2), set_row(0), item_row(2));
    let read = |rows: &[(u32, &crate::records::entity_header::SegmentType)]| {
        let rows = rows.iter().copied().collect();
        let versions = ChamferVersions::from_rows(&rows).of_scope(&scope, &rows);
        (versions.scope, versions.set, versions.item)
    };
    let rows = [(code, &scope_row), (code + 1, &set), (code + 2, &item)];
    assert_eq!(read(&rows), (Some(3), Some(2), Some(2)));
    let same = [rows[0], rows[1], rows[2], (code + 3, &set)];
    assert_eq!(read(&same), (Some(3), Some(2), Some(2)));
    let different = [rows[0], rows[1], rows[2], (code + 3, &other_set)];
    assert_eq!(read(&different), (Some(3), None, Some(2)));
    assert_eq!(read(&[]), (None, None, None));
}

#[test]
fn the_type_table_versions_select_the_prefix_and_the_set_frame() {
    for (versions, length) in [
        ((2, 0, 1), 81),
        ((2, 2, 1), 82),
        ((2, 2, 2), 83),
        ((3, 2, 2), 83),
    ] {
        let stored = Stored {
            versions,
            ..Stored::BASE
        };
        let list = stored.read(stored.versions()).unwrap();
        let [set] = list.sets.as_slice() else {
            panic!("one set");
        };
        assert_eq!(set.frame_length, length, "{versions:?}");
        let layout = crate::records::feature::chamfer_set::ChamferSetLayout {
            reversal_byte: versions.1 == 2,
            item_byte: versions.2 == 2,
        };
        assert_eq!(layout.frame_length(set), length, "{versions:?}");
        assert!(list.flag && set.tangent_chain);
        assert_eq!(set.distance_reversed, (versions.1 == 2).then_some(false));
        assert_eq!(stored.read(ChamferVersions::default()), Some(list));
        let known = stored.versions();
        let losses = stored.losses(known);
        if versions == (3, 2, 2) {
            assert!(losses.is_empty(), "{losses:?}");
        } else {
            let (scope, set, item) = versions;
            let text = format!(
                "scope class version {scope}, set class version {set} and item base version {item}"
            );
            assert!(
                matches!(losses.as_slice(), [loss] if loss.contains(&text)),
                "{versions:?}: {losses:?}"
            );
        }
        for unknown in [
            ChamferVersions::default(),
            ChamferVersions {
                scope: None,
                ..known
            },
            ChamferVersions {
                set: Some(3),
                ..known
            },
            ChamferVersions {
                item: None,
                ..known
            },
        ] {
            let losses = stored.losses(unknown);
            assert!(
                matches!(losses.as_slice(), [loss] if loss.contains("the one layout that fits")),
                "{versions:?} as {unknown:?}: {losses:?}"
            );
        }
        for other in [
            ChamferVersions {
                scope: Some(5 - versions.0),
                ..known
            },
            ChamferVersions {
                set: Some(2 - versions.1),
                ..known
            },
            ChamferVersions {
                item: Some(3 - versions.2),
                ..known
            },
        ] {
            assert_eq!(stored.read(other), stored.read(known));
            let losses = stored.losses(other);
            assert!(
                matches!(losses.as_slice(), [loss] if loss.contains("the one layout that fits")),
                "{versions:?} as {other:?}: {losses:?}"
            );
        }
    }
}

#[test]
fn a_set_of_item_version_one_can_store_two_distances_or_an_angle() {
    for kind in [2, 3] {
        let stored = Stored {
            kind,
            ..Stored::BASE
        };
        let list = stored.read(stored.versions()).unwrap();
        assert_eq!(list.sets[0].frame_length, 92);
        let layout = crate::records::feature::chamfer_set::ChamferSetLayout::WITHOUT_ITEM_BYTE;
        assert_eq!(layout.frame_length(&list.sets[0]), 92);
        assert_eq!(
            list.sets[0].spec,
            if kind == 2 {
                DesignChamferSetSpec::TwoDistances {
                    first_owner_record_index: FIRST_OWNER,
                    second_owner_record_index: SECOND_OWNER,
                }
            } else {
                DesignChamferSetSpec::DistanceAngle {
                    distance_owner_record_index: FIRST_OWNER,
                    angle_owner_record_index: SECOND_OWNER,
                }
            }
        );
    }
}

#[test]
fn a_set_can_name_a_face_group_only_and_no_set_names_no_group() {
    let stored = Stored {
        groups: (None, Some(FACE_GROUP)),
        ..Stored::BASE
    };
    let set = stored.read(stored.versions()).unwrap().sets.remove(0);
    assert_eq!(
        (set.group_record_index, set.face_group_record_index),
        (None, Some(FACE_GROUP))
    );
    let stored = Stored {
        groups: (None, None),
        ..Stored::BASE
    };
    assert!(stored.read(stored.versions()).is_none());
}

#[test]
fn an_empty_entry_run_numbers_its_set_zero_and_keeps_the_level_flags() {
    for level_flags in [[0, 0], [1, 0], [1, 1]] {
        let stored = Stored {
            entries: 0,
            chain: 0,
            level_flags,
            ..Stored::BASE
        };
        let list = stored.read(stored.versions()).unwrap();
        assert!(list.entry_keys.is_empty());
        let set = &list.sets[0];
        assert_eq!((set.entry_count, set.tangent_chain), (0, false));
        assert_eq!(
            [set.no_result, set.rolled_back],
            level_flags.map(|flag| flag == 1)
        );
        assert_eq!(set.auxiliary_record_index, AUXILIARY);
        let (mut bytes, scope) = stored.stream();
        let start =
            crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
        assert!(decode_bytes(&bytes, &scope).is_some());
        bytes[start + 53] = 1;
        assert!(decode_bytes(&bytes, &scope).is_none());
    }
}

#[test]
fn the_prefix_flag_byte_is_kept() {
    for flag in [0, 1] {
        let stored = Stored {
            flag,
            ..Stored::BASE
        };
        let list = stored.read(stored.versions()).unwrap();
        assert_eq!(list.flag, flag == 1);
    }
    let stored = Stored {
        flag: 2,
        ..Stored::BASE
    };
    assert!(stored.read(stored.versions()).is_none());
}

#[test]
fn each_assumed_part_of_a_set_list_has_its_loss() {
    let base = Stored {
        versions: (3, 2, 2),
        ..Stored::BASE
    };
    let older = Stored::BASE;
    let empty = Stored { entries: 0, ..base };
    let face_only = (None, Some(FACE_GROUP));
    let both = (Some(GROUP), Some(FACE_GROUP));
    let layout = "select the layout that fits";
    let item = "also omits the byte after its set number";
    let level = "or the no-result flag of a set with entries";
    let faces = "where an equal-distance set does";
    let cases: [(Stored, &[&str]); 20] = [
        (base, &[]),
        (empty, &[]),
        (Stored { kind: 2, ..base }, &[]),
        (Stored { kind: 3, ..base }, &[]),
        (
            Stored {
                groups: both,
                ..base
            },
            &[],
        ),
        (
            Stored {
                level_flags: [1, 0],
                ..empty
            },
            &[],
        ),
        (older, &[layout]),
        (Stored { kind: 2, ..older }, &[layout, item]),
        (Stored { kind: 3, ..older }, &[layout, item]),
        (
            Stored {
                groups: both,
                ..older
            },
            &[layout, item],
        ),
        (
            Stored {
                entries: 0,
                ..older
            },
            &[layout, "a list without entries"],
        ),
        (
            Stored {
                groups: face_only,
                ..base
            },
            &[],
        ),
        (
            Stored {
                groups: face_only,
                ..older
            },
            &[layout, item],
        ),
        (
            Stored {
                kind: 2,
                groups: both,
                ..base
            },
            &[faces],
        ),
        (
            Stored {
                kind: 3,
                groups: face_only,
                ..base
            },
            &[faces],
        ),
        (
            Stored {
                versions: (3, 2, 1),
                ..base
            },
            &[layout],
        ),
        (
            Stored {
                level_flags: [1, 0],
                ..base
            },
            &[level],
        ),
        (
            Stored {
                level_flags: [0, 1],
                ..base
            },
            &[level],
        ),
        (
            Stored {
                level_flags: [1, 1],
                ..empty
            },
            &[level],
        ),
        (Stored { flag: 0, ..base }, &["clear flag byte"]),
    ];
    for (ordinal, (stored, texts)) in cases.into_iter().enumerate() {
        let losses = stored.losses(stored.versions());
        assert_eq!(losses.len(), usize::from(!texts.is_empty()), "{ordinal}");
        for loss in losses {
            let parts = loss.split("; ").collect::<Vec<_>>();
            assert_eq!(parts.len(), texts.len(), "case {ordinal}: {loss}");
            for (part, text) in parts.iter().zip(texts) {
                assert!(part.contains(text), "case {ordinal}: {loss}");
            }
        }
    }
}
