// SPDX-License-Identifier: Apache-2.0
//! Relation expressions of `Formula` entities.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::native::{CatiaNative, CatiaRelationTypeInput, CatiaRelationTypeSignature};
use crate::test_support::test_formula::standard_catpart_with_relation_expression;
use crate::CatiaCodec;

const TYPED: &str = "(#1_ : #In LENGTH) : LENGTH";

fn signature(source: &str) -> Option<CatiaRelationTypeSignature> {
    let native = CatiaNative::decode(&standard_catpart_with_relation_expression("#1_ ", source));
    native.entity_records[0]
        .relation_expression
        .as_ref()
        .expect("the text properties")
        .signature()
}

fn input(parameter: &str, input_type: &str) -> CatiaRelationTypeInput {
    CatiaRelationTypeInput {
        parameter: parameter.to_string(),
        input_type: input_type.to_string(),
    }
}

#[test]
fn a_formula_entity_holds_its_source_text_and_its_type_signature() {
    let native = CatiaNative::decode(&standard_catpart_with_relation_expression(
        "#1_ -2mm", TYPED,
    ));
    let expression = native.entity_records[0]
        .relation_expression
        .as_ref()
        .expect("the text properties");
    assert_eq!(expression.expression.value, "#1_ -2mm");
    assert_eq!(expression.type_signature.value, TYPED);
    assert_eq!(
        expression.signature(),
        Some(CatiaRelationTypeSignature {
            inputs: vec![input("#1_", "LENGTH")],
            outputs: Vec::new(),
            result_type: "LENGTH".to_string(),
        })
    );
    let entries = &native.catalogs[0].entries;
    for text in [&expression.expression, &expression.type_signature] {
        let entry = entries
            .iter()
            .find(|entry| entry.id == text.entry)
            .expect("the selected entry");
        assert_eq!(entry.value, text.value);
    }

    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native.store(&mut namespace).expect("store the expression");
    assert_eq!(CatiaNative::load(&namespace).expect("load it"), native);

    let mut malformed = native;
    malformed.entity_records[0]
        .relation_expression
        .as_mut()
        .expect("the text properties")
        .expression
        .value = "changed".to_string();
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    malformed
        .store(&mut namespace)
        .expect("store malformed relation expression");
    assert!(matches!(
        CatiaNative::load(&namespace),
        Err(cadmpeg_ir::NativeConvertError::InvalidOwner(_))
    ));
}

#[test]
fn a_relation_expression_needs_its_class_and_both_properties() {
    for name in ["Formula", "body", "param"] {
        let mut file = standard_catpart_with_relation_expression("#1_ ", TYPED);
        let at = file
            .windows(name.len())
            .position(|bytes| bytes == name.as_bytes())
            .expect("catalog name");
        file[at] = b'x';
        let native = CatiaNative::decode(&file);
        assert!(
            native.entity_records[0].relation_expression.is_none(),
            "{name}"
        );
    }
}

#[test]
fn an_expression_that_no_relation_applies_names_no_parameter() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_relation_expression("#1_ ", TYPED)),
            &DecodeOptions::default(),
        )
        .expect("decode one relation expression");

    assert!(decoded.ir().design.parameters.is_empty());
    for (key, count) in [
        (crate::coverage::DECODED_RELATION_EXPRESSION_COUNT, 1),
        (crate::coverage::DECODED_TYPED_RELATION_EXPRESSION_COUNT, 1),
        (
            crate::coverage::DECODED_REFERENCED_RELATION_EXPRESSION_COUNT,
            0,
        ),
        (
            crate::coverage::UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT,
            1,
        ),
        (crate::coverage::DECODED_FORMULA_RELATION_COUNT, 0),
        (crate::coverage::TRANSFERRED_PARAMETER_COUNT, 0),
    ] {
        assert_eq!(
            wire::coverage_count(decoded.report(), key.as_str()),
            count,
            "{}",
            key.as_str()
        );
    }
}

#[test]
fn a_signature_keeps_its_typed_inputs_in_order() {
    let typed = signature("(#1_ :  #In LENGTH,#2_ :  #In ANGLE) : Real\n").expect("two inputs");
    assert_eq!(
        typed.inputs,
        [input("#1_", "LENGTH"), input("#2_", "ANGLE")]
    );
    assert_eq!(typed.result_type, "Real");

    let constant = signature("() : LENGTH").expect("no inputs");
    assert!(constant.inputs.is_empty());
    assert_eq!(constant.result_type, "LENGTH");
}

#[test]
fn a_signature_has_exact_outer_whitespace() {
    for source in [
        "( ) : LENGTH",
        "() :  LENGTH",
        "() : LENGTH ",
        "() : LENGTH\n\n",
    ] {
        assert_eq!(signature(source), None, "{source:?}");
    }
}

#[test]
fn a_signature_names_each_input_once_by_a_canonical_symbol() {
    assert_eq!(signature("(#1_ : #In LENGTH,#1_ : #In ANGLE) : Real"), None);
    for symbol in ["value", "#_", "#1", "#1_ /2", "#１_"] {
        assert_eq!(
            signature(&format!("({symbol} : #In LENGTH) : Real")),
            None,
            "{symbol}"
        );
    }
}

#[test]
fn a_signature_can_name_outputs_beside_its_inputs() {
    assert_eq!(
        signature("(#3_ :  #Out LENGTH,#1_ :  #In LENGTH,#2_ :  #In Real) : VoidType\n"),
        Some(CatiaRelationTypeSignature {
            inputs: vec![input("#1_", "LENGTH"), input("#2_", "Real")],
            outputs: vec![input("#3_", "LENGTH")],
            result_type: "VoidType".to_string(),
        })
    );
    assert_eq!(
        signature("(#1_ : #Out LENGTH,#1_ : #In LENGTH) : VoidType"),
        None
    );
    assert_eq!(signature("(#1_ : #Over LENGTH) : VoidType"), None);
}

#[test]
fn a_comment_holds_no_symbol() {
    let symbols = |source| {
        crate::native::relation_symbols(source)
            .into_iter()
            .map(|(_, symbol)| symbol)
            .collect::<Vec<_>>()
    };
    assert_eq!(symbols("/* \"#1_ */ #2_ = \"/*\" + #3_"), ["#2_", "#3_"]);
    assert_eq!(symbols("#1_ /* é #2_"), ["#1_"]);
}
