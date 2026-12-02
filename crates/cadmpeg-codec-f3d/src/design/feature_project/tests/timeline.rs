// SPDX-License-Identifier: Apache-2.0

use crate::design::feature_project::scope_order::ScopeHistoryBinding;
use crate::design::feature_project::scope_order::ScopeHistoryGraph;
use crate::records::feature::scope::DesignParameterScope;
use std::collections::HashMap;

#[test]
fn work_point_history_state_keys_are_history_qualified() {
    let scope_a = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#a",
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        1,
    );
    let scope_b = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#b",
        crate::records::feature::scope::DesignFeatureKind::Fillet,
        2,
    );
    let graph = ScopeHistoryGraph {
        binding: ScopeHistoryBinding::Bound(HashMap::from([
            (scope_a.id.clone(), "f3d:history#a".to_owned()),
            (scope_b.id.clone(), "f3d:history#b".to_owned()),
        ])),
        component_namespaces: HashMap::from([
            (
                scope_a.id.clone(),
                crate::design::feature_project::scope_order::ComponentHistoryNamespace::Aggregate,
            ),
            (
                scope_b.id.clone(),
                crate::design::feature_project::scope_order::ComponentHistoryNamespace::Aggregate,
            ),
        ]),
        scopes_by_state: HashMap::new(),
    };

    assert_ne!(graph.state_key(&scope_a, 7), graph.state_key(&scope_b, 7));
}

#[test]
fn history_state_predecessors_are_component_qualified() {
    let bulk_stream = "Design/BulkStream.dat";
    let stream = format!("f3d:{bulk_stream}");
    let mut first = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#15"),
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        15,
    );
    first
        .try_edit(|draft| {
            draft.history_state_id = Some(7);
        })
        .unwrap();
    let mut local_predecessor = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#22"),
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        22,
    );
    local_predecessor
        .try_edit(|draft| {
            draft.history_state_id = Some(7);
        })
        .unwrap();
    let mut second = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#25"),
        crate::records::feature::scope::DesignFeatureKind::Fillet,
        25,
    );
    second
        .try_edit(|draft| {
            draft.history_state_id = Some(8);
            draft.previous_history_state_id = Some(7);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let scopes = vec![first, local_predecessor.clone(), second.clone()];
    let naming_space = |component_record_index, context_uuid: &str| {
        crate::records::recipes::DesignComponentNamingSpace {
            id: crate::ids::native_design_component_naming_space_id(
                bulk_stream,
                component_record_index,
            ),
            byte_offset: component_record_index,
            component_record_index,
            context_uuid: context_uuid.to_owned().try_into().expect("GUID"),
            context_uuid_offset: component_record_index + 12,
            name: None,
            name_offset: None,
        }
    };
    let naming_spaces = [
        naming_space(10, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"),
        naming_space(20, "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb"),
    ];
    let graph = ScopeHistoryGraph::new(
        &scopes,
        &[],
        &[],
        crate::history::edge_recipe_scope::Sources::default(),
        &naming_spaces,
        &[],
    );

    let predecessor = graph
        .predecessor(&second, |_| true)
        .expect("component-qualified state chain");
    let crate::design::feature_project::scope_order::ScopeHistoryPredecessor::Scope(predecessor) =
        predecessor
    else {
        panic!("component-local predecessor");
    };
    assert_eq!(predecessor.id, local_predecessor.id);
}
