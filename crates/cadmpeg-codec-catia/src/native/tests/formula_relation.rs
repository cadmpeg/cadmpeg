// SPDX-License-Identifier: Apache-2.0
//! Native-namespace tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::test_formula::{
    standard_catpart_with_formula_relation, standard_catpart_with_typed_formula_inputs,
};
use crate::CatiaCodec;

#[test]
fn native_namespace_types_and_validates_formula_relations() {
    let native =
        crate::native::CatiaNative::decode(&standard_catpart_with_formula_relation(0x4f, false));
    let formula = native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation");
    assert_eq!(formula.expression_entity.payload_offset, 1);
    assert_eq!(formula.output_entity.payload_offset, 12);
    assert_eq!(formula.expression_entity.reference.entity_id(), 2);
    assert_eq!(
        formula.expression_entity.reference.entity(),
        Some(native.entity_records[1].id.as_str())
    );
    assert_eq!(
        formula
            .expression_entity
            .reference
            .class_name()
            .map(str::to_owned),
        native
            .object_graphs
            .iter()
            .flat_map(|graph| &graph.records)
            .find(|record| record.entity_id() == Some(2))
            .and_then(|record| record.class_name().map(str::to_owned))
    );
    assert_eq!(formula.output_entity.reference.entity_id(), 79);
    assert_eq!(formula.output_entity.reference.entity(), None);
    let parameter_entity = &native.entity_records[2];
    assert_eq!(
        formula.parameter_dependencies,
        [crate::native::CatiaRelationParameterDependency {
            source_offset: 0,
            symbol: "#1_".to_string(),
            candidates: vec![crate::native::CatiaEntityReference::resolved_or_unresolved(
                parameter_entity.entity_id,
                Some(parameter_entity.id.clone()),
                native
                    .object_graphs
                    .iter()
                    .flat_map(|graph| &graph.records)
                    .find(|record| record.entity_id() == Some(parameter_entity.entity_id))
                    .and_then(|record| record.class_name().map(str::to_owned)),
            )],
        }]
    );

    let mut malformed = native;
    let malformed_output = malformed.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .output_entity
        .reference
        .clone()
        .with_entity_id(2);
    malformed.entity_records[0]
        .formula_relation_mut()
        .expect("complete formula relation")
        .output_entity
        .reference = malformed_output;
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed
        .store(&mut namespace)
        .expect("store malformed formula relation");
    assert!(matches!(
        crate::native::CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));
}

#[test]
fn formula_relation_without_a_relation_expression_binds_no_parameter() {
    let mut file = standard_catpart_with_formula_relation(0x4f, false);
    let role = file
        .windows("param".len())
        .position(|bytes| bytes == b"param")
        .expect("formula parameter role");
    file[role..role + "param".len()].copy_from_slice(b"other");

    let native = crate::native::CatiaNative::decode(&file);
    assert!(native.entity_records[1].relation_expression.is_none());
    assert!(native.entity_records[0]
        .formula_relation()
        .expect("complete relation fields")
        .parameter_dependencies
        .is_empty());
}

#[test]
fn formula_relation_requires_its_class_and_its_output_field() {
    for name in ["RelationExpFct", "expression", "paramout"] {
        let mut file = standard_catpart_with_formula_relation(4, false);
        let at = file
            .windows(name.len())
            .rposition(|bytes| bytes == name.as_bytes())
            .expect("relation schema name");
        file[at] = b'x';
        let native = crate::native::CatiaNative::decode(&file);
        assert!(
            native.entity_records[0].formula_relation().is_none(),
            "{name}"
        );
    }
}

#[test]
fn an_expression_symbol_names_the_listed_input_and_not_an_equal_parameter() {
    let native =
        crate::native::CatiaNative::decode(&standard_catpart_with_formula_relation(0x4f, true));
    let dependency = &native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .parameter_dependencies[0];

    assert_eq!(dependency.symbol, "#1_");
    assert_eq!(
        dependency
            .candidates
            .iter()
            .map(crate::native::CatiaEntityReference::entity_id)
            .collect::<Vec<_>>(),
        [3]
    );
}

#[test]
fn expression_symbols_name_the_inputs_in_their_stored_order() {
    let mut file = standard_catpart_with_typed_formula_inputs(
        5,
        false,
        &[
            ("#1_", "LENGTH", "First", 1.0),
            ("#2_", "LENGTH", "Second", 2.0),
        ],
        "LENGTH",
        Some(3.0),
        "#1_+#2_",
    );
    let ascending = [0x83, 0x81, 0x05, 0x84, 0x81, 0x05, 0x85, 0x81];
    let at = file
        .windows(ascending.len())
        .position(|bytes| bytes == ascending)
        .expect("input list");
    file.swap(at + 3, at + 6);

    let native = crate::native::CatiaNative::decode(&file);
    let relation = native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation");
    assert_eq!(
        relation
            .parameter_dependencies
            .iter()
            .map(|dependency| (
                dependency.symbol.as_str(),
                dependency.candidates[0].entity_id()
            ))
            .collect::<Vec<_>>(),
        [("#1_", 4), ("#2_", 3)]
    );
}

#[test]
fn formula_parameter_dependency_retains_an_unmatched_symbol() {
    let native = crate::native::CatiaNative::decode(&standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        "µ+#2_-2mm",
    ));
    let dependency = &native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .parameter_dependencies[0];

    assert_eq!(dependency.symbol, "#2_");
    assert_eq!(dependency.source_offset, 3);
    assert!(dependency.candidates.is_empty());
}

#[test]
fn formula_parameter_dependencies_exclude_string_literal_contents() {
    let native = crate::native::CatiaNative::decode(&standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "Integer", "Count", 35.0)],
        "String",
        None,
        "\"literal #1_\"+ToString(#1_)",
    ));
    let dependencies = &native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .parameter_dependencies;

    assert_eq!(dependencies.len(), 1);
    assert_eq!(dependencies[0].symbol, "#1_");
    assert_eq!(dependencies[0].source_offset, 23);
    assert_eq!(dependencies[0].candidates.len(), 1);

    let unterminated =
        crate::native::CatiaNative::decode(&standard_catpart_with_typed_formula_inputs(
            4,
            false,
            &[("#1_", "Integer", "Count", 35.0)],
            "String",
            None,
            "\"unterminated #1_",
        ));
    assert!(unterminated.entity_records[0]
        .formula_relation()
        .expect("complete formula relation")
        .parameter_dependencies
        .is_empty());
}

#[test]
fn formula_relation_resolves_bare_expression_symbols() {
    let native = crate::native::CatiaNative::decode(&standard_catpart_with_typed_formula_inputs(
        4,
        false,
        &[("#1_", "LENGTH", "Thickness", 35.0)],
        "LENGTH",
        Some(33.0),
        "#1_-2mm",
    ));

    assert_eq!(
        native.entity_records[0]
            .formula_relation()
            .expect("complete formula relation")
            .parameter_dependencies,
        [crate::native::CatiaRelationParameterDependency {
            source_offset: 0,
            symbol: "#1_".to_string(),
            candidates: vec![crate::native::CatiaEntityReference::resolved_or_unresolved(
                native.entity_records[2].entity_id,
                Some(native.entity_records[2].id.clone()),
                native.object_graphs[0]
                    .records
                    .iter()
                    .find(|record| record.entity_id() == Some(native.entity_records[2].entity_id))
                    .and_then(|record| record.class_name().map(str::to_owned)),
            )],
        }]
    );
}

#[test]
fn identity_zero_is_a_null_formula_output() {
    let bytes = standard_catpart_with_formula_relation(0, false);
    let native = crate::native::CatiaNative::decode(&bytes);
    let formula = native.entity_records[0]
        .formula_relation()
        .expect("complete formula relation");
    assert_eq!(formula.output_entity.reference.entity_id(), 0);
    assert!(formula.output_entity.reference.is_null());
    assert_eq!(formula.output_entity.reference.entity(), None);
    let formula_record = native.object_graphs[0]
        .records
        .iter()
        .find(|record| record.id == native.entity_records[0].object_record)
        .expect("formula object record");
    assert!(formula_record.references.is_empty());

    let decoded = CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode formula with null output");
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_NULL_FORMULA_OUTPUT_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_FORMULA_OUTPUT_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::DECODED_NULL_OBJECT_RECORD_REFERENCE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::UNRESOLVED_OBJECT_RECORD_REFERENCE_COUNT.as_str()
        ),
        0
    );
}
