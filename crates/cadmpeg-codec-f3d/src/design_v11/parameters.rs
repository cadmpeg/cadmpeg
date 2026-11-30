// SPDX-License-Identifier: Apache-2.0
//! The parameters of a Fusion design (§5.12) with their expressions (§5.13).
//!
//! A parameter of the design is a parameter of the scope of the document
//! that holds it: a model parameter owned by the feature of a timeline item,
//! or a user parameter. A model parameter whose owner is unresolved or is a
//! feature with no timeline item, a parameter with a blank name, and a
//! parameter of a document with no scope of its own stay v10 parameters, and
//! one loss per class names them. Its value is the cache the decoder
//! read, in canonical units. An expression that is one number with a unit,
//! or a bare number of a dimensionless parameter, is a `Neutral` literal in
//! the unit the text states, and a name of one parameter alone is a `Neutral`
//! reference. Any other text is a `Source` expression in the
//! `Fusion` dialect whose names of the parameters it reads are reference
//! tokens. The parameter of a driven dimension is `Driven`. Its value is the
//! measured value its dimension frame stores, and it has none where no frame
//! states one; its record stores the value of its literal, which can differ
//! (f3d.md §3.1, "Sketch dimensions"), and the source setting `f3d:literal`
//! keeps that literal. The role Fusion stores on a model parameter is the
//! source setting `f3d:role`. A typed sketch diameter relation carries the
//! diameter presentation for its bound parameter. Other diameter and radius
//! presentations stay in the parameter's `display`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    Expression, ExpressionDialect, ExpressionToken, Neutral, Node, UnaryOp,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::features::parameters::{
    DesignParameter as LegacyParameter, DimensionDisplay as LegacyDisplay,
    ParameterValue as LegacyValue,
};
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

use super::timeline::document_prefix;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::parameters::{
    DesignParameter as NativeParameter, DesignParameterOwner as NativeOwner,
};

/// The v10 property that holds the role Fusion stores on a model parameter.
const ROLE: &str = "source_kind";
/// The v10 property that holds the source's comment.
const COMMENT: &str = "comment";
/// The v10 property that holds the source unit.
const UNIT: &str = "unit";
const EVALUATED_SCALAR: &str = "evaluated_scalar";
/// The v10 property that marks a model parameter whose owner is unresolved.
const UNRESOLVED_OWNER: &str = "owner_record_index";
/// The v10 property that marks the parameter of a driven dimension.
const DRIVEN: &str = "driven";
/// The v10 property that holds the measured value of a driven dimension.
const MEASURED: &str = "measured_value";
/// The source setting that holds the literal the record of a driven
/// dimension's parameter stores.
pub(crate) const LITERAL: &str = "f3d:literal";

/// Where the owner record that an owned native parameter names lists it: the
/// owner's stream and parameter scope record, and its local ordinal there.
#[derive(Clone)]
pub(crate) struct OwnerPlace {
    pub(super) list: (String, u32),
    pub(super) ordinal: u32,
    pub(super) owner_index: u32,
    pub(super) evaluated: FiniteReal,
}

/// The [`OwnerPlace`] of each owned native parameter, by the native
/// parameter's id. A parameter whose owner record index names no owner
/// record, or more than one, has none.
pub(crate) fn owner_places(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
) -> Result<HashMap<String, OwnerPlace>, CodecError> {
    let owners = namespace.arena_as_for_decode::<NativeOwner>(ctx, "design_parameter_owners")?;
    let mut by_index = HashMap::<(&str, u32), Option<&NativeOwner>>::new();
    for owner in &owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        by_index
            .entry((stream, owner.record_index()))
            .and_modify(|found| *found = None)
            .or_insert(Some(owner));
    }
    let mut places = HashMap::new();
    for parameter in namespace.arena_iter_as_for_decode::<NativeParameter>(ctx, "design_parameters")
    {
        let parameter = parameter?;
        let Some(stream) = native_stream(&parameter.id) else {
            continue;
        };
        let Some(Some(owner)) = parameter
            .owner_record_index()
            .and_then(|index| by_index.get(&(stream, index)))
        else {
            continue;
        };
        let place = OwnerPlace {
            list: (stream.to_owned(), owner.scope_record_index()),
            ordinal: owner.local_ordinal(),
            owner_index: owner.record_index(),
            evaluated: parameter.evaluated_value(),
        };
        places.insert(parameter.id, place);
    }
    Ok(places)
}

/// The parameters of the scopes keyed by document prefix in `scopes`.
/// `features` holds the ids of the scopes' features. A parameter owned by a
/// document's parameter scope, the root's or a referenced design's, is a user
/// parameter of that document's scope. A model parameter whose owner is no
/// such feature, or is unresolved, has no owner the scope states. A document
/// in `hosted`, or one `scopes` does not key, has no scope of its own for its
/// user parameters. These parameters, and those with a blank name, stay v10
/// parameters, and one loss per class in `losses` names them. A parameter of
/// a feature takes the local ordinal of its owner record as its position,
/// where the owner records of all the feature's parameters belong to one
/// parameter scope and state distinct local ordinals.
pub(crate) fn project(
    legacy: &[LegacyParameter],
    places: &HashMap<String, OwnerPlace>,
    scopes: &BTreeMap<String, ProductDefinitionId>,
    hosted: &BTreeSet<String>,
    features: &BTreeSet<&str>,
    losses: &mut Vec<LossNote>,
) -> Vec<DesignParameter> {
    let document_parameters = crate::ids::document_parameter_scope_id();
    let document_parameters_local = document_parameters
        .as_str()
        .strip_prefix(crate::ids::SCHEME_PREFIX);
    let is_document_parameters = |owner: &FeatureId| {
        owner == &document_parameters
            || crate::ids::member_key(owner.as_str()).is_some_and(|key| {
                owner
                    .as_str()
                    .get(crate::ids::SCHEME_PREFIX.len() + key.len() + 1..)
                    == document_parameters_local
            })
    };
    let mut outside = Vec::new();
    let mut unresolved = Vec::new();
    let mut unscoped = Vec::new();
    let mut blank = Vec::new();
    let scoped = legacy
        .iter()
        .filter_map(|parameter| {
            let id = parameter.id.as_str();
            let Some(stream) = parameter.native_ref.as_deref().and_then(native_stream) else {
                unscoped.push(id);
                return None;
            };
            let prefix = document_prefix(stream);
            let owner = match &parameter.owner {
                Some(owner) if is_document_parameters(owner) => None,
                Some(owner) if features.contains(owner.as_str()) => Some(owner),
                Some(_) => {
                    outside.push(id);
                    return None;
                }
                None if parameter.properties.contains_key(UNRESOLVED_OWNER) => {
                    unresolved.push(id);
                    return None;
                }
                None => None,
            };
            let scope = match scopes.get(prefix) {
                Some(scope) if owner.is_some() || !hosted.contains(prefix) => scope,
                Some(_) | None => {
                    unscoped.push(id);
                    return None;
                }
            };
            let Some(name) = NonBlankString::new(parameter.name.clone()) else {
                blank.push(id);
                return None;
            };
            Some((parameter, scope, owner, name))
        })
        .collect::<Vec<_>>();
    for (code, ids, what) in [
        (
            F3dLossCode::ParameterOwnerOutsideTimeline,
            outside,
            "model parameter(s) whose owner is a feature with no timeline item",
        ),
        (
            F3dLossCode::ParameterOwnerUnresolvedOmitted,
            unresolved,
            "model parameter(s) whose owner is unresolved",
        ),
        (
            F3dLossCode::ParameterReferencedDesignUnscoped,
            unscoped,
            "parameter(s) of documents with no design scope of their own",
        ),
        (
            F3dLossCode::ParameterNameBlank,
            blank,
            "parameter(s) with a blank name",
        ),
    ] {
        if !ids.is_empty() {
            losses.push(code.note(format!(
                "{} {what} stay v10 parameters, which the design omits: {}",
                ids.len(),
                ids.join(" ")
            )));
        }
    }
    let names = scoped
        .iter()
        .map(|(parameter, ..)| (&parameter.id, parameter.name.as_str()))
        .collect::<HashMap<_, _>>();
    let mut lists = HashMap::<_, Vec<Option<&OwnerPlace>>>::new();
    for (parameter, scope, owner, _) in &scoped {
        if let Some(owner) = owner {
            lists.entry((*scope, *owner)).or_default().push(
                parameter
                    .native_ref
                    .as_ref()
                    .and_then(|native| places.get(native)),
            );
        }
    }
    let listed = lists
        .into_iter()
        .filter(|(_, members)| {
            let ordinals = members
                .iter()
                .map(|place| place.map(|place| place.ordinal))
                .collect::<Option<BTreeSet<_>>>();
            ordinals.is_some_and(|ordinals| ordinals.len() == members.len())
                && members.iter().all(|place| {
                    place.map(|place| &place.list) == members[0].map(|place| &place.list)
                })
        })
        .map(|(key, _)| key)
        .collect::<BTreeSet<_>>();
    scoped
        .iter()
        .map(|(parameter, scope, owner, name)| {
            let mut record = record(parameter, (*scope).clone(), *owner, name.clone(), &names);
            record.position = owner
                .filter(|owner| listed.contains(&(*scope, *owner)))
                .and_then(|_| places.get(parameter.native_ref.as_ref()?))
                .map(|place| place.ordinal);
            record
        })
        .collect()
}

fn record(
    parameter: &LegacyParameter,
    scope: ProductDefinitionId,
    owner: Option<&FeatureId>,
    name: NonBlankString,
    names: &HashMap<&ParameterId, &str>,
) -> DesignParameter {
    let property = |key: &str| {
        parameter
            .properties
            .iter()
            .find(|(name, _)| name.as_str() == key)
            .map(|(_, value)| value.as_str())
    };
    let declared = property(UNIT).and_then(parse_unit);
    let (kind, value) = parameter.value.as_ref().map_or_else(
        || {
            let kind = declared.as_ref().map_or_else(
                || {
                    property(UNIT)
                        .and_then(|unit| NonBlankString::new(format!("f3d:{unit}")))
                        .map_or(ValueKind::Quantity(Quantity::REAL), ValueKind::Native)
                },
                |(_, quantity)| ValueKind::Quantity(*quantity),
            );
            let scale = declared
                .as_ref()
                .map_or(1.0, |(_, quantity)| quantity.factor(10.0, 1.0, 1.0, 1.0));
            let value = property(EVALUATED_SCALAR)
                .and_then(|text| text.parse::<f64>().ok())
                .and_then(|value| FiniteReal::new(value * scale))
                .map(ParameterValue::Number);
            (kind, value)
        },
        cache,
    );
    let unit = declared
        .and_then(|(unit, quantity)| (kind == ValueKind::Quantity(quantity)).then_some(unit));
    let mut source_settings = NativeOptions::new();
    let (definition, value) = if property(DRIVEN) == Some("true") {
        if let Some(literal) = NonBlankString::new(parameter.expression.clone()) {
            source_settings.insert(
                cadmpeg_ir::codec_name!("f3d:literal"),
                NativeOption::Text(Dimension::Literal(literal)),
            );
        }
        let measured = property(MEASURED)
            .and_then(|text| text.parse::<f64>().ok())
            .and_then(FiniteReal::new)
            .map(ParameterValue::Number);
        (ParameterDefinition::Driven, measured)
    } else {
        let vocabulary = parameter
            .dependencies
            .iter()
            .filter_map(|id| Some((*names.get(id)?, id)))
            .collect::<HashMap<_, _>>();
        let expression = expression(&parameter.expression, &kind, &vocabulary);
        (ParameterDefinition::Expression(expression), value)
    };
    if let Some(role) = property(ROLE).and_then(|role| NonBlankString::new(role.to_owned())) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("f3d:role"),
            NativeOption::Text(Dimension::Literal(role)),
        );
    }
    DesignParameter {
        id: parameter.id.clone(),
        scope,
        owner: owner.cloned().map(ParameterOwner::Feature),
        position: None,
        name: Some(name),
        kind,
        unit,
        definition,
        value,
        display: parameter.display.map(|display| match display {
            LegacyDisplay::Diameter => DimensionDisplay::Diameter,
            LegacyDisplay::Radius => DimensionDisplay::Radius,
        }),
        tolerance: None,
        decimals: None,
        comment: property(COMMENT).map(str::to_owned),
        native_options: NativeOptions::new(),
        source_settings,
        native_ref: parameter.native_ref.clone(),
    }
}

fn parse_unit(text: &str) -> Option<(Unit, Quantity)> {
    let Node::Number { ref unit, .. } =
        cadmpeg_ir::design::expr::parse::<ParameterRef>(&format!("1[{text}]"), &[], &[]).ok()?
    else {
        return None;
    };
    let mut quantity = Quantity::REAL;
    for factor in &unit.0 {
        let (_, base) = factor.symbol.canonical();
        let power = factor.power.get();
        quantity.length = quantity
            .length
            .checked_add(base.length.checked_mul(power)?)?;
        quantity.mass = quantity.mass.checked_add(base.mass.checked_mul(power)?)?;
        quantity.angle = quantity.angle.checked_add(base.angle.checked_mul(power)?)?;
        quantity.time = quantity.time.checked_add(base.time.checked_mul(power)?)?;
    }
    Some((unit.clone(), quantity))
}

/// The kind and canonical cache of a value the decoder read.
pub(crate) fn cache(value: &LegacyValue) -> (ValueKind, Option<ParameterValue>) {
    match value {
        LegacyValue::Length(length) => (
            ValueKind::Quantity(Quantity::LENGTH),
            FiniteReal::new(length.get()).map(ParameterValue::Number),
        ),
        LegacyValue::Angle(angle) => (
            ValueKind::Quantity(Quantity::ANGLE),
            FiniteReal::new(angle.get()).map(ParameterValue::Number),
        ),
        LegacyValue::Real(real) => (
            ValueKind::Quantity(Quantity::REAL),
            Some(ParameterValue::Number(*real)),
        ),
        LegacyValue::Integer(integer) => {
            (ValueKind::Integer, Some(ParameterValue::Integer(*integer)))
        }
        LegacyValue::Boolean(flag) => (ValueKind::Boolean, Some(ParameterValue::Boolean(*flag))),
        LegacyValue::String(text) => (ValueKind::Text, Some(ParameterValue::Text(text.clone()))),
    }
}

/// The expression `text` states for a parameter of `kind`, whose names in
/// `vocabulary` are references to those parameters.
pub(crate) fn expression(
    text: &str,
    kind: &ValueKind,
    vocabulary: &HashMap<&str, &ParameterId>,
) -> Expression {
    if let Some(node) = literal(text, kind) {
        return Expression::Neutral(Neutral(node));
    }
    match <[_; 1]>::try_from(tokens(text, vocabulary)) {
        Ok([ExpressionToken::Reference(reference)]) => {
            Expression::Neutral(Neutral(Node::Reference(reference)))
        }
        Ok(token) => Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: token.into(),
            unplaced: Vec::new(),
        },
        Err(tokens) => Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced: Vec::new(),
        },
    }
}

/// The literal `text` states, where it is one number with a unit of the
/// parameter's quantity, or a bare number of a dimensionless parameter.
pub(crate) fn literal(text: &str, kind: &ValueKind) -> Option<Node<ParameterRef>> {
    let text = text.trim();
    let split = text
        .find(|character: char| character.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = (text[..split].trim(), text[split..].trim());
    if number.is_empty()
        || !number
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+'))
    {
        return None;
    }
    let signed = number
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())?;
    let unit = if unit.is_empty() {
        matches!(
            kind,
            ValueKind::Quantity(Quantity::REAL) | ValueKind::Integer
        )
        .then(Unit::default)?
    } else {
        let (unit, quantity) = parse_unit(unit)?;
        if kind != &ValueKind::Quantity(quantity) {
            return None;
        }
        unit
    };
    let number = Node::Number {
        value: NonNegativeReal::new(signed.abs())?,
        unit,
    };
    Some(if signed.is_sign_negative() && signed != 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(number),
        }
    } else {
        number
    })
}

/// The tokens of an expression's source text, each name of a parameter it
/// reads a reference token.
pub(crate) fn tokens(
    text: &str,
    references: &HashMap<&str, &ParameterId>,
) -> Vec<ExpressionToken<ParameterRef>> {
    let mut tokens = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        let starts_name = (character.is_alphabetic() || character == '_')
            && !plain.chars().last().is_some_and(|previous| {
                previous.is_alphanumeric() || matches!(previous, '_' | '.')
            });
        if starts_name {
            let end = rest
                .find(|next: char| !(next.is_alphanumeric() || next == '_'))
                .unwrap_or(rest.len());
            let name = &rest[..end];
            if let Some(id) = references.get(name) {
                if !plain.is_empty() {
                    tokens.push(ExpressionToken::Text(std::mem::take(&mut plain)));
                }
                tokens.push(ExpressionToken::Reference(ParameterRef {
                    target: RefTarget::Parameter((*id).clone()),
                    through: None,
                }));
            } else {
                plain.push_str(name);
            }
            rest = &rest[end..];
        } else {
            plain.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        tokens.push(ExpressionToken::Text(plain));
    }
    tokens
}
