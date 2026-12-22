// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::test_support::producers::{FeatureRow, Made};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::products::ProductDefinition;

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
        bodies: vec![1, 2],
        regions: vec![3, 4],
        shells: vec![5, 6],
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
        faces,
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
                    id: format!("f3d:BREP.{source}:asm-delta-state#{state_id}"),
                    parent: history_id.clone(),
                    byte_offset: 0,
                    state_id,
                    node_index,
                    next_ref,
                    previous_ref: None,
                    version_flag: 1,
                    state_flag: 0,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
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
    scope_histories: &HashMap<String, String>,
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
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::Extrude,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(current);
            draft.previous_history_state_id = Some(2);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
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

/// One body history tail, and the body it retains, as `collect` finds it.
pub(crate) fn one_tail() -> (BodyHistoryTails, BodyId) {
    let scope = scope(59);
    let found = collect(
        &[feature(&scope, 1)],
        &[scope],
        &[history()],
        &Default::default(),
        None,
    );
    assert_eq!(found.tails.len(), 1);
    (found, body(1))
}

/// A feature whose histories link its state to different previous states
/// still states that state, so a body whose history ends at it retains no
/// change after it.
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
    let binding = HashMap::from([(scope.id.clone(), bound_history.id.clone())]);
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
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::BaseFeature,
        1,
    );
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
    let bindings = HashMap::from([(scope.id.clone(), histories[0].id.clone())]);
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

#[test]
fn a_later_body_change_is_reported_with_the_definition_that_holds_the_body() {
    let scope = scope(59);
    let before = feature(&scope, 1);
    let mut foreign = feature(&scope, 2);
    foreign.id = FeatureId::mint("test:model:feature#foreign-cut").unwrap();
    foreign.ordinal = 2;
    foreign.outputs.clear();
    let features = [before, foreign];
    let found = collect(&features, &[scope], &[history()], &Default::default(), None);
    assert_eq!(found.tails.len(), 1);
    let definition = definition();
    let mut guide = definition.clone();
    guide.id = "test:model:component#guide".try_into().unwrap();
    guide.bodies.clear();
    let losses = losses(&found, &[definition.clone(), guide]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureBodyHistoryIncomplete.kind()
    );
    assert!(losses[0].message.contains(&format!(
        "Product definition {} holds the body.",
        definition.id
    )));
}

#[test]
fn a_change_to_another_body_preserves_the_linked_history() {
    let scope = scope(59);
    assert!(collect(
        &[feature(&scope, 2)],
        &[scope],
        &[history()],
        &Default::default(),
        None
    )
    .tails
    .is_empty());
}

#[test]
fn a_feature_that_reaches_the_head_has_no_tail() {
    let scope = scope(64);
    assert!(collect(
        &[feature(&scope, 1)],
        &[scope],
        &[history()],
        &Default::default(),
        None
    )
    .tails
    .is_empty());
}

/// A history of one body whose states 59, 61 and 64 follow in that order;
/// state 61 adds a face to the body when `middle_changes` is set.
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
                id: format!("f3d:BREP.panel.smbh:asm-delta-state#{state_id}"),
                parent: history_id.clone(),
                byte_offset: 0,
                state_id,
                node_index,
                next_ref,
                previous_ref: None,
                version_flag: 1,
                state_flag: 0,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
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
fn a_geometry_unchanged_tail_preserves_the_linked_history() {
    let scope = scope(59);
    let mut history = history();
    history.states_mut()[0]
        .transition
        .as_mut()
        .unwrap()
        .geometry_unchanged = true;
    assert!(collect(
        &[feature(&scope, 1)],
        &[scope],
        &[history],
        &Default::default(),
        None
    )
    .tails
    .is_empty());
}

#[test]
fn a_suppressed_feature_does_not_claim_the_tail() {
    let old = scope(59);
    let mut new = scope(64);
    new.id.push_str("-suppressed");
    let before = feature(&old, 1);
    let mut suppressed = feature(&new, 1);
    suppressed.ordinal = 2;
    suppressed.suppressed = Some(true);
    assert_eq!(
        collect(
            &[before, suppressed],
            &[old, new],
            &[history()],
            &Default::default(),
            None
        )
        .tails
        .len(),
        1
    );
}

#[test]
fn an_unproved_interval_or_exhausted_work_keeps_the_tail_native() {
    let history = history();
    let histories = std::slice::from_ref(&history);
    assert!(changed_after(
        &history,
        histories,
        58,
        64,
        1,
        &WorkBudget::new(MAX_HISTORY_TAIL_WORK)
    ));
    assert!(changed_after(
        &history,
        histories,
        59,
        64,
        1,
        &WorkBudget::new(0)
    ));
}

#[test]
fn matching_state_numbers_in_another_brep_do_not_claim_the_target() {
    let scope = scope(59);
    let mut other = history();
    other.id = "f3d:BREP.other.smbh:asm-history#0".into();
    assert!(collect(
        &[feature(&scope, 1)],
        &[scope],
        &[other],
        &Default::default(),
        None
    )
    .tails
    .is_empty());
}

#[test]
fn a_body_no_decoded_history_holds_gets_no_interval_and_the_unread_loss() {
    let scope = scope(59);
    let before = feature(&scope, 1);
    let mut other = history();
    other.id = "f3d:BREP.other.smbh:asm-history#0".into();
    let found = collect(
        std::slice::from_ref(&before),
        &[scope],
        &[other],
        &Default::default(),
        None,
    );
    assert!(found.tails.is_empty());
    assert_eq!(found.unread, vec![(body(1), before.id.clone())]);
    let losses = losses(&found, &[]);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::FeatureBodyHistoryUnread.kind());
    assert!(losses[0].message.contains(&body(1).to_string()));
}

#[test]
fn a_body_in_zero_product_definitions_has_no_owner() {
    assert_unresolved_owner(&[], "no owner");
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

fn assert_unproved(
    features: &[FeatureRow],
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
    interval: &str,
) {
    let found = collect(features, scopes, histories, &Default::default(), None);
    assert_eq!(found.tails.len(), 1);
    let mut owner = definition();
    owner.bodies = features[0].outputs.clone();
    let losses = losses(&found, &[owner]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureBodyHistoryIncomplete.kind()
    );
    assert!(losses[0].message.contains(interval), "{losses:?}");
}

#[test]
fn a_feature_without_a_readable_history_state_keeps_the_tail() {
    let scope = scope(59);
    assert_unproved(
        &[feature(&scope, 1)],
        &[],
        &[history()],
        "from an unread state to 64",
    );
}

#[test]
fn a_history_without_a_state_order_keeps_the_tail() {
    let scope = scope(59);
    let empty = crate::test_support::history::history(
        "f3d:BREP.panel.smbh:asm-history#0".into(),
        0,
        None,
        false,
        Vec::new(),
    );
    assert_unproved(
        &[feature(&scope, 1)],
        &[scope],
        &[empty],
        "from an unread state to an unread state",
    );
}

#[test]
fn a_body_with_an_unknown_slot_keeps_the_tail() {
    let scope = scope(59);
    let mut feature = feature(&scope, 1);
    let unknown = BodyId::mint("f3d:brep/panel.smbh/brep:entity#unread").unwrap();
    feature.outputs = vec![unknown];
    assert_unproved(&[feature], &[scope], &[history()], "from state 59 to 64");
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
fn cached_touches_preserve_insertions_deletions_and_untouched_bodies() {
    let history = three_state_history(true);
    let histories = std::slice::from_ref(&history);
    let states = crate::history_records::states::history_state_index(&history);
    let mut cache = TouchCache::default();
    let mut revisions = Revisions::new(&history);
    for _ in 0..2 {
        for (body, expected) in [(1, true), (2, false)] {
            let work = WorkBudget::new(MAX_HISTORY_TAIL_WORK);
            assert_eq!(
                changed_after_with_cache(
                    &history,
                    histories,
                    &states,
                    (59, 64),
                    body,
                    &work,
                    (&mut cache, &mut revisions),
                ),
                expected
            );
            assert!(!work.exhausted());
        }
    }
    let mut deletion = history.clone();
    crate::test_support::history::edit(&mut deletion, 0, |current, _| {
        *current = topology(false);
    });
    assert_eq!(
        deletion.states()[0]
            .transition
            .as_ref()
            .unwrap()
            .topology
            .faces
            .deleted,
        vec![11]
    );
    assert!(changed_after(
        &deletion,
        std::slice::from_ref(&deletion),
        61,
        64,
        1,
        &WorkBudget::new(MAX_HISTORY_TAIL_WORK),
    ));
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

/// Three states, and the slot revisions after each, oldest first. The middle
/// state updates slot 2. The newest updates slot 1, deletes slot 2 and inserts
/// slot 11.
fn revision_history() -> (AsmHistory, [Vec<(i64, i64)>; 3]) {
    use crate::history_records::AsmEntityVersion;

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
        .filter_map(|slot| Some((slot, *found.get(slot)?)))
        .collect()
}

/// Every sequence of two comparisons over three states.
#[test]
fn state_revisions_do_not_depend_on_the_earlier_comparisons() {
    let (history, revisions) = revision_history();
    let state = |rank: usize| &history.states()[2 - rank];
    let pairs = (0..3)
        .flat_map(|before| (0..3).map(move |after| (before, after)))
        .collect::<Vec<_>>();
    for first in &pairs {
        for second in &pairs {
            let work = WorkBudget::new(MAX_HISTORY_TAIL_WORK);
            let mut replay = Revisions::new(&history);
            for &(before, after) in [first, second] {
                let older = revision_rows(replay.at(state(before), &work).unwrap());
                let newer =
                    revision_rows(replay.after(state(before), state(after), &work).unwrap());
                assert_eq!(older, revisions[before], "{first:?} then {second:?}");
                assert_eq!(newer, revisions[after], "{first:?} then {second:?}");
            }
        }
    }
}

#[test]
fn a_comparison_pays_for_the_replay_from_the_oldest_state_again() {
    let (history, _) = revision_history();
    let [newest, middle, _] = history.states() else {
        panic!("three states");
    };
    // The oldest state costs 3 units, the middle 1 and the newest 3.
    let work = WorkBudget::new(100);
    let mut replay = Revisions::new(&history);
    replay.at(middle, &work).unwrap();
    assert_eq!(work.remaining(), 96);
    replay.after(middle, newest, &work).unwrap();
    assert_eq!(work.remaining(), 93);
    replay.at(middle, &work).unwrap();
    assert_eq!(work.remaining(), 89, "an older state restarts the replay");
    replay.after(middle, newest, &work).unwrap();
    assert_eq!(work.remaining(), 86);
    replay.at(newest, &work).unwrap();
    assert_eq!(work.remaining(), 86, "the last state asked for is paid");

    let work = WorkBudget::new(10);
    let mut replay = Revisions::new(&history);
    replay.at(middle, &work).unwrap();
    replay.after(middle, newest, &work).unwrap();
    assert!(replay.at(middle, &work).is_none());
    assert!(work.exhausted());
}

/// Each request charges and refuses as a replay that holds one state at a
/// time, for every budget and with a state outside the chain.
#[test]
fn state_revisions_charge_as_a_replay_of_one_state_at_a_time() {
    /// The replay that a request for the state of rank `rank` pays for.
    fn replayed(
        history: &AsmHistory,
        applied: &mut usize,
        rank: Option<usize>,
        work: &WorkBudget,
    ) -> Option<usize> {
        let rank = rank?;
        if *applied > rank + 1 {
            *applied = 0;
        }
        while *applied <= rank {
            let delta = history.states()[2 - *applied].transition.as_ref()?;
            if !work.charge_by(work_units(
                delta.records.deleted.len() + delta.record_revisions.len(),
            )) {
                return None;
            }
            *applied += 1;
        }
        Some(rank)
    }

    let (history, revisions) = revision_history();
    let outside = history.states()[1].clone();
    let ranks = [Some(0), Some(1), Some(2), None];
    let pairs = ranks
        .into_iter()
        .flat_map(|before| ranks.into_iter().map(move |after| (before, after)))
        .collect::<Vec<_>>();
    assert_eq!(history.states_oldest_first(), Some(vec![2, 1, 0]));
    let state = |rank: Option<usize>| rank.map_or(&outside, |rank| &history.states()[2 - rank]);
    // Four requests cost at most 7 units each.
    for limit in 0..=28 {
        for first in &pairs {
            for second in &pairs {
                let context = format!("{limit} units, {first:?} then {second:?}");
                let expected_work = WorkBudget::new(limit);
                let work = WorkBudget::new(limit);
                let mut applied = 0;
                let mut replay = Revisions::new(&history);
                for &(before, after) in [first, second] {
                    for (rank, newer) in [(before, false), (after, true)] {
                        let expected = replayed(&history, &mut applied, rank, &expected_work)
                            .map(|rank| revisions[rank].clone());
                        let found = if newer {
                            replay.after(state(before), state(after), &work)
                        } else {
                            replay.at(state(before), &work)
                        };
                        assert_eq!(found.map(revision_rows), expected, "{context}");
                        assert_eq!(work.remaining(), expected_work.remaining(), "{context}");
                        assert_eq!(work.exhausted(), expected_work.exhausted(), "{context}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_touch_cache_miss_pays_for_topology_and_a_hit_pays_one_unit() {
    let history = history();
    let histories = std::slice::from_ref(&history);
    let states = crate::history_records::states::history_state_index(&history);
    let mut cache = TouchCache::default();
    let mut revisions = Revisions::new(&history);
    let work = tail_work(histories);
    let initial = work.remaining();
    assert!(!changed_after_with_cache(
        &history,
        histories,
        &states,
        (59, 64),
        2,
        &work,
        (&mut cache, &mut revisions),
    ));
    let miss = initial - work.remaining();
    let cached = work.remaining();
    assert!(!changed_after_with_cache(
        &history,
        histories,
        &states,
        (59, 64),
        2,
        &work,
        (&mut cache, &mut revisions),
    ));
    let hit = cached - work.remaining();
    assert_eq!(hit, history.states().len() + 2);
    let comparison = tail_work(histories);
    let initial = comparison.remaining();
    assert_eq!(
        changed_bodies(
            &history,
            &history.states()[1],
            &history.states()[0],
            vec![1],
            &comparison,
            &mut Revisions::new(&history),
        ),
        [1]
    );
    assert_eq!(
        miss - hit,
        topology_slots(&history.topology(&history.states()[0]).unwrap()).unwrap() + initial
            - comparison.remaining()
    );
}

#[test]
fn delta_slot_counts_size_the_shared_allowance() {
    let history = three_state_history(false);
    let slots = history
        .states()
        .iter()
        .map(|state| topology_slots(&history.topology(state).unwrap()).unwrap())
        .sum();
    assert_eq!(
        tail_work(std::slice::from_ref(&history)).remaining(),
        tail_work_limit(slots, MAX_HISTORY_TAIL_TOTAL_WORK)
    );
}

fn body_update(lump: i64, transform: i64) -> AsmHistory {
    body_shape_update(0, -1, lump, -1, transform)
}

fn body_shape_update(key: i64, pattern: i64, lump: i64, wire: i64, transform: i64) -> AsmHistory {
    use cadmpeg_asm::sab::{Record, Token};
    let base = history();
    let states = base
        .states()
        .iter()
        .enumerate()
        .map(|(index, state)| {
            let topology = self::topology(false);
            let versions = topology
                .slots()
                .into_iter()
                .map(|entity_ref| crate::history_records::AsmEntityVersion {
                    entity_ref,
                    record_ref: if entity_ref == 1 {
                        if index == 0 {
                            201
                        } else {
                            200
                        }
                    } else {
                        entity_ref
                    },
                })
                .collect();
            (state.clone(), Some(topology), versions)
        })
        .collect();
    let mut history =
        crate::test_support::history::history(base.id.clone(), 0, None, false, states);
    let record = |attribute, key, pattern, lump, wire, transform| Record {
        index: 1,
        name: "body".into(),
        offset: 0,
        len: 0,
        tokens: vec![
            Token::Ref(attribute),
            Token::Long(key),
            Token::Ref(pattern),
            Token::Ref(lump),
            Token::Ref(wire),
            Token::Ref(transform),
        ]
        .into(),
    };
    history.check_transitions().unwrap();
    history.cache_record_archive(crate::history_records::CachedRecordArchive {
        archive: crate::history_records::archive::HistoricalRecordArchive::from([
            (200, record(149, 0, -1, 3, -1, 4)),
            (201, record(5, key, pattern, lump, wire, transform)),
        ]),
        active_count: 0,
        archived_ids: Vec::new(),
        subtypes: cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&[]),
    });
    history.compact_record_archive();
    history
}

#[test]
fn an_attribute_only_body_update_has_no_tail() {
    let scope = scope(59);
    assert!(collect(
        &[feature(&scope, 1)],
        &[scope],
        &[body_update(3, 4)],
        &Default::default(),
        None
    )
    .tails
    .is_empty());
}

#[test]
fn a_body_lump_update_retains_a_tail() {
    let scope = scope(59);
    assert_eq!(
        collect(
            &[feature(&scope, 1)],
            &[scope],
            &[body_update(8, 4)],
            &Default::default(),
            None
        )
        .tails
        .len(),
        1
    );
}

#[test]
fn interior_gaps_compare_only_the_output_bodys_records() {
    use crate::history_records::{AsmEntityVersion, CachedRecordArchive};
    use cadmpeg_asm::sab::{Record, Token};

    for (changed_body, identical, archived, expected) in [
        (1, false, true, 0),
        (2, false, true, 1),
        (2, true, true, 0),
        (2, true, false, 1),
    ] {
        let source = three_state_history(false);
        let mut archive = crate::history_records::archive::HistoricalRecordArchive::new();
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
fn a_body_transform_update_retains_a_tail() {
    let scope = scope(59);
    assert_eq!(
        collect(
            &[feature(&scope, 1)],
            &[scope],
            &[body_update(3, 8)],
            &Default::default(),
            None
        )
        .tails
        .len(),
        1
    );
}

#[test]
fn a_body_key_pattern_or_wire_update_retains_a_tail() {
    let scope = scope(59);
    for history in [
        body_shape_update(1, -1, 3, -1, 4),
        body_shape_update(0, 7, 3, -1, 4),
        body_shape_update(0, -1, 3, 9, 4),
    ] {
        assert_eq!(
            collect(
                &[feature(&scope, 1)],
                &[scope.clone()],
                &[history],
                &Default::default(),
                None
            )
            .tails
            .len(),
            1
        );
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
        let compact = crate::history_records::tail::compact(&archive.clone().into_iter().collect());
        for (left, a) in &archive {
            for (right, b) in &archive {
                assert_eq!(
                    compact[left].same_content(&compact[right]),
                    crate::history_records::tail::same_content(a, b),
                );
            }
        }
    }
}

#[test]
fn body_record_equality_ignores_attribute_links_and_native_keys_and_keeps_changed_geometry() {
    use crate::history_records::{AsmEntityVersion, CachedRecordArchive};
    use cadmpeg_asm::sab::{Record, Token};

    for changed_geometry in [false, true] {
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
        let mut archive = crate::history_records::archive::HistoricalRecordArchive::new();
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
                            Token::Long(i64::from(
                                changed_geometry && slot == 10 && revision > 1000,
                            )),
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
        let budget = WorkBudget::new(MAX_HISTORY_TAIL_WORK);
        let mut versions = Revisions::new(&history);
        for (index, offset) in [(1, 0), (0, 1000)] {
            let found = versions.at(&history.states()[index], &budget).unwrap();
            for slot in topology(false).slots() {
                assert_eq!(
                    found.get(slot),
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
            changed_bodies(
                &history,
                &history.states()[1],
                &history.states()[0],
                vec![1],
                &WorkBudget::new(MAX_HISTORY_TAIL_WORK),
                &mut Revisions::new(&history),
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
fn body_record_equality_ignores_the_leading_name_of_an_archived_record() {
    use cadmpeg_asm::sab::{Record, Token};
    let same_body_record = |before: &Record, after: &Record| {
        let archive = crate::history_records::archive::HistoricalRecordArchive::from([
            (1, before.clone()),
            (2, after.clone()),
        ]);
        let records = crate::history_records::tail::compact(&archive);
        records[&1].same_content(&records[&2])
    };

    let body = |archived: bool, attribute: i64, lump: i64| {
        let mut tokens = Vec::new();
        if archived {
            tokens.push(Token::Ident("body".into()));
        }
        tokens.extend([
            Token::Ref(attribute),
            Token::Long(0),
            Token::Ref(-1),
            Token::Ref(lump),
            Token::Ref(-1),
            Token::Ref(4),
        ]);
        Record {
            index: 1,
            name: "body".into(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
    };
    assert!(same_body_record(&body(true, 671, 3), &body(false, 2, 3)));
    assert!(!same_body_record(&body(true, 671, 3), &body(false, 2, 7)));
    let other = |archived: bool, attribute: i64, carrier: i64| {
        let mut tokens = Vec::new();
        if archived {
            tokens.push(Token::Ident("loop".into()));
        }
        tokens.extend([Token::Ref(attribute), Token::Ref(carrier)]);
        Record {
            index: 2,
            name: "loop".into(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
    };
    assert!(same_body_record(&other(true, 9, 5), &other(false, 1, 5)));
    assert!(!same_body_record(&other(true, 9, 5), &other(false, 1, 6)));
}

#[test]
fn sorted_rows_equal_matches_linear_filter_and_exact_work_charge() {
    use crate::history_records::AsmHistoricalPoint;
    let left = vec![
        AsmHistoricalPoint {
            point: 1,
            position: [0.0, 0.0, 0.0].into(),
        },
        AsmHistoricalPoint {
            point: 3,
            position: [1.0, 0.0, 0.0].into(),
        },
        AsmHistoricalPoint {
            point: 5,
            position: [2.0, 0.0, 0.0].into(),
        },
    ];
    let right_diff = vec![
        AsmHistoricalPoint {
            point: 1,
            position: [0.0, 0.0, 0.0].into(),
        },
        AsmHistoricalPoint {
            point: 3,
            position: [9.0, 0.0, 0.0].into(),
        },
        AsmHistoricalPoint {
            point: 5,
            position: [2.0, 0.0, 0.0].into(),
        },
    ];
    let slots = [1, 5];
    let w_fast_eq = WorkBudget::new(100);
    let w_lin_eq = WorkBudget::new(100);
    assert!(super::sorted_rows_equal(
        &left,
        &left,
        &slots,
        |row| row.point,
        &w_fast_eq,
    ));
    let eq_linear = !left
        .iter()
        .filter(|row| w_lin_eq.charge_by(1) && slots.binary_search(&row.point).is_ok())
        .ne(left
            .iter()
            .filter(|row| w_lin_eq.charge_by(1) && slots.binary_search(&row.point).is_ok()));
    assert!(eq_linear);
    assert_eq!(w_fast_eq.remaining(), w_lin_eq.remaining());

    let slots_diff = [1, 3, 5];
    let w_fast_ne = WorkBudget::new(100);
    let w_lin_ne = WorkBudget::new(100);
    assert!(!super::sorted_rows_equal(
        &left,
        &right_diff,
        &slots_diff,
        |row| row.point,
        &w_fast_ne,
    ));
    let ne_linear = left
        .iter()
        .filter(|row| w_lin_ne.charge_by(1) && slots_diff.binary_search(&row.point).is_ok())
        .ne(right_diff
            .iter()
            .filter(|row| w_lin_ne.charge_by(1) && slots_diff.binary_search(&row.point).is_ok()));
    assert!(ne_linear);
    assert_eq!(w_fast_ne.remaining(), w_lin_ne.remaining());
}

#[test]
fn a_feature_interval_owns_its_intermediate_body_changes() {
    let history = three_state_history(true);
    let output = [body(1)];
    let first = FeatureId::mint("test:model:feature#first").unwrap();
    let last = FeatureId::mint("test:model:feature#last").unwrap();
    for (owner_history, expected) in [(0, 0), (1, 1)] {
        let mut changes = vec![Change {
            feature: &first,
            ordinal: 1,
            bodies: &output,
            placement: Some(PlacedState {
                history: 0,
                state_id: 59,
            }),
        }];
        let covered = cover_interval(
            Change {
                feature: &last,
                ordinal: 2,
                bodies: &output,
                placement: Some(PlacedState {
                    history: 0,
                    state_id: 64,
                }),
            },
            &[PlacedState {
                history: owner_history,
                state_id: 61,
            }],
        );
        assert_eq!(covered[0].placement.unwrap().state_id, 64);
        changes.extend(covered);
        assert_eq!(
            super::collect(&changes, std::slice::from_ref(&history), None)
                .tails
                .len(),
            expected
        );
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

#[test]
fn sorted_rows_equal_length_mismatch_charges_exact_work() {
    let left = vec![(1, 10), (1, 11), (1, 12), (50, 99)];
    let right = vec![(1, 10), (1, 11), (50, 99)];
    let slots = vec![1, 50];
    let w_fast = WorkBudget::new(100);
    let w_lin = WorkBudget::new(100);
    assert!(!super::sorted_rows_equal(
        &left,
        &right,
        &slots,
        |r| r.0,
        &w_fast
    ));
    let mut lin_iter = right
        .iter()
        .filter(|r| w_lin.charge_by(1) && slots.binary_search(&r.0).is_ok());
    let lin_left = left
        .iter()
        .filter(|r| w_lin.charge_by(1) && slots.binary_search(&r.0).is_ok());
    assert!(lin_left.ne(&mut lin_iter));
    assert_eq!(w_fast.remaining(), w_lin.remaining());
}
