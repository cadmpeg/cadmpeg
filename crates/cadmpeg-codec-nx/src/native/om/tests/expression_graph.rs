// SPDX-License-Identifier: Apache-2.0

use super::super::ExpressionUnit;
use super::{assert_evaluated, parameter_formula};

const TABLE: &str = "nx:test:expression-table#table";
const TABLE_A: &str = "nx:test:expression-table#table-a";
const TABLE_B: &str = "nx:test:expression-table#table-b";

/// A millimeter expression of the one test table, identified by its name.
fn named(name: &str, formula: &str, value: Option<f64>) -> crate::native::om::ParameterFormula {
    parameter_formula(
        &format!("nx:test:expression#{name}"),
        TABLE,
        name,
        ExpressionUnit::Millimeter,
        formula,
        value,
    )
}

#[test]
fn nx_expression_graph_rejects_noncanonical_parameter_tokens() {
    let expressions = vec![
        named("p4", "3", Some(3.0)),
        named("p5", "p4bad + 2", None),
        named("p6", "p4_ + 2", None),
    ];
    assert_evaluated(expressions, &[(1, None), (2, None)]);
}

#[test]
fn nx_expression_graph_evaluates_exact_qualified_dependencies() {
    let expressions = vec![
        named("p7", "3", Some(3.0)),
        named("p7_radius", "5", Some(5.0)),
        named("p8", "p7_radius * 2", None),
        named("p9", "p8 + p7", None),
    ];
    assert_evaluated(expressions, &[(2, Some(10.0)), (3, Some(13.0))]);
}

#[test]
fn nx_expression_graph_substitutes_dependencies_as_atomic_operands() {
    let expressions = vec![
        named("p1", "-2", Some(-2.0)),
        named("p2", "p1^2", None),
        named("p3", "-p1^2", None),
    ];
    assert_evaluated(expressions, &[(1, Some(4.0)), (2, Some(-4.0))]);
}

#[test]
fn nx_expression_graph_scopes_names_to_their_expression_table() {
    let expression = |id, table, name, formula, value| {
        parameter_formula(id, table, name, ExpressionUnit::Millimeter, formula, value)
    };
    let expressions = vec![
        expression("a-p2", TABLE_A, "p2", "5", Some(5.0)),
        expression("a-p3", TABLE_A, "p3", "p2 * 2", None),
        expression("b-p2", TABLE_B, "p2", "7", Some(7.0)),
        expression("b-p3", TABLE_B, "p3", "p2 * 2", None),
    ];
    assert_evaluated(expressions, &[(1, Some(10.0)), (3, Some(14.0))]);
}

#[test]
fn nx_expression_graph_rejects_every_duplicate_name_in_one_table() {
    let expression = |id, table, name, formula, value| {
        parameter_formula(id, table, name, ExpressionUnit::Millimeter, formula, value)
    };
    let expressions = vec![
        expression("a-p1-first", TABLE_A, "p1", "3", Some(3.0)),
        expression("a-p1-second", TABLE_A, "p1", "5", Some(5.0)),
        expression("a-p2", TABLE_A, "p2", "p1 * 2", None),
        expression("b-p1", TABLE_B, "p1", "7", Some(7.0)),
        expression("b-p2", TABLE_B, "p2", "p1 * 2", None),
    ];
    assert_evaluated(
        expressions,
        &[
            (0, None),
            (1, None),
            (2, None),
            (3, Some(7.0)),
            (4, Some(14.0)),
        ],
    );
}

#[test]
fn nx_expression_graph_scopes_equal_names_by_declared_unit() {
    let expression =
        |id, name, unit, formula, value| parameter_formula(id, TABLE, name, unit, formula, value);
    let expressions = vec![
        expression(
            "length-p1",
            "p1",
            ExpressionUnit::Millimeter,
            "5",
            Some(5.0),
        ),
        expression("angle-p1", "p1", ExpressionUnit::Degree, "45", Some(45.0)),
        expression(
            "length-p2",
            "p2",
            ExpressionUnit::Millimeter,
            "p1 * 2",
            None,
        ),
        expression("angle-p2", "p2", ExpressionUnit::Degree, "p1 / 3", None),
    ];
    assert_evaluated(
        expressions,
        &[
            (0, Some(5.0)),
            (1, Some(45.0)),
            (2, Some(10.0)),
            (3, Some(15.0)),
        ],
    );
}

#[test]
fn nx_parameter_uses_group_binding_witnesses_and_record_the_use() {
    use crate::native::features::{feature_parameter_uses, FeatureParameterBinding};

    let binding = |id: &str, operation: &str, slot: u8, offset: u64| FeatureParameterBinding {
        id: id.to_string(),
        operation_label: operation.to_string(),
        input_slot: crate::om::header_references::HeaderSlot::try_from(slot).unwrap(),
        input_block: format!("block-{slot}"),
        reference_ordinal: 0,
        expression_declaration: "declaration".to_string(),
        expression: Some("nx:test:expression#20".to_string()),
        object_id: 20,
        source_offset: offset,
    };
    let uses = {
        feature_parameter_uses(&[
            binding("late", "nx:feature-history:operation-label#1-2", 1, 30),
            binding("early", "nx:feature-history:operation-label#1-2", 0, 20),
            binding("other", "nx:feature-history:operation-label#1-3", 0, 40),
        ])
    };
    assert_eq!(uses.len(), 2);
    assert_eq!(
        uses[0]
            .bindings
            .iter()
            .map(|binding| binding.binding.as_str())
            .collect::<Vec<_>>(),
        ["early", "late"]
    );
    assert_eq!(
        uses[0]
            .bindings
            .iter()
            .map(|binding| binding.source_offset)
            .collect::<Vec<_>>(),
        [20, 30]
    );
}

#[test]
fn nx_feature_parameter_binding_joins_only_resolved_input_references() {
    use crate::native::features::FeatureInputBlock;
    use crate::native::om::DataBlockReference;

    let input = FeatureInputBlock {
        id: "nx:feature-history:input-block#0-7-0".to_string(),
        operation_label: "nx:feature-history:operation-label#0-7".to_string(),
        input_slot: crate::om::header_references::HeaderSlot::Zero,
        object: crate::om::reference_index::FeatureReferenceToken::from_wire(45, &[45]).unwrap(),
        data_block: "nx:om-data-blocks-2:block#45".to_string(),
        source_offset: 700,
    };
    let reference = |ordinal: u32, declaration: Option<&str>| DataBlockReference {
        id: format!("nx:om-data-block-references-2-45:reference#{ordinal}"),
        data_block: input.data_block.clone(),
        ordinal,
        object: crate::om::reference_index::FeatureReferenceToken::from_wire(
            201 + ordinal,
            &[
                0x80,
                u8::try_from(201 + ordinal).expect("fixture value fits u8"),
            ],
        )
        .unwrap(),
        target_record: Some(format!("nx:om-record-directory-0:entry#{ordinal}")),
        target_expression_declaration: declaration.map(str::to_string),
        source_offset: 800 + u64::from(ordinal),
    };
    let references = [
        reference(0, Some("nx:om-expression-declarations-0:declaration#3")),
        reference(1, None),
    ];

    let expression = crate::native::om::ParameterFormula {
        id: "nx:om-entry-9:expression#3".to_string(),
        owner: None,
        declaration: Some("nx:om-expression-declarations-0:declaration#3".to_string()),
        name: crate::om::parameter_name::ParameterName::new("p3".to_string()),
        unit: crate::native::om::ExpressionUnit::Millimeter,
        expression: "12".to_string(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::try_from(12.0).unwrap()),
        cached_value: None,
        source_entry: "/Root/UG_PART/UG_PART".to_string(),
        source_table: cadmpeg_core::text::NonBlankString::new("nx:test:expression-table#table")
            .unwrap(),
        source_offset: 900,
    };
    let bindings = {
        crate::native::features::feature_parameter_bindings(
            std::slice::from_ref(&input),
            &references,
            std::slice::from_ref(&expression),
        )
    };
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0].id,
        "nx:feature-history:parameter-binding#0-7-0-0"
    );
    assert_eq!(bindings[0].input_slot.number(), 0);
    assert_eq!(bindings[0].reference_ordinal, 0);
    assert_eq!(bindings[0].object_id, 201);
    assert_eq!(
        bindings[0].expression_declaration,
        "nx:om-expression-declarations-0:declaration#3"
    );
    assert_eq!(
        bindings[0].expression.as_deref(),
        Some("nx:om-entry-9:expression#3")
    );

    let mut duplicate = expression.clone();
    duplicate.id = "nx:om-entry-9:expression#30".to_string();
    let ambiguous = {
        crate::native::features::feature_parameter_bindings(
            &[input],
            &references,
            &[expression, duplicate],
        )
    };
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].expression, None);
}
