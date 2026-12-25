// SPDX-License-Identifier: Apache-2.0
//! Scope history binding through the scope that continues from a state.

use crate::history::scope_histories::bind_scope_histories;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelineFrame};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;
use crate::records::references::DesignClassTag;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn history(source: &str, chain: &[i64]) -> crate::history_records::AsmHistory {
    let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
    let states = chain
        .iter()
        .enumerate()
        .rev()
        .map(|(index, &state_id)| {
            (
                AsmDeltaState {
                    id: format!("{id}:asm-delta-state#{state_id}"),
                    parent: id.clone(),
                    byte_offset: 0,
                    state_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: None,
                    next_ref: index.checked_sub(1).map(|older| chain[older]),
                    node_index: state_id,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                },
                Some(AsmHistoricalTopology::default()),
                Vec::new(),
            )
        })
        .collect();
    crate::test_support::history::history(id, 0, None, false, states)
}

fn scope(record: u32, previous: i64, state: i64) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::Extrude,
        record,
    );
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(previous);
            draft.history_state_id = Some(state);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The feature timeline of the stream, listing `records` in authored order.
fn timeline(records: &[u32]) -> DesignFeatureTimeline {
    DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(STREAM, 5),
        DesignTimelineFrame::test_items(
            5,
            records
                .iter()
                .map(|&record| Located {
                    value: u64::from(record),
                    offset: 0,
                })
                .collect(),
        ),
        DesignClassTag::try_from("256".to_owned()).unwrap(),
        std::num::NonZeroU64::new(4).unwrap(),
        0,
        std::num::NonZeroU64::new(3).unwrap(),
    )
    .unwrap()
}

fn bind(
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
    timelines: &[DesignFeatureTimeline],
) -> std::collections::HashMap<String, String> {
    bind_scope_histories(
        scopes,
        &[],
        &[],
        Default::default(),
        histories,
        timelines,
        &mut Vec::new(),
    )
}

#[test]
fn a_state_pair_in_two_histories_takes_the_history_that_continues_from_it() {
    let histories = [history("a", &[2, 3, 5, 7]), history("b", &[2, 3, 5, 6, 7])];
    let scopes = [scope(10, 3, 5), scope(20, 5, 7), scope(30, 3, 5)];
    let bound = bind(&scopes, &histories, &[timeline(&[10, 20, 30])]);
    assert_eq!(bound[&scopes[1].id], histories[0].id);
    assert_eq!(bound[&scopes[0].id], histories[0].id);
    assert_eq!(bound[&scopes[2].id], histories[1].id);

    let scopes = [scope(10, 3, 5), scope(15, 3, 5), scope(20, 5, 7)];
    let bound = bind(&scopes, &histories, &[timeline(&[10, 15, 20])]);
    assert_eq!(bound[&scopes[2].id], histories[0].id);
    assert!(!bound.contains_key(&scopes[0].id));
    assert!(!bound.contains_key(&scopes[1].id));
}

#[test]
fn the_timeline_not_the_record_order_says_which_scope_left_the_state() {
    let histories = [history("a", &[2, 3, 5, 7]), history("b", &[2, 3, 5, 6, 7])];
    let scopes = [scope(10, 3, 5), scope(20, 5, 7), scope(30, 3, 5)];
    let bound = bind(&scopes, &histories, &[timeline(&[30, 20, 10])]);
    assert_eq!(bound[&scopes[1].id], histories[0].id);
    assert_eq!(bound[&scopes[2].id], histories[0].id);
    assert_eq!(bound[&scopes[0].id], histories[1].id);
}

#[test]
fn scopes_no_timeline_lists_are_not_ordered() {
    let histories = [history("a", &[2, 3, 5, 7]), history("b", &[2, 3, 5, 6, 7])];
    let scopes = [scope(10, 3, 5), scope(20, 5, 7), scope(30, 3, 5)];
    let bound = bind(&scopes, &histories, &[]);
    assert_eq!(bound[&scopes[1].id], histories[0].id);
    assert!(!bound.contains_key(&scopes[0].id));
    assert!(!bound.contains_key(&scopes[2].id));
}
