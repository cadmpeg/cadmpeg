// SPDX-License-Identifier: Apache-2.0
//! Dimensions that only the decoder's readings of other records state, and
//! what a CADIR write of them keeps.

use super::*;

use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use crate::test_support::cadir::round_trip;
use crate::test_support::pmi::pmi_semantic_payload;

/// A sketch whose history names no dimension, and a PMI dimension record
/// that states `D1@Sketch1` as 25 mm.
fn sketch_with_pmi_dimension() -> CadIr {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x49,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload(),
    ));
    SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone()
}

#[test]
fn a_dimension_only_a_pmi_record_states_is_a_parameter_of_its_feature() {
    let ir = sketch_with_pmi_dimension();
    let legacy = ir
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "D1")
        .unwrap();
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == legacy.id)
        .expect("the design restates the dimension under the decoder's id");
    assert_eq!(
        parameter.owner,
        Some(ParameterOwner::Feature(
            feature_named(&ir, "Sketch1").id.clone()
        ))
    );
    assert_eq!(
        parameter
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("D1")
    );
    assert_eq!(parameter.kind, ValueKind::Quantity(Quantity::LENGTH));
    assert_eq!(
        parameter.tolerance,
        Some(cadmpeg_ir::design::parameter::Tolerance::Basic)
    );
    let Some(ParameterValue::Number(value)) = &parameter.value else {
        panic!("a length value: {parameter:#?}");
    };
    assert!((value.get() - 25.0).abs() < 1e-9, "{parameter:#?}");
    let ParameterDefinition::Expression(expression) = &parameter.definition else {
        panic!("an expression: {parameter:#?}");
    };
    let Expression::Neutral(Neutral(Node::Number { value, unit })) = expression else {
        panic!("a one-literal expression: {expression:#?}");
    };
    let [factor] = unit.0.as_slice() else {
        panic!("a literal with one unit: {unit:#?}");
    };
    let (quantity, scale) = crate::design_v11::parameters::canonical(factor.symbol).unwrap();
    assert_eq!(quantity, Quantity::LENGTH);
    assert!((value.get() * scale - 25.0).abs() < 1e-9, "{expression:#?}");
    assert_no_design_findings(&ir);

    let read = round_trip(&ir);
    assert_eq!(
        read.design
            .parameters
            .iter()
            .find(|written| written.id == legacy.id),
        Some(parameter)
    );
}

#[test]
fn semantic_dimension_without_basic_flag_states_no_tolerance() {
    let mut payload = pmi_semantic_payload();
    let flag = payload
        .windows(b"isBasic".len())
        .position(|part| part == b"isBasic")
        .unwrap()
        + b"isBasic".len();
    assert_eq!(payload[flag], 0xc3);
    payload[flag] = 0xc2;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(0x49, "Contents/PMISemanticDataDB", &payload));
    let ir = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone();
    assert_eq!(parameter_named(&ir, "D1").tolerance, None);
}

#[test]
fn archive_tolerance_agrees_with_or_conflicts_with_semantic_basic() {
    use crate::carchive::reader::{ParameterRecord, ParameterTolerance, V};
    use crate::records::{FeatureInputLane, FeatureInputScalar, FeatureInputScalarRole};
    use crate::resolved_features::parameter_classes::ConfigurationMap;
    use cadmpeg_ir::design::parameter::Tolerance;
    use std::collections::{BTreeMap, HashMap};

    let ir = sketch_with_pmi_dimension();
    let mut model = ir.model.parameters.clone();
    let source = model.iter_mut().find(|p| p.name == "D1").unwrap();
    source.native_ref = Some("scalar".into());
    let id = source.id.clone();
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: vec![],
        names: vec![],
        scalars: vec![FeatureInputScalar {
            id: "scalar".into(),
            parent: "lane".into(),
            feature_ref: None,
            ordinal: 0,
            offset: 100,
            object_id: 1,
            name: "name".into(),
            value: 0.025.try_into().unwrap(),
            role: FeatureInputScalarRole::Driving,
            operands: vec![],
            archive_class: None,
            archive_object_id: None,
        }],
        relation_bindings: vec![],
        relation_instances: vec![],
        body_selections: vec![],
        edge_selections: vec![],
        surface_selections: vec![],
        generated_surface_identities: vec![],
        references: vec![],
        sketch_entities: vec![],
    };
    for (kind, expected, loss) in [
        (0, Some(Tolerance::Basic), false),
        (1, Some(Tolerance::Basic), false),
        (4, None, true),
    ] {
        let mut map = ConfigurationMap::reconciled(0, &BTreeMap::new());
        map.parameters.push(ParameterRecord {
            class: "moLengthParameter_c".into(),
            name: V::Str("D1".into()),
            value: 0.025,
            at: 90,
            value_at: 100,
            object_id: Some(1),
            tolerance: Some(ParameterTolerance::Values {
                kind,
                limits: [0.001, -0.001],
            }),
        });
        let maps = HashMap::from([("lane".into(), map)]);
        let mut parameters = ir.design.parameters.clone();
        parameters
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap()
            .tolerance = None;
        let note = super::super::super::tolerances::project(
            &model,
            std::slice::from_ref(&lane),
            &maps,
            &mut parameters,
        );
        let projected = parameters.iter().find(|p| p.id == id).unwrap();
        assert_eq!(projected.tolerance, expected);
        assert_eq!(!note.is_empty(), loss);
        assert_eq!(
            projected
                .native_options
                .contains_key(&cadmpeg_ir::codec_name!("sldprt:tolerance")),
            loss
        );
    }
    let mut parameters = ir.design.parameters.clone();
    let parameter = parameters.iter_mut().find(|p| p.id == id).unwrap();
    parameter.kind = ValueKind::Integer;
    parameter.tolerance = None;
    let note =
        super::super::super::tolerances::project(&model, &[], &HashMap::new(), &mut parameters);
    assert!(!note.is_empty());
    assert_eq!(
        parameters.iter().find(|p| p.id == id).unwrap().tolerance,
        None
    );
}

#[test]
fn an_unbound_archive_tolerance_is_reported() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0",
        &crate::test_support::carchive::config_object_stream(),
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &crate::test_support::carchive::toleranced_and_integer_parameters_stream(41, 42),
    ));
    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::DesignParameterToleranceUnread.kind()));
}

/// A dimension that only a `ResolvedFeatures` scalar states keeps the
/// decoder's native reference, the id of that scalar.
#[test]
fn a_dimension_only_a_lane_scalar_states_keeps_its_native_reference() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Fillet Name="Round1" Type="Fillet"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &crate::test_support::history::resolved_features_payload_with_names_relation_and_scalar(
            &[0],
            &["Round1", "D1"],
            "sgPntPntDist",
            0.025,
        ),
    ));
    let ir = decode(&source);
    let legacy = ir
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "D1")
        .unwrap();
    assert!(legacy.native_ref.is_some(), "{legacy:#?}");
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == legacy.id)
        .expect("the design restates the dimension under the decoder's id");
    assert_eq!(parameter.native_ref, legacy.native_ref);
}

/// The decoder's reading of the history may hold a feature the history does
/// not: each parameter still takes its text from the history's record of its
/// own feature.
#[test]
fn a_feature_only_the_reading_holds_leaves_each_parameter_its_own_record_text() {
    let mut ir = decode(&with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Bracket">
            <Extrusion Name="Boss" Type="BossExtrude" id="7">
                <Dimension Name="D1">12.5mm</Dimension>
            </Extrusion>
        </Keywords>"#,
        &[],
    ));
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let histories = native.feature_histories.clone();
    let mut read = histories.clone();
    let boss = read[0]
        .features
        .iter()
        .position(|feature| feature.name == "Boss")
        .unwrap();
    let mut extra = read[0].features[boss].clone();
    extra.id = format!("{}-extra", extra.id);
    extra.name = "Extra".to_owned();
    extra.parameters.clear();
    read[0].features[boss].parameters.insert(
        cadmpeg_core::text::NonBlankString::new("D1".to_owned()).unwrap(),
        "99mm".to_owned(),
    );
    read[0].features.insert(boss, extra);
    let mut empty = read[0].clone();
    empty.id.push_str("-extra");
    empty.features.clear();
    read.insert(0, empty);
    super::super::outside_history::project_from(
        &mut ir,
        &histories,
        &read,
        &native.feature_input_lanes,
        super::super::super::EquationManagers::default(),
    );

    let Some(ParameterValue::Number(value)) = parameter_named(&ir, "D1").value else {
        panic!("a number");
    };
    assert!((value.get() - 12.5).abs() < 1e-9, "{value:?}");
}
