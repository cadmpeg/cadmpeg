// SPDX-License-Identifier: Apache-2.0
//! Resolvers of a scope's parameters, feature states, and occurrence states
//! under one named configuration, or under the base where no configuration
//! is named (§5.11, Resolution).
//!
//! A value is the nearest statement of it, searched in this order: the
//! arrangements in force in the configuration, in the order of
//! [`Design::arrangements_in_force`]; then the configuration; then its
//! parent, and so on to the root of the parent chain; then the base's own
//! value (§5.11, Arrangements in force). A field an override does not state
//! keeps the value of the next level. With no configuration, the levels are
//! the scope's own active arrangements.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::effective::PathResolver;
use super::history::History;
use super::resolve::ParameterRecords;
use crate::design::configuration::{
    Arrangement, DesignConfiguration, OccurrenceOverride, Overrides, ParameterCaches, Stated,
};
use crate::design::dimension::Dimension;
use crate::design::expr::Expression;
use crate::design::feature::{Feature, FeatureDefinition};
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId, ParameterProgramId};
use crate::design::nested_override::{NestedOverride, RepresentationRef};
use crate::design::parameter::{ParameterDefinition, ParameterValue};
use crate::design::refs::{ConfigurationRef, Member};
use crate::design::scope::OccurrenceDesign;
use crate::design::selection::{OccurrencePath, PathStep, StepRef};
use crate::document::Design;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::Occurrence;
use crate::queries::EditError;
use crate::transform::Transform;
use crate::CadIr;

#[cfg(test)]
mod tests;

/// A parameter's expression and cache in a configuration.
#[derive(Debug, Clone, PartialEq, cadmpeg_derive::New)]
pub struct ConfiguredParameter {
    /// The nearest expression an override states, else the parameter's own
    /// expression. `None` where the parameter is driven, assigned, or unset.
    pub expression: Option<Expression>,
    /// The cache that [`CadIr::parameter_cache`] reads, with the
    /// arrangements in force applied.
    pub value: Option<ParameterValue>,
    /// A configuration in the chain or an arrangement in force states the
    /// parameter.
    pub overridden: bool,
}

/// A feature's state in a configuration.
#[derive(Debug, Clone, PartialEq, cadmpeg_derive::New)]
pub struct ConfiguredFeature {
    /// Whether the feature is suppressed. `None` where no level and not the
    /// feature states it, and where the parameter it is bound to has no
    /// Boolean cache.
    pub suppressed: Option<bool>,
    /// The definition that the nearest override states. `None` where no
    /// override states one and the feature's own definition applies.
    pub definition: Option<FeatureDefinition>,
}

/// An occurrence's state in a configuration.
#[derive(Debug, Clone, PartialEq, cadmpeg_derive::New)]
pub struct ConfiguredOccurrence {
    /// Whether the occurrence is suppressed. `None` where no level states it.
    pub suppressed: Option<bool>,
    /// Whether the occurrence is visible. `None` where no level states it.
    pub visible: Option<bool>,
    /// The content of its prototype that the occurrence shows. One stated for
    /// a part that the configuration replaces does not apply (§8.1).
    pub representation: Option<RepresentationRef>,
    /// The occurrence's placement in its owning definition's frame.
    pub transform: Option<Transform>,
    /// The configuration of its prototype that the occurrence uses. One of a
    /// part that the configuration replaces does not apply.
    pub configuration: Option<ConfigurationRef>,
    /// The occurrence's prototype.
    pub prototype: ProductDefinitionId,
    /// Whether the occurrence is grounded.
    pub grounded: Option<bool>,
    /// Whether the occurrence is flexible.
    pub flexible: Option<bool>,
    /// The overrides of the occurrences below this one, one entry for each
    /// path, with each field resolved over the levels and the occurrence's
    /// own list. A path into a part that a configuration replaces has none.
    pub nested: Vec<NestedOverride>,
}

pub(super) struct Levels<'a> {
    pub(super) arrangements: Vec<&'a Arrangement>,
    pub(super) chain: Vec<&'a DesignConfiguration>,
}

struct Held<'a> {
    features: BTreeMap<&'a FeatureId, &'a Feature>,
    occurrences: BTreeSet<&'a OccurrenceId>,
}

pub(super) fn occurrence_overrides<'a, 'b>(
    arrangements: &'b [&'a Arrangement],
    chain: &'b [&'a DesignConfiguration],
) -> impl Iterator<Item = &'a Overrides> + 'b {
    arrangements
        .iter()
        .map(|level| &level.overrides)
        .chain(chain.iter().map(|level| &level.overrides))
}

/// What the configurations of `chain`, nearest first, state for the occurrence
/// `record`, each with the prototype that the occurrence has in that
/// configuration (§5.11).
pub(super) fn configured_statements<'a>(
    chain: &[&'a DesignConfiguration],
    record: &'a Occurrence,
) -> Vec<(&'a OccurrenceOverride, &'a ProductDefinitionId)> {
    let mut prototype = &record.prototype;
    let mut statements: Vec<_> = chain
        .iter()
        .rev()
        .filter_map(|level| level.overrides.occurrences.get(&record.id))
        .map(|entry| {
            prototype = entry.prototype.as_ref().unwrap_or(prototype);
            (entry, prototype)
        })
        .collect();
    statements.reverse();
    statements
}

/// The nested overrides that the occurrence `record` states, in the order in
/// which they hold: for one path, the first that states a field gives it. The
/// levels come first, in the order of [`occurrence_overrides`], and then the
/// base list (§4, §5.11, Nested overrides).
pub(super) fn nested_statements<'a>(
    levels: impl Iterator<Item = &'a Overrides>,
    record: &'a Occurrence,
) -> impl Iterator<Item = &'a NestedOverride> {
    levels
        .filter_map(|level| level.occurrences.get(&record.id))
        .flat_map(|entry| &entry.nested)
        .chain(&record.overrides)
}

impl Design {
    /// The configuration that the occurrence `record` selects of `prototype`,
    /// its part in force, from the arrangements in force, the `statements` of
    /// a configuration and its base's `own`. A selection stated for a part
    /// that another took the place of does not apply, unless it names a
    /// configuration of `prototype` (§8.1).
    pub(super) fn selected_of<'a>(
        &self,
        prototype: &ProductDefinitionId,
        arrangements: &[&'a Arrangement],
        statements: &[(&'a OccurrenceOverride, &ProductDefinitionId)],
        record: &Occurrence,
        own: Option<&'a OccurrenceDesign>,
    ) -> Option<&'a ConfigurationRef> {
        let holds = |reference: &ConfigurationRef| match reference {
            ConfigurationRef::Named(_) => false,
            ConfigurationRef::Local(id) => self
                .configurations
                .iter()
                .any(|candidate| &candidate.id == id && &candidate.scope == prototype),
        };
        arrangements
            .iter()
            .filter_map(|level| level.overrides.occurrences.get(&record.id))
            .map(|entry| (entry, prototype))
            .chain(statements.iter().copied())
            .map(|(entry, part)| (entry.configuration.as_ref(), part))
            .chain([(
                own.and_then(|own| own.configuration.as_ref()),
                &record.prototype,
            )])
            .filter_map(|(selected, part)| Some((selected?, part)))
            .find(|(selected, part)| *part == prototype || holds(selected))
            .map(|(selected, _)| selected)
    }
}

impl<'a> Levels<'a> {
    pub(super) fn overrides(&self) -> impl Iterator<Item = &'a Overrides> + '_ {
        occurrence_overrides(&self.arrangements, &self.chain)
    }

    pub(super) fn stated(&self) -> Stated {
        Stated {
            anything: self.overrides().any(|level| *level != Overrides::default())
                || self.chain.iter().any(|level| !level.states_nothing()),
            occurrences: self.overrides().any(|level| !level.occurrences.is_empty()),
        }
    }
}

impl CadIr {
    /// Every parameter of the scope, with its expression and cache in the
    /// configuration (§5.11, §5.13). `None` in `configuration` resolves the
    /// base with the scope's active arrangements.
    ///
    /// # Errors
    ///
    /// As [`CadIr::configured_feature_states`].
    pub fn configured_parameters<'c>(
        &self,
        scope: &ProductDefinitionId,
        configuration: impl Into<Option<&'c ConfigurationId>>,
    ) -> Result<BTreeMap<ParameterId, ConfiguredParameter>, EditError> {
        let (levels, _) = self.configured_levels(scope, configuration)?;
        let parameters: Vec<_> = levels.overrides().map(|level| &level.parameters).collect();
        let records = ParameterRecords::new(&self.design.parameters, &self.design.programs);
        let stating = |target: &ParameterId| parameters.iter().find_map(|level| level.get(target));
        let parameter = |target: &ParameterId| records.parameter(target);
        let program = |program: &ParameterProgramId| records.program(program);
        let mut caches = ParameterCaches::new(levels.stated(), &stating, &parameter, &program);
        Ok(self
            .design
            .parameters
            .iter()
            .filter(|record| &record.scope == scope)
            .map(|record| {
                let expression = parameters
                    .iter()
                    .find_map(|level| level.get(&record.id)?.expression.clone())
                    .or_else(|| match &record.definition {
                        ParameterDefinition::Expression(expression) => Some(expression.clone()),
                        _ => None,
                    });
                let value = caches.of(record).cloned();
                let overridden = stating(&record.id).is_some();
                (
                    record.id.clone(),
                    ConfiguredParameter {
                        expression,
                        value,
                        ..ConfiguredParameter::new(overridden)
                    },
                )
            })
            .collect())
    }

    /// Every feature of the scope, with its suppression and definition in the
    /// configuration (§5.11). A suppression bound to a parameter reads that
    /// parameter's cache in the configuration; a cache that is not a Boolean
    /// leaves the suppression unknown. `None` in `configuration` resolves the
    /// base with the scope's active arrangements.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownScope`] for a definition with no design
    /// scope, [`EditError::ConfigurationNotInScope`] for a configuration the
    /// design does not hold or one of another scope,
    /// [`EditError::ConfigurationCycle`] where the configuration's parents
    /// form a cycle, [`EditError::UnknownConfiguration`] for a parent the
    /// design does not hold, [`EditError::ParentInOtherScope`] for a parent of
    /// another scope, [`EditError::OverrideTargetMissing`] for an override of
    /// a configuration in the chain whose parameter, feature, or occurrence
    /// the scope does not hold, and [`EditError::Unstated`] where the scope,
    /// a configuration in the chain, or an arrangement in force is marked.
    pub fn configured_feature_states<'c>(
        &self,
        scope: &ProductDefinitionId,
        configuration: impl Into<Option<&'c ConfigurationId>>,
    ) -> Result<BTreeMap<FeatureId, ConfiguredFeature>, EditError> {
        let (levels, held) = self.configured_levels(scope, configuration)?;
        let parameters: Vec<_> = levels.overrides().map(|level| &level.parameters).collect();
        let records = ParameterRecords::new(&self.design.parameters, &self.design.programs);
        let stating = |target: &ParameterId| parameters.iter().find_map(|level| level.get(target));
        let parameter = |target: &ParameterId| records.parameter(target);
        let program = |program: &ParameterProgramId| records.program(program);
        let mut caches = ParameterCaches::new(levels.stated(), &stating, &parameter, &program);
        let features = match held {
            Some(held) => held.features,
            None => self.scope_features(scope),
        };
        let mut states = BTreeMap::new();
        for (id, record) in features {
            let entries: Vec<_> = levels
                .overrides()
                .filter_map(|level| level.features.get(id))
                .collect();
            let suppressed = match entries.iter().find_map(|entry| entry.suppressed) {
                Some(suppressed) => Some(suppressed),
                None => match &record.suppressed {
                    None => None,
                    Some(Dimension::Literal(value)) => Some(*value),
                    Some(Dimension::Parameter(parameter) | Dimension::Negated(parameter)) => {
                        let negated = matches!(record.suppressed, Some(Dimension::Negated(_)));
                        let bound = records
                            .parameter(parameter)
                            .ok_or_else(|| EditError::UnknownParameter(parameter.clone()))?;
                        match caches.of(bound) {
                            Some(ParameterValue::Boolean(value)) => Some(*value != negated),
                            _ => None,
                        }
                    }
                },
            };
            let definition = entries.iter().find_map(|entry| entry.definition.clone());
            states.insert(
                id.clone(),
                ConfiguredFeature {
                    suppressed,
                    definition,
                    ..ConfiguredFeature::new()
                },
            );
        }
        Ok(states)
    }

    /// Every occurrence of the definitions the scope spans, with its state in
    /// the configuration (§5.11): each field is the nearest level's that
    /// states it, else the occurrence's own value (`Occurrence`, §8.1;
    /// `OccurrenceDesign`, §5.1). `None` in `configuration` resolves the base
    /// with the scope's active arrangements.
    ///
    /// # Errors
    ///
    /// As [`CadIr::configured_feature_states`].
    pub fn configured_occurrence_states<'c>(
        &self,
        scope: &ProductDefinitionId,
        configuration: impl Into<Option<&'c ConfigurationId>>,
    ) -> Result<BTreeMap<OccurrenceId, ConfiguredOccurrence>, EditError> {
        let configuration = configuration.into();
        let (levels, held) = self.configured_levels(scope, configuration)?;
        let design = self.design.design_scope(scope);
        let mut records = HashMap::with_capacity(self.model.occurrences.len());
        for record in &self.model.occurrences {
            records.entry(&record.id).or_insert(record);
        }
        let occurrences = match held {
            Some(held) => held.occurrences,
            None => self.spanned_occurrences(scope).collect(),
        };
        let replaces = |level: &DesignConfiguration| {
            let mut entries = level.overrides.occurrences.values();
            entries.any(|entry| entry.prototype.is_some())
        };
        let resolver = (self.design.configurations.iter().any(replaces))
            .then(|| PathResolver::requesting(self, scope, configuration));
        let mut states = BTreeMap::new();
        for id in occurrences {
            let Some(record) = records.get(id).copied() else {
                continue;
            };
            let entries: Vec<_> = levels
                .overrides()
                .filter_map(|level| level.occurrences.get(id))
                .collect();
            let own = design.and_then(|design| design.occurrences.get(id));
            let statements = configured_statements(&levels.chain, record);
            let prototype = statements
                .first()
                .map_or(&record.prototype, |(_, prototype)| *prototype);
            let state = ConfiguredOccurrence {
                suppressed: entries
                    .iter()
                    .find_map(|entry| entry.suppressed)
                    .or(record.suppressed),
                visible: entries
                    .iter()
                    .find_map(|entry| entry.visible)
                    .or(record.visible),
                representation: self
                    .shown_of(prototype, &levels.arrangements, &statements, record)
                    .cloned(),
                transform: entries
                    .iter()
                    .find_map(|entry| entry.transform)
                    .or(record.transform),
                configuration: self
                    .design
                    .selected_of(prototype, &levels.arrangements, &statements, record, own)
                    .cloned(),
                grounded: entries
                    .iter()
                    .find_map(|entry| entry.grounded)
                    .or_else(|| own.and_then(|own| own.grounded)),
                flexible: entries
                    .iter()
                    .find_map(|entry| entry.flexible)
                    .or_else(|| own.and_then(|own| own.flexible)),
                nested: Self::nested_of(&levels, record, resolver.as_ref()),
                ..ConfiguredOccurrence::new(prototype.clone())
            };
            states.insert(id.clone(), state);
        }
        Ok(states)
    }

    /// The representation of `prototype`, its part in force, that the
    /// occurrence `record` shows. One stated for a part that another took the
    /// place of does not apply (§8.1). An arrangement states its own over
    /// every configuration, so where the part changes it applies as far as
    /// the part in force has that representation.
    pub(super) fn shown_of<'a>(
        &'a self,
        prototype: &ProductDefinitionId,
        arrangements: &[&'a Arrangement],
        statements: &[(&'a OccurrenceOverride, &ProductDefinitionId)],
        record: &'a Occurrence,
    ) -> Option<&'a RepresentationRef> {
        let has = |shown: &RepresentationRef| match shown {
            RepresentationRef::Full => true,
            RepresentationRef::Named(name) => self
                .model
                .product_definitions
                .iter()
                .filter(|definition| &definition.id == prototype)
                .flat_map(|definition| definition.representations.iter().flatten())
                .any(|representation| &representation.name == name),
        };
        arrangements
            .iter()
            .filter_map(|level| level.overrides.occurrences.get(&record.id))
            .filter_map(|entry| entry.representation.as_ref())
            .find(|shown| prototype == &record.prototype || has(shown))
            .or_else(|| {
                statements
                    .iter()
                    .map(|(entry, part)| (entry.representation.as_ref(), *part))
                    .chain([(record.representation.as_ref(), &record.prototype)])
                    .filter(|(_, part)| *part == prototype)
                    .find_map(|(shown, _)| shown)
            })
    }

    /// The resolved nested overrides of `record` that state an instance of
    /// the product. Where a configuration replaces a part, those whose path
    /// goes through an occurrence that the part in force does not hold state
    /// an instance of the part that is gone.
    fn nested_of(
        levels: &Levels<'_>,
        record: &Occurrence,
        resolver: Option<&PathResolver<'_>>,
    ) -> Vec<NestedOverride> {
        let mut nested = resolve_nested(nested_statements(levels.overrides(), record));
        if let Some(resolver) = resolver {
            nested.retain(|entry| {
                let steps = entry.path.0.iter();
                let held = steps
                    .take_while(|step| matches!(step.occurrence, StepRef::Occurrence(_)))
                    .cloned();
                let step = PathStep::new(StepRef::Occurrence(record.id.clone()));
                resolver.leads(&OccurrencePath(std::iter::once(step).chain(held).collect()))
            });
        }
        nested
    }

    fn configured_levels<'c>(
        &self,
        scope: &ProductDefinitionId,
        configuration: impl Into<Option<&'c ConfigurationId>>,
    ) -> Result<(Levels<'_>, Option<Held<'_>>), EditError> {
        if self.design.design_scope(scope).is_none() {
            return Err(EditError::UnknownScope(scope.clone()));
        }
        let Some(configuration) = configuration.into() else {
            let levels = Levels {
                arrangements: self.design.arrangements_in_force(scope, None)?,
                chain: Vec::new(),
            };
            return Ok((levels, None));
        };
        let not_in_scope = || EditError::ConfigurationNotInScope {
            configuration: configuration.clone(),
            scope: scope.clone(),
        };
        let own = self
            .design
            .configurations
            .iter()
            .find(|candidate| &candidate.id == configuration)
            .ok_or_else(not_in_scope)?;
        if &own.scope != scope {
            return Err(not_in_scope());
        }
        let chain = self.design.configuration_chain(configuration)?;
        for level in &chain {
            if &level.scope != scope {
                return Err(EditError::ParentInOtherScope {
                    configuration: configuration.clone(),
                    parent: level.id.clone(),
                });
            }
        }
        let held = Held {
            features: self.scope_features(scope),
            occurrences: self.spanned_occurrences(scope).collect(),
        };
        let parameters: BTreeSet<_> = self
            .design
            .parameters
            .iter()
            .filter(|record| &record.scope == scope)
            .map(|record| &record.id)
            .collect();
        for level in &chain {
            let missing = level
                .overrides
                .parameters
                .keys()
                .find(|id| !parameters.contains(*id))
                .map(|id| id.as_str().to_owned())
                .or_else(|| {
                    level
                        .overrides
                        .features
                        .keys()
                        .find(|id| !held.features.contains_key(*id))
                        .map(|id| id.as_str().to_owned())
                })
                .or_else(|| {
                    level
                        .overrides
                        .occurrences
                        .keys()
                        .find(|id| !held.occurrences.contains(*id))
                        .map(|id| id.as_str().to_owned())
                });
            if let Some(target) = missing {
                return Err(EditError::OverrideTargetMissing {
                    configuration: level.id.clone(),
                    target,
                });
            }
        }
        let arrangements = self
            .design
            .arrangements_in_force(scope, Some(configuration))?;
        let levels = Levels {
            arrangements,
            chain,
        };
        Ok((levels, Some(held)))
    }

    fn scope_features(&self, scope: &ProductDefinitionId) -> BTreeMap<&FeatureId, &Feature> {
        let history = History::new(&self.design);
        let mut features = BTreeMap::new();
        for feature in &self.design.features {
            if history.scope_of(&Member::Feature(feature.id.clone())) == Some(scope) {
                features.entry(&feature.id).or_insert(feature);
            }
        }
        features
    }

    fn spanned_occurrences<'a>(
        &'a self,
        scope: &ProductDefinitionId,
    ) -> impl Iterator<Item = &'a OccurrenceId> + 'a {
        let spanned = self.spanned_definitions(scope);
        self.model
            .product_definitions
            .iter()
            .filter(move |definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| definition.occurrences.iter())
    }
}

/// One entry for each path of `statements`, which come in the order in which
/// they hold.
fn resolve_nested<'a>(statements: impl Iterator<Item = &'a NestedOverride>) -> Vec<NestedOverride> {
    let mut merged: Vec<NestedOverride> = Vec::new();
    let mut seen = BTreeMap::<&OccurrencePath, usize>::new();
    for entry in statements {
        let Some(&index) = seen.get(&entry.path) else {
            seen.insert(&entry.path, merged.len());
            merged.push(entry.clone());
            continue;
        };
        let held = &mut merged[index];
        held.transform = held.transform.or(entry.transform);
        held.suppressed = held.suppressed.or(entry.suppressed);
        held.visible = held.visible.or(entry.visible);
        if held.representation.is_none() {
            held.representation.clone_from(&entry.representation);
        }
    }
    merged
}
