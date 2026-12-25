// SPDX-License-Identifier: Apache-2.0

use super::{last_state_in, last_states, FeatureStates, LeftState};
use crate::history_records::AsmHistory;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::test_support::history::{delta_state, history};
use std::collections::{BTreeMap, HashMap};

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn scope(record: u32, state: Option<i64>) -> DesignParameterScope {
    let id = format!("{STREAM}:design-parameter-scope#{record}");
    let mut scope = DesignParameterScope::empty(&id, DesignFeatureKind::Extrude, record);
    scope
        .try_edit(|draft| draft.history_state_id = state)
        .unwrap();
    scope
}

fn states(id: &str, state_ids: &[i64]) -> AsmHistory {
    let states = (0..).zip(state_ids).map(|(node_index, &state_id)| {
        let mut state = delta_state(format!("{id}:state#{state_id}"), id, state_id);
        state.node_index = node_index;
        (state, None, Vec::new())
    });
    history(id.into(), 0, None, false, states.collect())
}

/// Two histories that both hold the state 4, and the scopes 100 to 104 at the
/// positions 1 to 5. The scopes 100 and 103 are bound.
#[test]
fn a_feature_leaves_a_state_of_its_bound_history_or_of_the_one_holder() {
    let histories = [states("first", &[4, 5]), states("second", &[4, 6])];
    let scopes = [
        scope(100, Some(4)),
        scope(101, Some(6)),
        scope(102, Some(4)),
        scope(103, Some(6)),
        scope(104, None),
    ];
    let positions = (1..)
        .zip(&scopes)
        .map(|(position, scope)| ((STREAM, scope.record_index), position))
        .collect::<HashMap<_, _>>();
    let bindings = HashMap::from([
        (scopes[0].id.clone(), "second".to_owned()),
        (scopes[3].id.clone(), "first".to_owned()),
    ]);
    let features = FeatureStates::new(&scopes, &positions, &histories, &bindings);
    let before = features.before(&scopes[4]);
    assert_eq!(
        before
            .iter()
            .map(|feature| (feature.ordinal, feature.bound, feature.left.clone()))
            .collect::<Vec<_>>(),
        [
            (1, Some(1), LeftState::Known((1, 0))),
            (2, None, LeftState::Known((1, 1))),
            (3, None, LeftState::Open(vec![0, 1])),
            // The bound history does not hold the state 6.
            (4, Some(0), LeftState::Open(vec![0])),
        ]
    );
    assert_eq!(features.before(&scopes[1]), &before[..1]);
    assert!(features.before(&scopes[0]).is_empty());
    assert_eq!(features.known(&scopes[1]), Some((1, 1)));
    assert_eq!(features.known(&scopes[4]), None);

    assert_eq!(last_states(before), BTreeMap::from([(1, 1)]));
    assert_eq!(last_state_in(before, 1), None);
    assert_eq!(last_state_in(&before[..2], 1), Some((1, 1)));
}

#[test]
fn a_scope_without_a_position_follows_no_feature() {
    let histories = [states("first", &[4])];
    let scopes = [scope(100, Some(4)), scope(101, None)];
    let positions = HashMap::from([((STREAM, 100), 1)]);
    let bindings = HashMap::new();
    let features = FeatureStates::new(&scopes, &positions, &histories, &bindings);
    assert!(features.before(&scopes[1]).is_empty());
}
