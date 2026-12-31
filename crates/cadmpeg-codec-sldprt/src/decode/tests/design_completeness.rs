// SPDX-License-Identifier: Apache-2.0
//! Parameter design-completeness audits.

use crate::decode::append_design_losses;
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::DesignRead;
use crate::records::FeatureHistory;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

const RECORD: &str = "sldprt:history:feature#0:0";

#[test]
fn shared_point_restatement_discards_only_the_replaced_relation_annotations() {
    use cadmpeg_ir::{AnnotationBuilder, Exactness};
    let removed =
        mint::<cadmpeg_ir::design::ids::SketchConstraintId>("synthetic:test:constraint#replaced");
    let kept =
        mint::<cadmpeg_ir::design::ids::SketchConstraintId>("synthetic:test:constraint#kept");
    let stream = cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test"));
    let mut builder = AnnotationBuilder::new();
    for id in [&removed, &kept] {
        builder.note(id, &stream, 0, Some("relation"));
        builder.exactness(id, Exactness::Derived);
    }
    let mut annotations = builder.build();
    crate::decode::finish_design_projection(
        &mut CadIr::empty(),
        &mut [],
        &mut annotations,
        &mut [],
        crate::design_v11::Projection {
            left_out_relations: vec![removed.to_string()],
            ..Default::default()
        },
        &mut Vec::new(),
    )
    .unwrap();
    assert!(!annotations.provenance.contains_key(removed.as_str()));
    assert!(!annotations.exactness().contains_key(removed.as_str()));
    assert!(annotations.provenance.contains_key(kept.as_str()));
    assert!(annotations.exactness().contains_key(kept.as_str()));
}

#[test]
fn incomplete_parameter_semantics_are_reported_as_design_losses() {
    let mut ir = CadIr::empty();
    let mut read = DesignRead::default();
    let owner = crate::history::project::neutral_feature_id(RECORD).unwrap();
    let record: crate::records::Feature = json::from_value(cadmpeg_core::json!({
        "id": RECORD, "parent": "sldprt:history:feature-history#0", "ordinal": 0,
        "name": "Boss-Extrude1", "kind": "BossExtrude", "xml_tag": "Extrusion"
    }))
    .unwrap();
    crate::native::SldprtNative {
        feature_histories: vec![FeatureHistory {
            id: "sldprt:history:feature-history#0".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![record],
        }],
        ..crate::native::SldprtNative::default()
    }
    .store(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("sldprt")),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap();
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#base-parameter"),
        owner: Some(owner.clone()),
        ordinal: 0,
        name: "D0".into(),
        expression: "1mm".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(1.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#parameter"),
        owner: Some(owner.clone()),
        ordinal: 1,
        name: "D1".into(),
        expression: "\"D0@Boss-Extrude1\" + Missing@Sketch1".into(),
        display: None,
        value: None,
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#bare-reference"),
        owner: Some(owner.clone()),
        ordinal: 2,
        name: "D2".into(),
        expression: "D99 + 1".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#malformed-reference"),
        owner: Some(owner.clone()),
        ordinal: 3,
        name: "D3".into(),
        expression: "\"D0@Boss-Extrude1".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    let future = mint::<ParameterId>("synthetic:test:id#future");
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#forward-reference"),
        owner: Some(owner.clone()),
        ordinal: 4,
        name: "D4".into(),
        expression: "D5".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
        )),
        dependencies: vec![future.clone()],
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: future,
        owner: Some(owner.clone()),
        ordinal: 5,
        name: "D5".into(),
        expression: "1".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#omitted-dependency"),
        owner: Some(owner.clone()),
        ordinal: 6,
        name: "D6".into(),
        expression: "D0 + 1mm".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(2.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#cached-unsupported-expression"),
        owner: Some(owner.clone()),
        ordinal: 7,
        name: "D7".into(),
        expression: "unsupported(1)".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    for (id, ordinal, name) in [
        ("empty", 8, ""),
        ("shared-a", 9, "Shared"),
        ("shared-b", 10, "Shared"),
        ("ordinal", 10, "Unique"),
    ] {
        read.parameters.push(Parameter {
            id: ParameterId::mint(format!("synthetic:test:id#identity:{id}"))
                .expect("identity grammar"),
            owner: Some(owner.clone()),
            ordinal,
            name: name.into(),
            expression: "1".into(),
            display: None,
            value: Some(ParameterValue::Real(
                cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
            )),
            dependencies: Vec::new(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: None,
        });
    }
    let mut report = super::empty_report(true);

    append_design_losses(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &read,
        &mut report,
    )
    .unwrap();

    assert!(report.losses.iter().any(|loss| {
        loss.message
            == "1 parameter(s) lack an evaluated scalar; 3 parameter expression(s) contain unresolved, ambiguous, or malformed parameter references; 4 parameter expression(s) cannot regenerate a finite typed value; 2 parameter record(s) have dependency edges inconsistent with their expressions; 1 dependency-driven parameter(s) disagree with their evaluated expressions."
    }));
    assert!(report.losses.iter().any(|loss| {
        loss.message
            == "1 parameter record(s) have empty names; 2 parameter record(s) share owner-local names; 2 parameter record(s) share owner-local ordinals."
    }));
}

#[test]
fn direct_native_design_losses_match_append_design_losses() {
    let mut ir = CadIr::empty();
    let owner = crate::history::project::neutral_feature_id(RECORD).unwrap();
    let record: crate::records::Feature = json::from_value(cadmpeg_core::json!({
        "id": RECORD, "parent": "sldprt:history:feature-history#0", "ordinal": 0,
        "name": "Boss-Extrude1", "kind": "BossExtrude", "xml_tag": "Extrusion"
    }))
    .unwrap();
    let native = crate::native::SldprtNative {
        feature_histories: vec![FeatureHistory {
            id: "sldprt:history:feature-history#0".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![record],
        }],
        ..crate::native::SldprtNative::default()
    };
    let mut read = DesignRead::default();
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#direct-param"),
        owner: Some(owner),
        ordinal: 0,
        name: "D1".into(),
        expression: "\"Missing@Sketch1\"".into(),
        display: None,
        value: None,
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    native
        .store(
            &ctx,
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("sldprt")),
            cadmpeg_ir::units::Tolerances::default().linear,
        )
        .unwrap();

    let mut via_reload = super::empty_report(true);
    append_design_losses(&ctx, &ir, &read, &mut via_reload).unwrap();

    let mut direct = super::empty_report(true);
    crate::decode::design_losses(&ctx, &ir, &read, &mut direct, Some(&native)).unwrap();

    assert!(!direct.losses.is_empty());
    assert_eq!(direct.losses, via_reload.losses);
}
