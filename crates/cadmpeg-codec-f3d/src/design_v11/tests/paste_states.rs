// SPDX-License-Identifier: Apache-2.0
//! The history state that a paste object takes from its linked scope.

use super::*;
use crate::design_v11::records::Records;
use crate::design_v11::{paste_tails, state_tails, StateTailsIndex};
use crate::records::entity_header::DesignTimelinePaste;

const PASTE: u32 = 50;
const LINKED: u32 = 51;
const HISTORY: &str = "f3d:BREP.b:asm-history#0";

/// The `Base Feature` scope `record`, which stores the history state `state`
/// after the state `previous`.
fn stored(record: u32, state: i64, previous: i64) -> DesignParameterScope {
    let mut stored = scope(STREAM, DesignFeatureKind::BaseFeature, record);
    stored
        .try_edit(|draft| {
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(previous);
            draft.layout_fixture_frame();
        })
        .unwrap();
    stored
}

/// The state, the preceding state and the history of the item `PASTE` of
/// `scopes`, which links the scope `LINKED`.
fn item(scopes: Vec<DesignParameterScope>) -> Option<(Option<i64>, Option<i64>, Option<String>)> {
    item_flagged(scopes, None)
}

/// As [`item`], where the item tail of `PASTE` stores `flags`.
fn item_flagged(
    scopes: Vec<DesignParameterScope>,
    flags: Option<DesignScopeTailFlags>,
) -> Option<(Option<i64>, Option<i64>, Option<String>)> {
    let histories = scopes
        .iter()
        .filter(|scope| scope.record_index == LINKED)
        .map(|scope| (scope.id.clone(), HISTORY.to_owned()))
        .collect::<HashMap<_, _>>();
    let timeline = timeline(STREAM, 0, &[40, u64::from(PASTE)])
        .with_pastes(vec![DesignTimelinePaste {
            record_index: u64::from(PASTE),
            scope_record_index: u64::from(LINKED),
        }])
        .expect("the paste is an item")
        .with_item_tails(
            flags
                .into_iter()
                .map(|flags| DesignTimelineItemTail {
                    record_index: u64::from(PASTE),
                    flags,
                    unlinked_derive: false,
                    parameter_owner_record_indices: Vec::new(),
                })
                .collect(),
        )
        .expect("the paste is an item");
    let records = Records {
        design_parameter_scopes: scopes,
        design_feature_timelines: vec![timeline],
        ..Default::default()
    };
    let mut tails = state_tails(&records, Some(&histories));
    paste_tails(&records.design_feature_timelines, &mut tails);
    let read = |tails: &crate::design_v11::states::Tails<'_>| {
        tails
            .get(&(STREAM, u64::from(PASTE)))
            .map(|tail| (tail.state, tail.previous, tail.history.map(str::to_owned)))
    };
    let own = read(&tails);
    assert_eq!(read(&StateTailsIndex::new(&records).tails(&histories)), own);
    own
}

#[test]
fn a_paste_object_takes_the_state_of_the_base_feature_that_it_links() {
    let base = || stored(LINKED, 44, 43);
    let of_base = Some((Some(44), Some(43), Some(HISTORY.to_owned())));
    // The object forms no parameter scope, or one that stores no state.
    assert_eq!(item(vec![base()]), of_base);
    let object = scope(STREAM, DesignFeatureKind::CopyPasteBodies, PASTE);
    assert_eq!(item(vec![object, base()]), of_base);
}

#[test]
fn a_paste_object_keeps_its_own_reading_where_the_link_gives_no_state() {
    let base = || stored(LINKED, 44, 43);
    let own = stored(PASTE, 9, 8);
    assert_eq!(item(vec![own, base()]), Some((Some(9), Some(8), None)));
    // The linked scope is not read, stores no state, or flags it as no result.
    assert_eq!(item(Vec::new()), None);
    assert_eq!(
        item(vec![scope(STREAM, DesignFeatureKind::BaseFeature, LINKED)]),
        None
    );
    let mut flagged = base();
    flagged.tail_flags = Some(tail_flags([false, true], true, false));
    assert_eq!(item(vec![flagged]), None);
}

#[test]
fn a_paste_object_that_flags_no_result_takes_no_state() {
    let base = || stored(LINKED, 44, 43);
    let suppressed = tail_flags([true, false], true, false);
    assert_eq!(item_flagged(vec![base()], Some(suppressed)), None);
    let clear = tail_flags([false; 2], false, false);
    assert!(item_flagged(vec![base()], Some(clear)).is_some());
    let mut object = scope(STREAM, DesignFeatureKind::CopyPasteBodies, PASTE);
    object.tail_flags = Some(suppressed);
    assert_eq!(item(vec![object, base()]), Some((None, None, None)));
}
