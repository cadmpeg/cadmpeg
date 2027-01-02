// SPDX-License-Identifier: Apache-2.0
use crate::test_support::records::entity_head;
use std::collections::HashSet;

use cadmpeg_asm::history::EntityChange;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_asm::test_support::sab::record;

use super::{decide_record_level, decide_with_reach, StateReader, StepChange, StepEffect};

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
fn body_insert_with_part_solid_key_makes_a_part_solid() {
    let made = body(7, -1);
    let steps = vec![insert(3, Some(&made))];
    assert_eq!(
        decide_record_level(&steps, &keys(&[7])),
        Some(StepEffect::MakesOrRemovesPartSolid)
    );
    assert_eq!(decide_record_level(&steps, &keys(&[8])), None);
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

    let state = |id: i64,
                 previous: Option<i64>,
                 next: Option<i64>,
                 changes: Vec<EntityChange>|
     -> DeltaStateView<'static> {
        DeltaStateView {
            state_id: id,
            node_index: id,
            previous_ref: previous,
            next_ref: next,
            changes,
            records: Vec::new(),
        }
    };
    let chain = Chain {
        views: vec![
            state(30, None, Some(20), vec![EntityChange::Insert { new: 1 }]),
            state(20, Some(30), Some(10), Vec::new()),
            state(10, Some(20), None, Vec::new()),
        ],
        frames: RecordArchiveFrames {
            active: vec![body(7, -1), face(-1, -1)],
            archived: HashMap::new(),
        },
        archived_ids: Vec::new(),
        active_count: 2,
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

    let effect = super::classify(&ctx, &closed, &records, &part_keys, 2).expect("classify");
    assert_eq!(effect.get(feature), None);
    assert_eq!(closed.take_cut(), [(StateReader::StepEffects, 1)]);

    let effect = super::classify(&ctx, &closed, &records, &part_keys, 64).expect("classify");
    assert_eq!(effect.get(feature), Some(&StepEffect::NoPartSolidTouched));
    assert_eq!(closed.take_cut(), []);
}

#[test]
fn incremental_part_body_tracking_detects_deletes_and_reaches_without_rescan() {
    use cadmpeg_asm::history::{DeltaStateView, RecordArchiveFrames};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::collections::{BTreeSet, HashMap};

    use crate::feature::history_states::{
        Binding, Chain, Closed, FeatureHistoryState, StateIndex, StateRef,
    };

    let mut archived = HashMap::new();
    archived.insert(2, face(-1, -1));

    let state = |id: i64,
                 previous: Option<i64>,
                 next: Option<i64>,
                 changes: Vec<EntityChange>|
     -> DeltaStateView<'static> {
        DeltaStateView {
            state_id: id,
            node_index: id,
            previous_ref: previous,
            next_ref: next,
            changes,
            records: Vec::new(),
        }
    };
    let chain = Chain {
        views: vec![
            // ordinal 2: deletes slot 2 (archived revision 2, referenced by body 7)
            state(30, None, Some(20), vec![EntityChange::Delete { old: 2 }]),
            state(20, Some(30), Some(10), Vec::new()),
            state(10, Some(20), None, Vec::new()),
        ],
        frames: RecordArchiveFrames {
            active: vec![
                // slot 0: body 7 referencing slot 2
                record(
                    0,
                    "body",
                    vec![
                        Token::Ref(-1),
                        Token::Long(7),
                        Token::Long(0),
                        Token::Ref(2),
                    ],
                ),
                // slot 1: unrelated face
                face(-1, -1),
            ],
            archived,
        },
        archived_ids: vec![2],
        active_count: 2,
    };
    let index = StateIndex {
        states: Vec::new(),
        first: HashMap::new(),
        schema_mismatch: BTreeSet::new(),
    };
    let closed = Closed::new(chain, index, None);
    let feature = "inventor:pmdc:feature#segment-delete";
    let records = vec![FeatureHistoryState {
        id: "inventor:pmdc:feature-history-state#segment-delete".to_owned(),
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

    let effect = super::classify(&ctx, &closed, &records, &part_keys, 64).expect("classify");
    assert_eq!(effect.get(feature), Some(&StepEffect::ChangesSolid));
    assert_eq!(closed.take_cut(), []);
}

#[test]
fn part_reach_reuses_across_unrelated_changes_and_invalidates_when_needed() {
    use std::collections::{BTreeMap, HashMap};

    let mut archive = HashMap::new();
    archive.insert(
        0,
        record(
            0,
            "body",
            vec![
                Token::Ref(-1),
                Token::Long(7),
                Token::Long(0),
                Token::Ref(1),
            ],
        ),
    );
    archive.insert(1, face(-1, 2));
    archive.insert(2, face(-1, 99));
    archive.insert(3, face(-1, -1));
    archive.insert(4, face(-1, -1));

    let roots = slots(&[0]);
    let versions = BTreeMap::from([(0, 0), (1, 1), (3, 3)]);
    let mut reach = super::PartReach::new(8);
    reach.rebuild(&roots, &versions, &archive);

    assert!(reach.valid);
    assert_eq!(reach.len, 2);
    assert!(reach.contains(0));
    assert!(reach.contains(1));
    assert!(!reach.contains(3));
    assert!(reach.dangling.contains(&2));

    // Unrelated insert, update, and delete keep the cached reach valid.
    reach.invalidate_for_undo(
        &[
            EntityChange::Insert { new: 3 },
            EntityChange::Update { old: 4, new: 3 },
            EntityChange::Delete { old: 4 },
        ],
        false,
    );
    assert!(reach.valid);

    // Restoring a dangling reference invalidates the cached reach.
    reach.invalidate_for_undo(&[EntityChange::Delete { old: 2 }], false);
    assert!(!reach.valid);

    // Rebuilding with slot 2 present includes slot 2 and clears the dangling ref.
    let versions = BTreeMap::from([(0, 0), (1, 1), (2, 2), (3, 3)]);
    reach.rebuild(&roots, &versions, &archive);
    assert_eq!(reach.len, 3);
    assert!(reach.contains(2));
    assert!(reach.dangling.is_empty());

    // Updating a reachable slot invalidates the cached reach.
    reach.invalidate_for_undo(&[EntityChange::Update { old: 4, new: 1 }], false);
    assert!(!reach.valid);

    // Root membership changes always invalidate the cached reach.
    reach.rebuild(&roots, &versions, &archive);
    reach.invalidate_for_undo(&[], true);
    assert!(!reach.valid);
}
