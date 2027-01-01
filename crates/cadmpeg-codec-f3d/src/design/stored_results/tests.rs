// SPDX-License-Identifier: Apache-2.0

use super::read;
use crate::design::feature_project::linked_items::release_parts;
use crate::design::feature_project::paste_copy::tests::{component_body, paste_scope};
use crate::design::features::ordinals;
use crate::design::made::{Made, MadeBodies};
use crate::design::test_support::synthetic_feature_timelines;
use crate::test_support::reverse_normal::timeline_in;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseOwner;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::ids::BodyId;

fn results(scope: &DesignParameterScope, bindings: &[DesignBodyBinding]) -> Option<Vec<BodyId>> {
    let scopes = std::slice::from_ref(scope);
    let timelines = synthetic_feature_timelines(scopes);
    let mut producers = read(
        scopes,
        crate::design::test_support::order_of(&timelines),
        &ordinals(scopes, crate::design::test_support::order_of(&timelines)),
        &BodyRows::new(bindings),
    )
    .producers;
    assert_eq!(producers.len(), 1);
    producers.remove(0).results
}

fn body(id: &str) -> BodyId {
    BodyId::try_from(id).unwrap()
}

#[test]
fn a_paste_results_in_its_copies() {
    let scope = paste_scope(&[20], &[30]);
    let copy = component_body(30, "f3d:model:body#2", 3);
    for source_component in [3, 4] {
        let source = component_body(20, "f3d:model:body#1", source_component);
        assert_eq!(
            results(&scope, &[source, copy.clone()]),
            Some(vec![body("f3d:model:body#2")])
        );
    }
}

#[test]
fn a_base_feature_results_in_the_bodies_that_its_entities_bind() {
    let scope = paste_scope(&[], &[20, 30]);
    let first = component_body(20, "f3d:model:body#1", 3);
    let second = component_body(30, "f3d:model:body#2", 3);
    assert_eq!(
        results(&scope, &[first.clone(), second.clone()]),
        Some(vec![body("f3d:model:body#1"), body("f3d:model:body#2")])
    );
    assert_eq!(results(&scope, std::slice::from_ref(&first)), None);
    let mut shared = second;
    shared.body = first.body.clone();
    assert_eq!(results(&scope, &[first, shared]), None, "one body twice");
}

#[test]
fn a_scope_outside_the_timeline_is_no_producer() {
    let scope = paste_scope(&[], &[20]);
    let placed = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#11",
        DesignFeatureKind::Extrude,
        11,
    )
    .unwrap();
    let timelines = synthetic_feature_timelines(std::slice::from_ref(&placed));
    let scopes = [scope, placed];
    let binding = component_body(20, "f3d:model:body#1", 3);
    let producers = read(
        &scopes,
        crate::design::test_support::order_of(&timelines),
        &ordinals(&scopes, crate::design::test_support::order_of(&timelines)),
        &BodyRows::new(std::slice::from_ref(&binding)),
    )
    .producers;
    let ids = producers
        .iter()
        .map(|producer| producer.scope.record_index)
        .collect::<Vec<_>>();
    assert_eq!(ids, [11]);
}

#[test]
fn base_history_bindings_keep_the_complete_result_order() {
    let scope = paste_scope(&[], &[20, 30]);
    let first = component_body(20, "f3d:model:body#1", 3);
    let mut second = component_body(30, "f3d:model:body#2", 3);
    second.body = None;
    second.history_only = true;
    let bindings = [first, second];
    let rows = super::history_bindings(&scope, &BodyRows::new(&bindings)).unwrap();
    assert_eq!(
        rows.iter().map(|row| row.entity_suffix).collect::<Vec<_>>(),
        [20, 30]
    );
    assert!(super::history_bindings(&scope, &BodyRows::new(&bindings[..1])).is_none());
    let mut ambiguous = bindings.to_vec();
    ambiguous.push(bindings[1].clone());
    ambiguous[2].asm_body_key += 1;
    assert!(super::history_bindings(&scope, &BodyRows::new(&ambiguous)).is_none());
}

/// A derived base with its states and, where item 50 owns it, its result body.
fn derived(
    record: u32,
    (previous, state): (i64, i64),
    result: Option<u32>,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record}"),
        DesignFeatureKind::native("Derived Base Feature"),
        record,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(previous);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let located = |value| Located { value, offset: 0 };
    scope.derived_base_owner = result.map(|result| DesignDerivedBaseOwner {
        record_index: located(50),
        repeat_offset: 0,
        result_body: Some(located(result)),
    });
    scope
}

#[test]
fn a_derived_base_whose_frame_states_no_body_results_in_none() {
    let mut scope = derived(20, (6, 6), None);
    assert_eq!(results(&scope, &[]), None);
    scope.derived_base_without_bodies = true;
    assert_eq!(results(&scope, &[]), Some(Vec::new()));
}

#[test]
fn a_released_scope_is_no_producer_and_keeps_the_bodies_that_its_record_names() {
    let mut item = derived(20, (8, 9), None);
    item.linked_scopes = vec![20, 22];
    let scopes = [item, derived(22, (1, 2), Some(89))];
    let timelines = [timeline_in("f3d:Design/BulkStream.dat", &[20, 50])];
    let bindings = [component_body(89, "f3d:model:body#1", 3)];
    let named = vec![body("f3d:model:body#1")];
    for (histories, produced) in [
        (["x", "y"], vec![(20, None), (22, Some(named.clone()))]),
        (["x", "x"], vec![(20, None)]),
    ] {
        let mut order = ordinals(&scopes, crate::design::test_support::order_of(&timelines));
        release_parts(&mut order, &scopes, |id| {
            let at = scopes.iter().position(|scope| scope.id == id)?;
            Some(histories[at])
        });
        let stored = read(
            &scopes,
            crate::design::test_support::order_of(&timelines),
            &order,
            &BodyRows::new(&bindings),
        );
        let producers = stored.producers.iter();
        assert_eq!(
            producers
                .map(|producer| (producer.scope.record_index, producer.results.clone()))
                .collect::<Vec<_>>(),
            produced
        );
        let made = MadeBodies::named(stored);
        assert_eq!(*made.of(&scopes[0].id), Made::Unread);
        assert_eq!(*made.of(&scopes[1].id), Made::Named(named.clone()));
    }
}

/// Items 20 and 21 each link one scope of the group of item 50. The release of
/// the second makes the group the feature of the first.
#[test]
fn a_release_joins_a_derived_base_group_in_the_scope_that_keeps_its_position() {
    let mut items = [derived(20, (8, 9), None), derived(21, (5, 6), None)];
    items[0].linked_scopes = vec![20, 22];
    items[1].linked_scopes = vec![21, 23];
    let [first, second] = items;
    let scopes = [
        first,
        second,
        derived(22, (1, 2), Some(89)),
        derived(23, (2, 3), Some(90)),
    ];
    let timelines = [timeline_in("f3d:Design/BulkStream.dat", &[20, 21, 50])];
    let bindings = [
        component_body(89, "f3d:model:body#1", 3),
        component_body(90, "f3d:model:body#2", 3),
    ];
    let mut order = ordinals(&scopes, crate::design::test_support::order_of(&timelines));
    release_parts(&mut order, &scopes, |id| {
        let at = scopes.iter().position(|scope| scope.id == id)?;
        Some(["x", "y", "z", "y"][at])
    });
    let stored = read(
        &scopes,
        crate::design::test_support::order_of(&timelines),
        &order,
        &BodyRows::new(&bindings),
    );
    let grouped = stored
        .producers
        .iter()
        .map(|producer| {
            let group = producer.group.iter().flatten();
            let members = group.map(|scope| scope.record_index).collect::<Vec<_>>();
            (producer.scope.record_index, members)
        })
        .collect::<Vec<_>>();
    assert_eq!(grouped, [(20, vec![]), (21, vec![]), (22, vec![22, 23])]);
    assert_eq!(
        stored.producers[2].results,
        Some(vec![body("f3d:model:body#1"), body("f3d:model:body#2")])
    );
}
