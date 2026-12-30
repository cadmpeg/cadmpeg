// SPDX-License-Identifier: Apache-2.0
//! Configurations and arrangements (§5.1, §5.11).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::graph::keyed_cycles;

use crate::validate::design::selections::{check_path, check_unconfigured};
use crate::validate::products::definitions::{
    check_representation, last_prototype, settled_prototype,
};
use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementKind, ArrangementRef, DefinitionOverride, FeatureStateOverride,
    OccurrenceOverride, Overrides, ParameterOverride, PartNumber,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::ops::body::TransformStep;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::{Check, Finding, RuleName, Ruled};
use cadmpeg_ir::report::Severity;

/// Whether `configuration` belongs to `scope` (`None` accepts any scope).
pub(in crate::validate) fn configuration_in_scope(
    configurations: &BTreeMap<&str, &cadmpeg_ir::design::configuration::DesignConfiguration>,
    configuration: &str,
    scope: Option<&str>,
) -> bool {
    configurations
        .get(configuration)
        .is_some_and(|listed| scope.is_none_or(|scope| listed.scope.as_str() == scope))
}

/// Checks repeat `(key, configuration)` entries, configuration scope membership,
/// and mixed unkeyed/keyed owners. `rules` holds `[repeat, scope, mixed]`.
pub(in crate::validate) struct ConfigurationKeys<'a, K: Ord, O: Ord> {
    keys: BTreeMap<(K, Option<&'a str>), &'a str>,
    keyed: BTreeMap<O, (bool, bool, &'a str)>,
    rules: [(Check, RuleName); 3],
}

impl<'a, K: Ord, O: Ord> ConfigurationKeys<'a, K, O> {
    pub(in crate::validate) fn new(rules: [(Check, RuleName); 3]) -> Self {
        Self {
            keys: BTreeMap::new(),
            keyed: BTreeMap::new(),
            rules,
        }
    }

    pub(in crate::validate) fn record_key(
        &mut self,
        id: &'a str,
        configuration: Option<&'a str>,
        key: K,
        (noun, repeat_what): (&str, &str),
        findings: &mut Vec<Finding>,
    ) {
        if let Some(first) = self.keys.insert((key, configuration), id) {
            let (check, rule) = &self.rules[0];
            crate::validate::record_finding(
                findings,
                *check,
                Severity::Error,
                Some(id),
                Ruled {
                    rule,
                    message: format_args!("{noun} repeats the {repeat_what} of {noun} {first}"),
                },
            );
        }
    }

    pub(in crate::validate) fn record(
        &mut self,
        configurations: &BTreeMap<&str, &cadmpeg_ir::design::configuration::DesignConfiguration>,
        (id, configuration, scope): (&'a str, Option<&'a str>, Option<&str>),
        (key, owner, report_mixed_on): (K, O, &'a str),
        (noun, repeat_what): (&str, &str),
        findings: &mut Vec<Finding>,
    ) {
        self.record_key(id, configuration, key, (noun, repeat_what), findings);
        let seen = self
            .keyed
            .entry(owner)
            .or_insert((false, false, report_mixed_on));
        match configuration {
            None => seen.0 = true,
            Some(configuration) => {
                seen.1 = true;
                if !configuration_in_scope(configurations, configuration, scope) {
                    let (check, rule) = &self.rules[1];
                    crate::validate::record_missing(
                        findings,
                        *check,
                        id,
                        configuration,
                        Ruled {
                            rule,
                            message: format_args!(
                                "{noun} names {configuration}, which is no configuration of its setup's scope"
                            ),
                        },
                    );
                }
            }
        }
    }

    pub(in crate::validate) fn finish(self, message: &str, findings: &mut Vec<Finding>) {
        let (check, rule) = &self.rules[2];
        for (_, (unkeyed, keyed, entity)) in self.keyed {
            if unkeyed && keyed {
                crate::validate::record_finding(
                    findings,
                    *check,
                    Severity::Error,
                    Some(entity),
                    Ruled {
                        rule,
                        message: format_args!("{message}"),
                    },
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Holder {
    Configuration { has_parent: bool },
    Arrangement,
}

pub(super) fn check_configurations(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    for scope in &design.scopes {
        check_scope(index, scope, findings);
    }
    let parents = index.configurations.iter().map(|(&id, configuration)| {
        let parent = configuration.parent.as_ref();
        (id, parent.map(ConfigurationId::as_str))
    });
    let own_ancestors: BTreeSet<&str> = keyed_cycles(parents).members().collect();
    for configuration in &design.configurations {
        let id = configuration.id.as_str();
        let scope = configuration.scope.as_str();
        if !index.scopes.contains_key(scope) {
            super::missing_record(
                findings,
                id,
                scope,
                cadmpeg_ir::rule!(
                    "design.configuration-scope-no-design-scope",
                    "configuration's scope {scope} has no design scope"
                ),
            );
        }
        if let Some(parent) = &configuration.parent {
            let parent = parent.as_str();
            match index.configurations.get(parent) {
                None => super::missing_record(
                    findings,
                    id,
                    parent,
                    cadmpeg_ir::rule!(
                        "design.configuration-parent-no-configuration-design",
                        "configuration's parent {parent} is no configuration of the design"
                    ),
                ),
                Some(parent) if parent.scope != configuration.scope => super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.configuration-parent-configuration-another-scope",
                        "configuration's parent {} is a configuration of another scope",
                        parent.id.as_str()
                    ),
                ),
                Some(_) => {}
            }
            if own_ancestors.contains(id) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.configuration-own-ancestor-through-parent",
                        "configuration is its own ancestor through `parent`"
                    ),
                );
            }
        }
        check_overrides(
            index,
            id,
            scope,
            &configuration.overrides,
            Holder::Configuration {
                has_parent: configuration.parent.is_some(),
            },
            findings,
        );
        check_scope_arrangements(
            index,
            configuration
                .active_arrangements
                .iter()
                .map(cadmpeg_ir::design::ids::ArrangementId::as_str),
            Some(scope),
            id,
            false,
            findings,
        );
        let untargeted = configuration
            .materials
            .iter()
            .filter(|material| material.target.is_none())
            .count();
        if untargeted > 1 {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!("design.configuration-states-materials-no-target-states", "configuration states {untargeted} materials with no target; it states at most one"),
            );
        }
        for target in configuration
            .materials
            .iter()
            .filter_map(|material| material.target.as_ref())
        {
            if !matches!(target.at, Anchor::Current) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.material-target-not-anchored-current",
                        "a material's target is not anchored `current`"
                    ),
                );
            }
        }
    }
    let mut positions = BTreeMap::<(&str, u32), usize>::new();
    for configuration in &design.configurations {
        if let Some(position) = configuration.position {
            let slot = positions
                .entry((configuration.scope.as_str(), position))
                .or_default();
            if let Some(next) = slot.checked_add(1_usize) {
                *slot = next;
            }
        }
    }
    for ((scope, position), count) in positions {
        if count > 1 {
            super::error(
                findings,
                scope,
                cadmpeg_ir::rule!(
                    "design.configurations-position-distinct",
                    "{count} configurations of the scope state position {position}"
                ),
            );
        }
    }
    for arrangement in &design.arrangements {
        check_arrangement(index, arrangement, findings);
    }
    check_arrangements_in_force(index, findings);
}

fn check_scope(index: &DesignRecords<'_>, scope: &DesignScope, findings: &mut Vec<Finding>) {
    let id = scope.definition.as_str();
    match (&scope.active_configuration, index.has_configurations(id)) {
        (None, true) if scope.unstated.is_none() => super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.scope-configurations-states-no-active-configuration",
                "scope has configurations but states no active configuration"
            ),
        ),
        (Some(active), false) => super::missing_record(
            findings,
            id,
            active.as_str(),
            cadmpeg_ir::rule!(
                "design.scope-names-active-configuration-no-configurations",
                "scope names active configuration {}, but it has no configurations",
                active.as_str()
            ),
        ),
        (Some(active), true) => {
            if !configuration_in_scope(
                &index.configurations,
                active.as_str(),
                Some(scope.definition.as_str()),
            ) {
                super::missing_record(
                    findings,
                    id,
                    active.as_str(),
                    cadmpeg_ir::rule!(
                        "design.scope-active-configuration-no-configuration-scope",
                        "scope's active configuration {} is no configuration of the scope",
                        active.as_str()
                    ),
                );
            }
        }
        (None, _) => {}
    }
    check_scope_arrangements(
        index,
        scope
            .active_arrangements
            .iter()
            .map(cadmpeg_ir::design::ids::ArrangementId::as_str),
        Some(id),
        id,
        false,
        findings,
    );
    for (occurrence, design) in &scope.occurrences {
        let key = occurrence.as_str();
        if !index.occurrences.contains_key(key) {
            super::missing_record(
                findings,
                id,
                key,
                cadmpeg_ir::rule!(
                    "design.scope-states-design-no-occurrence-model",
                    "scope states the design of {key}, which is no occurrence of the model"
                ),
            );
            continue;
        }
        check_spanned_owner(index, id, id, key, findings);
        let prototype = index.prototype(key);
        if let Some(configuration) = &design.configuration {
            check_configuration_ref(index, configuration, prototype, id, findings);
        }
        let ids = design.arrangements.iter().filter_map(|a| match a {
            ArrangementRef::Local(local) => Some(local.as_str()),
            ArrangementRef::Named(_) => None,
        });
        check_scope_arrangements(index, ids, prototype, id, true, findings);
        if !design.parameters.is_empty() && prototype.is_none_or(|p| !index.scopes.contains_key(p))
        {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!("design.occurrence-overrides-parameters-prototype-no-scope", "occurrence {key} overrides parameters, but its prototype has no scope in this document"),
            );
        }
        for (parameter, value) in &design.parameters {
            let of_prototype = index
                .parameters
                .get(parameter.as_str())
                .is_some_and(|p| Some(p.scope.as_str()) == prototype);
            if !of_prototype {
                super::missing_record(
                    findings,
                    id,
                    parameter.as_str(), cadmpeg_ir::rule!("design.occurrence-overrides-no-parameter-prototype-scope", 
                        "occurrence {key} overrides {}, which is no parameter of its prototype's scope",
                        parameter.as_str()
                    ),
                );
            }
            check_parameter_override_fields(index, value, parameter.as_str(), id, findings);
        }
    }
}

pub(in crate::validate) fn check_configuration_ref(
    index: &DesignRecords<'_>,
    configuration: &ConfigurationRef,
    prototype: Option<&str>,
    entity: &str,
    findings: &mut Vec<Finding>,
) {
    match configuration {
        ConfigurationRef::Local(local) => {
            let of_prototype = prototype.is_some_and(|prototype| {
                configuration_in_scope(&index.configurations, local.as_str(), Some(prototype))
            });
            if !of_prototype {
                super::missing_record(
                    findings,
                    entity,
                    local.as_str(), cadmpeg_ir::rule!("design.configuration-reference-names-no-configuration-prototype", 
                        "configuration reference {} names no configuration of the prototype's scope",
                        local.as_str()
                    ),
                );
            }
        }
        ConfigurationRef::Named(name) => {
            let local = prototype
                .and_then(|prototype| index.scope_configurations.get(prototype))
                .is_some_and(|configurations| {
                    configurations.iter().any(|c| {
                        c.name
                            .as_ref()
                            .is_some_and(|stored| stored == name.as_str())
                    })
                });
            if local {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!("design.configuration-reference-names-configuration-prototype-scope", 
                        "configuration reference names `{}`, a configuration of the prototype's scope; it is `local`",
                        name.as_str()
                    ),
                );
            }
        }
    }
}

fn check_scope_arrangements<'a>(
    index: &DesignRecords<'_>,
    ids: impl Iterator<Item = &'a str>,
    scope: Option<&str>,
    entity: &str,
    occurrence: bool,
    findings: &mut Vec<Finding>,
) {
    let mut kinds: Vec<&ArrangementKind> = Vec::new();
    for id in ids {
        match index.arrangements.get(id) {
            Some(record) if Some(record.scope.as_str()) == scope => {
                let Some(kind) = record.kind.as_ref() else {
                    continue;
                };
                if kinds.contains(&kind) {
                    if occurrence {
                        super::error(
                            findings,
                            entity,
                            cadmpeg_ir::rule!(
                                "design.occurrence-names-two-arrangements-one-kind",
                                "occurrence names two arrangements of one kind"
                            ),
                        );
                    } else {
                        super::error(
                            findings,
                            entity,
                            cadmpeg_ir::rule!(
                                "design.active-arrangements-name-two-arrangements-one",
                                "active arrangements name two arrangements of one kind"
                            ),
                        );
                    }
                }
                kinds.push(kind);
            }
            _ if occurrence => super::missing_record(
                findings,
                entity,
                id,
                cadmpeg_ir::rule!(
                    "design.arrangement-reference-names-no-arrangement-prototype",
                    "arrangement {id} names no arrangement of the prototype's scope"
                ),
            ),
            _ => super::missing_record(
                findings,
                entity,
                id,
                cadmpeg_ir::rule!(
                    "design.active-arrangement-no-arrangement-scope",
                    "arrangement {id} is no arrangement of the scope"
                ),
            ),
        }
    }
}

fn check_arrangements_in_force(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    for configuration in &index.ir.design.configurations {
        let mut in_force: Vec<&Arrangement> = Vec::new();
        let base = index
            .scopes
            .get(configuration.scope.as_str())
            .map(|scope| &scope.active_arrangements);
        let Some(chain) = index.configuration_chain(
            Some(configuration.scope.as_str()),
            Some(configuration.id.as_str()),
        ) else {
            continue;
        };
        let sets = chain
            .into_iter()
            .map(|configuration| &configuration.active_arrangements)
            .chain(base);
        for set in sets {
            for arrangement in set
                .iter()
                .filter_map(|id| index.arrangements.get(id.as_str()))
            {
                if !in_force.iter().any(|held| held.replaces(arrangement)) {
                    in_force.push(arrangement);
                }
            }
        }
        for arrangement in in_force {
            if let Some(owner) = &arrangement.configuration {
                if *owner != configuration.id {
                    super::error(
                        findings,
                        arrangement.id.as_str(),
                        cadmpeg_ir::rule!(
                            "design.arrangement-configuration-force-configuration",
                            "arrangement of configuration {} is in force in configuration {}",
                            owner.as_str(),
                            configuration.id.as_str()
                        ),
                    );
                }
            }
        }
    }
}

fn check_arrangement(
    index: &DesignRecords<'_>,
    arrangement: &Arrangement,
    findings: &mut Vec<Finding>,
) {
    let id = arrangement.id.as_str();
    let scope = arrangement.scope.as_str();
    if !index.scopes.contains_key(scope) {
        super::missing_record(
            findings,
            id,
            scope,
            cadmpeg_ir::rule!(
                "design.arrangement-scope-no-design-scope",
                "arrangement's scope {scope} has no design scope"
            ),
        );
    }
    if let Some(configuration) = &arrangement.configuration {
        if !configuration_in_scope(
            &index.configurations,
            configuration.as_str(),
            Some(arrangement.scope.as_str()),
        ) {
            super::missing_record(
                findings,
                id,
                configuration.as_str(),
                cadmpeg_ir::rule!(
                    "design.arrangement-names-no-configuration-scope",
                    "arrangement names {}, which is no configuration of its scope",
                    configuration.as_str()
                ),
            );
        }
    }
    check_overrides(
        index,
        id,
        scope,
        &arrangement.overrides,
        Holder::Arrangement,
        findings,
    );
    if arrangement.kind == Some(ArrangementKind::Explode)
        && !(arrangement.overrides.parameters.is_empty()
            && arrangement.overrides.features.is_empty())
    {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.explode-arrangement-states-parameter-feature-override",
                "an explode arrangement states a parameter or feature override"
            ),
        );
    }
    if matches!(
        arrangement.kind,
        Some(ArrangementKind::Positional | ArrangementKind::Display)
    ) && !arrangement.moves.is_empty()
    {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.arrangement-states-moves-only-explode-arrangement",
                "arrangement states moves; only an explode arrangement moves occurrences"
            ),
        );
    }
    let moved = index.moved_occurrences();
    for appearance in &arrangement.appearances {
        if appearance.appearance.is_none() && appearance.transparency.is_none() {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.appearance-entry-states-neither-appearance-nor",
                    "an appearance entry states neither an appearance nor a transparency"
                ),
            );
        }
        check_path(index, Some(scope), &appearance.path, moved, id, findings);
    }
    for movement in &arrangement.moves {
        if !matches!(
            movement.step,
            TransformStep::Translate { .. } | TransformStep::Rotate { .. }
        ) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.arrangement-move-neither-translate-nor-rotate",
                    "an arrangement move is neither a `translate` nor a `rotate` step"
                ),
            );
        }
        for path in &movement.occurrences {
            check_path(index, Some(scope), path, moved, id, findings);
        }
    }
    for nested in &arrangement.nested {
        check_path(index, Some(scope), &nested.path, moved, id, findings);
        if let ArrangementRef::Local(local) = &nested.arrangement {
            let prototype = last_prototype(index, &nested.path);
            let of_prototype = index
                .arrangements
                .get(local.as_str())
                .is_some_and(|record| Some(record.scope.as_str()) == prototype);
            if !of_prototype {
                super::missing_record(
                    findings,
                    id,
                    local.as_str(),
                    cadmpeg_ir::rule!(
                        "design.nested-arrangement-no-arrangement-path-prototype",
                        "nested arrangement {} is no arrangement of the path's prototype's scope",
                        local.as_str()
                    ),
                );
            }
        }
    }
}

fn check_overrides(
    index: &DesignRecords<'_>,
    holder: &str,
    scope: &str,
    overrides: &Overrides,
    kind: Holder,
    findings: &mut Vec<Finding>,
) {
    for (parameter, value) in &overrides.parameters {
        let key = parameter.as_str();
        match index.parameters.get(key) {
            None => super::missing_record(
                findings,
                holder,
                key,
                cadmpeg_ir::rule!(
                    "design.override-names-no-parameter-design",
                    "override names {key}, which is no parameter of the design"
                ),
            ),
            Some(record) if !matches!(record.definition, ParameterDefinition::Expression(_)) => {
                super::error(
                    findings,
                    holder,
                    cadmpeg_ir::rule!(
                        "design.override-names-not-defined-expression",
                        "override names {key}, which is not defined by an expression"
                    ),
                );
            }
            Some(_) => {}
        }
        check_parameter_override_fields(index, value, key, holder, findings);
    }
    for (feature, state) in &overrides.features {
        check_feature_override(index, holder, feature.as_str(), state, findings);
    }
    for (occurrence, value) in &overrides.occurrences {
        check_spanned_owner(index, scope, holder, occurrence.as_str(), findings);
        check_occurrence_override(index, holder, occurrence.as_str(), value, kind, findings);
    }
    if matches!(kind, Holder::Arrangement) && !overrides.definitions.is_empty() {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.arrangement-overrides-hold-definition-entry",
                "an arrangement's overrides hold a definition entry"
            ),
        );
    }
    for (definition, value) in &overrides.definitions {
        check_definition_override(
            index,
            holder,
            scope,
            definition.as_str(),
            value,
            kind,
            findings,
        );
    }
}

fn check_parameter_override_fields(
    index: &DesignRecords<'_>,
    value: &ParameterOverride,
    parameter: &str,
    holder: &str,
    findings: &mut Vec<Finding>,
) {
    if let (Some(record), Some(stated)) = (index.parameters.get(parameter), &value.value) {
        if !super::parameter_records::follows_kind(record.kind.as_ref(), stated) {
            super::error(
                findings,
                holder,
                cadmpeg_ir::rule!(
                    "design.override-value-does-not-follow-kind",
                    "override of {parameter} states {stated:?}, which does not follow its kind {:?}",
                    record.kind
                ),
            );
        }
    }
    if value.expression.is_none() && value.value.is_none() {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.override-states-neither-expression-nor-value",
                "override of {parameter} states neither an expression nor a value"
            ),
        );
    }
}

fn check_feature_override(
    index: &DesignRecords<'_>,
    holder: &str,
    feature: &str,
    state: &FeatureStateOverride,
    findings: &mut Vec<Finding>,
) {
    if state.suppressed.is_none() && state.definition.is_none() {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.feature-state-override-states-no-field",
                "feature-state override of {feature} states no field"
            ),
        );
    }
    let Some(record) = index.features.get(feature) else {
        super::missing_record(
            findings,
            holder,
            feature,
            cadmpeg_ir::rule!(
                "design.override-names-no-feature-design",
                "override names {feature}, which is no feature of the design"
            ),
        );
        return;
    };
    let bound = matches!(
        record.suppressed,
        Some(Dimension::Parameter(_) | Dimension::Negated(_))
    );
    if bound && state.suppressed.is_some() {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.override-suppresses-suppression-bound-parameter",
                "override suppresses {feature}, whose suppression is bound to a parameter"
            ),
        );
    }
    let design = &index.ir.design;
    let owner = match state
        .definition
        .as_ref()
        .map(|definition| &definition.operation)
    {
        Some(FeatureOperation::Sketch(sketch)) => Some((
            sketch.as_str(),
            design
                .sketches
                .iter()
                .find(|record| record.id == *sketch)
                .map(|record| &record.owner),
        )),
        Some(FeatureOperation::SpatialSketch(sketch)) => Some((
            sketch.as_str(),
            design
                .spatial_sketches
                .iter()
                .find(|record| record.id == *sketch)
                .map(|record| &record.owner),
        )),
        _ => None,
    };
    if let Some((sketch, owner)) = owner {
        if owner != Some(&record.id) {
            super::error(
                findings,
                holder,
                cadmpeg_ir::rule!("design.definition-override-names-sketch-feature-does", "definition override of {feature} names sketch {sketch}, which the feature does not own"),
            );
        }
    }
}

/// An occurrence key of a scope's `occurrences` or of an `overrides` names
/// an occurrence owned by a definition the scope spans (§5.1).
fn check_spanned_owner(
    index: &DesignRecords<'_>,
    scope: &str,
    holder: &str,
    occurrence: &str,
    findings: &mut Vec<Finding>,
) {
    if let Some(owner) = index.occurrence_owner(occurrence) {
        if !index.may_span(scope, owner) {
            super::error(
                findings,
                holder,
                cadmpeg_ir::rule!(
                    "design.occurrence-key-owner-not-spanned-scope",
                    "{occurrence} is owned by {owner}, which the scope does not span"
                ),
            );
        }
    }
}

fn settled_override_prototype<'a>(
    index: &DesignRecords<'a>,
    holder: &str,
    occurrence: &str,
    kind: Holder,
) -> Option<&'a str> {
    if !index.prototype_is_replaced(occurrence) {
        return index.prototype(occurrence);
    }
    if matches!(kind, Holder::Arrangement) {
        return None;
    }
    let stated = std::iter::successors(index.configurations.get(holder).copied(), |at| {
        index
            .configurations
            .get(at.parent.as_ref()?.as_str())
            .copied()
    })
    .take(index.configurations.len())
    .find_map(|at| {
        let (_, value) = at
            .overrides
            .occurrences
            .iter()
            .find(|(id, _)| id.as_str() == occurrence)?;
        value.prototype.as_ref()
    });
    stated
        .map(ProductDefinitionId::as_str)
        .or_else(|| index.prototype(occurrence))
}

fn check_occurrence_override(
    index: &DesignRecords<'_>,
    holder: &str,
    occurrence: &str,
    value: &OccurrenceOverride,
    kind: Holder,
    findings: &mut Vec<Finding>,
) {
    if !index.occurrences.contains_key(occurrence) {
        super::missing_record(
            findings,
            holder,
            occurrence,
            cadmpeg_ir::rule!(
                "design.override-names-no-occurrence-model",
                "override names {occurrence}, which is no occurrence of the model"
            ),
        );
    }
    if matches!(kind, Holder::Arrangement)
        && (value.configuration.is_some() || value.prototype.is_some())
    {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.arrangement-override-states-configuration-prototype",
                "an arrangement's override of {occurrence} states a configuration or a prototype"
            ),
        );
    }
    if let Some(prototype) = &value.prototype {
        if !index.definitions.contains_key(prototype.as_str()) {
            super::missing_record(
                findings,
                holder,
                prototype.as_str(),
                cadmpeg_ir::rule!(
                    "design.override-names-prototype-no-product-definition",
                    "override of {occurrence} names prototype {}, which is no product definition",
                    prototype.as_str()
                ),
            );
        }
    }
    let prototype = settled_override_prototype(index, holder, occurrence, kind);
    if let (Some(configuration), Some(prototype)) = (&value.configuration, prototype) {
        check_configuration_ref(index, configuration, Some(prototype), holder, findings);
    }
    value.visit_representations(|path, shown| {
        let target = match path {
            None => prototype,
            Some(path) => settled_prototype(index, path),
        };
        check_representation(index, target, shown, holder, findings);
    });
    let mut paths = BTreeSet::new();
    let moved = index.moved_occurrences();
    for nested in &value.nested {
        check_path(index, prototype, &nested.path, moved, holder, findings);
        check_unconfigured(&nested.path, holder, "a nested override's path", findings);
        if !paths.insert(&nested.path) {
            super::error(
                findings,
                holder,
                cadmpeg_ir::rule!(
                    "design.override-names-one-nested-path-twice",
                    "override of {occurrence} names one nested path twice"
                ),
            );
        }
    }
}

fn check_definition_override(
    index: &DesignRecords<'_>,
    holder: &str,
    scope: &str,
    definition: &str,
    value: &DefinitionOverride,
    kind: Holder,
    findings: &mut Vec<Finding>,
) {
    let record = index.definitions.get(definition).copied();
    if record.is_none() || !index.may_span(scope, definition) {
        super::missing_record(
            findings,
            holder,
            definition,
            cadmpeg_ir::rule!(
                "design.override-names-no-definition-scope-spans",
                "override names {definition}, which is no definition the scope spans"
            ),
        );
    }
    let states_field = value.source_name.is_some()
        || value.label.is_some()
        || value.description.is_some()
        || value.part_number.is_some()
        || value.title.is_some()
        || !value.bom_properties.is_empty();
    if !states_field {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.definition-override-states-no-field",
                "definition override of {definition} states no field"
            ),
        );
    }
    match (&value.part_number, kind) {
        (Some(PartNumber::DocumentName), _) => {
            let named = value.source_name.is_some()
                || value.title.is_some()
                || record
                    .is_some_and(|record| record.source_name.is_some() || record.title.is_some());
            if !named {
                super::error(
                    findings,
                    holder,
                    cadmpeg_ir::rule!("design.part-number-document-name-neither-definition", "part number of {definition} is the document name, but neither the definition nor the override states a `title` or a source name"),
                );
            }
            let stored = record.is_some_and(|record| {
                matches!(record.storage, Storage::File { .. } | Storage::External(_))
            });
            if record.is_some() && !stored {
                super::error(
                    findings,
                    holder,
                    cadmpeg_ir::rule!("design.part-number-document-name-no-document", "part number of {definition} is the document name, but no document of its own stores it"),
                );
            }
        }
        (
            Some(PartNumber::ParentConfigurationName),
            Holder::Configuration { has_parent: false } | Holder::Arrangement,
        ) => {
            super::error(
                findings,
                holder,
                cadmpeg_ir::rule!("design.part-number-parent-configuration-name-no", "part number of {definition} is the parent configuration's name, but no parent is stated"),
            );
        }
        (Some(PartNumber::ParentConfigurationName), Holder::Configuration { has_parent: true })
        | (Some(PartNumber::Text(_) | PartNumber::ConfigurationName) | None, _) => {}
    }
}

#[cfg(test)]
mod tests;
