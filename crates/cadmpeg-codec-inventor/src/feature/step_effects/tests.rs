// SPDX-License-Identifier: Apache-2.0
use crate::test_support::records::entity_head;
use std::collections::HashSet;

use cadmpeg_asm::history::EntityChange;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_asm::test_support::sab::record;

use super::{decide_record_level, decide_with_reach, StepChange, StepEffect};

fn attrib(name: &str) -> Record {
    let mut tokens = entity_head(1);
    tokens.push(Token::Long(38));
    record(0, name, tokens)
}

fn body(key: i64, attrib_ref: i64) -> Record {
    record(
        0,
        "body",
        vec![
            Token::Ref(attrib_ref),
            Token::Long(key),
            Token::Long(0),
            Token::Ref(-1),
        ],
    )
}

fn face(attrib_ref: i64, surface: i64) -> Record {
    record(
        0,
        "face",
        vec![
            Token::Ref(attrib_ref),
            Token::Long(0),
            Token::Long(0),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(surface),
        ],
    )
}

fn insert(slot: i64, after: Option<&Record>) -> StepChange<'_> {
    StepChange {
        change: EntityChange::Insert { new: slot },
        slot,
        before: None,
        after,
    }
}

fn delete(slot: i64, before: Option<&Record>) -> StepChange<'_> {
    StepChange {
        change: EntityChange::Delete { old: slot },
        slot,
        before,
        after: None,
    }
}

fn update<'a>(slot: i64, before: Option<&'a Record>, after: Option<&'a Record>) -> StepChange<'a> {
    StepChange {
        change: EntityChange::Update {
            old: slot,
            new: slot,
        },
        slot,
        before,
        after,
    }
}

fn keys(keys: &[i64]) -> HashSet<i64> {
    keys.iter().copied().collect()
}

fn slots(slots: &[i64]) -> HashSet<i64> {
    slots.iter().copied().collect()
}

#[test]
fn attribute_only_step_classes_attributes_only() {
    let tag = attrib("NMx_Generated_Brep_tag-NMx_Brep_tag-NamingMatching-attrib");
    let face_before = face(-1, 40);
    let face_after = face(77, 40);
    let steps = vec![
        insert(90, Some(&tag)),
        update(12, Some(&face_before), Some(&face_after)),
    ];
    assert_eq!(
        decide_record_level(&steps, &keys(&[1])),
        Some(StepEffect::AttributesOnly)
    );
}

#[test]
fn a_changed_attribute_value_classes_attributes_only() {
    let name = "NMx_Generated_Brep_tag-NMx_Brep_tag-NamingMatching-attrib";
    let (before, mut after) = (attrib(name), attrib(name));
    after.tokens = [&before.tokens[..], &[Token::Long(39)]].concat().into();
    let steps = vec![update(90, Some(&before), Some(&after))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[1])),
        Some(StepEffect::AttributesOnly)
    );
    assert_eq!(
        decide_record_level(&[update(90, Some(&before), None)], &keys(&[1])),
        None
    );
}

#[test]
fn step_touching_geometry_is_not_attribute_only() {
    let tag = attrib("NMx_Generated_Brep_tag-NMx_Brep_tag-NamingMatching-attrib");
    let plane_before = record(0, "plane", vec![Token::Ref(-1), Token::Long(0)]);
    let plane_after = record(0, "plane", vec![Token::Ref(-1), Token::Long(1)]);
    let steps = vec![
        insert(90, Some(&tag)),
        update(40, Some(&plane_before), Some(&plane_after)),
    ];
    assert_eq!(decide_record_level(&steps, &keys(&[1])), None);
}

#[test]
fn body_insert_with_part_solid_key_makes_a_part_solid() {
    let made = body(7, -1);
    let steps = vec![insert(3, Some(&made))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::MakesOrRemovesPartSolid)
    );
    // The same body record with a key no part-solid link states is not a
    // part solid.
    assert_eq!(decide_record_level(&steps, &keys(&[8])), None);
}

#[test]
fn body_delete_with_part_solid_key_removes_a_part_solid() {
    let removed = body(7, -1);
    let steps = vec![delete(3, Some(&removed))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::MakesOrRemovesPartSolid)
    );
}

#[test]
fn body_update_is_neither_made_nor_removed() {
    // An update that changes a payload field is not attribute-only, and the
    // body check looks at insertions and deletions alone.
    let before = body(7, -1);
    let after = body(8, -1);
    let steps = vec![update(3, Some(&before), Some(&after))];
    assert_eq!(decide_record_level(&steps, &keys(&[7, 8])), None);
}

#[test]
fn body_update_of_the_attribute_reference_alone_is_attribute_only() {
    let before = body(7, -1);
    let after = body(7, 3);
    let steps = vec![update(3, Some(&before), Some(&after))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::AttributesOnly)
    );
}

#[test]
fn empty_step_has_no_record_level_class() {
    assert_eq!(decide_record_level(&[], &keys(&[7])), None);
}

#[test]
fn step_outside_the_part_solid_reach_touches_no_part_solid() {
    let tag = attrib("NMx_Matched_Entity-NamingMatching-attrib");
    let steps = vec![insert(90, Some(&tag)), delete(91, Some(&tag))];
    let effect = decide_with_reach(&steps, &slots(&[1, 2, 3]), &slots(&[1, 2, 3]));
    assert_eq!(effect, StepEffect::NoPartSolidTouched);
}

#[test]
fn inserted_record_inside_the_reach_changes_the_solid() {
    let plane = record(0, "plane", vec![Token::Ref(-1), Token::Long(0)]);
    let steps = vec![insert(50, Some(&plane))];
    let effect = decide_with_reach(&steps, &slots(&[50]), &slots(&[1, 2]));
    assert_eq!(effect, StepEffect::ChangesSolid);
}

#[test]
fn deleted_record_inside_the_before_reach_changes_the_solid() {
    let old_face = face(-1, 40);
    let steps = vec![delete(50, Some(&old_face))];
    let effect = decide_with_reach(&steps, &slots(&[1, 2]), &slots(&[50]));
    assert_eq!(effect, StepEffect::ChangesSolid);
}

#[test]
fn update_equal_beyond_the_first_field_does_not_touch_the_solid() {
    let before = face(-1, 40);
    let after = face(77, 40);
    let steps = vec![update(50, Some(&before), Some(&after))];
    let effect = decide_with_reach(&steps, &slots(&[50]), &slots(&[50]));
    assert_eq!(effect, StepEffect::NoPartSolidTouched);
}

#[test]
fn update_changing_payload_inside_the_reach_changes_the_solid() {
    let before = face(-1, 40);
    let after = face(-1, 41);
    let steps = vec![update(50, Some(&before), Some(&after))];
    let effect = decide_with_reach(&steps, &slots(&[50]), &slots(&[50]));
    assert_eq!(effect, StepEffect::ChangesSolid);
}

#[test]
fn a_step_effect_walk_over_its_work_cap_leaves_the_feature_unclassified() {
    use cadmpeg_asm::history::{DeltaStateView, RecordArchiveFrames};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::collections::{BTreeSet, HashMap};

    use crate::feature::history_states::{
        Binding, Chain, Closed, FeatureHistoryState, StateIndex, StateRef,
    };

    // Three states, newest first in stream order, with no changes: the version
    // map stays the identity of the one active slot, a part-solid body.
    let state = |id: i64, previous: Option<i64>, next: Option<i64>| -> DeltaStateView<'static> {
        DeltaStateView {
            state_id: id,
            node_index: id,
            previous_ref: previous,
            next_ref: next,
            changes: Vec::new(),
            records: Vec::new(),
        }
    };
    let chain = Chain {
        views: vec![
            state(30, None, Some(20)),
            state(20, Some(30), Some(10)),
            state(10, Some(20), None),
        ],
        frames: RecordArchiveFrames {
            active: vec![body(7, -1)],
            archived: HashMap::new(),
        },
        archived_ids: Vec::new(),
        active_count: 1,
    };
    let index = StateIndex {
        states: Vec::new(),
        first: HashMap::new(),
        schema_mismatch: BTreeSet::new(),
    };
    let closed = Closed::new(chain, index, None);
    let feature = "inventor:pmdc:feature#segment-1";
    let records = vec![FeatureHistoryState {
        id: "inventor:pmdc:feature-history-state#segment-1".to_owned(),
        feature: feature.to_owned(),
        source_index: 1,
        kind: "inventor:Loft".to_owned(),
        state_after: Some(StateRef {
            ordinal: 2,
            state_id: 30,
        }),
        state_before: Some(1),
        body_key: None,
        result_key: None,
        binding: Binding::Bound,
    }];
    let part_keys = keys(&[7]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");

    // A cap that pays for the reach of the state after the step and for the
    // version map of the state before it, but not for that state's reach.
    let effect = super::classify(&ctx, &closed, &records, &part_keys, 3).expect("classify");
    assert_eq!(effect.get(feature), None);

    // A cap that pays for both reaches classifies the step.
    let effect = super::classify(&ctx, &closed, &records, &part_keys, 64).expect("classify");
    assert_eq!(effect.get(feature), Some(&StepEffect::NoPartSolidTouched));
}
