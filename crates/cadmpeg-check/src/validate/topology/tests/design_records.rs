// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::ContentScope;

use crate::validate::validate_neutral;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::CadIr;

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
                .push(cadmpeg_ir::design::parameter::DesignParameter {
                    kind: Some(cadmpeg_ir::design::units::ValueKind::Text),
                    ..cadmpeg_ir::design::parameter::DesignParameter::new(
                        parameter.clone(),
                        scope.clone(),
                        cadmpeg_ir::design::parameter::ParameterDefinition::Driven,
                    )
                });
            ir.design
                .configurations
                .push(cadmpeg_ir::design::configuration::DesignConfiguration {
                    name: cadmpeg_core::text::NonBlankString::new("Large".to_owned()),
                    ..cadmpeg_ir::design::configuration::DesignConfiguration::new(
                        configuration.clone(),
                        scope,
                        cadmpeg_ir::design::configuration::Overrides::default(),
                    )
                });
        }
        Home::Neither => {}
    }
    ir.model.attributes.push(SourceAttribute {
        values: vec![Some(AttributeValue::Parameter(parameter))],
        ..SourceAttribute::new(
            AttributeId::mint("test:model:attribute#part-number").unwrap(),
            AttributeTarget::Configuration(configuration).into(),
            "Part Number".into(),
        )
    });
    validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.starts_with("references missing face"))
        .collect()
}

#[test]
fn an_attribute_resolves_a_design_configuration_and_parameter() {
    assert_eq!(missing(Home::Design), Vec::<String>::new());
    assert_eq!(
        missing(Home::Neither),
        [
            "references missing configuration `test:design:configuration#large`",
            "references missing parameter `test:design:parameter#mass`",
        ]
    );
}

fn missing_state_face(stated: bool) -> Vec<String> {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::refs::{Evaluated, StateRef};
    use cadmpeg_ir::references::InstanceTarget;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.set_scope(ContentScope::design());
    let geometry = std::mem::take(&mut ir.geometry);
    let face = geometry.faces[0].id.clone();
    let of = Evaluated::Tool("test:state:feature#1".try_into().unwrap());
    ir.design.evaluations.push(Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: geometry,
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            "test:state:evaluation#1".try_into().unwrap(),
            "test:state:product#1".try_into().unwrap(),
            of.clone(),
            EvaluationStatus::Current,
        )
    });
    ir.model.attributes.push(SourceAttribute {
        values: vec![Some(AttributeValue::Integer(1))],
        ..SourceAttribute::new(
            AttributeId::mint("test:model:attribute#colour").unwrap(),
            InstanceTarget {
                entity: AttributeTarget::Face(face),
                path: None,
                state: stated.then_some(StateRef::new(of)),
            },
            "Colour".into(),
        )
    });
    validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .filter(|message| message.starts_with("references missing face"))
        .collect()
}

#[test]
fn an_attribute_on_a_state_record_resolves_in_that_state() {
    assert_eq!(missing_state_face(true), Vec::<String>::new());
    assert_eq!(missing_state_face(false).len(), 1);
}
