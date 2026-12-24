// SPDX-License-Identifier: Apache-2.0
use super::super::fillet_set::{
    decoded_group_keys, fillet_set_conflict_loss, settle_fillet_sets, FilletSetNotes,
};
use crate::records::feature::fillet_set::{DesignFilletSetLaw, DesignFilletSetListForm};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::{
    DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
    DesignParameterSource,
};
use crate::records::topology::fillet::{DesignFilletRadiusGroup, DesignFilletRadiusLaw};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// The fillet set list without its padding observation.
fn fillet_set_list(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    scope: &DesignParameterScope,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) -> Option<crate::records::feature::fillet_set::DesignFilletSetList> {
    super::super::fillet_set::fillet_set_list(bytes, records, scope, parameters, parameter_owners)
        .map(|(list, _)| list)
}
const SCOPE: u32 = 282;
const SET: u32 = 283;
const GROUP: u32 = 284;
const TANGENCY_OWNER: u32 = 292;
const LAW_OWNER: u32 = 295;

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
    Constant,
    Chordal,
    Compact,
    ShortConstant,
}

struct Fixture {
    prologue_one: bool,
    compact_run: bool,
    set_form: Form,
    prefix_group: u32,
    set_group: u32,
    set_count: u32,
    group_count: u32,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            prologue_one: false,
            compact_run: false,
            set_form: Form::Constant,
            prefix_group: GROUP,
            set_group: GROUP,
            set_count: 1,
            group_count: 1,
        }
    }
}

fn set_frame(form: Form, group: u32) -> Vec<u8> {
    let (len, marker, flag, group_at, law_at, tangency_at) = match form {
        Form::Constant => (97, 23, Some(26), 29, 63, Some(82)),
        Form::Chordal => (97, 22, Some(26), 39, 28, Some(82)),
        Form::Compact => (93, 22, Some(24), 27, 59, Some(78)),
        Form::ShortConstant => (80, 22, None, 26, 57, None),
    };
    let mut frame = header(b"350", SET);
    frame.resize(len, 0);
    frame[marker] = 1;
    if let Some(flag) = flag {
        frame[flag] = 1;
    }
    frame[group_at..group_at + 11].copy_from_slice(&reference(group));
    frame[law_at..law_at + 11].copy_from_slice(&reference(LAW_OWNER));
    if let Some(tangency_at) = tangency_at {
        frame[tangency_at..tangency_at + 11].copy_from_slice(&reference(TANGENCY_OWNER));
    }
    frame
}

fn stream(fixture: &Fixture) -> (Vec<u8>, DesignParameterScope) {
    let mut bytes = header(b"336", SCOPE);
    bytes.extend_from_slice(&[0; 9]);
    if fixture.prologue_one {
        bytes.push(1);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
    } else {
        bytes.push(0);
    }
    bytes.extend_from_slice(&fixture.set_count.to_le_bytes());
    if fixture.set_count != 0 {
        bytes.extend(reference(SET));
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    if fixture.compact_run {
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    } else {
        bytes.extend_from_slice(&[1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    bytes.extend_from_slice(&fixture.group_count.to_le_bytes());
    if fixture.set_count != 0 {
        bytes.extend(reference(fixture.prefix_group));
    }
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#0"),
        DesignFeatureKind::Fillet,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                GROUP,
                TANGENCY_OWNER,
                LAW_OWNER,
            ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    let frame_length = usize::try_from(scope.frame_length()).unwrap();
    assert!(frame_length > bytes.len());
    bytes.resize(frame_length, 0);
    bytes.extend(header(b"257", SCOPE));
    bytes.extend(set_frame(fixture.set_form, fixture.set_group));
    bytes.extend(header(b"343", GROUP));
    bytes.resize(bytes.len() + 32, 0);
    (bytes, scope)
}

fn owned(owner_record_index: u32, source_kind: &str) -> (DesignParameter, DesignParameterOwner) {
    let parameter_record_index = owner_record_index - 1;
    let base = u64::from(owner_record_index) * 200;
    let parameter = DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#{parameter_record_index}"),
        byte_offset: base,
        class_tag: "305".to_owned().try_into().unwrap(),
        record_index: parameter_record_index,
        source_ordinal: 0,
        source: DesignParameterSource::new(source_kind.to_owned(), Some(owner_record_index), None)
            .unwrap(),
        expression: "1".to_owned(),
        expression_offset: base + 20,
        source_kind_offset: base + 40,
        unit: None,
        name: source_kind.into(),
        name_offset: base + 60,
        evaluated_value: 1.0,
        evaluated_value_offset: base + 80,
    })
    .unwrap();
    let owner = DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#{owner_record_index}"),
        byte_offset: base + 100,
        frame_length: 99,
        class_tag: "296".to_owned().try_into().unwrap(),
        record_index: owner_record_index,
        scope_record_index: SCOPE,
        local_ordinal: 0,
        evaluated_value: 1.0,
        evaluated_value_offset: base + 140,
        parameter_record_index,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: owner_record_index + 1,
    })
    .unwrap();
    (parameter, owner)
}

fn decode(
    fixture: &Fixture,
    law_kind: &str,
) -> Option<crate::records::feature::fillet_set::DesignFilletSetList> {
    let (bytes, scope) = stream(fixture);
    decode_bytes_as(&bytes, &scope, law_kind).map(|(list, _)| list)
}

#[test]
fn short_constant_set_requires_its_following_group_and_radius_owner() {
    let fixture = Fixture {
        compact_run: true,
        set_form: Form::ShortConstant,
        ..Fixture::default()
    };
    let list = decode(&fixture, "Radius").expect("short constant set");
    let [set] = list.sets.as_slice() else {
        panic!("one short constant set");
    };
    assert_eq!(set.frame_length, 80);
    assert_eq!(set.group_record_index, GROUP);
    assert_eq!(
        set.law,
        DesignFilletSetLaw::Constant {
            radius_owner_record_index: LAW_OWNER,
        }
    );
    assert_eq!(set.tangency_weight_owner_record_index, None);
    assert_eq!(set.tangent_chain, None);
    assert_eq!(set.curvature_continuity, None);
    let stored = json::to_value(&list).unwrap();
    let restored: crate::records::feature::fillet_set::DesignFilletSetList =
        json::from_value(stored).unwrap();
    assert_eq!(restored, list);
    assert!(decode(&fixture, "ChordLen").is_none());

    let (mut bytes, scope) = stream(&fixture);
    let end = usize::try_from(set.byte_offset + set.frame_length).unwrap();
    let other_group = header(b"343", GROUP + 10);
    bytes[end..end + other_group.len()].copy_from_slice(&other_group);
    let (parameter, owner) = owned(LAW_OWNER, "Radius");
    assert!(fillet_set_list(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &[parameter],
        &[owner],
    )
    .is_none());
}

#[test]
fn constant_set_names_group_radius_and_tangency_owners() {
    let list = decode(&Fixture::default(), "Radius").unwrap();
    assert_eq!(list.form, DesignFilletSetListForm::Current);
    let [set] = list.sets.as_slice() else {
        panic!("one set");
    };
    assert_eq!(set.record_index, SET);
    assert_eq!(set.frame_length, 97);
    assert_eq!(set.group_record_index, GROUP);
    assert_eq!(
        set.law,
        DesignFilletSetLaw::Constant {
            radius_owner_record_index: LAW_OWNER
        }
    );
    assert_eq!(set.tangency_weight_owner_record_index, Some(TANGENCY_OWNER));
    assert_eq!(set.tangent_chain, Some(true));
    assert_eq!(set.curvature_continuity, Some(false));
    assert!(list.rolling_ball_corner);
}

#[test]
fn chordal_set_names_chord_length_owner() {
    let fixture = Fixture {
        set_form: Form::Chordal,
        ..Fixture::default()
    };
    let list = decode(&fixture, "ChordLen").unwrap();
    assert_eq!(
        list.sets[0].law,
        DesignFilletSetLaw::Chordal {
            chord_length_owner_record_index: LAW_OWNER
        }
    );
}

#[test]
fn compact_set_follows_prologue_and_compact_flag_run() {
    let fixture = Fixture {
        prologue_one: true,
        compact_run: true,
        set_form: Form::Compact,
        ..Fixture::default()
    };
    let list = decode(&fixture, "Radius").unwrap();
    assert_eq!(list.form, DesignFilletSetListForm::Compact);
    assert_eq!(list.sets[0].frame_length, 93);
    assert_eq!(list.sets[0].group_record_index, GROUP);
}

/// Compact flag-run start in a prologue-one prefix of one set.
const COMPACT_RUN_AT: usize = 44;

/// The notes of a list whose flag run stores `1` in its flag.
const fn notes(padding_assumed: bool) -> FilletSetNotes {
    FilletSetNotes {
        padding_assumed,
        run_flag_clear: false,
    }
}

fn decode_bytes(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<(
    crate::records::feature::fillet_set::DesignFilletSetList,
    FilletSetNotes,
)> {
    decode_bytes_as(bytes, scope, "Radius")
}

fn decode_bytes_as(
    bytes: &[u8],
    scope: &DesignParameterScope,
    law_kind: &str,
) -> Option<(
    crate::records::feature::fillet_set::DesignFilletSetList,
    FilletSetNotes,
)> {
    let (law_parameter, law_owner) = owned(LAW_OWNER, law_kind);
    let (tangency_parameter, tangency_owner) = owned(TANGENCY_OWNER, "TangencyWeight");
    super::super::fillet_set::fillet_set_list(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
        &[law_parameter, tangency_parameter],
        &[law_owner, tangency_owner],
    )
}

#[test]
fn unset_compact_bytes_hold_any_value_without_an_assumption() {
    let fixture = Fixture {
        prologue_one: true,
        compact_run: true,
        set_form: Form::Compact,
        ..Fixture::default()
    };
    let (mut bytes, scope) = stream(&fixture);
    assert_eq!(
        bytes[COMPACT_RUN_AT..COMPACT_RUN_AT + 2],
        [1, 1],
        "fixture places the compact run"
    );
    assert!(!decode_bytes(&bytes, &scope).unwrap().1.padding_assumed);
    let zeroed = decode_bytes(&bytes, &scope).unwrap().0;
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    bytes[COMPACT_RUN_AT + 2..COMPACT_RUN_AT + 11]
        .copy_from_slice(&[0, 0x10, 0x77, 0x9f, 0xce, 0xb1, 0x02, 0, 0]);
    bytes[set_start + 70..set_start + 74].copy_from_slice(&[0x30, 0, 0x30, 0]);
    bytes[set_start + 89..set_start + 93].copy_from_slice(&[0x11, 0xe4, 0x4a, 0xc0]);
    let (list, noted) = decode_bytes(&bytes, &scope).expect("unset bytes hold any value");
    assert_eq!(list.form, DesignFilletSetListForm::Compact);
    assert_eq!(list, zeroed);
    assert_eq!(noted, notes(false));
    for (at, assumed) in [
        (COMPACT_RUN_AT + 2, true),
        (COMPACT_RUN_AT + 3, false),
        (COMPACT_RUN_AT + 10, false),
        (set_start + 70, false),
        (set_start + 73, false),
        (set_start + 89, false),
        (set_start + 92, false),
    ] {
        let mut single = stream(&fixture).0;
        single[at] = 0x30;
        assert_eq!(
            decode_bytes(&single, &scope),
            Some((zeroed.clone(), notes(assumed))),
            "byte {at}"
        );
    }

    for (at, value) in [
        (COMPACT_RUN_AT, 0),
        (COMPACT_RUN_AT + 1, 0),
        (set_start + 38, 1),
        (set_start + 69, 1),
        (set_start + 88, 1),
    ] {
        let mut broken = bytes.clone();
        broken[at] = value;
        assert!(
            decode_bytes(&broken, &scope).is_none(),
            "byte {at} = {value}"
        );
    }
}

#[test]
fn current_padding_bytes_after_the_law_and_weight_owners_hold_any_value() {
    for (form, kind) in [(Form::Constant, "Radius"), (Form::Chordal, "ChordLen")] {
        let (bytes, scope) = stream(&Fixture {
            set_form: form,
            ..Fixture::default()
        });
        let set_start =
            crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
        assert!(
            !decode_bytes_as(&bytes, &scope, kind)
                .unwrap()
                .1
                .padding_assumed
        );
        for (at, padding) in [(70, false), (74, true), (89, false), (93, true)] {
            let mut bytes = bytes.clone();
            bytes[set_start + at] = 0x30;
            assert_eq!(
                decode_bytes_as(&bytes, &scope, kind).map(|(_, notes)| notes.padding_assumed),
                padding.then_some(true),
                "byte {at}"
            );
        }
    }
}

/// Current flag-run start in a prologue-zero prefix of one set.
const CURRENT_RUN_AT: usize = 40;

#[test]
fn current_flag_run_padding_holds_any_value_under_an_assumption() {
    for corner in [0, 1] {
        let (mut bytes, scope) = stream(&Fixture::default());
        bytes[CURRENT_RUN_AT] = corner;
        assert_eq!(
            bytes[CURRENT_RUN_AT + 1..CURRENT_RUN_AT + 3],
            [0, 1],
            "fixture places the current run"
        );
        let (zeroed, noted) = decode_bytes(&bytes, &scope).unwrap();
        assert_eq!(zeroed.form, DesignFilletSetListForm::Current);
        assert_eq!(zeroed.rolling_ball_corner, corner == 1);
        assert_eq!(noted, notes(false));
        for padding in [
            [0, b'n', 0, b'o', 0, b't', 0, b'e', 0],
            [0, 0x10, 0x77, 0x9f, 0xce, 0xb1, 0x02, 0, 0],
            [0xff; 9],
        ] {
            let mut bytes = bytes.clone();
            bytes[CURRENT_RUN_AT + 3..CURRENT_RUN_AT + 12].copy_from_slice(&padding);
            assert_eq!(
                decode_bytes(&bytes, &scope),
                Some((zeroed.clone(), notes(true))),
                "corner {corner}, padding {padding:?}"
            );
        }
        for at in CURRENT_RUN_AT + 3..CURRENT_RUN_AT + 12 {
            let mut bytes = bytes.clone();
            bytes[at] = 0x30;
            assert_eq!(
                decode_bytes(&bytes, &scope),
                Some((zeroed.clone(), notes(true))),
                "byte {at}"
            );
        }
    }
}

#[test]
fn a_clear_flag_of_the_current_run_reads_the_same_list_and_is_noted() {
    let (bytes, scope) = stream(&Fixture::default());
    let (set_flag, _) = decode_bytes(&bytes, &scope).unwrap();
    let mut clear = bytes.clone();
    clear[CURRENT_RUN_AT + 2] = 0;
    assert_eq!(
        decode_bytes(&clear, &scope),
        Some((
            set_flag.clone(),
            FilletSetNotes {
                padding_assumed: false,
                run_flag_clear: true,
            }
        ))
    );
    clear[CURRENT_RUN_AT + 11] = 0x30;
    assert_eq!(
        decode_bytes(&clear, &scope),
        Some((
            set_flag,
            FilletSetNotes {
                padding_assumed: true,
                run_flag_clear: true,
            }
        ))
    );
}

#[test]
fn a_padded_current_flag_run_keeps_each_refusal_of_the_prefix() {
    let (mut bytes, scope) = stream(&Fixture::default());
    bytes[CURRENT_RUN_AT + 4..CURRENT_RUN_AT + 12]
        .copy_from_slice(&[b'n', 0, b'o', 0, b't', 0, b'e', 0]);
    assert!(decode_bytes(&bytes, &scope).is_some());
    for (at, value) in [
        // The corner byte, the zero byte, and the flag.
        (CURRENT_RUN_AT, 2),
        (CURRENT_RUN_AT + 1, 1),
        (CURRENT_RUN_AT + 2, 2),
        // The group count and the presence byte of the group reference.
        (CURRENT_RUN_AT + 12, 2),
        (CURRENT_RUN_AT + 16, 0),
        // The code-unit count of the entity GUID.
        (CURRENT_RUN_AT + 27, 35),
    ] {
        let mut broken = bytes.clone();
        broken[at] = value;
        assert!(
            decode_bytes(&broken, &scope).is_none(),
            "byte {at} = {value}"
        );
    }
}

#[test]
fn law_owner_of_another_source_kind_rejects_the_set() {
    assert!(decode(&Fixture::default(), "ChordLen").is_none());
    let chordal = Fixture {
        set_form: Form::Chordal,
        ..Fixture::default()
    };
    assert!(decode(&chordal, "Radius").is_none());
}

#[test]
fn set_group_must_match_prefix_group_and_scope_reference() {
    let mismatched = Fixture {
        set_group: GROUP + 1,
        ..Fixture::default()
    };
    assert!(decode(&mismatched, "Radius").is_none());
    let unreferenced = Fixture {
        prefix_group: GROUP + 1,
        set_group: GROUP + 1,
        ..Fixture::default()
    };
    assert!(decode(&unreferenced, "Radius").is_none());
}

/// The default stream with byte `offset` of its set record set to 1 yields
/// no set list.
#[track_caller]
fn assert_set_byte_rejects_the_set(offset: usize) {
    let (mut bytes, scope) = stream(&Fixture::default());
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    bytes[set_start + offset] = 1;
    let (law_parameter, law_owner) = owned(LAW_OWNER, "Radius");
    let (tangency_parameter, tangency_owner) = owned(TANGENCY_OWNER, "TangencyWeight");
    assert!(fillet_set_list(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &[law_parameter, tangency_parameter],
        &[law_owner, tangency_owner],
    )
    .is_none());
}

#[test]
fn nonzero_unnamed_set_byte_rejects_the_set() {
    assert_set_byte_rejects_the_set(50);
}

#[test]
fn empty_or_unpaired_prefix_lists_reject_the_set_list() {
    let empty = Fixture {
        set_count: 0,
        group_count: 0,
        ..Fixture::default()
    };
    assert!(decode(&empty, "Radius").is_none());
    let unpaired = Fixture {
        group_count: 2,
        ..Fixture::default()
    };
    assert!(decode(&unpaired, "Radius").is_none());
}

fn group() -> crate::records::topology::construction::DesignConstructionOperandGroup {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:group#{GROUP}"),
        "scope_record_index": SCOPE,
        "scope_reference_ordinal": 0,
        "record_index": GROUP,
        "byte_offset": 1000,
        "class_tag": "343",
        "members": [],
        "member_offsets": [],
        "frame": {
            "member_count_offset": 1021,
            "opaque_index": 1,
            "opaque_index_offset": 1072,
            "opaque_scalar": 0.0,
            "opaque_scalar_offset": 1076,
            "variant": false
        },
        "role": crate::records::topology::extrude_selection::DesignOperandRole::ROLE_0X10.raw(),
        "role_offset": 1054,
        "paired_class_tag": "259",
        "paired_byte_offset": 1125
    }))
    .unwrap()
}

fn radius_group(radius_parameter_record_index: u32) -> DesignFilletRadiusGroup {
    DesignFilletRadiusGroup {
        id: format!("{STREAM}:design-fillet-radius-group#{GROUP}"),
        scope_record_index: SCOPE,
        group_ordinal: 0,
        group_record_index: GROUP,
        edge_operand_record_indices: Vec::new(),
        law: DesignFilletRadiusLaw::Constant {
            radius_parameter_record_index,
        },
        tangency_weight_parameter_record_index: Some(TANGENCY_OWNER - 1),
    }
}

/// The scope of the set list, `radius_group` and the scopes in conflict after
/// the sets settle against `radius_group`.
fn settled(
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    radius_group: Option<DesignFilletRadiusGroup>,
) -> (
    DesignParameterScope,
    Option<DesignFilletRadiusGroup>,
    Vec<String>,
) {
    let (bytes, mut scope) = stream(&Fixture::default());
    let (law_parameter, law_owner) = owned(LAW_OWNER, "Radius");
    let (tangency_parameter, tangency_owner) = owned(TANGENCY_OWNER, "TangencyWeight");
    let owners = [law_owner, tangency_owner];
    let list = fillet_set_list(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &[law_parameter, tangency_parameter],
        &owners,
    );
    assert!(list.is_some());
    if let crate::records::feature::scope::DesignScopePayloadMut::Fillet(slot) = scope.payload_mut()
    {
        slot.sets = list;
    }
    settle(scope, groups, radius_group, &owners)
}

fn settle(
    scope: DesignParameterScope,
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    radius_group: Option<DesignFilletRadiusGroup>,
    owners: &[crate::records::parameters::DesignParameterOwner],
) -> (
    DesignParameterScope,
    Option<DesignFilletRadiusGroup>,
    Vec<String>,
) {
    let mut scopes = vec![scope];
    let mut radius_groups = radius_group.into_iter().collect::<Vec<_>>();
    let conflicts = settle_fillet_sets(
        &mut scopes,
        &decoded_group_keys(groups),
        &mut radius_groups,
        owners,
    );
    (scopes.remove(0), radius_groups.pop(), conflicts)
}

#[test]
fn a_set_list_that_agrees_with_its_radius_group_is_kept() {
    let assigned = radius_group(LAW_OWNER - 1);
    let (scope, group_after, conflicts) = settled(&[group()], Some(assigned.clone()));
    assert!(scope.fillet_sets().is_some());
    assert!(!scope.payload().is_uninterpreted());
    assert_eq!(group_after, Some(assigned));
    assert!(conflicts.is_empty());
    let (ungrouped_radius, _, conflicts) = settled(&[group()], None);
    assert!(ungrouped_radius.fillet_sets().is_some());
    assert!(conflicts.is_empty());
}

/// The radius-law and `TangencyWeight` parameters of a set apply to its edge
/// group, whatever the order of the owners gives.
#[test]
fn a_radius_group_that_differs_from_its_set_takes_the_parameters_of_the_set() {
    let mut chordal = radius_group(LAW_OWNER - 1);
    chordal.law = DesignFilletRadiusLaw::Chordal {
        chord_length_parameter_record_index: LAW_OWNER - 1,
    };
    let mut other_tangency = radius_group(LAW_OWNER - 1);
    other_tangency.tangency_weight_parameter_record_index = Some(LAW_OWNER - 1);
    let mut no_tangency = radius_group(LAW_OWNER - 1);
    no_tangency.tangency_weight_parameter_record_index = None;
    for differing in [
        radius_group(TANGENCY_OWNER - 1),
        chordal,
        other_tangency,
        no_tangency,
    ] {
        let (scope, group_after, conflicts) = settled(&[group()], Some(differing));
        assert!(scope.fillet_sets().is_some());
        assert_eq!(group_after, Some(radius_group(LAW_OWNER - 1)));
        assert_eq!(conflicts, [scope.id.clone()]);
        let loss = fillet_set_conflict_loss(&conflicts).unwrap();
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureFilletSetConflict.kind()
        );
    }
}

/// A set names its edge group alone, and its face group uses the radius and
/// the weight of the set too.
#[test]
fn the_face_group_of_a_set_follows_the_edge_group() {
    const WEIGHTS: [u32; 2] = [310, 320];
    const RADII: [u32; 2] = [315, 325];
    let set = |ordinal: u32, owners: usize| {
        cadmpeg_core::json!({
            "record_index": SET + ordinal,
            "byte_offset": 100 * ordinal,
            "frame_length": crate::layout::fillet_set_compact_constant::LEN,
            "group_record_index": GROUP + 2 * ordinal,
            "law": {"kind": "constant", "radius_owner_record_index": RADII[owners]},
            "tangency_weight_owner_record_index": WEIGHTS[owners],
            "tangent_chain": false
        })
    };
    let (_, mut scope) = stream(&Fixture::default());
    if let crate::records::feature::scope::DesignScopePayloadMut::Fillet(slot) = scope.payload_mut()
    {
        slot.sets = Some(
            json::from_value(cadmpeg_core::json!({
                "form": "compact",
                "rolling_ball_corner": true,
                "sets": [set(0, 1), set(1, 0)]
            }))
            .unwrap(),
        );
    }
    // The edge group and the face group of each set, in reference order.
    let assigned = |ordinal: u32, owners: usize| DesignFilletRadiusGroup {
        id: format!("{STREAM}:design-fillet-radius-group#{}", GROUP + ordinal),
        group_ordinal: ordinal,
        group_record_index: GROUP + ordinal,
        tangency_weight_parameter_record_index: Some(WEIGHTS[owners] - 1),
        ..radius_group(RADII[owners] - 1)
    };
    let mut radius_groups = [
        assigned(0, 0),
        assigned(1, 0),
        assigned(2, 1),
        assigned(3, 1),
    ];
    let owners = [
        owned(WEIGHTS[0], "TangencyWeight").1,
        owned(WEIGHTS[1], "TangencyWeight").1,
        owned(RADII[0], "Radius").1,
        owned(RADII[1], "Radius").1,
    ];
    let edge_groups = [0, 2].map(|ordinal| (STREAM.to_owned(), SCOPE, GROUP + ordinal));
    let mut scopes = vec![scope];
    let conflicts = settle_fillet_sets(
        &mut scopes,
        &edge_groups.into_iter().collect(),
        &mut radius_groups,
        &owners,
    );
    assert_eq!(conflicts, [scopes[0].id.clone()]);
    assert!(scopes[0].fillet_sets().is_some());
    assert_eq!(
        radius_groups,
        [
            assigned(0, 1),
            assigned(1, 1),
            assigned(2, 0),
            assigned(3, 0),
        ]
    );
}

/// A short constant set names no weight, and the weights of its scope pair
/// with the groups by order.
#[test]
fn a_set_that_names_no_weight_keeps_the_weight_of_its_radius_group() {
    let (_, mut scope) = stream(&Fixture::default());
    if let crate::records::feature::scope::DesignScopePayloadMut::Fillet(slot) = scope.payload_mut()
    {
        slot.sets = Some(
            json::from_value(cadmpeg_core::json!({
                "form": "compact",
                "rolling_ball_corner": true,
                "sets": [{
                    "record_index": SET,
                    "byte_offset": 0,
                    "frame_length": crate::layout::fillet_set_short_constant::LEN,
                    "group_record_index": GROUP,
                    "law": {"kind": "constant", "radius_owner_record_index": LAW_OWNER}
                }]
            }))
            .unwrap(),
        );
    }
    let owners = [
        owned(LAW_OWNER, "Radius").1,
        owned(TANGENCY_OWNER, "TangencyWeight").1,
    ];
    let assigned = radius_group(LAW_OWNER - 1);
    let (scope, group_after, conflicts) =
        settle(scope, &[group()], Some(assigned.clone()), &owners);
    assert!(scope.fillet_sets().is_some());
    assert_eq!(group_after, Some(assigned));
    assert!(conflicts.is_empty());
}

#[test]
fn an_ungrouped_set_list_is_dropped_without_a_conflict() {
    let (scope, _, conflicts) = settled(&[], None);
    assert!(scope.fillet_sets().is_none());
    assert!(scope.payload().is_uninterpreted());
    assert!(conflicts.is_empty());
    assert!(fillet_set_conflict_loss(&conflicts).is_none());
}

#[test]
fn each_unadmitted_byte_rejects_the_set_list() {
    let (bytes, scope) = stream(&Fixture::default());
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    let cases = [
        (15, 1),
        (20, 2),
        (21, 9),
        (36, 1),
        (41, 1),
        (42, 2),
        (67, 35),
        (set_start + 23, 0),
        (set_start + 26, 2),
        (set_start + 97 + 4, b'x'),
    ];
    for (at, value) in cases {
        let mut bytes = bytes.clone();
        bytes[at] = value;
        let (law_parameter, law_owner) = owned(LAW_OWNER, "Radius");
        let (tangency_parameter, tangency_owner) = owned(TANGENCY_OWNER, "TangencyWeight");
        assert!(
            fillet_set_list(
                &bytes,
                &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
                &scope,
                &[law_parameter, tangency_parameter],
                &[law_owner, tangency_owner],
            )
            .is_none(),
            "byte {at} = {value}"
        );
    }
}

#[test]
fn a_tangency_owner_of_another_kind_or_without_back_reference_rejects_the_set() {
    let (bytes, scope) = stream(&Fixture::default());
    let offsets = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let (law_parameter, law_owner) = owned(LAW_OWNER, "Radius");
    let (wrong_kind, wrong_kind_owner) = owned(TANGENCY_OWNER, "Radius");
    assert!(fillet_set_list(
        &bytes,
        &offsets,
        &scope,
        &[law_parameter.clone(), wrong_kind],
        &[law_owner.clone(), wrong_kind_owner],
    )
    .is_none());
    let (_, tangency_owner) = owned(TANGENCY_OWNER, "TangencyWeight");
    let (unlinked, _) = owned(TANGENCY_OWNER + 10, "TangencyWeight");
    assert!(fillet_set_list(
        &bytes,
        &offsets,
        &scope,
        &[law_parameter.clone(), unlinked],
        &[law_owner.clone(), tangency_owner.clone()],
    )
    .is_none());
    assert!(fillet_set_list(
        &bytes,
        &offsets,
        &scope,
        &[law_parameter],
        &[law_owner, tangency_owner.clone(), tangency_owner],
    )
    .is_none());
}

#[test]
fn a_set_ordinal_other_than_its_position_rejects_the_set() {
    assert_set_byte_rejects_the_set(78);
}

#[test]
fn rolling_ball_corner_and_curvature_continuity_read_from_their_bytes() {
    let (mut bytes, scope) = stream(&Fixture::default());
    let set_start =
        crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
    bytes[40] = 0;
    bytes[set_start + 25] = 1;
    let (law_parameter, law_owner) = owned(LAW_OWNER, "Radius");
    let (tangency_parameter, tangency_owner) = owned(TANGENCY_OWNER, "TangencyWeight");
    let parameters = [law_parameter, tangency_parameter];
    let owners = [law_owner, tangency_owner];
    let list = fillet_set_list(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &parameters,
        &owners,
    )
    .unwrap();
    assert!(!list.rolling_ball_corner);
    assert_eq!(list.sets[0].curvature_continuity, Some(true));
    for (at, value) in [(40, 2), (set_start + 25, 2)] {
        let mut bytes = bytes.clone();
        bytes[at] = value;
        assert!(fillet_set_list(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            &parameters,
            &owners,
        )
        .is_none());
    }
    let chordal = Fixture {
        set_form: Form::Chordal,
        ..Fixture::default()
    };
    assert_eq!(
        decode(&chordal, "ChordLen").unwrap().sets[0].curvature_continuity,
        Some(false)
    );
}

#[test]
fn byte_25_is_curvature_continuity_in_the_current_form_only() {
    for (fixture, law_kind, curvature) in [
        (
            Fixture {
                set_form: Form::Chordal,
                ..Fixture::default()
            },
            "ChordLen",
            Some(Some(true)),
        ),
        (
            Fixture {
                prologue_one: true,
                compact_run: true,
                set_form: Form::Compact,
                ..Fixture::default()
            },
            "Radius",
            None,
        ),
    ] {
        let (mut bytes, scope) = stream(&fixture);
        let set_start =
            crate::design::test_support::indexed_record_offsets_for_test(&bytes).offsets(SET)[0];
        bytes[set_start + 25] = 1;
        assert_eq!(
            decode_bytes_as(&bytes, &scope, law_kind)
                .map(|(list, _)| list.sets[0].curvature_continuity),
            curvature
        );
    }
}

#[test]
fn set_ordinals_form_a_permutation_of_the_list_positions() {
    use super::super::fillet_set::ordinals_are_a_permutation;
    assert!(ordinals_are_a_permutation(&[0]));
    assert!(ordinals_are_a_permutation(&[2, 0, 1]));
    assert!(!ordinals_are_a_permutation(&[]));
    assert!(!ordinals_are_a_permutation(&[0, 0]));
    assert!(!ordinals_are_a_permutation(&[1]));
    assert!(!ordinals_are_a_permutation(&[0, 2]));
}

#[test]
fn asymmetric_fillet_set_requires_two_offset_owners_and_the_prefix_word() {
    use crate::layout::fillet_set_asymmetric as layout;

    let (mut bytes, scope) = stream(&Fixture::default());
    let set_at = usize::try_from(scope.frame_length()).unwrap() + header(b"257", SCOPE).len();
    let prefix_word_at = header(b"336", SCOPE).len() + 10 + size_of::<u32>() + reference(SET).len();
    bytes[prefix_word_at] = 1;
    let mut frame = header(b"350", SET);
    frame.resize(layout::LEN, 0);
    frame[layout::FORM_MARKER] = layout::FORM_MARKER_VALUE;
    for (at, value) in [
        (layout::COMPATIBILITY_WORD, layout::COMPATIBILITY_WORD_VALUE),
        (layout::FIRST_CONTROL_WORD, layout::FIRST_CONTROL_WORD_VALUE),
        (
            layout::SECOND_CONTROL_WORD,
            layout::SECOND_CONTROL_WORD_VALUE,
        ),
    ] {
        frame[at..at + size_of::<u32>()].copy_from_slice(&value.to_le_bytes());
    }
    for (at, target) in [
        (layout::EDGE_GROUP_REFERENCE, GROUP),
        (layout::OFFSET_ONE_OWNER_REFERENCE, LAW_OWNER),
        (layout::OFFSET_TWO_OWNER_REFERENCE, TANGENCY_OWNER),
    ] {
        let marked = reference(target);
        frame[at..at + marked.len()].copy_from_slice(&marked);
    }
    bytes[set_at..set_at + frame.len()].copy_from_slice(&frame);
    let (first, first_owner) = owned(LAW_OWNER, "EdgeOffset1");
    let (second, second_owner) = owned(TANGENCY_OWNER, "EdgeOffset2");
    let parameters = [first, second];
    let owners = [first_owner, second_owner];
    let read = |stream: &[u8], owners: &[DesignParameterOwner]| {
        fillet_set_list(
            stream,
            &crate::design::test_support::indexed_record_offsets_for_test(stream),
            &scope,
            &parameters,
            owners,
        )
    };
    let set = read(&bytes, &owners).unwrap().sets.remove(0);
    assert_eq!(
        set.law,
        DesignFilletSetLaw::Asymmetric {
            offset_one_owner_record_index: LAW_OWNER,
            offset_two_owner_record_index: TANGENCY_OWNER,
            reversed: false,
        }
    );
    assert_eq!(set.tangency_weight_owner_record_index, None);
    assert_eq!(set.tangent_chain, None);
    assert!(read(&bytes, &owners[..1]).is_none());
    assert!(read(&bytes[..set_at + frame.len()], &owners).is_none());
    bytes[prefix_word_at] = 0;
    assert!(read(&bytes, &owners).is_none());
}

const WEIGHT: u32 = 320;

/// The source kind of the parameter of each owner.
type OwnerKinds<'a> = &'a [(u32, &'a str)];

/// A set frame of the current form: the six flags, the nullable chord,
/// offset and radius owners, and the owner runs of a variable law.
#[derive(Clone, Copy)]
struct Current<'a> {
    flags: [u8; 6],
    chord: Option<u32>,
    offsets: [Option<u32>; 2],
    positions: &'a [u32],
    radii: &'a [u32],
    radius: Option<u32>,
}

impl Current<'_> {
    const EMPTY: Self = Self {
        flags: [0; 6],
        chord: None,
        offsets: [None; 2],
        positions: &[],
        radii: &[],
        radius: None,
    };

    fn frame(&self) -> Vec<u8> {
        let nullable = |target: Option<u32>| target.map_or_else(|| vec![0], reference);
        let run = |targets: &[u32]| {
            let mut bytes = u32::try_from(targets.len()).unwrap().to_le_bytes().to_vec();
            for target in targets {
                bytes.extend(reference(*target));
            }
            bytes
        };
        let mut frame = header(b"350", SET);
        frame.extend([0; 10]);
        frame.extend(self.flags);
        frame.push(0);
        frame.extend(nullable(self.chord));
        frame.extend(reference(GROUP));
        frame.push(0);
        frame.extend(self.offsets.into_iter().flat_map(nullable));
        frame.extend([0; 4]);
        frame.extend(run(self.positions));
        frame.extend([0; 4]);
        frame.extend(run(self.radii));
        frame.extend([0; 4]);
        frame.extend(nullable(self.radius));
        frame.extend([0; 8]);
        frame.extend(reference(WEIGHT));
        frame.extend([0; 4]);
        frame
    }

    /// The set that the frame gives in a list of one set, with `kinds` the
    /// source kind of the parameter of each owner.
    fn read(
        &self,
        kinds: OwnerKinds<'_>,
    ) -> Option<crate::records::feature::fillet_set::DesignFilletSet> {
        let (mut bytes, scope) = stream(&Fixture::default());
        let set_at = usize::try_from(scope.frame_length()).unwrap() + header(b"257", SCOPE).len();
        bytes.truncate(set_at);
        bytes.extend(self.frame());
        bytes.extend(header(b"343", GROUP));
        let (parameters, owners): (Vec<_>, Vec<_>) = kinds
            .iter()
            .copied()
            .chain([(WEIGHT, "TangencyWeight")])
            .map(|(index, kind)| owned(index, kind))
            .unzip();
        fillet_set_list(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            &parameters,
            &owners,
        )
        .map(|mut list| list.sets.remove(0))
    }
}

#[test]
fn a_two_offset_set_reads_its_offsets_and_flags() {
    let kinds = [(300, "EdgeOffset1"), (303, "EdgeOffset2")];
    let offsets = [Some(300), Some(303)];
    for [reversal, curvature, chain] in [[0, 0, 1], [1, 0, 0], [0, 1, 1], [1, 1, 1]] {
        let mut set = Current {
            flags: [1, 0, 0, reversal, curvature, chain],
            offsets,
            ..Current::EMPTY
        }
        .read(&kinds)
        .unwrap();
        assert_eq!(set.frame_length, 107);
        assert_eq!(
            set.law,
            DesignFilletSetLaw::Asymmetric {
                offset_one_owner_record_index: 300,
                offset_two_owner_record_index: 303,
                reversed: reversal == 1,
            }
        );
        assert_eq!(set.tangency_weight_owner_record_index, Some(WEIGHT));
        assert_eq!(set.curvature_continuity, Some(curvature == 1));
        assert_eq!(set.tangent_chain, Some(chain == 1));
        assert!(set.options_match_law());
        set.tangent_chain = None;
        assert!(!set.options_match_law());
    }
    for flags in [
        [1, 0, 0, 2, 0, 1],
        [1, 0, 0, 0, 2, 1],
        [1, 0, 0, 0, 0, 2],
        [1, 0, 1, 0, 0, 1],
        [0, 0, 0, 0, 0, 1],
    ] {
        let set = Current {
            flags,
            offsets,
            ..Current::EMPTY
        }
        .read(&kinds);
        assert_eq!(set, None, "{flags:?}");
    }
}

#[test]
fn each_law_refuses_the_flags_and_the_members_of_another_law() {
    const POSITION: u32 = 306;
    let laws: [(&str, Current<'_>, OwnerKinds<'_>); 4] = [
        (
            "constant",
            Current {
                flags: [0, 0, 1, 0, 0, 1],
                radius: Some(300),
                ..Current::EMPTY
            },
            &[(300, "Radius")],
        ),
        (
            "chordal",
            Current {
                flags: [0, 1, 0, 0, 0, 1],
                chord: Some(300),
                ..Current::EMPTY
            },
            &[(300, "ChordLen")],
        ),
        (
            "two offsets",
            Current {
                flags: [1, 0, 0, 0, 0, 1],
                offsets: [Some(300), Some(303)],
                ..Current::EMPTY
            },
            &[(300, "EdgeOffset1"), (303, "EdgeOffset2")],
        ),
        (
            "variable",
            Current {
                flags: [0, 0, 0, 0, 0, 1],
                radii: &[300, 303],
                ..Current::EMPTY
            },
            &[(300, "StartRadius"), (303, "EndRadius")],
        ),
    ];
    for (name, law, kinds) in laws {
        assert!(law.read(kinds).is_some(), "{name}");
        for at in 0..3 {
            let mut flags = law.flags;
            flags[at] ^= 1;
            let other = Current { flags, ..law };
            assert_eq!(other.read(kinds), None, "{name}: flag {at}");
        }
        for at in 0..6 {
            let mut flags = law.flags;
            flags[at] = 2;
            let other = Current { flags, ..law };
            assert_eq!(other.read(kinds), None, "{name}: flag {at} = 2");
        }
        let mut flags = law.flags;
        flags[3] = 1;
        let reversed = Current { flags, ..law };
        assert_eq!(
            reversed.read(kinds).is_some(),
            name == "two offsets",
            "{name}: offset reversal"
        );
        let positioned = Current {
            positions: &[POSITION],
            ..law
        };
        let kinds = [kinds, &[(POSITION, "MidParams")]].concat();
        assert_eq!(positioned.read(&kinds), None, "{name}: a position");
        for (member, other) in [
            (
                "chord",
                Current {
                    chord: law.chord.xor(Some(300)),
                    ..law
                },
            ),
            (
                "offset",
                Current {
                    offsets: [law.offsets[0].xor(Some(300)), law.offsets[1]],
                    ..law
                },
            ),
            (
                "radius",
                Current {
                    radius: law.radius.xor(Some(300)),
                    ..law
                },
            ),
        ] {
            assert_eq!(other.read(&kinds), None, "{name}: {member}");
        }
    }
}

#[test]
fn a_variable_set_pairs_any_number_of_midpoints() {
    use crate::records::feature::fillet_set::DesignFilletMidpointOwners;

    let kinds = [
        (300, "StartRadius"),
        (303, "EndRadius"),
        (306, "MidRadius"),
        (309, "MidRadius"),
        (312, "MidParams"),
        (315, "MidParams"),
    ];
    let set = |positions: &[u32], radii: &[u32]| {
        Current {
            flags: [0, 0, 0, 0, 0, 1],
            positions,
            radii,
            ..Current::EMPTY
        }
        .read(&kinds)
    };
    for midpoints in 0..=2 {
        let set = set(
            &[312, 315][..midpoints],
            &[300, 303, 306, 309][..2 + midpoints],
        )
        .unwrap();
        assert_eq!(
            set.frame_length,
            109 + 22 * u64::try_from(midpoints).unwrap()
        );
        let middle = [(306, 312), (309, 315)][..midpoints]
            .iter()
            .map(|(radius, position)| DesignFilletMidpointOwners {
                radius_owner_record_index: *radius,
                position_owner_record_index: *position,
            })
            .collect();
        assert_eq!(
            set.law,
            DesignFilletSetLaw::Variable {
                start_radius_owner_record_index: 300,
                end_radius_owner_record_index: 303,
                middle,
            }
        );
        assert_eq!(set.tangent_chain, Some(true));
    }
    assert_eq!(set(&[312], &[300, 303]), None);
    assert_eq!(set(&[], &[300]), None);
    assert_eq!(set(&[312, 312], &[300, 303, 306, 309]), None);
}
