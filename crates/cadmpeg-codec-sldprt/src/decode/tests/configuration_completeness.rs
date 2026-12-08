// SPDX-License-Identifier: Apache-2.0
//! Configuration parameter readings.

use crate::decode::complete_resolved_configuration_parameter_snapshots;
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

#[test]
fn resolved_configuration_snapshots_inherit_only_independent_parameter_values() {
    use crate::design_read::parameters::{Parameter, ParameterValue};

    let mut read = crate::design_read::DesignRead::default();
    let independent = ParameterId::mint("synthetic:test:id#independent").expect("identity grammar");
    let overridden = ParameterId::mint("synthetic:test:id#overridden").expect("identity grammar");
    let dependent = ParameterId::mint("synthetic:test:id#dependent").expect("identity grammar");
    let parameter = |id: ParameterId, value, dependencies: Vec<ParameterId>| Parameter {
        id,
        owner: None,
        ordinal: 0,
        name: "D1".into(),
        expression: "12mm".into(),
        value: Some(value),
        dependencies,
        display: None,
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };
    read.parameters = vec![
        parameter(
            independent.clone(),
            ParameterValue::Length(Length::new(12.0).unwrap()),
            Vec::new(),
        ),
        parameter(
            overridden.clone(),
            ParameterValue::Length(Length::new(20.0).unwrap()),
            Vec::new(),
        ),
        parameter(
            dependent.clone(),
            ParameterValue::Length(Length::new(24.0).unwrap()),
            vec![independent.clone()],
        ),
    ];
    let configuration =
        ConfigurationId::mint("synthetic:test:id#resolved").expect("identity grammar");
    read.values.insert(
        configuration.clone(),
        BTreeMap::from([(
            overridden.clone(),
            ParameterValue::Length(Length::new(25.0).unwrap()),
        )]),
    );

    complete_resolved_configuration_parameter_snapshots(&mut read);

    assert_eq!(
        read.values[&configuration],
        BTreeMap::from([
            (
                independent,
                ParameterValue::Length(Length::new(12.0).unwrap())
            ),
            (
                overridden,
                ParameterValue::Length(Length::new(25.0).unwrap())
            ),
        ])
    );
    assert!(!read.values[&configuration].contains_key(&dependent));
    assert_eq!(read.values.len(), 1);
}
