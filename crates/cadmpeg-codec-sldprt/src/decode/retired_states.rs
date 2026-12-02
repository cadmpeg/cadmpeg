// SPDX-License-Identifier: Apache-2.0
//! The records of the states of configurations that are not active.
//!
//! Every `Config-N-Partition` decodes into one B-rep, so the model records
//! first name the bodies of every configuration. The current geometry holds
//! the active configuration's state alone (§5.5), and the design projection
//! states each other configuration's stored records in that configuration's
//! evaluation. [`retire`] then removes them from the geometry, with what the
//! model says of them: the body membership, which the evaluation states; the
//! document feature outputs that name them, which state the current
//! geometry; the configuration feature-state outputs that name them, which
//! design states as no output; and the appearance bindings on them, which a
//! model target cannot yet name in a state that is not current (interim,
//! §8), with one loss per configuration. The display tables bind to the
//! active configuration's faces only, so none names a retired record.
//! [`retire`] first keys a copy of the annotations of each record the delta
//! of a configuration's evaluation holds by that evaluation (§3.2), so a
//! retired record keeps them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::annotations::{AnnotationKey, Annotations};
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::evaluation::{StateBase, StateDelta};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::parameters::ConfigurationEvaluation;
use cadmpeg_ir::features::ConfigurationId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::AnnotationBuilder;

use crate::design_read::configurations::Configuration;
use crate::design_v11::states::{remove_records, topology_ids};
use crate::loss::SldprtLossCode;

/// Annotates each record of the delta of each evaluation based on `Empty`
/// as the geometry record of the same id is annotated, under the record's
/// key in that evaluation. The delta of a state between features decodes
/// from a replayed transmit and carries its own annotations.
fn annotate_state_records(ir: &CadIr, annotations: &mut Annotations) {
    for evaluation in &ir.design.evaluations {
        let Some(content) = evaluation
            .content
            .as_ref()
            .filter(|content| content.base == StateBase::Empty)
        else {
            continue;
        };
        topology_ids(&content.delta.records, |id| {
            annotations.copy_entity(id, AnnotationKey::in_delta(&evaluation.id, id));
        });
    }
}

/// Annotates each record of each evaluation's delta under its key in that
/// evaluation, then removes the `retired` geometry records, which the
/// evaluations of configurations that are not active hold, with every model
/// reference to them: [`retire_model`]; the appearance bindings on them, and the appearances only those bindings
/// used, with one loss per configuration; their annotations and the
/// unknown-record links to them.
pub(super) fn retire(
    ir: &mut CadIr,
    configurations: &mut [Configuration],
    annotations: &mut Annotations,
    unknowns: &mut [UnknownRecord],
    retired: &BTreeMap<String, ConfigurationId>,
    losses: &mut Vec<LossNote>,
) {
    annotate_state_records(ir, annotations);
    if retired.is_empty() {
        return;
    }
    let gone = |id: &str| retired.contains_key(id);
    for configuration in configurations {
        if configuration
            .bodies
            .as_deref()
            .is_some_and(|bodies| bodies.iter().any(|body| gone(body.as_str())))
        {
            configuration.bodies = None;
        }
    }
    let mut dropped = BTreeSet::new();
    let mut unbound = BTreeSet::new();
    {
        let colours = ir
            .geometry
            .faces
            .iter()
            .filter_map(|face| Some((face.id.as_str(), face.color?)))
            .collect::<HashMap<_, _>>();
        let base_colours = ir
            .model
            .appearances
            .iter()
            .map(|appearance| (&appearance.id, appearance.base_color))
            .collect::<HashMap<_, _>>();
        // Per configuration: the bindings, and the face bindings whose colour
        // the face record states.
        let mut bindings = BTreeMap::<&ConfigurationId, (usize, usize)>::new();
        for binding in &ir.model.appearance_bindings {
            let Some((id, configuration)) =
                target_id(&binding.target.entity).and_then(|id| Some((id, retired.get(id)?)))
            else {
                continue;
            };
            let on_face = matches!(binding.target.entity, AppearanceTarget::Face(_))
                && colours.get(id).is_some_and(|colour| {
                    base_colours.get(&binding.appearance).copied().flatten() == Some(*colour)
                });
            let counts = bindings.entry(configuration).or_default();
            counts.0 += 1;
            counts.1 += usize::from(on_face);
            dropped.insert(binding.id.as_str().to_owned());
            unbound.insert(binding.appearance.clone());
        }
        for (configuration, (count, on_faces)) in bindings {
            losses.push(
                SldprtLossCode::ConfigStatePresentationUnstated.note(format!(
                "configuration {configuration}: {count} appearance binding(s) on the records of \
                 its state are not stated, because a model target cannot name a state that is \
                 not current; {on_faces} of them state the colour that their face's record \
                 keeps."
            )),
            );
        }
    }
    retire_model(ir, retired);
    ir.model
        .appearance_bindings
        .retain(|binding| !dropped.contains(binding.id.as_str()));
    for binding in &ir.model.appearance_bindings {
        unbound.remove(&binding.appearance);
    }
    ir.model.appearances.retain(|appearance| {
        let only_dropped = unbound.contains(&appearance.id);
        if only_dropped {
            dropped.insert(appearance.id.as_str().to_owned());
        }
        !only_dropped
    });

    for record in unknowns.iter_mut() {
        record
            .links_mut()
            .retain(|link| !gone(link) && !dropped.contains(link));
    }
    let mut keep = |id: &str| !gone(id) && !dropped.contains(id);
    annotations.retain_provenance(&mut keep);
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    builder.retain_exactness(keep);
    *annotations = builder.build();
}

/// The id of the geometry record an appearance target names.
fn target_id(target: &AppearanceTarget) -> Option<&str> {
    match target {
        AppearanceTarget::Body(id) => Some(id.as_str()),
        AppearanceTarget::Face(id) => Some(id.as_str()),
        AppearanceTarget::Edge(id) => Some(id.as_str()),
        AppearanceTarget::Vertex(id) => Some(id.as_str()),
        AppearanceTarget::Surface(id) => Some(id.as_str()),
        AppearanceTarget::Curve(id) => Some(id.as_str()),
        AppearanceTarget::Point(id) => Some(id.as_str()),
        AppearanceTarget::Occurrence(_)
        | AppearanceTarget::Definition(_)
        | AppearanceTarget::Tessellation(_)
        | AppearanceTarget::TriangleGroup { .. }
        | AppearanceTarget::Record { .. }
        | AppearanceTarget::Unresolved => None,
    }
}

/// Removes the `retired` geometry records from `ir.geometry`, the feature
/// outputs and configuration feature-state outputs that name them, and the
/// body list of each configuration whose bodies they are, since its
/// evaluation states them.
fn retire_model(ir: &mut CadIr, retired: &BTreeMap<String, ConfigurationId>) {
    let gone = |id: &str| retired.contains_key(id);
    remove_records(&mut ir.geometry, retired);
    for feature in &mut ir.model.features {
        if feature
            .evaluation
            .outputs()
            .iter()
            .any(|body| gone(body.as_str()))
        {
            let kept = feature
                .evaluation
                .outputs()
                .iter()
                .filter(|body| !gone(body.as_str()))
                .cloned()
                .collect();
            feature.evaluation.set_outputs(kept);
        }
    }
    for configuration in &mut ir.model.configurations {
        if configuration
            .bodies
            .as_deref()
            .is_some_and(|bodies| bodies.iter().any(|body| gone(body.as_str())))
        {
            configuration.bodies = None;
        }
        for state in configuration.feature_states.values_mut() {
            if let ConfigurationEvaluation::Active { outputs } = &mut state.evaluation {
                outputs.retain(|body| !gone(body.as_str()));
            }
        }
    }
}

/// The state the design stores for the configuration of the history record
/// `native_ref`: the delta (its records and names) of its evaluation based on
/// `Empty`.
pub(crate) fn stored_state<'a>(
    ir: &'a CadIr,
    native_ref: &str,
) -> Option<(&'a ConfigurationId, &'a StateDelta)> {
    let design = ir.design.configurations.iter().find(|design| {
        design
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(native_ref)
    })?;
    ir.design.evaluations.iter().find_map(|evaluation| {
        let content = evaluation.content.as_ref()?;
        (evaluation.configuration.as_ref() == Some(&design.id) && content.base == StateBase::Empty)
            .then_some((&design.id, &content.delta))
    })
}

#[cfg(test)]
mod tests;
