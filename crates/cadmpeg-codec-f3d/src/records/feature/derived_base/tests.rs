// SPDX-License-Identifier: Apache-2.0

use super::{derived_base_groups, derived_base_result_scopes, DesignDerivedBaseOwner};
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelineFrame};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// A scope of `kind` at `record_index` on history states `previous -> state`
/// whose frame names `owner` at its reference offsets.
fn scope(
    kind: DesignFeatureKind,
    record_index: u32,
    previous: i64,
    state: i64,
    owner: Option<u32>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record_index}"),
        kind,
        record_index,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(previous);
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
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

/// A timeline of [`STREAM`] whose items are the records `items`.
fn timeline(items: &[u64]) -> DesignFeatureTimeline {
    DesignFeatureTimeline::try_new(
        format!("{STREAM}:design-feature-timeline#0"),
        DesignTimelineFrame::test_items(
            0,
            items
                .iter()
                .map(|value| Located {
                    value: *value,
                    offset: 0,
                })
                .collect(),
        ),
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

#[test]
fn a_derived_base_owner_survives_cadir_and_must_sit_in_its_frame() {
    let scope = derived(70, 62, 77, Some(50));
    let wire = json::to_value(&scope).unwrap();
    let read = json::from_value::<DesignParameterScope>(wire.clone()).unwrap();
    assert_eq!(read.derived_base_owner, scope.derived_base_owner);

    let mut moved = wire.clone();
    moved["derived_base_owner"]["repeat_offset"] = cadmpeg_core::json!(0);
    assert!(json::from_value::<DesignParameterScope>(moved).is_err());

    let extrude = scope_with_owner_on_extrude();
    let wire = json::to_value(&extrude).unwrap();
    assert!(json::from_value::<DesignParameterScope>(wire).is_err());
}

fn scope_with_owner_on_extrude() -> DesignParameterScope {
    scope(DesignFeatureKind::Extrude, 70, 62, 77, Some(50))
}
