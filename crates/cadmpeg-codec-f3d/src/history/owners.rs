// SPDX-License-Identifier: Apache-2.0
//! Bind component-local construction history to neutral product definitions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::{
    design::ids::{FeatureId, SketchId},
    ids::{BodyId, ProductDefinitionId},
    report::loss::LossNote,
};

use crate::design::components::HistoryPairOwner;
use crate::design::decode::{
    components::{decode_local_components, StreamComponents},
    meta::registers_several_components,
    scopes::component_context,
    sketch_owners,
};
use crate::design::features;
use crate::design::parameters::Parameter;
use crate::design::sketches::Sketches;
use crate::design::stored_results;
use crate::history::face_resolution::historical_brep_source;
use crate::history::scope_graph::{sole_component, ComponentHistoryNamespace, ScopeHistoryGraph};
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::{
    ids::{native_scope_matches, native_stream},
    loss::F3dLossCode,
    native::F3dNative,
};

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
    /// The output body that an `UnStitch` scope consumes.
    consumed: Option<BodyId>,
    /// The output bodies that a record of the scope names.
    recorded: Vec<BodyId>,
    /// Whether the owner collection of the scope states the owner.
    stated: bool,
    /// Whether every body that the feature changes is outside the current
    /// model, and the history of these bodies gives the owner.
    changes_history: bool,
}

/// What the owners of the features read beside the native records.
pub(crate) struct AttachInputs<'a> {
    pub(crate) sketches: &'a Sketches,
    pub(crate) parameters: &'a [Parameter],
    /// The ASM history of each parameter scope that binds one, by scope id.
    pub(crate) scope_histories: &'a HashMap<String, String>,
    /// The scopes that make or change bodies of which none is active, by scope
    /// id.
    pub(crate) inactive_outputs: &'a BTreeSet<String>,
    /// The owner of each history-only body-map pair, by pair id.
    pub(crate) history_owners: &'a HashMap<String, HistoryPairOwner>,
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
    /// What the owner collection of each scope names, by scope id.
    components: &'a HashMap<String, StoredOwner>,
    /// The owner of the history that a scope changes, by scope id.
    changed: &'a BTreeMap<String, HistoryOwner>,
}

/// The component that the owner collection of a scope names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoredOwner {
    /// The component of the naming space with this root entity.
    Component(u64),
    /// The component of this definition record, which binds no naming space.
    Unbound(u32),
    /// The root component, whose definition record binds no naming space.
    Root(u32),
    /// None, or one that no record of the stream tells apart.
    Unnamed,
}

/// Whether an owner collection names a component.
fn names_component(stored: Option<&StoredOwner>) -> bool {
    matches!(
        stored,
        Some(StoredOwner::Component(_) | StoredOwner::Unbound(_) | StoredOwner::Root(_))
    )
}

/// The definition that owns every body of one history.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryOwner {
    definition: ProductDefinitionId,
    /// Whether the entity cluster of a body gives its owner.
    clustered: bool,
}

/// The definition that the model states for `definition`, an owner that the pair
/// owner `owner` gives. The document stands for a root component that the model
/// does not hold.
fn modelled<'a>(
    owner: &HistoryPairOwner,
    definition: &'a ProductDefinitionId,
    definitions: &[ProductDefinition],
    document: &'a ProductDefinitionId,
) -> &'a ProductDefinitionId {
    let held = definitions.iter().any(|held| held.id == *definition);
    if !held && owner.root_component.as_ref() == Some(definition) {
        document
    } else {
        definition
    }
}

/// The owner of the history whose state each scope of `inactive_outputs`
/// changes, by scope id. The Design body map gives the bodies of the BREP blob
/// that holds the history, and one of them at least is history-only. The
/// document stands for a component of `implicit_roots` that has no definition.
fn changed_histories(
    native: &F3dNative,
    definitions: &[ProductDefinition],
    implicit_roots: &BTreeSet<ProductDefinitionId>,
    inputs: &AttachInputs<'_>,
) -> BTreeMap<String, HistoryOwner> {
    if definitions.len() < 2
        || !native
            .design_body_bindings
            .iter()
            .any(|binding| binding.history_only)
    {
        return BTreeMap::new();
    }
    let mut holders = HashMap::<&BodyId, Option<&ProductDefinitionId>>::new();
    for definition in definitions {
        for body in &definition.bodies {
            holders
                .entry(body)
                .and_modify(|holder| *holder = holder.filter(|held| **held == definition.id))
                .or_insert(Some(&definition.id));
        }
    }
    let document = crate::ids::archive_product_definition_id();
    let mut blobs = HashMap::<(&str, &str), BlobOwner<'_>>::new();
    for binding in &native.design_body_bindings {
        let (Some(stream), Some(blob)) = (
            native_stream(binding.id()),
            binding.blob_name().strip_prefix("BREP."),
        ) else {
            continue;
        };
        let stated = inputs
            .history_owners
            .get(binding.id().as_str())
            .filter(|_| binding.history_only);
        let container = stated.and_then(|owner| owner.container_owner.as_ref());
        let definition = if binding.history_only {
            stated.and_then(|owner| {
                let definition = container.or(owner.definition.as_ref())?;
                Some(modelled(owner, definition, definitions, &document))
            })
        } else {
            binding
                .body
                .as_ref()
                .and_then(|body| holders.get(body).copied().flatten())
        };
        let blob = blobs.entry((stream, blob)).or_insert(BlobOwner {
            definition,
            history_only: false,
            clustered: false,
        });
        blob.definition = blob.definition.filter(|held| Some(*held) == definition);
        blob.history_only |= binding.history_only;
        blob.clustered |= binding.history_only && container.is_none();
    }
    native
        .design_parameter_scopes
        .iter()
        .filter(|scope| inputs.inactive_outputs.contains(&scope.id))
        .filter(|scope| {
            scope
                .history_state_id()
                .zip(scope.previous_history_state_id())
                .is_some_and(|(state, previous)| state != previous)
        })
        .filter_map(|scope| {
            let history = inputs.scope_histories.get(&scope.id)?;
            let blob = historical_brep_source(history)?;
            let owner = blobs
                .get(&(native_stream(&scope.id)?, blob))
                .filter(|owner| owner.history_only)?;
            let definition = owner.definition?;
            let defined = definitions.iter().any(|held| held.id == *definition);
            Some((
                scope.id.clone(),
                HistoryOwner {
                    definition: if !defined && implicit_roots.contains(definition) {
                        crate::ids::archive_product_definition_id()
                    } else {
                        definition.clone()
                    },
                    clustered: owner.clustered,
                },
            ))
        })
        .collect()
}

/// What the body-map pairs of one BREP blob state about its owner.
struct BlobOwner<'a> {
    /// The definition that owns the body of every pair.
    definition: Option<&'a ProductDefinitionId>,
    /// Whether a pair is history-only.
    history_only: bool,
    /// Whether the entity cluster gives the owner of a history-only pair.
    clustered: bool,
}

/// State on each scope of `native` the definition that owns its feature, and
/// keep the output bodies that the definition owns.
pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    native: &mut F3dNative,
    inputs: &AttachInputs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let AttachInputs {
        sketches,
        parameters,
        scope_histories,
        ..
    } = *inputs;
    let components = decode_local_components(scan, &native.design_component_naming_spaces)?;
    let implicit_roots = components
        .values()
        .filter_map(StreamComponents::root)
        .map(|root| crate::record_ids::neutral_component_id(&root.context_uuid))
        .collect();
    let listed = sketch_owners::read(
        ctx,
        scan,
        native,
        sketches,
        &sketch_owners::Components {
            streams: &components,
            definitions: &ir.model.product_definitions,
            implicit_roots: &implicit_roots,
        },
        losses,
    )?;
    let owning_components = stored_owners(
        component_context::scope_components(
            scan,
            &native.design_parameter_scopes,
            &native.design_types,
        )?,
        &components,
        native,
    );
    let changed = changed_histories(
        native,
        &ir.model.product_definitions,
        &implicit_roots,
        inputs,
    );
    let sources = Sources {
        sketches,
        definitions: &ir.model.product_definitions,
        bodies: &ir.geometry.bodies,
        listed: &listed,
        implicit_roots: &implicit_roots,
        components: &owning_components,
        changed: &changed,
    };
    let owned = read(native, &sources, parameters, scope_histories, losses)?;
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
        resolve(native, &sources, losses, &record.id, record_index, None);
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
    let ordinals = features::ordinals(scopes, timelines);
    let mut placed = features::read(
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
        stored_results::read(scopes, timelines, &ordinals, &native.design_body_bindings)
            .into_iter()
            .map(|producer| {
                let placed = placed.remove(producer.scope.id.as_str());
                let outputs = producer
                    .results
                    .clone()
                    .unwrap_or_else(|| producer.scope.output_bodies.clone());
                let consumed = consumed_body(native, producer.scope)
                    .filter(|consumed| outputs.iter().any(|body| body != *consumed))
                    .cloned();
                let recorded = if producer.results.is_some() || producer.history_bindings.is_some()
                {
                    outputs.clone()
                } else {
                    combine_results(native, producer.scope)
                };
                Owned {
                    scope: positions[producer.scope.id.as_str()],
                    id: producer.id,
                    owner: None,
                    outputs,
                    sketch: placed.clone().filter(|sketch| planar.contains(sketch)),
                    placed,
                    partial: false,
                    consumed,
                    recorded,
                    stated: false,
                    changes_history: false,
                }
            })
            .collect::<Vec<_>>();
    features.sort_by(|left, right| left.id.cmp(&right.id));
    features
}

/// The current bodies that the target node and the created-body nodes of a
/// `Combine` scope name.
fn combine_results(native: &F3dNative, scope: &DesignParameterScope) -> Vec<BodyId> {
    let (Some(operation), Some(stream)) = (scope.combine_operation(), native_stream(&scope.id))
    else {
        return Vec::new();
    };
    let target = operation.target_body_node.as_ref().and_then(|node| {
        stored_results::bound_bodies(
            scope,
            std::iter::once(u64::from(node.body_entity_suffix)),
            &native.design_body_bindings,
        )
    });
    let created = operation.created_body_nodes.iter().filter_map(|node| {
        let mut visibilities = native.body_visibilities.iter().filter(|visibility| {
            visibility.browser_node_entity == u64::from(*node)
                && native_scope_matches(stream, visibility.stream())
        });
        let body = &visibilities.next()?.body;
        visibilities
            .all(|other| other.body == *body)
            .then(|| body.clone())
    });
    target.into_iter().flatten().chain(created).collect()
}

/// The hidden body without an admitted, assumed, or ambiguous component owner
/// whose body-visibility browser-node member the one source record of an
/// `UnStitch` scope names in its stream. The table of the scope holds the face
/// group, followed by one member for each separated body or by the one member
/// of a body selection, and the source record is none of these records.
fn consumed_body<'a>(native: &'a F3dNative, scope: &DesignParameterScope) -> Option<&'a BodyId> {
    let operation = scope.unstitch_operation()?;
    let [consumed] = operation.consumed_bodies.as_slice() else {
        return None;
    };
    let record = consumed.value;
    let mut table = scope.reference_members().values();
    let grouped = table.next() == Some(&operation.face_group.value)
        && [1, operation.separated_bodies.len()].contains(&table.count());
    let distinct = record != operation.face_group.value
        && operation
            .separated_bodies
            .iter()
            .all(|body| body.value != record)
        && scope
            .reference_members()
            .values()
            .all(|member| *member != record);
    if !grouped || !distinct {
        return None;
    }
    let stream = native_stream(&scope.id)?;
    let mut visibilities = native.body_visibilities.iter().filter(|visibility| {
        visibility.browser_node_entity == u64::from(record)
            && native_scope_matches(stream, visibility.stream())
    });
    let first = visibilities.next()?;
    let body = &first.body;
    let hidden = !first.visible && visibilities.all(|other| other.body == *body && !other.visible);
    let mut bindings = native
        .design_body_bindings
        .iter()
        .filter(|binding| binding.body.as_ref() == Some(body))
        .peekable();
    let unadmitted = bindings.peek().is_some()
        && bindings.all(|binding| {
            binding.component_owner.is_none() && !binding.component_owner_unresolved
        });
    (hidden && unadmitted).then_some(body)
}

/// The features of `native` with their owners.
fn read(
    native: &F3dNative,
    sources: &Sources<'_>,
    parameters: &[Parameter],
    scope_histories: &HashMap<String, String>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Owned>, CodecError> {
    let mut features = features(native, sources.sketches);
    let timeline = features
        .iter()
        .map(|feature| feature.scope)
        .collect::<BTreeSet<_>>();
    let groups = stored_frame_groups(native, sources, &features);
    let mut owners = timeline
        .into_iter()
        .map(|position| {
            let scope = &native.design_parameter_scopes[position];
            let group = groups.get(&position).copied();
            let owner = resolve(
                native,
                sources,
                losses,
                &scope.id,
                scope.record_index,
                group,
            );
            (position, owner)
        })
        .collect::<HashMap<_, _>>();
    let HistoryFollowers {
        moved: history_moved,
        contradicted,
    } = follow_body_histories(native, sources.components, scope_histories, &mut owners);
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
    let assumed = native
        .design_body_bindings
        .iter()
        .filter(|binding| {
            binding
                .component_owner
                .as_ref()
                .is_some_and(|owner| owner.roster.is_some())
        })
        .filter_map(|binding| binding.body.as_ref())
        .collect::<HashSet<_>>();
    let unadmitted = native
        .design_body_bindings
        .iter()
        .filter(|binding| {
            binding
                .component_owner
                .as_ref()
                .is_none_or(|owner| owner.roster.is_some())
        })
        .filter_map(|binding| binding.body.as_ref())
        .collect::<BTreeSet<_>>();
    let mut moved = Vec::new();
    let mut claimed = HashMap::new();
    let mut bodies_by_owner = HashMap::new();
    let mut owners_by_body: HashMap<&BodyId, Option<&ProductDefinitionId>> = HashMap::new();
    for definition in sources.definitions {
        bodies_by_owner
            .entry(&definition.id)
            .or_insert_with(|| definition.bodies.iter().collect::<BTreeSet<_>>());
        for body in &definition.bodies {
            owners_by_body
                .entry(body)
                .and_modify(|slot| {
                    if *slot != Some(&definition.id) {
                        *slot = None;
                    }
                })
                .or_insert(Some(&definition.id));
        }
    }
    let bodies_of = |owner: &ProductDefinitionId| {
        bodies_by_owner
            .get(owner)
            .or_else(|| (*owner == member_root).then_some(&unowned))
    };
    charge_kinds(
        native,
        sources,
        &features,
        (&owners, &contradicted),
        bodies_of,
        losses,
    );
    for (index, feature) in features.iter_mut().enumerate() {
        feature.owner = owners.remove(&feature.scope).flatten();
        let scope = &native.design_parameter_scopes[feature.scope];
        let stored = sources.components.get(&scope.id);
        feature.stated = feature.owner.is_some() && names_component(stored);
        // A feature whose changed bodies a later feature consumes has no
        // output body. It belongs to the definition that owns the bodies of
        // the history that it changes, unless its scope names the owner or it
        // is a joint, a constraint, or a rigid group.
        if let (true, Some(owner), Some(holder)) = (
            feature.outputs.is_empty() && !feature.stated && !component_context::is_joint(scope),
            &feature.owner,
            sources.changed.get(&scope.id),
        ) {
            feature.changes_history = true;
            let definition = &holder.definition;
            if holder.clustered {
                losses.push(F3dLossCode::ComponentBodyOwnerFallback.note(format!(
                    "feature {}: the owner {definition} of the consumed bodies that it changes is the one that their entity cluster places them in, because a body-map pair of their history states no Body-container component owner.",
                    feature.id
                )));
            }
            if owner != definition {
                feature.owner = Some(definition.clone());
                moved.push((index, definition.clone()));
            }
        }
        // A feature whose scope states its owner can create and change bodies
        // of other components: they stay its outputs, and a loss names those
        // that the decoder takes from the body history. A linked scope of a Reverse
        // Normal keeps the bodies of its own component where it names any. A
        // joint, a constraint, or a rigid group keeps every output body.
        let linked = scope
            .reverse_normal_operation()
            .is_some_and(|operation| operation.link.is_some());
        let follows_outputs = !component_context::is_joint(scope);
        let owner = feature.owner.as_ref().filter(|_| follows_outputs);
        if let Some(owned_bodies) = owner.and_then(bodies_of) {
            let trimmed = !feature.stated
                || linked
                    && feature
                        .outputs
                        .iter()
                        .any(|body| owned_bodies.contains(body));
            // The body that an `UnStitch` consumes keeps its output link and
            // takes no part in the owner of the feature.
            let outputs = feature
                .outputs
                .iter()
                .filter(|body| feature.consumed.as_ref() != Some(*body))
                .collect::<Vec<_>>();
            let outside = outputs
                .iter()
                .filter(|body| !owned_bodies.contains(*body))
                .filter(|body| trimmed || !feature.recorded.contains(body))
                .count();
            // A feature can place its result bodies in another component than
            // the one whose naming space holds its scope. When one product
            // definition owns every output body, that definition owns the
            // feature.
            let output_owner = if outside == 0 || feature.stated {
                None
            } else {
                let mut iter = outputs.iter();
                let first = iter
                    .next()
                    .and_then(|body| owners_by_body.get(body).copied().flatten());
                match first {
                    Some(holder)
                        if iter.all(|body| {
                            owners_by_body.get(body).copied().flatten() == Some(holder)
                        }) =>
                    {
                        Some(holder.clone())
                    }
                    _ => None,
                }
            };
            let unresolved = outputs.iter().any(|body| unadmitted.contains(*body));
            let retained = feature
                .outputs
                .iter()
                .filter(|body| {
                    owned_bodies.contains(body) || feature.consumed.as_ref() == Some(*body)
                })
                .cloned()
                .collect::<Vec<_>>();
            if let Some(holder) = output_owner {
                feature.owner = Some(holder.clone());
                moved.push((index, holder));
            } else if outside != 0 && unresolved {
                let owner = if feature.stated {
                    "it stays in the component that its scope names, and the component of an output body is unresolved"
                } else {
                    feature.owner = None;
                    "its product ownership is unresolved"
                };
                losses.push(F3dLossCode::ScopeOutputOwnerUnresolved.note(format!(
                    "Feature {} retains all output body links; {owner} because output body membership is {}.",
                    feature.id,
                    if outputs.iter().any(|body| assumed.contains(*body)) {
                        "unadmitted or assumed"
                    } else {
                        "unadmitted"
                    }
                )));
            } else if outside != 0 && !trimmed {
                losses.push(F3dLossCode::ScopeOutputOwnerMismatch.note(format!(
                    "Feature {} belongs to the component that its scope names and keeps {} output body link(s) of other components, which the decoder takes from the body history.",
                    feature.id, outside
                )));
            } else if outside != 0 {
                losses.push(F3dLossCode::ScopeOutputOwnerMismatch.note(format!(
                    "Feature {} has {} output body link(s) outside its product definition; those links remain native.",
                    feature.id, outside
                )));
                feature.outputs = retained;
                feature.partial = true;
            }
        }
        if feature.owner.is_none() && matches!(stored, Some(StoredOwner::Unbound(_))) {
            let listed = feature
                .sketch
                .as_ref()
                .and_then(|sketch| sources.listed.get(sketch));
            feature.owner = listed.cloned();
            continue;
        }
        // The position of a Base Feature and of a `CutPaste` gives an owner
        // only where that component holds every stored result body.
        if matches!(stored, Some(StoredOwner::Unnamed))
            && position_misleads(native, &scope.id)
            && owned_by_position(native, &scope.id, scope.record_index)
        {
            if let Some(owner) = &feature.owner {
                let held = !feature.recorded.is_empty()
                    && bodies_of(owner).is_some_and(|bodies| {
                        feature.recorded.iter().all(|body| bodies.contains(body))
                    });
                if held {
                    losses.push(position_assumed(&scope.id));
                } else {
                    losses.push(F3dLossCode::ScopeOwnerUnresolved.note(format!(
                        "Scope {} names no owner collection of one component, and no one component holds its result bodies; its feature leaves the component out.",
                        scope.id
                    )));
                    feature.owner = None;
                }
            }
        }
        // A feature its body history moved is moved like one its outputs
        // moved: the inputs it alone consumes follow it.
        if history_moved.contains(&feature.scope) && !moved.iter().any(|(at, _)| *at == index) {
            if let Some(owner) = feature.owner.clone() {
                moved.push((index, owner));
            }
        }
        let Some((sketch, cluster)) = feature.sketch.clone().zip(feature.owner.clone()) else {
            continue;
        };
        // The sketch collection links a sketch to its component by an explicit
        // reference, which outranks the owner of the Sketch scope. The first
        // owner to claim an unlisted sketch keeps it.
        match sources.listed.get(&sketch) {
            Some(holder) => {
                if feature.stated && *holder != cluster {
                    losses.push(F3dLossCode::ScopeSketchOwnerMismatch.note(format!(
                        "The scope of feature {} names {cluster} as its owner, and the sketch collection that lists its sketch belongs to {holder}; the feature takes the owner of the sketch collection.",
                        feature.id
                    )));
                }
                feature.owner = Some(holder.clone());
            }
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
    // A record states these owners, so an input without a readable owner follows
    // them as it follows a moved feature.
    if features.iter().any(|feature| !feature.stated) {
        for (index, feature) in features.iter().enumerate() {
            let scope = &native.design_parameter_scopes[feature.scope];
            let listed = feature
                .sketch
                .as_ref()
                .is_some_and(|sketch| sources.listed.contains_key(sketch));
            if (feature.stated || listed) && !component_context::is_joint(scope) {
                moved.extend(feature.owner.clone().map(|owner| (index, owner)));
            }
        }
    }
    if !moved.is_empty() {
        let inputs = inputs::read(native, sources.sketches, &features, parameters)?;
        follow_consumed_inputs(
            &mut features,
            native,
            &inputs,
            moved,
            sources,
            scope_histories,
        );
    }
    Ok(features)
}

/// Moves the inputs a feature consumes to the definition that its outputs moved
/// it to or that a record states, so that definition's history replays on its own.
///
/// An input moves only when it produces and changes no body and every feature that
/// consumes it already belongs to the new definition. The captured bodies of a
/// base feature keep their component, and so do a joint, a constraint, a rigid
/// group, a scope that names its owner collection, and a sketch that a
/// collection of another definition lists: the explicit collection reference
/// outranks consumption. An input of a body history does not follow a stated
/// owner. A `CutPaste` without a readable owner keeps none.
fn follow_consumed_inputs(
    features: &mut [Owned],
    native: &F3dNative,
    consumed: &[BTreeSet<usize>],
    mut moved: Vec<(usize, ProductDefinitionId)>,
    sources: &Sources<'_>,
    scope_histories: &HashMap<String, String>,
) {
    if moved.is_empty() {
        return;
    }
    let mut consumers: Vec<Vec<usize>> = vec![Vec::new(); features.len()];
    for (consumer_idx, inputs) in consumed.iter().enumerate() {
        for &input in inputs {
            consumers[input].push(consumer_idx);
        }
    }
    while let Some((feature, owner)) = moved.pop() {
        for &input in &consumed[feature] {
            let row = &features[input];
            let scope = &native.design_parameter_scopes[row.scope];
            if row.owner.as_ref() == Some(&owner)
                || !row.outputs.is_empty()
                || row.stated
                || row.changes_history
                || scope.kind() == DesignFeatureKind::BaseFeature
                || crate::records::feature::derived_base::is_derived_base(scope)
                || component_context::is_joint(scope)
                || scope.kind_name() == "CutPaste"
                || names_component(sources.components.get(&scope.id))
                || features[feature].stated && scope_histories.contains_key(&scope.id)
            {
                continue;
            }
            let elsewhere = |sketch: &SketchId| {
                sources
                    .listed
                    .get(sketch)
                    .is_some_and(|holder| *holder != owner)
            };
            let all_consumers_moved = consumers[input]
                .iter()
                .all(|&consumer| features[consumer].owner.as_ref() == Some(&owner));
            if all_consumers_moved && !row.sketch.as_ref().is_some_and(elsewhere) {
                features[input].owner = Some(owner.clone());
                moved.push((input, owner.clone()));
            }
        }
    }
}

/// Charge the scopes of `owners` whose kind has no settled owner, where the owner
/// collection names another component than the last one stored before the scope,
/// the one of an output body, the one that owns the history that the feature
/// changes, or the one of the scope that creates the body of that history, whose
/// positions `contradicted` holds. `bodies_of` gives the bodies of a definition.
fn charge_kinds<'a>(
    native: &F3dNative,
    sources: &Sources<'_>,
    features: &[Owned],
    (owners, contradicted): (
        &HashMap<usize, Option<ProductDefinitionId>>,
        &BTreeSet<usize>,
    ),
    bodies_of: impl Fn(&ProductDefinitionId) -> Option<&'a BTreeSet<&'a BodyId>>,
    losses: &mut Vec<LossNote>,
) {
    let mut kinds = BTreeMap::<&str, usize>::new();
    for feature in features {
        let scope = &native.design_parameter_scopes[feature.scope];
        let (
            Some(
                stored @ (StoredOwner::Component(_)
                | StoredOwner::Unbound(_)
                | StoredOwner::Root(_)),
            ),
            Some(Some(owner)),
        ) = (
            sources.components.get(&scope.id),
            owners.get(&feature.scope),
        )
        else {
            continue;
        };
        let before = ScopeHistoryGraph::component_namespace_at(
            &scope.id,
            scope.record_index,
            &native.design_component_naming_spaces,
        );
        let elsewhere = match before {
            Some(ComponentHistoryNamespace::Component(before)) => {
                *stored != StoredOwner::Component(before)
            }
            Some(ComponentHistoryNamespace::Aggregate) => false,
            None => true,
        };
        let bodies = bodies_of(owner);
        let outside = feature.outputs.iter().any(|body| {
            feature.consumed.as_ref() != Some(body)
                && bodies.is_none_or(|bodies| !bodies.contains(body))
        });
        let changed = feature.outputs.is_empty()
            && sources
                .changed
                .get(&scope.id)
                .is_some_and(|holder| holder.definition != *owner);
        if (elsewhere || outside || changed || contradicted.contains(&feature.scope))
            && !component_context::owner_is_settled(scope)
        {
            *kinds.entry(scope.kind_name()).or_default() += 1;
        }
    }
    if !kinds.is_empty() {
        let kinds = kinds
            .into_iter()
            .map(|(kind, count)| format!("{kind} ({count})"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(F3dLossCode::ScopeOwnerKindAssumed.note(format!(
            "The owner collection of the scope is assumed to name the component of these feature kinds: {kinds}."
        )));
    }
}

/// The component that each component definition record of `owners` defines, by
/// scope id. A naming space, and the records before it, name their component by
/// its root entity. A record without a naming space is told apart only where the
/// definition record of every naming space of the stream is known, or where the
/// stream has no naming space and the scope is that of a joint or a rigid group.
fn stored_owners(
    owners: HashMap<String, Option<u32>>,
    streams: &BTreeMap<String, StreamComponents>,
    native: &F3dNative,
) -> HashMap<String, StoredOwner> {
    owners
        .into_iter()
        .map(|(id, definition)| {
            let stream = native_stream(&id).and_then(|stream| streams.get(stream));
            let owner = match (definition, stream) {
                (Some(definition), Some(stream)) => {
                    if let Some(component) = stream.roots.get(&u64::from(definition)) {
                        StoredOwner::Component(component.root_entity)
                    } else if stream.root_entities.iter().all(|entity| {
                        stream
                            .roots
                            .values()
                            .any(|component| component.root_entity == *entity)
                    }) {
                        if stream.root_component == Some(u64::from(definition)) {
                            StoredOwner::Root(definition)
                        } else {
                            StoredOwner::Unbound(definition)
                        }
                    } else {
                        StoredOwner::Unnamed
                    }
                }
                (Some(definition), None)
                    if !native
                        .design_component_naming_spaces
                        .iter()
                        .any(|space| native_stream(&space.id) == native_stream(&id))
                        && is_joint_scope(native, &id) =>
                {
                    StoredOwner::Unbound(definition)
                }
                _ => StoredOwner::Unnamed,
            };
            (id, owner)
        })
        .collect()
}

/// Whether `id` names the scope of a Base Feature or a `CutPaste`, whose position
/// does not tell its component: a paste follows the records of what it moves.
fn position_misleads(native: &F3dNative, id: &str) -> bool {
    native
        .design_parameter_scopes
        .iter()
        .any(|scope| scope.id == id && matches!(scope.kind_name(), "Base Feature" | "CutPaste"))
}

/// Whether the owner of the scope `id`, which names no component, comes from its
/// position among the naming spaces of several components.
fn owned_by_position(native: &F3dNative, id: &str, record_index: u32) -> bool {
    let spaces = &native.design_component_naming_spaces;
    matches!(
        ScopeHistoryGraph::component_namespace_at(id, record_index, spaces),
        Some(ComponentHistoryNamespace::Component(_))
    ) && sole_component(spaces, &native.design_types, id).is_none()
}

/// The assumed owner of the scope `id`, which names no component.
fn position_assumed(id: &str) -> LossNote {
    F3dLossCode::ScopeOwnerPositionAssumed.note(format!(
        "Scope {id} names no owner collection of one component; its owner is assumed from the last component stored before it, from the bodies that it changes or from the features that consume it."
    ))
}

/// Whether `id` names the scope of a joint or a rigid group.
fn is_joint_scope(native: &F3dNative, id: &str) -> bool {
    native
        .design_parameter_scopes
        .iter()
        .any(|scope| scope.id == id && component_context::is_joint(scope))
}

/// The stored-frame group that owns each feature of a component definition record
/// without a naming space, by scope position. Where the features of a record with
/// output bodies give one group, its other features take that group too, except
/// one with an output body outside the group, a joint, a rigid group, and a sketch
/// that a collection lists.
fn stored_frame_groups<'a>(
    native: &F3dNative,
    sources: &Sources<'a>,
    features: &[Owned],
) -> HashMap<usize, &'a ProductDefinitionId> {
    let record = |feature: &Owned| {
        let scope = &native.design_parameter_scopes[feature.scope];
        match sources.components.get(&scope.id) {
            Some(StoredOwner::Unbound(record)) => Some((native_stream(&scope.id)?, *record)),
            _ => None,
        }
    };
    let mut groups = HashMap::new();
    let mut by_record = HashMap::new();
    for feature in features {
        let Some(group) = stored_frame_group(native, sources, feature) else {
            continue;
        };
        groups.insert(feature.scope, group);
        by_record
            .entry(record(feature))
            .and_modify(|slot: &mut Option<&ProductDefinitionId>| {
                *slot = slot.filter(|held| *held == group);
            })
            .or_insert(Some(group));
    }
    for feature in features {
        let Some(group) = by_record.get(&record(feature)).copied().flatten() else {
            continue;
        };
        let listed = feature
            .sketch
            .as_ref()
            .is_some_and(|sketch| sources.listed.contains_key(sketch));
        let joint = component_context::is_joint(&native.design_parameter_scopes[feature.scope]);
        let held = sources
            .definitions
            .iter()
            .any(|definition| definition.id == *group && holds_outputs(definition, feature));
        if !listed && !joint && held {
            groups.entry(feature.scope).or_insert(group);
        }
    }
    groups
}

/// Whether `definition` holds every output body of `feature`. The body that an
/// `UnStitch` consumes takes no part.
fn holds_outputs(definition: &ProductDefinition, feature: &Owned) -> bool {
    feature
        .outputs
        .iter()
        .all(|body| feature.consumed.as_ref() == Some(body) || definition.bodies.contains(body))
}

/// The group of fallback-owned bodies that holds every output body of `feature`,
/// where the scope names a component definition record without a naming space and
/// is no joint or rigid group. The body that an `UnStitch` consumes takes no part.
fn stored_frame_group<'a>(
    native: &F3dNative,
    sources: &Sources<'a>,
    feature: &Owned,
) -> Option<&'a ProductDefinitionId> {
    let scope = &native.design_parameter_scopes[feature.scope];
    let unbound = matches!(
        sources.components.get(&scope.id),
        Some(StoredOwner::Unbound(_))
    );
    if !unbound || feature.outputs.is_empty() || component_context::is_joint(scope) {
        return None;
    }
    sources
        .definitions
        .iter()
        .filter(|definition| crate::ids::is_stored_frame_group(&definition.id))
        .find(|definition| holds_outputs(definition, feature))
        .map(|definition| &definition.id)
}

/// The definition of the component definition record `record` in the stream of the
/// scope `id`.
fn record_definition(sources: &Sources<'_>, id: &str, record: u32) -> Option<ProductDefinitionId> {
    native_stream(id)
        .map(|stream| crate::ids::neutral_component_record_id(stream, u64::from(record)))
        .filter(|owner| {
            sources
                .definitions
                .iter()
                .any(|definition| definition.id == *owner)
        })
}

/// The definition of the component definition record `record`, which binds no
/// naming space, as the owner of the scope `id`; without one, the assumed
/// `group`.
fn unbound_owner(
    native: &F3dNative,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
    id: &str,
    record: u32,
    group: Option<&ProductDefinitionId>,
) -> Option<ProductDefinitionId> {
    let owner = record_definition(sources, id, record);
    if owner.is_none() {
        let reading = if let Some(group) = group {
            format!("The stored-frame group {group} that holds every output body of a feature of this component is assumed to own its feature.")
        } else if is_joint_scope(native, id) {
            "A connector without an occurrence path is read in the definition of the design."
                .to_owned()
        } else {
            "Its feature leaves the component out, except a Sketch feature whose sketch a collection lists.".to_owned()
        };
        losses.push(F3dLossCode::ScopeOwnerUnresolved.note(format!(
            "Scope {id} product ownership unresolved: its owner collection names the component definition record {record}, which has no component naming space and no product definition. {reading}"
        )));
    }
    owner.or_else(|| group.cloned())
}

/// The positions of the scopes whose owner is not that of the scope that creates
/// the body of their history.
#[derive(Default)]
struct HistoryFollowers {
    /// The scopes that take the owner of the creating scope.
    moved: BTreeSet<usize>,
    /// The scopes that keep the component that their owner collection names.
    contradicted: BTreeSet<usize>,
}

/// A body's ASM history belongs to one component: the scope that creates the
/// body (the earliest history state of that history among the feature
/// scopes) names it, and every later scope that edits the body sits in that
/// component's timeline. The naming-space position of a scope is only a
/// record-order bound, and a component edited again after a later component
/// was created leaves its scopes past that component's naming space. Each
/// feature scope bound to a history therefore takes the owner of the
/// history's creating scope when that owner is resolved. A scope whose owner
/// collection names a component of `stored`, a joint, a constraint and a rigid
/// group keep their owner.
fn follow_body_histories(
    native: &F3dNative,
    stored: &HashMap<String, StoredOwner>,
    bound: &HashMap<String, String>,
    owners: &mut HashMap<usize, Option<ProductDefinitionId>>,
) -> HistoryFollowers {
    let mut followers = HistoryFollowers::default();
    if bound.is_empty() {
        return followers;
    }
    let mut by_history = BTreeMap::<(&str, &str), Vec<(i64, usize)>>::new();
    for (position, scope) in native.design_parameter_scopes.iter().enumerate() {
        let (Some(history), Some(state), Some(stream)) = (
            bound.get(&scope.id),
            scope.history_state_id(),
            native_stream(&scope.id),
        ) else {
            continue;
        };
        if owners.contains_key(&position) && !component_context::is_joint(scope) {
            by_history
                .entry((stream, history.as_str()))
                .or_default()
                .push((state, position));
        }
    }
    for scopes in by_history.values_mut() {
        scopes.sort_unstable();
        let Some(Some(creator)) = scopes
            .first()
            .and_then(|(_, position)| owners.get(position))
            .cloned()
        else {
            continue;
        };
        for (_, position) in scopes.iter().skip(1) {
            let Some(owner) = owners.get_mut(position) else {
                continue;
            };
            if owner.as_ref().is_none_or(|owner| owner == &creator) {
                continue;
            }
            if names_component(stored.get(&native.design_parameter_scopes[*position].id)) {
                followers.contradicted.insert(*position);
            } else {
                *owner = Some(creator.clone());
                followers.moved.insert(*position);
            }
        }
    }
    followers
}

/// The definition that owns the record `record_index` named `id`: for a scope,
/// that of the component whose owner collection lists it. For another record,
/// and for a scope that names none and is no joint, constraint or rigid group, it
/// is that of the last component stored before the record. `group` is the owner
/// that a scope takes where the component that it names has no definition.
fn resolve(
    native: &F3dNative,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
    id: &str,
    record_index: u32,
    group: Option<&ProductDefinitionId>,
) -> Option<ProductDefinitionId> {
    let namespace = ScopeHistoryGraph::component_namespace_at(
        id,
        record_index,
        &native.design_component_naming_spaces,
    );
    let stored = sources.components.get(id).filter(|_| {
        namespace != Some(ComponentHistoryNamespace::Aggregate)
            || (native_stream(id)
                .is_some_and(|stream| registers_several_components(&native.design_types, stream))
                && is_joint_scope(native, id))
    });
    let namespace = match stored {
        Some(StoredOwner::Component(component)) => {
            Some(ComponentHistoryNamespace::Component(*component))
        }
        Some(StoredOwner::Root(record)) => {
            return Some(
                record_definition(sources, id, *record)
                    .unwrap_or_else(crate::ids::archive_product_definition_id),
            )
        }
        Some(StoredOwner::Unbound(record)) => {
            return unbound_owner(native, sources, losses, id, *record, group)
        }
        Some(StoredOwner::Unnamed) => {
            if let Some(component) = sole_component(
                &native.design_component_naming_spaces,
                &native.design_types,
                id,
            ) {
                Some(ComponentHistoryNamespace::Component(component))
            } else if is_joint_scope(native, id) {
                losses.push(F3dLossCode::AssemblyJointOwnerUnread.note(format!(
                    "Scope {id} names no owner collection of one component; its feature leaves the component out, and a connector without an occurrence path is read in the definition of the design."
                )));
                return None;
            } else {
                if namespace.is_none() {
                    losses.push(F3dLossCode::ScopeOwnerUnresolved.note(format!(
                        "Scope {id} names no owner collection of one component, and no component is stored before it."
                    )));
                } else if !position_misleads(native, id) {
                    losses.push(position_assumed(id));
                }
                namespace
            }
        }
        None => namespace,
    };
    let mut candidates = BTreeSet::new();
    match namespace {
        Some(ComponentHistoryNamespace::Component(record)) => {
            for space in &native.design_component_naming_spaces {
                if space.component_record_index == record
                    && native_stream(&space.id) == native_stream(id)
                {
                    let id = crate::record_ids::neutral_component_id(&space.context_uuid);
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
        let assumed = if is_joint_scope(native, id) {
            " A connector without an occurrence path is read in the definition of the design."
        } else {
            ""
        };
        losses.push(F3dLossCode::ScopeOwnerUnresolved.note(format!(
            "Scope {id} product ownership unresolved: {cause}.{assumed}"
        )));
        None
    };
    owner
}

#[cfg(test)]
mod tests;
