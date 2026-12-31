// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_histories::ScopeHistories;
use crate::test_support::history::delta_state;
use crate::test_support::history::history_scope;
use crate::test_support::producers::{FeatureRow, Made};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::products::ProductDefinition;
use std::collections::HashMap;

fn body(slot: i64) -> BodyId {
    BodyId::mint(format!("f3d:brep/panel.smbh/brep:entity#{slot}")).unwrap()
}

fn topology(extra_face: bool) -> AsmHistoricalTopology {
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let faces = if extra_face {
        vec![10, 11, 20]
    } else {
        vec![10, 20]
    };
    AsmHistoricalTopology {
        bodies: vec![1, 2].into(),
        regions: vec![3, 4].into(),
        shells: vec![5, 6].into(),
        body_regions: vec![relation(1, vec![3]), relation(2, vec![4])].into(),
        region_shells: vec![relation(3, vec![5]), relation(4, vec![6])].into(),
        shell_faces: vec![
            relation(5, if extra_face { vec![10, 11] } else { vec![10] }),
            relation(6, vec![20]),
        ]
        .into(),
        shell_wire_edges: vec![relation(5, Vec::new()), relation(6, Vec::new())].into(),
        shell_free_vertices: vec![relation(5, Vec::new()), relation(6, Vec::new())].into(),
        face_loops: faces
            .iter()
            .map(|&face| relation(face, Vec::new()))
            .collect(),
        face_surfaces: faces
            .iter()
            .map(|&entity| AsmHistoricalCarrierBinding {
                entity,
                carrier: entity + 100,
            })
            .collect(),
        surfaces: faces.iter().map(|face| face + 100).collect(),
        faces: faces.into(),
        ..Default::default()
    }
}

fn history() -> AsmHistory {
    history_at("panel.smbh", Some(59))
}

fn history_at(source: &str, previous: Option<i64>) -> AsmHistory {
    let history_id = format!("f3d:BREP.{source}:asm-history#0");
    let states = std::iter::once((64, 1, previous.map(|_| 0), true))
        .chain(previous.map(|previous| (previous, 0, None, false)))
        .map(|(state_id, node_index, next_ref, extra)| {
            (
                AsmDeltaState {
                    next_ref,
                    node_index,
                    ..delta_state(
                        format!("f3d:BREP.{source}:asm-delta-state#{state_id}"),
                        &history_id,
                        state_id,
                    )
                },
                Some(topology(extra)),
                Vec::new(),
            )
        })
        .collect();
    crate::test_support::history::history(history_id, 0, None, false, states)
}

fn collect(
    features: &[FeatureRow],
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
    primary_brep: Option<&str>,
) -> BodyHistoryTails {
    let bound = crate::test_support::producers::bind_feature_outputs(
        &mut features.to_vec(),
        scopes,
        &mut histories.to_vec(),
        &[],
        scope_histories,
        primary_brep,
    )
    .unwrap();
    super::collect(
        &changes(features, &bound.placements),
        histories,
        primary_brep,
    )
}

fn changes<'a>(features: &'a [FeatureRow], placements: &[Option<PlacedState>]) -> Vec<Change<'a>> {
    let mut placements = placements.iter();
    features
        .iter()
        .filter_map(|feature| {
            let placement = feature.native_ref.as_ref().and_then(|_| placements.next());
            (feature.suppressed != Some(true)).then(|| Change {
                feature: &feature.id,
                ordinal: feature.ordinal,
                bodies: feature.outputs.as_slice(),
                placement: placement.copied().flatten(),
            })
        })
        .collect()
}

fn scope(current: i64) -> DesignParameterScope {
    history_scope(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::Extrude,
        1,
        Some(current),
        Some(2),
    )
}

fn feature(scope: &DesignParameterScope, slot: i64) -> FeatureRow {
    FeatureRow {
        ordinal: 1,
        suppressed: Some(false),
        outputs: vec![body(slot)],
        ..FeatureRow::new(&format!("test:model:feature#{slot}"), &scope.id)
    }
}

fn definition() -> ProductDefinition {
    json::from_value(cadmpeg_core::json!({
        "id": "test:model:component#panel", "kind": "part", "bodies": [body(1)],
        "bom_properties": {}, "storage": {"kind": "embedded"},
        "occurrences": [], "instance_bodies": []
    }))
    .unwrap()
}

fn changed_after(
    history: &AsmHistory,
    histories: &[AsmHistory],
    previous: i64,
    current: i64,
    body: i64,
    work: &WorkBudget,
) -> bool {
    let mut cache = TouchCache::default();
    changed_after_with_cache(
        history,
        histories,
        (previous, current),
        body,
        work,
        &mut cache,
    )
}

fn changed_after_with_cache(
    history: &AsmHistory,
    histories: &[AsmHistory],
    (previous, current): (i64, i64),
    body: i64,
    work: &WorkBudget,
    cache: &mut TouchCache,
) -> bool {
    let mut states = history.states().iter();
    let current = states.find(|state| state.state_id == current).unwrap();
    let unique_history = histories
        .iter()
        .filter(|item| item.id == history.id)
        .count()
        == 1;
    changed_after_with_store(
        history,
        unique_history,
        (previous, current),
        body,
        work,
        (&mut TouchStore::Local(cache), &mut None),
    )
}

fn changed_bodies_of(
    history: &AsmHistory,
    [before, after]: [&AsmDeltaState; 2],
    bodies: Vec<i64>,
    work: &WorkBudget,
) -> Vec<i64> {
    let [left, right] = [before, after].map(|state| history.topology(state).unwrap());
    changed_bodies(
        history,
        (before, after),
        (&left, &right),
        bodies,
        work,
        &mut Revisions::new(history),
    )
}

#[test]
fn a_feature_at_the_head_state_retains_no_change_when_its_previous_state_is_unlinked() {
    let mut scope = scope(64);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = None;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let bound_history = history_at("panel.smbh", None);
    let binding = crate::test_support::history::settled_histories([(
        scope.id.clone(),
        bound_history.id.clone(),
    )]);
    let conflicting_histories = [
        bound_history.clone(),
        history_at("other.smbh", Some(7)),
        history_at("third.smbh", Some(59)),
    ];
    let found = collect(
        &[feature(&scope, 1)],
        &[scope],
        &conflicting_histories,
        &binding,
        None,
    );
    assert!(found.tails.is_empty());
    assert!(found.unread.is_empty());
}

#[test]
fn a_stored_result_in_another_history_retains_its_unproved_tail() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::BaseFeature,
        1,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(64);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut feature = feature(&scope, 1);
    let across = BodyId::mint("f3d:brep/other.smbh/brep:entity#1").unwrap();
    let results = vec![body(1), across.clone()];
    feature.made = Made::Stored(results.clone());
    feature.outputs.clear();
    let mut histories = [
        history_at("panel.smbh", None),
        history_at("other.smbh", Some(59)),
        history_at("third.smbh", Some(7)),
    ];
    let bindings = crate::test_support::history::settled_histories([(
        scope.id.clone(),
        histories[0].id.clone(),
    )]);
    let mut owner = definition();
    owner.bodies = results.as_slice().to_vec();
    let mut features = vec![feature];
    let bound = crate::test_support::producers::bind_feature_outputs(
        &mut features,
        &[scope],
        &mut histories,
        &[],
        &bindings,
        None,
    )
    .unwrap();
    assert_eq!(features[0].outputs.as_slice(), results.as_slice());
    assert!(bound.losses.is_empty());
    let found = super::collect(&changes(&features, &bound.placements), &histories, None);
    let losses = losses(&found, &[owner]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureBodyHistoryIncomplete.kind()
    );
    assert!(losses[0].message.contains(across.as_str()));
    assert!(losses[0].message.contains("from an unread state to 64"));
}

#[test]
fn a_repeated_state_id_does_not_place_the_feature_at_the_history_head() {
    let mut scope = scope(64);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = None;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut history = history();
    history.states_mut()[1].state_id = 64;
    history.states_mut()[0]
        .transition
        .as_mut()
        .unwrap()
        .previous_state_id = Some(64);
    let features = [feature(&scope, 1)];
    let found = collect(&features, &[scope], &[history], &Default::default(), None);
    let losses = losses(&found, &[definition()]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureBodyHistoryIncomplete.kind()
    );
    assert!(losses[0]
        .message
        .contains("from an ambiguous occurrence of state 64 to 64"));
}

fn three_state_history(middle_changes: bool) -> AsmHistory {
    let history_id = "f3d:BREP.panel.smbh:asm-history#0".to_owned();
    let states = [
        (64, 2, Some(1), true),
        (61, 1, Some(0), middle_changes),
        (59, 0, None, false),
    ]
    .into_iter()
    .map(|(state_id, node_index, next_ref, extra)| {
        (
            AsmDeltaState {
                next_ref,
                node_index,
                ..delta_state(
                    format!("f3d:BREP.panel.smbh:asm-delta-state#{state_id}"),
                    &history_id,
                    state_id,
                )
            },
            Some(topology(extra)),
            Vec::new(),
        )
    })
    .collect();
    crate::test_support::history::history(history_id, 0, None, false, states)
}

#[test]
fn a_change_between_two_features_of_a_body_is_retained_though_the_final_state_is_placed() {
    for (middle_changes, feature_count) in [(true, 1), (false, 0)] {
        let old = scope(59);
        let mut new = scope(64);
        new.id.push_str("-last");
        let first = feature(&old, 1);
        let mut last = feature(&new, 1);
        last.id = FeatureId::mint("test:model:feature#last").unwrap();
        last.ordinal = 2;
        let features = vec![first.clone(), last];
        let found = collect(
            &features,
            &[old, new],
            &[three_state_history(middle_changes)],
            &Default::default(),
            None,
        );
        let losses = losses(&found, &[definition()]);
        assert_eq!(found.tails.len(), feature_count);
        assert_eq!(losses.len(), usize::from(middle_changes));
        if middle_changes {
            assert_eq!(
                losses[0].code,
                F3dLossCode::FeatureBodyHistoryIncomplete.kind()
            );
            assert!(losses[0].message.contains("from state 59 to 61"));
            assert!(losses[0].message.contains(first.id.as_str()));
        }
    }
}

#[test]
fn a_body_in_two_product_definitions_has_several_owners() {
    let first = definition();
    let mut second = first.clone();
    second.id = "test:model:component#guide".try_into().unwrap();
    assert_unresolved_owner(&[first, second], "several owners");
}

fn assert_unresolved_owner(definitions: &[ProductDefinition], gap: &str) {
    let scope = scope(59);
    let before = feature(&scope, 1);
    let found = collect(
        std::slice::from_ref(&before),
        &[scope],
        &[history()],
        &Default::default(),
        None,
    );
    assert_eq!(found.tails.len(), 1);
    let losses = losses(&found, definitions);
    assert_eq!(losses.len(), 2);
    let ownership = losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureBodyHistoryOwnerUnresolved.kind())
        .unwrap();
    assert_eq!(
        ownership.message,
        format!(
            "Body {} has {gap} in product definitions; the history interval from state 59 to 64 remains unowned and retains the imported final shape.",
            body(1)
        )
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureBodyHistoryIncomplete.kind()));
}

fn large_body_history() -> AsmHistory {
    let template = history();
    let states = (0..140)
        .rev()
        .map(|index| {
            let mut state = template.states()[0].clone();
            state.state_id = index;
            state.node_index = index;
            state.next_ref = index.checked_sub(1).filter(|&previous| previous >= 0);
            state.previous_ref = None;
            state.id = format!("{}:state#{index}", template.id);
            state.transition = None;
            let mut topology = topology(index % 2 == 1);
            for face in 1000..9192 {
                topology.faces.push(face);
                topology.shell_faces[1].member_refs.push(face);
                topology.face_loops.push(AsmHistoricalRelation {
                    owner_ref: face,
                    member_refs: Vec::new(),
                });
                topology.face_surfaces.push(AsmHistoricalCarrierBinding {
                    entity: face,
                    carrier: face + 100_000,
                });
                topology.surfaces.push(face + 100_000);
            }
            (state, Some(topology), Vec::new())
        })
        .collect();
    crate::test_support::history::history(template.id, 0, None, false, states)
}

#[test]
fn a_large_untouched_body_has_a_complete_interval() {
    let history = large_body_history();
    let histories = std::slice::from_ref(&history);
    let work = tail_work(histories);
    assert!(!changed_after(&history, histories, 0, 139, 2, &work));
    assert!(!work.exhausted());

    let feature = FeatureId::mint("test:model:feature#base").unwrap();
    let bodies = [body(2)];
    let found = super::collect(
        &[Change {
            feature: &feature,
            ordinal: 0,
            bodies: &bodies,
            placement: Some(PlacedState {
                history: 0,
                state_id: 0,
            }),
        }],
        histories,
        None,
    );
    assert!(found.tails.is_empty());
    assert!(found.unread.is_empty());
    let final_feature = FeatureId::mint("test:model:feature#final").unwrap();
    let found = super::collect(
        &[
            Change {
                feature: &feature,
                ordinal: 0,
                bodies: &bodies,
                placement: Some(PlacedState {
                    history: 0,
                    state_id: 0,
                }),
            },
            Change {
                feature: &final_feature,
                ordinal: 1,
                bodies: &bodies,
                placement: Some(PlacedState {
                    history: 0,
                    state_id: 139,
                }),
            },
        ],
        histories,
        None,
    );
    assert!(found.tails.is_empty());
    assert!(found.unread.is_empty());
}

#[test]
fn the_shared_ceiling_bounds_remaining_body_proofs() {
    assert_eq!(
        tail_work_limit(usize::MAX, MAX_HISTORY_TAIL_TOTAL_WORK),
        MAX_HISTORY_TAIL_TOTAL_WORK
    );
    let history = history();
    let histories = std::slice::from_ref(&history);
    let feature = FeatureId::mint("test:model:feature#base").unwrap();
    let bodies = [body(1), body(2)];
    let work = WorkBudget::new(tail_work_limit(usize::MAX, 3));
    let found = collect_with_work(
        &[Change {
            feature: &feature,
            ordinal: 0,
            bodies: &bodies,
            placement: Some(PlacedState {
                history: 0,
                state_id: 59,
            }),
        }],
        histories,
        None,
        &work,
    );
    assert!(work.exhausted());
    assert_eq!(found.tails.len(), 2);
    assert!(found.tails.iter().all(|tail| tail.bounded));
    assert_eq!(
        losses(&found, &[])
            .iter()
            .filter(|loss| {
                loss.code == F3dLossCode::FeatureBodyHistoryIncomplete.kind()
                    && loss.message.contains("MAX_HISTORY_TAIL_WORK bounds")
            })
            .count(),
        2
    );
}

fn revision_history() -> (AsmHistory, [Vec<(i64, i64)>; 3]) {
    use cadmpeg_f3d_native::history_records::AsmEntityVersion;

    let revisions = [
        vec![(1, 1), (2, 2), (3, 3)],
        vec![(1, 1), (2, 102), (3, 3)],
        vec![(1, 201), (3, 3), (11, 211)],
    ];
    let source = three_state_history(true);
    let states = source
        .states()
        .iter()
        .zip(revisions.iter().rev())
        .map(|(state, rows)| {
            let versions = rows
                .iter()
                .map(|&(entity_ref, record_ref)| AsmEntityVersion {
                    entity_ref,
                    record_ref,
                })
                .collect();
            (
                state.clone(),
                Some(AsmHistoricalTopology::default()),
                versions,
            )
        })
        .collect();
    let history = crate::test_support::history::history(source.id.clone(), 0, None, false, states);
    (history, revisions)
}

fn revision_rows(found: StateRevisions<'_>) -> Vec<(i64, i64)> {
    (0..=11)
        .filter_map(|slot| Some((slot, found.get(slot)?)))
        .collect()
}

#[test]
fn state_revisions_do_not_depend_on_the_earlier_comparisons() {
    let (history, revisions) = revision_history();
    let state = |rank: usize| &history.states()[2 - rank];
    for first in 0..2 {
        for second in 0..2 {
            let work = WorkBudget::new(MAX_HISTORY_TAIL_WORK);
            let mut replay = Revisions::new(&history);
            for before in [first, second] {
                let [older, newer] = replay
                    .pair(state(before), state(before + 1), &work)
                    .unwrap()
                    .map(revision_rows);
                assert_eq!(older, revisions[before], "{first} then {second}");
                assert_eq!(newer, revisions[before + 1], "{first} then {second}");
            }
        }
    }
}

#[test]
fn an_interval_pays_only_for_the_states_it_walks() {
    let history = three_state_history(false);
    let histories = std::slice::from_ref(&history);
    let mut cache = TouchCache::default();
    let mut paid = |interval| {
        let work = tail_work(histories);
        let initial = work.remaining();
        changed_after_with_cache(&history, histories, interval, 2, &work, &mut cache);
        initial - work.remaining()
    };
    paid((59, 64));
    let [older, newer] = [(59, 61), (61, 64)].map(&mut paid);
    assert_eq!(paid((59, 64)), older + newer);
}

#[test]
fn interior_gaps_compare_only_the_output_bodys_records() {
    use cadmpeg_asm::sab::{Record, Token};
    use cadmpeg_f3d_native::history_records::{AsmEntityVersion, CachedRecordArchive};

    for (changed_body, identical, archived, expected) in [
        (1, false, true, 0),
        (2, false, true, 1),
        (2, true, true, 0),
        (2, true, false, 1),
    ] {
        let source = three_state_history(false);
        let mut archive =
            cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive::new();
        let states = source
            .states()
            .iter()
            .map(|state| {
                let topology = topology(false);
                let versions = topology
                    .slots()
                    .into_iter()
                    .map(|slot| {
                        let revised = state.state_id != 59
                            && [changed_body, if changed_body == 1 { 110 } else { 120 }]
                                .contains(&slot);
                        let revision = slot + if revised { 1000 } else { 0 };
                        archive.insert(
                            revision,
                            Record {
                                index: 0,
                                name: "plane-surface".into(),
                                tokens: vec![
                                    Token::Ref(-1),
                                    Token::Long(i64::from(revised && !identical)),
                                ]
                                .into(),
                                offset: 0,
                                len: 0,
                            },
                        );
                        AsmEntityVersion {
                            entity_ref: slot,
                            record_ref: revision,
                        }
                    })
                    .collect();
                (state.clone(), Some(topology), versions)
            })
            .collect();
        let mut history =
            crate::test_support::history::history(source.id.clone(), 0, None, false, states);
        if archived {
            history.cache_record_archive(CachedRecordArchive {
                archive,
                active_count: 0,
                archived_ids: Vec::new(),
                subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]),
            });
            history.compact_record_archive();
        }
        let output = [body(2)];
        let first = FeatureId::mint("test:model:feature#first").unwrap();
        let last = FeatureId::mint("test:model:feature#last").unwrap();
        let changes = [
            Change {
                feature: &first,
                ordinal: 1,
                bodies: &output,
                placement: Some(PlacedState {
                    history: 0,
                    state_id: 59,
                }),
            },
            Change {
                feature: &last,
                ordinal: 2,
                bodies: &output,
                placement: Some(PlacedState {
                    history: 0,
                    state_id: 64,
                }),
            },
        ];
        let found = super::collect(&changes, &[history], None);
        assert_eq!(found.tails.len(), expected);
    }
}

#[test]
fn compact_tail_comparisons_match_record_content_for_short_and_long_runs() {
    use cadmpeg_asm::sab::{Record, Token};
    for count in [1_i64, 7, 12] {
        let archive = (0..count)
            .map(|revision| {
                let value = match revision {
                    0 => f64::NAN,
                    1 => -0.0,
                    2 => 0.0,
                    _ => 1.0,
                };
                (
                    revision,
                    Record {
                        index: 0,
                        name: "point".into(),
                        tokens: vec![Token::Ref(revision), Token::Double(value)].into(),
                        offset: 0,
                        len: 0,
                    },
                )
            })
            .collect::<HashMap<_, _>>();
        let compact = cadmpeg_f3d_native::history_records::tail::compact(
            &archive.clone().into_iter().collect(),
        );
        for (left, a) in &archive {
            for (right, b) in &archive {
                assert_eq!(
                    compact[left].same_content(&compact[right]),
                    cadmpeg_asm::history::content::same_content(a, b),
                );
            }
        }
    }
}

fn recorded_history(changed_geometry: bool) -> AsmHistory {
    use cadmpeg_asm::sab::{Record, Token};
    use cadmpeg_f3d_native::history_records::{AsmEntityVersion, CachedRecordArchive};

    let source = history();
    let states = source
        .states()
        .iter()
        .enumerate()
        .map(|(index, state)| {
            let topology = self::topology(false);
            let versions = topology
                .slots()
                .into_iter()
                .map(|slot| AsmEntityVersion {
                    entity_ref: slot,
                    record_ref: slot + if index == 0 { 1000 } else { 0 },
                })
                .collect();
            (state.clone(), Some(topology), versions)
        })
        .collect();
    let mut history =
        crate::test_support::history::history(source.id.clone(), 0, None, false, states);
    let mut archive = cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive::new();
    for slot in topology(false).slots() {
        for revision in [slot, slot + 1000] {
            archive.insert(
                revision,
                Record {
                    index: usize::try_from(slot).unwrap(),
                    name: "face".into(),
                    tokens: vec![
                        Token::Ref(revision),
                        Token::Long(revision),
                        Token::Long(i64::from(changed_geometry && slot == 10 && revision > 1000)),
                    ]
                    .into(),
                    offset: 0,
                    len: 0,
                },
            );
        }
    }
    history.cache_record_archive(CachedRecordArchive {
        archive,
        active_count: 0,
        archived_ids: Vec::new(),
        subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]),
    });
    history.compact_record_archive();
    history
}

#[test]
fn body_record_equality_ignores_attribute_links_and_native_keys_and_keeps_changed_geometry() {
    for changed_geometry in [false, true] {
        let history = recorded_history(changed_geometry);
        let budget = WorkBudget::new(MAX_HISTORY_TAIL_WORK);
        let mut versions = Revisions::new(&history);
        for (index, offset) in [(1, 0), (0, 1000)] {
            let found = versions.at(&history.states()[index], &budget).unwrap();
            for slot in topology(false).slots() {
                assert_eq!(
                    found.get(&slot),
                    Some(&(slot + offset)),
                    "state {index}, slot {slot}"
                );
            }
        }
        let rows = history.tail_records().unwrap();
        for slot in topology(false).slots() {
            assert_eq!(
                rows[&slot].same_content(&rows[&(slot + 1000)]),
                !(changed_geometry && slot == 10),
                "record slot {slot}"
            );
        }
        assert_eq!(
            changed_bodies_of(
                &history,
                [&history.states()[1], &history.states()[0]],
                vec![1],
                &WorkBudget::new(MAX_HISTORY_TAIL_WORK),
            )
            .is_empty(),
            !changed_geometry
        );
        let scope = scope(59);
        let before = feature(&scope, 1);
        let features = [before.clone()];
        let placements = [Some(PlacedState {
            history: 0,
            state_id: 59,
        })];
        let histories = [history];
        let found = super::collect(&changes(&features, &placements), &histories, None);
        assert_eq!(1 + found.tails.len(), if changed_geometry { 2 } else { 1 });
    }
}

#[test]
fn gallop_partition_point_matches_std_across_gaps() {
    let data: Vec<i64> = (0..128).map(|i| i * 3).collect();
    for target in -5..400 {
        assert_eq!(
            super::gallop_partition_point(&data, |&v| v < target),
            data.partition_point(|&v| v < target),
            "target {target}"
        );
    }
    assert_eq!(super::gallop_partition_point::<i64>(&[], |&v| v < 0), 0);
}

fn multi_transition_gap_history(state_count: usize, change_body2_at: Option<usize>) -> AsmHistory {
    use cadmpeg_asm::sab::{Record, Token};
    use cadmpeg_f3d_native::history_records::{
        AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalRelation,
        AsmHistoricalTopology, CachedRecordArchive,
    };

    let history_id = "f3d:BREP.panel.smbh:asm-history#0".to_string();
    let mut archive = cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive::new();
    let insert_rec =
        |archive: &mut cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive,
         rev: i64,
         val: i64| {
            archive.insert(
                rev,
                Record {
                    index: 0,
                    name: "plane-surface".into(),
                    tokens: vec![Token::Ref(-1), Token::Long(val)].into(),
                    offset: 0,
                    len: 0,
                },
            );
        };
    for slot in [1_i64, 2, 3, 4, 5, 6, 10, 20, 110, 120] {
        insert_rec(&mut archive, slot, 0);
    }
    insert_rec(&mut archive, 1110, 0);
    insert_rec(&mut archive, 1120, 1);

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let mut states = Vec::with_capacity(state_count);
    for i in (0..state_count).rev() {
        let i64_i = i64::try_from(i).unwrap();
        let state_id = 100 + i64_i;
        let extra_face = (i % 2 == 1).then_some(1000 + i64_i);
        let mut faces = vec![10_i64, 20];
        if let Some(ef) = extra_face {
            faces.push(ef);
            insert_rec(&mut archive, ef, 0);
            insert_rec(&mut archive, ef + 100, 0);
        }
        let body1_faces = if let Some(ef) = extra_face {
            vec![10, ef]
        } else {
            vec![10]
        };
        let surfaces: Vec<i64> = faces.iter().map(|face| face + 100).collect();
        let face_loops = faces
            .iter()
            .map(|&face| relation(face, Vec::new()))
            .collect();
        let face_surfaces = faces
            .iter()
            .map(|&entity| AsmHistoricalCarrierBinding {
                entity,
                carrier: entity + 100,
            })
            .collect();
        let topo = AsmHistoricalTopology {
            bodies: vec![1, 2].into(),
            regions: vec![3, 4].into(),
            shells: vec![5, 6].into(),
            body_regions: vec![relation(1, vec![3]), relation(2, vec![4])].into(),
            region_shells: vec![relation(3, vec![5]), relation(4, vec![6])].into(),
            shell_faces: vec![relation(5, body1_faces), relation(6, vec![20])].into(),
            shell_wire_edges: vec![relation(5, Vec::new()), relation(6, Vec::new())].into(),
            shell_free_vertices: vec![relation(5, Vec::new()), relation(6, Vec::new())].into(),
            face_loops,
            face_surfaces,
            surfaces: surfaces.into(),
            faces: faces.into(),
            ..Default::default()
        };
        let body2_changed = change_body2_at.is_some_and(|at| i >= at);
        let body1_rev = if i % 4 == 0 { 1110 } else { 110 };
        let versions = topo
            .slots()
            .into_iter()
            .map(|slot| {
                let record_ref = match slot {
                    110 => body1_rev,
                    120 if body2_changed => 1120,
                    other => other,
                };
                AsmEntityVersion {
                    entity_ref: slot,
                    record_ref,
                }
            })
            .collect();
        let next_ref = (i > 0).then_some(i64_i - 1);
        states.push((
            AsmDeltaState {
                next_ref,
                node_index: i64_i,
                ..delta_state(
                    format!("f3d:BREP.panel.smbh:asm-delta-state#{state_id}"),
                    &history_id,
                    state_id,
                )
            },
            Some(topo),
            versions,
        ));
    }
    let mut history = crate::test_support::history::history(history_id, 0, None, false, states);
    history.cache_record_archive(CachedRecordArchive {
        archive,
        active_count: 0,
        archived_ids: Vec::new(),
        subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]),
    });
    history.compact_record_archive();
    history
}

type InteriorGapRun = (Option<(i64, i64, FeatureId)>, usize, bool, Option<usize>);

fn run_interior_gap_with(
    history: &AsmHistory,
    changes: &[Change<'_>],
    body_id: &BodyId,
    limit: usize,
    workers: usize,
    use_closures: bool,
) -> InteriorGapRun {
    let slot = super::super::body_closures::stable_ref(body_id.as_str()).unwrap();
    let work = WorkBudget::new(limit);
    let mut touch_cache = FastMap::default();
    let mut window = SlidingTopologies::new(history);
    let mut closures = WalkedClosures::default();
    let mut touch_store = TouchStore::Window {
        cache: &mut touch_cache,
        window: &mut window,
        closures: use_closures.then_some(&mut closures),
    };
    let mut revisions = None;
    let mut spec = if workers > 1 {
        SpecState::new(0, history, workers)
    } else {
        None
    };
    let result = interior_gap(
        changes,
        (0, history),
        (body_id, slot, &work),
        GapContext {
            unique_history: true,
            touch_store: &mut touch_store,
            revisions: &mut revisions,
            inverted: None,
            spec_state: spec.as_mut(),
        },
    );
    let rev_base_applied = spec.and_then(|s| s.rev_base.map(|(applied, _)| applied));
    (result, work.consumed(), work.exhausted(), rev_base_applied)
}

#[test]
fn pass3_interior_gap_sliding_prefetch_matches_single_thread_and_exhaustion() {
    let state_count = 82_usize;
    let head_state_id = 100 + i64::try_from(state_count - 1).unwrap();
    let output = [body(2)];
    let first = FeatureId::mint("test:model:feature#first").unwrap();
    let last = FeatureId::mint("test:model:feature#last").unwrap();
    let changes = [
        Change {
            feature: &first,
            ordinal: 1,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: 100,
            }),
        },
        Change {
            feature: &last,
            ordinal: 2,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: head_state_id,
            }),
        },
    ];

    for (change_at, expected_end) in [(None, None), (Some(72), Some(172))] {
        let history = multi_transition_gap_history(state_count, change_at);
        let (res_1t, used_1t, exh_1t, _) = run_interior_gap_with(
            &history,
            &changes,
            &output[0],
            MAX_HISTORY_TAIL_WORK,
            1,
            true,
        );
        let (res_4t, used_4t, exh_4t, rev_4t) = run_interior_gap_with(
            &history,
            &changes,
            &output[0],
            MAX_HISTORY_TAIL_WORK,
            4,
            true,
        );
        let (res_16t, used_16t, exh_16t, rev_16t) = run_interior_gap_with(
            &history,
            &changes,
            &output[0],
            MAX_HISTORY_TAIL_WORK,
            16,
            true,
        );

        assert_eq!(res_1t.as_ref().map(|(_, end, _)| *end), expected_end);
        assert_eq!(res_1t, res_4t);
        assert_eq!(res_1t, res_16t);
        assert!(!exh_1t && !exh_4t && !exh_16t);
        assert_eq!(used_1t, used_4t, "change_at={change_at:?}: 1T vs 4T work");
        assert_eq!(used_1t, used_16t, "change_at={change_at:?}: 1T vs 16T work");
        // Verify multiple sliding-window refills ran past the initial window cap.
        // The first window starts at min_rank=0; the second window starts at min_rank=window_cap.
        assert!(
            rev_4t.is_some_and(|applied| applied >= 16),
            "4T must refill past window_cap=16, got {rev_4t:?}"
        );
        assert!(
            rev_16t.is_some_and(|applied| applied >= 64),
            "16T must refill past window_cap=64, got {rev_16t:?}"
        );

        let mut limits = vec![
            1,
            10,
            used_1t / 4,
            used_1t / 3,
            used_1t / 2,
            (used_1t * 3) / 4,
            if used_1t > 0 { used_1t - 1 } else { 0 },
            used_1t,
            used_1t + 1,
        ];
        limits.sort_unstable();
        limits.dedup();
        for limit in limits {
            let (r1, u1, e1, _) =
                run_interior_gap_with(&history, &changes, &output[0], limit, 1, true);
            let (r4, u4, e4, _) =
                run_interior_gap_with(&history, &changes, &output[0], limit, 4, true);
            let (r16, u16, e16, _) =
                run_interior_gap_with(&history, &changes, &output[0], limit, 16, true);
            assert_eq!(r1, r4, "limit={limit}, change_at={change_at:?}: 1T vs 4T");
            assert_eq!(r1, r16, "limit={limit}, change_at={change_at:?}: 1T vs 16T");
            assert_eq!(
                e1, e4,
                "limit={limit}, change_at={change_at:?}: exh 1T vs 4T"
            );
            assert_eq!(
                e1, e16,
                "limit={limit}, change_at={change_at:?}: exh 1T vs 16T"
            );
            assert_eq!(
                u1, u4,
                "limit={limit}, change_at={change_at:?}: used 1T vs 4T"
            );
            assert_eq!(
                u1, u16,
                "limit={limit}, change_at={change_at:?}: used 1T vs 16T"
            );
        }
    }
}

#[test]
fn pass3_interior_gap_walked_closures_matches_uncached_closures() {
    let state_count = 82_usize;
    let history = multi_transition_gap_history(state_count, Some(70));
    let output = [body(2)];
    let first = FeatureId::mint("test:model:feature#first").unwrap();
    let last = FeatureId::mint("test:model:feature#last").unwrap();
    let changes = [
        Change {
            feature: &first,
            ordinal: 1,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: 100,
            }),
        },
        Change {
            feature: &last,
            ordinal: 2,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: 181,
            }),
        },
    ];
    for workers in [1_usize, 16] {
        let (res_cached, used_cached, exh_cached, _) = run_interior_gap_with(
            &history,
            &changes,
            &output[0],
            MAX_HISTORY_TAIL_WORK,
            workers,
            true,
        );
        let (res_plain, used_plain, exh_plain, _) = run_interior_gap_with(
            &history,
            &changes,
            &output[0],
            MAX_HISTORY_TAIL_WORK,
            workers,
            false,
        );
        assert_eq!(res_cached, res_plain, "workers={workers}: result mismatch");
        assert_eq!(used_cached, used_plain, "workers={workers}: used mismatch");
        assert_eq!(
            exh_cached, exh_plain,
            "workers={workers}: exhausted mismatch"
        );
    }
}

#[test]
fn pass3_shared_surface_budget_matches_single_thread_across_exhaustion() {
    use cadmpeg_asm::sab::{Record, Token};
    use cadmpeg_f3d_native::history_records::{
        AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalRelation,
        AsmHistoricalTopology, CachedRecordArchive,
    };

    let state_count = 36_usize;
    let history_id = "f3d:BREP.panel.smbh:asm-history#shared-surf".to_string();
    let mut archive = cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive::new();
    let insert_rec =
        |archive: &mut cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive,
         rev: i64,
         val: i64| {
            archive.insert(
                rev,
                Record {
                    index: 0,
                    name: "plane-surface".into(),
                    tokens: vec![Token::Ref(-1), Token::Long(val)].into(),
                    offset: 0,
                    len: 0,
                },
            );
        };
    for slot in [1_i64, 2, 3, 4, 5, 6, 10, 20, 21, 110, 120] {
        insert_rec(&mut archive, slot, 0);
    }
    insert_rec(&mut archive, 1110, 0);
    insert_rec(&mut archive, 1120, 0);
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let mut states = Vec::with_capacity(state_count);
    for i in (0..state_count).rev() {
        let i64_i = i64::try_from(i).unwrap();
        let state_id = 100 + i64_i;
        let topo = AsmHistoricalTopology {
            bodies: vec![1, 2].into(),
            regions: vec![3, 4].into(),
            shells: vec![5, 6].into(),
            body_regions: vec![relation(1, vec![3]), relation(2, vec![4])].into(),
            region_shells: vec![relation(3, vec![5]), relation(4, vec![6])].into(),
            shell_faces: vec![relation(5, vec![10]), relation(6, vec![20, 21])].into(),
            shell_wire_edges: vec![relation(5, Vec::new()), relation(6, Vec::new())].into(),
            shell_free_vertices: vec![relation(5, Vec::new()), relation(6, Vec::new())].into(),
            face_loops: vec![
                relation(10, Vec::new()),
                relation(20, Vec::new()),
                relation(21, Vec::new()),
            ]
            .into(),
            // Faces 20 and 21 on body 2 share surface 120, so raw walk emits 120 twice.
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 10,
                    carrier: 110,
                },
                AsmHistoricalCarrierBinding {
                    entity: 20,
                    carrier: 120,
                },
                AsmHistoricalCarrierBinding {
                    entity: 21,
                    carrier: 120,
                },
            ]
            .into(),
            surfaces: vec![110, 120].into(),
            faces: vec![10, 20, 21].into(),
            ..Default::default()
        };
        let body1_rev = if i % 2 == 0 { 1110 } else { 110 };
        let body2_rev = if i % 2 == 0 { 1120 } else { 120 };
        let versions = topo
            .slots()
            .into_iter()
            .map(|slot| AsmEntityVersion {
                entity_ref: slot,
                record_ref: match slot {
                    110 => body1_rev,
                    120 => body2_rev,
                    other => other,
                },
            })
            .collect();
        let next_ref = (i > 0).then_some(i64_i - 1);
        states.push((
            AsmDeltaState {
                next_ref,
                node_index: i64_i,
                ..delta_state(
                    format!("f3d:BREP.panel.smbh:asm-delta-state#{state_id}"),
                    &history_id,
                    state_id,
                )
            },
            Some(topo),
            versions,
        ));
    }
    let mut history = crate::test_support::history::history(history_id, 0, None, false, states);
    history.cache_record_archive(CachedRecordArchive {
        archive,
        active_count: 0,
        archived_ids: Vec::new(),
        subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]),
    });
    history.compact_record_archive();
    let output = [body(2)];
    let first = FeatureId::mint("test:model:feature#first").unwrap();
    let last = FeatureId::mint("test:model:feature#last").unwrap();
    let changes = [
        Change {
            feature: &first,
            ordinal: 1,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: 100,
            }),
        },
        Change {
            feature: &last,
            ordinal: 2,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: 100 + i64::try_from(state_count - 1).unwrap(),
            }),
        },
    ];
    let (_, full_used, full_exh, _) = run_interior_gap_with(
        &history,
        &changes,
        &output[0],
        MAX_HISTORY_TAIL_WORK,
        1,
        true,
    );
    assert!(!full_exh);
    assert!(full_used > 0);
    for limit in [
        full_used - 1,
        full_used,
        full_used / 2,
        MAX_HISTORY_TAIL_WORK,
    ] {
        let (r1, u1, e1, _) = run_interior_gap_with(&history, &changes, &output[0], limit, 1, true);
        let (r4, u4, e4, _) = run_interior_gap_with(&history, &changes, &output[0], limit, 4, true);
        let (r16, u16, e16, _) =
            run_interior_gap_with(&history, &changes, &output[0], limit, 16, true);
        assert_eq!(r1, r4, "limit={limit}: 1T vs 4T result");
        assert_eq!(r1, r16, "limit={limit}: 1T vs 16T result");
        assert_eq!(u1, u4, "limit={limit}: 1T vs 4T work used");
        assert_eq!(u1, u16, "limit={limit}: 1T vs 16T work used");
        assert_eq!(e1, e4, "limit={limit}: 1T vs 4T exhausted");
        assert_eq!(e1, e16, "limit={limit}: 1T vs 16T exhausted");
    }
}
