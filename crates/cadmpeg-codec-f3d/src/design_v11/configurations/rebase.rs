// SPDX-License-Identifier: Apache-2.0
//! The base of a design whose active configurations resolve parameter
//! overrides, spelled as Fusion stores it: the Design stream holds the state
//! of the active row (f3d.md §1.2), so the active configuration is the base
//! and states no overrides (cadir-v11.md §5.11).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::codec::write::value_unwritable;
use cadmpeg_ir::design::configuration::{FeatureStateOverride, Overrides, ParameterOverride};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;

use super::{agree, chain, evaluations, resolved, spelled};
use crate::design::configurations::{CellValue, OwnParameter};

/// A document whose parameters hold, as their own, the values that the
/// active configuration of their scope resolves.
pub(crate) struct Rebased {
    pub(crate) ir: CadIr,
    /// The text and the value of each parameter that takes the active
    /// configuration's.
    pub(crate) parameters: BTreeMap<ParameterId, Own>,
    pub(crate) losses: Vec<LossNote>,
}

/// A parameter's own Fusion text, where it changes, and its own value.
#[derive(Debug, Clone)]
pub(crate) struct Own {
    expression: Option<String>,
    value: Option<CellValue>,
}

impl Rebased {
    /// Write each rebased parameter's own expression and value into
    /// `parameters`.
    pub(crate) fn apply(&self, parameters: &mut BTreeMap<ParameterId, OwnParameter>) {
        for (id, own) in &self.parameters {
            let Some(parameter) = parameters.get_mut(id) else {
                continue;
            };
            if let Some(text) = &own.expression {
                parameter.cell.expression.clone_from(text);
            }
            parameter.cell.value.clone_from(&own.value);
        }
    }
}

/// One parameter that takes the active configuration's expression or value.
struct Taken<'a> {
    id: &'a ParameterId,
    /// The expression the active configuration gives it, where that is
    /// another expression than its own.
    expression: Option<Expression>,
    value: Option<ParameterValue>,
    own: Own,
}

/// `ir` with each parameter that the active configuration of its scope
/// resolves otherwise than its own taking that configuration's expression
/// and value as its own; `None` where no parameter does.
///
/// The active configuration's own override of such a parameter is removed.
/// A configuration that does not inherit from the active one, and resolves
/// the parameter to its own expression, states its previous value as an
/// override: its own value where nothing it inherits states one, and the
/// previous expression with the value of the override it inherits where
/// that override states no expression. A parameter whose expression has no
/// Fusion text, or whose value is of another kind, keeps its own. The
/// losses name each parameter whose previous own value no configuration
/// resolves.
pub(crate) fn rebased(ir: &CadIr) -> Option<Rebased> {
    let design = &ir.design;
    let records = design
        .configurations
        .iter()
        .map(|configuration| (&configuration.id, configuration))
        .collect::<BTreeMap<_, _>>();
    let mut definitions =
        BTreeMap::<&ParameterId, (Option<Expression>, Option<ParameterValue>)>::new();
    let mut owned = BTreeMap::new();
    let mut removed = BTreeSet::<(&ConfigurationId, &ParameterId)>::new();
    let mut added = Vec::<(&ConfigurationId, &ParameterId, ParameterOverride)>::new();
    let mut uncarried = BTreeSet::new();
    for scope in &design.scopes {
        let Some(active) = scope
            .active_configuration
            .as_ref()
            .and_then(|id| records.get(id).copied())
            .filter(|active| active.scope == scope.definition)
        else {
            continue;
        };
        let overrides = resolved(&chain(active, &records));
        let stated = &overrides.parameters;
        if stated.is_empty() {
            continue;
        }
        let scoped = design
            .parameters
            .iter()
            .filter(|parameter| parameter.scope == scope.definition)
            .map(|parameter| (&parameter.id, parameter))
            .collect::<HashMap<_, _>>();
        let taken = taken(&overrides, &scoped, design, &ir.tolerances);
        if taken.is_empty() {
            continue;
        }
        let mut carried = BTreeSet::new();
        for others in design
            .configurations
            .iter()
            .filter(|record| record.scope == scope.definition && record.id != active.id)
        {
            let chain = chain(others, &records);
            if chain.iter().any(|link| link.id == active.id) {
                continue;
            }
            let overrides = resolved(&chain);
            let inherited = &overrides.parameters;
            let values = held(&overrides, &scoped, design);
            for taken in taken.iter().filter(|taken| stated.contains_key(taken.id)) {
                let previous = scoped[taken.id].definition.expression();
                let restated = match inherited.get(taken.id) {
                    Some(link) if link.expression.is_some() => {
                        if link.expression.as_ref() == previous {
                            carried.insert(taken.id);
                        }
                        None
                    }
                    Some(link) => {
                        carried.insert(taken.id);
                        taken.expression.as_ref().map(|_| ParameterOverride {
                            expression: previous.cloned(),
                            value: link.value.clone(),
                        })
                    }
                    None => {
                        let previous = ParameterOverride {
                            expression: taken.expression.as_ref().and(previous.cloned()),
                            value: values.get(taken.id).cloned(),
                        };
                        if previous.expression.is_some() || previous.value.is_some() {
                            carried.insert(taken.id);
                        }
                        Some(previous)
                    }
                };
                if let Some(restated) =
                    restated.filter(|over| over.expression.is_some() || over.value.is_some())
                {
                    added.push((&others.id, taken.id, restated));
                }
            }
        }
        for taken in taken {
            if stated.contains_key(taken.id) && !carried.contains(taken.id) {
                uncarried.insert(taken.id);
            }
            if active.overrides.parameters.contains_key(taken.id) {
                removed.insert((&active.id, taken.id));
            }
            owned.insert(taken.id.clone(), taken.own);
            definitions.insert(taken.id, (taken.expression, taken.value));
        }
    }
    if definitions.is_empty() {
        return None;
    }
    let mut out = ir.clone();
    for parameter in &mut out.design.parameters {
        let Some((expression, value)) = definitions.get(&parameter.id) else {
            continue;
        };
        if let Some(expression) = expression {
            parameter.definition = ParameterDefinition::Expression(expression.clone());
        }
        parameter.value.clone_from(value);
    }
    for record in &mut out.design.configurations {
        record
            .overrides
            .parameters
            .retain(|id, _| !removed.contains(&(&record.id, id)));
        for (_, id, over) in added.iter().filter(|(at, _, _)| **at == record.id) {
            record
                .overrides
                .parameters
                .insert((*id).clone(), over.clone());
        }
    }
    let losses = value_unwritable(
        "F3D",
        "writes these parameters with the expression and value that the active configuration of their design scope resolves, and no configuration resolves their own: the Design stream stores the state of the active row (f3d.md §1.2), which is the base",
        uncarried.iter().map(|id| format!("design.parameters[{id}]")),
    )
    .into_iter()
    .collect();
    Some(Rebased {
        ir: out,
        parameters: owned,
        losses,
    })
}

/// `ir` with each feature that the active configuration of its scope
/// suppresses or defines otherwise than the base taking that state as its
/// own; `None` where no feature does.
///
/// The active configuration's own override of such a state is removed. A
/// configuration that does not inherit from the active one, and inherits no
/// override of the state, states the previous one.
pub(crate) fn rebased_features(ir: &CadIr) -> Option<CadIr> {
    let design = &ir.design;
    let mut out = None::<CadIr>;
    for scope in &design.scopes {
        let Some(active) = &scope.active_configuration else {
            continue;
        };
        let states = |configuration: Option<&ConfigurationId>| {
            ir.configured_feature_states(&scope.definition, configuration)
                .ok()
        };
        let (Some(base), Some(now)) = (states(None), states(Some(active))) else {
            continue;
        };
        let mut suppressed = BTreeMap::new();
        let mut definitions = BTreeMap::new();
        for feature in &design.features {
            let (Some(base), Some(now)) = (base.get(&feature.id), now.get(&feature.id)) else {
                continue;
            };
            if let Some(state) = now.suppressed {
                if state != base.suppressed.unwrap_or(false) {
                    suppressed.insert(&feature.id, state);
                }
            }
            if let Some(definition) = &now.definition {
                if definition != base.definition.as_ref().unwrap_or(&feature.definition) {
                    definitions.insert(&feature.id, (definition, &feature.definition));
                }
            }
        }
        if suppressed.is_empty() && definitions.is_empty() {
            continue;
        }
        let records = design
            .configurations
            .iter()
            .map(|configuration| (&configuration.id, configuration))
            .collect::<BTreeMap<_, _>>();
        let out = out.get_or_insert_with(|| ir.clone());
        for (record, target) in design
            .configurations
            .iter()
            .zip(&mut out.design.configurations)
            .filter(|(record, _)| record.scope == scope.definition)
        {
            let overrides = &mut target.overrides.features;
            if &record.id == active {
                for id in suppressed.keys() {
                    if let Some(over) = overrides.get_mut(*id) {
                        over.suppressed = None;
                    }
                }
                for id in definitions.keys() {
                    if let Some(over) = overrides.get_mut(*id) {
                        over.definition = None;
                    }
                }
                overrides.retain(|_, over| over.suppressed.is_some() || over.definition.is_some());
                continue;
            }
            let chain = chain(record, &records);
            if chain.iter().any(|link| &link.id == active) {
                continue;
            }
            let inherited = resolved(&chain).features;
            let previous = states(Some(&record.id)).unwrap_or_default();
            let mut state = |id: &FeatureId, over: FeatureStateOverride| {
                let held = overrides.entry(id.clone()).or_insert(FeatureStateOverride {
                    suppressed: None,
                    definition: None,
                });
                held.suppressed = held.suppressed.or(over.suppressed);
                if held.definition.is_none() {
                    held.definition = over.definition;
                }
            };
            for id in suppressed.keys() {
                if inherited
                    .get(*id)
                    .is_none_or(|over| over.suppressed.is_none())
                {
                    state(
                        id,
                        FeatureStateOverride {
                            suppressed: Some(
                                previous
                                    .get(*id)
                                    .and_then(|state| state.suppressed)
                                    .unwrap_or(false),
                            ),
                            definition: None,
                        },
                    );
                }
            }
            for (id, (_, own)) in &definitions {
                if inherited
                    .get(*id)
                    .is_none_or(|over| over.definition.is_none())
                {
                    state(
                        id,
                        FeatureStateOverride {
                            suppressed: None,
                            definition: Some((*own).clone()),
                        },
                    );
                }
            }
        }
        for feature in &mut out.design.features {
            if let Some(state) = suppressed.get(&feature.id) {
                feature.suppressed = Some(Dimension::Literal(*state));
            }
            if let Some((definition, _)) = definitions.get(&feature.id) {
                feature.definition = (*definition).clone();
            }
        }
    }
    out
}

/// The value of each parameter of `scoped` in a configuration that resolves
/// `overrides`: its expression's, else its cache there.
fn held<'a>(
    overrides: &'a Overrides,
    scoped: &HashMap<&'a ParameterId, &'a DesignParameter>,
    design: &'a Design,
) -> HashMap<&'a ParameterId, ParameterValue> {
    let mut held = evaluations(overrides, scoped, &design.parameters, &design.programs);
    for (id, cache) in overrides.parameter_caches(&design.parameters, &design.programs) {
        held.entry(id).or_insert_with(|| cache.clone());
    }
    held
}

/// The parameters of `scoped` whose expression or value in the
/// configuration that resolves `stated` differs from their own, with their
/// Fusion text and value there: each that `stated` names, where it has
/// Fusion text and a value of its kind, and then each other one whose
/// expression evaluates otherwise once those take their values.
fn taken<'a>(
    overrides: &Overrides,
    scoped: &HashMap<&'a ParameterId, &'a DesignParameter>,
    design: &'a Design,
    tolerances: &Tolerances,
) -> Vec<Taken<'a>> {
    let names = scoped
        .values()
        .filter_map(|parameter| Some((&parameter.id, parameter.name.as_ref()?.as_str())))
        .collect::<HashMap<_, _>>();
    let vocabulary = super::Vocabulary::new(scoped.values().copied());
    let differs = |parameter: &DesignParameter, value: &Option<ParameterValue>| {
        let typed = |value: &Option<ParameterValue>| {
            value
                .as_ref()
                .map(|value| CellValue::stated(value, parameter.kind.as_ref()))
        };
        match (typed(value), typed(&parameter.value)) {
            (Some(Some(now)), Some(Some(then))) => !agree(&now, &then, tolerances),
            _ => value != &parameter.value,
        }
    };
    let stated = &overrides.parameters;
    let values = held(overrides, scoped, design);
    let mut taken = Vec::new();
    for (id, over) in stated {
        let Some((&id, &parameter)) = scoped.get_key_value(id) else {
            continue;
        };
        let expression = match (&over.expression, &parameter.definition) {
            (Some(stated), ParameterDefinition::Expression(own)) if stated != own => {
                Some(stated.clone())
            }
            (Some(_), ParameterDefinition::Expression(_)) | (None, _) => None,
            (Some(_), _) => continue,
        };
        let value = values.get(id).cloned();
        if expression.is_none() && !differs(parameter, &value) {
            continue;
        }
        let text = match &expression {
            Some(expression) => {
                let Some(text) = spelled(expression, &names)
                    .filter(|text| &vocabulary.expression(text, parameter) == expression)
                else {
                    continue;
                };
                Some(text)
            }
            None => None,
        };
        let own = match &value {
            Some(value) => match CellValue::stated(value, parameter.kind.as_ref()) {
                Some(own) => Some(own),
                None => continue,
            },
            None => None,
        };
        taken.push(Taken {
            id,
            expression,
            value,
            own: Own {
                expression: text,
                value: own,
            },
        });
    }
    let applied = taken
        .iter()
        .map(|taken| (taken.id.clone(), stated[taken.id].clone()))
        .collect();
    let applied = Overrides {
        parameters: applied,
        ..Overrides::default()
    };
    let base = Overrides::default();
    let evaluations =
        |overrides| evaluations(overrides, scoped, &design.parameters, &design.programs);
    let (after, before) = (evaluations(&applied), evaluations(&base));
    let mut dependents = scoped
        .iter()
        .filter(|(id, _)| !stated.contains_key(**id))
        .collect::<Vec<_>>();
    dependents.sort_by_key(|(id, _)| **id);
    for (id, parameter) in dependents {
        let (Some(now), Some(then)) = (after.get(*id), before.get(*id)) else {
            continue;
        };
        let (Some(own), Some(previous)) = (
            CellValue::stated(now, parameter.kind.as_ref()),
            CellValue::stated(then, parameter.kind.as_ref()),
        ) else {
            continue;
        };
        if agree(&own, &previous, tolerances) {
            continue;
        }
        taken.push(Taken {
            id,
            expression: None,
            value: Some(now.clone()),
            own: Own {
                expression: None,
                value: Some(own),
            },
        });
    }
    taken
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use cadmpeg_ir::design::configuration::{DesignConfiguration, FeatureStateOverride, Overrides};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ids::ConfigurationId;
    use cadmpeg_ir::CadIr;
    use cadmpeg_test_support::design::{cube_with_extrusion, feature, feature_id};

    use super::rebased_features;

    fn push(
        ir: &mut CadIr,
        key: &str,
        parent: Option<&str>,
        suppressed: Option<bool>,
    ) -> ConfigurationId {
        let id = |key: &str| {
            ConfigurationId::mint(format!("synthetic:test:configuration#{key}")).expect("id")
        };
        let mut overrides = Overrides::default();
        if suppressed.is_some() {
            overrides.features.insert(
                feature_id("Boss"),
                FeatureStateOverride {
                    suppressed,
                    definition: None,
                },
            );
        }
        ir.design.configurations.push(DesignConfiguration {
            unstated: None,
            id: id(key),
            scope: ir.design.scopes[0].definition.clone(),
            name: None,
            position: None,
            parent: parent.map(id),
            comment: None,
            overrides,
            active_arrangements: BTreeSet::new(),
            materials: Vec::new(),
            native_ref: None,
        });
        id(key)
    }

    #[test]
    fn a_suppression_of_the_active_configuration_becomes_the_base() {
        let mut ir = cube_with_extrusion();
        let active = push(&mut ir, "active", None, Some(true));
        for (key, parent, suppressed) in [
            ("child", Some("active"), None),
            ("plain", None, None),
            ("stated", None, Some(true)),
        ] {
            push(&mut ir, key, parent, suppressed);
        }
        let scope = ir.design.scopes[0].definition.clone();
        assert!(rebased_features(&ir).is_none());
        ir.design.scopes[0].active_configuration = Some(active);

        let mut out = rebased_features(&ir).expect("rebased");
        for configuration in &ir.design.configurations {
            let state = |ir: &CadIr| {
                ir.configured_feature_states(&scope, &configuration.id)
                    .expect("states")[&feature_id("Boss")]
                    .suppressed
                    .unwrap_or(false)
            };
            assert_eq!(state(&out), state(&ir), "{}", configuration.id);
        }
        assert!(out.design.configurations[0].overrides.features.is_empty());
        assert_eq!(
            feature(&mut out, "Boss").suppressed,
            Some(Dimension::Literal(true))
        );
        assert!(rebased_features(&out).is_none());
    }

    #[test]
    fn a_definition_of_the_active_configuration_becomes_the_base() {
        let mut ir = cube_with_extrusion();
        let previous = feature(&mut ir, "Boss").definition.clone();
        let sketch = feature(&mut ir, "Rectangle").definition.clone();
        let active = push(&mut ir, "active", None, Some(false));
        ir.design.configurations[0]
            .overrides
            .features
            .get_mut(&feature_id("Boss"))
            .expect("override")
            .definition = Some(sketch.clone());
        push(&mut ir, "plain", None, None);
        ir.design.scopes[0].active_configuration = Some(active);

        let mut out = rebased_features(&ir).expect("rebased");
        assert_eq!(feature(&mut out, "Boss").definition, sketch);
        let other = &out.design.configurations[1].overrides.features[&feature_id("Boss")];
        assert_eq!(other.definition.as_ref(), Some(&previous));
        assert_eq!(other.suppressed, None);
    }
}
