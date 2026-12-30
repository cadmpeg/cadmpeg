// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited parameter or feature.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use crate::design_read::parameters::ParameterValue as HistoryValue;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::text::{stored_scale, Text};
use super::{Patcher, Unwritable};
use crate::design_read::DesignRead;
use crate::design_v11::parameters::typed_cache;
use crate::equation;
use crate::history::literals::format_parameter_value;
use crate::history::parameters::eval::exact_integer_f64;
use crate::history::parameters::{evaluate_parameters, rewrite_parameter_expression};
use crate::native::SldprtNative;
use crate::records::{FeatureInputLane, FeatureInputScalarRole};
use crate::resolved_features::relation_geometry::is_reference_relation_parameter;
use crate::resolved_features::scalars::{stating, FeatureObjects};
use crate::resolved_features::suppression;
use crate::stored::NATIVE_TO_IR;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureInputRename {
    pub(crate) lane: String,
    pub(crate) name_index: usize,
    pub(crate) value: NonBlankString,
}

const SAME_VALUE: f64 = 1.0e-9;
/// The size in SI units below which two numbers differ by rounding alone.
const SAME_VALUE_FLOOR: f64 = 1.0e-3;

/// For each stream, the places of the scalars that state each parameter.
pub(super) type StatingScalars = Vec<HashMap<ParameterId, Vec<usize>>>;

/// The stored scalar of an edited parameter.
enum StoredScalar {
    None,
    /// Scalars of its name, and no single one with its value.
    Unresolved,
    At(usize, usize),
}

pub(super) fn stating_scalars(native: &SldprtNative, read: &DesignRead) -> StatingScalars {
    let nodes = read
        .nodes
        .iter()
        .rev()
        .map(|node| (&node.id, node.native_ref.as_str()))
        .collect::<HashMap<_, _>>();
    let features_by_id = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .map(|feature| (feature.id.as_str(), feature))
        .collect::<HashMap<_, _>>();
    let of_lane = |lane: &FeatureInputLane| {
        let lane_scalars = crate::resolved_features::parameters::LaneScalars::new(
            lane,
            FeatureObjects::new(&native.feature_histories, lane),
        );
        let has_value_only = lane
            .scalars
            .iter()
            .any(|scalar| lane_scalars.is_value_only(scalar));
        let stated = if has_value_only {
            crate::resolved_features::parameter_classes::stated_parameters(lane, None)
        } else {
            HashMap::new()
        };
        let mut named = HashMap::<_, Vec<_>>::new();
        for (at, scalar) in lane.scalars.iter().enumerate() {
            let owner = lane_scalars.owner_id(scalar);
            let name = lane_scalars.name(scalar);
            if lane_scalars.is_value_only(scalar) {
                let is_count = matches!(
                    stated.get(scalar.id.as_str()),
                    Some(
                        crate::resolved_features::parameter_classes::Statement::Parameter(
                            crate::resolved_features::parameter_classes::StatedParameter::Count(_),
                        )
                    )
                );
                let kept = owner
                    .and_then(|id| features_by_id.get(id).copied())
                    .zip(name)
                    .is_some_and(|(feature, name)| {
                        crate::resolved_features::parameters::LaneScalars::keeps_value_only(
                            scalar,
                            feature,
                            name.value.as_str(),
                            lane_scalars.unit(scalar.id.as_str()).or_else(|| {
                                crate::resolved_features::parameters::scalar_unit_from_feature_parameter(
                                    feature,
                                    name.value.as_str(),
                                )
                            }),
                            is_count,
                        )
                    });
                if !kept {
                    continue;
                }
            }
            if let (Some(feature), Some(name)) = (owner, name) {
                named
                    .entry((feature, name.value.as_str()))
                    .or_default()
                    .push(at);
            }
        }
        read.parameters
            .iter()
            .filter(|parameter| !is_reference_relation_parameter(&parameter.properties))
            .filter_map(|parameter| {
                let feature = *nodes.get(parameter.owner.as_ref()?)?;
                let named = named.get(&(feature, parameter.name.as_str()))?.clone();
                let stating = stating(named, |&at| lane.scalars[at].role);
                (!stating.is_empty()).then(|| (parameter.id.clone(), stating))
            })
            .collect()
    };
    native.feature_input_lanes.iter().map(of_lane).collect()
}

type RecordPlace = (usize, usize);

impl Patcher<'_> {
    fn record(&self, id: &str) -> Option<RecordPlace> {
        self.native
            .feature_histories
            .iter()
            .enumerate()
            .find_map(|(history, records)| {
                let at = records.features.iter().position(|record| record.id == id)?;
                Some((history, at))
            })
    }

    pub(super) fn feature_record(&self, feature: &Feature) -> Result<RecordPlace, Unwritable> {
        let place = feature
            .native_ref
            .as_ref()
            .and_then(|id| self.record(id.as_str()))
            .ok_or("no stored history record states the feature")?;
        let features = &self.stored.design.features;
        let stated = features
            .iter()
            .filter(|stated| stated.native_ref == feature.native_ref)
            .count();
        match stated {
            1 => Ok(place),
            _ => Err("the stored history record states more than one feature".into()),
        }
    }

    fn parameter_record<'p>(
        &self,
        parameter: &'p DesignParameter,
    ) -> Option<(RecordPlace, &'p str)> {
        let name = parameter.name.as_ref()?.as_str();
        let stated = self
            .source
            .parameters
            .iter()
            .find(|stated| stated.id == parameter.id)?;
        let owner = self
            .source
            .nodes
            .iter()
            .find(|node| Some(&node.id) == stated.owner.as_ref())?;
        let place = self.record(&owner.native_ref)?;
        let record = &self.native.feature_histories[place.0].features[place.1];
        record
            .parameters
            .contains_key(name)
            .then_some((place, name))
    }

    pub(super) fn stored_text(&self, parameter: &DesignParameter) -> Option<&str> {
        let (place, name) = self.parameter_record(parameter)?;
        self.native.feature_histories[place.0].features[place.1]
            .parameters
            .get(name)
            .map(String::as_str)
    }

    fn scalar(&self, parameter: &DesignParameter) -> StoredScalar {
        let streams = &self.native.feature_input_lanes;
        if let Some(id) = &parameter.native_ref {
            let bound = streams.iter().enumerate().find_map(|(lane, records)| {
                let at = records.scalars.iter().position(|scalar| {
                    scalar.id == id.as_str() && scalar.role != FeatureInputScalarRole::Display
                })?;
                Some(StoredScalar::At(lane, at))
            });
            return bound.unwrap_or(StoredScalar::None);
        }
        let of_lane = |(lane, scalars): (usize, &HashMap<_, Vec<usize>>)| {
            let places = scalars.get(&parameter.id).into_iter().flatten();
            places.map(|&at| (lane, at)).collect::<Vec<_>>()
        };
        let stating = self.scalars.iter().enumerate().flat_map(of_lane);
        let stating = stating.collect::<Vec<_>>();
        let configurations = &self.source.configurations;
        let mut lanes = self.lanes.iter();
        let active = lanes.find(|(configuration, _)| configurations[*configuration].active);
        let is_active = |place: &(usize, usize)| active.is_none_or(|(_, lane)| *lane == place.0);
        let number = parameter.value.as_ref();
        let number = number
            .and_then(|value| history_value(parameter.kind.as_ref(), value))
            .and_then(|value| scalar_number(&value));
        let mut same = stating.clone();
        same.retain(|&(lane, at)| {
            let stored = streams[lane].scalars[at].value.map(FiniteReal::get);
            stored.zip(number).is_some_and(|(stored, number)| {
                (stored - number).abs() <= SAME_VALUE * number.abs().max(SAME_VALUE_FLOOR)
            })
        });
        if stating.iter().any(is_active) {
            same.retain(is_active);
        }
        match same.as_slice() {
            [(lane, at)] => StoredScalar::At(*lane, *at),
            _ if stating.iter().any(is_active) => StoredScalar::Unresolved,
            _ => StoredScalar::None,
        }
    }

    fn pmi_record(&self, parameter: &DesignParameter) -> bool {
        self.source
            .parameters
            .iter()
            .any(|stated| stated.id == parameter.id && stated.pmi.is_some())
    }

    pub(super) fn parameter_text(
        &self,
        parameter: &DesignParameter,
        expression: &Expression,
    ) -> Result<Option<Text>, Unwritable> {
        if let Some(stored) = self.stored_text(parameter) {
            let text = self.expression_text(parameter, expression, stored)?;
            return Ok(Some(text));
        }
        let stored = matches!(self.scalar(parameter), StoredScalar::At(..));
        if !stored && !self.pmi_record(parameter) {
            return Err("no stored record states the parameter".into());
        }
        match self.expression_text(parameter, expression, "")? {
            Text::Literal(_) => Ok(None),
            Text::Source(_) => Err("only a stored value states the parameter, and no text".into()),
        }
    }

    pub(super) fn write_parameter(
        &mut self,
        before: &DesignParameter,
        parameter: &DesignParameter,
        text: Option<Text>,
    ) -> Result<(), CodecError> {
        if let (Some(text), Some(((history, at), name))) = (&text, self.parameter_record(before)) {
            let record = &mut self.native.feature_histories[history].features[at];
            if let Some(stored) = record.parameters.get_mut(name) {
                *stored = match text {
                    Text::Literal(text) => {
                        stored_scale(stored, before.value.as_ref(), parameter.value.as_ref())
                            .unwrap_or_else(|| text.clone())
                    }
                    Text::Source(text) => text.clone(),
                };
            }
        }
        let value = parameter
            .value
            .as_ref()
            .and_then(|value| history_value(parameter.kind.as_ref(), value));
        if let Some(value) = value.as_ref().filter(|_| before.value != parameter.value) {
            self.write_value(before, value)?;
        }
        self.values.insert(parameter.id.clone());
        if let Some(stated) = self
            .source
            .parameters
            .iter_mut()
            .find(|stated| stated.id == parameter.id)
        {
            if let Some(Text::Literal(text) | Text::Source(text)) = text {
                stated.expression = text;
            }
            stated.value = value;
        }
        Ok(())
    }

    fn write_value(
        &mut self,
        parameter: &DesignParameter,
        value: &HistoryValue,
    ) -> Result<(), CodecError> {
        if let Some(((history, at), name)) = self.parameter_record(parameter) {
            let stated = self.native.feature_histories[history].features[at]
                .dimension_properties
                .get_mut(name)
                .and_then(|properties| properties.get_mut("Value"));
            if let Some(stated) = stated {
                *stated = format_parameter_value(value);
            }
        }
        match (self.scalar(parameter), scalar_number(value)) {
            (StoredScalar::None, _) => Ok(()),
            (StoredScalar::At(lane, at), Some(number)) => {
                write_scalar(&mut self.native, lane, at, number)
            }
            (StoredScalar::At(..), None) | (StoredScalar::Unresolved, _) => {
                self.unresolved.push(parameter.id.as_str().to_owned());
                Ok(())
            }
        }
    }

    pub(super) fn write_driven(
        &mut self,
        driven: &[(&DesignParameter, &DesignParameter)],
    ) -> Result<(), CodecError> {
        evaluate_parameters(
            self.ctx,
            &self.native.feature_histories,
            &mut self.source.parameters,
            crate::design_v11::length_unit(&self.image.scan),
        )?;
        for (before, parameter) in driven {
            let value = self
                .source
                .parameters
                .iter()
                .find(|stated| stated.id == parameter.id)
                .and_then(|stated| stated.value.clone())
                .filter(|value| {
                    let kind = parameter.kind.as_ref();
                    kind.is_none_or(|kind| has_kind(kind, value))
                });
            if let Some(value) = value {
                self.write_value(before, &value)?;
            }
        }
        Ok(())
    }

    pub(super) fn write_feature_name(
        &mut self,
        feature: &Feature,
        name: Option<&str>,
    ) -> Result<(), Unwritable> {
        let (history, at) = self.feature_record(feature)?;
        let name = name
            .and_then(|name| NonBlankString::new(name.to_owned()))
            .ok_or("a stored history record has a name")?;
        let record = &self.native.feature_histories[history].features[at];
        let old = record.name.clone();
        let renames = feature_input_renames(&self.native, record, &name)?;
        self.renames.extend(renames);
        name.as_str()
            .clone_into(&mut self.native.feature_histories[history].features[at].name);
        self.rename_references(&feature.id, &old, name.as_str());
        Ok(())
    }

    fn rename_references(&mut self, feature: &FeatureId, old: &str, new: &str) {
        let stored = self.stored;
        let owner = ParameterOwner::Feature(feature.clone());
        let owned = stored
            .design
            .parameters
            .iter()
            .filter(|p| p.owner.as_ref() == Some(&owner))
            .map(|p| &p.id)
            .collect::<HashSet<_>>();
        let parameters = self
            .source
            .parameters
            .iter()
            .rev()
            .map(|p| (&p.id, p))
            .collect::<HashMap<_, _>>();
        let nodes = self
            .source
            .nodes
            .iter()
            .rev()
            .map(|n| (&n.id, n.native_ref.as_str()))
            .collect::<HashMap<_, _>>();
        let mut records = HashMap::new();
        for (history, h) in self.native.feature_histories.iter().enumerate() {
            for (at, f) in h.features.iter().enumerate() {
                records.entry(f.id.clone()).or_insert((history, at));
            }
        }
        for (i, parameter) in stored.design.parameters.iter().enumerate() {
            let Some(stated) = parameters.get(&parameter.id) else {
                continue;
            };
            let Some(name) = parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
            else {
                continue;
            };
            let Some(&(history, at)) = stated
                .owner
                .as_ref()
                .and_then(|id| nodes.get(id))
                .and_then(|id| records.get(*id))
            else {
                continue;
            };
            let record = &mut self.native.feature_histories[history].features[at];
            if !record.parameters.contains_key(name) {
                continue;
            }
            if parameter.owner.as_ref() == Some(&owner) {
                let stated = record
                    .dimension_properties
                    .get_mut(name)
                    .and_then(|properties| properties.get_mut("EquationId"));
                if let Some(equation) = stated {
                    if let Some(base) = equation.strip_suffix(&format!("@{old}")) {
                        *equation = format!("{base}@{new}");
                    }
                }
            }
            let Some(text) = record.parameters.get_mut(name) else {
                continue;
            };
            let refers = stated.dependencies.iter().any(|id| owned.contains(id));
            if !refers {
                continue;
            }
            let aliases = equation::names(text)
                .into_iter()
                .flatten()
                .filter_map(|name| {
                    let renamed = format!("{}@{new}", name.text.strip_suffix(&format!("@{old}"))?);
                    Some((name.text.into_owned(), renamed))
                })
                .collect::<HashMap<_, _>>();
            if let Some(rewritten) = rewrite_parameter_expression(text, &aliases) {
                *text = rewritten;
            }
            let replayed = self.replayed.design.parameters.get_mut(i);
            if let Some(ParameterDefinition::Expression(Expression::Source { tokens, .. })) =
                replayed.map(|parameter| &mut parameter.definition)
            {
                for token in tokens {
                    if let ExpressionToken::Text(text) = token {
                        if let Some(rewritten) = rewrite_parameter_expression(text, &aliases) {
                            *text = rewritten;
                        }
                    }
                }
            }
        }
    }

    pub(super) fn write_suppressed(
        &mut self,
        feature: &Feature,
        flag: bool,
    ) -> Result<(), Unwritable> {
        let (history, at) = self.feature_record(feature)?;
        let record = &self.native.feature_histories[history].features[at];
        let tree = record.suppressed;
        let object = record.source_value();
        let lanes = self
            .lanes
            .iter()
            .map(|&(configuration, lane)| {
                let field = object.and_then(|object| {
                    let lane = &self.native.feature_input_lanes[lane];
                    suppression::fields(lane, self.source.flag_fields.get(&lane.id))
                        .get(&object)
                        .copied()
                        .flatten()
                });
                (
                    self.source.configurations[configuration].active,
                    lane,
                    field,
                )
            })
            .collect::<Vec<_>>();
        let lane_carried = !tree
            && lanes
                .iter()
                .any(|(active, _, field)| *active && field.is_some());
        let overrides = || {
            self.replayed
                .design
                .configurations
                .iter()
                .filter_map(|configuration| configuration.overrides.features.get(&feature.id))
        };
        if !lane_carried && flag && overrides().any(|own| own.suppressed == Some(false)) {
            return Err(
                "the feature tree carries the suppression, which then holds in every \
                 configuration, and a configuration builds the feature"
                    .into(),
            );
        }
        if !lane_carried {
            self.native.feature_histories[history].features[at].suppressed = flag;
        }
        if let Some(Dimension::Literal(base)) = feature.suppressed {
            for (_, lane, field) in lanes {
                let Some(field) = field else {
                    continue;
                };
                let payload = &mut self.native.feature_input_lanes[lane].native_payload;
                let stored = field
                    .checked_add(2)
                    .and_then(|end| payload.get_mut(field..end));
                if let Some(stored) =
                    stored.filter(|stored| **stored == u16::from(base).to_le_bytes())
                {
                    stored.copy_from_slice(&u16::from(flag).to_le_bytes());
                }
            }
        }
        for configuration in &mut self.replayed.design.configurations {
            let features = &mut configuration.overrides.features;
            let Some(own) = features.get_mut(&feature.id) else {
                continue;
            };
            if own.suppressed == Some(flag) {
                own.suppressed = None;
                if own.definition.is_none() {
                    features.remove(&feature.id);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn write_scalar(
    native: &mut SldprtNative,
    lane: usize,
    at: usize,
    number: f64,
) -> Result<(), CodecError> {
    let lane = &mut native.feature_input_lanes[lane];
    let scalar = &mut lane.scalars[at];
    if scalar.value.is_none() {
        return Err(CodecError::NotImplemented(
            "SLDPRT scalar cell is not an f64".into(),
        ));
    }
    let value = FiniteReal::new(number)
        .ok_or_else(|| CodecError::malformed("SLDPRT scalar update is non-finite"))?;
    let offset = usize::try_from(scalar.offset)
        .map_err(|_| CodecError::Malformed("SLDPRT scalar offset exceeds address space".into()))?;
    let end = offset.checked_add(8).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "SLDPRT scalar {} offset overflows address space",
            scalar.id
        ))
    })?;
    lane.native_payload
        .get_mut(offset..end)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "SLDPRT scalar {} lies outside its payload",
                scalar.id
            ))
        })?
        .copy_from_slice(&number.to_le_bytes());
    scalar.value = Some(value);
    Ok(())
}

pub(super) fn scalar_number(value: &HistoryValue) -> Option<f64> {
    match value {
        HistoryValue::Length(length) => Some(length.get() / NATIVE_TO_IR),
        HistoryValue::Angle(angle) => Some(angle.get()),
        HistoryValue::Real(number) => Some(number.get()),
        HistoryValue::Integer(integer) => exact_integer_f64(*integer),
        HistoryValue::Boolean(flag) => Some(f64::from(*flag)),
        HistoryValue::String(_) => None,
    }
}

fn has_kind(kind: &ValueKind, value: &HistoryValue) -> bool {
    match (kind, value) {
        (ValueKind::Integer, HistoryValue::Real(number)) => number.get().fract() == 0.0,
        _ => typed_cache(kind, value.clone()).is_some(),
    }
}

pub(super) fn history_value(
    kind: Option<&ValueKind>,
    value: &ParameterValue,
) -> Option<HistoryValue> {
    Some(match value {
        ParameterValue::Number(number) => match kind {
            Some(ValueKind::Quantity(Quantity::LENGTH)) => {
                HistoryValue::Length(Length::new(number.get())?)
            }
            Some(ValueKind::Quantity(Quantity::ANGLE)) => {
                HistoryValue::Angle(Angle::new(number.get())?)
            }
            _ => HistoryValue::Real(*number),
        },
        ParameterValue::Integer(integer) => HistoryValue::Integer(*integer),
        ParameterValue::Boolean(flag) => HistoryValue::Boolean(*flag),
        ParameterValue::Text(text) => HistoryValue::String(text.clone()),
    })
}

/// The rename of the object name of the record in each stream that holds it.
fn feature_input_renames(
    native: &SldprtNative,
    record: &crate::records::Feature,
    name: &NonBlankString,
) -> Result<Vec<FeatureInputRename>, Unwritable> {
    let Some(input_class) = &record.input_class else {
        return Ok(Vec::new());
    };
    let mut matches = Vec::<(usize, usize)>::new();
    for (lane_index, lane) in native.feature_input_lanes.iter().enumerate() {
        for class in lane
            .classes
            .iter()
            .filter(|class| class.name == *input_class)
        {
            let name_offset = class
                .offset
                .checked_add(6)
                .and_then(|at| {
                    at.checked_add(cadmpeg_core::decode::u64_from_index(class.name.len()))
                })
                .ok_or_else(|| CodecError::Malformed("SLDPRT class name offset overflow".into()))?;
            if let Some((name_index, _)) = lane
                .names
                .iter()
                .enumerate()
                .find(|(_, name)| name.offset == name_offset && name.value == record.name)
            {
                matches.push((lane_index, name_index));
            }
        }
    }
    if matches.is_empty() {
        matches = native
            .feature_input_lanes
            .iter()
            .enumerate()
            .flat_map(|(lane_index, lane)| {
                lane.names
                    .iter()
                    .enumerate()
                    .filter(|(_, name)| name.value == record.name)
                    .map(move |(name_index, _)| (lane_index, name_index))
            })
            .collect();
    }
    if matches.is_empty() || matches.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(format!(
            "the serialized object name {:?} is not uniquely linked",
            record.name
        )
        .into());
    }
    let renames = matches
        .into_iter()
        .map(|(lane, name_index)| FeatureInputRename {
            lane: native.feature_input_lanes[lane].id.clone(),
            name_index,
            value: name.clone(),
        });
    Ok(renames.collect())
}
