// SPDX-License-Identifier: Apache-2.0
//! Resolution of parameters, feature states, and occurrence states under a
//! named configuration.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use cadmpeg_core::text::NonBlankString;

use super::{ConfiguredFeature, ConfiguredOccurrence};
use crate::design::configuration::{
    Arrangement, ArrangementKind, DesignConfiguration, FeatureStateOverride, OccurrenceOverride,
    Overrides, ParameterOverride,
};
use crate::design::container::{Container, OrderedKind};
use crate::design::dimension::Dimension;
use crate::design::edit::EditError;
use crate::design::expr::{parse, Expression, Neutral};
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use crate::design::ids::{ArrangementId, ConfigurationId, ContainerId, FeatureId, ParameterId};
use crate::design::options::NativeOptions;
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use crate::design::refs::{ConfigurationRef, Member};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::design::units::{Quantity, ValueKind};
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{NestedOverride, Occurrence, ProductDefinition, Storage};
use crate::scalar::FiniteReal;
use crate::transform::Transform;
use crate::CadIr;

fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:configured:{kind}#{key}")).unwrap()
}

fn scope() -> ProductDefinitionId {
    id("product-definition", 1)
}

fn other_scope() -> ProductDefinitionId {
    id("product-definition", 2)
}

fn configuration(key: u32) -> ConfigurationId {
    id("configuration", key)
}

fn feature_id(key: u32) -> FeatureId {
    id("feature", key)
}

fn parameter_id(key: u32) -> ParameterId {
    id("parameter", key)
}

fn occurrence_id(key: u32) -> OccurrenceId {
    id("occurrence", key)
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn literal(text: &str) -> Expression {
    Expression::Neutral(Neutral(parse(text, &[], &[]).unwrap()))
}

fn shift(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

fn definition(operation: OperationFamily) -> FeatureDefinition {
    FeatureDefinition {
        operation: FeatureOperation::unresolved(operation),
        assembly: None,
        refine: None,
        fuzzy_tolerance: None,
    }
}

fn feature(key: u32, suppressed: Option<Dimension<bool>>) -> Feature {
    Feature {
        unstated: None,
        id: feature_id(key),
        name: None,
        suppressed,
        definition: definition(OperationFamily::Extrude),
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}

fn parameter(
    key: u32,
    kind: ValueKind,
    expression: &str,
    value: ParameterValue,
) -> DesignParameter {
    DesignParameter {
        id: parameter_id(key),
        scope: scope(),
        owner: None,
        position: None,
        name: Some(NonBlankString::new(format!("p{key}")).unwrap()),
        kind: Some(kind),
        unit: None,
        definition: ParameterDefinition::Expression(literal(expression)),
        value: Some(value),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

fn derived(key: u32, parent: Option<u32>, overrides: Overrides) -> DesignConfiguration {
    DesignConfiguration {
        id: configuration(key),
        scope: scope(),
        name: NonBlankString::new(format!("C{key}")),
        position: None,
        parent: parent.map(configuration),
        comment: None,
        overrides,
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    }
}

fn length_override(text: Option<&str>, value: Option<f64>) -> ParameterOverride {
    ParameterOverride {
        expression: text.map(literal),
        value: value.map(number),
    }
}

fn feature_override(
    suppressed: Option<bool>,
    operation: Option<OperationFamily>,
) -> FeatureStateOverride {
    FeatureStateOverride {
        suppressed,
        definition: operation.map(definition),
    }
}

/// Scope 1 holds features 1 to 3 in one timeline and parameters 1 (10 mm),
/// 2 (a Boolean, true), and 3 (30 mm). Feature 1 is unsuppressed by a
/// literal, feature 2 follows parameter 2, and feature 3 states nothing.
/// Definition 1 lists occurrences 1 and 2 of definition 2: occurrence 1 is
/// at x 1, visible, and not suppressed; occurrence 2 is at x 2 and states
/// no suppression and no visibility. Scope 1 states occurrence 1 as using
/// configuration 7 of its prototype, grounded.
fn assembly() -> CadIr {
    let mut document = CadIr::empty();
    let container: ContainerId = id("container", 1);
    document.design.containers.push(Container::Ordered {
        id: container.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: (1..=3)
            .map(|key| Member::Feature(feature_id(key)))
            .collect(),
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    document.design.scopes.push(DesignScope {
        definition: scope(),
        roots: vec![container],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::from([(
            occurrence_id(1),
            OccurrenceDesign {
                configuration: Some(ConfigurationRef::Local(configuration(7))),
                arrangements: Vec::new(),
                grounded: Some(true),
                flexible: None,
                parameters: BTreeMap::new(),
            },
        )]),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    document.design.features = vec![
        feature(1, Some(Dimension::Literal(false))),
        feature(2, Some(Dimension::Parameter(parameter_id(2)))),
        feature(3, None),
    ];
    document.design.parameters = vec![
        parameter(
            1,
            ValueKind::Quantity(Quantity::LENGTH),
            "10[mm]",
            number(10.0),
        ),
        parameter(2, ValueKind::Boolean, "true", ParameterValue::Boolean(true)),
        parameter(
            3,
            ValueKind::Quantity(Quantity::LENGTH),
            "30[mm]",
            number(30.0),
        ),
    ];
    let mut root = ProductDefinition::new(scope(), Storage::Embedded);
    root.occurrences = vec![occurrence_id(1), occurrence_id(2)];
    document.model.product_definitions = vec![
        root,
        ProductDefinition::new(other_scope(), Storage::Embedded),
    ];
    let mut first = Occurrence::new(occurrence_id(1), other_scope(), Some(shift(1.0)));
    first.visible = Some(true);
    first.suppressed = Some(false);
    document.model.occurrences = vec![
        first,
        Occurrence::new(occurrence_id(2), other_scope(), Some(shift(2.0))),
    ];
    document
}

fn x(transform: Option<Transform>) -> f64 {
    transform.unwrap().affine_rows()[0][3]
}

fn occurrences(document: &CadIr, key: u32) -> BTreeMap<OccurrenceId, ConfiguredOccurrence> {
    document
        .configured_occurrence_states(&scope(), &configuration(key))
        .unwrap()
}

/// A configuration that states nothing resolves each record to its base value.
#[test]
fn an_empty_configuration_resolves_to_the_base() {
    let mut document = assembly();
    document.design.configurations = vec![derived(1, None, Overrides::default())];

    let parameters = document
        .configured_parameters(&scope(), &configuration(1))
        .unwrap();
    assert_eq!(parameters.len(), 3);
    assert_eq!(
        parameters[&parameter_id(1)].expression,
        Some(literal("10[mm]"))
    );
    assert_eq!(parameters[&parameter_id(1)].value, Some(number(10.0)));
    assert_eq!(
        parameters[&parameter_id(2)].value,
        Some(ParameterValue::Boolean(true))
    );

    let features = document
        .configured_feature_states(&scope(), &configuration(1))
        .unwrap();
    assert_eq!(
        features,
        BTreeMap::from([
            (
                feature_id(1),
                ConfiguredFeature {
                    suppressed: Some(false),
                    definition: None
                }
            ),
            (
                feature_id(2),
                ConfiguredFeature {
                    suppressed: Some(true),
                    definition: None
                }
            ),
            (
                feature_id(3),
                ConfiguredFeature {
                    suppressed: None,
                    definition: None
                }
            ),
        ])
    );

    let states = occurrences(&document, 1);
    assert_eq!(states.len(), 2);
    let first = &states[&occurrence_id(1)];
    assert_eq!(first.suppressed, Some(false));
    assert_eq!(first.visible, Some(true));
    assert_eq!(x(first.transform), 1.0);
    assert_eq!(first.prototype, other_scope());
    assert_eq!(
        first.configuration,
        Some(ConfigurationRef::Local(configuration(7)))
    );
    assert_eq!(first.grounded, Some(true));
    assert_eq!(first.flexible, None);
    let second = &states[&occurrence_id(2)];
    assert_eq!(second.suppressed, None);
    assert_eq!(second.visible, None);
    assert_eq!(x(second.transform), 2.0);
    assert_eq!(second.configuration, None);
}

/// A child's value wins over its parent's, and the parent's over the base's;
/// the parent configuration read alone does not see the child's value.
#[test]
fn a_child_override_wins_over_its_parent_and_the_base() {
    let mut document = assembly();
    let parent = Overrides {
        parameters: BTreeMap::from([
            (parameter_id(1), length_override(Some("20[mm]"), Some(20.0))),
            (parameter_id(3), length_override(Some("31[mm]"), Some(31.0))),
        ]),
        features: BTreeMap::from([
            (
                feature_id(1),
                feature_override(Some(true), Some(OperationFamily::Revolve)),
            ),
            (feature_id(3), feature_override(Some(true), None)),
        ]),
        occurrences: BTreeMap::from([(
            occurrence_id(1),
            OccurrenceOverride {
                transform: Some(shift(10.0)),
                visible: Some(false),
                ..OccurrenceOverride::default()
            },
        )]),
        ..Overrides::default()
    };
    let child = Overrides {
        parameters: BTreeMap::from([(
            parameter_id(1),
            length_override(Some("30[mm]"), Some(30.0)),
        )]),
        features: BTreeMap::from([(feature_id(1), feature_override(Some(false), None))]),
        occurrences: BTreeMap::from([(
            occurrence_id(1),
            OccurrenceOverride {
                transform: Some(shift(20.0)),
                ..OccurrenceOverride::default()
            },
        )]),
        ..Overrides::default()
    };
    document.design.configurations = vec![derived(1, None, parent), derived(2, Some(1), child)];

    let parameters = document
        .configured_parameters(&scope(), &configuration(2))
        .unwrap();
    assert_eq!(
        parameters[&parameter_id(1)].expression,
        Some(literal("30[mm]"))
    );
    assert_eq!(parameters[&parameter_id(1)].value, Some(number(30.0)));
    assert_eq!(parameters[&parameter_id(3)].value, Some(number(31.0)));
    let parent_parameters = document
        .configured_parameters(&scope(), &configuration(1))
        .unwrap();
    assert_eq!(
        parent_parameters[&parameter_id(1)].value,
        Some(number(20.0))
    );

    let features = document
        .configured_feature_states(&scope(), &configuration(2))
        .unwrap();
    assert_eq!(features[&feature_id(1)].suppressed, Some(false));
    assert_eq!(
        features[&feature_id(1)].definition,
        Some(definition(OperationFamily::Revolve))
    );
    assert_eq!(features[&feature_id(3)].suppressed, Some(true));
    assert_eq!(features[&feature_id(2)].suppressed, Some(true));
    let parent_features = document
        .configured_feature_states(&scope(), &configuration(1))
        .unwrap();
    assert_eq!(parent_features[&feature_id(1)].suppressed, Some(true));

    let states = occurrences(&document, 2);
    assert_eq!(x(states[&occurrence_id(1)].transform), 20.0);
    assert_eq!(
        x(occurrences(&document, 1)[&occurrence_id(1)].transform),
        10.0
    );
    assert_eq!(x(states[&occurrence_id(2)].transform), 2.0);
}

/// An override that states one field keeps every other field it inherits,
/// from its parent where the parent states it, else from the base.
#[test]
fn a_partial_override_keeps_the_inherited_fields() {
    let mut document = assembly();
    let parent = Overrides {
        parameters: BTreeMap::from([(
            parameter_id(1),
            length_override(Some("20[mm]"), Some(20.0)),
        )]),
        occurrences: BTreeMap::from([(
            occurrence_id(1),
            OccurrenceOverride {
                transform: Some(shift(10.0)),
                visible: Some(false),
                grounded: Some(false),
                ..OccurrenceOverride::default()
            },
        )]),
        ..Overrides::default()
    };
    let child = Overrides {
        parameters: BTreeMap::from([(parameter_id(1), length_override(None, Some(25.0)))]),
        occurrences: BTreeMap::from([(
            occurrence_id(1),
            OccurrenceOverride {
                suppressed: Some(true),
                ..OccurrenceOverride::default()
            },
        )]),
        ..Overrides::default()
    };
    document.design.configurations = vec![derived(1, None, parent), derived(2, Some(1), child)];

    let parameters = document
        .configured_parameters(&scope(), &configuration(2))
        .unwrap();
    assert_eq!(
        parameters[&parameter_id(1)].expression,
        Some(literal("20[mm]"))
    );
    assert_eq!(parameters[&parameter_id(1)].value, Some(number(25.0)));

    let first = &occurrences(&document, 2)[&occurrence_id(1)];
    assert_eq!(first.suppressed, Some(true));
    assert_eq!(first.visible, Some(false));
    assert_eq!(x(first.transform), 10.0);
    assert_eq!(first.grounded, Some(false));
    assert_eq!(
        first.configuration,
        Some(ConfigurationRef::Local(configuration(7)))
    );
    assert_eq!(first.prototype, other_scope());
}

/// An arrangement in force resolves over the configuration that puts it in
/// force (§5.11, Arrangements in force); one that no configuration names is
/// not in force.
#[test]
fn an_arrangement_in_force_resolves_over_the_configuration() {
    let mut document = assembly();
    let overrides = |x: f64| Overrides {
        occurrences: BTreeMap::from([(
            occurrence_id(2),
            OccurrenceOverride {
                transform: Some(shift(x)),
                ..OccurrenceOverride::default()
            },
        )]),
        ..Overrides::default()
    };
    let arrangement = |key: u32, x: f64| Arrangement {
        id: id("arrangement", key),
        scope: scope(),
        name: NonBlankString::new(format!("A{key}")),
        kind: Some(ArrangementKind::Positional),
        configuration: None,
        overrides: overrides(x),
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        unstated: None,
        native_ref: None,
    };
    document.design.arrangements = vec![arrangement(1, 50.0), arrangement(2, 60.0)];
    let mut configured = derived(1, None, overrides(40.0));
    configured.active_arrangements = BTreeSet::<ArrangementId>::from([id("arrangement", 1)]);
    document.design.configurations = vec![configured, derived(2, None, overrides(40.0))];

    assert_eq!(
        x(occurrences(&document, 1)[&occurrence_id(2)].transform),
        50.0
    );
    assert_eq!(
        x(occurrences(&document, 2)[&occurrence_id(2)].transform),
        40.0
    );
}

#[test]
fn a_configuration_the_design_does_not_hold_is_refused() {
    let document = assembly();
    let error = document
        .configured_parameters(&scope(), &configuration(1))
        .unwrap_err();
    assert_eq!(
        error,
        EditError::ConfigurationNotInScope {
            configuration: configuration(1),
            scope: scope(),
        }
    );
}

#[test]
fn a_configuration_of_another_scope_is_refused() {
    let mut document = assembly();
    let mut elsewhere = derived(1, None, Overrides::default());
    elsewhere.scope = other_scope();
    document.design.configurations = vec![elsewhere];
    let error = document
        .configured_feature_states(&scope(), &configuration(1))
        .unwrap_err();
    assert_eq!(
        error,
        EditError::ConfigurationNotInScope {
            configuration: configuration(1),
            scope: scope(),
        }
    );
}

#[test]
fn a_scope_without_a_design_is_refused() {
    let document = assembly();
    assert_eq!(
        document
            .configured_occurrence_states(&other_scope(), &configuration(1))
            .unwrap_err(),
        EditError::UnknownScope(other_scope())
    );
}

#[test]
fn a_cyclic_parent_chain_is_refused() {
    let mut document = assembly();
    document.design.configurations = vec![
        derived(1, Some(2), Overrides::default()),
        derived(2, Some(1), Overrides::default()),
    ];
    let error = document
        .configured_parameters(&scope(), &configuration(1))
        .unwrap_err();
    assert_eq!(error, EditError::ConfigurationCycle(configuration(1)));
}

#[test]
fn a_parent_of_another_scope_is_refused() {
    let mut document = assembly();
    let mut elsewhere = derived(1, None, Overrides::default());
    elsewhere.scope = other_scope();
    document.design.configurations = vec![elsewhere, derived(2, Some(1), Overrides::default())];
    let error = document
        .configured_occurrence_states(&scope(), &configuration(2))
        .unwrap_err();
    assert_eq!(
        error,
        EditError::ParentInOtherScope {
            configuration: configuration(2),
            parent: configuration(1),
        }
    );
}

#[test]
fn an_override_of_a_record_the_scope_lacks_is_refused() {
    let missing = |overrides: Overrides| {
        let mut document = assembly();
        document.design.configurations = vec![
            derived(1, None, overrides),
            derived(2, Some(1), Overrides::default()),
        ];
        document
            .configured_parameters(&scope(), &configuration(2))
            .unwrap_err()
    };
    let refused = |target: &str| EditError::OverrideTargetMissing {
        configuration: configuration(1),
        target: format!("test:configured:{target}"),
    };
    assert_eq!(
        missing(Overrides {
            parameters: BTreeMap::from([(parameter_id(9), length_override(None, Some(1.0)))]),
            ..Overrides::default()
        }),
        refused("parameter#9")
    );
    assert_eq!(
        missing(Overrides {
            features: BTreeMap::from([(feature_id(9), feature_override(Some(true), None))]),
            ..Overrides::default()
        }),
        refused("feature#9")
    );
    assert_eq!(
        missing(Overrides {
            occurrences: BTreeMap::from([(occurrence_id(9), OccurrenceOverride::default())]),
            ..Overrides::default()
        }),
        refused("occurrence#9")
    );
}

/// A nested override resolves per path and per field: the configuration's
/// field wins, and a field it leaves out comes from the occurrence's own list.
#[test]
fn a_nested_override_resolves_per_field() {
    let mut document = assembly();
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence_id(2)),
        configuration: None,
    }]);
    let nested = |transform: Option<Transform>, visible: Option<bool>| NestedOverride {
        path: path.clone(),
        transform,
        suppressed: None,
        visible,
        representation: None,
    };
    document.model.occurrences[0].overrides = vec![nested(Some(shift(5.0)), Some(false))];
    document.design.configurations = vec![derived(
        1,
        None,
        Overrides {
            occurrences: BTreeMap::from([(
                occurrence_id(1),
                OccurrenceOverride {
                    nested: vec![nested(Some(shift(9.0)), None)],
                    ..OccurrenceOverride::default()
                },
            )]),
            ..Overrides::default()
        },
    )];

    let first = &occurrences(&document, 1)[&occurrence_id(1)];
    assert_eq!(first.nested.len(), 1);
    assert_eq!(x(first.nested[0].transform), 9.0);
    assert_eq!(first.nested[0].visible, Some(false));
}

/// With no configuration named, the base resolves with the scope's own
/// active arrangements in force, and a feature that states no suppression
/// stays unknown.
#[test]
fn the_base_resolves_with_the_scope_arrangements_in_force() {
    let mut document = assembly();
    document.design.arrangements = vec![Arrangement {
        id: id("arrangement", 1),
        scope: scope(),
        name: NonBlankString::new("A1".to_owned()),
        kind: Some(ArrangementKind::Positional),
        configuration: None,
        overrides: Overrides {
            parameters: BTreeMap::from([(
                parameter_id(1),
                length_override(Some("25[mm]"), Some(25.0)),
            )]),
            ..Overrides::default()
        },
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        unstated: None,
        native_ref: None,
    }];
    document.design.scopes[0].active_arrangements =
        BTreeSet::<ArrangementId>::from([id("arrangement", 1)]);

    let parameters = document.configured_parameters(&scope(), None).unwrap();
    assert_eq!(parameters[&parameter_id(1)].value, Some(number(25.0)));
    assert!(parameters[&parameter_id(1)].overridden);
    assert_eq!(parameters[&parameter_id(3)].value, Some(number(30.0)));
    assert!(!parameters[&parameter_id(3)].overridden);

    let features = document.configured_feature_states(&scope(), None).unwrap();
    assert_eq!(features[&feature_id(1)].suppressed, Some(false));
    assert_eq!(features[&feature_id(2)].suppressed, Some(true));
    assert_eq!(features[&feature_id(3)].suppressed, None);
}
