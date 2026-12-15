// SPDX-License-Identifier: Apache-2.0
//! The records of the states of configurations that are not active.
//!
//! Every `Config-N-Partition` decodes into one B-rep, so the model records
//! first name the bodies of every configuration. The current geometry holds
//! the active configuration's state alone (§5.5), and the design projection
//! states each other configuration's stored records in that configuration's
//! evaluation. [`retire`] then removes them from the geometry and the
//! appearance bindings on them, which a
//! model target cannot yet name in a state that is not current (interim,
//! §8), with one loss per configuration. The display tables bind to the
//! active configuration's faces only, so none names a retired record.
//! [`retire`] first keys a copy of the annotations of each record the delta
//! of a configuration's evaluation holds by that evaluation (§3.2), so a
//! retired record keeps them.
//!
//! A body that only the partition of a configuration that is not active
//! holds and that no evaluation states after [`retire`] has no position in
//! the model: no configuration record that the design states joins its
//! partition. [`drop_unstated`] removes it and the records only it reaches,
//! with a loss that names it, so that no stored body is current.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;

use cadmpeg_ir::annotations::{AnnotationKey, Annotations};
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::evaluation::{StateBase, StateDelta};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::AnnotationBuilder;

use crate::design_read::configurations::Configuration;
use crate::design_v11::states::{remove_records, topology_ids, unstated_records};
use crate::loss::{NamedCount, SldprtLossCode};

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
/// evaluations of configurations that are not active hold; the appearance
/// bindings on them, and the appearances only those bindings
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
    place_attributes_in_states(ir, retired, |configuration| Some(configuration));
    remove(
        ir,
        configurations,
        annotations,
        unknowns,
        retired,
        |configuration| format!("configuration {configuration}"),
        losses,
    );
}

/// The owner of a record that leaves the geometry.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    /// The configuration whose evaluation states it.
    Configuration(ConfigurationId),
    /// The partition, by its index, that holds it and that no stated
    /// configuration joins.
    Partition(usize),
}

/// Removes from the geometry the bodies of `stored`, by id with the index of
/// their partition, that the geometry still holds and that no product
/// definition lists, where a definition lists bodies: only the partitions of
/// configurations that are not active hold them. A body that the evaluation
/// of a configuration states leaves as in [`retire`]. A body that no
/// evaluation states leaves with the records only it reaches, and one loss
/// names each such body with its partition.
pub(super) fn drop_unstated(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    configurations: &mut [Configuration],
    annotations: &mut Annotations,
    unknowns: &mut [UnknownRecord],
    stored: &HashMap<BodyId, usize>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.product_definitions.is_empty() {
        return Ok(());
    }
    let listed = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            definition.bodies.iter().chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|entry| &entry.bodies),
            )
        })
        .chain(
            // The root definition lists the unproduced bodies of a design
            // scope once the design is final, so such a body stays.
            ir.design.scopes.iter().flat_map(|scope| &scope.unproduced),
        )
        .collect::<HashSet<_>>();
    let stated = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| {
            Some((
                evaluation.configuration.as_ref()?,
                evaluation.content.as_ref()?,
            ))
        })
        .flat_map(|(configuration, content)| {
            content
                .delta
                .records
                .bodies
                .iter()
                .map(move |body| (&body.id, configuration))
        })
        .collect::<HashMap<_, _>>();
    let mut leaving = Vec::new();
    let mut kept = Vec::new();
    for body in &ir.geometry.bodies {
        match stored.get(&body.id).filter(|_| !listed.contains(&body.id)) {
            Some(&partition) => leaving.push((
                body.id.clone(),
                stated
                    .get(&body.id)
                    .map_or(Owner::Partition(partition), |configuration| {
                        Owner::Configuration((*configuration).clone())
                    }),
            )),
            None => kept.push(body.id.clone()),
        }
    }
    if leaving.is_empty() {
        return Ok(());
    }
    let mut named = NamedCount::default();
    for (body, owner) in &leaving {
        if let Owner::Partition(partition) = owner {
            named.push(&format!("{} (Config-{partition}-Partition)", body.as_str()));
        }
    }
    if !named.is_empty() {
        losses.push(SldprtLossCode::ConfigStateUnstated.note(format!(
            "{} bodies that only the partitions of configurations that are not active hold \
             leave the geometry: no configuration record that the design states joins their \
             partition, so no evaluation states them and they are not current: {named}",
            named.count()
        )));
    }
    let bodies = leaving
        .iter()
        .map(|(body, _)| body.clone())
        .collect::<Vec<_>>();
    let gone = unstated_records(ctx, &ir.geometry, &bodies, &kept)?
        .into_iter()
        .filter_map(|(id, position)| Some((id, leaving.get(position)?.1.clone())))
        .collect::<BTreeMap<_, _>>();
    place_attributes_in_states(ir, &gone, |owner| match owner {
        Owner::Configuration(configuration) => Some(configuration),
        Owner::Partition(_) => None,
    });
    remove(
        ir,
        configurations,
        annotations,
        unknowns,
        &gone,
        |owner| match owner {
            Owner::Configuration(configuration) => format!("configuration {configuration}"),
            Owner::Partition(partition) => format!("partition Config-{partition}-Partition"),
        },
        losses,
    );
    Ok(())
}

/// Removes the `retired` geometry records, the appearance bindings on them
/// and the appearances only those bindings used, with one loss per owner
/// that `owner` names; their annotations and the unknown-record links to
/// them.
fn remove<V: Ord>(
    ir: &mut CadIr,
    configurations: &mut [Configuration],
    annotations: &mut Annotations,
    unknowns: &mut [UnknownRecord],
    retired: &BTreeMap<String, V>,
    owner: impl Fn(&V) -> String,
    losses: &mut Vec<LossNote>,
) {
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
        // Per owner: the bindings, and the face bindings whose colour the
        // face record states.
        let mut bindings = BTreeMap::<&V, (usize, usize)>::new();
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
            let configuration = owner(configuration);
            losses.push(
                SldprtLossCode::ConfigStatePresentationUnstated.note(format!(
                    "{configuration}: {count} appearance binding(s) on the records of \
                 its state are not stated, because a model target cannot name a state that is \
                 not current; {on_faces} of them state the colour that their face's record \
                 keeps."
                )),
            );
        }
    }
    remove_records(&mut ir.geometry, retired);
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

/// Targets each attribute on a `retired` record at the state of the
/// evaluation, based on `Empty`, of the configuration that `configuration`
/// gives for the record's owner.
fn place_attributes_in_states<V>(
    ir: &mut CadIr,
    retired: &BTreeMap<String, V>,
    configuration: impl Fn(&V) -> Option<&ConfigurationId>,
) {
    use cadmpeg_ir::design::refs::StateRef;
    let states = ir
        .design
        .evaluations
        .iter()
        .filter(|evaluation| {
            evaluation
                .content
                .as_ref()
                .is_some_and(|content| content.base == StateBase::Empty)
        })
        .filter_map(|evaluation| {
            let configuration = evaluation.configuration.clone()?;
            Some((
                configuration.clone(),
                StateRef {
                    configuration: Some(configuration),
                    of: evaluation.of.clone(),
                },
            ))
        })
        .collect::<BTreeMap<_, _>>();
    for attribute in &mut ir.model.attributes {
        if attribute.target.state.is_some() || attribute.target.path.is_some() {
            continue;
        }
        let Some(state) = attribute_target_id(&attribute.target.entity)
            .and_then(|id| retired.get(id))
            .and_then(&configuration)
            .and_then(|configuration| states.get(configuration))
        else {
            continue;
        };
        attribute.target.state = Some(state.clone());
    }
}

/// The id of the geometry record an attribute target names.
fn attribute_target_id(target: &cadmpeg_ir::attributes::AttributeTarget) -> Option<&str> {
    use cadmpeg_ir::attributes::AttributeTarget;
    match target {
        AttributeTarget::Body(id) => Some(id.as_str()),
        AttributeTarget::Face(id) => Some(id.as_str()),
        AttributeTarget::Shell(id) => Some(id.as_str()),
        AttributeTarget::Loop(id) => Some(id.as_str()),
        AttributeTarget::Coedge(id) => Some(id.as_str()),
        AttributeTarget::Edge(id) => Some(id.as_str()),
        AttributeTarget::Vertex(id) => Some(id.as_str()),
        AttributeTarget::Region(id) => Some(id.as_str()),
        AttributeTarget::Surface(id) => Some(id.as_str()),
        AttributeTarget::Curve(id) => Some(id.as_str()),
        AttributeTarget::Point(id) => Some(id.as_str()),
        _ => None,
    }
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
