// SPDX-License-Identifier: Apache-2.0

use crate::history::scope_graph::ScopeHistoryGraph;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

#[test]
fn history_state_predecessors_are_component_qualified() {
    let bulk_stream = "Design/BulkStream.dat";
    let stream = format!("f3d:{bulk_stream}");
    let mut first = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#15"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude,
        15,
    )
    .unwrap();
    first
        .try_edit(|draft| {
            draft.history_state_id = Some(7);
        })
        .unwrap();
    let mut local_predecessor = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#22"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude,
        22,
    )
    .unwrap();
    local_predecessor
        .try_edit(|draft| {
            draft.history_state_id = Some(7);
        })
        .unwrap();
    let mut second = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#25"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Fillet,
        25,
    )
    .unwrap();
    second
        .try_edit(|draft| {
            draft.history_state_id = Some(8);
            draft.previous_history_state_id = Some(7);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let scopes = vec![first, local_predecessor.clone(), second.clone()];
    let naming_space = |component_record_index, context_uuid: &str| {
        cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace {
            id: cadmpeg_f3d_native::ids::native_design_component_naming_space_id(
                bulk_stream,
                component_record_index,
            ),
            byte_offset: component_record_index,
            component_record_index,
            context_uuid: context_uuid.to_owned().try_into().expect("GUID"),
            context_uuid_offset: component_record_index + 12,
            name: None,
            name_offset: None,
            body_context: None,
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
        &[],
    );

    let predecessor = graph
        .predecessor(&second, |_| true)
        .expect("component-qualified state chain");
    let crate::history::scope_graph::ScopeHistoryPredecessor::Scope(predecessor) = predecessor
    else {
        panic!("component-local predecessor");
    };
    assert_eq!(predecessor.id, local_predecessor.id);
}

#[test]
fn cyclic_unlisted_scopes_yield_cyclic_instead_of_error() {
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    let scope = |record_index: u32, current: i64, previous: i64| {
        let mut scope = DesignParameterScope::try_empty(
            &format!("f3d:stream:design-parameter-scope#{record_index}"),
            DesignFeatureKind::Extrude,
            record_index,
        )
        .expect("scope");
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(current);
                draft.previous_history_state_id = Some(previous);
                draft.layout_fixture_tail();
            })
            .expect("state ids");
        scope
    };
    let scopes = [scope(1, 5, 7), scope(2, 7, 5), scope(3, 9, 7)];
    let graph = ScopeHistoryGraph::new(
        &scopes,
        &[],
        &[],
        crate::history::edge_recipe_scope::Sources::default(),
        &[],
        &[],
        &[],
    );
    let predecessor = graph
        .predecessor(&scopes[2], |candidate| candidate.record_index == 3)
        .expect("cycle must not fail decode");
    assert!(matches!(
        predecessor,
        crate::history::scope_graph::ScopeHistoryPredecessor::Cyclic
    ));
}

#[test]
fn a_position_without_references_keeps_the_order_of_a_stream_without_a_timeline() {
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    let scope = |record_index: u32, kind: DesignFeatureKind, ordinal: u32, members: Vec<u32>| {
        let mut scope = DesignParameterScope::try_empty(
            &format!("f3d:stream:design-parameter-scope#{record_index}"),
            kind,
            record_index,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.feature_ordinal = std::num::NonZeroU32::new(ordinal).unwrap();
                draft.reference_members = ReferenceRun::unlocated(members);
                draft.layout_fixture_references();
            })
            .unwrap();
        scope
    };
    let position = |members| scope(3, DesignFeatureKind::native("Position"), 1, members);
    let sketches = [
        scope(1, DesignFeatureKind::Sketch, 2, vec![7]),
        scope(2, DesignFeatureKind::Sketch, 1, vec![7]),
    ];
    let order = |scopes: &[DesignParameterScope]| {
        crate::design::feature_project::scope_order::authored_scope_ordinals_per_stream(
            scopes,
            crate::design::test_support::order_of(&[]),
        )
        .map(|order| {
            let mut order = order
                .into_iter()
                .map(|((_, record), ordinal)| (record, ordinal))
                .collect::<Vec<_>>();
            order.sort_unstable();
            order
        })
    };
    let [first, second] = &sketches;
    assert_eq!(
        order(&[position(Vec::new()), first.clone(), second.clone()]).unwrap(),
        [(1, 1), (2, 0)]
    );
    assert_eq!(order(&[position(Vec::new())]).unwrap(), []);
    assert!(order(&[position(vec![7]), first.clone(), second.clone()]).is_err());
}
