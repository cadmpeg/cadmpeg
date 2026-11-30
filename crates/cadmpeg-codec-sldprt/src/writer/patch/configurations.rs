// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited configuration.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{DesignConfiguration, ParameterOverride};
use cadmpeg_ir::design::edit::{evaluate, kind_value, EditError};
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::features::{ConfigurationId, ParameterId};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::strictness::Strictness;

use super::carriers::{history_value, scalar_number, write_scalar};
use super::text::references;
use super::{Edit, Patcher, Unwritable};
use crate::history::configuration::configuration_lane_assignments;
use crate::records::FeatureInputScalarRole;
use crate::resolved_features::relation_geometry::is_reference_relation_parameter;
use crate::resolved_features::scalars::FeatureObjectNames;
use crate::writer::patch_active_configuration_xml;

/// The value of `parameter` that `own` states: the cache, else the value of
/// a literal.
fn override_value(parameter: &DesignParameter, own: &ParameterOverride) -> Option<ParameterValue> {
    own.value.clone().or_else(|| match &own.expression {
        Some(Expression::Neutral(Neutral(node))) => {
            let value = evaluate(node, &mut |_| None).ok()?;
            kind_value(parameter.kind.as_ref()?, value).ok()
        }
        _ => None,
    })
}

/// The value of `parameter` in `configuration`, where no other parameter
/// decides it.
fn value_in(
    parameter: &DesignParameter,
    configuration: &DesignConfiguration,
) -> Option<ParameterValue> {
    match configuration.overrides.parameters.get(&parameter.id) {
        Some(own) => override_value(parameter, own),
        None if references(parameter).is_some() => None,
        None => parameter.value.clone(),
    }
}

impl Patcher<'_> {
    /// The names, parameter values and active configurations that differ.
    pub(super) fn configurations(&mut self) -> Result<(), CodecError> {
        let (read, stored) = (&self.read.design, &self.stored.design);
        for (at, before) in stored.configurations.iter().enumerate() {
            let Some(configuration) = read
                .configurations
                .iter()
                .find(|configuration| configuration.id == before.id)
            else {
                continue;
            };
            if configuration.name != before.name {
                let written = self.write_configuration_name(before, configuration.name.as_ref());
                if written.is_ok() {
                    self.replayed.design.configurations[at]
                        .name
                        .clone_from(&configuration.name);
                }
                self.settle(
                    Edit::ConfigurationName(before.id.clone()),
                    format!("design.configurations[{}].name", before.id),
                    written,
                )?;
            }
            self.configuration_values(at, before, configuration)?;
        }
        for (at, before) in stored.scopes.iter().enumerate() {
            let active = read
                .scopes
                .iter()
                .find(|scope| scope.definition == before.definition)
                .map(|scope| &scope.active_configuration)
                .filter(|active| **active != before.active_configuration);
            let Some(active) = active else {
                continue;
            };
            let written = match active {
                Some(active) => self.write_active_configuration(at, &before.definition, active),
                None => Err("a stored part with configurations has an active one".into()),
            };
            self.settle(
                Edit::ActiveConfiguration(before.definition.clone()),
                format!("design.scopes[{}].active_configuration", before.definition),
                written,
            )?;
        }
        Ok(())
    }

    /// The parameter values that differ in the configuration at `at`: those
    /// it states, and those of the base that an edit changes.
    fn configuration_values(
        &mut self,
        at: usize,
        before: &DesignConfiguration,
        configuration: &DesignConfiguration,
    ) -> Result<(), CodecError> {
        let active = self
            .stored
            .design
            .scopes
            .iter()
            .any(|scope| scope.active_configuration.as_ref() == Some(&before.id));
        let based = self
            .stored
            .design
            .parameters
            .iter()
            .zip(&self.replayed.design.parameters)
            .filter(|(stored, _)| stored.scope == before.scope)
            .map(|(stored, replayed)| (stored.clone(), replayed.clone()))
            .collect::<Vec<_>>();
        for (stored, replayed) in based {
            let own = configuration.overrides.parameters.get(&stored.id);
            let stated = own != before.overrides.parameters.get(&stored.id);
            let value = value_in(&replayed, configuration);
            if !stated && (active || value == value_in(&stored, before)) {
                continue;
            }
            let written = match &value {
                _ if active => Err("the active configuration states no value of its own".into()),
                Some(value) => self.write_configuration_value(before, &replayed, value),
                None => Err("no literal states its value".into()),
            };
            if !stated {
                match written {
                    Err(Unwritable::Session(limit)) => return Err(limit.into()),
                    Ok(()) | Err(Unwritable::Edit(_)) => continue,
                }
            }
            if written.is_ok() {
                let overrides = &mut self.replayed.design.configurations[at].overrides.parameters;
                match own {
                    Some(own) => overrides.insert(stored.id.clone(), own.clone()),
                    None => overrides.remove(&stored.id),
                };
                self.shaped
                    .push((Some(before.id.clone()), stored.id.as_str().to_owned()));
            }
            self.settle(
                Edit::ConfigurationValue(before.id.clone(), stored.id.clone()),
                format!(
                    "design.configurations[{}].overrides.parameters.{}",
                    before.id, stored.id
                ),
                written,
            )?;
        }
        Ok(())
    }

    fn write_configuration_name(
        &mut self,
        configuration: &DesignConfiguration,
        name: Option<&NonBlankString>,
    ) -> Result<(), Unwritable> {
        let name = name.ok_or("a stored history record has a name")?.as_str();
        let (history, at) = configuration
            .native_ref
            .as_deref()
            .and_then(|id| {
                let histories = self.native.feature_histories.iter().enumerate();
                histories.into_iter().find_map(|(history, records)| {
                    let mut stated = records.configurations.iter();
                    Some((history, stated.position(|record| record.id == id)?))
                })
            })
            .ok_or("no stored history record states the configuration")?;
        self.document_names_active(name)?;
        let record = &mut self.native.feature_histories[history].configurations[at];
        name.clone_into(&mut record.name);
        if let Some(stated) = self
            .written
            .model
            .configurations
            .iter_mut()
            .find(|stated| stated.id == configuration.id)
        {
            stated.name = Some(name.to_owned());
        }
        Ok(())
    }

    /// Whether each document XML of the source takes `name` for its active
    /// configuration.
    fn document_names_active(&self, name: &str) -> Result<(), Unwritable> {
        for section in self.image.scan.sections() {
            patch_active_configuration_xml(self.ctx, section.payload(), name)??;
        }
        Ok(())
    }

    /// Writes `value` to the scalar that states `parameter` in the lane of
    /// `configuration`.
    fn write_configuration_value(
        &mut self,
        configuration: &DesignConfiguration,
        parameter: &DesignParameter,
        value: &ParameterValue,
    ) -> Result<(), Unwritable> {
        let (lane, scalar) = self
            .configuration_scalar(&configuration.id, &parameter.id)
            .ok_or("no stored scalar of the configuration states the parameter")?;
        let value = history_value(parameter.kind.as_ref(), value)
            .ok_or("the decoder reads no such value")?;
        let number = scalar_number(&value).ok_or("a stored scalar holds a number")?;
        write_scalar(&mut self.native, lane, scalar, number)?;
        if let Some(stated) = self
            .written
            .model
            .configurations
            .iter_mut()
            .find(|stated| stated.id == configuration.id)
        {
            stated.parameter_values.insert(
                parameter.id.clone(),
                crate::arenas::parameters::value(&value),
            );
        }
        Ok(())
    }

    /// The place of the one scalar that states the parameter in the lane of
    /// the configuration.
    fn configuration_scalar(
        &self,
        configuration: &ConfigurationId,
        parameter: &ParameterId,
    ) -> Option<(usize, usize)> {
        let model = &self.written.model;
        let parameter = model
            .parameters
            .iter()
            .find(|candidate| candidate.id == *parameter)
            .filter(|parameter| !is_reference_relation_parameter(&parameter.properties))?;
        let owner = parameter.owner.as_ref()?;
        let record = model
            .features
            .iter()
            .find(|feature| feature.id == *owner)?
            .native_ref
            .as_deref()?;
        let (_, lane_index) = configuration_lane_assignments(
            crate::arenas::configurations::slots(&model.configurations),
            &self.native.feature_input_lanes,
        )
        .into_iter()
        .find(|(index, _)| model.configurations[*index].id == *configuration)?;
        let lane = &self.native.feature_input_lanes[lane_index];
        let names = lane
            .names
            .iter()
            .map(|name| (name.id.as_str(), name.value.as_str()))
            .collect::<HashMap<_, _>>();
        let object_names = FeatureObjectNames::new(&lane.names);
        let mut starts = self
            .native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(|feature| object_names.of(feature).map(|name| (name.offset, feature)))
            .collect::<Vec<_>>();
        starts.sort_by_key(|(offset, _)| *offset);
        let position = starts
            .iter()
            .position(|(_, feature)| feature.id == record)?;
        let start = starts[position].0;
        let end = starts.get(position + 1).map(|(offset, _)| *offset);
        let mut candidates = BTreeMap::<bool, Vec<usize>>::new();
        for (at, scalar) in lane.scalars.iter().enumerate() {
            let inside = scalar.offset > start && end.is_none_or(|end| scalar.offset < end);
            if !inside || names.get(scalar.name.as_str()) != Some(&parameter.name.as_str()) {
                continue;
            }
            let driving = match scalar.role {
                FeatureInputScalarRole::Driving => true,
                FeatureInputScalarRole::Native => false,
                FeatureInputScalarRole::Display => continue,
            };
            candidates.entry(driving).or_default().push(at);
        }
        let (_, candidates) = candidates.pop_last()?;
        match candidates.as_slice() {
            [scalar] => Some((lane_index, *scalar)),
            _ => None,
        }
    }

    /// Makes `active` the active configuration of the scope at `at`.
    fn write_active_configuration(
        &mut self,
        at: usize,
        scope: &ProductDefinitionId,
        active: &ConfigurationId,
    ) -> Result<(), Unwritable> {
        let name = self
            .written
            .model
            .configurations
            .iter()
            .find(|configuration| configuration.id == *active)
            .and_then(|configuration| configuration.name.as_deref())
            .ok_or("no stored history record states the configuration")?;
        self.document_names_active(name)?;
        let replayed = self
            .replayed
            .edit(&Strictness::default())
            .and_then(|mut editor| editor.set_active_configuration(scope, active));
        match replayed {
            Ok(()) => {}
            Err(EditError::ResourceLimit(limit)) => return Err(Unwritable::Session(limit)),
            Err(_) => {
                self.replayed.design.scopes[at].active_configuration = Some(active.clone());
            }
        }
        for configuration in &mut self.written.model.configurations {
            configuration.active = configuration.id == *active;
        }
        Ok(())
    }
}
