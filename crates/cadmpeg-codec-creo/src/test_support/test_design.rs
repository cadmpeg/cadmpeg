// SPDX-License-Identifier: Apache-2.0
//! Readings of a decoded model's design.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{ConstructionInput, FrameValue, InputReference, PlaneValue};
use cadmpeg_ir::design::dimension::RefTarget;
use cadmpeg_ir::design::expr::{Expression, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, Planar, SketchEntity};
use cadmpeg_ir::design::ops::swept::{Extrude, Revolve};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::selection::{Ordered, PickTarget, Picks};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::ParameterId;

/// The value of a parameter in its kind.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Length(f64),
    Angle(f64),
    Real(f64),
    Text(String),
}

pub(crate) fn find_feature(ir: &CadIr, id: u32) -> Option<&Feature> {
    let id = format!("creo:model:feature#{id}");
    ir.design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
}

pub(crate) fn feature(ir: &CadIr, id: u32) -> &Feature {
    find_feature(ir, id).expect("design feature")
}

pub(crate) fn extrude(feature: &Feature) -> &Extrude {
    match &feature.definition.operation {
        FeatureOperation::Extrude(extrude) => extrude,
        operation => panic!("an extrude: {operation:#?}"),
    }
}

pub(crate) fn revolve(feature: &Feature) -> &Revolve {
    match &feature.definition.operation {
        FeatureOperation::Revolve(revolve) => revolve,
        operation => panic!("a revolve: {operation:#?}"),
    }
}

/// The edges and the size of a round of one set.
pub(crate) fn round(feature: &Feature) -> (&Picks<Ordered>, Vec<&str>, Option<&FilletSize>) {
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("a round: {:#?}", feature.definition.operation);
    };
    let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
        panic!("one edge set: {:#?}", fillet.sets);
    };
    let native = edges
        .native
        .iter()
        .flat_map(cadmpeg_ir::features::selections::NativeSelections::as_slice)
        .map(String::as_str)
        .collect();
    (&edges.picks, native, section.size.as_ref())
}

pub(crate) fn assert_unread_round(feature: &Feature) {
    let (picks, native, size) = round(feature);
    assert!(matches!(picks, Picks::Unread), "{picks:?}");
    assert!(native.is_empty(), "{native:?}");
    assert_eq!(size, None);
}

/// An extrude or a revolve of which no operand is read.
pub(crate) fn assert_unread_extrude(extrude: &Extrude) {
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert_eq!(extrude.profile.native, None);
    assert_eq!(extrude.direction, None);
    assert_eq!(extrude.span, None);
}

pub(crate) fn assert_unread_revolve(revolve: &Revolve) {
    assert!(matches!(revolve.profile.picks, Picks::Unread));
    assert_eq!(revolve.profile.native, None);
    assert_eq!(revolve.axis, None);
    assert_eq!(revolve.span, None);
}

fn datum(feature: &Feature) -> &DatumElement {
    match &feature.definition.operation {
        FeatureOperation::Datum(datum) => &datum.element,
        operation => panic!("a datum: {operation:#?}"),
    }
}

/// The resolved value of a datum plane.
pub(crate) fn datum_plane(feature: &Feature) -> Option<&PlaneValue> {
    match datum(feature) {
        DatumElement::Plane(plane) => plane.resolved.as_ref(),
        element => panic!("a datum plane: {element:#?}"),
    }
}

/// The resolved value of a datum coordinate system.
pub(crate) fn datum_frame(feature: &Feature) -> Option<&FrameValue> {
    match datum(feature) {
        DatumElement::Frame(frame) => frame.resolved.as_ref(),
        element => panic!("a datum coordinate system: {element:#?}"),
    }
}

pub(crate) fn assert_unread_draft(feature: &Feature) {
    let FeatureOperation::Draft(draft) = &feature.definition.operation else {
        panic!("a draft: {:#?}", feature.definition.operation);
    };
    let [set] = draft.sets.as_slice() else {
        panic!("one draft set: {:#?}", draft.sets);
    };
    assert!(set
        .faces
        .as_ref()
        .is_some_and(|faces| matches!(faces.picks, Picks::Unread)));
    assert_eq!(set.angle, None);
    assert_eq!(draft.pull, None);
    let neutral = draft.neutral.as_ref().expect("neutral plane");
    assert!(matches!(
        neutral.inputs.as_slice(),
        [ConstructionInput { reference: Some(InputReference::Picks(face)), .. }]
            if matches!(face.picks, Picks::Unread)
    ));
}

/// The kind of a native operation.
pub(crate) fn native_kind(feature: &Feature) -> &str {
    match &feature.definition.operation {
        FeatureOperation::Native { kind, .. } => kind.as_str(),
        operation => panic!("a native operation: {operation:#?}"),
    }
}

fn options(feature: &Feature) -> &NativeOptions {
    match &feature.definition.operation {
        FeatureOperation::Native { native_options, .. } => native_options,
        FeatureOperation::Extrude(extrude) => &extrude.native_options,
        FeatureOperation::Fillet(fillet) => &fillet.native_options,
        FeatureOperation::Datum(datum) => &datum.native_options,
        operation => panic!("an operation with options: {operation:#?}"),
    }
}

/// The native option `creo:<name>` of a feature as integers, in stored order.
pub(crate) fn integers(feature: &Feature, name: &str) -> Vec<i64> {
    fn collect(option: &NativeOption, values: &mut Vec<i64>) {
        use cadmpeg_ir::design::dimension::Dimension;
        match option {
            NativeOption::Integer(Dimension::Literal(value)) => values.push(*value),
            NativeOption::List(options) => {
                for option in options {
                    collect(option, values);
                }
            }
            option => panic!("an integer: {option:?}"),
        }
    }
    let name = format!("creo:{name}");
    let option = options(feature)
        .iter()
        .find_map(|(key, option)| (key.as_str() == name).then_some(option))
        .unwrap_or_else(|| panic!("no {name}: {:#?}", options(feature)));
    let mut values = Vec::new();
    collect(option, &mut values);
    values
}

/// The features the native option `creo:parents` names.
pub(crate) fn parents(feature: &Feature) -> Vec<&str> {
    options(feature)
        .iter()
        .filter(|(key, _)| key.as_str() == "creo:parents")
        .flat_map(|(_, option)| match option {
            NativeOption::OrderedSelection(selection) => match &selection.picks {
                Picks::Named(picks) => picks.as_slice(),
                picks => panic!("named parents: {picks:?}"),
            },
            option => panic!("a selection of parents: {option:?}"),
        })
        .map(|pick| match &pick.target {
            PickTarget::Feature(feature) => feature.as_str(),
            target => panic!("a parent feature: {target:?}"),
        })
        .collect()
}

pub(crate) fn name(parameter: &DesignParameter) -> &str {
    parameter.name.as_ref().map_or("", NonBlankString::as_str)
}

pub(crate) fn parameter<'a>(ir: &'a CadIr, named: &str) -> &'a DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| name(parameter) == named)
        .expect("design parameter")
}

/// The stored value in the kind the parameter states.
pub(crate) fn value(parameter: &DesignParameter) -> Option<Value> {
    Some(match parameter.value.as_ref()? {
        ParameterValue::Number(value) => match parameter.kind.as_ref() {
            Some(ValueKind::Quantity(Quantity::LENGTH)) => Value::Length(value.get()),
            Some(ValueKind::Quantity(Quantity::ANGLE)) => Value::Angle(value.get()),
            Some(ValueKind::Quantity(Quantity::REAL)) => Value::Real(value.get()),
            kind => panic!("a number of kind {kind:?}"),
        },
        ParameterValue::Text(value) => Value::Text(value.clone()),
        value => panic!("a number or a text: {value:?}"),
    })
}

/// The parameters the expression holds, those it places before the others.
pub(crate) fn inputs(parameter: &DesignParameter) -> Vec<&ParameterId> {
    let ParameterDefinition::Expression(expression) = &parameter.definition else {
        panic!("an expression: {:?}", parameter.definition);
    };
    let references = match expression {
        Expression::Neutral(Neutral(Node::Reference(reference))) => vec![reference],
        Expression::Neutral(_) => Vec::new(),
        Expression::Source {
            tokens, unplaced, ..
        } => tokens
            .iter()
            .filter_map(|token| match token {
                ExpressionToken::Reference(reference) => Some(reference),
                ExpressionToken::Text(_) => None,
            })
            .chain(unplaced)
            .collect(),
    };
    references
        .into_iter()
        .map(|reference| match &reference.target {
            RefTarget::Parameter(id) => id,
            target @ RefTarget::External { .. } => panic!("a parameter reference: {target:?}"),
        })
        .collect()
}

/// The source text of an expression that references no parameter.
pub(crate) fn text(parameter: &DesignParameter) -> &str {
    match &parameter.definition {
        ParameterDefinition::Expression(Expression::Source { tokens, .. }) => match &tokens[..] {
            [ExpressionToken::Text(text)] => text,
            tokens => panic!("one text: {tokens:?}"),
        },
        definition => panic!("a source expression: {definition:?}"),
    }
}

/// The native kind of a sketch entity the decoder does not solve.
pub(crate) fn entity_kind(entity: &SketchEntity<Planar>) -> Option<&str> {
    match &entity.definition {
        EntityDefinition::Defined { form, .. } => match &**form {
            EntityForm::Native(kind) => Some(kind.as_str()),
            _ => None,
        },
        EntityDefinition::Free(_) => None,
    }
}
