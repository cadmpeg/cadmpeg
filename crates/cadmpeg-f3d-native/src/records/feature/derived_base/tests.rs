// SPDX-License-Identifier: Apache-2.0

use super::{
    derived_base_groups, derived_base_result_scopes, named_owner, take_owner_positions,
    DesignDerivedBaseOwner, DesignDerivedBaseRun, DesignDerivedBaseSnapshot,
    DesignDerivedBaseSource, LeftOutReason, NamedOwner, OrderRecords,
};
use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use crate::records::identity::ReferenceRun;
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn scope(
    kind: DesignFeatureKind,
    record_index: u32,
    previous: i64,
    state: i64,
    owner: Option<u32>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record_index}"),
        kind,
        record_index,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(previous);
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_frame();
        })
        .unwrap();
    let paired = scope.paired_byte_offset();
    scope.derived_base_owner = owner.map(|owner| DesignDerivedBaseOwner {
        record_index: Located {
            value: owner,
            offset: 160,
        },
        repeat_offset: paired - 12,
        result_body: None,
    });
    scope
}

fn derived(
    record_index: u32,
    previous: i64,
    state: i64,
    owner: Option<u32>,
) -> DesignParameterScope {
    scope(
        DesignFeatureKind::native("Derived Base Feature"),
        record_index,
        previous,
        state,
        owner,
    )
}

fn grouped(scopes: &[DesignParameterScope]) -> Vec<Vec<u32>> {
    let mut groups = derived_base_groups(scopes, &[])
        .into_values()
        .map(|group| {
            group
                .scopes
                .iter()
                .map(|scope| scope.record_index)
                .collect()
        })
        .collect::<Vec<Vec<u32>>>();
    groups.sort();
    groups
}

#[test]
fn derived_base_scopes_group_by_owner_when_their_states_chain() {
    let chained = [
        derived(88, 78, 79, Some(50)),
        derived(70, 62, 77, Some(50)),
        derived(79, 77, 78, Some(50)),
        derived(10, 2, 3, Some(5)),
    ];
    assert_eq!(grouped(&chained), [vec![10], vec![70, 79, 88]]);
}

#[test]
fn only_a_derived_base_that_changes_no_state_states_that_it_has_no_body() {
    let reads = |mut scope: DesignParameterScope| {
        scope.derived_base_without_bodies = true;
        let wire = json::to_value(&scope).unwrap();
        json::from_value::<DesignParameterScope>(wire)
            .is_ok_and(|read| read.derived_base_without_bodies)
    };
    assert!(reads(derived(10, 5, 5, None)));
    assert!(!reads(derived(10, 4, 5, None)));
    assert!(!reads(scope(DesignFeatureKind::Form, 10, 5, 5, None)));
}

#[test]
fn the_owner_of_a_frame_without_a_body_is_read_back_and_named() {
    let reads = |without_bodies: bool, value: u32, offset: u64| {
        let mut scope = derived(10, 5, 5, None);
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::unlocated(vec![40, 41]);
                draft.layout_fixture_frame();
            })
            .unwrap();
        scope.derived_base_without_bodies = without_bodies;
        scope.derived_base_bodiless_owner = Some(Located {
            value,
            offset: scope.byte_offset() + offset,
        });
        let wire = json::to_value(&scope).unwrap();
        json::from_value::<DesignParameterScope>(wire)
            .ok()
            .map(|read| named_owner(&read))
    };
    assert_eq!(reads(true, 40, 26), Some(Some(NamedOwner::Ungrouped(40))));
    assert_eq!(reads(false, 40, 26), None);
    assert_eq!(reads(true, 40, 60), None);
    assert_eq!(reads(true, 0, 26), None);
}

fn timeline(items: &[u64]) -> DesignFeatureTimeline {
    DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(STREAM, 0),
        crate::records::entity_header::DesignTimelineFrame::test_items(
            0,
            items
                .iter()
                .map(|&value| Located { value, offset: 0 })
                .collect(),
        )
        .unwrap(),
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        std::num::NonZeroU64::new(1).unwrap(),
        0,
        std::num::NonZeroU64::new(1).unwrap(),
    )
    .unwrap()
}

#[test]
fn a_derive_operation_of_several_scopes_results_in_the_state_of_its_last_scope() {
    let scopes = [
        derived(88, 78, 79, Some(50)),
        derived(70, 62, 77, Some(50)),
        derived(79, 77, 78, Some(50)),
        derived(10, 2, 3, Some(5)),
    ];
    let results = |items: &[u64]| {
        let order = OrderRecords {
            timelines: &[timeline(items)],
            bodies: &[],
        };
        derived_base_result_scopes(&scopes, order)
            .into_iter()
            .map(|((stream, first), last)| {
                assert_eq!(stream, STREAM);
                (first, last.record_index, last.history_state_id())
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(results(&[5, 50]), [(70, 88, Some(79))]);
    assert!(
        results(&[5]).is_empty(),
        "the owner of the group is no timeline item"
    );
    assert!(
        results(&[5, 50, 79]).is_empty(),
        "a scope of the group is a timeline item itself"
    );
}

#[test]
fn a_derived_base_group_beside_an_unreadable_sibling_does_not_hold() {
    for (scopes, reason) in [
        (
            vec![
                derived(70, 62, 77, Some(50)),
                derived(79, 77, 78, Some(50)),
                derived(88, 78, 79, None),
            ],
            "a scope without an owner continues the group",
        ),
        (
            vec![derived(61, 55, 62, None), derived(70, 62, 77, Some(50))],
            "a scope without an owner precedes the group",
        ),
        (
            vec![derived(70, 62, 77, Some(50)), derived(79, 70, 78, Some(50))],
            "the second scope does not continue the first",
        ),
    ] {
        assert!(grouped(&scopes).is_empty(), "{reason}");
    }
    let other_kind = [scope(DesignFeatureKind::Extrude, 70, 62, 77, Some(50))];
    assert!(
        grouped(&other_kind).is_empty(),
        "only derived base scopes group"
    );
}

/// The result body of the source-pair scope at a record.
fn result_body(record_index: u32) -> u64 {
    u64::from(record_index) + 100
}

fn source_pair(
    record_index: u32,
    (previous, state): (i64, i64),
    owner: u64,
    captured: bool,
) -> DesignParameterScope {
    let located = |value| Located { value, offset: 0 };
    let mut scope = derived(record_index, previous, state, None);
    scope.derived_base_source = Some(DesignDerivedBaseSource {
        parameter_body: located(1),
        result_body: located(result_body(record_index)),
        owner_record: located(owner),
        source_body: located(2),
        result_repeat_offset: 0,
        snapshot: captured.then_some(DesignDerivedBaseSnapshot { body_slot: 1 }),
    });
    scope
}

/// A Design body map with one row for each result body of these scopes.
fn body_map(rows: &[(u32, bool)]) -> Vec<DesignBodyBinding> {
    rows.iter()
        .map(|&(record, history_only)| {
            DesignBodyBinding::try_from(DesignBodyBindingWire {
                component_owner: None,
                component_owner_unresolved: false,
                history_only,
                selector_ordinal: false,
                consumers: Vec::new(),
                id: format!("{STREAM}:design-body-binding#{record}"),
                stream: "Design/BulkStream.dat".to_owned(),
                pair_count: 1,
                pair_ordinal: 0,
                asm_body_key: 7,
                asm_body_key_offset: u64::from(record),
                entity_suffix: result_body(record),
                entity_suffix_offset: u64::from(record) + 8,
                blob_name: "BREP.body".to_owned(),
                blob_name_offset: u64::from(record) + 20,
                body: None,
            })
            .unwrap()
        })
        .collect()
}

fn positions_beside(
    placed: &[(u32, u64)],
    scopes: &[DesignParameterScope],
    bodies: &[DesignBodyBinding],
) -> Vec<(u32, u64)> {
    let mut ordinals = placed
        .iter()
        .map(|&(record, ordinal)| ((STREAM, record), ordinal))
        .collect::<std::collections::HashMap<_, _>>();
    take_owner_positions(
        STREAM,
        &scopes.iter().collect::<Vec<_>>(),
        bodies,
        &[(50, 0)]
            .into_iter()
            .collect::<std::collections::HashMap<_, _>>(),
        &mut ordinals,
    );
    let mut taken = ordinals
        .into_iter()
        .map(|((_, record), ordinal)| (record, ordinal))
        .collect::<Vec<_>>();
    taken.sort_unstable();
    taken
}

/// The scopes that take the position of the owner 50.
fn owner_scopes(scopes: &[DesignParameterScope], bodies: &[DesignBodyBinding]) -> Vec<u32> {
    positions_beside(&[], scopes, bodies)
        .into_iter()
        .map(|(record, ordinal)| {
            assert_eq!(ordinal, 0);
            record
        })
        .collect()
}

fn left_out(
    scopes: &[DesignParameterScope],
    bodies: &[DesignBodyBinding],
) -> Vec<(u32, LeftOutReason)> {
    derived_base_groups(scopes, bodies)
        .into_values()
        .flat_map(|group| group.left_out)
        .map(|other| (other.record_index, other.reason))
        .collect()
}

#[test]
fn a_source_pair_scope_has_no_part_in_the_operation_of_a_repeated_owner_scope() {
    for bodies in [
        body_map(&[]),
        body_map(&[(73, false)]),
        body_map(&[(73, true)]),
    ] {
        for captured in [false, true] {
            for (previous, state) in [(8, 9), (2, 9)] {
                let scopes = [
                    derived(72, 2, 8, Some(50)),
                    source_pair(73, (previous, state), 50, captured),
                ];
                assert_eq!(owner_scopes(&scopes, &bodies), [72]);
                assert_eq!(
                    left_out(&scopes, &bodies),
                    [(73, LeftOutReason::BesideRepeatedOwner)]
                );
            }
        }
    }
}

#[test]
fn a_snapshot_moves_no_position_beside_the_body_map() {
    const RECORDS: [u32; 3] = [72, 73, 74];
    let sets = || (0..8_u32).map(|set| RECORDS.map(|record| set >> (record - RECORDS[0]) & 1 == 1));
    for states in [[(2, 8), (8, 9), (9, 10)], [(2, 8), (2, 60), (2, 155)]] {
        for (repeated, own) in sets().flat_map(|set| sets().map(move |own| (set, own))) {
            let placed = RECORDS
                .into_iter()
                .zip(own)
                .filter(|(_, own)| *own)
                .map(|(record, _)| (record, u64::from(record)))
                .collect::<Vec<_>>();
            for held in sets() {
                let bodies = body_map(&[0, 1, 2].map(|at| (RECORDS[at], held[at])));
                let taken = |captured: [bool; 3]| {
                    let scopes = [0, 1, 2].map(|at| {
                        if repeated[at] {
                            let (previous, state) = states[at];
                            derived(RECORDS[at], previous, state, Some(50))
                        } else {
                            source_pair(RECORDS[at], states[at], 50, captured[at])
                        }
                    });
                    positions_beside(&placed, &scopes, &bodies)
                };
                let before = taken([false; 3]);
                for captured in sets() {
                    assert_eq!(
                        taken(captured),
                        before,
                        "repeated owner {repeated:?}, own position {own:?}, history only {held:?}, captured {captured:?}, {states:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn source_pair_scopes_of_one_owner_take_no_position_without_one_history_only_body() {
    for states in [[(2, 155), (2, 60)], [(2, 2), (2, 60)], [(2, 8), (8, 9)]] {
        let scopes = [
            source_pair(72, states[0], 50, false),
            source_pair(73, states[1], 50, false),
        ];
        for bodies in [
            body_map(&[(72, false), (73, false)]),
            body_map(&[(72, true), (73, true)]),
            body_map(&[(72, false)]),
            body_map(&[]),
        ] {
            assert!(owner_scopes(&scopes, &bodies).is_empty(), "{states:?}");
        }
    }
}

#[test]
fn the_one_source_pair_scope_of_a_history_only_body_takes_the_position_of_an_owner_of_several() {
    let scopes = [
        source_pair(72, (2, 60), 50, false),
        source_pair(73, (2, 155), 50, false),
    ];
    for (taker, other) in [(72, 73), (73, 72)] {
        for (bodies, reason) in [
            (
                body_map(&[(taker, true), (other, false)]),
                LeftOutReason::BodyNotOnlyInHistory,
            ),
            (body_map(&[(taker, true)]), LeftOutReason::BodyHoldNotKnown),
            (
                body_map(&[(taker, true), (other, true), (other, false)]),
                LeftOutReason::BodyHoldNotKnown,
            ),
        ] {
            assert_eq!(owner_scopes(&scopes, &bodies), [taker]);
            assert_eq!(left_out(&scopes, &bodies), [(other, reason)]);
        }
    }
}

#[test]
fn a_snapshot_stands_for_the_row_that_a_document_omits() {
    for captured in [72, 73] {
        let scopes = [
            source_pair(72, (2, 60), 50, captured == 72),
            source_pair(73, (2, 155), 50, captured == 73),
        ];
        assert_eq!(owner_scopes(&scopes, &[]), [captured]);
    }
}

#[test]
fn a_source_pair_scope_without_both_states_is_ungrouped() {
    for states in [(None, None), (None, Some(2)), (Some(2), None)] {
        for captured in [false, true] {
            let scope = with_states(source_pair(72, (2, 8), 50, captured), states);
            assert_eq!(
                named_owner(&scope),
                Some(NamedOwner::Ungrouped(50)),
                "{states:?}"
            );
            assert!(owner_scopes(&[scope], &body_map(&[(72, true)])).is_empty());
        }
    }
}

/// The scope with these current and preceding history states.
fn with_states(
    mut scope: DesignParameterScope,
    (state, previous): (Option<i64>, Option<i64>),
) -> DesignParameterScope {
    let source = scope.derived_base_source.take();
    scope
        .try_edit(|draft| {
            draft.history_state_id = state;
            draft.previous_history_state_id = previous;
            if previous.is_none() {
                draft.previous_history_state_id_offset = None;
            }
        })
        .unwrap();
    scope.derived_base_source = source;
    scope
}

fn run(record_index: u32, (previous, state): (i64, i64), owner: u32) -> DesignParameterScope {
    let located = |value| Located { value, offset: 0 };
    let mut scope = derived(record_index, previous, state, None);
    scope.derived_base_run = Some(DesignDerivedBaseRun {
        owner: located(owner),
        results: vec![located(900), located(901)],
    });
    scope
}

/// The groups of the owner 50 that stand alone: one scope from state 62 to 77,
/// in each form that groups.
fn lone_groups() -> [DesignParameterScope; 2] {
    [
        derived(70, 62, 77, Some(50)),
        source_pair(70, (62, 77), 50, false),
    ]
}

/// The scopes outside the group that share a state number with it, with the
/// fact that they state.
fn adjoining(owner: Option<u32>) -> Vec<(DesignParameterScope, &'static str)> {
    let both = |record, (previous, state)| match owner {
        Some(owner) => run(record, (previous, state), owner),
        None => derived(record, previous, state, None),
    };
    let half = |record, states| {
        let scope = match owner {
            Some(owner) => source_pair(record, (1, 2), u64::from(owner), false),
            None => derived(record, 1, 2, None),
        };
        with_states(scope, states)
    };
    vec![
        (both(79, (77, 78)), "continues the group"),
        (both(61, (55, 62)), "precedes the group"),
        (
            half(79, (None, Some(77))),
            "continues the group and stores no current state",
        ),
        (
            half(61, (Some(62), None)),
            "precedes the group and stores no preceding state",
        ),
    ]
}

#[test]
fn a_scope_that_names_another_owner_refuses_no_group() {
    for group in lone_groups() {
        for (other, fact) in adjoining(Some(5)) {
            assert_eq!(grouped(&[group.clone(), other]), [vec![70]], "{fact}");
        }
    }
}

#[test]
fn a_scope_that_can_belong_to_the_operation_refuses_its_group() {
    for group in lone_groups() {
        for owner in [None, Some(50)] {
            for (other, fact) in adjoining(owner) {
                assert!(
                    grouped(&[group.clone(), other]).is_empty(),
                    "a scope that names {owner:?} {fact}"
                );
            }
        }
    }
}

#[test]
fn a_scope_that_changes_no_state_refuses_no_group() {
    for group in lone_groups() {
        for state in [62, 77] {
            for other in [derived(79, state, state, None), run(79, (state, state), 50)] {
                assert_eq!(grouped(&[group.clone(), other]), [vec![70]], "{state}");
            }
        }
    }
}
