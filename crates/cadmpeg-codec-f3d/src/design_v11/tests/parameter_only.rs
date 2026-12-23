// SPDX-License-Identifier: Apache-2.0
//! A design whose document holds user parameters and no sketch, feature or
//! construction.

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";

/// A native user parameter record at `at` with the field offsets of a
/// version-7 user parameter. `value` is in database units.
fn user_parameter(
    at: u64,
    ordinal: u32,
    name: &str,
    expression: &str,
    unit: &str,
    value: f64,
) -> serde_json::Value {
    cadmpeg_core::json!({
        "id": format!("{STREAM}:design-parameter#{at}"),
        "byte_offset": at,
        "class_tag": "326",
        "evaluated_value": value,
        "evaluated_value_offset": at + 137,
        "expression": expression,
        "expression_offset": at + 44,
        "family_discriminator": 6,
        "family_discriminator_offset": at + 26,
        "kind": "user",
        "name": name,
        "name_offset": at + 133,
        "record_index": 200 + ordinal,
        "source_kind": "User Parameter",
        "source_kind_offset": at + 67,
        "source_ordinal": ordinal,
        "unit": unit,
        "unit_offset": at + 121,
    })
}

fn text_parameter(at: u64, ordinal: u32, name: &str, text: &str) -> serde_json::Value {
    let mut record = user_parameter(at, ordinal, name, &format!("'{text}'"), "Text", 0.0);
    record["text_value"] = cadmpeg_core::json!(text);
    record["text_value_offset"] = cadmpeg_core::json!(at + 113);
    record
}

/// The design and losses that the projection gives a document holding
/// `records` and nothing else.
fn project(records: Vec<serde_json::Value>) -> (cadmpeg_ir::CadIr, Vec<LossNote>) {
    project_in(Vec::new(), records)
}

/// [`project`] in a model with the product `definitions`.
fn project_in(
    definitions: Vec<cadmpeg_ir::products::ProductDefinition>,
    records: Vec<serde_json::Value>,
) -> (cadmpeg_ir::CadIr, Vec<LossNote>) {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions = definitions;
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let parameters = records
            .into_iter()
            .map(|record| json::from_value(record).unwrap())
            .collect::<Vec<crate::records::parameters::DesignParameter>>();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_parameters", &parameters)
            .unwrap();
        crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
    });
    (ir, losses)
}

fn name(parameter: &cadmpeg_ir::design::parameter::DesignParameter) -> &str {
    parameter.name.as_ref().map_or("", |name| name.as_str())
}

/// Asserts that `ir` passes neutral validation with no error finding.
fn assert_valid(ir: &cadmpeg_ir::CadIr) {
    let report = cadmpeg_ir::validate::validate_neutral(ir).unwrap();
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}

fn unprojected(losses: &[LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::ParameterUnprojected.kind())
        .count()
}

#[test]
fn a_text_user_parameter_of_a_design_with_no_history_is_stated() {
    let (ir, losses) = project(vec![text_parameter(22_203, 1, "tp", "AB")]);
    let [parameter] = ir.design.parameters.as_slice() else {
        panic!("one parameter: {:?}", ir.design.parameters)
    };
    assert_eq!(name(parameter), "tp");
    assert_eq!(parameter.value, Some(ParameterValue::Text("AB".to_owned())));
    assert_eq!(ir.design.scopes.len(), 1);
    assert_eq!(ir.design.scopes[0].definition, parameter.scope);
    assert!(ir.design.features.is_empty());
    assert_eq!(unprojected(&losses), 0, "{losses:?}");
    assert_valid(&ir);
}

#[test]
fn a_length_user_parameter_of_a_design_with_no_history_is_stated() {
    let (ir, losses) = project(vec![user_parameter(22_160, 1, "He", "12 mm", "mm", 1.2)]);
    let [parameter] = ir.design.parameters.as_slice() else {
        panic!("one parameter: {:?}", ir.design.parameters)
    };
    assert_eq!(name(parameter), "He");
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(_))),
        "{:?}",
        parameter.value
    );
    assert_eq!(unprojected(&losses), 0, "{losses:?}");
    assert_valid(&ir);
}

#[test]
fn text_and_length_user_parameters_share_one_design_scope() {
    let (ir, _) = project(vec![
        text_parameter(22_203, 1, "tp", "AB"),
        user_parameter(22_360, 2, "w", "12 mm", "mm", 1.2),
    ]);
    assert_eq!(
        ir.design.parameters.iter().map(name).collect::<Vec<_>>(),
        ["tp", "w"]
    );
    assert_eq!(ir.design.scopes.len(), 1);
    assert_valid(&ir);
}

#[test]
fn a_user_parameter_keeps_its_comment() {
    let mut record = user_parameter(22_160, 1, "He", "12 mm", "mm", 1.2);
    record["comment"] = cadmpeg_core::json!("Height");
    record["comment_offset"] = cadmpeg_core::json!(22_195);
    let (ir, _) = project(vec![record]);
    let [parameter] = ir.design.parameters.as_slice() else {
        panic!("one parameter: {:?}", ir.design.parameters)
    };
    assert_eq!(parameter.comment.as_deref(), Some("Height"));
}

#[test]
fn a_user_parameter_that_references_another_keeps_its_expression() {
    let (ir, losses) = project(vec![
        user_parameter(22_160, 1, "a", "12 mm", "mm", 1.2),
        user_parameter(22_360, 2, "b", "a * 2", "mm", 2.4),
    ]);
    let names = ir.design.parameters.iter().map(name).collect::<Vec<_>>();
    assert_eq!(names, ["a", "b"]);
    let wire = json::to_value(&ir.design.parameters[1])
        .unwrap()
        .to_string();
    assert!(
        wire.contains(&ir.design.parameters[0].id.as_str().to_owned()),
        "{wire}"
    );
    assert_eq!(unprojected(&losses), 0, "{losses:?}");
}

#[test]
fn a_design_with_no_parameter_and_no_history_states_nothing() {
    let (ir, losses) = project(Vec::new());
    assert!(ir.design.parameters.is_empty());
    assert!(ir.design.scopes.is_empty());
    assert_eq!(unprojected(&losses), 0);
}

#[test]
fn a_design_with_a_body_and_no_history_keeps_its_parameters_unstated() {
    let root = super::definition(
        crate::tree::file_root_id().as_str(),
        cadmpeg_ir::products::Storage::Embedded,
        &["f3d:model:body#1"],
    );
    let (ir, _) = project_in(
        vec![root],
        vec![user_parameter(22_160, 1, "He", "12 mm", "mm", 1.2)],
    );
    assert!(ir.design.parameters.is_empty());
    assert!(ir.design.scopes.is_empty());
}
