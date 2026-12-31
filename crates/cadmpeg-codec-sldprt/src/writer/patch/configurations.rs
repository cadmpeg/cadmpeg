// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited configuration.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{
    nearest_parameter, DesignConfiguration, ParameterOverride,
};
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::expr_eval::{evaluate, kind_value};
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::report::strictness::Strictness;

use super::carriers::{history_value, scalar_number, write_scalar};
use super::{Edit, Patcher, Unwritable};
use crate::writer::patch_active_configuration_xml;
use cadmpeg_check::edit::Editor;

fn override_value(parameter: &DesignParameter, own: &ParameterOverride) -> Option<ParameterValue> {
    own.value.clone().or_else(|| match &own.expression {
        Some(Expression::Neutral(Neutral(node))) => {
            let value = evaluate(node, &mut |_| None).ok()?;
            kind_value(parameter.kind.as_ref()?, value).ok()
        }
        _ => None,
    })
}

/// The value of the parameter in the configuration: its own one or the one of
/// the nearest parent that has one, or the one of the base where neither
/// changes anything that its formula uses. `linked` holds the configurations
/// that the parents are found in.
fn value_in(
    linked: &[DesignConfiguration],
    design: &Design,
    places: &HashMap<&ParameterId, usize>,
    parameter: &DesignParameter,
    configuration: &DesignConfiguration,
) -> Option<ParameterValue> {
    let chain = configuration.chain(|id| linked.iter().find(|held| &held.id == id));
    let levels = || (chain.levels.iter()).map(|level| &level.overrides.parameters);
    if let Some(own) = nearest_parameter(levels(), &parameter.id) {
        return override_value(parameter, own);
    }
    let mut seen = HashSet::new();
    let mut used = vec![parameter];
    while let Some(parameter) = used.pop() {
        let ParameterDefinition::Expression(formula) = &parameter.definition else {
            continue;
        };
        for id in (formula.references().into_iter()).filter_map(ParameterRef::local) {
            if nearest_parameter(levels(), id).is_some() {
                return None;
            }
            if seen.insert(id) {
                used.extend(places.get(id).map(|&at| &design.parameters[at]));
            }
        }
    }
    parameter.value.clone()
}

impl Patcher<'_> {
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
        let places = stored.parameters.iter().enumerate();
        let places = places.map(|(i, parameter)| (&parameter.id, i));
        let places = places.collect::<HashMap<_, _>>();
        let lanes = self
            .lanes
            .iter()
            .rev()
            .map(|&(i, lane)| (self.source.configurations[i].id.clone(), lane))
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
                    ("configurations", before.id.as_str(), ".name"),
                    written,
                )?;
            }
            if let Some(indices) = based.get(&before.scope) {
                self.configuration_values(
                    at,
                    before,
                    configuration,
                    (indices, &places),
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
                (
                    "scopes",
                    before.definition.as_str(),
                    ".active_configuration",
                ),
                written,
            )?;
        }
        Ok(())
    }

    fn configuration_values(
        &mut self,
        at: usize,
        before: &DesignConfiguration,
        configuration: &DesignConfiguration,
        (indices, places): (&[usize], &HashMap<&ParameterId, usize>),
        active: bool,
        lane: Option<usize>,
    ) -> Result<(), CodecError> {
        for &i in indices {
            let stored = &self.stored.design.parameters[i];
            let replayed = &self.replayed.design.parameters[i];
            let own = configuration.overrides.parameters.get(&stored.id);
            let stated = own != before.overrides.parameters.get(&stored.id);
            if !stated && (active || stored == replayed) {
                continue;
            }
            // Only the written document states parents. The stored part holds none.
            let linked = &self.read.design.configurations;
            let value = value_in(
                linked,
                &self.replayed.design,
                places,
                replayed,
                configuration,
            );
            let stored_configurations = &self.stored.design.configurations;
            let old = value_in(
                stored_configurations,
                &self.stored.design,
                places,
                stored,
                before,
            );
            if !stated && value == old && (value.is_some() || stored.value == replayed.value) {
                continue;
            }
            let scalars =
                lane.and_then(|lane| Some((lane, self.scalars[lane].get(&stored.id)?.as_slice())));
            if !stated && scalars.is_none() {
                continue;
            }
            let written = match (&value, scalars) {
                _ if active => Err("the active configuration states no value of its own".into()),
                (None, _) => Err("no literal states its value".into()),
                (_, None) => Err("no stored scalar of the configuration states it".into()),
                (Some(value), Some((lane, [at]))) => {
                    Self::write_configuration_value(&mut self.native, (lane, *at), replayed, value)
                }
                (_, Some(_)) => Err("several stored scalars of the configuration state it".into()),
            };
            let inherited = own.is_none() && configuration.parent.is_some() && written.is_ok();
            if !stated && !inherited {
                match &written {
                    Ok(()) => continue,
                    // The configuration then differs from the base by its own number.
                    Err(Unwritable::Edit(_))
                        if old.is_some() && scalars.is_some_and(|(_, at)| at.len() == 1) =>
                    {
                        let configuration = &mut self.replayed.design.configurations[at];
                        let kept = ParameterOverride {
                            value: old,
                            ..ParameterOverride::new()
                        };
                        configuration
                            .overrides
                            .parameters
                            .insert(stored.id.clone(), kept);
                    }
                    Err(_) => {}
                }
            } else if written.is_ok() {
                // The part links no configuration to a parent, so a number that
                // a parent gave reads back as the configuration's own.
                let kept = if inherited {
                    (value != replayed.value).then(|| ParameterOverride {
                        value,
                        ..ParameterOverride::new()
                    })
                } else {
                    own.cloned()
                };
                let overrides = &mut self.replayed.design.configurations[at].overrides.parameters;
                match kept {
                    Some(kept) => overrides.insert(stored.id.clone(), kept),
                    None => overrides.remove(&stored.id),
                };
                if !stated {
                    continue;
                }
                self.shaped
                    .push((Some(before.id.clone()), stored.id.as_str().to_owned()));
            }
            self.settle(
                Edit::ConfigurationValue(before.id.clone(), stored.id.clone()),
                (
                    "configurations",
                    before.id.as_str(),
                    &format!(".overrides.parameters.{}", stored.id),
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

    fn document_names_active(&self, name: &str) -> Result<(), Unwritable> {
        for section in self.image.scan.sections() {
            patch_active_configuration_xml(self.ctx, section.payload(), name)??;
        }
        Ok(())
    }

    fn write_configuration_value(
        native: &mut crate::native::SldprtNative,
        (lane, scalar): (usize, usize),
        parameter: &DesignParameter,
        value: &ParameterValue,
    ) -> Result<(), Unwritable> {
        let value = history_value(parameter.kind.as_ref(), value)
            .ok_or("the decoder reads no such value")?;
        let number = scalar_number(&value).ok_or("a stored scalar holds a number")?;
        Ok(write_scalar(native, lane, scalar, number)?)
    }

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
        let replayed = Editor::new(&mut self.replayed, &Strictness::default())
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
