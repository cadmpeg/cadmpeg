// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `changes` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::design::configuration::{
    Arrangement, ArrangementKind, DesignConfiguration, Overrides, ParameterOverride,
};
use crate::design::container::{Container, Folder, OrderedKind, Rollback, UnorderedKind};
use crate::design::dimension::{Dimension, ParameterRef, RefTarget};
use crate::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::expr::{parse, Expression, Measure, MeasureKind, MeasureTarget, Neutral, Node};
use crate::design::expr_eval::{evaluate, EvalError, Value};
use crate::design::feature::{Feature, FeatureOperation, OperationFamily};
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId};
use crate::design::names::NameEntry;
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use crate::design::refs::{EntityRef, Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::design::selection::{Anchor, Picks, Selection};
use crate::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use crate::ids::ProductDefinitionId;
use crate::scalar::FiniteReal;
use crate::test_support::bare_feature;
use crate::test_support::driven_parameter;
use crate::topology::{Body, BodyKind, Region};
use crate::CadIr;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

pub fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:edit:{kind}#{key}")).unwrap()
}

pub fn feature(key: u32) -> FeatureId {
    id("feature", key)
}

pub fn parameter_id(key: u32) -> ParameterId {
    id("parameter", key)
}

pub fn configuration(key: u32) -> ConfigurationId {
    id("configuration", key)
}

pub fn definition() -> ProductDefinitionId {
    id("product-definition", 1)
}

pub fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

pub fn mm() -> Unit {
    Unit::from(UnitSymbol::Mm)
}

pub fn reference(key: u32) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(parameter_id(key)),
        through: None,
    }
}

pub fn neutral(text: &str, refs: &[ParameterRef], measures: &[Measure]) -> Expression {
    Expression::Neutral(Neutral(parse(text, refs, measures).unwrap()))
}

pub fn value_of(text: &str) -> Result<Value, EvalError> {
    let node: Node<ParameterRef> = parse(text, &[], &[]).unwrap();
    evaluate(&node, &mut |_| None)
}

pub fn number(text: &str) -> (f64, Quantity) {
    match value_of(text).unwrap() {
        Value::Number { value, quantity } => (value.get(), quantity),
        other => panic!("{text} is {other:?}"),
    }
}

pub fn operation(key: u32, operation: FeatureOperation) -> Feature {
    bare_feature(feature(key), operation)
}

pub fn unresolved(key: u32) -> Feature {
    operation(key, FeatureOperation::unresolved(OperationFamily::Extrude))
}

pub fn bound(key: u32, parameter: u32) -> Feature {
    operation(
        key,
        FeatureOperation::Native {
            kind: crate::codec_name!("test:op"),
            marker: None,
            geometry: None,
            native_options: NativeOptions::from([(
                crate::codec_name!("test:depth"),
                NativeOption::Length(Dimension::Parameter(parameter_id(parameter))),
            )]),
            source_settings: NativeOptions::new(),
        },
    )
}

pub fn parameter(
    key: u32,
    kind: ValueKind,
    definition: ParameterDefinition,
    value: Option<ParameterValue>,
) -> DesignParameter {
    DesignParameter {
        name: Some(NonBlankString::new(format!("p{key}")).unwrap()),
        kind: Some(kind),
        definition,
        value,
        ..driven_parameter(parameter_id(key), definition_id())
    }
}

pub fn definition_id() -> ProductDefinitionId {
    definition()
}

pub fn length(key: u32, expression: Expression, value: Option<f64>) -> DesignParameter {
    parameter(
        key,
        ValueKind::Quantity(Quantity::LENGTH),
        ParameterDefinition::Expression(expression),
        value.map(|value| ParameterValue::Number(real(value))),
    )
}

pub fn measure(at: Position, cached: f64) -> Measure {
    Measure {
        kind: MeasureKind::Length,
        of: MeasureTarget::Selection(Selection {
            at: Anchor::Pinned(at),
            picks: Picks::Unread,
            native: None,
        }),
        cached: Some(real(cached)),
    }
}

pub fn after(key: u32) -> Position {
    Position::After(Member::Feature(feature(key)))
}

pub fn evaluation(
    key: u32,
    of: Evaluated,
    configuration: Option<ConfigurationId>,
    content: Option<StateContent>,
) -> Evaluation {
    Evaluation {
        id: id("evaluation", key),
        scope: definition(),
        configuration,
        of,
        status: EvaluationStatus::Current,
        content,
        native_ref: None,
    }
}

pub fn body(key: u32) -> Body {
    Body {
        unstated: None,
        id: id("body", key),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
    }
}

pub fn with_bodies(keys: &[u32]) -> StateContent {
    let mut delta = StateDelta::default();
    delta.records.bodies = keys.iter().map(|key| body(*key)).collect();
    StateContent {
        base: StateBase::Empty,
        delta,
    }
}

pub fn product_definition(bodies: &[u32]) -> crate::products::ProductDefinition {
    let mut definition =
        crate::products::ProductDefinition::new(definition(), crate::products::Storage::Embedded);
    definition.kind = Some(crate::products::ProductDefinitionKind::Part);
    definition.bodies = bodies.iter().map(|key| id("body", *key)).collect();
    definition
}

pub fn timeline() -> CadIr {
    let mut document = CadIr::empty();
    let container: crate::design::ids::ContainerId = id("container", 1);
    document.design.containers.push(Container::Ordered {
        name: None,
        id: container.clone(),
        kind: OrderedKind::Timeline,
        members: (1..=3).map(|key| Member::Feature(feature(key))).collect(),
        folders: vec![Folder {
            name: None,
            first: 1,
            last: 2,
        }],
        rollback: Some(Rollback::End),
        placement: None,
    });
    document.design.scopes.push(DesignScope {
        definition: definition(),
        roots: vec![container],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            at: after(3),
            bodies: Vec::new(),
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    document.design.features = vec![
        operation(1, FeatureOperation::Spreadsheet(id("spreadsheet", 1))),
        bound(2, 2),
        unresolved(3),
    ];
    document.design.spreadsheets = vec![crate::design::spreadsheet::Spreadsheet::new(
        id("spreadsheet", 1),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
    .unwrap()];
    document.design.parameters = vec![
        length(1, neutral("10[mm]", &[], &[]), Some(10.0)),
        length(2, neutral("$0 * 2", &[reference(1)], &[]), Some(20.0)),
    ];
    document.design.evaluations = vec![
        evaluation(1, Evaluated::Tool(feature(3)), None, None),
        evaluation(2, Evaluated::State(after(2)), None, Some(with_bodies(&[2]))),
        evaluation(3, Evaluated::Tool(feature(2)), None, None),
    ];
    for evaluation in &mut document.design.evaluations {
        if evaluation.content.is_none() {
            evaluation.status = EvaluationStatus::Failed;
        }
    }
    document
}

pub fn with_base(document: &mut CadIr) {
    document.design.configurations.push(DesignConfiguration {
        id: configuration(9),
        scope: definition(),
        name: NonBlankString::new("Base".to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    document.design.scopes[0].active_configuration = Some(configuration(9));
    for evaluation in &mut document.design.evaluations {
        evaluation
            .configuration
            .get_or_insert_with(|| configuration(9));
    }
    document.design.finalize();
}

pub fn status(document: &CadIr, key: u32) -> EvaluationStatus {
    document
        .design
        .evaluations
        .iter()
        .find(|evaluation| evaluation.id == id("evaluation", key))
        .unwrap()
        .status
}

pub fn cache(document: &CadIr, key: u32) -> Option<ParameterValue> {
    document
        .design_parameter(&parameter_id(key))
        .unwrap()
        .value
        .clone()
}

pub fn arrangement(key: u32, parameters: BTreeMap<ParameterId, ParameterOverride>) -> Arrangement {
    Arrangement {
        id: id("arrangement", key),
        scope: definition(),
        name: NonBlankString::new(format!("A{key}")),
        kind: Some(ArrangementKind::Positional),
        configuration: None,
        overrides: Overrides {
            parameters,
            ..Overrides::default()
        },
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        native_ref: None,
        unstated: None,
    }
}

pub fn length_override(text: &str, refs: &[ParameterRef], value: f64) -> ParameterOverride {
    ParameterOverride {
        expression: Some(neutral(text, refs, &[])),
        value: Some(ParameterValue::Number(real(value))),
    }
}

pub fn owning(key: u32, owned: u32) -> crate::document::Design {
    crate::document::Design {
        features: vec![unresolved(key)],
        parameters: vec![DesignParameter {
            owner: Some(ParameterOwner::Feature(feature(key))),
            ..length(owned, neutral("1[mm]", &[], &[]), Some(1.0))
        }],
        ..crate::document::Design::default()
    }
}

pub fn rolled_back(document: &mut CadIr) {
    let Container::Ordered { rollback, .. } = &mut document.design.containers[0] else {
        panic!("ordered");
    };
    *rollback = Some(Rollback::Before(Member::Feature(feature(2))));
    document.design.scopes[0].current[0].at = after(1);
}

pub fn native_name(text: &str) -> NameEntry {
    json::from_value(json!({"native": {"codec": "test", "value": {"kind": "text", "value": text}}}))
        .unwrap()
}

pub fn grouped() -> CadIr {
    let mut document = configured();
    document.design.evaluations.clear();
    document.design.containers[0] = Container::Unordered {
        name: None,
        id: id("container", 1),
        kind: UnorderedKind::Group,
        members: (1..=3).map(|key| Member::Feature(feature(key))).collect(),
    };
    document.design.features = (1..=3).map(unresolved).collect();
    document.design.spreadsheets.clear();
    document.design.parameters.clear();
    document.design.scopes[0].current = (1..=3)
        .map(|key| CurrentState {
            at: after(key),
            bodies: vec![id("body", key)],
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        })
        .collect();
    document.geometry = crate::document::Topology::default();
    document.geometry.bodies = (1..=3).map(body).collect();
    document
        .geometry
        .regions
        .push(Region::new(id("region", 2), id("body", 2), Vec::new()));
    document.model.product_definitions = vec![product_definition(&[1, 2, 3])];
    document.design.names =
        BTreeMap::from([(EntityRef::Body(id("body", 2)), native_name("two"))]).into();
    let mut based = with_bodies(&[4]);
    based.base = StateBase::Current(after(2));
    document.design.evaluations.push(evaluation(
        5,
        Evaluated::State(after(1)),
        Some(configuration(2)),
        Some(based),
    ));
    document
}

pub fn configured() -> CadIr {
    let mut document = timeline();
    document.design.evaluations.clear();
    for key in [1, 2] {
        document.design.configurations.push(DesignConfiguration {
            id: configuration(key),
            scope: definition(),
            name: NonBlankString::new(format!("C{key}")),
            position: None,
            parent: None,
            comment: None,
            overrides: Overrides::default(),
            active_arrangements: BTreeSet::new(),
            materials: Vec::new(),
            native_ref: None,
            unstated: None,
        });
    }
    let scope = &mut document.design.scopes[0];
    scope.active_configuration = Some(configuration(1));
    scope.current[0].bodies = vec![id("body", 1)];
    document.geometry.bodies.push(body(1));
    document.geometry.bodies.push(body(9));
    document
        .geometry
        .regions
        .push(Region::new(id("region", 1), id("body", 1), Vec::new()));
    document
        .model
        .product_definitions
        .push(product_definition(&[1]));
    let name = |text: &str| -> NameEntry {
        json::from_value(
            json!({"native": {"codec": "test", "value": {"kind": "text", "value": text}}}),
        )
        .unwrap()
    };
    document.design.names = BTreeMap::from([(EntityRef::Body(id("body", 1)), name("one"))]).into();
    let mut incoming = with_bodies(&[2]);
    incoming.delta.names = BTreeMap::from([(EntityRef::Body(id("body", 2)), Some(name("two")))]);
    document.design.evaluations.push(evaluation(
        5,
        Evaluated::State(after(3)),
        Some(configuration(2)),
        Some(incoming),
    ));
    let mut chained = StateContent {
        base: StateBase::Current(after(3)),
        delta: StateDelta::default(),
    };
    chained.delta.removed = vec![crate::design::refs::RecordRef::Region(id("region", 1))];
    document.design.evaluations.push(evaluation(
        6,
        Evaluated::State(after(2)),
        Some(configuration(1)),
        Some(chained),
    ));
    document
}
