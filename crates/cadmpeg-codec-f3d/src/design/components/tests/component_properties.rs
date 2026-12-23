// SPDX-License-Identifier: Apache-2.0
//! Part numbers and descriptions of component definitions.

use super::{
    guid, two_component_stream, BTreeMap, F3dLossCode, Occurrence, StreamComponents,
    COMPONENT_CONTEXT, ROOT_CONTEXT,
};

fn properties(
    part_number: &str,
    description: Option<&str>,
    unassigned: &[(&str, &str)],
) -> crate::design::decode::component_properties::ComponentProperties {
    crate::design::decode::component_properties::ComponentProperties {
        part_number: Some(part_number.to_owned()),
        description: description.map(str::to_owned),
        unassigned: unassigned
            .iter()
            .map(|(set, name)| ((*set).to_owned(), (*name).to_owned()))
            .collect(),
    }
}

fn stated(model: &cadmpeg_ir::document::Model) -> Vec<(&str, Option<&str>, Option<&str>)> {
    model
        .product_definitions
        .iter()
        .map(|definition| {
            (
                definition.id.as_str(),
                definition.part_number.as_deref(),
                definition.description.as_deref(),
            )
        })
        .collect()
}

/// The model that holds a definition of each context in `defined`, with
/// an occurrence of each context in `placed`.
fn component_model(defined: &[&str], placed: &[&str]) -> cadmpeg_ir::document::Model {
    let id = |context: &str| crate::record_ids::neutral_component_id(&guid(context));
    let mut model = cadmpeg_ir::document::Model::default();
    for context in defined {
        model
            .product_definitions
            .push(super::super::component_definition(id(context), Vec::new()));
    }
    for (ordinal, context) in placed.iter().enumerate() {
        model.occurrences.push(Occurrence::new(
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:test:occurrence#{ordinal}")).unwrap(),
            id(context),
            None,
        ));
    }
    model
}

/// The part numbers that `model` states after each `(record, part number)`
/// of `stored` is stated, and the codes of the losses.
fn state(
    model: &mut cadmpeg_ir::document::Model,
    root: Option<u64>,
    stored: &[(u64, &str)],
) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    let mut components = two_component_stream(root);
    components.values_mut().next().unwrap().properties = stored
        .iter()
        .map(|(record, part_number)| (*record, properties(part_number, None, &[])))
        .collect();
    super::super::state_component_properties(model, &components)
        .into_iter()
        .map(|loss| loss.code)
        .collect()
}

#[test]
fn a_component_definition_and_the_file_root_state_their_stored_properties() {
    let mut components = two_component_stream(Some(276));
    components.values_mut().next().unwrap().properties = BTreeMap::from([
        (159, properties("B-1", Some("Bracket plate"), &[])),
        (276, properties("A-1", Some(""), &[])),
    ]);
    let bracket = crate::record_ids::neutral_component_id(&guid(COMPONENT_CONTEXT));
    let mut model = component_model(&[COMPONENT_CONTEXT], &[COMPONENT_CONTEXT]);
    assert!(super::super::state_component_properties(&mut model, &components).is_empty());
    assert_eq!(
        stated(&model),
        [
            (bracket.as_str(), Some("B-1"), Some("Bracket plate")),
            (crate::tree::file_root_id().as_str(), Some("A-1"), None),
        ]
    );
}

#[test]
fn a_placed_root_component_states_its_properties_on_its_own_definition() {
    let root = crate::record_ids::neutral_component_id(&guid(ROOT_CONTEXT));
    let mut model = component_model(&[ROOT_CONTEXT], &[ROOT_CONTEXT]);
    assert!(state(&mut model, Some(276), &[(276, "A-1")]).is_empty());
    assert_eq!(stated(&model), [(root.as_str(), Some("A-1"), None)]);
}

#[test]
fn the_file_root_also_states_the_properties_of_an_unplaced_root_component() {
    let root = crate::record_ids::neutral_component_id(&guid(ROOT_CONTEXT));
    let mut model = component_model(&[ROOT_CONTEXT], &[]);
    assert!(state(&mut model, Some(276), &[(276, "A-1")]).is_empty());
    assert_eq!(
        stated(&model),
        [
            (root.as_str(), Some("A-1"), None),
            (crate::tree::file_root_id().as_str(), Some("A-1"), None),
        ]
    );
}

#[test]
fn an_only_component_is_the_root_component() {
    let mut components = two_component_stream(None);
    let stream = components.values_mut().next().unwrap();
    stream.roots.retain(|record, _| *record == 276);
    stream.properties = BTreeMap::from([(276, properties("A-1", None, &[]))]);
    let mut model = cadmpeg_ir::document::Model::default();
    assert!(super::super::state_component_properties(&mut model, &components).is_empty());
    assert_eq!(
        stated(&model),
        [(crate::tree::file_root_id().as_str(), Some("A-1"), None)]
    );
}

#[test]
fn an_empty_stored_property_states_no_value_and_no_definition() {
    let mut components = two_component_stream(Some(276));
    components.values_mut().next().unwrap().properties =
        BTreeMap::from([(276, properties("", Some(""), &[]))]);
    let mut model = cadmpeg_ir::document::Model::default();
    assert!(super::super::state_component_properties(&mut model, &components).is_empty());
    assert!(model.product_definitions.is_empty());
}

#[test]
fn stored_properties_that_no_definition_states_are_named_by_a_loss() {
    let unplaced = [F3dLossCode::ComponentPropertiesUnplaced.kind()];
    let mut model = cadmpeg_ir::document::Model::default();
    assert_eq!(state(&mut model, Some(276), &[(159, "B-1")]), unplaced);
    assert_eq!(state(&mut model, None, &[(276, "A-1")]), unplaced);
    let mut two_streams = two_component_stream(Some(276));
    two_streams.values_mut().next().unwrap().properties =
        BTreeMap::from([(276, properties("A-1", None, &[]))]);
    two_streams.insert("f3d:other".to_owned(), StreamComponents::default());
    let losses = super::super::state_component_properties(&mut model, &two_streams);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, unplaced[0]);
    assert!(model.product_definitions.is_empty());
}

#[test]
fn two_records_of_one_definition_keep_the_first_value_and_name_the_other() {
    let mut components = two_component_stream(Some(276));
    let stream = components.values_mut().next().unwrap();
    let shared = stream.roots[&159].clone();
    stream.roots.insert(160, shared);
    stream.properties = BTreeMap::from([
        (159, properties("B-1", None, &[])),
        (160, properties("B-2", Some("Bracket plate"), &[])),
    ]);
    let mut model = component_model(&[COMPONENT_CONTEXT], &[COMPONENT_CONTEXT]);
    let losses = super::super::state_component_properties(&mut model, &components);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::ComponentPropertiesUnplaced.kind()
    );
    assert!(
        losses[0].message.ends_with("record 160"),
        "{}",
        losses[0].message
    );
    assert_eq!(model.product_definitions.len(), 1);
    assert_eq!(
        (stated(&model)[0].1, stated(&model)[0].2),
        (Some("B-1"), Some("Bracket plate"))
    );
}

#[test]
fn unread_and_unassigned_properties_are_named_by_a_loss() {
    let mut components = two_component_stream(Some(276));
    let stream = components.values_mut().next().unwrap();
    stream.unread_properties = 1;
    stream.properties = BTreeMap::from([(
        276,
        properties("", None, &[("BOARD", "Value"), ("", "Finish")]),
    )]);
    let mut model = cadmpeg_ir::document::Model::default();
    let losses = super::super::state_component_properties(&mut model, &components);
    let [unread, unassigned] = losses.as_slice() else {
        panic!("two losses: {losses:?}")
    };
    assert_eq!(unread.code, F3dLossCode::ComponentPropertiesUnread.kind());
    assert_eq!(
        unassigned.code,
        F3dLossCode::ComponentPropertyUnassigned.kind()
    );
    for named in ["\"BOARD\" \"Value\"", "\"\" \"Finish\""] {
        assert!(unassigned.message.contains(named), "{}", unassigned.message);
    }
}
