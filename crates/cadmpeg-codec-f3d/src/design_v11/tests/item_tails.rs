// SPDX-License-Identifier: Apache-2.0
//! The history states of timeline items that hold no parameter scope.

use super::*;
use crate::design_v11::records::Records;
use crate::records::entity_header::DesignTimelineItemHistory;

const ITEM: u64 = 10;

fn base_feature(record: u32, state: Option<i64>) -> DesignParameterScope {
    let mut scope = scope(STREAM, DesignFeatureKind::BaseFeature, record);
    scope
        .try_edit(|draft| {
            draft.history_state_id = state;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The state after the item, the state before it, and the history of the item
/// `ITEM` of a timeline with the items `items`.
fn item_tail(
    items: &[u64],
    (state, associated): (Option<u32>, &[u64]),
    scopes: Vec<DesignParameterScope>,
) -> Option<(Option<i64>, Option<i64>, Option<String>)> {
    let timeline = timeline(STREAM, 0, items)
        .with_item_tails(vec![DesignTimelineItemTail {
            record_index: ITEM,
            flags: tail_flags([false; 2], false, false),
            history: Some(DesignTimelineItemHistory {
                operation_base_version: 3,
                state,
                associated_scopes: associated.to_vec(),
                previous_state: Some(3),
                other_references: false,
            }),
            parameter_owner_record_indices: Vec::new(),
        }])
        .unwrap();
    let histories = scopes
        .iter()
        .map(|scope| {
            (
                scope.id.clone(),
                format!("history of {}", scope.record_index),
            )
        })
        .collect::<HashMap<_, _>>();
    let records = Records {
        design_feature_timelines: vec![timeline],
        design_parameter_scopes: scopes,
        ..Records::default()
    };
    let read = |tails: crate::design_v11::states::Tails<'_>| {
        let tail = tails.get(&(STREAM, ITEM))?;
        if let Some(item) = tail.item {
            assert_eq!(item.associated, tail.history.is_some());
        }
        Some((tail.state, tail.previous, tail.history.map(str::to_owned)))
    };
    let first = read(crate::design_v11::state_tails(
        &records,
        None,
        Some(&histories),
    ));
    let indexed = crate::design_v11::StateTailsIndex::new(&records);
    assert_eq!(read(indexed.tails(&histories)), first);
    first
}

#[test]
fn an_item_without_a_state_takes_the_state_of_the_one_scope_it_owns() {
    let owned = || base_feature(20, Some(7));
    let previous = owned().previous_history_state_id();
    let of_scope = Some((Some(7), previous, Some("history of 20".to_owned())));
    let own = Some((None, Some(3), None));
    assert_eq!(item_tail(&[ITEM], (None, &[20]), vec![owned()]), of_scope);
    let creation = base_feature(30, None);
    assert_eq!(
        item_tail(&[ITEM], (None, &[30, 20]), vec![owned(), creation.clone()]),
        of_scope
    );
    assert_eq!(item_tail(&[ITEM], (None, &[30]), vec![creation]), own);
    assert_eq!(item_tail(&[ITEM, 20], (None, &[20]), vec![owned()]), own);
    assert_eq!(item_tail(&[ITEM], (None, &[]), vec![owned()]), own);
}

#[test]
fn an_item_of_several_stateful_scopes_or_an_unread_scope_has_no_tail() {
    let owned = || base_feature(20, Some(7));
    let second = base_feature(30, Some(8));
    assert_eq!(
        item_tail(&[ITEM], (None, &[20, 30]), vec![owned(), second]),
        None
    );
    assert_eq!(item_tail(&[ITEM], (None, &[20, 40]), vec![owned()]), None);
    assert_eq!(item_tail(&[ITEM], (None, &[40]), vec![]), None);
}

#[test]
fn a_scope_that_two_items_associate_gives_neither_a_state() {
    let associating = |record_index, state| DesignTimelineItemTail {
        record_index,
        flags: tail_flags([false; 2], false, false),
        history: Some(DesignTimelineItemHistory {
            operation_base_version: 4,
            state,
            associated_scopes: vec![20],
            previous_state: None,
            other_references: false,
        }),
        parameter_owner_record_indices: Vec::new(),
    };
    let state_beside = |items: Vec<DesignTimelineItemTail>, linking: Option<u32>| {
        let mut scopes = vec![base_feature(20, Some(7))];
        scopes.extend(linking.map(|record| {
            let mut scope = base_feature(30, None);
            scope.linked_scopes = vec![record];
            scope
        }));
        let records = Records {
            design_feature_timelines: vec![timeline(STREAM, 0, &[ITEM, 11])
                .with_item_tails(items)
                .unwrap()],
            design_parameter_scopes: scopes,
            ..Records::default()
        };
        let histories = HashMap::new();
        let tails = crate::design_v11::StateTailsIndex::new(&records).tails(&histories);
        [ITEM, 11].map(|item| tails.get(&(STREAM, item)).map(|tail| tail.state))
    };
    let state = |items| state_beside(items, None);
    assert_eq!(state(vec![associating(ITEM, None)]), [Some(Some(7)), None]);
    let own = || vec![associating(ITEM, None)];
    assert_eq!(state_beside(own(), Some(21)), [Some(Some(7)), None]);
    assert_eq!(state_beside(own(), Some(20)), [None, None]);
    let mut flagged = associating(ITEM, None);
    flagged.flags.no_result = true;
    assert_eq!(state(vec![flagged]), [None, None]);
    assert_eq!(
        state(vec![associating(ITEM, None), associating(11, None)]),
        [None, None]
    );
    assert_eq!(
        state(vec![associating(ITEM, None), associating(11, Some(5))]),
        [None, Some(Some(5))]
    );
}

#[test]
fn an_item_keeps_the_state_that_it_or_its_scope_stores() {
    assert_eq!(
        item_tail(&[ITEM], (Some(6), &[20]), vec![base_feature(20, Some(7))]),
        Some((Some(6), Some(3), None))
    );
    let own = base_feature(10, Some(9));
    let previous = own.previous_history_state_id();
    assert_eq!(
        item_tail(&[ITEM], (None, &[20]), vec![own, base_feature(20, Some(7))]),
        Some((Some(9), previous, Some("history of 10".to_owned())))
    );
}
