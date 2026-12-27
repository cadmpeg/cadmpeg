// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited parameter or feature.

use std::collections::{HashMap, HashSet};

use crate::design_read::parameters::ParameterValue as HistoryValue;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::text::{stored_scale, Text};
use super::{Patcher, Unwritable};
use crate::design_read::configurations::Configuration;
use crate::design_v11::parameters::typed_cache;
use crate::equation;
use crate::history::literals::format_parameter_value;
use crate::history::parameters::eval::exact_integer_f64;
use crate::history::parameters::{evaluate_parameters, rewrite_parameter_expression};
use crate::native::SldprtNative;
use crate::records::FeatureInputScalarRole;
use crate::resolved_features::assembly::configuration_lane_assignments;
use crate::resolved_features::suppression;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureInputRename {
    pub(crate) lane: String,
    pub(crate) name_index: usize,
    pub(crate) value: NonBlankString,
}

const SAME_VALUE: f64 = 1.0e-9;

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

    fn scalar(&self, parameter: &DesignParameter) -> Option<(usize, usize)> {
        let Some(id) = parameter
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            return self.unbound_scalar(parameter);
        };
        self.native
            .feature_input_lanes
            .iter()
            .enumerate()
            .find_map(|(lane, records)| {
                let at = records.scalars.iter().position(|scalar| {
                    scalar.id == id && scalar.role != FeatureInputScalarRole::Display
                })?;
                Some((lane, at))
            })
    }

    fn unbound_scalar(&self, parameter: &DesignParameter) -> Option<(usize, usize)> {
        let ((history, at), name) = self.parameter_record(parameter)?;
        let record = &self.native.feature_histories[history].features[at].id;
        let value = history_value(parameter.kind.as_ref(), parameter.value.as_ref()?)?;
        let number = scalar_number(&value)?;
        let mut candidates = Vec::new();
        for (lane, records) in self.native.feature_input_lanes.iter().enumerate() {
            let names = records
                .names
                .iter()
                .filter(|n| n.value == name)
                .map(|n| n.id.as_str())
                .collect::<HashSet<_>>();
            for (at, scalar) in records.scalars.iter().enumerate() {
                let named = names.contains(scalar.name.as_str());
                let same = scalar
                    .value
                    .is_some_and(|value| (value.get() - number).abs() <= SAME_VALUE * number.abs());
                if scalar.feature_ref.as_deref() == Some(record.as_str()) && named && same {
                    candidates.push((scalar.role, (lane, at)));
                }
            }
        }
        let role = [
            FeatureInputScalarRole::Driving,
            FeatureInputScalarRole::Native,
        ]
        .into_iter()
        .find(|role| candidates.iter().any(|(stated, _)| stated == role))?;
        candidates.retain(|(stated, _)| *stated == role);
        match candidates.as_slice() {
            [(_, place)] => Some(*place),
            _ => None,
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
        if self.scalar(parameter).is_none() && !self.pmi_record(parameter) {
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
        if let (Some((lane, at)), Some(number)) = (self.scalar(parameter), scalar_number(value)) {
            write_scalar(&mut self.native, lane, at, number)?;
        }
        Ok(())
    }

    pub(super) fn write_driven(&mut self, driven: &[&DesignParameter]) -> Result<(), CodecError> {
        evaluate_parameters(
            self.ctx,
            &self.native.feature_histories,
            &mut self.source.parameters,
        )?;
        for parameter in driven {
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
                self.write_value(parameter, &value)?;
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
        if let Some(rename) = feature_input_rename(&self.native, record, &name)? {
            self.renames.push(rename);
        }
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
        let lanes = configuration_lane_assignments(
            self.source.configurations.iter().map(Configuration::slot),
            &self.native.feature_input_lanes,
        )
        .into_iter()
        .map(|(configuration, lane)| {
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
                let stored = payload.get_mut(field..field + 2);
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
    lane.native_payload
        .get_mut(offset..offset + 8)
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
        HistoryValue::Length(length) => Some(length.get() / 1000.0),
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

fn feature_input_rename(
    native: &SldprtNative,
    record: &crate::records::Feature,
    name: &NonBlankString,
) -> Result<Option<FeatureInputRename>, Unwritable> {
    let Some(input_class) = &record.input_class else {
        return Ok(None);
    };
    let mut matches = Vec::<(usize, usize)>::new();
    for (lane_index, lane) in native.feature_input_lanes.iter().enumerate() {
        for class in lane
            .classes
            .iter()
            .filter(|class| class.name == *input_class)
        {
            let name_offset =
                class.offset + 6 + cadmpeg_core::decode::u64_from_index(class.name.len());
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
    let [(lane, name_index)] = matches.as_slice() else {
        return Err(format!(
            "the serialized object name {:?} is not uniquely linked",
            record.name
        )
        .into());
    };
    Ok(Some(FeatureInputRename {
        lane: native.feature_input_lanes[*lane].id.clone(),
        name_index: *name_index,
        value: name.clone(),
    }))
}
