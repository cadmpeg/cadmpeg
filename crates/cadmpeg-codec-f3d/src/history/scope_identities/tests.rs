// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// The history of the model blob `BREP.<name>`, whose states 1, 2, ... hold
/// a face with tags of the identities `states[0]`, `states[1]`, ....
fn history_of(name: &str, states: &[&[i64]]) -> AsmHistory {
    let mut states = (1_i64..)
        .zip(states)
        .map(|(state, identities)| {
            let mut found =
                crate::test_support::history::linked_state(state, (state > 1).then_some(state - 1));
            found.1 = Some(AsmHistoricalTopology {
                faces: vec![5].into(),
                persistent_subentity_tags: vec![AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Face,
                    entity_ref: 5,
                    selector: 1,
                    token: "tag".into(),
                    token_integer: 0,
                    discriminator: 0,
                    design_references: identities.to_vec().into(),
                    ordinal: 0,
                }]
                .into(),
                ..AsmHistoricalTopology::default()
            });
            found
        })
        .collect::<Vec<_>>();
    states.reverse();
    crate::test_support::history::history(
        format!("f3d:Breps.BlobParts/BREP.{name}:asm-history#0"),
        0,
        None,
        false,
        states,
    )
}

/// A scope at `record` whose tail stores `state` after `state - 1`.
fn scope(record: u32, state: i64) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::Extrude,
        record,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(state - 1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The blob that each of `scopes` takes, where `owned` holds the scope of
/// each identity.
fn bound(
    mut scopes: Vec<DesignParameterScope>,
    owned: &[(u64, u32)],
    histories: &[AsmHistory],
) -> Vec<Option<String>> {
    let identities = HashMap::from([(STREAM.to_owned(), owned.iter().copied().collect())]);
    bind(&mut scopes, &identities, histories);
    for scope in &scopes {
        assert_eq!(
            history(scope, histories).map(|history| history.id.as_str()),
            scope
                .identity_history
                .as_ref()
                .map(|name| format!("f3d:Breps.BlobParts/BREP.{name}:asm-history#0"))
                .as_deref()
        );
    }
    scopes
        .into_iter()
        .map(|scope| scope.identity_history)
        .collect()
}

#[test]
fn a_scope_takes_the_history_whose_state_first_stores_one_of_its_identities() {
    let histories = [
        history_of("a", &[&[], &[], &[-7]]),
        history_of("b", &[&[], &[], &[-7, -8]]),
    ];
    assert_eq!(
        bound(vec![scope(10, 3)], &[(8, 10)], &histories),
        [Some("b".to_owned())]
    );
}

#[test]
fn an_identity_that_an_earlier_state_stores_or_that_no_state_stores_selects_no_history() {
    let histories = [
        history_of("a", &[&[], &[], &[]]),
        history_of("b", &[&[], &[-8], &[-8]]),
    ];
    assert_eq!(bound(vec![scope(10, 3)], &[(8, 10)], &histories), [None]);
    assert_eq!(bound(vec![scope(10, 3)], &[(9, 10)], &histories), [None]);
}

#[test]
fn a_history_state_that_another_scope_selects_alone_is_no_state_of_a_scope() {
    // Scope 11 copies the body of scope 10 into history `a`, tags included.
    let histories = [
        history_of("a", &[&[], &[], &[-7, -8]]),
        history_of("b", &[&[], &[], &[-7]]),
    ];
    assert_eq!(
        bound(
            vec![scope(10, 3), scope(11, 3)],
            &[(7, 10), (8, 11)],
            &histories
        ),
        [Some("b".to_owned()), Some("a".to_owned())]
    );
    assert_eq!(bound(vec![scope(10, 3)], &[(7, 10)], &histories), [None]);
}

#[test]
fn the_history_of_the_identities_of_a_scope_is_its_bound_history() {
    let histories = [
        history_of("a", &[&[], &[], &[-7]]),
        history_of("b", &[&[], &[], &[-8]]),
    ];
    let mut scopes = vec![scope(10, 3)];
    let identities = HashMap::from([(STREAM.to_owned(), [(8, 10)].into_iter().collect())]);
    bind(&mut scopes, &identities, &histories);
    let bindings = crate::history::scope_histories::bind_scope_histories(
        &scopes,
        &[],
        &[],
        Default::default(),
        &histories,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(bindings[&scopes[0].id], histories[1].id);
}
