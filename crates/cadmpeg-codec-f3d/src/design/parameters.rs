// SPDX-License-Identifier: Apache-2.0
//! The parameters that the records of a Fusion design state (f3d.md §3.1).

mod order;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::parameters::{
    DesignParameter as ArenaParameter, DimensionDisplay, ParameterValue,
};
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use crate::design::dimensions::frame_readings;
use crate::design::feature_project::axis_bindings::{AxisBinding, AxisBindings};
use crate::design::features::Ordinals;
use crate::ids::{self, native_stream};
use crate::loss::F3dLossCode;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionPresentationFrame,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::{DesignParameter, DesignParameterKind, DesignParameterOwner};

/// Millimetres per Design length unit (the Design stream stores centimetres).
pub(crate) const DESIGN_LENGTH_TO_MILLIMETRE: f64 = 10.0;

pub(super) fn design_length(parameter: &DesignParameter) -> Option<cadmpeg_ir::scalar::Length> {
    let value = parameter.evaluated_value().get() * 10.0;
    (parameter
        .unit()
        .map(|field| field.value.as_str())
        .is_some_and(design_length_unit))
    .then_some(cadmpeg_ir::scalar::Length::new(value)?)
}

pub(crate) fn design_length_unit(unit: &str) -> bool {
    matches!(unit, "mm" | "cm" | "m" | "in" | "ft")
}

pub(super) fn design_angle_unit(unit: &str) -> bool {
    matches!(unit, "deg" | "rad")
}

pub(super) fn design_dimension_unit(parameter: &DesignParameter) -> bool {
    let unit = parameter.unit().map(|field| field.value.as_str());
    if parameter.source_kind_str().starts_with("Linear Dimension")
        || parameter.source_kind_str().starts_with("Radius Dimension")
        || parameter.source_kind_str().starts_with("Radial Dimension")
        || parameter
            .source_kind_str()
            .starts_with("Diameter Dimension")
    {
        return unit.is_some_and(design_length_unit);
    }
    if parameter.source_kind_str().starts_with("Angular Dimension") {
        return unit.is_some_and(design_angle_unit);
    }
    if parameter.source_kind_str().starts_with("Tangent Dimension") {
        return unit.is_some_and(design_length_unit);
    }
    false
}

/// Count parameters whose unit token has no settled neutral quantity kind.
pub(crate) fn untyped_parameter_unit_count(parameters: &[DesignParameter]) -> usize {
    parameters
        .iter()
        .filter(|parameter| {
            parameter.text_value().is_none()
                && parameter
                    .unit()
                    .map(|field| field.value.as_str())
                    .is_some_and(|unit| !design_length_unit(unit) && !design_angle_unit(unit))
        })
        .count()
}

/// The records that state the parameters.
#[derive(Default)]
pub(crate) struct Inputs<'a> {
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) ordinals: Ordinals<'a>,
    pub(crate) annotation_frames: &'a [DesignDimensionAnnotationFrame],
    pub(crate) presentation_frames: &'a [DesignDimensionPresentationFrame],
}

/// What owns a parameter.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Owner {
    Document,
    Feature(FeatureId),
    /// The owner record index that leads to no feature.
    Unresolved(u32),
}

impl Owner {
    pub(crate) fn feature(&self) -> Option<&FeatureId> {
        match self {
            Self::Feature(feature) => Some(feature),
            Self::Document | Self::Unresolved(_) => None,
        }
    }
}

/// The value that a parameter stores.
#[derive(Clone, Debug)]
pub(crate) enum Value {
    Text(String),
    /// A number in database units.
    Number {
        value: FiniteReal,
        unit: Option<String>,
    },
}

/// The dimension presentation of a parameter.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Display {
    Diameter,
    Radius,
}

/// The parameter of a driven dimension.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Driven {
    /// The measured value that a frame of the dimension stores, in mm or rad.
    pub(crate) measured: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    /// The id of the parameter record.
    pub(crate) record: String,
    pub(crate) owner: Owner,
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Value,
    pub(crate) display: Option<Display>,
    /// The parameters that the expression names.
    pub(crate) dependencies: Vec<ParameterId>,
    /// The source kind of a model parameter.
    pub(crate) role: Option<String>,
    pub(crate) comment: Option<String>,
    pub(crate) driven: Option<Driven>,
}

impl Parameter {
    /// The stored number in mm, in rad, or without a unit, and its quantity.
    /// A number of another unit has none.
    pub(crate) fn quantity(&self) -> Option<(Quantity, FiniteReal)> {
        let Value::Number { value, unit } = &self.value else {
            return None;
        };
        match unit.as_deref() {
            None => Some((Quantity::REAL, *value)),
            Some(unit) if design_length_unit(unit) => Some((
                Quantity::LENGTH,
                FiniteReal::new(value.get() * DESIGN_LENGTH_TO_MILLIMETRE)?,
            )),
            Some(unit) if design_angle_unit(unit) => Some((Quantity::ANGLE, *value)),
            Some(_) => None,
        }
    }

    /// The arena copy.
    pub(crate) fn arena(&self) -> ArenaParameter {
        let mut properties = BTreeMap::new();
        if let Some(role) = &self.role {
            properties.insert(cadmpeg_core::nonblank_literal!("source_kind"), role.clone());
        }
        if let Owner::Unresolved(record) = self.owner {
            properties.insert(
                cadmpeg_core::nonblank_literal!("owner_record_index"),
                record.to_string(),
            );
        }
        if let Some(comment) = &self.comment {
            properties.insert(cadmpeg_core::nonblank_literal!("comment"), comment.clone());
        }
        if let Value::Number {
            unit: Some(unit), ..
        } = &self.value
        {
            properties.insert(cadmpeg_core::nonblank_literal!("unit"), unit.clone());
        }
        let value = match &self.value {
            Value::Text(text) => Some(ParameterValue::String(text.clone())),
            Value::Number { value, .. } => match self.quantity() {
                Some((Quantity::LENGTH, length)) => {
                    Length::new(length.get()).map(ParameterValue::Length)
                }
                Some((Quantity::ANGLE, angle)) => {
                    Angle::new(angle.get()).map(ParameterValue::Angle)
                }
                Some((_, value)) => Some(ParameterValue::Real(value)),
                None => {
                    properties.insert(
                        cadmpeg_core::nonblank_literal!("evaluated_scalar"),
                        value.get().to_string(),
                    );
                    None
                }
            },
        };
        if let Some(driven) = &self.driven {
            properties.insert(cadmpeg_core::nonblank_literal!("driven"), "true".to_owned());
            if let Some(measured) = driven.measured {
                properties.insert(
                    cadmpeg_core::nonblank_literal!("measured_value"),
                    measured.to_string(),
                );
            }
        }
        ArenaParameter {
            product_definition: None,
            id: self.id.clone(),
            owner: self.owner.feature().cloned(),
            ordinal: self.ordinal,
            name: self.name.clone(),
            expression: self.expression.clone(),
            display: self.display.map(|display| match display {
                Display::Diameter => DimensionDisplay::Diameter,
                Display::Radius => DimensionDisplay::Radius,
            }),
            value,
            dependencies: self.dependencies.iter().cloned().collect(),
            properties,
            pmi: None,
            native_ref: Some(self.record.clone()),
        }
    }
}

/// The parameters that `inputs` state, in the order of their ids.
pub(crate) fn read(
    inputs: &Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Parameter>, CodecError> {
    let mut features = HashMap::new();
    let mut feature_order = HashMap::new();
    for scope in inputs.scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        if let Some(ordinal) = inputs.ordinals.get(&(stream, scope.record_index)) {
            let feature = ids::neutral_feature_id(scope);
            features.insert((stream, scope.record_index), feature.clone());
            feature_order.insert(feature, *ordinal);
        }
    }
    let owners = inputs
        .owners
        .iter()
        .filter_map(|owner| Some(((native_stream(owner.id())?, owner.record_index()), owner)))
        .collect::<HashMap<_, _>>();
    let axes = AxisBindings::new(inputs.parameters, inputs.owners, inputs.scopes);
    let by_record = inputs
        .parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                (native_stream(&parameter.id)?, parameter.record_index),
                parameter,
            ))
        })
        .collect::<HashMap<_, _>>();
    let readings = frame_readings(
        inputs.presentation_frames,
        inputs.annotation_frames,
        inputs.owners,
        &by_record,
    );
    let mut parameters = inputs
        .parameters
        .iter()
        .map(|record| {
            let stream = native_stream(&record.id).unwrap_or(ids::DEFAULT_STREAM);
            let owner_record = record.owner_record_index().and_then(|index| {
                match axes.owner(stream, index, record.record_index) {
                    AxisBinding::OutsideAxis => owners.get(&(stream, index)).copied(),
                    AxisBinding::Bound(owner) => Some(owner),
                    AxisBinding::Unresolved => {
                        losses.push(F3dLossCode::FeatureWorkAxisBindingUnresolved.note(format!(
                            "WorkAxis parameter {} retains its literal definition with an unresolved owner because its same-stream parameter/owner chain is ambiguous or incompatible.",
                            record.id
                        )));
                        None
                    }
                }
            });
            let bound = owner_record.and_then(|owner| {
                Some((owner, features.get(&(stream, owner.scope_record_index()))?))
            });
            let owner = match (record.owner_record_index(), bound) {
                (_, Some((_, feature))) => Owner::Feature(feature.clone()),
                (Some(index), None) => Owner::Unresolved(index),
                (None, None) => Owner::Document,
            };
            let value = match record.text_value() {
                Some(text) => Value::Text(text.to_owned()),
                None => Value::Number {
                    value: record.evaluated_value(),
                    unit: record.unit().map(|unit| unit.value.to_string()),
                },
            };
            let reading = native_stream(&record.id)
                .and_then(|stream| readings.get(&(stream, record.record_index)));
            let driven = record.driving() == Some(false)
                || reading.is_some_and(|reading| reading.driven);
            Parameter {
                id: ids::neutral_parameter_id(record),
                record: record.id.clone(),
                owner,
                ordinal: bound.map_or(record.source_ordinal, |(owner, _)| owner.local_ordinal()),
                name: record.name().to_owned(),
                expression: record.expression().to_owned(),
                value,
                display: if record.source_kind_str().contains("Diameter Dimension") {
                    Some(Display::Diameter)
                } else if record.source_kind_str().contains("Radius Dimension") {
                    Some(Display::Radius)
                } else {
                    None
                },
                dependencies: Vec::new(),
                role: (record.kind() != DesignParameterKind::User)
                    .then(|| record.source_kind_str().to_owned()),
                comment: record.comment().map(str::to_owned),
                driven: driven.then(|| Driven {
                    measured: reading.and_then(|reading| reading.measured),
                }),
            }
        })
        .collect::<Vec<_>>();
    bind_names(&mut parameters, &feature_order);
    let unordered = order::normalize_parameter_ordinals(&mut parameters)?;
    if unordered != 0 {
        losses.push(F3dLossCode::ParameterOrderBudgetExceeded.note(format!(
            "{unordered} Design parameter owner scope(s) keep their unique ordinal slots and drop their same-scope dependency edges because ordering exceeded the local work cap PARAMETER_ORDER_WORK ({}).",
            order::PARAMETER_ORDER_WORK,
        )));
    }
    parameters.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(parameters)
}

/// Bind the names in each expression. A name is that of a parameter of the
/// same owner, else of the document, else of the one earlier feature that has
/// a parameter of that name.
fn bind_names(parameters: &mut [Parameter], feature_order: &HashMap<FeatureId, u64>) {
    let mut document = HashMap::<(&str, &str), Option<usize>>::new();
    let mut local = HashMap::<(&str, &FeatureId, &str), Option<usize>>::new();
    let mut owned = HashMap::<(&str, &str), Vec<usize>>::new();
    for (index, parameter) in parameters.iter().enumerate() {
        let Some(stream) = native_stream(&parameter.record) else {
            continue;
        };
        let name = parameter.name.as_str();
        match &parameter.owner {
            Owner::Feature(feature) => {
                local
                    .entry((stream, feature, name))
                    .and_modify(|found| *found = None)
                    .or_insert(Some(index));
                owned.entry((stream, name)).or_default().push(index);
            }
            Owner::Document => {
                document
                    .entry((stream, name))
                    .and_modify(|found| *found = None)
                    .or_insert(Some(index));
            }
            Owner::Unresolved(_) => {}
        }
    }
    let precedes = |parameter: usize, consumer: &FeatureId| {
        parameters[parameter]
            .owner
            .feature()
            .and_then(|owner| feature_order.get(owner))
            .zip(feature_order.get(consumer))
            .is_some_and(|(owner, consumer)| owner < consumer)
    };
    let dependencies = parameters
        .iter()
        .map(|parameter| {
            let mut dependencies = Vec::new();
            let Some(stream) = native_stream(&parameter.record)
                .filter(|_| !matches!(parameter.owner, Owner::Unresolved(_)))
            else {
                return dependencies;
            };
            for name in expression_identifiers(&parameter.expression) {
                let found = match parameter.owner.feature() {
                    Some(consumer) => local
                        .get(&(stream, consumer, name))
                        .or_else(|| document.get(&(stream, name)))
                        .copied()
                        .unwrap_or_else(|| {
                            let mut earlier = owned
                                .get(&(stream, name))?
                                .iter()
                                .copied()
                                .filter(|candidate| precedes(*candidate, consumer));
                            earlier.next().filter(|_| earlier.next().is_none())
                        }),
                    None => document.get(&(stream, name)).copied().flatten(),
                };
                let Some(found) = found.map(|found| &parameters[found].id) else {
                    continue;
                };
                if found != &parameter.id && !dependencies.contains(found) {
                    dependencies.push(found.clone());
                }
            }
            dependencies
        })
        .collect::<Vec<_>>();
    for (parameter, dependencies) in parameters.iter_mut().zip(dependencies) {
        parameter.dependencies = dependencies;
    }
}

pub(crate) fn expression_identifiers(expression: &str) -> impl Iterator<Item = &str> {
    let identifier_character = |character: char| {
        character.is_alphanumeric() || matches!(character, '_' | '"' | '$' | '°' | 'µ')
    };
    let mut start = None;
    let mut characters = expression
        .char_indices()
        .chain(std::iter::once((expression.len(), '\0')));
    std::iter::from_fn(move || {
        for (offset, character) in characters.by_ref() {
            if identifier_character(character) {
                start.get_or_insert(offset);
                continue;
            }
            let Some(token_start) = start.take() else {
                continue;
            };
            let token = &expression[token_start..offset];
            if !token
                .chars()
                .next()
                .is_some_and(|character| character.is_alphabetic() || character == '_')
            {
                continue;
            }
            let next = expression[offset..]
                .chars()
                .find(|character| !character.is_whitespace());
            if next == Some('(') {
                continue;
            }
            let previous = expression[..token_start]
                .chars()
                .rev()
                .find(|character| !character.is_whitespace());
            if matches!(token, "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad")
                && previous.is_some_and(|character| character.is_ascii_digit() || character == ')')
            {
                continue;
            }
            return Some(token);
        }
        None
    })
}
