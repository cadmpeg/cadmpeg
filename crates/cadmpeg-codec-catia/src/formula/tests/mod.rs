// SPDX-License-Identifier: Apache-2.0
//! Formula unit tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::report::decode::CoverageKey;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::{outer_container_in_scope, LegacyModelingScope};
use crate::loss::CatiaLossCode;
use crate::native::CatiaOuterContainerBinding;
use crate::test_support::test_formula::standard_catpart_with_typed_formula_inputs;
use crate::test_support::test_parameters::{stored, Value};
use crate::CatiaCodec;

mod evaluate;
mod knowledge;
mod legacy_admission;
mod product;
mod transfer;

/// A formula input: its symbol, type, name, and value.
type Input<'a> = (&'a str, &'a str, &'a str, f64);

fn decode(bytes: Vec<u8>) -> DecodeResult {
    CatiaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode a formula part")
}

/// Decodes the formula `expression` of the type `result` over `inputs`, with
/// the stored result `output`. The output is the entity after the inputs.
fn decode_formula(
    inputs: &[Input<'_>],
    result: &str,
    output: Option<f64>,
    expression: &str,
) -> DecodeResult {
    decode(standard_catpart_with_typed_formula_inputs(
        3 + u8::try_from(inputs.len()).expect("bounded input count"),
        false,
        inputs,
        result,
        output,
        expression,
    ))
}

/// A value of the type `value_type` as a part states it: a `LENGTH` in
/// millimetres, an `ANGLE` in degrees.
fn value(value_type: &str, stated: f64) -> Value {
    match value_type {
        "LENGTH" => Value::Length(Length::new(stated).unwrap()),
        "ANGLE" => Value::Angle(Angle::new(stated.to_radians()).unwrap()),
        "Real" => Value::Real(FiniteReal::new(stated).unwrap()),
        "Integer" => Value::Integer(format!("{stated}").parse().expect("an integer")),
        other => panic!("no value of type {other}"),
    }
}

fn assert_stored(parameter: &DesignParameter, value_type: &str, stated: f64, case: &str) {
    assert_eq!(stored(parameter), Some(value(value_type, stated)), "{case}");
}

/// The count that opens the message of the loss `code`.
fn loss_count(decoded: &DecodeResult, code: CatiaLossCode) -> Option<usize> {
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == code.kind())?;
    loss.message.split(' ').next()?.parse().ok()
}

fn withheld_formulas(decoded: &DecodeResult) -> Option<usize> {
    loss_count(decoded, CatiaLossCode::HistoryFormulasUntransferred)
}

fn unchecked_formulas(decoded: &DecodeResult) -> Option<usize> {
    loss_count(decoded, CatiaLossCode::HistoryFormulasUnchecked)
}

fn unread_values(decoded: &DecodeResult) -> Option<usize> {
    loss_count(decoded, CatiaLossCode::HistoryParameterValueUnread)
}

fn coverage(report: &impl serde::Serialize, key: CoverageKey) -> usize {
    cadmpeg_test_support::wire::coverage_count(report, key.as_str())
}

fn binding(stream_name: &str) -> CatiaOuterContainerBinding {
    CatiaOuterContainerBinding {
        data_offset: 10,
        ordinal: 2,
        class_name: "CATPrtCont".to_string(),
        base_class: "CATProdCont".to_string(),
        stream_name: stream_name.to_string(),
    }
}

#[test]
fn legacy_parameter_scope_requires_the_exact_modeling_container() {
    let part = binding("part");
    let other_part = binding("other-part");

    assert!(outer_container_in_scope(
        Some(&part),
        LegacyModelingScope::Container(&part)
    ));
    assert!(!outer_container_in_scope(
        Some(&other_part),
        LegacyModelingScope::Container(&part)
    ));
    assert!(!outer_container_in_scope(
        None,
        LegacyModelingScope::Container(&part)
    ));
    assert!(!outer_container_in_scope(
        Some(&part),
        LegacyModelingScope::Unresolved
    ));
}

#[test]
fn legacy_parameter_scope_admits_unbound_fragment_runs() {
    assert!(outer_container_in_scope(
        None,
        LegacyModelingScope::Unbounded
    ));
}
