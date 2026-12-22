// SPDX-License-Identifier: Apache-2.0
//! The edits of a parameter or a feature definition, and the caches they keep
//! honest (§4, Edit helpers).
//!
//! An edit marks `Stale` every evaluation and current state that depends on
//! the edited feature or parameter, and the solve status of every sketch
//! whose dimensions, parameters, or selection referents it edits. It then
//! recomputes the cache of every dependent neutral expression that has no
//! uncached measure, and clears every dependent cache it cannot recompute: a
//! parameter's value, the `Cell` and `Unchecked` deviations of a fit, a
//! measure's cached value, an override's value, and the `resolved` of a
//! transformation whose steps bind a dependent parameter. An override with
//! no expression whose value it clears states nothing, so it is removed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::eval::{
    cache_value, check_types, evaluate, kind_type, kind_value, EvalError, ExpressionSite, Type,
    Value,
};
use super::history::{currents, Context, Currents, Dependents, Graph, History};
use super::resolve::{ParameterOverrides, ParameterRecords};
use super::wire::{clear_measures, clear_transformations, reads, rewrite};
use super::{DependencyNode, EditError, Literal, ParameterDrivers};
use crate::design::configuration::{
    ArrangementRef, DesignConfiguration, ParameterOverride, Stated,
};
use crate::design::dimension::{ParameterRef, RefTarget};
use crate::design::evaluation::EvaluationStatus;
use crate::design::expr::{print, Expression, ExpressionToken, Neutral, Node as ExprNode, UnaryOp};
use crate::design::feature::FeatureDefinition;
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId};
use crate::design::parameter::{FitDeviations, ParameterDefinition, ParameterValue, Tolerance};
use crate::design::refs::{ConfigurationRef, Member};
use crate::design::scope::DesignScope;
use crate::design::units::ValueKind;
use crate::ids::OccurrenceId;
use crate::scalar::NonNegativeReal;
use crate::CadIr;

/// The outcome of one attempt to recompute a cache.
enum Attempt {
    /// A reference names a cache that is itself still to be recomputed: the
    /// first such parameter that the evaluation reads. The attempt has the
    /// same outcome until that cache is recomputed.
    Blocked(ParameterId),
    /// The recomputed cache, or `None` where it cannot be recomputed.
    Done(Option<ParameterValue>),
}

/// The references of an expression, in order of first use.
fn references(expression: &Expression) -> Result<Vec<ParameterRef>, EditError> {
    Ok(match expression {
        Expression::Neutral(Neutral(node)) => print(node).map_err(super::malformed)?.refs,
        Expression::Source {
            dialect: _,
            tokens,
            unplaced,
        } => tokens
            .iter()
            .filter_map(ExpressionToken::reference)
            .chain(unplaced)
            .cloned()
            .collect(),
    })
}

fn literal_node(literal: Literal) -> Result<ExprNode<ParameterRef>, String> {
    Ok(match literal {
        Literal::Number { value, unit } => {
            let magnitude = NonNegativeReal::new(value.get().abs())
                .ok_or_else(|| "the value is not finite".to_owned())?;
            let number = ExprNode::Number {
                value: magnitude,
                unit,
            };
            if value.get() < 0.0 {
                ExprNode::Unary {
                    op: UnaryOp::Negate,
                    operand: Box::new(number),
                }
            } else {
                number
            }
        }
        Literal::Boolean(value) => ExprNode::Boolean(value),
        Literal::Text(text) => ExprNode::Text(text),
    })
}

/// Evaluates an expression of the declared kind, which has no value where no
/// kind is declared. `value_of` gives a reference's cache; a reference to a
/// parameter of `pending` blocks. A reference `through` an occurrence path
/// has no value: the edit resolves no path, so it clears what reads one.
fn attempt(
    expression: &Expression,
    kind: Option<&ValueKind>,
    pending: &BTreeSet<ParameterId>,
    value_of: &dyn Fn(&ParameterId) -> Option<Value>,
) -> Attempt {
    let (Expression::Neutral(Neutral(node)), Some(kind)) = (expression, kind) else {
        return Attempt::Done(None);
    };
    let mut blocked = None;
    let result = evaluate(
        node,
        &mut |reference: &ParameterRef| match &reference.target {
            RefTarget::Parameter(_) if reference.through.is_some() => None,
            RefTarget::Parameter(target) if pending.contains(target) => {
                blocked = Some(target.clone());
                None
            }
            RefTarget::Parameter(target) => value_of(target),
            RefTarget::External { .. } => None,
        },
    );
    if let Some(target) = blocked {
        return Attempt::Blocked(target);
    }
    Attempt::Done(result.ok().and_then(|value| kind_value(kind, value).ok()))
}

/// Whether a new expression refuses its kind outright: its tree does not
/// type-check, or its root or the value it evaluates to is not of the kind,
/// or no kind is declared; as opposed to lacking a value it reads. An
/// integer-kind value that is not whole is not refused: that rule is a
/// Warning, and the value has no cache (§4, §5.13).
fn kind_refusal(
    parameter: &ParameterId,
    expression: &Expression,
    kind: Option<&ValueKind>,
    type_of: &dyn Fn(&ParameterRef) -> Result<Type, String>,
    value_of: &dyn Fn(&ParameterId) -> Option<Value>,
) -> Result<(), EditError> {
    let Expression::Neutral(Neutral(node)) = expression else {
        return Ok(());
    };
    let refusal = |reason: String| EditError::KindMismatch {
        parameter: parameter.clone(),
        reason,
    };
    let Some(kind) = kind else {
        return Err(refusal(
            "the parameter states no kind, so its expression is `source`".into(),
        ));
    };
    check_types(node, ExpressionSite::Parameter, type_of)
        .and_then(|found| kind_type(kind, found))
        .map_err(refusal)?;
    let result = evaluate(
        node,
        &mut |reference: &ParameterRef| match &reference.target {
            RefTarget::Parameter(_) if reference.through.is_some() => None,
            RefTarget::Parameter(target) => value_of(target),
            RefTarget::External { .. } => None,
        },
    );
    match result {
        Ok(_) if *kind == ValueKind::Integer => Ok(()),
        Ok(value) => kind_value(kind, value).map(|_| ()).map_err(refusal),
        Err(EvalError::Type(reason)) => Err(refusal(reason)),
        Err(EvalError::Unbound(_) | EvalError::Domain(_)) => Ok(()),
    }
}

impl CadIr {
    fn parameter_index(&self) -> BTreeMap<ParameterId, usize> {
        self.design
            .parameters
            .iter()
            .enumerate()
            .map(|(at, parameter)| (parameter.id.clone(), at))
            .collect()
    }

    /// A parameter's cache in a configuration as an expression value.
    fn cache_in(
        &self,
        parameter: &ParameterId,
        configuration: Option<&ConfigurationId>,
    ) -> Option<Value> {
        let record = self.design_parameter(parameter).ok()?;
        let cache = self.parameter_cache(parameter, configuration).ok()??;
        cache_value(record.kind.as_ref()?, cache)
    }

    /// A configuration and its ancestors, nearest first; none for the base.
    /// `None` where the configuration does not resolve.
    pub(super) fn chain_of(
        &self,
        configuration: Option<&ConfigurationId>,
    ) -> Option<Vec<&DesignConfiguration>> {
        match configuration {
            Some(configuration) => self.design.configuration_chain(configuration).ok(),
            None => Some(Vec::new()),
        }
    }

    /// The cache of a prototype parameter in an occurrence of `scope` whose
    /// own parameter overrides are `entries`: the value `entries` holds, else
    /// the value in the configuration of its scope that the occurrence uses,
    /// and then in the arrangements in force there, of each kind the one the
    /// occurrence names where it names one (§5.1, §5.11, §5.13). `None` where
    /// the occurrence uses a configuration or an arrangement that the
    /// parameter's scope does not hold.
    fn occurrence_cache(
        &self,
        records: &ParameterRecords<'_>,
        scope: &DesignScope,
        occurrence: &OccurrenceId,
        parameter: &ParameterId,
        entries: &ParameterOverrides,
    ) -> Option<Value> {
        let record = records.parameter(parameter)?;
        let prototype = &record.scope;
        let configuration = match self.occurrence_configuration(scope, occurrence).ok()? {
            None => self.active_configuration_of(prototype).ok()?.cloned(),
            Some(ConfigurationRef::Local(configuration)) => {
                self.design.configurations.iter().find(|candidate| {
                    candidate.id == configuration && &candidate.scope == prototype
                })?;
                Some(configuration)
            }
            Some(ConfigurationRef::Named(_)) => return None,
        };
        let mut in_force = Vec::new();
        for named in &scope.occurrences.get(occurrence)?.arrangements {
            let ArrangementRef::Local(id) = named else {
                return None;
            };
            in_force.push(
                self.design
                    .arrangements
                    .iter()
                    .find(|candidate| &candidate.id == id && &candidate.scope == prototype)?,
            );
        }
        let own = in_force.len();
        for arrangement in self
            .design
            .arrangements_in_force(prototype, configuration.as_ref())
            .ok()?
        {
            if !in_force[..own]
                .iter()
                .any(|held| held.replaces(arrangement))
            {
                in_force.push(arrangement);
            }
        }
        let chain = self.chain_of(configuration.as_ref())?;
        let mut levels = vec![entries];
        levels.extend(
            in_force
                .iter()
                .map(|arrangement| &arrangement.overrides.parameters),
        );
        levels.extend(parameter_levels(&chain));
        let stated = Stated {
            anything: true,
            occurrences: Stated::of(&chain).occurrences
                || in_force
                    .iter()
                    .any(|arrangement| !arrangement.overrides.occurrences.is_empty()),
        };
        cache_over_levels(records, parameter, &levels, stated)
    }

    /// [`Editor::set_dimension`](super::Editor::set_dimension) on the
    /// document itself.
    pub(super) fn set_dimension(
        &mut self,
        parameter: &ParameterId,
        value: Literal,
    ) -> Result<(), EditError> {
        let record = self.design_parameter(parameter)?;
        let drivers = match &record.definition {
            ParameterDefinition::Unset => None,
            ParameterDefinition::Driven => Some(ParameterDrivers::Geometry),
            ParameterDefinition::Assigned(program) => {
                Some(ParameterDrivers::Program(program.clone()))
            }
            ParameterDefinition::Expression(expression) => {
                let found = references(expression)?;
                (!found.is_empty()).then_some(ParameterDrivers::References(found))
            }
        };
        if let Some(drivers) = drivers {
            return Err(EditError::DrivenParameter {
                parameter: parameter.clone(),
                drivers,
            });
        }
        let refusal = |reason: String| EditError::KindMismatch {
            parameter: parameter.clone(),
            reason,
        };
        if record.kind == Some(ValueKind::Integer) {
            if let Literal::Number { value, unit } = &value {
                if !unit.0.is_empty() {
                    return Err(refusal("an integer takes a number with no unit".into()));
                }
                if value.get().fract() != 0.0 {
                    return Err(refusal(format!("{} is not a whole number", value.get())));
                }
            }
        }
        let node = literal_node(value).map_err(refusal)?;
        self.set_parameter_expression(parameter, Expression::Neutral(Neutral(node)))
    }

    /// [`Editor::set_parameter_expression`](super::Editor::set_parameter_expression)
    /// on the document itself.
    pub(crate) fn set_parameter_expression(
        &mut self,
        parameter: &ParameterId,
        expression: Expression,
    ) -> Result<(), EditError> {
        let kind = self.design_parameter(parameter)?.kind.clone();
        for reference in references(&expression)? {
            if let RefTarget::Parameter(target) = &reference.target {
                self.design_parameter(target)?;
            }
        }
        let type_of = |reference: &ParameterRef| match &reference.target {
            RefTarget::Parameter(target) => {
                let kind = &self
                    .design_parameter(target)
                    .map_err(|error| error.to_string())?
                    .kind;
                kind.as_ref()
                    .ok_or_else(|| format!("{target} states no kind"))
                    .and_then(|kind| {
                        Type::of_kind(kind).ok_or_else(|| {
                            format!("{target} has the kind {kind:?}, with no neutral value")
                        })
                    })
            }
            RefTarget::External { .. } => Ok(Type::Unknown),
        };
        kind_refusal(parameter, &expression, kind.as_ref(), &type_of, &|target| {
            if target == parameter {
                None
            } else {
                self.cache_in(target, None)
            }
        })?;
        let at = self.parameter_index()[parameter];
        self.design.parameters[at].definition = ParameterDefinition::Expression(expression);
        self.after_edit([DependencyNode::Parameter(parameter.clone())])
    }

    /// [`Editor::set_feature_definition`](super::Editor::set_feature_definition)
    /// on the document itself.
    pub(super) fn set_feature_definition(
        &mut self,
        feature: &FeatureId,
        definition: FeatureDefinition,
    ) -> Result<(), EditError> {
        let record = self
            .design
            .features
            .iter_mut()
            .find(|candidate| &candidate.id == feature)
            .ok_or_else(|| EditError::UnknownFeature(feature.clone()))?;
        record.definition = definition;
        record.unstated = None;
        self.after_edit([DependencyNode::Feature(feature.clone())])
    }

    /// Marks and refreshes what depends on the seeds.
    pub(super) fn after_edit(
        &mut self,
        seeds: impl IntoIterator<Item = DependencyNode>,
    ) -> Result<(), EditError> {
        let history = History::new(&self.design);
        let graph = Graph::new(&self.design, &history)?;
        let currents = currents(&self.design);
        let dependents = graph.dependents(&history, &currents, seeds);
        self.mark_states_stale(&history, &dependents.features);
        self.mark_sketches_stale(&dependents.features);
        self.refresh_caches(&history, &currents, &dependents)?;
        self.refresh_process(&history, &currents, &dependents)
    }

    /// Marks `Stale` every evaluation and current state that depends on any
    /// of `features`.
    pub(super) fn mark_states_stale(&mut self, history: &History, features: &BTreeSet<FeatureId>) {
        for evaluation in &mut self.design.evaluations {
            if history.evaluation_depends(&evaluation.of, features) {
                evaluation.status = EvaluationStatus::Stale;
            }
        }
        for scope in &mut self.design.scopes {
            for current in &mut scope.current {
                if history.state_depends(&current.at, features) {
                    current.status = EvaluationStatus::Stale;
                }
            }
        }
    }

    /// Marks `Stale` the solve status of every sketch whose feature is one of
    /// `features`.
    fn mark_sketches_stale(&mut self, features: &BTreeSet<FeatureId>) {
        for sketch in &mut self.design.sketches {
            if features.contains(&sketch.owner) {
                sketch.solve.status = EvaluationStatus::Stale;
            }
        }
        for sketch in &mut self.design.spatial_sketches {
            if features.contains(&sketch.owner) {
                sketch.solve.status = EvaluationStatus::Stale;
            }
        }
    }

    fn refresh_caches(
        &mut self,
        history: &History,
        currents: &Currents,
        dependents: &Dependents,
    ) -> Result<(), EditError> {
        self.clear_stale_measures(history, currents, &dependents.features)?;
        self.clear_stale_transformations(&dependents.parameters)?;
        let targets = &dependents.parameters;
        self.recompute_values(targets);
        for parameter in &mut self.design.parameters {
            if !targets.contains(&parameter.id) {
                continue;
            }
            if let Some(Tolerance::Fit { deviations, .. }) = &mut parameter.tolerance {
                if matches!(
                    deviations,
                    Some(FitDeviations::Cell(_) | FitDeviations::Unchecked(_))
                ) {
                    *deviations = None;
                }
            }
        }
        self.recompute_overrides(targets);
        Ok(())
    }

    /// Clears the cached value of every measure whose anchored state depends
    /// on any of `features`.
    fn clear_stale_measures(
        &mut self,
        history: &History,
        currents: &Currents,
        features: &BTreeSet<FeatureId>,
    ) -> Result<(), EditError> {
        if features.is_empty() {
            return Ok(());
        }
        let check = MeasureCheck {
            history,
            currents,
            features,
        };
        let contexts: BTreeMap<ParameterId, Context> = self
            .design
            .parameters
            .iter()
            .map(|parameter| (parameter.id.clone(), Context::parameter(parameter)))
            .collect();
        for parameter in &mut self.design.parameters {
            let context = Context::parameter(parameter);
            rewrite(&mut parameter.definition, |json| {
                Ok(check.clear(json, &context))
            })?;
        }
        let overrides = self
            .design
            .configurations
            .iter_mut()
            .map(|configuration| &mut configuration.overrides)
            .chain(
                self.design
                    .arrangements
                    .iter_mut()
                    .map(|arrangement| &mut arrangement.overrides),
            );
        for overrides in overrides {
            for (parameter, value) in &mut overrides.parameters {
                let context = contexts.get(parameter).cloned().unwrap_or_default();
                rewrite(value, |json| Ok(check.clear(json, &context)))?;
            }
            for (feature, state) in &mut overrides.features {
                let context = Context::feature(history, feature);
                rewrite(state, |json| Ok(check.clear(json, &context)))?;
            }
        }
        for scope in &mut self.design.scopes {
            for occurrence in scope.occurrences.values_mut() {
                for (parameter, value) in &mut occurrence.parameters {
                    let context = contexts.get(parameter).cloned().unwrap_or_default();
                    rewrite(value, |json| Ok(check.clear(json, &context)))?;
                }
            }
        }
        for program in &mut self.design.programs {
            let context = Context {
                feature: program.owner.clone().map(Member::Feature),
                scope: Some(program.scope.clone()),
            };
            rewrite(&mut program.body, |json| Ok(check.clear(json, &context)))?;
        }
        for feature in &mut self.design.features {
            let context = Context::feature(history, &feature.id);
            rewrite(&mut feature.definition, |json| {
                Ok(check.clear(json, &context))
            })?;
        }
        Ok(())
    }

    /// Clears the `resolved` of every `Transformation` one of whose steps
    /// binds a parameter of `parameters` (§4, §6.5), in the features and in
    /// the definitions the configurations and arrangements override.
    fn clear_stale_transformations(
        &mut self,
        parameters: &BTreeSet<ParameterId>,
    ) -> Result<(), EditError> {
        if parameters.is_empty() {
            return Ok(());
        }
        let bound: BTreeSet<String> = parameters
            .iter()
            .map(|parameter| parameter.as_str().to_owned())
            .collect();
        for feature in &mut self.design.features {
            rewrite(&mut feature.definition, |json| {
                Ok(clear_transformations(json, &bound))
            })?;
        }
        let overrides = self
            .design
            .configurations
            .iter_mut()
            .map(|configuration| &mut configuration.overrides)
            .chain(
                self.design
                    .arrangements
                    .iter_mut()
                    .map(|arrangement| &mut arrangement.overrides),
            );
        for overrides in overrides {
            for state in overrides.features.values_mut() {
                rewrite(state, |json| Ok(clear_transformations(json, &bound)))?;
            }
        }
        Ok(())
    }

    /// Recomputes the value of every parameter of `targets` whose definition
    /// is a neutral expression it can evaluate, in dependency order, and
    /// clears the value of every other one.
    fn recompute_values(&mut self, targets: &BTreeSet<ParameterId>) {
        let index = self.parameter_index();
        let mut pending: BTreeSet<ParameterId> = targets
            .iter()
            .filter(|parameter| index.contains_key(*parameter))
            .cloned()
            .collect();
        let mut first: HashMap<ParameterId, usize> = HashMap::with_capacity(index.len());
        for (at, parameter) in self.design.parameters.iter().enumerate() {
            first.entry(parameter.id.clone()).or_insert(at);
        }
        let mut round: Vec<ParameterId> = pending.iter().cloned().collect();
        let mut waiting: BTreeMap<ParameterId, Vec<ParameterId>> = BTreeMap::new();
        while !round.is_empty() {
            let mut done = Vec::new();
            for parameter in round.drain(..) {
                let record = &self.design.parameters[index[&parameter]];
                let outcome = match &record.definition {
                    ParameterDefinition::Expression(expression) => {
                        attempt(expression, record.kind.as_ref(), &pending, &|target| {
                            let record = &self.design.parameters[*first.get(target)?];
                            cache_value(record.kind.as_ref()?, record.value.as_ref()?)
                        })
                    }
                    ParameterDefinition::Driven
                    | ParameterDefinition::Assigned(_)
                    | ParameterDefinition::Unset => Attempt::Done(None),
                };
                match outcome {
                    Attempt::Done(value) => done.push((parameter, value)),
                    Attempt::Blocked(by) => waiting.entry(by).or_default().push(parameter),
                }
            }
            for (parameter, value) in done {
                self.design.parameters[index[&parameter]].value = value;
                pending.remove(&parameter);
                round.extend(waiting.remove(&parameter).into_iter().flatten());
            }
        }
        for parameter in pending {
            self.design.parameters[index[&parameter]].value = None;
        }
    }

    /// Recomputes the value of every override of a parameter of `targets`
    /// that has a neutral expression it can evaluate, clears the value of
    /// every other one, and removes an override left with neither.
    fn recompute_overrides(&mut self, targets: &BTreeSet<ParameterId>) {
        let records = ParameterRecords::new(&self.design.parameters, &self.design.programs);
        let mut position = HashMap::with_capacity(self.design.configurations.len());
        for (at, configuration) in self.design.configurations.iter().enumerate() {
            position.entry(&configuration.id).or_insert(at);
        }
        // Settling changes no parent, so each chain keeps its places.
        let mut order: Vec<(usize, usize, Option<Vec<usize>>)> = Vec::new();
        for (at, configuration) in self.design.configurations.iter().enumerate() {
            let chain = self.design.configuration_chain(&configuration.id).ok();
            let places: Option<Vec<usize>> =
                chain.map(|chain| chain.iter().map(|level| position[&level.id]).collect());
            order.push((places.as_ref().map_or(0, Vec::len), at, places));
        }
        order.sort_unstable();
        for (_, at, places) in order {
            let configurations = &self.design.configurations;
            let chain: Option<Vec<&DesignConfiguration>> =
                places.map(|places| places.into_iter().map(|at| &configurations[at]).collect());
            let updated = Self::settle_overrides(
                &records,
                &configurations[at].overrides.parameters,
                targets,
                &|target, entries| {
                    let (_, parents) = chain.as_deref()?.split_first()?;
                    let levels = stack(entries, &parameter_levels(parents));
                    cache_over_levels(&records, target, &levels, Stated::of(chain.as_deref()?))
                },
            );
            self.design.configurations[at].overrides.parameters = updated;
        }
        for at in 0..self.design.arrangements.len() {
            let arrangement = &self.design.arrangements[at];
            let chain = self.chain_of(arrangement.configuration.as_ref());
            let updated = Self::settle_overrides(
                &records,
                &arrangement.overrides.parameters,
                targets,
                &|target, entries| {
                    let chain = chain.as_deref()?;
                    let stated = Stated {
                        anything: true,
                        occurrences: Stated::of(chain).occurrences
                            || !arrangement.overrides.occurrences.is_empty(),
                    };
                    let levels = stack(entries, &parameter_levels(chain));
                    cache_over_levels(&records, target, &levels, stated)
                },
            );
            self.design.arrangements[at].overrides.parameters = updated;
        }
        for scope in 0..self.design.scopes.len() {
            let occurrences: Vec<_> = self.design.scopes[scope]
                .occurrences
                .keys()
                .cloned()
                .collect();
            for occurrence in occurrences {
                let holder = &self.design.scopes[scope];
                let updated = Self::settle_overrides(
                    &records,
                    &holder.occurrences[&occurrence].parameters,
                    targets,
                    &|target, own| {
                        self.occurrence_cache(&records, holder, &occurrence, target, own)
                    },
                );
                if let Some(design) = self.design.scopes[scope].occurrences.get_mut(&occurrence) {
                    design.parameters = updated;
                }
            }
        }
    }

    /// The parameter overrides of `overrides` after recomputing those of the
    /// parameters of `targets`. A reference reads `cache`, given the map as
    /// it stands: the map's own entry where it states the parameter, else the
    /// value the map's level resolves over (§5.13).
    fn settle_overrides(
        records: &ParameterRecords<'_>,
        overrides: &ParameterOverrides,
        targets: &BTreeSet<ParameterId>,
        cache: &dyn Fn(&ParameterId, &ParameterOverrides) -> Option<Value>,
    ) -> BTreeMap<ParameterId, ParameterOverride> {
        let mut map = overrides.clone();
        let mut pending: BTreeSet<ParameterId> = map
            .keys()
            .filter(|parameter| targets.contains(*parameter))
            .cloned()
            .collect();
        let kinds: BTreeMap<ParameterId, ValueKind> = pending
            .iter()
            .filter_map(|parameter| {
                Some((
                    parameter.clone(),
                    records.parameter(parameter)?.kind.clone()?,
                ))
            })
            .collect();
        let mut round: Vec<ParameterId> = pending.iter().cloned().collect();
        let mut waiting: BTreeMap<ParameterId, Vec<ParameterId>> = BTreeMap::new();
        while !round.is_empty() {
            let mut done = Vec::new();
            for parameter in round.drain(..) {
                let Some(kind) = kinds.get(&parameter) else {
                    done.push((parameter, None));
                    continue;
                };
                let Some(expression) = map
                    .get(&parameter)
                    .and_then(|entry| entry.expression.as_ref())
                else {
                    done.push((parameter, None));
                    continue;
                };
                let value_of = |target: &ParameterId| cache(target, &map);
                match attempt(expression, Some(kind), &pending, &value_of) {
                    Attempt::Done(value) => done.push((parameter, value)),
                    Attempt::Blocked(by) => waiting.entry(by).or_default().push(parameter),
                }
            }
            for (parameter, value) in done {
                if let Some(entry) = map.get_mut(&parameter) {
                    entry.value = value;
                }
                pending.remove(&parameter);
                round.extend(waiting.remove(&parameter).into_iter().flatten());
            }
            map.retain(|_, entry| entry.expression.is_some() || entry.value.is_some());
        }
        for parameter in pending {
            if let Some(entry) = map.get_mut(&parameter) {
                entry.value = None;
            }
        }
        map.retain(|_, entry| entry.expression.is_some() || entry.value.is_some());
        map
    }
}

/// A parameter's cache as an expression value, where `levels` are the
/// parameter overrides that apply, nearest first, and `stated` what else they
/// state (§5.13).
fn cache_over_levels(
    records: &ParameterRecords<'_>,
    parameter: &ParameterId,
    levels: &[&ParameterOverrides],
    stated: Stated,
) -> Option<Value> {
    let record = records.parameter(parameter)?;
    cache_value(
        record.kind.as_ref()?,
        records.cache_over(record, levels, stated)?,
    )
}

/// `own` above `below`, nearest first.
fn stack<'a>(
    own: &'a ParameterOverrides,
    below: &[&'a ParameterOverrides],
) -> Vec<&'a ParameterOverrides> {
    let mut levels = vec![own];
    levels.extend_from_slice(below);
    levels
}

/// The parameter overrides of a configuration chain, nearest first.
pub(super) fn parameter_levels<'a>(
    chain: &[&'a DesignConfiguration],
) -> Vec<&'a ParameterOverrides> {
    chain
        .iter()
        .map(|level| &level.overrides.parameters)
        .collect()
}

/// Clears the cached value of every measure whose anchored state depends on
/// any of `features`.
struct MeasureCheck<'a> {
    history: &'a History,
    currents: &'a Currents,
    features: &'a BTreeSet<FeatureId>,
}

impl MeasureCheck<'_> {
    fn clear(&self, json: &mut serde_json::Value, context: &Context) -> bool {
        let is_container = |id: &str| self.history.members(id).is_some();
        clear_measures(json, &mut |measure| {
            let states = reads(measure, &is_container).states;
            context.reads_depend(&states, self.history, self.currents, self.features)
        })
    }
}
