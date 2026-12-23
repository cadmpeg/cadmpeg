// SPDX-License-Identifier: Apache-2.0
//! Formula and relation-program CATPart builders.

use crate::test_support::test_object_graph::{
    catpart_with_catalog, entity_table_record, entity_table_record_with_definition_and_value,
    object_graph_record, paired_object_graph, payload_reference, SeparatorField,
};

const FORMULA_KIND: u8 = 0xa1;
const EXPRESSION_KIND: u8 = 0xa2;
const PARAMETER_KIND: u8 = 0xa3;
const PROGRAM_KIND: u8 = 0xa4;

/// The field of a relation-expression entity whose definition is `prefix`.
fn expression_field(prefix: &[u8]) -> SeparatorField {
    SeparatorField::new(0x04, EXPRESSION_KIND, 1, 4, None).defined_by(prefix)
}

/// The field of a formula entity whose definition is `prefix`.
fn formula_field(prefix: &[u8]) -> SeparatorField {
    SeparatorField::new(0x04, FORMULA_KIND, 1, 4, None).defined_by(prefix)
}

/// The field of a named parameter; its definition holds no schema selector.
fn parameter_field() -> SeparatorField {
    SeparatorField::new(0x04, PARAMETER_KIND, 1, 4, None)
}

/// A definition prefix that names the schema ordinals `first` and `second`.
fn definition_prefix(first: u32, second: u32) -> Vec<u8> {
    let mut definition = vec![0x00, 0x08];
    definition.extend(selector_run([first, second]));
    definition
}

/// One `0x32` schema selector for each ordinal.
fn selector_run(ordinals: impl IntoIterator<Item = u32>) -> Vec<u8> {
    let mut run = Vec::new();
    for ordinal in ordinals {
        push_reference(&mut run, ordinal);
    }
    run
}

/// An entity value that selects `ordinals`.
fn selector_value(ordinals: impl IntoIterator<Item = u32>) -> Vec<u8> {
    let mut value = selector_run(ordinals);
    value.push(0xfe);
    value
}

fn push_reference(payload: &mut Vec<u8>, value: u32) {
    payload.push(0x32);
    payload.extend_from_slice(&value.to_le_bytes());
}

fn push_atom(payload: &mut Vec<u8>, value: u32) {
    payload.push(0x80);
    payload.extend_from_slice(&value.to_le_bytes());
}

/// Payload of a configuration row that names `successor`.
fn configuration_row_payload(successor: u32) -> Vec<u8> {
    let mut payload = Vec::new();
    push_atom(&mut payload, 250);
    push_atom(&mut payload, successor);
    payload.push(0xfe);
    payload
}

/// Appends `suffix` to an entity record that owns a value suffix.
fn with_value_suffix(mut entity: Vec<u8>, suffix: &[u8]) -> Vec<u8> {
    entity[6] = 2;
    entity.extend_from_slice(suffix);
    let entity_len = u32::try_from(entity.len()).expect("bounded entity record");
    entity[2..6].copy_from_slice(&entity_len.to_le_bytes());
    entity
}

/// A named parameter whose suffix holds `value`, or an unset literal.
fn literal_parameter(entity_id: u32, name: u32, binding: u32, value: Option<f64>) -> Vec<u8> {
    let entity = parameter_field().entity_record(entity_id, &selector_value([name, binding]));
    let mut suffix = vec![0x85, 0x96, 0x82, 0x6a];
    match value {
        Some(value) => {
            suffix.push(0xe6);
            suffix.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        None => suffix.push(0xe7),
    }
    suffix.extend_from_slice(&[0x81, 0x52]);
    with_value_suffix(entity, &suffix)
}

/// Entity and object of relation expression 1, whose value selects 6 to `last`.
fn relation_expression_records(last: u32) -> (Vec<u8>, Vec<u8>) {
    let definition = definition_prefix(5, 5);
    let field = expression_field(&definition);
    (
        field.entity_record(1, &selector_value(6..=last)),
        field.object_record(&[0xfe]),
    )
}

/// Payload of a formula that writes `expression` to `output`.
fn formula_payload(formula: u32, expression: u32, output: u32) -> Vec<u8> {
    let mut payload = vec![0xf9, 0x84];
    for entity_id in [formula, expression, output] {
        payload.extend(payload_reference(entity_id));
    }
    payload.extend([0xd1, 0x80, 0xfe]);
    payload
}

pub(crate) fn standard_catpart_with_relation_expression(parameter_role: &str) -> Vec<u8> {
    standard_catpart_with_relation_expression_signature(
        parameter_role,
        "#1_ ",
        "(#1_ : #In LENGTH) : LENGTH",
    )
}

pub(crate) fn standard_catpart_with_relation_expression_signature(
    parameter_role: &str,
    placeholder: &str,
    signature: &str,
) -> Vec<u8> {
    let (entity, object) = relation_expression_records(11);
    let stream = paired_object_graph([entity], &[object]);
    catpart_with_catalog(
        stream,
        &[
            "body",
            placeholder,
            "#1_ /2-2mm",
            parameter_role,
            signature,
            "opened",
            "RelationExpFct",
        ],
    )
}

pub(crate) fn standard_catpart_with_parser_version_relation_expression(
    prefix_role: &str,
    parser_version_role: &str,
) -> Vec<u8> {
    standard_catpart_with_parser_version_relation_expression_roles(
        prefix_role,
        parser_version_role,
        None,
    )
}

pub(crate) fn standard_catpart_with_opened_parser_version_relation_expression(
    prefix_role: &str,
    parser_version_role: &str,
    state_role: &str,
) -> Vec<u8> {
    standard_catpart_with_parser_version_relation_expression_roles(
        prefix_role,
        parser_version_role,
        Some(state_role),
    )
}

fn standard_catpart_with_parser_version_relation_expression_roles(
    prefix_role: &str,
    parser_version_role: &str,
    state_role: Option<&str>,
) -> Vec<u8> {
    let (entity, object) = relation_expression_records(11 + u32::from(state_role.is_some()));
    let stream = paired_object_graph([entity], &[object]);
    let mut entries = vec![
        "body",
        prefix_role,
        "log(min(100,max(20*#1_,#2_)/#2_))/log(100)/2",
        parser_version_role,
        "param",
        "(#1_ : #In LENGTH,#2_ : #In LENGTH) : Real\n",
    ];
    entries.extend(state_role);
    entries.push("RelationExpFct");
    catpart_with_catalog(stream, &entries)
}

pub(crate) fn standard_catpart_with_unprefixed_parser_version_relation_expression(
    parser_version_role: &str,
) -> Vec<u8> {
    let (entity, object) = relation_expression_records(10);
    let stream = paired_object_graph([entity], &[object]);
    catpart_with_catalog(
        stream,
        &[
            "body",
            "360.0*1 deg/#1_",
            parser_version_role,
            "param",
            "(#1_ : #In Integer) : ANGLE\n",
            "RelationExpFct",
        ],
    )
}

pub(crate) fn standard_catpart_with_relation_program_instance(
    program_entity_id: u32,
    repeated_reference_entity_id: u32,
    context_entity_id: u32,
    stored_self_entity_id: u32,
) -> Vec<u8> {
    standard_catpart_with_relation_program_instance_class(
        program_entity_id,
        repeated_reference_entity_id,
        context_entity_id,
        stored_self_entity_id,
        "body",
    )
}

pub(crate) fn standard_catpart_with_relation_program_instance_class(
    program_entity_id: u32,
    repeated_reference_entity_id: u32,
    context_entity_id: u32,
    stored_self_entity_id: u32,
    context_class: &str,
) -> Vec<u8> {
    let mut instance_payload = Vec::new();
    push_reference(&mut instance_payload, 20);
    push_atom(&mut instance_payload, 3);
    push_reference(&mut instance_payload, 21);
    push_atom(&mut instance_payload, 22);
    push_atom(&mut instance_payload, 0x3d7d_031f);
    push_atom(&mut instance_payload, 5);
    push_atom(&mut instance_payload, 89);
    push_atom(&mut instance_payload, 1_127_154_762);
    push_reference(&mut instance_payload, 23);
    push_atom(&mut instance_payload, repeated_reference_entity_id);
    push_reference(&mut instance_payload, 25);
    push_atom(&mut instance_payload, 2);
    push_reference(&mut instance_payload, repeated_reference_entity_id);
    push_reference(&mut instance_payload, context_entity_id);
    push_atom(&mut instance_payload, 2);
    push_reference(&mut instance_payload, 21);
    push_atom(&mut instance_payload, program_entity_id);
    push_reference(&mut instance_payload, 27);
    push_atom(&mut instance_payload, stored_self_entity_id);
    instance_payload.push(0xfe);

    standard_catpart_with_relation_program_records(
        entity_table_record(2),
        object_graph_record(&[0x12, 0x8a, 0x80], &instance_payload),
        context_class,
    )
}

pub(crate) fn standard_catpart_with_lead54_relation_program_instance(
    program_entity_id: u32,
    repeated_reference_entity_id: u32,
    trailing_entity_id: u32,
    stored_self_entity_id: u32,
) -> Vec<u8> {
    standard_catpart_with_lead54_relation_program_instance_class(
        program_entity_id,
        repeated_reference_entity_id,
        trailing_entity_id,
        stored_self_entity_id,
        "body",
    )
}

pub(crate) fn standard_catpart_with_lead54_relation_program_instance_class(
    program_entity_id: u32,
    repeated_reference_entity_id: u32,
    trailing_entity_id: u32,
    stored_self_entity_id: u32,
    context_class: &str,
) -> Vec<u8> {
    let mut instance_payload = Vec::new();
    push_atom(&mut instance_payload, 244);
    push_atom(&mut instance_payload, 2);
    push_reference(&mut instance_payload, 5);
    push_atom(&mut instance_payload, program_entity_id);
    push_atom(&mut instance_payload, 2_142_008_808);
    push_atom(&mut instance_payload, 247);
    push_atom(&mut instance_payload, repeated_reference_entity_id);
    push_reference(&mut instance_payload, 20);
    push_atom(&mut instance_payload, stored_self_entity_id);
    push_atom(&mut instance_payload, 249);
    push_atom(&mut instance_payload, 2);
    push_reference(&mut instance_payload, repeated_reference_entity_id);
    push_reference(&mut instance_payload, 21);
    push_atom(&mut instance_payload, 2);
    push_reference(&mut instance_payload, 5);
    push_atom(&mut instance_payload, trailing_entity_id);
    push_atom(&mut instance_payload, 129);
    instance_payload.push(0xfe);

    let field = SeparatorField::new(0x54, PROGRAM_KIND, 2, 0, Some(1));
    standard_catpart_with_relation_program_records(
        field.entity_record(2, &[]),
        field.object_record(&instance_payload),
        context_class,
    )
}

/// Entity 1 is a relation expression of class `context_class`.
fn standard_catpart_with_relation_program_records(
    instance_entity: Vec<u8>,
    instance_object: Vec<u8>,
    context_class: &str,
) -> Vec<u8> {
    let (entity, object) = relation_expression_records(11);
    let stream = paired_object_graph([entity, instance_entity], &[object, instance_object]);
    catpart_with_catalog(
        stream,
        &[
            context_class,
            "Boolean",
            "log(min(100,max(20*#1_,#2_)/#2_))/log(100)/2",
            "ParserVersion",
            "param",
            "(#1_ : #In LENGTH,#2_ : #In LENGTH) : Real\n",
            "RelationExpFct",
        ],
    )
}

pub(crate) fn standard_catpart_with_configuration_incidences(
    configuration_schema_ordinal: u32,
    second_configuration_entity_id: u32,
    row_successor_entity_id: u32,
) -> Vec<u8> {
    let mut configuration_payload = Vec::new();
    push_reference(&mut configuration_payload, configuration_schema_ordinal);
    push_atom(&mut configuration_payload, 2);
    push_reference(&mut configuration_payload, second_configuration_entity_id);
    push_atom(&mut configuration_payload, 129);
    configuration_payload.push(0xfe);
    let row_payload = configuration_row_payload(row_successor_entity_id);

    let definition = definition_prefix(5, 5);
    let value = selector_value(9..=14);
    let stream = paired_object_graph(
        [
            entity_table_record_with_definition_and_value(5, &definition, &value),
            entity_table_record(6),
            entity_table_record(7),
        ],
        &[
            object_graph_record(&[0x12, 0x87, 0x85], &configuration_payload),
            object_graph_record(&[0x12, 0x87, 0x86], &row_payload),
            object_graph_record(&[0x12, 0x87, 0x87], &[0xfe]),
        ],
    );
    catpart_with_catalog(
        stream,
        &[
            "body",
            "Configuration",
            "configrow",
            "body",
            "Boolean",
            "log(min(100,max(20*#1_,#2_)/#2_))/log(100)/2",
            "ParserVersion",
            "param",
            "(#1_ : #In LENGTH,#2_ : #In LENGTH) : Real\n",
            "RelationExpFct",
            "opened",
        ],
    )
}

pub(crate) fn standard_catpart_with_schema_configuration_row_chain() -> Vec<u8> {
    let stream = paired_object_graph(
        (5..=11).map(entity_table_record),
        &[
            object_graph_record(&[0x12, 0x89, 0x85], &configuration_row_payload(7)),
            object_graph_record(&[0x12, 0x89, 0x86], &[0xfe]),
            object_graph_record(&[0x12, 0x89, 0x85], &configuration_row_payload(9)),
            object_graph_record(&[0x12, 0x89, 0x86], &[0xfe]),
            object_graph_record(&[0x12, 0x89, 0x85], &configuration_row_payload(11)),
            object_graph_record(&[0x12, 0x89, 0x86], &[0xfe]),
            object_graph_record(&[0x12, 0x89, 0x86], &[0xfe]),
        ],
    );
    catpart_with_catalog(stream, &["body", "configrow", "body"])
}

pub(crate) fn standard_catpart_with_schema_field_roles(
    value_selectors: &[u32],
    assignments: &[(u32, u32)],
    target_class: &str,
) -> Vec<u8> {
    let definition = definition_prefix(9, 9);
    let value = selector_value(value_selectors.iter().copied());
    let mut source_payload = Vec::new();
    for (selector, target) in assignments {
        push_reference(&mut source_payload, *selector);
        push_atom(&mut source_payload, *target);
    }
    source_payload.push(0xfe);
    let row_payload = configuration_row_payload(7);
    let mut entities = vec![entity_table_record_with_definition_and_value(
        4,
        &definition,
        &value,
    )];
    entities.extend((5..=7).map(entity_table_record));
    let stream = paired_object_graph(
        entities,
        &[
            object_graph_record(&[0x12, 0x84, 0x84], &source_payload),
            object_graph_record(&[0x12, 0x84, 0x85], &row_payload),
            object_graph_record(&[0x12, 0x84, 0x86], &[0xfe]),
            object_graph_record(&[0x12, 0x84, 0x87], &[0xfe]),
        ],
    );
    catpart_with_catalog(
        stream,
        &[
            "body",
            "configrow",
            target_class,
            "body",
            "_FirstRole",
            "_SecondRole",
        ],
    )
}

pub(crate) fn standard_catpart_with_parameter_value(suffix: &[u8]) -> Vec<u8> {
    standard_catpart_with_two_selector_value("Thickness", "#1_ /2", suffix)
}

pub(crate) fn standard_catpart_with_two_selector_value(
    first: &str,
    second: &str,
    suffix: &[u8],
) -> Vec<u8> {
    let value = selector_value([5, 6]);
    let field = parameter_field();
    let entity = with_value_suffix(field.entity_record(1, &value), suffix);
    let stream = paired_object_graph([entity], &[field.object_record(&[0xfe])]);
    catpart_with_catalog(stream, &[first, second])
}

pub(crate) fn standard_catpart_with_range_interval(encoded_range: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut value = vec![0x32, 5, 0, 0, 0];
    value.extend_from_slice(encoded_range);
    let field = parameter_field();
    let entity = with_value_suffix(field.entity_record(1, &value), suffix);
    let stream = paired_object_graph([entity], &[field.object_record(&[0xfe])]);
    catpart_with_catalog(stream, &["Range"])
}

pub(crate) fn standard_catpart_with_definition_value(
    definition: &[u8],
    value: &[u8],
    suffix: &[u8],
) -> Vec<u8> {
    let records = [object_graph_record(&[0x16, 0x84, 0x81, 0x81], &[0xfe])];
    let entity = with_value_suffix(
        entity_table_record_with_definition_and_value(1, definition, value),
        suffix,
    );
    let stream = paired_object_graph([entity], &records);
    catpart_with_catalog(stream, &["Thickness"])
}

pub(crate) fn standard_catpart_with_definition_chain_value(suffix: &[u8]) -> Vec<u8> {
    standard_catpart_with_definition_chain_type("Real", suffix)
}

pub(crate) fn standard_catpart_with_definition_chain_type(
    value_type: &str,
    suffix: &[u8],
) -> Vec<u8> {
    let definition = definition_prefix(5, 6);
    let records = [object_graph_record(&[0x16, 0x84, 0x81, 0x81], &[0xfe])];
    let entity = with_value_suffix(
        entity_table_record_with_definition_and_value(1, &definition, &[0xfe]),
        suffix,
    );
    let stream = paired_object_graph([entity], &records);
    catpart_with_catalog(stream, &["FeatureFEDGE", value_type])
}

pub(crate) fn standard_catpart_with_unassigned_definition_chain_value() -> Vec<u8> {
    let definition = definition_prefix(5, 6);
    let records = [object_graph_record(
        &[0x16, 0x84, 0x80, 66, 23, 0, 0, 0x80, 0x81, 25, 0, 0],
        &[0xfe],
    )];
    let entity = with_value_suffix(
        entity_table_record_with_definition_and_value(1, &definition, &[0xfe]),
        &[0x84, 0x88, 0x82, 0x32, 5, 0, 0, 0, 0xe7],
    );
    let stream = paired_object_graph([entity], &records);
    catpart_with_catalog(stream, &["FeatureFEDGE", "Real"])
}

pub(crate) fn standard_catpart_with_two_definition_chain_values() -> Vec<u8> {
    let definition = definition_prefix(5, 6);
    let suffix = |value: u8| [0x84, 0x88, 0x82, 0x32, 5, 0, 0, 0, 0x80 + value];
    let entities = [(1_u32, 1_u8), (2_u32, 2_u8)].map(|(entity_id, value)| {
        with_value_suffix(
            entity_table_record_with_definition_and_value(entity_id, &definition, &[0xfe]),
            &suffix(value),
        )
    });
    let stream = paired_object_graph(
        entities,
        &[
            object_graph_record(&[0x16, 0x84, 0x81, 0x81], &[0xfe]),
            object_graph_record(&[0x16, 0x84, 0x82, 0x81], &[0xfe]),
        ],
    );
    catpart_with_catalog(stream, &["FeatureFEDGE", "Real"])
}

pub(crate) fn standard_catpart_with_formula_relation(
    parameter_entity_id: u8,
    duplicate_binding: bool,
) -> Vec<u8> {
    standard_catpart_with_typed_formula_relation(
        parameter_entity_id,
        duplicate_binding,
        "LENGTH",
        "LENGTH",
        35.0,
        33.0,
        "#1_ /2-2mm",
    )
}

pub(crate) fn standard_catpart_with_typed_formula_relation(
    parameter_entity_id: u8,
    duplicate_binding: bool,
    input_type: &str,
    result_type: &str,
    input_value: f64,
    output_value: f64,
    source_expression: &str,
) -> Vec<u8> {
    standard_catpart_with_typed_formula_inputs(
        parameter_entity_id,
        duplicate_binding,
        &[("#1_", input_type, "Thickness", "#1_ /2", input_value)],
        result_type,
        Some(output_value),
        source_expression,
    )
}

pub(crate) fn standard_catpart_with_typed_formula_inputs(
    parameter_entity_id: u8,
    duplicate_binding: bool,
    inputs: &[(&str, &str, &str, &str, f64)],
    result_type: &str,
    output_value: Option<f64>,
    source_expression: &str,
) -> Vec<u8> {
    standard_catpart_with_typed_formula_inputs_and_object_payload(
        parameter_entity_id,
        duplicate_binding,
        inputs,
        result_type,
        output_value,
        source_expression,
        (&[0xfe], None),
    )
}

pub(crate) fn standard_catpart_with_typed_formula_inputs_and_object_payload(
    parameter_entity_id: u8,
    duplicate_binding: bool,
    inputs: &[(&str, &str, &str, &str, f64)],
    result_type: &str,
    output_value: Option<f64>,
    source_expression: &str,
    input_options: (&[u8], Option<usize>),
) -> Vec<u8> {
    let (input_object_payload, unset_input_index) = input_options;
    assert!(!duplicate_binding || !inputs.is_empty());
    let formula_definition = definition_prefix(5, 5);
    let expression_definition = definition_prefix(6, 6);
    let formula = formula_field(&formula_definition);
    let expression = expression_field(&expression_definition);
    let mut entities = vec![
        formula.entity_record(1, &[0xfe]),
        expression.entity_record(2, &selector_value(7..=12)),
    ];
    for (index, (_, _, _, _, value)) in inputs.iter().enumerate() {
        let entity_id = 3 + u8::try_from(index).expect("bounded input count");
        let name_ordinal = 13 + 2 * u32::try_from(index).expect("bounded input count");
        entities.push(literal_parameter(
            entity_id.into(),
            name_ordinal,
            name_ordinal + 1,
            (unset_input_index != Some(index)).then_some(*value),
        ));
    }
    if duplicate_binding {
        let entity_id = 3 + u8::try_from(inputs.len()).expect("bounded input count");
        entities.push(literal_parameter(
            entity_id.into(),
            13_u32,
            14_u32,
            Some(inputs[0].4),
        ));
    }
    let output_entity_id =
        3 + u8::try_from(inputs.len()).expect("bounded input count") + u8::from(duplicate_binding);
    let output_name_ordinal = 13 + 2 * u32::try_from(inputs.len()).expect("bounded input count");
    entities.push(literal_parameter(
        output_entity_id.into(),
        output_name_ordinal,
        output_name_ordinal + 1,
        output_value,
    ));
    let empty_parameter = parameter_field().object_record(&[0xfe]);
    let mut records = vec![
        formula.object_record(&formula_payload(1, 2, parameter_entity_id.into())),
        expression.object_record(&[0xfe]),
    ];
    records.extend(
        inputs
            .iter()
            .map(|_| parameter_field().object_record(input_object_payload)),
    );
    if duplicate_binding {
        records.push(empty_parameter.clone());
    }
    records.push(empty_parameter);
    let stream = paired_object_graph(entities, &records);
    let input_signature = inputs
        .iter()
        .map(|(symbol, input_type, _, _, _)| format!("{symbol} : #In {input_type}"))
        .collect::<Vec<_>>()
        .join(",");
    let type_signature = format!("({input_signature}) : {result_type}");
    let mut catalog = vec![
        "Formula".to_string(),
        "body".to_string(),
        inputs
            .first()
            .map_or_else(String::new, |input| format!("{} ", input.0)),
        source_expression.to_string(),
        "param".to_string(),
        type_signature,
        "opened".to_string(),
        "RelationExpFct".to_string(),
    ];
    for (_, _, name, binding, _) in inputs {
        catalog.push((*name).to_string());
        catalog.push((*binding).to_string());
    }
    catalog.push("Result".to_string());
    catalog.push("#result_ /1".to_string());
    catpart_with_catalog(
        stream,
        &catalog.iter().map(String::as_str).collect::<Vec<_>>(),
    )
}

#[derive(Clone, Copy)]
pub(crate) enum FormulaChainCase {
    Linear,
    Cyclic,
    DuplicateTerminal,
    DuplicateIntermediate,
    IncompatibleDownstream,
    AmbiguousIntermediateWithIncompatibleDownstream,
    /// The intermediate and final parameters store `E7` literals.
    LiteralOutputs,
}

pub(crate) fn standard_catpart_with_formula_chain(case: FormulaChainCase) -> Vec<u8> {
    let cyclic = matches!(case, FormulaChainCase::Cyclic);
    let literal_outputs = matches!(case, FormulaChainCase::LiteralOutputs);
    let duplicate_terminal = matches!(case, FormulaChainCase::DuplicateTerminal);
    let duplicate_intermediate = matches!(
        case,
        FormulaChainCase::DuplicateIntermediate
            | FormulaChainCase::AmbiguousIntermediateWithIncompatibleDownstream
    );
    let incompatible_downstream = matches!(
        case,
        FormulaChainCase::IncompatibleDownstream
            | FormulaChainCase::AmbiguousIntermediateWithIncompatibleDownstream
    );
    let (formula_definition, expression_definition) =
        (definition_prefix(5, 5), definition_prefix(6, 6));
    let formula = formula_field(&formula_definition);
    let expression = expression_field(&expression_definition);
    let formula_object = |formula_id: u32, expression_id: u32, output_id: u32| {
        formula.object_record(&formula_payload(formula_id, expression_id, output_id))
    };
    let expression_object = || expression.object_record(&[0xfe]);
    let parameter_object = || parameter_field().object_record(&[0xfe]);

    let mut entities = vec![
        formula.entity_record(1, &[0xfe]),
        expression.entity_record(2, &selector_value([7, 8, 9, 10, 11, 12])),
        literal_parameter(3, 13, 14, Some(1.0)),
        literal_parameter(
            4,
            15,
            16,
            (!literal_outputs).then_some(if cyclic { 3.0 } else { 2.0 }),
        ),
        formula.entity_record(5, &[0xfe]),
        expression.entity_record(
            6,
            &selector_value(if duplicate_terminal {
                [7, 8, 9, 10, 11, 12]
            } else {
                [17, 18, 9, 19, 11, 12]
            }),
        ),
        literal_parameter(7, 20, 21, (!literal_outputs).then_some(3.0)),
    ];
    let mut objects = vec![
        formula_object(1, 2, 4),
        expression_object(),
        parameter_object(),
        parameter_object(),
        formula_object(5, 6, if duplicate_terminal { 4 } else { 7 }),
        expression_object(),
        parameter_object(),
    ];
    if duplicate_intermediate {
        entities.push(formula.entity_record(8, &[0xfe]));
        entities.push(expression.entity_record(9, &selector_value([7, 8, 9, 10, 11, 12])));
        objects.extend([formula_object(8, 9, 4), expression_object()]);
    }
    let stream = paired_object_graph(entities, &objects);
    let first_expression = if cyclic { "#3_ /4" } else { "#1_ /2+1mm" };
    let first_placeholder = if cyclic { "#3_ " } else { "#1_ " };
    let first_signature = if cyclic {
        "(#3_ : #In LENGTH) : LENGTH"
    } else {
        "(#1_ : #In LENGTH) : LENGTH"
    };
    let catalog = vec![
        "Formula",
        "body",
        first_placeholder,
        first_expression,
        "param",
        first_signature,
        "opened",
        "RelationExpFct",
        "Input",
        "#1_ /2",
        "Intermediate",
        "#2_ /3",
        "#2_ ",
        if cyclic {
            "#2_ /3"
        } else if incompatible_downstream {
            "#2_ /3+1"
        } else {
            "#2_ /3+1mm"
        },
        if incompatible_downstream {
            "(#2_ : #In Real) : Real"
        } else {
            "(#2_ : #In LENGTH) : LENGTH"
        },
        "Final",
        "#3_ /4",
    ];
    catpart_with_catalog(stream, &catalog)
}
