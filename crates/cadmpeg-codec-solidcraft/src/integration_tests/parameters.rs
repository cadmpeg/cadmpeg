// SPDX-License-Identifier: Apache-2.0
//! Parameter projection, edits and cache-free generation.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{parse, Expression, ExpressionToken, Neutral};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::EditableDecodeResult;

use super::replay::{full, replayed};
use crate::test_support::{box_document, encoder, members};
use crate::SolidcraftCodec;

use cadmpeg_test_support::design::parameter_named as parameter;

pub(super) fn expressions(bytes: &[u8]) -> Vec<(String, String)> {
    let archive;
    let json = if bytes.starts_with(b"PK") {
        archive = members(bytes);
        archive
            .iter()
            .find(|(name, _)| name == "document.json")
            .unwrap()
            .1
            .as_slice()
    } else {
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
    };
    let document: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(json).unwrap();
    document["params"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parameter| {
            (
                parameter["name"].as_str().unwrap().to_owned(),
                parameter["expr"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn neutral_parameters_recompute_and_patch_only_the_edited_record() {
    let mut document = box_document("solidcraft/87");
    document["params"] = json!([
        {"name":"Depth", "expr":"10 mm", "unit":"mm", "model":false},
        {"name":"Alias", "expr":"=Depth", "unit":"mm", "model":false},
        {"name":"w", "expr":"2 Alias + 1", "unit":"mm", "model":false}
    ]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&bytes), &full())
            .unwrap(),
    );
    let reference = |name: &str| {
        ParameterRef::new(RefTarget::Parameter(
            parameter(decoded.ir(), name).id.clone(),
        ))
    };
    let neutral = |text: &str, refs: &[ParameterRef]| {
        Expression::Neutral(Neutral(parse(text, refs, &[]).unwrap()))
    };
    for (name, expected) in [
        ("Depth", neutral("10[mm]", &[])),
        ("Alias", neutral("$0", &[reference("Depth")])),
        ("w", neutral("2 * $0 + 1[mm]", &[reference("Alias")])),
    ] {
        assert_eq!(
            parameter(decoded.ir(), name).definition,
            ParameterDefinition::Expression(expected)
        );
    }
    let depth = parameter(decoded.ir(), "Depth").id.clone();
    cadmpeg_check::edit::Editor::new(&mut decoded.ir_mut(), &Strictness::default())
        .unwrap()
        .set_parameter_expression(&depth, neutral("20[mm]", &[]))
        .unwrap();
    let width = |ir: &CadIr| {
        let Some(ParameterValue::Number(value)) = &parameter(ir, "w").value else {
            panic!("missing computed width");
        };
        value.get()
    };
    assert_eq!(width(decoded.ir()), 41.0);
    let plan = encoder()
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
                .with_target(TargetRequest::Inherit),
        )
        .unwrap();
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    assert_eq!(
        expressions(&out),
        [
            ("Depth".to_owned(), "20 mm".to_owned()),
            ("Alias".to_owned(), "=Depth".to_owned()),
            ("w".to_owned(), "2 Alias + 1".to_owned()),
        ]
    );
    let reopened = SolidcraftCodec
        .decode(&mut Cursor::new(out), &full())
        .unwrap();
    assert_eq!(width(reopened.ir()), 41.0);

    let mut uncached = reopened.ir().clone();
    uncached.source = None;
    for parameter in &mut uncached.design.parameters {
        parameter.value = None;
    }
    let plan = encoder()
        .plan(
            EncodeInput::new(&uncached, None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    let regenerated = SolidcraftCodec
        .decode(&mut Cursor::new(out), &full())
        .unwrap();
    for name in ["Depth", "Alias", "w"] {
        let actual = parameter(regenerated.ir(), name);
        let expected = parameter(reopened.ir(), name);
        assert_eq!(actual.definition, expected.definition);
        assert_eq!(actual.value, expected.value);
    }
}

#[test]
fn a_native_function_keeps_its_reference_and_text() {
    let mut document = box_document("solidcraft/87");
    document["params"] = json!([
        {"name":"Depth", "expr":"10 mm", "unit":"mm", "model":false},
        {"name":"w", "expr":"hypot(Depth; 5 mm)", "unit":"mm", "model":false}
    ]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let decoded = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &full())
        .unwrap();
    let ParameterDefinition::Expression(Expression::Source {
        tokens, unplaced, ..
    }) = &parameter(decoded.ir(), "w").definition
    else {
        panic!("hypot has no neutral function");
    };
    assert!(unplaced.is_empty());
    assert_eq!(
        tokens,
        &[
            ExpressionToken::Text("hypot(".to_owned()),
            ExpressionToken::Reference(ParameterRef::new(RefTarget::Parameter(
                parameter(decoded.ir(), "Depth").id.clone()
            ))),
            ExpressionToken::Text("; 5 mm)".to_owned()),
        ]
    );
    assert_eq!(replayed(&bytes, TargetRequest::Inherit), bytes);
}

#[test]
fn a_reference_with_no_place_in_the_text_is_stated_as_unplaced() {
    let mut document = box_document("solidcraft/87");
    document["params"] = json!([
        {"name":"Depth", "expr":"10 mm", "unit":"mm", "model":false},
        {"name":"w", "expr":"hypot(2Depth; 5 mm)", "unit":"mm", "model":false}
    ]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let decoded = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &full())
        .unwrap();
    let ParameterDefinition::Expression(Expression::Source {
        tokens, unplaced, ..
    }) = &parameter(decoded.ir(), "w").definition
    else {
        panic!("hypot has no neutral function");
    };
    assert_eq!(
        tokens,
        &[ExpressionToken::Text("hypot(2Depth; 5 mm)".to_owned())]
    );
    assert_eq!(
        unplaced,
        &[ParameterRef::new(RefTarget::Parameter(
            parameter(decoded.ir(), "Depth").id.clone()
        ))]
    );
    assert_eq!(replayed(&bytes, TargetRequest::Inherit), bytes);
}

#[test]
fn unevaluated_parameter_charges_a_loss() {
    let mut document = box_document("solidcraft/87");
    document["params"] = json!([
        {"name": "bad", "expr": "missing + 1", "unit": "mm", "model": false}
    ]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let decoded = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &full())
        .unwrap();
    let param = parameter(decoded.ir(), "bad");
    assert_eq!(param.value, None);
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::ParametersUndecoded.kind()
        }),
        "{:?}",
        decoded.report().losses
    );
    assert_eq!(
        param.kind,
        Some(cadmpeg_ir::design::units::ValueKind::Quantity(
            cadmpeg_ir::design::units::Quantity::LENGTH
        ))
    );
    assert_eq!(
        param.unit,
        Some(cadmpeg_ir::design::units::Unit::from(
            cadmpeg_ir::design::units::UnitSymbol::Mm
        ))
    );
}

#[test]
fn unit_named_parameter_reads_consistently_and_charges_assumption() {
    let mut document = box_document("solidcraft/87");
    document["params"] = json!([
        {"name": "m", "expr": "5", "unit": "", "model": false},
        {"name": "alone", "expr": "m", "unit": "", "model": false},
        {"name": "after_num", "expr": "2 m", "unit": "", "model": false}
    ]);
    let decoded = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &full(),
        )
        .unwrap();
    let value_of = |name: &str| match &parameter(decoded.ir(), name).value {
        Some(ParameterValue::Number(v)) => v.get(),
        other => panic!("unexpected value for {name}: {other:?}"),
    };
    assert_eq!(value_of("alone"), 5.0);
    assert_eq!(value_of("after_num"), 10.0);
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::HistoryUnitParamAssumed.kind()
    }));

    document["params"] = json!([{"name": "len", "expr": "2 mm", "unit": "mm", "model": false}]);
    let plain = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &full(),
        )
        .unwrap();
    assert!(plain.report().losses.iter().all(|loss| {
        loss.code != crate::loss::SolidcraftLossCode::HistoryUnitParamAssumed.kind()
    }));
}

#[test]
fn unparenthesized_minus_before_power_charges_assumption() {
    let mut document = box_document("solidcraft/87");
    document["params"] = json!([{"name": "x", "expr": "-2^2", "unit": "", "model": false}]);
    let decoded = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &full(),
        )
        .unwrap();
    assert_eq!(
        parameter(decoded.ir(), "x").value,
        Some(ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(4.0).unwrap()
        ))
    );
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SolidcraftLossCode::HistoryPowerSignAssumed.kind()
    }));

    for expr in ["(-2)^2", "-(2^2)"] {
        document["params"] = json!([{"name": "x", "expr": expr, "unit": "", "model": false}]);
        let plain = SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
                &full(),
            )
            .unwrap();
        assert!(
            plain.report().losses.iter().all(|loss| {
                loss.code != crate::loss::SolidcraftLossCode::HistoryPowerSignAssumed.kind()
            }),
            "{expr}"
        );
    }
}
