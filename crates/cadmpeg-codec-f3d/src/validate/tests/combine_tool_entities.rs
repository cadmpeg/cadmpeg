// SPDX-License-Identifier: Apache-2.0
//! The tools of a `Combine` that store the entities of their bodies.

use crate::design::test_support::parse_scope_record;
use crate::test_support::combine_lists::{EXTENDED_LENGTH, SCOPE, TARGET};
use crate::validate::parameter_scopes::{combine_tool_entities_hold, combine_tool_places_hold};
use cadmpeg_f3d_native::records::feature::combine::{
    BooleanKind, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
    DesignCombineOperation, DesignCombineToolEntity, DesignCombineToolPlaces, DesignCombineTools,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const CONTEXT: &str = "11111111-1111-1111-1111-111111111111";

fn combine() -> DesignParameterScope {
    let bytes = EXTENDED_LENGTH.bytes();
    let class_tag = std::str::from_utf8(&EXTENDED_LENGTH.class_tag).unwrap();
    let mut scope = parse_scope_record(&bytes, SCOPE, class_tag, 0).expect("Combine scope");
    let mut tools = EXTENDED_LENGTH
        .tools
        .iter()
        .map(|record_index| DesignCombineBodySelection {
            record_index: *record_index,
            external_identity: None,
            legacy_external_identity: None,
            body_node: None,
        });
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("a Combine scope")
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::OperandLists,
        operation: BooleanKind::Cut,
        operation_offset: 0,
        keep_tools: true,
        keep_tools_offset: 0,
        target_record_index: TARGET,
        target_body_node: None,
        tools: DesignCombineTools {
            first: tools.next().unwrap(),
            additional: tools.collect(),
        },
        destination: DesignCombineDestination::default(),
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    scope
}

fn place(keys: &[&str]) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

fn located(group_record_index: u32, source: &[&str]) -> DesignCombineToolPlaces {
    DesignCombineToolPlaces {
        context_id: CONTEXT.to_owned().try_into().unwrap(),
        places: DesignProfilePlaces {
            group_record_index,
            own: place(&[]),
            source: place(source),
        },
    }
}

fn entity((record_index, group_record_index): (u32, u32)) -> DesignCombineToolEntity {
    DesignCombineToolEntity {
        record_index,
        body_entity_suffix: 7301,
        context_id: CONTEXT.to_owned().try_into().unwrap(),
        located: Some(located(group_record_index, &[])),
    }
}

fn hold(entities: &[(u32, u32)]) -> bool {
    let mut scope = combine();
    scope.combine_tool_entities = entities.iter().copied().map(entity).collect();
    combine_tool_entities_hold(&scope)
}

#[test]
fn a_tool_entity_belongs_to_one_tool_and_to_its_operation_record() {
    let [first, second] = EXTENDED_LENGTH.tools else {
        panic!("two tools")
    };
    let own = |tool: &u32| (*tool, *tool - 1);
    assert!(hold(&[own(first), own(second)]));
    assert!(!hold(&[own(first), own(first)]));
    assert!(!hold(&[own(&TARGET)]));
    assert!(!hold(&[(*first, *second - 1)]));
}

#[test]
fn the_places_of_a_tool_belong_to_its_operation_record_and_differ() {
    let [first, second] = EXTENDED_LENGTH.tools else {
        panic!("two tools")
    };
    let hold = |places: &[(u32, &[&str])], entities: &[(u32, u32)]| {
        let mut scope = combine();
        scope.combine_tool_places = places
            .iter()
            .map(|(operation, source)| located(*operation, source))
            .collect();
        scope.combine_tool_entities = entities.iter().copied().map(entity).collect();
        combine_tool_places_hold(&scope)
    };
    let own = |tool: &u32| (*tool - 1, &["1"][..]);
    assert!(hold(&[own(first), own(second)], &[]));
    assert!(hold(&[own(first)], &[(*second, *second - 1)]));
    assert!(!hold(&[own(first)], &[(*first, *first - 1)]));
    assert!(!hold(&[own(first), own(first)], &[]));
    assert!(!hold(&[own(&TARGET)], &[]));
    assert!(!hold(&[(*first, &["1"])], &[]));
    assert!(!hold(&[(*first - 1, &[])], &[]));
}
