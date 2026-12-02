// SPDX-License-Identifier: Apache-2.0
//! Bind component-local construction history to neutral product definitions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation, SketchFeatureBinding};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::{
    document::Model,
    features::FeatureId,
    ids::{BodyId, ProductDefinitionId},
    report::loss::LossNote,
    sketches::SketchId,
};

use super::feature_project::scope_order::ComponentHistoryNamespace;
use super::sketches::Sketches;
use crate::design::feature_project::scope_order::ScopeHistoryGraph;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::{ids::native_stream, loss::F3dLossCode, native::F3dNative};

mod inputs;

/// Loss reason when two Sketch scopes in different definitions bind one
/// unlisted sketch.
const CLUSTER_CONFLICT: &str =
    "another Sketch scope in a different product definition binds the same unlisted sketch";

/// A feature of a timeline, with the definition that owns it.
struct Owned {
    /// The position of the scope in its arena.
    scope: usize,
    id: FeatureId,
    owner: Option<ProductDefinitionId>,
    outputs: Vec<BodyId>,
    /// The id that names the sketch of a Sketch scope as a planar sketch.
    placed: Option<SketchId>,
    /// The planar sketch of a Sketch scope.
    sketch: Option<SketchId>,
    /// Whether the definition owns a part of the stored outputs only.
    partial: bool,
}

/// Where the sketches of a document are listed, and the definitions that its
/// records can name.
struct Sources<'a> {
    sketches: &'a Sketches,
    definitions: &'a [ProductDefinition],
    bodies: &'a [Body],
    /// The definition whose collection lists a sketch.
    listed: &'a BTreeMap<SketchId, ProductDefinitionId>,
    implicit_roots: &'a BTreeSet<ProductDefinitionId>,
}

/// State on each scope of `native` the definition that owns its feature, and
/// keep the output bodies that the definition owns.
pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    native: &mut F3dNative,
    sketches: &Sketches,
    parameters: &[super::parameters::Parameter],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let components = super::decode::components::decode_local_components(
        scan,
        &native.design_component_naming_spaces,
    )?;
    let implicit_roots = components
        .values()
        .filter_map(|stream| {
            stream
                .root_component
                .and_then(|root| stream.roots.get(&root))
                .or_else(|| {
                    if stream.roots.len() == 1 {
                        stream.roots.values().next()
                    } else {
                        None
                    }
                })
        })
        .map(|root| crate::ids::neutral_component_id(&root.context_uuid))
        .collect();
    let listed = super::decode::sketch_owners::read(
        ctx,
        scan,
        native,
        sketches,
        &super::decode::sketch_owners::Components {
            streams: &components,
            definitions: &ir.model.product_definitions,
            implicit_roots: &implicit_roots,
        },
        losses,
    )?;
    let sources = Sources {
        sketches,
        definitions: &ir.model.product_definitions,
        bodies: &ir.geometry.bodies,
        listed: &listed,
        implicit_roots: &implicit_roots,
    };
    let owned = read(native, &sources, parameters, losses)?;
    state(&owned, &mut native.design_parameter_scopes);
    let owned_ids = owned
        .iter()
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    let mut records = HashMap::new();
    for record in &native.design_parameters {
        records.entry(record.id.as_str()).or_insert(record);
    }
    let mut owners = HashMap::new();
    for owner in &native.design_parameter_owners {
        owners
            .entry((native_stream(owner.id()), owner.record_index()))
            .or_insert(owner);
    }
    for parameter in parameters.iter().filter(|parameter| {
        parameter
            .owner
            .feature()
            .is_none_or(|owner| !owned_ids.contains(owner))
    }) {
        let Some(record) = records.get(parameter.record.as_str()) else {
            continue;
        };
        let record_index = record
            .owner_record_index()
            .and_then(|owner| owners.get(&(native_stream(&record.id), owner)))
            .map_or(record.record_index, |owner| owner.scope_record_index());
        resolve(native, &sources, losses, &record.id, record_index);
    }
    Ok(())
}

fn state(owned: &[Owned], scopes: &mut [DesignParameterScope]) {
    let document = crate::ids::archive_product_definition_id();
    for scope in scopes.iter_mut() {
        scope.product_owner = None;
    }
    for feature in owned {
        let scope = &mut scopes[feature.scope];
        scope.product_owner = feature.owner.as_ref().map(|owner| {
            if *owner == document {
                DesignScopeOwner::Document
            } else {
                DesignScopeOwner::Component(owner.clone())
            }
        });
        if feature.partial {
            let kept = &feature.outputs;
            scope.output_bodies.retain(|body| kept.contains(body));
        }
    }
}

/// The features of the timelines of `native`, in the order of their ids.
fn features(native: &F3dNative, sketches: &Sketches) -> Vec<Owned> {
    let scopes = &native.design_parameter_scopes;
    let timelines = &native.design_feature_timelines;
    let ordinals = super::features::ordinals(scopes, timelines);
    let mut placed = super::features::read(
        scopes,
        &ordinals,
        &native.design_sketch_placements,
        &mut Vec::new(),
    )
    .into_iter()
    .filter_map(|feature| Some((feature.scope.id.as_str(), feature.sketch?.0)))
    .collect::<HashMap<_, _>>();
    let planar = sketches
        .planar
        .iter()
        .map(|sketch| &sketch.id)
        .collect::<HashSet<_>>();
    let positions = scopes
        .iter()
        .enumerate()
        .map(|(position, scope)| (scope.id.as_str(), position))
        .collect::<HashMap<_, _>>();
    let mut features =
        super::stored_results::read(scopes, timelines, &ordinals, &native.design_body_bindings)
            .into_iter()
            .map(|producer| {
                let placed = placed.remove(producer.scope.id.as_str());
                Owned {
                    scope: positions[producer.scope.id.as_str()],
                    id: producer.id,
                    owner: None,
                    outputs: producer
                        .results
                        .unwrap_or_else(|| producer.scope.output_bodies.clone()),
                    sketch: placed.clone().filter(|sketch| planar.contains(sketch)),
                    placed,
                    partial: false,
                }
            })
            .collect::<Vec<_>>();
    features.sort_by(|left, right| left.id.cmp(&right.id));
    features
}

/// The features of `native` with their owners.
fn read(
    native: &F3dNative,
    sources: &Sources<'_>,
    parameters: &[super::parameters::Parameter],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Owned>, CodecError> {
    let mut features = features(native, sources.sketches);
    let timeline = features
        .iter()
        .map(|feature| feature.scope)
        .collect::<BTreeSet<_>>();
    let mut owners = timeline
        .into_iter()
        .map(|position| {
            let scope = &native.design_parameter_scopes[position];
            let owner = resolve(native, sources, losses, &scope.id, scope.record_index);
            (position, owner)
        })
        .collect::<HashMap<_, _>>();
    let member_root = crate::ids::archive_product_definition_id();
    let held = sources
        .definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .collect::<HashSet<_>>();
    let unowned = sources
        .bodies
        .iter()
        .map(|body| &body.id)
        .filter(|body| !held.contains(body))
        .collect::<BTreeSet<_>>();
    let unadmitted = native
        .design_body_bindings
        .iter()
        .filter(|binding| binding.component_owner.is_none())
        .filter_map(|binding| binding.body.as_ref())
        .collect::<BTreeSet<_>>();
    let mut moved = Vec::new();
    let mut claimed = HashMap::new();
    for (index, feature) in features.iter_mut().enumerate() {
        feature.owner = owners.remove(&feature.scope).flatten();
        let owned_bodies = feature.owner.as_ref().and_then(|owner| {
            sources
                .definitions
                .iter()
                .find(|definition| definition.id == *owner)
                .map(|definition| definition.bodies.iter().collect::<BTreeSet<_>>())
                .or_else(|| (*owner == member_root).then(|| unowned.clone()))
        });
        if let Some(owned_bodies) = owned_bodies {
            let outputs = &feature.outputs;
            let retained = outputs
                .iter()
                .filter(|body| owned_bodies.contains(body))
                .cloned()
                .collect::<Vec<_>>();
            // A feature can place its result bodies in another component than
            // the one whose naming space holds its scope. When one product
            // definition owns every output body, that definition owns the
            // feature.
            let output_owner = if retained.len() == outputs.len() {
                None
            } else {
                let mut holders = sources.definitions.iter().filter(|definition| {
                    outputs.iter().all(|body| definition.bodies.contains(body))
                });
                match (holders.next(), holders.next()) {
                    (Some(holder), None) => Some(holder.id.clone()),
                    _ => None,
                }
            };
            if let Some(holder) = output_owner {
                feature.owner = Some(holder.clone());
                moved.push((index, holder));
            } else if retained.len() != outputs.len()
                && outputs.iter().any(|body| unadmitted.contains(body))
            {
                losses.push(F3dLossCode::ScopeOutputOwnerUnresolved.note(format!(
                    "Feature {} retains all output body links; its product ownership is unresolved because output body membership is unadmitted.",
                    feature.id
                )));
                feature.owner = None;
            } else if retained.len() != outputs.len() {
                losses.push(F3dLossCode::ScopeOutputOwnerMismatch.note(format!(
                    "Feature {} has {} output body link(s) outside its product definition; those links remain native.",
                    feature.id, outputs.len() - retained.len()
                )));
                feature.outputs = retained;
                feature.partial = true;
            }
        }
        let Some((sketch, cluster)) = feature.sketch.clone().zip(feature.owner.clone()) else {
            continue;
        };
        // The sketch collection links a sketch to its component by an explicit
        // reference; the entity-id cluster of the Sketch scope is positional.
        // A listed sketch belongs to the Sketch feature that binds it,
        // whichever cluster holds the scope. The first cluster to claim an
        // unlisted sketch keeps it.
        match sources.listed.get(&sketch) {
            Some(holder) => feature.owner = Some(holder.clone()),
            None => {
                let first = claimed.entry(sketch).or_insert_with(|| cluster.clone());
                if *first != cluster {
                    losses.push(F3dLossCode::ScopeSketchOwnerMismatch.note(format!(
                        "Feature {} cannot own its sketch: {CLUSTER_CONFLICT}; the sketch binding remains native.", feature.id
                    )));
                    feature.sketch = None;
                }
            }
        }
    }
    if !moved.is_empty() {
        let inputs = inputs::read(native, sources.sketches, &features, parameters)?;
        follow_consumed_inputs(&mut features, native, &inputs, moved, sources.listed);
    }
    Ok(features)
}

/// Moves the inputs a feature consumes to the definition its outputs moved
/// it to, so that definition's history replays on its own.
///
/// An input moves only when it produces no body and every feature that
/// consumes it already belongs to the new definition. The captured bodies of a
/// base feature keep their component, and so does a sketch that a collection of
/// another definition lists: the explicit collection reference outranks
/// consumption.
fn follow_consumed_inputs(
    features: &mut [Owned],
    native: &F3dNative,
    consumed: &[BTreeSet<usize>],
    mut moved: Vec<(usize, ProductDefinitionId)>,
    listed: &BTreeMap<SketchId, ProductDefinitionId>,
) {
    while let Some((feature, owner)) = moved.pop() {
        for &input in &consumed[feature] {
            let row = &features[input];
            let scope = &native.design_parameter_scopes[row.scope];
            if row.owner.as_ref() == Some(&owner)
                || !row.outputs.is_empty()
                || scope.kind() == DesignFeatureKind::BaseFeature
                || crate::records::feature::derived_base::is_derived_base(scope)
            {
                continue;
            }
            let elsewhere =
                |sketch: &SketchId| listed.get(sketch).is_some_and(|holder| *holder != owner);
            let all_consumers_moved = consumed.iter().zip(&*features).all(|(inputs, consumer)| {
                !inputs.contains(&input) || consumer.owner.as_ref() == Some(&owner)
            });
            if all_consumers_moved && !row.sketch.as_ref().is_some_and(elsewhere) {
                features[input].owner = Some(owner.clone());
                moved.push((input, owner.clone()));
            }
        }
    }
}

/// Copies the owners into the arenas of `model`.
fn arena(
    owned: &[Owned],
    listed: BTreeMap<SketchId, ProductDefinitionId>,
    native: &F3dNative,
    implicit_roots: &BTreeSet<ProductDefinitionId>,
    model: &mut Model,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let by_scope = owned
        .iter()
        .map(|feature| {
            let scope = &native.design_parameter_scopes[feature.scope];
            (scope.id.as_str(), feature)
        })
        .collect::<HashMap<_, _>>();
    for feature in &mut model.features {
        let row = feature
            .native_ref
            .as_deref()
            .and_then(|scope| by_scope.get(scope));
        feature.product_definition = row.and_then(|row| row.owner.clone());
        let Some(row) = row else {
            continue;
        };
        if row.partial {
            feature
                .evaluation
                .set_outputs(row.outputs.clone().try_into().map_err(CodecError::from)?);
        }
        if row.placed.is_some() && row.sketch.is_none() {
            if let FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(_)),
            }) = feature.evaluation.definition()
            {
                feature
                    .evaluation
                    .set_definition(FeatureDefinition::Operation(FeatureOperation::Sketch {
                        sketch: SketchFeatureBinding::Planar(None),
                    }));
            }
        }
    }
    let mut holders = listed;
    for feature in owned {
        if let Some((sketch, owner)) = feature.sketch.clone().zip(feature.owner.clone()) {
            holders.insert(sketch, owner);
        }
    }
    for definition in &mut model.product_definitions {
        definition.sketches = holders
            .iter()
            .filter(|(_, owner)| **owner == definition.id)
            .map(|(sketch, _)| sketch.clone())
            .collect();
    }
    parameters(native, implicit_roots, model, losses);
    Ok(())
}

/// Copies the owner of each parameter from its feature, or from the naming
/// space of its owner record where it has none.
fn parameters(
    native: &F3dNative,
    implicit_roots: &BTreeSet<ProductDefinitionId>,
    model: &mut Model,
    losses: &mut Vec<LossNote>,
) {
    let mut feature_definitions = HashMap::new();
    for feature in &model.features {
        feature_definitions
            .entry(&feature.id)
            .or_insert(&feature.product_definition);
    }
    let mut records = HashMap::new();
    for row in &native.design_parameters {
        records.entry(row.id.as_str()).or_insert(row);
    }
    let mut parameter_owners = HashMap::new();
    for row in &native.design_parameter_owners {
        parameter_owners
            .entry((native_stream(row.id()), row.record_index()))
            .or_insert(row);
    }
    let sources = Sources {
        sketches: &Sketches::default(),
        definitions: &model.product_definitions,
        bodies: &[],
        listed: &BTreeMap::new(),
        implicit_roots,
    };
    for parameter in &mut model.parameters {
        let inherited = parameter
            .owner
            .as_ref()
            .and_then(|owner| feature_definitions.get(owner));
        parameter.product_definition = match (inherited, parameter.native_ref.as_deref()) {
            (Some(inherited), _) => (*inherited).clone(),
            (None, native_ref) => native_ref
                .and_then(|id| records.get(id))
                .and_then(|record| {
                    let record_index = record
                        .owner_record_index()
                        .and_then(|owner| parameter_owners.get(&(native_stream(&record.id), owner)))
                        .map_or(record.record_index, |owner| owner.scope_record_index());
                    resolve(native, &sources, losses, &record.id, record_index)
                }),
        };
    }
}

fn resolve(
    native: &F3dNative,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
    id: &str,
    record_index: u32,
) -> Option<ProductDefinitionId> {
    let namespace = ScopeHistoryGraph::component_namespace_at(
        id,
        record_index,
        &native.design_component_naming_spaces,
    );
    let mut candidates = BTreeSet::new();
    match namespace {
        Some(ComponentHistoryNamespace::Component(record)) => {
            for space in &native.design_component_naming_spaces {
                if space.component_record_index == record
                    && native_stream(&space.id) == native_stream(id)
                {
                    let id = crate::ids::neutral_component_id(&space.context_uuid);
                    if sources
                        .definitions
                        .iter()
                        .any(|definition| definition.id == id)
                    {
                        candidates.insert(id);
                    } else if sources.implicit_roots.contains(&id) {
                        candidates.insert(crate::ids::archive_product_definition_id());
                    }
                }
            }
        }
        Some(ComponentHistoryNamespace::Aggregate) => {
            candidates.insert(crate::ids::archive_product_definition_id());
        }
        None => return None,
    }
    let owner: Option<ProductDefinitionId> = if candidates.len() == 1 {
        candidates.into_iter().next()
    } else {
        let cause = if candidates.is_empty() {
            "missing-definition"
        } else {
            "multiple-definitions"
        };
        losses.push(
            F3dLossCode::ScopeOwnerUnresolved
                .note(format!("Scope {id} product ownership unresolved: {cause}.")),
        );
        None
    };
    owner
}

/// Clears product owners that name a definition absent from the document.
///
/// Root-level design history names the archive member definition. F3Z merge
/// creates that definition for each external member at every decode depth; a
/// standalone document and the archive root have none, so their root-level
/// history has no product owner.
pub(crate) fn release_unbound(model: &mut Model) {
    let defined = model
        .product_definitions
        .iter()
        .map(|row| row.id.clone())
        .collect::<BTreeSet<_>>();
    for feature in &mut model.features {
        if feature
            .product_definition
            .as_ref()
            .is_some_and(|owner| !defined.contains(owner))
        {
            feature.product_definition = None;
        }
    }
    for parameter in &mut model.parameters {
        if parameter
            .product_definition
            .as_ref()
            .is_some_and(|owner| !defined.contains(owner))
        {
            parameter.product_definition = None;
        }
    }
}

#[cfg(test)]
mod tests;
