// SPDX-License-Identifier: Apache-2.0
//! The writes of a decoded design: replay, patch, and generation.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::document::CadIr;
use cadmpeg_test_support::EditableDecodeResult;

use super::parameters::expressions;
use crate::test_support::{box_document, container, CACHED_DESIGN};
use crate::SolidcraftCodec;

pub(super) fn full() -> DecodeOptions {
    DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    }
}

pub(super) fn replayed(bytes: &[u8], request: TargetRequest<'_>) -> Vec<u8> {
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &full())
            .unwrap(),
    );
    let plan = crate::test_support::encoder()
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(request))
        .unwrap();
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    out
}

#[test]
fn an_unedited_container_is_written_back_byte_for_byte() {
    assert_eq!(
        replayed(CACHED_DESIGN, TargetRequest::Inherit),
        CACHED_DESIGN
    );
    let plain = container(&box_document("solidcraft/57"), &[]);
    assert_eq!(replayed(&plain, TargetRequest::Inherit), plain);
}

#[test]
fn an_unedited_plain_json_design_is_written_back_byte_for_byte() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    assert_eq!(replayed(&json, TargetRequest::Inherit), json);
}

#[test]
fn a_bom_prefixed_plain_json_design_decodes_replays_and_patches() {
    let mut bom_json = vec![0xef, 0xbb, 0xbf];
    bom_json.extend(serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap());
    assert_eq!(replayed(&bom_json, TargetRequest::Inherit), bom_json);
    let edited = with_expression(&bom_json, "w", "35 mm");
    assert!(edited.starts_with(&[0xef, 0xbb, 0xbf]));
    assert_eq!(
        expressions(&edited),
        vec![("w".to_owned(), "35 mm".to_owned())]
    );
}

fn plan_bytes(decoded: &EditableDecodeResult, request: TargetRequest<'_>) -> Vec<u8> {
    let plan = crate::test_support::encoder()
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(request))
        .unwrap();
    let TargetRequest::Explicit(expected) = request else {
        panic!("expected an explicit target");
    };
    assert_eq!(plan.report().target().unwrap().as_str(), expected);
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    assert_eq!(super::dialect(&out), expected);
    out
}

fn features(bytes: &[u8]) -> Vec<(String, String)> {
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &full())
            .unwrap(),
    );
    decoded
        .ir()
        .design
        .features
        .iter()
        .map(|feature| {
            (
                feature.name.clone().unwrap_or_default(),
                serde_json::to_string(feature).unwrap(),
            )
        })
        .collect()
}

#[test]
fn an_explicit_dialect_converts_between_the_two_encodings() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&json), &full())
            .unwrap(),
    );
    let packed = plan_bytes(
        &decoded,
        TargetRequest::Explicit("solidcraft:container-1-v87"),
    );
    assert!(packed.starts_with(b"PK"));
    assert_eq!(features(&packed), features(&json));
    assert_eq!(expressions(&packed), expressions(&json));
    let again = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&packed), &full())
            .unwrap(),
    );
    let plain = plan_bytes(&again, TargetRequest::Explicit("solidcraft:json-v87"));
    assert_eq!(features(&plain), features(&json));
}

#[test]
fn a_container_after_other_bytes_is_detected_and_opened() {
    let packed = container(&box_document("solidcraft/57"), &[]);
    let mut prefixed = b"stub".to_vec();
    prefixed.extend_from_slice(&packed);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&SolidcraftCodec, &prefixed),
        cadmpeg_ir::Confidence::High
    );
    assert_eq!(features(&prefixed), features(&packed));
}

#[test]
fn a_source_less_model_is_generated_and_read_back() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&json), &full())
            .unwrap(),
    );
    decoded.ir_mut().source = None;
    let plan = crate::test_support::encoder()
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Inherit))
        .unwrap();
    let mut out = Vec::new();
    plan.write_to(&mut out).unwrap();
    assert!(out.starts_with(b"PK"));
    assert_eq!(features(&out), features(&json));
    assert_eq!(expressions(&out), expressions(&json));
}

#[test]
fn an_unlisted_dialect_is_refused_with_the_catalog() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&json), &full())
            .unwrap(),
    );
    let error = crate::test_support::encoder()
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
                .with_target(TargetRequest::Explicit("solidcraft:json-v56")),
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("solidcraft:container-1-v87"),
        "{error}"
    );
}

#[test]
fn a_feature_without_a_serializer_is_refused_by_name() {
    let mut document = box_document("solidcraft/57");
    document["features"]
        .as_array_mut()
        .unwrap()
        .push(cadmpeg_core::json!({
            "id": 2, "name": "Round", "suppressed": false, "type": "fillet",
            "radius": "1 mm", "edges": [[0.0, 0.0, 2.0]]
        }));
    let json = serde_json::to_vec_pretty(&document).unwrap();
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&json), &full())
            .unwrap(),
    );
    decoded.ir_mut().source = None;
    let error = crate::test_support::encoder()
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Inherit))
        .unwrap_err();
    assert!(error.to_string().contains("Round"), "{error}");
}

/// The inherited write of the decode of `source` after `edit`.
fn edited(
    source: &[u8],
    edit: impl FnOnce(&mut CadIr),
) -> (cadmpeg_ir::report::export::ExportReport, Vec<u8>) {
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(source), &full())
            .unwrap(),
    );
    edit(&mut decoded.ir_mut());
    let mut out = Vec::new();
    let report = crate::test_support::encoder()
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
                .with_target(TargetRequest::Inherit),
        )
        .unwrap()
        .write_to(&mut out)
        .unwrap();
    (report, out)
}

fn dropped(report: &cadmpeg_ir::report::export::ExportReport) -> Vec<&str> {
    report
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "export/edit.dropped")
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn an_edit_that_no_record_holds_keeps_the_source_and_is_reported() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let (report, out) = edited(&json, |ir| {
        ir.source.as_mut().unwrap().attributes.insert(
            cadmpeg_core::nonblank_const!("document_name"),
            "Edited".to_owned(),
        );
    });
    assert_eq!(out, json);
    assert_eq!(dropped(&report).len(), 1, "{:?}", report.losses);
}

/// No generated file is of a dialect before the current one, so the source
/// takes the expression and the report names the other edit.
#[test]
fn an_older_design_takes_an_expression_and_names_the_other_edit() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let mut renamed = String::new();
    let (report, out) = edited(&json, |ir| {
        ir.design.features[0].name = Some("Renamed".into());
        renamed = ir.design.features[0].id.to_string();
        set_expression(ir, "w", "35 mm");
    });
    assert_eq!(super::dialect(&out), super::dialect(&json));
    assert_eq!(expressions(&out), [("w".to_owned(), "35 mm".to_owned())]);
    assert_ne!(features(&out)[0].0, "Renamed");
    let path = format!("design.features[{renamed}].name");
    assert!(
        matches!(dropped(&report)[..], [message] if message.contains(&path)),
        "{:?}",
        report.losses
    );
}

#[test]
fn an_edit_beyond_an_expression_is_written_by_the_generator() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/87")).unwrap();
    let (report, out) = edited(&json, |ir| {
        ir.design.features[0].name = Some("Renamed".into());
    });
    assert_eq!(super::dialect(&out), super::dialect(&json));
    assert_eq!(features(&out)[0].0, "Renamed");
    assert_eq!(dropped(&report), [""; 0]);
    assert!(matches!(
        report.synthesis_cause(),
        Some(cadmpeg_ir::report::export::SynthesisCause::PatchDeclined { reason })
            if reason.contains("].name")
    ));
}

/// Where the generator refuses the document, the source is kept, and the
/// report names the edit and the reason of the generator.
#[test]
fn an_edit_that_the_generator_does_not_write_keeps_the_source_and_names_the_reason() {
    let mut document = box_document("solidcraft/87");
    document["features"]
        .as_array_mut()
        .unwrap()
        .push(cadmpeg_core::json!({
            "id": 2, "name": "Round", "suppressed": false, "type": "fillet",
            "radius": "1 mm", "edges": [[0.0, 0.0, 2.0]]
        }));
    let json = serde_json::to_vec_pretty(&document).unwrap();
    let (report, out) = edited(&json, |ir| {
        ir.design.features[0].name = Some("Renamed".into());
    });
    assert_eq!(out, json);
    assert!(
        matches!(dropped(&report)[..], [message] if message.contains("].name")),
        "{:?}",
        report.losses
    );
    assert!(
        report.notes.iter().any(|note| note.contains("Round")),
        "{:?}",
        report.notes
    );
}

/// The file computes a value from its expression, so a value that the
/// document states beside another expression is not in the file.
#[test]
fn a_value_beside_an_edited_expression_is_not_dropped_silently() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let (report, _) = edited(&json, |ir| {
        set_expression(ir, "w", "35 mm");
        ir.design.parameters[0].value =
            Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
                cadmpeg_ir::scalar::FiniteReal::new(99.0).unwrap(),
            ));
    });
    assert!(
        matches!(dropped(&report)[..], [message] if message.contains("].value")),
        "{:?}",
        report.losses
    );
}

fn set_expression(ir: &mut CadIr, name: &str, expression: &str) {
    for parameter in &mut ir.design.parameters {
        if parameter
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str)
            == Some(name)
        {
            parameter.definition = ParameterDefinition::Expression(Expression::Source {
                dialect: ExpressionDialect::Native(
                    cadmpeg_core::text::NonBlankString::new("solidcraft").unwrap(),
                ),
                tokens: vec![ExpressionToken::Text(expression.to_owned())],
                unplaced: Vec::new(),
            });
        }
    }
}

fn with_expression(bytes: &[u8], name: &str, expression: &str) -> Vec<u8> {
    edited(bytes, |ir| set_expression(ir, name, expression)).1
}

#[test]
fn an_edited_parameter_is_patched_into_a_plain_json_design() {
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    let out = with_expression(&json, "w", "35 mm");
    assert_eq!(
        expressions(&out),
        vec![("w".to_owned(), "35 mm".to_owned())]
    );
    assert!(cadmpeg_core::serde_erase::json::from_slice::<serde_json::Value>(&out).is_ok());
}

#[test]
fn an_edited_container_is_repacked_without_its_stale_cache() {
    let source = crate::test_support::cached_design_editing(|document| {
        document["params"] =
            cadmpeg_core::json!([{"name": "w", "expr": "20 mm", "unit": "mm", "model": false}]);
    });
    let out = with_expression(&source, "w", "35 mm");
    let before = crate::test_support::members(&source);
    let after = crate::test_support::members(&out);
    assert!(before.iter().any(|(name, _)| name.starts_with("cache/")));
    assert!(!after.iter().any(|(name, _)| name.starts_with("cache/")));
    assert_eq!(
        after.len(),
        before
            .iter()
            .filter(|(name, _)| !name.starts_with("cache/"))
            .count()
    );
    assert!(expressions(&out).iter().any(|(_, text)| text == "35 mm"));
}

/// Writes an unedited and an edited container for the native check
/// (`scripts/verify-solidcraft-cli.py`) into `SOLIDCRAFT_WRITE_DIR`.
#[test]
#[ignore = "feeds scripts/verify-solidcraft-cli.py"]
fn write_files_for_the_native_check() {
    type Scenario = (&'static str, fn() -> cadmpeg_ir::document::CadIr);
    let Some(dir) = std::env::var_os("SOLIDCRAFT_WRITE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let source = crate::test_support::cached_design_editing(|document| {
        document["params"] =
            cadmpeg_core::json!([{"name": "w", "expr": "20 mm", "unit": "mm", "model": false}]);
        document["features"][0]["length"] = cadmpeg_core::json!("w");
    });
    std::fs::write(dir.join("source.sc"), &source).unwrap();
    std::fs::write(
        dir.join("edited.sc"),
        with_expression(&source, "w", "35 mm"),
    )
    .unwrap();
    let json = serde_json::to_vec_pretty(&box_document("solidcraft/57")).unwrap();
    std::fs::write(dir.join("source.json.sc"), &json).unwrap();
    std::fs::write(
        dir.join("edited.json.sc"),
        with_expression(&json, "w", "35 mm"),
    )
    .unwrap();
    let scenarios: [Scenario; 14] = super::sketch_writer::native_scenarios();
    for (name, scenario) in scenarios {
        let scenario = scenario();
        let plan = crate::test_support::encoder()
            .plan(
                EncodeInput::new(&scenario, None)
                    .with_target(TargetRequest::Explicit("solidcraft:container-1-v87")),
            )
            .unwrap();
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write(
        dir.join("suppressed-body.sc"),
        super::suppressed_body::suppressed_body_remove(),
    )
    .unwrap();
    let mut formula = box_document("solidcraft/87");
    formula["params"] = cadmpeg_core::json!([
        {"name": "w", "expr": "20 mm", "unit": "mm", "model": false},
        {"name": "len", "expr": "2 * w + 5 mm", "unit": "mm", "model": false}
    ]);
    formula["features"][0]["length"] = cadmpeg_core::json!("len");
    let bytes = serde_json::to_vec(&formula).unwrap();
    let mut formula_ir = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &full())
            .unwrap(),
    );
    let length = formula_ir
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "len")
        })
        .unwrap()
        .id
        .clone();
    let mut ir = formula_ir.ir_mut();
    ir.source = None;
    let cadmpeg_ir::design::feature::FeatureOperation::Primitive(primitive) =
        &mut ir.design.features[0].definition.operation
    else {
        panic!("expected primitive")
    };
    let cadmpeg_ir::design::ops::swept::PrimitiveShape::Box { size } = &mut primitive.shape else {
        panic!("expected box")
    };
    size[0] = Some(cadmpeg_ir::design::dimension::Dimension::Parameter(length));
    drop(ir);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(formula_ir.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:container-1-v87")),
        )
        .unwrap();
    let mut output = Vec::new();
    plan.write_to(&mut output).unwrap();
    std::fs::write(dir.join("formula.sc"), output).unwrap();
    // Generated from the model alone, without its source.
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(&json), &full())
            .unwrap(),
    );
    decoded.ir_mut().source = None;
    for (name, request) in [
        (
            "generated.sc",
            TargetRequest::Explicit("solidcraft:container-1-v87"),
        ),
        (
            "generated.json.sc",
            TargetRequest::Explicit("solidcraft:json-v87"),
        ),
    ] {
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(decoded.ir(), None).with_target(request))
            .unwrap();
        let mut out = Vec::new();
        plan.write_to(&mut out).unwrap();
        std::fs::write(dir.join(name), out).unwrap();
    }
}
