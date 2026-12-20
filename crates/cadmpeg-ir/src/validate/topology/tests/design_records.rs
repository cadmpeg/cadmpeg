// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::ContentScope;

use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use crate::design::ids::{ConfigurationId, ParameterId};
use crate::ids::{AttributeId, ProductDefinitionId};
use crate::validate::validate_neutral;
use crate::CadIr;

#[derive(Clone, Copy, Debug)]
enum Home {
    Design,
    Neither,
}

fn missing(home: Home) -> Vec<String> {
    let parameter = ParameterId::mint("test:design:parameter#mass").unwrap();
    let configuration = ConfigurationId::mint("test:design:configuration#large").unwrap();
    let scope = ProductDefinitionId::mint("test:model:product-definition#part").unwrap();
    let mut ir = CadIr::empty();
    ir.set_scope(ContentScope::design());
    match home {
        Home::Design => {
            ir.design
                .parameters
                .push(crate::design::parameter::DesignParameter {
                    id: parameter.clone(),
                    scope: scope.clone(),
                    owner: None,
                    position: None,
                    name: None,
                    kind: Some(crate::design::units::ValueKind::Text),
                    unit: None,
                    definition: crate::design::parameter::ParameterDefinition::Driven,
                    value: None,
                    display: None,
                    tolerance: None,
                    decimals: None,
                    comment: None,
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                    native_ref: None,
                });
            ir.design
                .configurations
                .push(crate::design::configuration::DesignConfiguration {
                    id: configuration.clone(),
                    scope,
                    name: cadmpeg_core::text::NonBlankString::new("Large".to_owned()),
                    position: None,
                    parent: None,
                    comment: None,
                    overrides: crate::design::configuration::Overrides::default(),
                    active_arrangements: BTreeSet::new(),
                    materials: Vec::new(),
                    native_ref: None,
                    unstated: None,
                });
        }
        Home::Neither => {}
    }
    ir.model.attributes.push(SourceAttribute {
        id: AttributeId::mint("test:model:attribute#part-number").unwrap(),
        target: AttributeTarget::Configuration(configuration).into(),
        name: "Part Number".into(),
        values: vec![Some(AttributeValue::Parameter(parameter))],
    });
    validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.starts_with("references missing"))
        .collect()
}

#[test]
fn an_attribute_resolves_a_design_configuration_and_parameter() {
    assert_eq!(missing(Home::Design), Vec::<String>::new());
    assert_eq!(
        missing(Home::Neither),
        [
            "references missing parameter `test:design:parameter#mass`",
            "references missing configuration `test:design:configuration#large`",
        ]
    );
}

/// The "references missing" messages of an attribute on the face of a body
/// that only a stored state holds, targeted with `state` or without it.
fn missing_state_face(stated: bool) -> Vec<String> {
    use crate::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use crate::design::refs::{Evaluated, StateRef};
    use crate::references::InstanceTarget;

    let mut ir = crate::examples::unit_cube().unwrap();
    ir.set_scope(ContentScope::design());
    let geometry = std::mem::take(&mut ir.geometry);
    let face = geometry.faces[0].id.clone();
    let of = Evaluated::Tool("test:state:feature#1".try_into().unwrap());
    ir.design.evaluations.push(Evaluation {
        id: "test:state:evaluation#1".try_into().unwrap(),
        scope: "test:state:product#1".try_into().unwrap(),
        configuration: None,
        of: of.clone(),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: geometry,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });
    ir.model.attributes.push(SourceAttribute {
        id: AttributeId::mint("test:model:attribute#colour").unwrap(),
        target: InstanceTarget {
            entity: AttributeTarget::Face(face),
            path: None,
            state: stated.then_some(StateRef {
                configuration: None,
                of,
            }),
        },
        name: "Colour".into(),
        values: vec![Some(AttributeValue::Integer(1))],
    });
    validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.starts_with("references missing"))
        .collect()
}

#[test]
fn an_attribute_on_a_state_record_resolves_in_that_state() {
    assert_eq!(missing_state_face(true), Vec::<String>::new());
    assert_eq!(missing_state_face(false).len(), 1);
}
