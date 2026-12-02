// SPDX-License-Identifier: Apache-2.0
use crate::features::selections::DistinctMembers;
use cadmpeg_core::serde_erase::json;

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
