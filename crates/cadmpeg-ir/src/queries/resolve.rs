// SPDX-License-Identifier: Apache-2.0
//! Resolution through configurations (§5.11): a configuration's value is its
//! own where it states one, else its parent's resolved value, else the
//! base's.

use std::collections::{BTreeMap, HashMap};

use serde::de::DeserializeOwned;

use super::configured::Levels;
use crate::design::configuration::{
    active_arrangements, replaced, Arrangement, ChainEnd, DesignConfiguration, Overrides,
    ParameterLookup, ParameterOverride,
};
use crate::design::dimension::Dimension;
use crate::design::evaluation::Evaluation;
use crate::design::feature::{Feature, FeatureDefinition};
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId, ParameterProgramId};
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::program::ParameterProgram;
use crate::design::refs::Evaluated;
use crate::design::scope::{at_most_one, DesignScope};
use crate::document::Design;
use crate::ids::ProductDefinitionId;
use crate::queries::timeline::Timelines;
use crate::queries::{EditError, Unsettled};
use crate::CadIr;

pub(crate) type ParameterOverrides = BTreeMap<ParameterId, ParameterOverride>;

impl Design {
    /// The one evaluation of `of` in `configuration`, of `scope` where it is
    /// given; a position names its scope without it. `None` where there is
    /// none, and where there are two.
    #[doc(hidden)]
    pub fn evaluation_of(
        &self,
        scope: Option<&ProductDefinitionId>,
        configuration: Option<&ConfigurationId>,
        of: &Evaluated,
    ) -> Option<&Evaluation> {
        let evaluations = self.evaluations.iter();
        at_most_one(evaluations.filter(|evaluation| {
            scope.is_none_or(|scope| evaluation.scope == *scope)
                && evaluation.configuration.as_ref() == configuration
                && evaluation.of == *of
        }))
        .ok()
        .flatten()
    }

    pub(crate) fn design_scope(&self, definition: &ProductDefinitionId) -> Option<&DesignScope> {
        self.scopes
            .iter()
            .find(|scope| &scope.definition == definition)
    }

    /// The configuration and its ancestors, nearest first.
    ///
    /// # Errors
    ///
    /// Returns [`Unsettled::UnknownConfiguration`] for a configuration the
    /// design does not hold, [`Unsettled::ConfigurationCycle`] where its
    /// parents form a cycle, and [`Unsettled::Configuration`] where one of
    /// them is marked: what resolves through it is not known (§5.11).
    pub(crate) fn configuration_chain<'a: 'e, 'e>(
        &'a self,
        configuration: &'e ConfigurationId,
    ) -> Result<Vec<&'a DesignConfiguration>, Unsettled<'e>> {
        let held = |id: &ConfigurationId| {
            self.configurations
                .iter()
                .find(|candidate| &candidate.id == id)
        };
        let chain = held(configuration)
            .ok_or(Unsettled::UnknownConfiguration(configuration))?
            .chain(held);
        if let Some(marked) = chain.marked() {
            return Err(Unsettled::Configuration(&marked.id));
        }
        match chain.end {
            ChainEnd::Base => Ok(chain.levels),
            ChainEnd::Cycle(id) => Err(Unsettled::ConfigurationCycle(id)),
            ChainEnd::Missing(id) => Err(Unsettled::UnknownConfiguration(id)),
        }
    }

    /// The arrangements in force of `scope` in `configuration`: those of
    /// `used`, which an instance uses by its own statement or by that of an
    /// arrangement above, and then those that the configuration and the scope
    /// put in force and that none of `used` replaces (§5.11).
    ///
    /// # Errors
    ///
    /// As [`Design::configuration_chain`]. Returns [`Unsettled::Scope`] for a
    /// marked scope, and [`Unsettled::Arrangement`] where one of those that
    /// the configuration and the scope put in force is marked. A caller reads
    /// the mark of `used` itself ([`marked_arrangement`]).
    pub(crate) fn arrangements_in_force<'a: 'e, 'e>(
        &'a self,
        scope: &ProductDefinitionId,
        configuration: Option<&'e ConfigurationId>,
        used: &[&'a Arrangement],
    ) -> Result<Vec<&'a Arrangement>, Unsettled<'e>> {
        let in_force = self.arrangements_named(scope, configuration, used)?;
        match marked_arrangement(&in_force[used.len()..]) {
            Some(marked) => Err(marked),
            None => Ok(in_force),
        }
    }

    /// The list of [`Design::arrangements_in_force`], with each marked
    /// arrangement in it.
    ///
    /// # Errors
    ///
    /// As [`Design::configuration_chain`], and [`Unsettled::Scope`] for a
    /// marked scope.
    pub(super) fn arrangements_named<'a: 'e, 'e>(
        &'a self,
        scope: &ProductDefinitionId,
        configuration: Option<&'e ConfigurationId>,
        used: &[&'a Arrangement],
    ) -> Result<Vec<&'a Arrangement>, Unsettled<'e>> {
        let chain = match configuration {
            Some(configuration) => self.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        let base = self.design_scope(scope);
        if let Some(marked) = base.filter(|record| record.unstated.is_some()) {
            return Err(Unsettled::Scope(&marked.definition));
        }
        let base = base.map(|record| &record.active_arrangements);
        let mut active = active_arrangements(chain, base, |id| {
            self.arrangements
                .iter()
                .find(|candidate| &candidate.id == id)
        });
        active.retain(|arrangement| !replaced(used, arrangement));
        Ok([used, &active].concat())
    }
}

/// The first of `arrangements` that is marked.
pub(super) fn marked_arrangement<'a>(arrangements: &[&'a Arrangement]) -> Option<Unsettled<'a>> {
    let mut arrangements = arrangements.iter();
    let marked = arrangements.find(|arrangement| arrangement.unstated.is_some())?;
    Some(Unsettled::Arrangement(&marked.id))
}

pub(crate) struct ParameterRecords<'a> {
    parameters: HashMap<&'a ParameterId, &'a DesignParameter>,
    programs: HashMap<&'a ParameterProgramId, &'a ParameterProgram>,
}

impl<'a> ParameterRecords<'a> {
    pub(crate) fn new(parameters: &'a [DesignParameter], programs: &'a [ParameterProgram]) -> Self {
        ParameterRecords {
            parameters: crate::queries::design::first_by(parameters, |p| &p.id, |_, p| p),
            programs: crate::queries::design::first_by(programs, |p| &p.id, |_, p| p),
        }
    }
}

impl<'a> ParameterLookup<'a> for ParameterRecords<'a> {
    fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter> {
        self.parameters.get(id).copied()
    }

    fn program(&self, id: &ParameterProgramId) -> Option<&'a ParameterProgram> {
        self.programs.get(id).copied()
    }
}

/// The records of a design, read without an index.
impl<'a> ParameterLookup<'a> for &'a Design {
    fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter> {
        self.parameters.iter().find(|parameter| &parameter.id == id)
    }

    fn program(&self, id: &ParameterProgramId) -> Option<&'a ParameterProgram> {
        self.programs.iter().find(|program| &program.id == id)
    }
}

impl CadIr {
    #[doc(hidden)]
    pub fn design_feature(&self, id: &FeatureId) -> Result<&Feature, EditError> {
        self.design
            .features
            .iter()
            .find(|feature| &feature.id == id)
            .ok_or_else(|| EditError::UnknownFeature(id.clone()))
    }

    #[doc(hidden)]
    pub fn design_parameter(&self, id: &ParameterId) -> Result<&DesignParameter, EditError> {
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
        let levels = Levels {
            arrangements: Vec::new(),
            chain,
        };
        let overrides = levels.overrides().map(|level| &level.parameters);
        Ok((&self.design).cache_over(record, overrides, levels.stated()))
    }

    /// The configuration that the current geometry holds for a definition's
    /// scope; `None` where the definition has no scope or the scope has no
    /// configurations.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::Unstated`] for a marked scope that states none:
    /// the scope may have one (§5.1).
    pub(crate) fn active_configuration_of(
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

    /// Resolves a dimension: a literal is its own value, and a bound
    /// dimension takes its parameter's cache in the active configuration of
    /// the parameter's scope and the arrangements in force there (§5.11,
    /// §5.14), negated for `Negated`. `None` is a bound dimension whose
    /// parameter holds no cache there.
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

    pub(crate) fn dimension_value_in<T: Clone + DeserializeOwned>(
        &self,
        dimension: &Dimension<T>,
        configuration: Option<&ConfigurationId>,
        use_active_fallback: bool,
    ) -> Result<Option<T>, EditError> {
        let Some((parameter, negated)) = dimension.binding() else {
            return Ok(match dimension {
                Dimension::Literal(value) => Some(value.clone()),
                _ => None,
            });
        };
        let record = self.design_parameter(parameter)?;
        let scope = &record.scope;
        let resolved_cfg = if use_active_fallback {
            self.active_configuration_of(scope)?
        } else {
            configuration
        };
        let chain = match resolved_cfg {
            Some(configuration) => self.design.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        // A marked scope does not say which arrangements are in force. That
        // matters only where one of them states something or is marked.
        let arranged = self.design.arrangements.iter().any(|arrangement| {
            &arrangement.scope == scope
                && (arrangement.overrides != Overrides::default() || arrangement.unstated.is_some())
        });
        let arrangements = if arranged {
            self.design
                .arrangements_in_force(scope, resolved_cfg, &[])?
        } else {
            Vec::new()
        };
        let levels = Levels {
            arrangements,
            chain,
        };
        let overrides = levels.overrides().map(|level| &level.parameters);
        let Some(cache) = (&self.design).cache_over(record, overrides, levels.stated()) else {
            return Ok(None);
        };
        cache_as(parameter, cache, negated).map(Some)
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
        let levels = chain.iter().map(|level| &level.overrides);
        Ok(record.definition_under(Overrides::feature_states(levels, &record.id)))
    }

    /// Whether feature `feature` is stateless in configuration
    /// `configuration` (`None` in a scope with no configurations, §5.4): its
    /// `suppressed` resolves to true there, or the operation of the
    /// definition that applies there cannot change a state. A suppression
    /// bound to a parameter reads its Boolean cache there, or evaluates an
    /// uncached measure-free neutral Boolean expression.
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
        let levels = chain.iter().map(|level| &level.overrides);
        record.stateless_under(Overrides::feature_states(levels, &record.id), |parameter| {
            self.design_parameter(parameter)?;
            Ok(crate::design::expr_eval::boolean_parameter_value(
                &chain,
                parameter,
                &&self.design,
            ))
        })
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

    /// Moves the bodies of the current states of a scope to its unproduced
    /// bodies where its history cannot have made them (§5.5): no feature that
    /// is built can change a state. This is for a source that stores its
    /// bodies beside a history and names no maker for each, and it runs when
    /// the operations are final. A scope that is marked, or whose features or
    /// configuration do not resolve, keeps what it states.
    pub fn separate_unproduced_bodies(&mut self) {
        let timelines = Timelines::new(&self.design);
        let unproducing = |scope: &DesignScope| {
            let timeline = timelines.of(scope);
            let built = timeline.features.iter().filter(|held| !held.rolled_back);
            let configuration = scope.active_configuration.as_ref();
            scope.unstated.is_none()
                && matches!(
                    self.last_state_change(built.map(|held| held.feature), configuration),
                    Ok(None)
                )
        };
        let separate: Vec<bool> = self.design.scopes.iter().map(unproducing).collect();
        for (scope, separate) in self.design.scopes.iter_mut().zip(separate) {
            if separate {
                let current = scope.current.iter_mut();
                scope
                    .unproduced
                    .extend(current.flat_map(|state| state.bodies.drain(..)));
            }
        }
    }
}

fn cache_as<T: DeserializeOwned>(
    parameter: &ParameterId,
    cache: &ParameterValue,
    negated: bool,
) -> Result<T, EditError> {
    Dimension::<T>::from_cache(cache, negated).map_err(|reason| EditError::DimensionValue {
        parameter: parameter.clone(),
        reason,
    })
}
