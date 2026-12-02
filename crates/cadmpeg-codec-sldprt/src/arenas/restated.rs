// SPDX-License-Identifier: Apache-2.0
//! What the design states of the records of the old model arenas, for the
//! accounting of the CADIR write.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::{DesignConfiguration, MaterialRef};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::expr::{Expression, ExpressionToken};
use cadmpeg_ir::design::projection::restated::{restate_tree_nodes, NodeStatement, Restater};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::parameters::{
    ConfigurationEvaluation, DesignConfiguration as ModelConfiguration,
};
use cadmpeg_ir::features::ConfigurationId;

use crate::design_v11::Restating;

#[cfg(test)]
mod tests;

/// Records what `ir.design` states of the model records, with what the
/// projection says in `restating` of those it states under other identities.
pub(crate) fn fill(ir: &mut CadIr, restating: &Restating) {
    configurations(ir, &restating.parameter_cuts);
    let mut nodes = Vec::new();
    for container in &ir.design.containers {
        let Container::Ordered { id, folders, .. } = container else {
            continue;
        };
        for (folder, (record, members)) in folders.iter().zip(&restating.folders) {
            let statement = NodeStatement {
                members: members.clone(),
                name: folder.name.clone(),
                ..NodeStatement::default()
            };
            let by = Restater::Record(id.as_str().to_owned());
            nodes.push((record.clone(), by, statement));
        }
    }
    restate_tree_nodes(ir, nodes);
    for (constraint, point) in &restating.coincidences {
        let held = ir
            .model
            .sketch_constraints
            .iter()
            .find(|held| held.id == *constraint);
        let cut = held.into_iter().flat_map(|held| {
            [
                ("driving", held.driving.is_some()),
                ("native_ref", held.native_ref.is_some()),
            ]
        });
        let cut = cut
            .filter_map(|(field, stated)| stated.then_some(field))
            .collect::<Vec<_>>();
        let by = Restater::Record(point.as_str().to_owned());
        ir.model.restated_mut().record(constraint.as_str(), by, cut);
    }
}

/// States the model configuration fields each configuration leaves out, by
/// comparing the two records (§5.11). A configuration has no field for its
/// custom properties. Another configuration than the active one states what
/// differs from the active one's record only through its overrides and
/// materials, each override field covering only the field it states: a
/// parameter value through `value`, a parameter expression through an
/// `expression` that is the stored text, a feature's suppression through
/// `suppressed`, and its definition and dependencies through `definition`.
/// Its bodies are those of its stated state. The active configuration's
/// bodies are the current bodies. Each leaves out `ordinal` where
/// the model holds more than one configuration and their order by `ordinal`
/// is not the order by `position` of their design configurations (§2.2).
/// The native record its `native_ref` names holds the native slot. Each
/// compared configuration is recorded, also where it leaves out no field.
fn configurations(ir: &mut CadIr, parameter_cuts: &HashSet<ConfigurationId>) {
    let Some(scope) = ir.design.scopes.first() else {
        return;
    };
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|root| root.id == scope.definition);
    let current = root.map(|root| root.bodies.as_slice()).unwrap_or_default();
    let active = scope.active_configuration.as_ref();
    let model = ir
        .model
        .configurations
        .iter()
        .map(|configuration| (configuration.id.as_str(), configuration))
        .collect::<HashMap<_, _>>();
    let base = active.and_then(|active| model.get(active.as_str()).copied());
    let stated = ir
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.content.is_some())
        .filter_map(|evaluation| evaluation.configuration.as_ref())
        .collect::<HashSet<_>>();
    let ordered = ir.model.configurations.len() < 2 || {
        let positions = ir
            .design
            .configurations
            .iter()
            .filter_map(|design| Some((design.id.as_str(), design.position?)))
            .collect::<HashMap<_, _>>();
        let mut placed = ir
            .model
            .configurations
            .iter()
            .map(|model| Some((model.ordinal, *positions.get(model.id.as_str())?)))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        placed.sort_unstable();
        placed.len() == ir.model.configurations.len()
            && placed.windows(2).all(|pair| pair[0].1 < pair[1].1)
    };
    let mut restated = Vec::new();
    for design in &ir.design.configurations {
        let Some(own) = model.get(design.id.as_str()).copied() else {
            continue;
        };
        let mut cut = Vec::new();
        if !ordered {
            cut.push("ordinal");
        }
        if own.active != (active == Some(&design.id)) {
            cut.push("active");
        }
        if own.source_index.is_some() && design.native_ref.is_none() {
            cut.push("source_index");
        }
        if own.native_ref.as_ref().is_some_and(|native| {
            design
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                != Some(native)
        }) {
            cut.push("native_ref");
        }
        if !own.properties.is_empty() {
            cut.push("properties");
        }
        if own
            .name
            .as_deref()
            .is_some_and(|name| design.name.as_ref().map(NonBlankString::as_str) != Some(name))
        {
            cut.push("name");
        }
        let bodies_stated = match base {
            Some(base) if base.id == own.id => own
                .bodies
                .as_ref()
                .is_none_or(|bodies| bodies.iter().all(|body| current.contains(body))),
            _ => {
                own.bodies
                    .as_ref()
                    .is_none_or(cadmpeg_ir::features::selections::DistinctMembers::is_empty)
                    || stated.contains(&design.id)
            }
        };
        if !bodies_stated {
            cut.push("bodies");
        }
        if let Some(base) = base.filter(|base| base.id != own.id) {
            cut.extend(override_cut(design, own, base));
            if parameter_cuts.contains(&design.id) {
                cut.push("parameter_values");
            }
        }
        restated.push((design.id.as_str().to_owned(), cut));
    }
    for (id, cut) in restated {
        let by = Restater::Record(id.clone());
        ir.model.restated_mut().record(&id, by, cut);
    }
}

/// Whether `expression` is the stored expression text `text`: a source
/// expression of text tokens alone that spell it.
fn spells(expression: Option<&Expression>, text: &str) -> bool {
    let Some(Expression::Source { tokens, .. }) = expression else {
        return false;
    };
    let mut spelled = String::new();
    for token in tokens {
        let ExpressionToken::Text(part) = token else {
            return false;
        };
        spelled.push_str(part);
    }
    spelled == text
}

/// The fields of `own`, a configuration other than the active one `base`,
/// that differ from the active one's and that `design` does not state.
fn override_cut(
    design: &DesignConfiguration,
    own: &ModelConfiguration,
    base: &ModelConfiguration,
) -> Vec<&'static str> {
    let mut cut = BTreeSet::new();
    let material_stated = own.material == base.material
        || own.material.as_deref().is_some_and(|material| {
            design.materials.iter().any(|stated| {
                stated.target.is_none()
                    && matches!(&stated.material, MaterialRef::Named(name) if name.as_str() == material)
            })
        });
    if !material_stated {
        cut.insert("material");
    }
    let parameters = &design.overrides.parameters;
    let parameter = |id: &cadmpeg_ir::ParameterId| parameters.get(id);
    if own.parameter_overrides.iter().any(|(id, text)| {
        base.parameter_overrides.get(id) != Some(text)
            && !spells(
                parameter(id).and_then(|stated| stated.expression.as_ref()),
                text,
            )
    }) {
        cut.insert("parameter_overrides");
    }
    for (id, state) in &own.feature_states {
        let stated = design.overrides.features.get(id);
        let active = base.feature_states.get(id);
        let suppressed = state.evaluation.is_suppressed();
        let suppression_differs = active.map_or(suppressed, |active| {
            active.evaluation.is_suppressed() != suppressed
        });
        if suppression_differs && stated.and_then(|stated| stated.suppressed) != Some(suppressed) {
            cut.insert("feature_states");
        }
        let outputs = |evaluation: &ConfigurationEvaluation| match evaluation {
            ConfigurationEvaluation::Active { outputs } => Some(outputs.as_slice().to_vec()),
            ConfigurationEvaluation::Suppressed {} => None,
        };
        let outputs_differ = match (outputs(&state.evaluation), active) {
            (Some(own), Some(active)) => {
                outputs(&active.evaluation).is_some_and(|base| base != own)
            }
            (Some(own), None) => !own.is_empty(),
            (None, _) => false,
        };
        if outputs_differ {
            cut.insert("feature_states");
        }
        let definition_stated = stated.is_some_and(|stated| stated.definition.is_some());
        let definition_differs = active.is_none_or(|active| active.definition != state.definition);
        if definition_differs && !definition_stated {
            cut.insert("feature_states.definition");
            if !state.dependencies.is_empty() {
                cut.insert("feature_states.dependencies");
            }
        }
        if active.is_none_or(|active| active.dependencies != state.dependencies)
            && !definition_stated
        {
            cut.insert("feature_states.dependencies");
        }
    }
    cut.into_iter().collect()
}
