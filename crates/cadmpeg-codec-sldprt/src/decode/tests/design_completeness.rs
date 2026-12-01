// SPDX-License-Identifier: Apache-2.0
//! Parameter design-completeness audits.

use crate::decode::append_design_losses;
use crate::records::FeatureHistory;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::features::parameters::DesignParameter;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::CadIr;
use std::collections::BTreeMap;

const RECORD: &str = "sldprt:history:feature#0:0";

#[test]
fn incomplete_parameter_semantics_are_reported_as_design_losses() {
    let mut ir = CadIr::empty();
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
        ir.native.namespace_mut(cadmpeg_ir::codec_id!("sldprt")),
    )
    .unwrap();
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#base-parameter").expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 0,
        name: "D0".into(),
        expression: "1mm".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Length(
            Length::new(1.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#parameter").expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 1,
        name: "D1".into(),
        expression: "\"D0@Boss-Extrude1\" + Missing@Sketch1".into(),
        display: None,
        value: None,
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#bare-reference").expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 2,
        name: "D2".into(),
        expression: "D99 + 1".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#malformed-reference").expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 3,
        name: "D3".into(),
        expression: "\"D0@Boss-Extrude1".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    let future = ParameterId::mint("synthetic:test:id#future").expect("identity grammar");
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#forward-reference").expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 4,
        name: "D4".into(),
        expression: "D5".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![
            future.clone()
        ])
        .unwrap(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: future,
        owner: Some(owner.clone()),
        ordinal: 5,
        name: "D5".into(),
        expression: "1".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#omitted-dependency").expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 6,
        name: "D6".into(),
        expression: "D0 + 1mm".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Length(
            Length::new(2.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:id#cached-unsupported-expression")
            .expect("identity grammar"),
        owner: Some(owner.clone()),
        ordinal: 7,
        name: "D7".into(),
        expression: "unsupported(1)".into(),
        display: None,
        value: Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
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
        ir.model.parameters.push(DesignParameter {
            product_definition: None,
            id: ParameterId::mint(format!("synthetic:test:id#identity:{id}"))
                .expect("identity grammar"),
            owner: Some(owner.clone()),
            ordinal,
            name: name.into(),
            expression: "1".into(),
            display: None,
            value: Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
                cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
            )),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: None,
        });
    }
    let mut report = super::empty_report(true);

    append_design_losses(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::test_support::design_read::read_of(&ir),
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
