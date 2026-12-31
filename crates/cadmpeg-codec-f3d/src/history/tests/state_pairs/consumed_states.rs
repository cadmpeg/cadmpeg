// SPDX-License-Identifier: Apache-2.0
//! Scope history binding through the scope that continues from a state.

use crate::history::scope_histories::{self, named_by_stored_data};
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn history(source: &str, chain: &[i64]) -> cadmpeg_f3d_native::history_records::AsmHistory {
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
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::Extrude,
        record,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(previous);
            draft.history_state_id = Some(state);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn timeline(records: &[u32]) -> DesignFeatureTimeline {
    let items: Vec<u64> = records.iter().map(|&record| u64::from(record)).collect();
    crate::design::test_support::timeline_with(STREAM, 5, 4, 0, 3, &items)
}

fn bind(
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
    timelines: &[DesignFeatureTimeline],
) -> crate::design::scope_histories::HistoryDraft {
    scope_histories::read(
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
    assert_eq!(bound.of(&scopes[1].id), Some(histories[0].id.as_str()));
    assert_eq!(bound.of(&scopes[0].id), Some(histories[0].id.as_str()));
    assert_eq!(bound.of(&scopes[2].id), Some(histories[1].id.as_str()));

    let scopes = [scope(10, 3, 5), scope(15, 3, 5), scope(20, 5, 7)];
    let bound = bind(&scopes, &histories, &[timeline(&[10, 15, 20])]);
    assert_eq!(bound.of(&scopes[2].id), Some(histories[0].id.as_str()));
    assert_eq!(bound.of(&scopes[0].id), None);
    assert_eq!(bound.of(&scopes[1].id), None);
}

#[test]
fn the_timeline_not_the_record_order_says_which_scope_left_the_state() {
    let histories = [history("a", &[2, 3, 5, 7]), history("b", &[2, 3, 5, 6, 7])];
    let scopes = [scope(10, 3, 5), scope(20, 5, 7), scope(30, 3, 5)];
    let bound = bind(&scopes, &histories, &[timeline(&[30, 20, 10])]);
    assert_eq!(bound.of(&scopes[1].id), Some(histories[0].id.as_str()));
    assert_eq!(bound.of(&scopes[2].id), Some(histories[0].id.as_str()));
    assert_eq!(bound.of(&scopes[0].id), Some(histories[1].id.as_str()));
}

/// The scopes at the records 10 and 30 take their histories from the bindings
/// of other scopes. Only history a stores the state after the scope at 20.
#[test]
fn stored_data_names_no_history_that_only_another_scope_gives() {
    let histories = [history("a", &[2, 3, 5, 7]), history("b", &[2, 3, 5, 6])];
    let scopes = [scope(10, 3, 5), scope(20, 5, 7), scope(30, 3, 5)];
    let bound = bind(&scopes, &histories, &[timeline(&[10, 20, 30])]);
    assert!(scopes.iter().all(|scope| bound.of(&scope.id).is_some()));
    let named = named_by_stored_data(&scopes, &[], &histories);
    assert_eq!(
        named.into_iter().collect::<Vec<_>>(),
        [(scopes[1].id.clone(), histories[0].id.clone())]
    );
}

/// The scope takes the one history that links its two states. Another history
/// that stores the state after the scope can also hold the scope, unless a body
/// of the scope names the blob of the history.
#[test]
fn a_state_that_another_history_also_stores_names_no_history() {
    let scopes = [scope(20, 5, 7), scope(30, 1, 2)];
    let body = |suffix, source: &str| {
        DesignBodyBinding::try_from(DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
            consumers: Vec::new(),
            id: format!("{STREAM}:design-body-binding#0"),
            stream: "Design/BulkStream.dat".into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 1,
            asm_body_key_offset: 0,
            entity_suffix: suffix,
            entity_suffix_offset: 8,
            blob_name: format!("BREP.{source}.smbh"),
            blob_name_offset: 16,
            body: None,
        })
        .unwrap()
    };
    for (other, bodies, named) in [
        (&[2, 3, 5, 6][..], None, true),
        (&[2, 3, 5, 6, 7], None, false),
        (&[2, 3, 7], None, false),
        (&[2, 7, 7], None, false),
        (&[2, 3, 5, 6, 7], Some(body(25, "a")), true),
        (&[2, 3, 5, 6, 7], Some(body(35, "a")), false),
    ] {
        let histories = [history("a", &[2, 3, 5, 7]), history("b", other)];
        let bodies = bodies.as_slice();
        let found = named_by_stored_data(&scopes, bodies, &histories);
        assert_eq!(
            found.get(&scopes[0].id),
            named.then_some(&histories[0].id),
            "{other:?}"
        );
    }
}

/// Two histories store both states of the scope, and the persistent identities
/// of the scope select one.
#[test]
fn the_persistent_identities_of_a_scope_name_its_history() {
    let histories = [history("a", &[2, 3, 5]), history("b", &[2, 3, 5])];
    let mut selected = scope(10, 3, 5);
    for (identities, named) in [(None, None), (Some("b.smbh"), Some(&histories[1].id))] {
        selected.identity_history = identities.map(str::to_owned);
        let found = named_by_stored_data(std::slice::from_ref(&selected), &[], &histories);
        assert_eq!(found.get(&selected.id), named, "{identities:?}");
    }
}
