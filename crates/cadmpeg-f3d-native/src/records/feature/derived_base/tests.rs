// SPDX-License-Identifier: Apache-2.0

use super::{
    derived_base_groups, derived_base_owner, derived_base_result_scopes, partly_captured_owners,
    take_owner_positions, DesignDerivedBaseOwner, DesignDerivedBaseSnapshot,
    DesignDerivedBaseSource,
};
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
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
    let mut groups = derived_base_groups(scopes)
        .into_values()
        .map(|group| group.iter().map(|scope| scope.record_index).collect())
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
        derived_base_result_scopes(&scopes, &[timeline(items)])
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
        result_body: located(7),
        owner_record: located(owner),
        source_body: located(2),
        result_repeat_offset: 0,
        snapshot: captured.then_some(DesignDerivedBaseSnapshot { body_slot: 1 }),
    });
    scope
}

fn positions(scopes: &[DesignParameterScope], items: &[(u64, u64)]) -> Vec<(u32, u64)> {
    let mut ordinals = std::collections::HashMap::new();
    take_owner_positions(
        STREAM,
        &scopes.iter().collect::<Vec<_>>(),
        &items
            .iter()
            .copied()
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

#[test]
fn current_source_pair_scopes_of_one_owner_take_no_position() {
    for states in [[(2, 155), (2, 60)], [(2, 2), (2, 60)], [(2, 8), (8, 9)]] {
        let scopes = [
            source_pair(72, states[0], 50, false),
            source_pair(73, states[1], 50, false),
        ];
        assert!(positions(&scopes, &[(50, 0)]).is_empty(), "{states:?}");
        assert!(partly_captured_owners(&scopes).is_empty(), "{states:?}");
    }
}

#[test]
fn the_one_captured_source_pair_scope_takes_the_position_of_an_owner_of_several() {
    for captured in [72, 73] {
        let mut scopes = [
            source_pair(72, (2, 60), 50, captured == 72),
            source_pair(73, (2, 155), 50, captured == 73),
        ];
        assert_eq!(positions(&scopes, &[(50, 0)]), [(captured, 0)]);
        assert_eq!(
            partly_captured_owners(&scopes),
            [(STREAM, 50)].into_iter().collect()
        );
        for scope in &mut scopes {
            scope.derived_base_source.as_mut().unwrap().snapshot =
                Some(DesignDerivedBaseSnapshot { body_slot: 1 });
        }
        assert!(positions(&scopes, &[(50, 0)]).is_empty());
        assert!(partly_captured_owners(&scopes).is_empty());
    }
}

#[test]
fn a_current_source_pair_scope_without_both_states_names_no_owner() {
    for states in [(None, None), (None, Some(2))] {
        for captured in [false, true] {
            let mut scope = source_pair(72, (2, 8), 50, captured);
            let source = scope.derived_base_source.take();
            scope
                .try_edit(|draft| {
                    (draft.history_state_id, draft.previous_history_state_id) = states;
                })
                .unwrap();
            scope.derived_base_source = source;
            let owner = captured.then_some(50);
            assert_eq!(derived_base_owner(&scope), owner, "{states:?}");
            assert_eq!(
                positions(&[scope], &[(50, 1)]).len(),
                usize::from(captured),
                "{states:?}"
            );
        }
    }
}

#[test]
fn the_results_of_an_owner_need_a_read_result_of_each_of_its_scopes() {
    let run = |record: u32, owner: u32, results: &[u32]| {
        let located = |value| Located { value, offset: 0 };
        let mut scope = derived(record, 1, 2, None);
        scope.derived_base_run = Some(super::DesignDerivedBaseRun {
            owner: located(owner),
            results: results.iter().copied().map(located).collect(),
            owner_assumed: true,
        });
        scope
    };
    let mut linking = scope(DesignFeatureKind::Extrude, 21, 1, 2, None);
    linking.linked_scopes = vec![20];
    let scopes = [
        run(11, 50, &[8, 7]),
        run(12, 50, &[9]),
        run(13, 51, &[8]),
        derived(14, 1, 2, Some(51)),
        derived(15, 1, 2, Some(52)),
        run(16, 52, &[8]),
        derived(17, 1, 2, None),
        run(18, 53, &[8]),
        run(19, 53, &[9]),
        run(20, 54, &[8]),
        linking,
    ];
    let owned = super::owned_results(&scopes, &[timeline(&[18, 21])]);
    assert_eq!(owned.len(), 4);
    assert_eq!(owned[&(STREAM, 53)], Some(vec![9]));
    assert_eq!(owned[&(STREAM, 50)], Some(vec![8, 7, 9]));
    assert_eq!(owned[&(STREAM, 51)], None);
    assert_eq!(owned[&(STREAM, 52)], None);
}

#[test]
fn a_record_of_a_run_without_the_assumed_flag_loads_as_a_stated_owner() {
    let located = |value| Located { value, offset: 0 };
    for owner_assumed in [false, true] {
        let run = super::DesignDerivedBaseRun {
            owner: located(50),
            results: vec![located(8)],
            owner_assumed,
        };
        let wire = json::to_value(&run).unwrap();
        assert_eq!(wire.get("owner_assumed").is_some(), owner_assumed);
        let read: super::DesignDerivedBaseRun = json::from_value(wire).unwrap();
        assert_eq!(read, run);
    }
}
