// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited configuration.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{DesignConfiguration, ParameterOverride};
use cadmpeg_ir::design::edit::{evaluate, kind_value, EditError};
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::strictness::Strictness;

use super::carriers::{history_value, scalar_number, write_scalar};
use super::text::references;
use super::{Edit, Patcher, Unwritable};
use crate::design_read::configurations::Configuration;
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
        let configurations = read
            .configurations
            .iter()
            .rev()
            .map(|c| (&c.id, c))
            .collect::<HashMap<_, _>>();
        let active = stored
            .scopes
            .iter()
            .filter_map(|scope| scope.active_configuration.as_ref())
            .collect::<HashSet<_>>();
        let mut based = HashMap::<_, Vec<_>>::new();
        for (i, parameter) in stored.parameters.iter().enumerate() {
            based.entry(&parameter.scope).or_default().push(i);
        }
        let lanes = configuration_lane_assignments(
            self.source.configurations.iter().map(Configuration::slot),
            &self.native.feature_input_lanes,
        )
        .into_iter()
        .rev()
        .map(|(i, lane)| (self.source.configurations[i].id.clone(), lane))
        .collect::<HashMap<_, _>>();
        for (at, before) in stored.configurations.iter().enumerate() {
            let Some(&configuration) = configurations.get(&before.id) else {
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
            if let Some(indices) = based.get(&before.scope) {
                self.configuration_values(
                    at,
                    before,
                    configuration,
                    indices,
                    active.contains(&before.id),
                    lanes.get(&before.id).copied(),
                )?;
            }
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
        indices: &[usize],
        active: bool,
        lane: Option<usize>,
    ) -> Result<(), CodecError> {
        let mut scalars = None;
        for &i in indices {
            let stored = &self.stored.design.parameters[i];
            let replayed = &self.replayed.design.parameters[i];
            let own = configuration.overrides.parameters.get(&stored.id);
            let stated = own != before.overrides.parameters.get(&stored.id);
            if !stated && (active || stored == replayed) {
                continue;
            }
            let value = value_in(replayed, configuration);
            if !stated && value == value_in(stored, before) {
                continue;
            }
            let written = match &value {
                _ if active => Err("the active configuration states no value of its own".into()),
                Some(value) => {
                    let places = scalars.get_or_insert_with(|| {
                        lane.map(|lane| self.configuration_scalars(lane))
                            .unwrap_or_default()
                    });
                    Self::write_configuration_value(
                        &mut self.native,
                        places.get(&stored.id).copied(),
                        replayed,
                        value,
                    )
                }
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
            .as_ref()
            .and_then(|id| {
                let histories = self.native.feature_histories.iter().enumerate();
                histories.into_iter().find_map(|(history, records)| {
                    let mut stated = records.configurations.iter();
                    Some((history, stated.position(|record| record.id == id.as_str())?))
                })
            })
            .ok_or("no stored history record states the configuration")?;
        self.document_names_active(name)?;
        let record = &mut self.native.feature_histories[history].configurations[at];
        name.clone_into(&mut record.name);
        if let Some(stated) = self
            .source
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
        native: &mut crate::native::SldprtNative,
        place: Option<(usize, usize)>,
        parameter: &DesignParameter,
        value: &ParameterValue,
    ) -> Result<(), Unwritable> {
        let (lane, scalar) =
            place.ok_or("no stored scalar of the configuration states the parameter")?;
        let value = history_value(parameter.kind.as_ref(), value)
            .ok_or("the decoder reads no such value")?;
        let number = scalar_number(&value).ok_or("a stored scalar holds a number")?;
        Ok(write_scalar(native, lane, scalar, number)?)
    }

    /// Index unambiguous scalars by parameter for one configuration lane.
    fn configuration_scalars(&self, lane_index: usize) -> HashMap<ParameterId, (usize, usize)> {
        let read = &self.source;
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
        let mut candidates = HashMap::new();
        for (at, scalar) in lane.scalars.iter().enumerate() {
            let next = starts.partition_point(|(offset, _)| *offset < scalar.offset);
            if next == 0
                || starts
                    .get(next)
                    .is_some_and(|(offset, _)| *offset == scalar.offset)
            {
                continue;
            }
            let Some(&name) = names.get(scalar.name.as_str()) else {
                continue;
            };
            let driving = match scalar.role {
                FeatureInputScalarRole::Driving => true,
                FeatureInputScalarRole::Native => false,
                FeatureInputScalarRole::Display => continue,
            };
            candidates
                .entry((next - 1, name))
                .and_modify(|entry: &mut (bool, Option<usize>)| {
                    if driving && !entry.0 {
                        *entry = (true, Some(at));
                    } else if driving == entry.0 {
                        entry.1 = None;
                    }
                })
                .or_insert((driving, Some(at)));
        }
        let positions = starts
            .iter()
            .enumerate()
            .rev()
            .map(|(i, (_, f))| (f.id.as_str(), i))
            .collect::<HashMap<_, _>>();
        let nodes = read
            .nodes
            .iter()
            .rev()
            .map(|n| (&n.id, n.native_ref.as_str()))
            .collect::<HashMap<_, _>>();
        read.parameters
            .iter()
            .filter_map(|p| {
                if is_reference_relation_parameter(&p.properties) {
                    return None;
                }
                let position = positions.get(nodes.get(p.owner.as_ref()?)?)?;
                let at = candidates.get(&(*position, p.name.as_str()))?.1?;
                Some((p.id.clone(), (lane_index, at)))
            })
            .collect()
    }

    /// Makes `active` the active configuration of the scope at `at`.
    fn write_active_configuration(
        &mut self,
        at: usize,
        scope: &ProductDefinitionId,
        active: &ConfigurationId,
    ) -> Result<(), Unwritable> {
        let name = self
            .source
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
        for configuration in &mut self.source.configurations {
            configuration.active = configuration.id == *active;
        }
        Ok(())
    }
}
