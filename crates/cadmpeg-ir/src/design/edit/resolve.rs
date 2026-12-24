// SPDX-License-Identifier: Apache-2.0
//! Resolution through configurations (§5.11): a configuration's value is its
//! own where it states one, else its parent's resolved value, else the
//! base's.

use std::collections::{BTreeMap, HashMap};

use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use super::EditError;
use crate::design::configuration::{
    Arrangement, ChainEnd, DesignConfiguration, Overrides, OwnValues, ParameterOverride, Stated,
};
use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureDefinition};
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId, ParameterProgramId};
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::program::ParameterProgram;
use crate::design::refs::ConfigurationRef;
use crate::design::scope::DesignScope;
use crate::design::selection::{OccurrencePath, StepRef};
use crate::document::Design;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::CadIr;

/// The parameter overrides of one configuration, arrangement, or occurrence.
pub(super) type ParameterOverrides = BTreeMap<ParameterId, ParameterOverride>;

impl Design {
    pub(super) fn design_scope(&self, definition: &ProductDefinitionId) -> Option<&DesignScope> {
        self.scopes
            .iter()
            .find(|scope| &scope.definition == definition)
    }

    /// The configuration and its ancestors, nearest first.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownConfiguration`] for a configuration the
    /// design does not hold, [`EditError::ConfigurationCycle`] where its
    /// parents form a cycle, and [`EditError::Unstated`] where one of them is
    /// marked: what resolves through it is not known (§5.11).
    pub(crate) fn configuration_chain(
        &self,
        configuration: &ConfigurationId,
    ) -> Result<Vec<&DesignConfiguration>, EditError> {
        let held = |id: &ConfigurationId| {
            self.configurations
                .iter()
                .find(|candidate| &candidate.id == id)
        };
        let chain = held(configuration)
            .ok_or_else(|| EditError::UnknownConfiguration(configuration.clone()))?
            .chain(held);
        if let Some(marked) = chain.marked() {
            return Err(EditError::Unstated(marked.id.as_str().to_owned()));
        }
        match chain.end {
            ChainEnd::Base => Ok(chain.levels),
            ChainEnd::Cycle(id) => Err(EditError::ConfigurationCycle(id.clone())),
            ChainEnd::Missing(id) => Err(EditError::UnknownConfiguration(id.clone())),
        }
    }

    /// The arrangements in force in a configuration of a scope, at most one
    /// of each kind: per kind, the one the configuration names, else its
    /// parent's resolved one, else the one the scope's base names. `None` in
    /// `configuration` reads the base.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownConfiguration`] for a configuration the
    /// design does not hold, [`EditError::ConfigurationCycle`] where the
    /// configuration's parents form a cycle, and [`EditError::Unstated`] where
    /// one of them, the scope, or an arrangement in force is marked.
    pub(super) fn arrangements_in_force(
        &self,
        scope: &ProductDefinitionId,
        configuration: Option<&ConfigurationId>,
    ) -> Result<Vec<&Arrangement>, EditError> {
        let chain = match configuration {
            Some(configuration) => self.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        let base = self.design_scope(scope);
        if base.is_some_and(|record| record.unstated.is_some()) {
            return Err(EditError::Unstated(scope.as_str().to_owned()));
        }
        let base = base.map(|record| &record.active_arrangements);
        let mut in_force: Vec<&Arrangement> = Vec::new();
        for named in chain
            .iter()
            .map(|level| &level.active_arrangements)
            .chain(base)
        {
            for id in named {
                let Some(arrangement) = self
                    .arrangements
                    .iter()
                    .find(|candidate| &candidate.id == id)
                else {
                    continue;
                };
                if !in_force.iter().any(|held| held.replaces(arrangement)) {
                    if arrangement.unstated.is_some() {
                        return Err(EditError::Unstated(id.as_str().to_owned()));
                    }
                    in_force.push(arrangement);
                }
            }
        }
        Ok(in_force)
    }
}

/// A parameter's cache where `levels` are the parameter overrides that apply,
/// nearest first: the value of the nearest that states the parameter, else the
/// parameter's own value where `own_holds`.
pub(super) fn level_value<'a>(
    record: &'a DesignParameter,
    levels: &[&'a ParameterOverrides],
    own_holds: impl FnOnce() -> bool,
) -> Option<&'a ParameterValue> {
    match levels.iter().find_map(|level| level.get(&record.id)) {
        Some(entry) => entry.value.as_ref(),
        None => own_holds().then_some(record.value.as_ref()).flatten(),
    }
}

/// The first parameter and the first parameter program of each id.
pub(super) struct ParameterRecords<'a> {
    parameters: HashMap<&'a ParameterId, &'a DesignParameter>,
    programs: HashMap<&'a ParameterProgramId, &'a ParameterProgram>,
}

impl<'a> ParameterRecords<'a> {
    pub(super) fn new(parameters: &'a [DesignParameter], programs: &'a [ParameterProgram]) -> Self {
        let mut records = Self {
            parameters: HashMap::with_capacity(parameters.len()),
            programs: HashMap::with_capacity(programs.len()),
        };
        for parameter in parameters {
            records.parameters.entry(&parameter.id).or_insert(parameter);
        }
        for program in programs {
            records.programs.entry(&program.id).or_insert(program);
        }
        records
    }

    pub(super) fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter> {
        self.parameters.get(id).copied()
    }

    pub(super) fn program(&self, id: &ParameterProgramId) -> Option<&'a ParameterProgram> {
        self.programs.get(id).copied()
    }

    /// A parameter's cache where `levels` are the parameter overrides that
    /// apply, nearest first, and `stated` what else they state.
    pub(super) fn cache_over(
        &self,
        record: &'a DesignParameter,
        levels: &[&'a ParameterOverrides],
        stated: Stated,
    ) -> Option<&'a ParameterValue> {
        level_value(record, levels, || {
            OwnValues::new(
                stated,
                &|target| levels.iter().any(|level| level.contains_key(target)),
                &|target| self.parameter(target),
                &|program| self.program(program),
            )
            .hold(&record.id)
        })
    }
}

impl CadIr {
    pub(super) fn design_feature(&self, id: &FeatureId) -> Result<&Feature, EditError> {
        self.design
            .features
            .iter()
            .find(|feature| &feature.id == id)
            .ok_or_else(|| EditError::UnknownFeature(id.clone()))
    }

    pub(super) fn design_parameter(&self, id: &ParameterId) -> Result<&DesignParameter, EditError> {
        self.design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .ok_or_else(|| EditError::UnknownParameter(id.clone()))
    }

    /// A parameter's cache in a configuration (§5.13): the value of the
    /// nearest override that states the parameter, its own or an ancestor's.
    /// Where none states it, and in the base, it is the parameter's own
    /// value, which holds in a configuration only where nothing it rests on
    /// can differ there from the base. `None` in `configuration` reads the
    /// base.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownParameter`] or
    /// [`EditError::UnknownConfiguration`] for an id the design does not hold,
    /// [`EditError::ConfigurationCycle`] where the configuration's parents
    /// form a cycle, and [`EditError::Unstated`] where the configuration or a
    /// parent of it is marked.
    pub fn parameter_cache(
        &self,
        parameter: &ParameterId,
        configuration: Option<&ConfigurationId>,
    ) -> Result<Option<&ParameterValue>, EditError> {
        let record = self.design_parameter(parameter)?;
        let chain = match configuration {
            Some(configuration) => self.design.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        let levels: Vec<&ParameterOverrides> = chain
            .iter()
            .map(|level| &level.overrides.parameters)
            .collect();
        Ok(self.cache_over(record, &levels, Stated::of(&chain)))
    }

    /// A parameter's cache where `levels` are the parameter overrides that
    /// apply, nearest first, and `stated` what else they state: the value of
    /// the nearest that states the parameter, else the parameter's own value
    /// where it holds there ([`OwnValues`]).
    fn cache_over<'a>(
        &'a self,
        record: &'a DesignParameter,
        levels: &[&'a ParameterOverrides],
        stated: Stated,
    ) -> Option<&'a ParameterValue> {
        level_value(record, levels, || {
            OwnValues::new(
                stated,
                &|target| levels.iter().any(|level| level.contains_key(target)),
                &|target| self.design_parameter(target).ok(),
                &|program| {
                    self.design
                        .programs
                        .iter()
                        .find(|candidate| &candidate.id == program)
                },
            )
            .hold(&record.id)
        })
    }

    /// The configuration that the current geometry holds for a definition's
    /// scope; `None` where the definition has no scope or the scope has no
    /// configurations.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::Unstated`] for a marked scope that states none:
    /// the scope may have one (§5.1).
    pub(super) fn active_configuration_of(
        &self,
        definition: &ProductDefinitionId,
    ) -> Result<Option<&ConfigurationId>, EditError> {
        let Some(scope) = self.design.design_scope(definition) else {
            return Ok(None);
        };
        match (&scope.active_configuration, scope.unstated) {
            (None, Some(_)) => Err(EditError::Unstated(definition.as_str().to_owned())),
            (active, _) => Ok(active.as_ref()),
        }
    }

    /// The configuration of its prototype that an occurrence of `scope` uses:
    /// its `OccurrenceDesign.configuration` resolved through the scope's
    /// active configuration and then through the arrangements in force in
    /// it (§5.11).
    ///
    /// # Errors
    ///
    /// As [`Design::arrangements_in_force`].
    pub(super) fn occurrence_configuration(
        &self,
        scope: &DesignScope,
        occurrence: &OccurrenceId,
    ) -> Result<Option<ConfigurationRef>, EditError> {
        self.occurrence_configuration_in(scope, occurrence, scope.active_configuration.as_ref())
    }

    /// As [`CadIr::occurrence_configuration`], with `active` the
    /// configuration of the scope that applies in place of the scope's
    /// active one: the configuration an ancestor occurrence selects.
    fn occurrence_configuration_in(
        &self,
        scope: &DesignScope,
        occurrence: &OccurrenceId,
        active: Option<&ConfigurationId>,
    ) -> Result<Option<ConfigurationRef>, EditError> {
        let chain = match active {
            Some(configuration) => self.design.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        let stated = |overrides: &Overrides| {
            overrides
                .occurrences
                .get(occurrence)
                .and_then(|state| state.configuration.clone())
        };
        let arranged = self
            .design
            .arrangements_in_force(&scope.definition, active)?
            .into_iter()
            .find_map(|arrangement| stated(&arrangement.overrides));
        let configured = chain.iter().find_map(|level| stated(&level.overrides));
        Ok(arranged.or(configured).or_else(|| {
            scope
                .occurrences
                .get(occurrence)
                .and_then(|design| design.configuration.clone())
        }))
    }

    /// The cache a reference `through` an occurrence path reads (§5.13): the
    /// occurrence the path reaches states its own override of the parameter
    /// (`OccurrenceDesign.parameters`, §5.1), else the parameter's cache in
    /// the configuration that occurrence uses. Each step uses its own
    /// `configuration`, else the one its scope resolves for it (§5.1) in the
    /// configuration the step above uses, the first step in its scope's
    /// active one, else its prototype's active configuration. `None` where
    /// no cache is stated: an empty path, a `Native` step, and an occurrence
    /// whose configuration is `Named` or whose override states no value.
    ///
    /// # Errors
    ///
    /// As [`CadIr::parameter_cache`].
    pub fn through_cache(
        &self,
        parameter: &ParameterId,
        path: &OccurrencePath,
    ) -> Result<Option<&ParameterValue>, EditError> {
        let mut level: Option<Option<ConfigurationId>> = None;
        let mut reached = None;
        let mut spans = std::collections::HashMap::new();
        for step in &path.0 {
            let StepRef::Occurrence(occurrence) = &step.occurrence else {
                return Ok(None);
            };
            let scope = crate::products::owner(&self.model.product_definitions, occurrence)
                .and_then(|owner| {
                    self.design.design_scope(&owner.id).or_else(|| {
                        self.design.scopes.iter().find(|scope| {
                            spans
                                .entry(&scope.definition)
                                .or_insert_with(|| self.spanned_definitions(&scope.definition))
                                .contains(owner.id.as_str())
                        })
                    })
                })
                .or_else(|| {
                    self.design
                        .scopes
                        .iter()
                        .find(|scope| scope.occurrences.contains_key(occurrence))
                });
            let resolved = match (&step.configuration, scope) {
                (Some(stated), _) => Some(stated.clone()),
                (None, Some(scope)) => {
                    let active = match &level {
                        Some(selected) => selected.as_ref(),
                        None => scope.active_configuration.as_ref(),
                    };
                    self.occurrence_configuration_in(scope, occurrence, active)?
                }
                (None, None) => None,
            };
            let uses = match resolved {
                Some(resolved) => Some(resolved),
                None => match self
                    .model
                    .occurrences
                    .iter()
                    .find(|candidate| &candidate.id == occurrence)
                {
                    Some(record) => self
                        .active_configuration_of(&record.prototype)?
                        .cloned()
                        .map(ConfigurationRef::Local),
                    None => None,
                },
            };
            level = Some(match &uses {
                Some(ConfigurationRef::Local(id)) => Some(id.clone()),
                Some(ConfigurationRef::Named(_)) | None => None,
            });
            reached = Some((occurrence, scope, uses));
        }
        let Some((occurrence, scope, uses)) = reached else {
            return Ok(None);
        };
        if let Some(scope) = scope.filter(|scope| scope.unstated.is_some()) {
            return Err(EditError::Unstated(scope.definition.as_str().to_owned()));
        }
        if let Some(own) = scope
            .and_then(|scope| scope.occurrences.get(occurrence))
            .and_then(|design| design.parameters.get(parameter))
        {
            return Ok(own.value.as_ref());
        }
        match uses {
            Some(ConfigurationRef::Named(_)) => Ok(None),
            Some(ConfigurationRef::Local(configuration)) => {
                self.parameter_cache(parameter, Some(&configuration))
            }
            None => self.parameter_cache(parameter, None),
        }
    }

    /// Resolves a dimension: a literal is its own value, and a bound
    /// dimension takes its parameter's cache in the active configuration of
    /// the parameter's scope (§5.14), negated for `Negated`. `None` is a
    /// bound dimension whose parameter holds no cache there.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownParameter`] for a parameter the design
    /// does not hold, [`EditError::DimensionValue`] where the cache does not
    /// read as a value of `T`, or `Negated` binds a value that has no
    /// negation, and [`EditError::Unstated`] where the parameter's scope or
    /// the active configuration is marked and leaves the value unstated.
    pub fn dimension_value<T: Clone + DeserializeOwned>(
        &self,
        dimension: &Dimension<T>,
    ) -> Result<Option<T>, EditError> {
        self.dimension_value_in(dimension, None, true)
    }

    /// Resolves `dimension` in `configuration` when `use_active_fallback` is
    /// false, or in `scope`'s active configuration when `use_active_fallback`
    /// is true and `parameter` belongs to `scope`.
    pub(crate) fn dimension_value_in<T: Clone + DeserializeOwned>(
        &self,
        dimension: &Dimension<T>,
        configuration: Option<&ConfigurationId>,
        use_active_fallback: bool,
    ) -> Result<Option<T>, EditError> {
        let (parameter, negated) = match dimension {
            Dimension::Literal(value) => return Ok(Some(value.clone())),
            Dimension::Parameter(parameter) => (parameter, false),
            Dimension::Negated(parameter) => (parameter, true),
        };
        let scope = &self.design_parameter(parameter)?.scope;
        let resolved_cfg = if use_active_fallback {
            self.active_configuration_of(scope)?
        } else {
            configuration
        };
        let Some(cache) = self.parameter_cache(parameter, resolved_cfg)? else {
            return Ok(None);
        };
        cache_as(parameter, cache, negated).map(Some)
    }

    fn feature_suppressed_in(
        &self,
        feature: &Feature,
        chain: &[&DesignConfiguration],
        configuration: Option<&ConfigurationId>,
    ) -> Result<bool, EditError> {
        if let Some(own) = chain.iter().find_map(|level| {
            level
                .overrides
                .features
                .get(&feature.id)
                .and_then(|state| state.suppressed)
        }) {
            return Ok(own);
        }
        let (parameter, negated) = match &feature.suppressed {
            None => return Ok(false),
            Some(Dimension::Literal(value)) => return Ok(*value),
            Some(Dimension::Parameter(parameter)) => (parameter, false),
            Some(Dimension::Negated(parameter)) => (parameter, true),
        };
        Ok(match self.parameter_cache(parameter, configuration)? {
            Some(ParameterValue::Boolean(value)) => *value != negated,
            _ => false,
        })
    }

    /// The definition of a feature that applies in a configuration: the
    /// nearest override that states one, else the feature's own.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownFeature`] or
    /// [`EditError::UnknownConfiguration`] for an id the design does not
    /// hold, [`EditError::ConfigurationCycle`] where the configuration's
    /// parents form a cycle, and [`EditError::Unstated`] where the
    /// configuration or a parent of it is marked.
    pub fn feature_definition_in(
        &self,
        feature: &FeatureId,
        configuration: Option<&ConfigurationId>,
    ) -> Result<&FeatureDefinition, EditError> {
        let record = self.design_feature(feature)?;
        let chain = match configuration {
            Some(configuration) => self.design.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        Ok(chain
            .iter()
            .find_map(|level| {
                level
                    .overrides
                    .features
                    .get(feature)
                    .and_then(|state| state.definition.as_ref())
            })
            .unwrap_or(&record.definition))
    }

    /// Whether feature `feature` is stateless in configuration
    /// `configuration` (`None` in a scope with no configurations, §5.4): its
    /// `suppressed` resolves to true there, or the operation of the
    /// definition that applies there cannot change a state. A suppression
    /// bound to a parameter that holds no Boolean cache there does not
    /// resolve to true.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownFeature`] or
    /// [`EditError::UnknownConfiguration`] for an id the design does not
    /// hold, [`EditError::ConfigurationCycle`] where the configuration's
    /// parents form a cycle, and [`EditError::Unstated`] where the
    /// configuration or a parent of it is marked.
    pub fn is_stateless(
        &self,
        feature: &FeatureId,
        configuration: Option<&ConfigurationId>,
    ) -> Result<bool, EditError> {
        let record = self.design_feature(feature)?;
        let chain = match configuration {
            Some(configuration) => self.design.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        if self.feature_suppressed_in(record, &chain, configuration)? {
            return Ok(true);
        }
        let definition = self.feature_definition_in(feature, configuration)?;
        Ok(definition.operation.cannot_change_state())
    }

    /// The last of `features` that is not stateless in the configuration
    /// (§5.4), after which the state of all of them is evaluated, or `None`
    /// where each is stateless.
    ///
    /// # Errors
    ///
    /// Returns an error as [`Self::is_stateless`] does for a feature it
    /// reads.
    pub fn last_state_change<'f>(
        &self,
        features: impl DoubleEndedIterator<Item = &'f FeatureId>,
        configuration: Option<&ConfigurationId>,
    ) -> Result<Option<&'f FeatureId>, EditError> {
        for feature in features.rev() {
            if !self.is_stateless(feature, configuration)? {
                return Ok(Some(feature));
            }
        }
        Ok(None)
    }
}

/// Reads a cache as a value of `T`, negated where `negated` holds: a number
/// changes sign and a Boolean is complemented. A text is read as a string
/// first, then as the unit arm it names, then as the `Native` arm holding it.
fn cache_as<T: DeserializeOwned>(
    parameter: &ParameterId,
    cache: &ParameterValue,
    negated: bool,
) -> Result<T, EditError> {
    let refusal = |reason: String| EditError::DimensionValue {
        parameter: parameter.clone(),
        reason,
    };
    let json = match (cache, negated) {
        (ParameterValue::Number(value), false) => Json::from(value.get()),
        (ParameterValue::Number(value), true) => Json::from(-value.get() + 0.0),
        (ParameterValue::Integer(value), false) => Json::from(*value),
        (ParameterValue::Boolean(value), negated) => Json::from(*value != negated),
        (ParameterValue::Text(text), false) => {
            let forms = [
                Json::from(text.as_str()),
                cadmpeg_core::json!({ "kind": text }),
                cadmpeg_core::json!({ "kind": "native", "value": text }),
            ];
            let mut last = None;
            for form in forms {
                match cadmpeg_core::serde_erase::from_json_value::<T>(&form) {
                    Ok(value) => return Ok(value),
                    Err(error) => last = Some(error),
                }
            }
            return Err(refusal(
                last.map_or_else(String::new, |error| error.to_string()),
            ));
        }
        (ParameterValue::Integer(_) | ParameterValue::Text(_), true) => {
            return Err(refusal(
                "a negated binding takes a quantity or a Boolean".into(),
            ));
        }
    };
    cadmpeg_core::serde_erase::from_json_value(&json).map_err(|error| refusal(error.to_string()))
}
