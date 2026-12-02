// SPDX-License-Identifier: Apache-2.0
use crate::examples::unit_cube;
use crate::features::parameters::ConfigurationEvaluation;
use crate::features::selections::DistinctMembers;
use crate::math::Point3;
use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;

#[test]
fn configuration_body_membership_round_trips() {
    use crate::features::parameters::{DesignConfiguration, DesignParameter};
    use crate::features::{ConfigurationId, ParameterId};
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let configuration_id =
        ConfigurationId::mint("synthetic:test:configuration#0").expect("identity grammar");
    let parameter_id =
        ParameterId::mint("synthetic:test:parameter#width").expect("identity grammar");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: parameter_id.clone(),
        owner: None,
        ordinal: 0,
        name: "width".into(),
        expression: "10 mm".into(),
        display: None,
        value: None,
        dependencies: DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.configurations.push(DesignConfiguration {
        id: configuration_id.clone(),
        ordinal: 0,
        active: false,
        source_index: Some(7),
        name: Some("Default".to_string()),
        material: None,
        properties: BTreeMap::new(),
        parameter_overrides: BTreeMap::from([(parameter_id.clone(), "25 mm".into())]),
        bodies: Some(
            crate::features::selections::DistinctMembers::try_from(vec![body.clone()]).unwrap(),
        ),
        parameter_values: BTreeMap::new(),
        feature_states: BTreeMap::new(),
        native_ref: None,
    });
    ir.finalize();
    crate::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .is_ok());
    let round_trip: crate::features::parameters::DesignConfiguration =
        json::from_value(json::to_value(&ir.model.configurations[0]).unwrap()).unwrap();
    assert_eq!(
        round_trip.bodies.as_deref(),
        Some([body.clone()].as_slice())
    );
    assert_eq!(round_trip.parameter_overrides[&parameter_id], "25 mm");
}

#[test]
fn configuration_name_preserves_resolution_state() {
    use crate::features::parameters::DesignConfiguration;

    let unresolved = cadmpeg_core::json!({
        "id": "synthetic:test:configuration#0",
        "ordinal": 0,
        "active": false,
        "properties": {},
        "parameter_overrides": {},
        "parameter_values": {},
        "feature_states": {}
    });
    let configuration: DesignConfiguration =
        json::from_value(unresolved.clone()).expect("unresolved configuration");
    assert_eq!(configuration.name, None);
    assert!(!configuration.active);

    let encoded = json::to_value(&configuration).expect("unresolved configuration");
    assert!(encoded.get("name").is_none());
    assert_eq!(encoded, unresolved);

    // The absent key is the one spelling of an unresolved name; a stated null
    // is refused by name, and so is a stated null body list.
    for key in ["name", "bodies"] {
        let mut stated_null = unresolved.clone();
        stated_null[key] = serde_json::Value::Null;
        let error = json::from_value::<DesignConfiguration>(stated_null)
            .expect_err("a stated null is not a second spelling of absence")
            .to_string();
        assert!(error.contains("does not state null"), "{key}: {error}");
    }
}

#[test]
fn configuration_suppression_is_read_from_feature_states_and_refuses_the_deleted_key() {
    use crate::features::parameters::{ConfigurationFeatureState, DesignConfiguration};
    use crate::features::{
        ConfigurationId, Feature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let feature = Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#suppressed").expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::DatumPoint {
                position: crate::features::geometry::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .unwrap(),
                construction: None,
            }),
        ),
        native_ref: None,
    };
    ir.model.features.push(feature.clone());
    ir.model.configurations.push(DesignConfiguration {
        id: ConfigurationId::mint("synthetic:test:configuration#suppressed")
            .expect("identity grammar"),
        ordinal: 0,
        active: false,
        source_index: None,
        name: Some("Suppressed".to_string()),
        material: None,
        properties: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        bodies: None,
        parameter_values: BTreeMap::new(),
        feature_states: BTreeMap::from([(
            feature.id.clone(),
            ConfigurationFeatureState {
                evaluation: ConfigurationEvaluation::Suppressed {},
                dependencies: feature.dependencies.clone(),
                definition: feature.evaluation.definition().clone(),
            },
        )]),
        native_ref: None,
    });

    let wire = json::to_value(&ir.model.configurations[0]).unwrap();
    assert!(wire.get("suppressed_features").is_none());
    let round_trip: crate::features::parameters::DesignConfiguration =
        json::from_value(wire.clone()).unwrap();
    assert_eq!(
        round_trip.suppressed_features().collect::<Vec<_>>(),
        vec![&feature.id]
    );

    let mut restated = wire;
    restated.as_object_mut().unwrap().insert(
        "suppressed_features".into(),
        cadmpeg_core::json!([feature.id.0.clone()]),
    );
    let error =
        json::from_value::<crate::features::parameters::DesignConfiguration>(restated).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unknown field `suppressed_features`"),
        "{error}"
    );
}

#[test]
fn configuration_evaluation_wire_is_flat_and_strict() {
    use crate::features::parameters::ConfigurationEvaluation;
    use crate::ids::BodyId;

    let body = BodyId::mint("synthetic:test:body#evaluation").expect("identity grammar");
    let active = ConfigurationEvaluation::Active {
        outputs: crate::features::selections::DistinctMembers::try_from(vec![body]).unwrap(),
    };
    let wire = json::to_value(&active).unwrap();
    assert_eq!(
        wire,
        cadmpeg_core::json!({"kind": "active", "outputs": ["synthetic:test:body#evaluation"]})
    );
    assert_eq!(
        json::from_value::<ConfigurationEvaluation>(wire).unwrap(),
        active
    );
    assert!(
        json::from_value::<ConfigurationEvaluation>(cadmpeg_core::json!({
            "kind": "suppressed",
            "outputs": []
        }))
        .is_err()
    );
    assert!(
        json::from_value::<ConfigurationEvaluation>(cadmpeg_core::json!({
            "kind": "active",
            "outputs": [],
            "suppressed": true
        }))
        .is_err()
    );
}

#[test]
fn active_configuration_evaluation_can_have_no_body_outputs() {
    use crate::features::parameters::ConfigurationEvaluation;

    let active = ConfigurationEvaluation::Active {
        outputs: DistinctMembers::default(),
    };
    assert_eq!(
        json::to_value(&active).unwrap(),
        cadmpeg_core::json!({"kind": "active", "outputs": []})
    );
    assert_eq!(
        json::from_value::<ConfigurationEvaluation>(
            cadmpeg_core::json!({"kind": "active", "outputs": []})
        )
        .unwrap(),
        active,
    );
}
