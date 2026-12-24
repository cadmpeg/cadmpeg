// SPDX-License-Identifier: Apache-2.0
//! Project exact local component operations into neutral product structure.

pub(crate) mod owners;
pub(crate) mod paths;
pub(crate) mod placed;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::components::{ComponentDefinition, StreamComponents};
use crate::loss::F3dLossCode;
use crate::records::bodies::DesignBodyBinding;
use crate::records::component_path::DesignComponentPath;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::{
    assembly::DesignAssemblyOperandQualifier,
    assembly_features::{
        DesignComponentInsertConstruction, DesignComponentInsertPlacement,
        DesignComponentOccurrence,
    },
    scope::DesignParameterScope,
};
use crate::records::mesh::DesignRelaxedGuidText;

const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Decoded records that define and place local component occurrences.
pub(crate) struct LocalComponentSources<'a> {
    /// Design parameter scopes, including component operations.
    pub(crate) scopes: &'a [DesignParameterScope],
    /// Local component-occurrence carriers.
    pub(crate) occurrences: &'a [DesignComponentOccurrence],
    /// Component-path carriers that give world poses to local occurrences.
    pub(crate) paths: &'a [DesignComponentPath],
    /// Component definitions and root component of each Design stream.
    pub(crate) components: &'a BTreeMap<String, StreamComponents>,
    /// Design body-map pairs.
    pub(crate) body_bindings: &'a [DesignBodyBinding],
    /// Solved model bodies, or `None` when bodies are projected after product structure.
    pub(crate) bodies: Option<&'a BTreeSet<BodyId>>,
    pub(crate) hidden_bodies: Option<&'a BTreeSet<BodyId>>,
    pub(crate) limits: cadmpeg_core::decode::ResourceLimits,
}

/// Local product structure projected from component occurrences.
#[derive(Debug)]
pub(crate) struct LocalComponentProjection {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    /// Each occurrence and the occurrence it sits in, `None` at the top
    /// level, in their order among their siblings.
    pub(crate) placements: Vec<(OccurrenceId, Option<OccurrenceId>)>,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn root_occurrence_id(
    components: &BTreeMap<String, StreamComponents>,
    stream: &str,
    root: &ComponentDefinition,
) -> OccurrenceId {
    let repeated = components
        .values()
        .filter_map(|components| {
            components
                .root_component
                .and_then(|record| components.roots.get(&record))
        })
        .filter(|other| other.context_uuid == root.context_uuid)
        .take(2)
        .count()
        > 1;
    if repeated {
        crate::record_ids::stream_root_occurrence_id(stream, &root.context_uuid)
    } else {
        crate::record_ids::neutral_root_occurrence_id(&root.context_uuid)
    }
}

/// Project local component definitions and their placed occurrences.
///
/// Component operations supply the occurrences and placements they prove.
/// Local child trees repeat beneath each containing instance. A carrier whose
/// container or definition cannot resolve stays unplaced and is reported.
#[cfg(test)]
pub(crate) fn project_local_components(
    sources: &LocalComponentSources<'_>,
) -> Result<LocalComponentProjection, cadmpeg_core::CodecError> {
    project_local_components_with_types(sources, &[])
}

pub(crate) fn project_local_components_with_types(
    sources: &LocalComponentSources<'_>,
    types: &[crate::records::entity_header::SegmentType],
) -> Result<LocalComponentProjection, cadmpeg_core::CodecError> {
    let mut projector = Projector::new(sources);
    let mut types_by_stream = std::collections::HashMap::new();
    let mut qualifier_placed = BTreeSet::new();
    let mut unplaced_copies = Vec::new();
    for scope in sources.scopes {
        let stream = crate::ids::native_stream(&scope.id).unwrap_or_default();
        let relation_only = scope.assembly_alignment().is_some_and(|alignment| {
            if scope.kind() == crate::records::feature::scope::DesignFeatureKind::AsBuilt
                && !super::assembly::rigid_as_built_scope(scope)
            {
                return true;
            }
            let compact_as_built = super::assembly::compact_placement_as_built_scope(scope);
            if !compact_as_built && alignment.frame_sense.is_none() {
                return false;
            }
            let stream_types = types_by_stream.entry(stream).or_insert_with(|| {
                stream
                    .strip_prefix("f3d:")
                    .and_then(crate::ids::decode_identity_key_component)
                    .map(|entry| super::decode::meta::stream_types_by_entity(types, &entry))
                    .unwrap_or_default()
            });
            if compact_as_built {
                super::assembly::compact_as_built_relation_only(scope, alignment, stream_types)
            } else {
                super::decode::scopes::assembly_v3::relation_only(scope, alignment, stream_types)
            }
        });
        if let Some(qualifiers) = scope
            .assembly_alignment()
            .filter(|_| !relation_only)
            .and_then(
            super::super::records::feature::assembly::DesignAssemblyAlignment::operand_qualifiers,
        ) {
            for qualifier in &qualifiers {
                let DesignAssemblyOperandQualifier::OccurrencePath { path } = qualifier else {
                    continue;
                };
                let Some(guid) = path.occurrence_guids().first() else {
                    continue;
                };
                let key = guid.value.as_str().to_ascii_lowercase();
                let root = projector
                    .native_by_guid
                    .get(&(stream.to_owned(), key))
                    .copied()
                    .flatten();
                let Some(root) = root else {
                    continue;
                };
                let occurrence_key = projector
                    .occurrence_id(stream, &root.occurrence_guid)
                    .as_str()
                    .to_owned();
                let unplaced = !projector.occurrences.contains_key(&occurrence_key);
                let pose = projector.root_contained_pose(root).filter(|_| unplaced);
                if unplaced {
                    qualifier_placed.insert(occurrence_key.clone());
                }
                projector.place(
                    stream,
                    ComponentIdentity::CarrierGuid(&root.component_guid),
                    &root.occurrence_guid,
                    pose.unwrap_or_else(|| {
                        root.transform()
                            .map_or(IDENTITY, |frame| frame.value.into())
                    }),
                )?;
                if pose.is_some() {
                    projector.current_poses += 1;
                    projector
                        .path_poses
                        .applied_instances
                        .insert(occurrence_key);
                }
            }
        }
        if let Some(operation) = scope.copy_paste_component_operation() {
            projector.place(
                stream,
                ComponentIdentity::CarrierGuid(&operation.component_guid),
                &operation.source_occurrence_guid,
                operation.source_transform,
            )?;
            projector.place(
                stream,
                ComponentIdentity::CarrierGuid(&operation.component_guid),
                &operation.copied_occurrence_guid,
                operation.copied_transform,
            )?;
        }
        if let Some(construction) = scope.derived_instance_construction() {
            if construction.places_no_source() {
                unplaced_copies.push((stream, construction));
            } else {
                projector.place_derived(stream, construction)?;
            }
        }
        let Some(
            crate::records::feature::patterns::DesignRectangularPatternInstances::Components {
                component_guid,
                seed,
                generated,
            },
        ) = scope
            .rectangular_pattern_construction()
            .and_then(|construction| construction.instances())
        else {
            continue;
        };
        for occurrence in std::iter::once(seed).chain(generated) {
            projector.place(
                stream,
                ComponentIdentity::CarrierGuid(component_guid),
                &occurrence.occurrence_guid,
                occurrence.instance.transform.value,
            )?;
        }
    }
    for (stream, construction) in unplaced_copies {
        projector.place_derived(stream, construction)?;
    }
    projector.path_poses.operation_placed = projector
        .occurrences
        .keys()
        .filter(|key| !qualifier_placed.contains(*key))
        .cloned()
        .collect();
    projector.place_root_contained_carriers()?;
    projector.attach_root_occurrences();
    projector.expand_nested_carriers()?;
    projector.apply_path_poses()?;
    projector.reject_unproven_object_poses();
    projector.retain_unplaced_definitions();
    projector.finish()
}

/// Identity suffix of the occurrence [`place_uninstanced_definitions`] mints.
const STORED_FRAME_OCCURRENCE_SUFFIX: &str = "/stored-frame-occurrence";

/// Whether `occurrence` is the decoder's placement of a definition that no
/// source occurrence instances, rather than a placement the source stores.
pub(crate) fn is_stored_frame_occurrence(occurrence: &Occurrence) -> bool {
    occurrence
        .id
        .as_str()
        .ends_with(STORED_FRAME_OCCURRENCE_SUFFIX)
}

/// Place each body-owning definition that no occurrence instances once
/// below the document root with the identity transform. Its bodies then
/// keep their stored frames, as the unplaced and fallback-owner rules
/// state. A design without any occurrence keeps its flat form.
fn place_uninstanced_definitions(
    occurrences: &mut BTreeMap<String, (Occurrence, Option<&DesignComponentOccurrence>)>,
    definitions: &BTreeMap<String, ProductDefinition>,
) -> Result<usize, cadmpeg_core::CodecError> {
    if occurrences.is_empty() {
        return Ok(0);
    }
    let instanced = occurrences
        .values()
        .map(|(occurrence, _)| occurrence.prototype.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    let uninstanced = definitions
        .values()
        .filter(|definition| {
            !definition.bodies.is_empty() && !instanced.contains(definition.id.as_str())
        })
        .map(|definition| definition.id.clone())
        .collect::<Vec<_>>();
    for definition in &uninstanced {
        let id = OccurrenceId::mint(format!("{definition}{STORED_FRAME_OCCURRENCE_SUFFIX}"))
            .map_err(|error| cadmpeg_core::CodecError::malformed(error.to_string()))?;
        occurrences.insert(
            id.as_str().to_owned(),
            (
                Occurrence::new(
                    id,
                    definition.clone(),
                    Some(cadmpeg_ir::transform::Transform::identity()),
                ),
                None,
            ),
        );
    }
    Ok(uninstanced.len())
}

/// The product of the placements from the root occurrence down to and
/// including `key`.
fn world_in(
    occurrences: &BTreeMap<String, (Occurrence, Option<&DesignComponentOccurrence>)>,
    parents: &BTreeMap<String, OccurrenceId>,
    key: &str,
) -> Option<cadmpeg_ir::transform::Transform> {
    let mut chain = Vec::new();
    let mut current = key;
    for _ in 0..=occurrences.len() {
        let (occurrence, _) = occurrences.get(current)?;
        chain.push(occurrence.transform.unwrap_or_default());
        match parents.get(current) {
            Some(parent) => current = parent.as_str(),
            None => break,
        }
    }
    chain.into_iter().rev().try_fold(
        cadmpeg_ir::transform::Transform::identity(),
        |world, local| world.compose(local).ok(),
    )
}

/// The components with an instance that a fixed frame with a source reference
/// places, itself or through an instance above it, and with an instance that no
/// such frame places, by Design stream and component record.
fn placed_by_both_forms<'a>(
    occurrences: &BTreeMap<String, (Occurrence, Option<&'a DesignComponentOccurrence>)>,
    parents: &BTreeMap<String, OccurrenceId>,
) -> BTreeSet<(&'a str, u64)> {
    let sourced = |key: &str| {
        occurrences
            .get(key)
            .and_then(|(_, carrier)| *carrier)
            .is_some_and(DesignComponentOccurrence::has_fixed_source_record)
    };
    if !occurrences.keys().any(|key| sourced(key)) {
        return BTreeSet::new();
    }
    let mut placed = [BTreeSet::new(), BTreeSet::new()];
    for (key, (_, carrier)) in occurrences {
        let Some((stream, carrier)) =
            carrier.and_then(|carrier| Some((crate::ids::native_stream(&carrier.id)?, carrier)))
        else {
            continue;
        };
        let through = std::iter::successors(Some(key.as_str()), |key| {
            parents.get(*key).map(OccurrenceId::as_str)
        })
        .take(occurrences.len())
        .any(sourced);
        placed[usize::from(through)].insert((stream, carrier.component_record_index));
    }
    let [others, sourced] = placed;
    others.intersection(&sourced).copied().collect()
}

/// Whether a world pose is the identity within the placement tolerances: the
/// distance of each placed axis and millimetres of the translation.
fn is_world_identity(transform: cadmpeg_ir::transform::Transform) -> bool {
    transform.agrees_with(
        cadmpeg_ir::transform::Transform::identity(),
        EPS_PATH_POSE_SHIFT_MM,
        EPS_PATH_POSE_LINEAR,
    )
}

/// The fallback-owned bodies whose candidate owners all place them at the
/// stored frame.
///
/// A body with no Body-container membership takes its entity-cluster
/// component. The other bodies of its ASM history stream state further
/// candidates: the components that own them, except through an owner roster.
/// When there is at least one candidate besides the cluster component, and
/// every instance of every candidate sits at the identity world pose, each
/// candidate places the body at its stored frame, so the body stays in the
/// cluster component.
fn agreed_fallback_bodies(
    occurrences: &BTreeMap<String, (Occurrence, Option<&DesignComponentOccurrence>)>,
    parents: &BTreeMap<String, OccurrenceId>,
    definitions: &BTreeMap<String, ProductDefinition>,
    sources: &LocalComponentSources<'_>,
) -> BTreeSet<BodyId> {
    let mut at_identity = BTreeMap::<&str, bool>::new();
    for (key, (occurrence, _)) in occurrences {
        let placed = world_in(occurrences, parents, key).is_some_and(is_world_identity);
        let entry = at_identity
            .entry(occurrence.prototype.as_str())
            .or_insert(true);
        *entry &= placed;
    }
    let mut clusters = BTreeMap::new();
    for definition in definitions.values() {
        for body in &definition.bodies {
            clusters.entry(body).or_insert(definition.id.as_str());
        }
    }
    let mut owners = BTreeMap::new();
    for sibling in sources.body_bindings {
        let Some(stream) = crate::ids::native_stream(sibling.id()) else {
            continue;
        };
        let Some(owner) = sibling
            .component_owner
            .as_ref()
            .filter(|owner| owner.roster.is_none())
        else {
            continue;
        };
        let Some(record) = owner.component_for(sibling.entity_suffix) else {
            continue;
        };
        let definition = sources
            .components
            .get(stream)
            .and_then(|components| components.roots.get(&record))
            .map_or_else(
                || crate::ids::neutral_component_record_id(stream, record),
                |root| crate::record_ids::neutral_component_id(&root.context_uuid),
            );
        let summary = owners
            .entry((stream, sibling.blob_name()))
            .or_insert_with(|| (definition.as_str().to_owned(), false, true));
        summary.1 |= summary.0 != definition.as_str();
        summary.2 &= at_identity.get(definition.as_str()) == Some(&true);
    }
    let mut agreed = BTreeSet::new();
    for binding in sources.body_bindings {
        let (Some(body), None) = (binding.body.as_ref(), binding.component_owner.as_ref()) else {
            continue;
        };
        if binding.component_owner_unresolved {
            continue;
        }
        let (Some(stream), Some(cluster)) = (
            crate::ids::native_stream(binding.id()),
            clusters.get(body).copied(),
        ) else {
            continue;
        };
        let Some((first, multiple, placed)) = owners.get(&(stream, binding.blob_name())) else {
            continue;
        };
        if (*multiple || first != cluster) && *placed && at_identity.get(cluster) == Some(&true) {
            agreed.insert(body.clone());
        }
    }
    agreed
}

/// The fixed frames with a source reference whose links lie in a cycle of the
/// owner graph `children` without the links of `cut`.
fn sourced_cycle_links<'a>(
    children: &BTreeMap<u64, Vec<&'a DesignComponentOccurrence>>,
    components: &StreamComponents,
    cut: &BTreeSet<&str>,
) -> Vec<&'a str> {
    let links = children
        .values()
        .flatten()
        .filter(|carrier| !cut.contains(carrier.id.as_str()))
        .filter_map(|carrier| {
            let target = components.roots.get(&carrier.component_record_index)?;
            Some((*carrier, target.root_entity))
        })
        .collect::<Vec<_>>();
    let mut targets = BTreeMap::<u64, Vec<u64>>::new();
    let mut owners = BTreeMap::<u64, Vec<u64>>::new();
    for (carrier, target) in &links {
        targets
            .entry(carrier.owner_entity)
            .or_default()
            .push(*target);
        owners
            .entry(*target)
            .or_default()
            .push(carrier.owner_entity);
    }
    let mut seen = BTreeSet::new();
    let mut finished = Vec::new();
    for start in targets.keys() {
        let mut stack = vec![(*start, false)];
        while let Some((entity, exit)) = stack.pop() {
            if exit {
                finished.push(entity);
            } else if seen.insert(entity) {
                stack.push((entity, true));
                stack.extend(
                    targets
                        .get(&entity)
                        .into_iter()
                        .flatten()
                        .map(|target| (*target, false)),
                );
            }
        }
    }
    // Entities that reach each other get the same group.
    let mut groups = BTreeMap::new();
    for group in finished.into_iter().rev() {
        let mut stack = vec![group];
        while let Some(entity) = stack.pop() {
            if let std::collections::btree_map::Entry::Vacant(entry) = groups.entry(entity) {
                entry.insert(group);
                stack.extend(owners.get(&entity).into_iter().flatten());
            }
        }
    }
    links
        .into_iter()
        .filter(|(carrier, target)| {
            carrier.has_fixed_source_record()
                && groups.get(&carrier.owner_entity) == groups.get(target)
        })
        .map(|(carrier, _)| carrier.id.as_str())
        .collect()
}

/// Reason a local occurrence carrier stays unplaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unplaced {
    RepeatedGuid,
    NoRootComponent,
    OwnerUnbound,
    OwnerCycle,
    ExpansionLimit,
    DefinitionUnbound,
    OwnerUninstanced,
    BodyOutsideComponents,
    BodiesPending,
    ObjectPoseUnresolved,
}

impl Unplaced {
    fn reason(self) -> &'static str {
        match self {
            Self::ObjectPoseUnresolved => "the object-prelude placement has no independent component-path proof of its body frame",
            Self::RepeatedGuid => "the occurrence GUID repeats in its Design stream",
            Self::NoRootComponent => {
                "the Design stream has no unique root instance bound to a component naming space"
            }
            Self::OwnerUnbound => "the owner entity joins no unique component definition",
            Self::OwnerCycle => "the component owner graph has a cycle",
            Self::ExpansionLimit => "the occurrence expansion exceeds the decode limit",
            Self::OwnerUninstanced => "the containing component has no resolved instance path",
            Self::DefinitionUnbound => {
                "the component definition record stores no naming-space binding"
            }
            Self::BodyOutsideComponents => {
                "a model body has no component definition, so a product structure would omit it"
            }
            Self::BodiesPending => {
                "the document projects its bodies after product structure, so component body ownership is not known"
            }
        }
    }
}

#[derive(Clone, Copy)]
enum ComponentIdentity<'a> {
    CarrierGuid(&'a DesignRelaxedGuidText),
    Record(u64),
}

#[derive(Default)]
struct DerivedProjectionLosses {
    carrier_placements: usize,
    /// Carriers whose scope stores an empty source placement run.
    unplaced_copies: usize,
    scope_placements: usize,
    context_transforms: usize,
    definitions: usize,
    unrepresentable_placements: usize,
}

struct Projector<'a> {
    sources: &'a LocalComponentSources<'a>,
    native_by_guid: BTreeMap<(String, String), Option<&'a DesignComponentOccurrence>>,
    guid_stream_counts: BTreeMap<String, usize>,
    definitions: BTreeMap<String, ProductDefinition>,
    occurrences: BTreeMap<String, (Occurrence, Option<&'a DesignComponentOccurrence>)>,
    /// The occurrence each nested occurrence sits in, by its key.
    parents: BTreeMap<String, OccurrenceId>,
    unplaced: BTreeMap<Unplaced, usize>,
    rejected: BTreeSet<&'a str>,
    /// Root-contained carriers placed at their component-path pose.
    current_poses: usize,
    /// Those of them that a component operation placed first.
    operation_current_poses: usize,
    /// Local occurrences placed at their component-path pose.
    path_poses: PathPoseOutcome,
    /// Component-path carriers whose stored occurrence chain is superseded.
    superseded_paths: BTreeSet<(&'a str, u64)>,
    /// Component-path carriers that keep their pose although their occurrence
    /// chain leaves its containers.
    kept_paths: BTreeSet<(&'a str, u64)>,
    /// Fixed frames with a source reference whose links a cycle cuts.
    cut_sourced: Vec<&'a str>,
    derived: DerivedProjectionLosses,
}

/// Same-pose tolerance between two component-path carriers, in the
/// centimetres and unit rotation entries of the stored matrices.
const EPS_PATH_POSE_AGREE: f64 = 1.0e-6;
/// A resolved local placement that moves less than this many millimetres, with
/// a linear block within [`EPS_PATH_POSE_LINEAR`], equals the stored one.
const EPS_PATH_POSE_SHIFT_MM: f64 = 1.0e-4;
const EPS_PATH_POSE_LINEAR: f64 = 1.0e-6;

/// Relative tolerance between two definition-local poses: the distance of each
/// placed axis, and the translation scaled to its magnitude (at least 1 mm).
const EPS_PATH_POSE_LOCAL_REL: f64 = 1.0e-6;
/// Search steps allowed when assigning carriers to instances.
// resource-cap: MAX_PATH_ASSIGNMENT_STEPS = 4
const MAX_PATH_ASSIGNMENT_STEPS: usize = 100_000;

/// One unit of work for the component-path pose pass.
enum PathJob {
    Single([[f64; 4]; 4]),
    Group(usize),
}

/// A candidate instance ordinal with the definition-local pose it gives.
type LocalChoice = (usize, cadmpeg_ir::transform::Transform);

/// Exhaustive search for the full assignments of carriers to distinct
/// instances under which every definition-local pose agrees.
struct AssignmentSearch<'s> {
    options: &'s [Vec<LocalChoice>],
    order: &'s [usize],
    chosen: Vec<LocalChoice>,
    steps: usize,
    /// Instance ordinals per carrier, in `order`.
    found: Vec<Vec<usize>>,
}

impl AssignmentSearch<'_> {
    fn descend(&mut self) {
        let depth = self.chosen.len();
        if depth == self.order.len() {
            self.found
                .push(self.chosen.iter().map(|(o, _)| *o).collect());
            return;
        }
        for &(ordinal, pose) in &self.options[self.order[depth]] {
            self.steps += 1;
            if self.steps > MAX_PATH_ASSIGNMENT_STEPS || self.found.len() > 1 {
                return;
            }
            let fresh = self.chosen.iter().all(|(used, _)| *used != ordinal);
            let agrees = self
                .chosen
                .first()
                .is_none_or(|(_, reference)| local_poses_agree(*reference, pose));
            if fresh && agrees {
                self.chosen.push((ordinal, pose));
                self.descend();
                self.chosen.pop();
            }
        }
    }
}

fn local_poses_agree(
    left: cadmpeg_ir::transform::Transform,
    right: cadmpeg_ir::transform::Transform,
) -> bool {
    let size = left.translation().norm().max(1.0);
    left.agrees_with(
        right,
        EPS_PATH_POSE_LOCAL_REL * size,
        EPS_PATH_POSE_LOCAL_REL,
    )
}

/// What the component-path pose pass did.
#[derive(Default)]
struct PathPoseOutcome {
    /// Carriers that name no unique expanded occurrence.
    unresolved: usize,
    /// Occurrences that two carriers pose differently.
    disagreeing: usize,
    /// Occurrences whose resolved placement differs from the stored one.
    changed: usize,
    /// Largest translation change, in millimetres.
    largest_shift_mm: f64,
    /// Carriers, occurrences and targets placed by the unique consistent
    /// assignment.
    inferred_carriers: usize,
    inferred_instances: usize,
    inferred_groups: usize,
    /// Occurrences placed from the closing matrix of a marker-carrying object
    /// prelude without a component-path proof.
    marked_prelude_placements: usize,
    /// Occurrences placed from the closing matrix of an unmarked object
    /// prelude that no component-path carrier of a complete stream names.
    object_prelude_placements: usize,
    /// Occurrences placed from the closing matrix of an unmarked object
    /// prelude in a Design stream that stores no component-path record.
    pathless_prelude_placements: usize,
    /// Kept occurrences whose object-prelude carrier has the one-byte ordinal
    /// prefix value `1`.
    ordinal_prefix_one_placements: usize,
    /// Design streams that store at least one component-path record.
    path_streams: BTreeSet<String>,
    /// Occurrences that an assembly operation or a derived-instance
    /// construction placed from an operation matrix before any carrier
    /// matrix was read. An occurrence that an assembly alignment qualifier
    /// places from its carrier's closing matrix or component-path pose is not
    /// among them.
    operation_placed: BTreeSet<String>,
    /// Carriers of the occurrences that took a path pose.
    applied_carriers: BTreeSet<String>,
    /// Expanded instances with an independently resolved world pose.
    applied_instances: BTreeSet<String>,
    /// Carriers that a component-path record names as its target, whether or
    /// not the record resolves.
    path_targets: BTreeSet<String>,
    /// Design streams with a component-path record that is not applied as
    /// one unique pose of one expanded occurrence.
    blocked_streams: BTreeSet<String>,
    /// Carriers whose stored occurrence chain is superseded and whose elements
    /// still name an expanded occurrence.
    superseded: usize,
    /// Expanded instances that superseded carriers alone name.
    superseded_instances: BTreeSet<String>,
}

/// One expanded local occurrence, for path resolution.
struct PathInstance {
    key: String,
    stream: String,
    record: u64,
    /// Records of the containing instances' carriers, innermost first.
    ancestors: Vec<u64>,
    /// Whether a fixed frame with a source reference places the instance or one
    /// that contains it.
    sourced: bool,
}

impl PathInstance {
    /// Whether `chain`, outermost first, is the containing chain of this
    /// instance, closed by the instance itself.
    fn closes(&self, chain: &[u64]) -> bool {
        chain.split_last().is_some_and(|(target, containers)| {
            *target == self.record && containers.iter().eq(self.ancestors.iter().rev())
        })
    }
}

/// Read one same-segment reference of a component path or its occurrence
/// chain: the marked target with two zero bytes, or the typed form with the
/// 36-byte inline type GUID of a component or an occurrence between them.
fn local_path_reference(view: &mut cadmpeg_core::decode::View<'_>) -> Option<u64> {
    use crate::records::component_path::DesignComponentPathElementKind as Kind;
    if view.u8()? != 1 {
        return None;
    }
    let record = view.u64_le()?;
    let mut typed = *view;
    if typed
        .u32_le()
        .and_then(|length| usize::try_from(length).ok())
        == Some(TYPED_PATH_REFERENCE_GUID_BYTES)
    {
        let guid = std::str::from_utf8(typed.take(TYPED_PATH_REFERENCE_GUID_BYTES)?).ok()?;
        if !Kind::Component.admits_inline_type(Some(guid))
            && !Kind::Occurrence.admits_inline_type(Some(guid))
        {
            return None;
        }
        *view = typed;
    }
    (view.u16_le()? == 0 && record != 0).then_some(record)
}

/// Bytes of the inline type GUID of a typed same-segment reference.
const TYPED_PATH_REFERENCE_GUID_BYTES: usize = 36;

/// The references of the closing run of `path`, in stored order.
fn closing_references(path: &DesignComponentPath) -> Option<Vec<u64>> {
    use crate::layout::indexed_design_record_header as header;
    use crate::layout::local_component_occurrence_prefix as occurrence;
    use cadmpeg_core::decode::View;
    use std::mem::{size_of, size_of_val};

    const LOCAL_REFERENCE_BYTES: usize =
        occurrence::PATH_DISCRIMINATOR - occurrence::COMPONENT_REFERENCE;
    let mut frame = View::over_retained(path.frame_bytes.as_ref());
    let length = frame.u32_le()?;
    let length = frame.counted(u64::from(length), 1)?.get();
    if length != header::RECORD_INDEX - header::CLASS_TAG
        || !frame.take(length)?.iter().all(u8::is_ascii_digit)
        || frame.u64_le()? != path.carrier_record_index
    {
        return None;
    }
    let length = frame.u32_le()?;
    let length = frame.counted(u64::from(length), 1)?.get();
    frame.skip(length)?;
    if frame.u8()? != 1 {
        return None;
    }
    let count = frame.u32_le()?;
    let count = frame
        .counted(u64::from(count), LOCAL_REFERENCE_BYTES + size_of::<u32>())?
        .get();
    if count != path.elements.len() {
        return None;
    }
    for element in &path.elements {
        if local_path_reference(&mut frame)? != element.record_index
            || frame.u32_le()? != element.discriminator
        {
            return None;
        }
    }
    if frame.u8()? != 0 {
        return None;
    }
    match (frame.u8()?, path.transform) {
        (0, Some(_)) => frame.skip(size_of_val(&IDENTITY))?,
        (1, None) => {}
        _ => return None,
    }
    let count = frame.u32_le()?;
    let count = frame
        .counted(u64::from(count), LOCAL_REFERENCE_BYTES)?
        .get();
    (0..count)
        .map(|_| local_path_reference(&mut frame))
        .collect()
}

impl<'a> Projector<'a> {
    fn new(sources: &'a LocalComponentSources<'a>) -> Self {
        let mut native_by_guid = BTreeMap::new();
        for occurrence in sources.occurrences {
            match native_by_guid.entry((
                crate::ids::native_stream(&occurrence.id)
                    .unwrap_or_default()
                    .to_owned(),
                occurrence.occurrence_guid.as_str().to_ascii_lowercase(),
            )) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some(occurrence));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    *entry.get_mut() = None;
                }
            }
        }
        let mut guid_stream_counts = BTreeMap::new();
        for (_, key) in native_by_guid.keys() {
            *guid_stream_counts.entry(key.clone()).or_default() += 1;
        }
        let paths::SupersededPaths { superseded, kept } =
            paths::superseded_paths(sources.paths, sources.occurrences, sources.components);
        Self {
            sources,
            native_by_guid,
            guid_stream_counts,
            definitions: BTreeMap::new(),
            occurrences: BTreeMap::new(),
            parents: BTreeMap::new(),
            unplaced: BTreeMap::new(),
            rejected: BTreeSet::new(),
            current_poses: 0,
            operation_current_poses: 0,
            path_poses: PathPoseOutcome::default(),
            superseded_paths: superseded,
            kept_paths: kept,
            cut_sourced: Vec::new(),
            derived: DerivedProjectionLosses::default(),
        }
    }

    fn occurrence_id(
        &self,
        stream: &str,
        key: &impl crate::records::mesh::OccurrenceIdentity,
    ) -> OccurrenceId {
        if self
            .guid_stream_counts
            .get(&key.identity_text().to_ascii_lowercase())
            .is_some_and(|count| *count > 1)
        {
            crate::record_ids::stream_component_occurrence_id(stream, key)
        } else {
            crate::record_ids::neutral_component_occurrence_id(key)
        }
    }

    fn stream_components(
        &self,
        carrier: &DesignComponentOccurrence,
    ) -> Option<(&'a str, &'a StreamComponents)> {
        let (stream, components) = self
            .sources
            .components
            .get_key_value(crate::ids::native_stream(&carrier.id)?)?;
        Some((stream.as_str(), components))
    }

    fn carrier_definition(
        &self,
        carrier: &DesignComponentOccurrence,
    ) -> Option<(&'a str, &'a ComponentDefinition)> {
        let (stream, components) = self.stream_components(carrier)?;
        Some((
            stream,
            components.roots.get(&carrier.component_record_index)?,
        ))
    }

    fn current_pose<'c>(
        &self,
        carrier: &'c DesignComponentOccurrence,
    ) -> Option<&'c crate::records::xref::XrefCurrentPose> {
        paths::current_pose(carrier, &self.superseded_paths)
    }

    /// The component-path pose of a carrier that the stream's root component
    /// contains.
    fn root_contained_pose(&self, carrier: &DesignComponentOccurrence) -> Option<[[f64; 4]; 4]> {
        let (_, components) = self.stream_components(carrier)?;
        let root = components.roots.get(&components.root_component?)?;
        let rows = self
            .current_pose(carrier)?
            .transform
            .map_or(IDENTITY, crate::records::xref::XrefPlacementTransform::rows);
        (root.root_entity == carrier.owner_entity).then_some(rows)
    }

    /// Give a root-contained occurrence that a component operation placed the
    /// pose of its component-path carrier.
    fn pose_placed_carrier(&mut self, key: &str, carrier: &DesignComponentOccurrence) {
        let Some(pose) = self.root_contained_pose(carrier).and_then(neutral_affine) else {
            return;
        };
        let Some((occurrence, Some(placed))) = self.occurrences.get_mut(key) else {
            return;
        };
        if placed.id != carrier.id || !self.path_poses.applied_instances.insert(key.to_owned()) {
            return;
        }
        occurrence.transform = Some(pose);
        self.current_poses += 1;
        self.operation_current_poses += 1;
    }

    /// Place one occurrence once. The first placement of an occurrence wins;
    /// [`Self::pose_placed_carrier`] replaces that of a component operation.
    fn place(
        &mut self,
        stream: &str,
        component: ComponentIdentity<'_>,
        occurrence_guid: &impl crate::records::mesh::OccurrenceIdentity,
        transform: impl Into<[[f64; 4]; 4]>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let occurrence_id = self.occurrence_id(stream, occurrence_guid);
        if self.occurrences.contains_key(occurrence_id.as_str()) {
            return Ok(());
        }
        let transform = neutral_transform(transform)?;
        let carrier = self
            .native_by_guid
            .get(&(
                stream.to_owned(),
                occurrence_guid.identity_text().to_ascii_lowercase(),
            ))
            .copied()
            .flatten();
        let definition = match carrier.and_then(|carrier| self.carrier_definition(carrier)) {
            Some((stream, root)) => self.naming_space_definition(stream, root),
            None => match component {
                ComponentIdentity::CarrierGuid(guid) => self.guid_definition(guid),
                ComponentIdentity::Record(record) => {
                    self.derived.definitions += 1;
                    self.reference_definition(stream, record)
                }
            },
        };
        let key = occurrence_id.as_str().to_owned();
        let mut occurrence = Occurrence::new(occurrence_id, definition, Some(transform));
        occurrence.native_ref = carrier
            .map(|carrier| carrier.id.clone())
            .and_then(native_record_id);
        occurrence.name = carrier
            .and_then(DesignComponentOccurrence::instance_name)
            .map(str::to_owned);
        self.occurrences.insert(key, (occurrence, carrier));
        Ok(())
    }

    fn place_derived(
        &mut self,
        stream: &str,
        construction: &crate::records::feature::assembly_features::DesignDerivedInstanceConstruction,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use crate::records::feature::assembly_features::DesignDerivedInstancePlacement;

        if matches!(
            construction.context_placement,
            DesignDerivedInstancePlacement::Matrix { .. }
        ) {
            self.derived.context_transforms += 1;
        }
        let unplaced_copy = construction.places_no_source();
        for source in &construction.sources {
            let Some(carrier) = source
                .relation
                .as_ref()
                .and_then(|relation| relation.carrier.as_ref())
            else {
                continue;
            };
            let native = self
                .native_by_guid
                .get(&(
                    stream.to_owned(),
                    carrier.occurrence_guid.as_str().to_ascii_lowercase(),
                ))
                .copied();
            if native.is_some_and(|value| value.is_none()) {
                continue;
            }
            let occurrence = self.occurrence_id(stream, &carrier.occurrence_guid);
            if self.occurrences.contains_key(occurrence.as_str()) {
                continue;
            }
            let posed = native
                .flatten()
                .and_then(|native| self.root_contained_pose(native))
                .and_then(neutral_affine)
                .is_some();
            let carrier_transform: [[f64; 4]; 4] = carrier.transform.into();
            let transform = match construction.placement_for(source.reference.target) {
                Some(placement) if neutral_affine(placement.value()).is_some() => {
                    let value = placement.value();
                    if !posed && value != carrier_transform {
                        self.derived.scope_placements += 1;
                    }
                    value
                }
                _ if neutral_affine(carrier_transform).is_some() => {
                    if unplaced_copy {
                        self.derived.unplaced_copies += 1;
                    } else {
                        self.derived.carrier_placements += usize::from(!posed);
                    }
                    carrier_transform
                }
                _ => {
                    self.derived.unrepresentable_placements += 1;
                    if let Some(Some(native)) = native {
                        self.rejected.insert(native.id.as_str());
                    }
                    continue;
                }
            };
            self.place(
                stream,
                ComponentIdentity::Record(carrier.component_record_index),
                &carrier.occurrence_guid,
                transform,
            )?;
            if unplaced_copy {
                if let Some((placed, _)) = self.occurrences.get_mut(occurrence.as_str()) {
                    placed.suppressed = Some(true);
                }
            }
        }
        Ok(())
    }

    /// Place every carrier that the root component contains at its
    /// component-path pose. A carrier without one keeps the placement of a
    /// component operation, or takes its own transform.
    fn place_root_contained_carriers(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let bodies_owned = match self.sources.bodies {
            None => Err(Unplaced::BodiesPending),
            Some(_) if !self.every_body_has_a_definition() => Err(Unplaced::BodyOutsideComponents),
            Some(_) => Ok(()),
        };
        for carrier in self.sources.occurrences {
            if self.rejected.contains(carrier.id.as_str())
                && self.current_pose(carrier).is_none_or(|pose| {
                    neutral_affine(
                        pose.transform
                            .map_or(IDENTITY, crate::records::xref::XrefPlacementTransform::rows),
                    )
                    .is_none()
                })
            {
                continue;
            }
            if self
                .stream_components(carrier)
                .is_some_and(|(_, components)| {
                    components
                        .root_component
                        .and_then(|root| components.roots.get(&root))
                        .is_some_and(|root| root.root_entity != carrier.owner_entity)
                })
            {
                continue;
            }
            let occurrence_id = self.occurrence_id(
                crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                &carrier.occurrence_guid,
            );
            if self.occurrences.contains_key(occurrence_id.as_str()) {
                self.pose_placed_carrier(occurrence_id.as_str(), carrier);
                continue;
            }
            let unplaced = if self
                .native_by_guid
                .get(&(
                    crate::ids::native_stream(&carrier.id)
                        .unwrap_or_default()
                        .to_owned(),
                    carrier.occurrence_guid.as_str().to_ascii_lowercase(),
                ))
                .copied()
                .flatten()
                .is_none()
            {
                Some(Unplaced::RepeatedGuid)
            } else {
                match self.stream_components(carrier).and_then(|(_, components)| {
                    components
                        .root_component
                        .and_then(|root| components.roots.get(&root))
                }) {
                    None => Some(Unplaced::NoRootComponent),
                    Some(_) if self.carrier_definition(carrier).is_none() => {
                        Some(Unplaced::DefinitionUnbound)
                    }
                    Some(_) => bodies_owned.err(),
                }
            };
            if let Some(reason) = unplaced {
                *self.unplaced.entry(reason).or_default() += 1;
                self.rejected.insert(carrier.id.as_str());
                continue;
            }
            // The root occurrence is the identity, so a root-contained
            // occurrence takes its component-path pose as its own placement.
            let current_pose = self.current_pose(carrier);
            let transform = match current_pose {
                Some(pose) => {
                    self.current_poses += 1;
                    pose.transform
                        .map_or(IDENTITY, crate::records::xref::XrefPlacementTransform::rows)
                }
                None => carrier
                    .transform()
                    .map_or(IDENTITY, |frame| frame.value.into()),
            };
            self.place(
                crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                ComponentIdentity::CarrierGuid(&carrier.component_guid),
                &carrier.occurrence_guid,
                transform,
            )?;
            if current_pose.is_some() {
                self.path_poses
                    .applied_instances
                    .insert(occurrence_id.as_str().to_owned());
            }
        }
        Ok(())
    }

    /// Place the occurrences contained by each stream's root component inside
    /// one identity root occurrence of that component.
    fn attach_root_occurrences(&mut self) {
        for (stream, components) in self.sources.components {
            let Some(root_record) = components.root_component else {
                continue;
            };
            let Some(root) = components.roots.get(&root_record) else {
                continue;
            };
            let root_occurrence = root_occurrence_id(self.sources.components, stream, root);
            let mut contained = false;
            for (key, (_, carrier)) in &self.occurrences {
                if carrier.is_some_and(|carrier| {
                    crate::ids::native_stream(&carrier.id) == Some(stream.as_str())
                        && carrier.owner_entity == root.root_entity
                }) {
                    self.parents.insert(key.clone(), root_occurrence.clone());
                    contained = true;
                }
            }
            if !contained {
                continue;
            }
            let definition = self.naming_space_definition(stream, root);
            let key = root_occurrence.as_str().to_owned();
            self.occurrences.insert(
                key,
                (
                    Occurrence::new(
                        root_occurrence,
                        definition,
                        Some(cadmpeg_ir::transform::Transform::identity()),
                    ),
                    None,
                ),
            );
        }
    }

    fn expand_nested_carriers(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let mut operation_placements = BTreeMap::new();
        for carrier in self.sources.occurrences {
            let nested = self
                .stream_components(carrier)
                .is_some_and(|(_, components)| {
                    components
                        .root_component
                        .and_then(|record| components.roots.get(&record))
                        .is_some_and(|root| root.root_entity != carrier.owner_entity)
                });
            if nested {
                let id = self.occurrence_id(
                    crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                    &carrier.occurrence_guid,
                );
                if let Some((occurrence, _)) = self.occurrences.remove(id.as_str()) {
                    if !self.path_poses.operation_placed.contains(id.as_str()) {
                        continue;
                    }
                    operation_placements.insert(
                        carrier.id.as_str(),
                        (
                            occurrence.transform.unwrap_or_default(),
                            occurrence.suppressed,
                        ),
                    );
                }
            }
        }
        for (stream, components) in self.sources.components {
            let Some(root) = components
                .root_component
                .and_then(|key| components.roots.get(&key))
            else {
                continue;
            };
            let mut owners = BTreeMap::new();
            for definition in components.roots.values() {
                owners
                    .entry(definition.root_entity)
                    .and_modify(|unique| *unique = false)
                    .or_insert(true);
            }
            let mut children = BTreeMap::<u64, Vec<&DesignComponentOccurrence>>::new();
            for carrier in
                self.sources.occurrences.iter().filter(|carrier| {
                    crate::ids::native_stream(&carrier.id) == Some(stream.as_str())
                })
            {
                let key = (
                    stream.clone(),
                    carrier.occurrence_guid.as_str().to_ascii_lowercase(),
                );
                let rejection = if self.native_by_guid.get(&key).copied().flatten().is_none() {
                    Some(Unplaced::RepeatedGuid)
                } else if owners.get(&carrier.owner_entity) != Some(&true) {
                    Some(Unplaced::OwnerUnbound)
                } else {
                    None
                };
                if let Some(reason) = rejection {
                    if self.rejected.insert(carrier.id.as_str()) {
                        *self.unplaced.entry(reason).or_default() += 1;
                    }
                    self.occurrences.remove(
                        self.occurrence_id(
                            crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                            &carrier.occurrence_guid,
                        )
                        .as_str(),
                    );
                    continue;
                }
                children
                    .entry(carrier.owner_entity)
                    .or_default()
                    .push(carrier);
            }
            let mut colors = BTreeMap::<u64, u8>::new();
            let mut cyclic = BTreeSet::new();
            for definition in components.roots.values() {
                let mut stack = vec![(definition.root_entity, false)];
                while let Some((entity, exit)) = stack.pop() {
                    if exit {
                        colors.insert(entity, 2);
                        continue;
                    }
                    if colors.contains_key(&entity) {
                        continue;
                    }
                    colors.insert(entity, 1);
                    stack.push((entity, true));
                    for carrier in children.get(&entity).into_iter().flatten().rev() {
                        if carrier.has_fixed_source_record() {
                            continue;
                        }
                        let Some(target) = components.roots.get(&carrier.component_record_index)
                        else {
                            continue;
                        };
                        if colors.get(&target.root_entity) == Some(&1) {
                            cyclic.insert(carrier.id.as_str());
                        } else if !colors.contains_key(&target.root_entity) {
                            stack.push((target.root_entity, false));
                        }
                    }
                }
            }
            let sourced = sourced_cycle_links(&children, components, &cyclic);
            self.cut_sourced.extend(&sourced);
            cyclic.extend(sourced);
            *self.unplaced.entry(Unplaced::OwnerCycle).or_default() += cyclic.len();
            for carrier in children
                .values()
                .flatten()
                .filter(|carrier| cyclic.contains(carrier.id.as_str()))
            {
                self.occurrences.remove(
                    self.occurrence_id(
                        crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                        &carrier.occurrence_guid,
                    )
                    .as_str(),
                );
            }
            let root_id = root_occurrence_id(self.sources.components, stream, root);
            let mut stack = Vec::new();
            if self.occurrences.contains_key(root_id.as_str()) {
                stack.push((root_id, root.root_entity, 1_u64));
            }
            let mut reached = BTreeSet::new();
            let mut limited = BTreeSet::new();
            while let Some((parent, entity, depth)) = stack.pop() {
                for carrier in children.get(&entity).into_iter().flatten() {
                    if cyclic.contains(carrier.id.as_str()) {
                        continue;
                    }
                    let Some(target) = components.roots.get(&carrier.component_record_index) else {
                        if reached.insert(carrier.id.as_str()) {
                            *self
                                .unplaced
                                .entry(Unplaced::DefinitionUnbound)
                                .or_default() += 1;
                        }
                        continue;
                    };
                    let native_id = self.occurrence_id(
                        crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                        &carrier.occurrence_guid,
                    );
                    let nested = entity != root.root_entity;
                    if !nested && !self.occurrences.contains_key(native_id.as_str()) {
                        continue;
                    }
                    reached.insert(carrier.id.as_str());
                    if depth >= self.sources.limits.max_recursion_depth
                        || cadmpeg_core::decode::u64_from_index(self.occurrences.len())
                            >= self.sources.limits.max_entities
                    {
                        limited.insert(target.root_entity);
                        *self.unplaced.entry(Unplaced::ExpansionLimit).or_default() += 1;
                        continue;
                    }
                    let id = if nested {
                        crate::ids::nested_occurrence_id(&parent, &native_id)
                    } else {
                        native_id.clone()
                    };
                    if nested {
                        let (transform, suppressed) = operation_placements
                            .get(carrier.id.as_str())
                            .copied()
                            .map_or_else(
                                || {
                                    neutral_transform(
                                        carrier
                                            .transform()
                                            .map_or(IDENTITY, |frame| frame.value.into()),
                                    )
                                    .map(|transform| (transform, None))
                                },
                                Ok,
                            )?;
                        let definition = self.naming_space_definition(stream, target);
                        let mut occurrence =
                            Occurrence::new(id.clone(), definition, Some(transform));
                        occurrence.suppressed = suppressed;
                        occurrence.native_ref = native_record_id(carrier.id.clone());
                        occurrence.name = carrier.instance_name().map(str::to_owned);
                        self.parents.insert(id.as_str().to_owned(), parent.clone());
                        self.occurrences
                            .insert(id.as_str().to_owned(), (occurrence, Some(carrier)));
                    }
                    reached.insert(carrier.id.as_str());
                    stack.push((id, target.root_entity, depth + 1));
                }
            }
            let mut pending = limited.iter().copied().collect::<Vec<_>>();
            while let Some(entity) = pending.pop() {
                for carrier in children.get(&entity).into_iter().flatten() {
                    if let Some(target) = components.roots.get(&carrier.component_record_index) {
                        if limited.insert(target.root_entity) {
                            pending.push(target.root_entity);
                        }
                    }
                }
            }
            for carrier in children.values().flatten() {
                if carrier.owner_entity == root.root_entity {
                    continue;
                }
                let native_id = self.occurrence_id(
                    crate::ids::native_stream(&carrier.id).unwrap_or_default(),
                    &carrier.occurrence_guid,
                );
                self.occurrences.remove(native_id.as_str());
                if !reached.contains(carrier.id.as_str())
                    && !cyclic.contains(carrier.id.as_str())
                    && !limited.contains(&carrier.owner_entity)
                {
                    *self.unplaced.entry(Unplaced::OwnerUninstanced).or_default() += 1;
                }
            }
        }
        self.unplaced.retain(|_, count| *count != 0);
        Ok(())
    }

    /// The product of the placements from the root occurrence down to and
    /// including `key`.
    fn world_of(&self, key: &str) -> Option<cadmpeg_ir::transform::Transform> {
        world_in(&self.occurrences, &self.parents, key)
    }

    /// Give each local occurrence that one component-path carrier names the
    /// carrier's world pose, outermost occurrence first, as
    /// `inverse(parent world) * pose`. A carrier names an occurrence by its
    /// component, its own record and its innermost containing records; it
    /// applies only when exactly one expanded occurrence matches. Two
    /// carriers that pose one occurrence differently apply to neither.
    fn apply_path_poses(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        self.path_poses.path_streams = self
            .sources
            .paths
            .iter()
            .filter_map(|path| crate::ids::native_stream(&path.id))
            .map(str::to_owned)
            .collect();
        if self.sources.paths.is_empty() {
            return Ok(());
        }
        let mut carriers = BTreeMap::<(&str, u64), &DesignComponentOccurrence>::new();
        for carrier in self.sources.occurrences {
            if let Some(stream) = crate::ids::native_stream(&carrier.id) {
                carriers.insert((stream, u64::from(carrier.record_index)), carrier);
            }
        }
        let mut instances = Vec::new();
        for (key, (_, carrier)) in &self.occurrences {
            let Some(carrier) = carrier else {
                continue;
            };
            let Some((stream, _)) = self.stream_components(carrier) else {
                continue;
            };
            let mut ancestors = Vec::new();
            let mut sourced = carrier.has_fixed_source_record();
            let mut parent = self.parents.get(key.as_str());
            for _ in 0..=self.occurrences.len() {
                let Some(above_key) = parent else {
                    break;
                };
                let Some((_, above_carrier)) = self.occurrences.get(above_key.as_str()) else {
                    break;
                };
                if let Some(above_carrier) = above_carrier {
                    ancestors.push(u64::from(above_carrier.record_index));
                    sourced |= above_carrier.has_fixed_source_record();
                }
                parent = self.parents.get(above_key.as_str());
            }
            instances.push(PathInstance {
                key: key.clone(),
                stream: stream.to_owned(),
                record: u64::from(carrier.record_index),
                ancestors,
                sourced,
            });
        }
        let mut resolved = BTreeMap::<usize, Vec<&DesignComponentPath>>::new();
        let mut ambiguous = Vec::<(&DesignComponentPath, Vec<usize>)>::new();
        let mut superseded_only = BTreeSet::<usize>::new();
        for path in self.sources.paths {
            use crate::records::component_path::DesignComponentPathElementKind as Kind;
            let stream = crate::ids::native_stream(&path.id).unwrap_or_default();
            let of_kind = |kind: Kind| {
                path.elements
                    .iter()
                    .filter(|element| element.kind == kind)
                    .map(|element| element.record_index)
                    .collect::<Vec<_>>()
            };
            let (components, occurrences) = (of_kind(Kind::Component), of_kind(Kind::Occurrence));
            let root_instances = self
                .sources
                .components
                .get(stream)
                .map(|components| &components.root_instances);
            let distinct = path
                .elements
                .iter()
                .map(|element| element.record_index)
                .collect::<BTreeSet<_>>()
                .len()
                == path.elements.len()
                && path.elements.iter().all(|element| {
                    element.kind != Kind::Other
                        || root_instances.is_some_and(|roots| roots.contains(&element.record_index))
                });
            let target = occurrences
                .iter()
                .copied()
                .filter(|record| {
                    carriers.get(&(stream, *record)).is_some_and(|carrier| {
                        components.first() == Some(&carrier.component_record_index)
                    })
                })
                .collect::<Vec<_>>();
            let (true, [_], [target]) = (distinct, components.as_slice(), target.as_slice()) else {
                self.path_poses.unresolved += 1;
                self.path_poses.blocked_streams.insert(stream.to_owned());
                continue;
            };
            if let Some(carrier) = carriers.get(&(stream, *target)) {
                self.path_poses.path_targets.insert(carrier.id.clone());
            }
            let root_contained = carriers.get(&(stream, *target)).is_some_and(|carrier| {
                self.stream_components(carrier)
                    .and_then(|(_, stream_components)| {
                        stream_components
                            .root_component
                            .and_then(|record| stream_components.roots.get(&record))
                    })
                    .is_some_and(|root| root.root_entity == carrier.owner_entity)
            });
            // A root-contained current pose is applied by its own route, but
            // only to a carrier that was placed; a path that names an
            // unplaced carrier resolves to nothing and blocks its stream.
            if root_contained
                && carriers
                    .get(&(stream, *target))
                    .is_some_and(|carrier| self.current_pose(carrier).is_some())
                && instances
                    .iter()
                    .any(|instance| instance.stream == stream && instance.record == *target)
            {
                continue;
            }
            let named = occurrences
                .iter()
                .copied()
                .filter(|record| record != target)
                .collect::<BTreeSet<_>>();
            let closing = root_instances
                .and_then(|roots| paths::occurrence_chain(path, roots))
                .filter(|chain| {
                    instances.iter().any(|instance| {
                        instance.stream == stream
                            && instance.record == *target
                            && instance.closes(chain)
                    })
                });
            let mut matching = instances
                .iter()
                .enumerate()
                .filter(|(_, instance)| {
                    instance.stream == stream
                        && instance.record == *target
                        && closing.as_ref().is_none_or(|chain| instance.closes(chain))
                        && instance.ancestors.len() >= named.len()
                        && instance.ancestors[..named.len()]
                            .iter()
                            .copied()
                            .collect::<BTreeSet<_>>()
                            == named
                })
                .map(|(ordinal, _)| ordinal)
                .collect::<Vec<_>>();
            if matching.iter().any(|ordinal| !instances[*ordinal].sourced) {
                matching.retain(|ordinal| !instances[*ordinal].sourced);
            }
            let superseded = self
                .superseded_paths
                .contains(&(stream, path.carrier_record_index));
            match matching.as_slice() {
                [] => {
                    self.path_poses.unresolved += 1;
                    self.path_poses.blocked_streams.insert(stream.to_owned());
                }
                ordinals if superseded => {
                    self.path_poses.superseded += 1;
                    superseded_only.extend(ordinals);
                }
                [ordinal] => resolved.entry(*ordinal).or_default().push(path),
                _ => ambiguous.push((path, matching)),
            }
        }
        let claimed = resolved.keys().copied().collect::<BTreeSet<_>>();
        for ordinal in superseded_only {
            if !claimed.contains(&ordinal)
                && !ambiguous
                    .iter()
                    .any(|(_, candidates)| candidates.contains(&ordinal))
            {
                self.path_poses
                    .superseded_instances
                    .insert(instances[ordinal].key.clone());
            }
        }
        let rows_of = |path: &DesignComponentPath| {
            path.transform.map_or(
                IDENTITY,
                crate::records::component_path::ComponentPathTransform::rows,
            )
        };
        let mut jobs = Vec::new();
        for (ordinal, paths) in resolved {
            let first = rows_of(paths[0]);
            let agree = paths.iter().all(|path| {
                rows_of(path)
                    .iter()
                    .flatten()
                    .zip(first.iter().flatten())
                    .all(|(left, right)| (left - right).abs() <= EPS_PATH_POSE_AGREE)
            });
            if agree {
                jobs.push((
                    instances[ordinal].ancestors.len(),
                    ordinal,
                    PathJob::Single(first),
                ));
            } else {
                self.path_poses.disagreeing += 1;
                self.path_poses
                    .blocked_streams
                    .insert(instances[ordinal].stream.clone());
            }
        }
        let mut groups = BTreeMap::<(&str, u64), Vec<(&DesignComponentPath, Vec<usize>)>>::new();
        for (path, candidates) in ambiguous {
            let Some(&first) = candidates.first() else {
                continue;
            };
            let target = &instances[first];
            groups
                .entry((target.stream.as_str(), target.record))
                .or_default()
                .push((path, candidates));
        }
        for (index, carriers) in groups.values().enumerate() {
            // A candidate's world pose depends on every ancestor above it,
            // so the group waits for the deepest candidate's ancestors.
            let depth = carriers
                .iter()
                .flat_map(|(_, candidates)| candidates)
                .map(|ordinal| instances[*ordinal].ancestors.len())
                .max()
                .unwrap_or_default();
            jobs.push((depth, usize::MAX - index, PathJob::Group(index)));
        }
        let groups = groups.into_values().collect::<Vec<_>>();
        jobs.sort_by_key(|(depth, ordinal, _)| (*depth, *ordinal));
        for (_, ordinal, job) in jobs {
            match job {
                PathJob::Single(rows) => {
                    let key = instances[ordinal].key.as_str();
                    if let Some(local) = self.path_local_pose(key, rows)? {
                        self.set_path_pose(key, local);
                    } else {
                        self.path_poses.unresolved += 1;
                        self.path_poses
                            .blocked_streams
                            .insert(instances[ordinal].stream.clone());
                    }
                }
                PathJob::Group(index) => {
                    self.infer_path_group(&instances, &groups[index], &claimed, &rows_of)?;
                }
            }
        }
        Ok(())
    }

    /// `inverse(parent world) * pose` for the occurrence `key`, in
    /// millimetres, with the parent's corrections already applied.
    fn path_local_pose(
        &self,
        key: &str,
        rows: [[f64; 4]; 4],
    ) -> Result<Option<cadmpeg_ir::transform::Transform>, cadmpeg_core::CodecError> {
        if !self.occurrences.contains_key(key) {
            return Ok(None);
        }
        let parent_world = match self.parents.get(key) {
            None => Some(cadmpeg_ir::transform::Transform::identity()),
            Some(parent) => self.world_of(parent.as_str()),
        };
        let pose = neutral_transform(rows)?;
        Ok(parent_world
            .and_then(|world| world.try_inverse_affine().ok())
            .and_then(|inverse| inverse.compose(pose).ok()))
    }

    /// Replace the placement of `key` by `local` and count the change.
    fn set_path_pose(&mut self, key: &str, local: cadmpeg_ir::transform::Transform) {
        let Some((occurrence, carrier)) = self.occurrences.get_mut(key) else {
            return;
        };
        let stored = occurrence.transform.unwrap_or_default();
        if !local.agrees_with(stored, EPS_PATH_POSE_SHIFT_MM, EPS_PATH_POSE_LINEAR) {
            let shift = (local.translation().get() - stored.translation().get()).norm();
            self.path_poses.changed += 1;
            self.path_poses.largest_shift_mm = self.path_poses.largest_shift_mm.max(shift);
        }
        if let Some(carrier) = carrier {
            self.path_poses.applied_carriers.insert(carrier.id.clone());
        }
        self.path_poses.applied_instances.insert(key.to_owned());
        occurrence.transform = Some(local);
    }

    /// Assign the carriers of one target to distinct instances. The
    /// assignment applies only when exactly one full assignment gives every
    /// carrier the same definition-local pose; the search stops past
    /// [`MAX_PATH_ASSIGNMENT_STEPS`] steps.
    fn infer_path_group(
        &mut self,
        instances: &[PathInstance],
        carriers: &[(&DesignComponentPath, Vec<usize>)],
        claimed: &BTreeSet<usize>,
        rows_of: &dyn Fn(&DesignComponentPath) -> [[f64; 4]; 4],
    ) -> Result<(), cadmpeg_core::CodecError> {
        // Per carrier, the candidates with their definition-local poses.
        let mut options = Vec::new();
        for (path, candidates) in carriers {
            let mut row = Vec::new();
            for ordinal in candidates {
                if claimed.contains(ordinal) {
                    continue;
                }
                let key = instances[*ordinal].key.as_str();
                if let Some(local) = self.path_local_pose(key, rows_of(path))? {
                    row.push((*ordinal, local));
                }
            }
            options.push(row);
        }
        let mut order = (0..carriers.len()).collect::<Vec<_>>();
        order.sort_by_key(|carrier| (options[*carrier].len(), *carrier));
        let mut search = AssignmentSearch {
            options: &options,
            order: &order,
            chosen: Vec::new(),
            steps: 0,
            found: Vec::new(),
        };
        search.descend();
        match (
            search.steps > MAX_PATH_ASSIGNMENT_STEPS,
            search.found.as_slice(),
        ) {
            (false, [assignment]) => {
                for (&carrier, &ordinal) in order.iter().zip(assignment) {
                    // An inferred assignment names no one occurrence.
                    self.path_poses
                        .blocked_streams
                        .insert(instances[ordinal].stream.clone());
                    let key = instances[ordinal].key.as_str();
                    if let Some(local) = self.path_local_pose(key, rows_of(carriers[carrier].0))? {
                        self.set_path_pose(key, local);
                    }
                }
                self.path_poses.inferred_carriers += carriers.len();
                self.path_poses.inferred_instances += assignment.len();
                self.path_poses.inferred_groups += 1;
            }
            _ => {
                self.path_poses.unresolved += carriers.len();
                for (_, candidates) in carriers {
                    for &ordinal in candidates {
                        self.path_poses
                            .blocked_streams
                            .insert(instances[ordinal].stream.clone());
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether the closing matrix of `carrier` is its placement: its stream
    /// stores no component-path record, or it reads every component-path
    /// record it stores as a path, each names one expanded occurrence, and
    /// none names `carrier` as its target.
    fn closing_matrix_assumed(&self, carrier: &DesignComponentOccurrence) -> bool {
        self.pathless_stream(carrier)
            || (!self.path_poses.path_targets.contains(&carrier.id)
                && self
                    .stream_components(carrier)
                    .is_some_and(|(stream, components)| {
                        components.unadmitted_paths == 0
                            && !self.path_poses.blocked_streams.contains(stream)
                            && self.path_poses.path_streams.contains(stream)
                    }))
    }

    /// Whether the stream of `carrier` stores no component-path record.
    fn pathless_stream(&self, carrier: &DesignComponentOccurrence) -> bool {
        self.stream_components(carrier)
            .is_some_and(|(stream, components)| {
                components.stored_paths == 0
                    && components.unadmitted_paths == 0
                    && !self.path_poses.path_streams.contains(stream)
            })
    }

    /// Keep object snapshots with unresolved body frames in their stored frame.
    fn reject_unproven_object_poses(&mut self) {
        let unnamed = |key: &String, carrier: &DesignComponentOccurrence| {
            carrier.needs_object_pose_proof()
                && carrier.transform().is_some()
                && !self.path_poses.applied_instances.contains(key)
                && !self.path_poses.superseded_instances.contains(key)
        };
        let mut rejected = self
            .occurrences
            .iter()
            .filter_map(|(key, (_, carrier))| {
                carrier
                    .filter(|carrier| {
                        unnamed(key, carrier) && !self.closing_matrix_assumed(carrier)
                    })
                    .map(|_| key.clone())
            })
            .collect::<BTreeSet<_>>();
        loop {
            let descendants = self
                .occurrences
                .keys()
                .filter_map(|key| {
                    self.parents
                        .get(key.as_str())
                        .filter(|parent| rejected.contains(parent.as_str()))
                        .map(|_| key.clone())
                })
                .collect::<Vec<_>>();
            let before = rejected.len();
            rejected.extend(descendants);
            if rejected.len() == before {
                break;
            }
        }
        self.path_poses.marked_prelude_placements = self
            .occurrences
            .iter()
            .filter(|(key, (_, carrier))| {
                !rejected.contains(key.as_str())
                    && !self.path_poses.applied_instances.contains(key.as_str())
                    && !self.path_poses.operation_placed.contains(key.as_str())
                    && carrier.is_some_and(|carrier| {
                        carrier.has_marked_object_prelude() && carrier.transform().is_some()
                    })
            })
            .count();
        let (pathless, with_paths): (Vec<_>, Vec<_>) = self
            .occurrences
            .iter()
            .filter_map(|(key, (_, carrier))| {
                carrier.filter(|carrier| {
                    !rejected.contains(key.as_str())
                        && !self.path_poses.operation_placed.contains(key.as_str())
                        && unnamed(key, carrier)
                })
            })
            .partition(|carrier| self.pathless_stream(carrier));
        self.path_poses.object_prelude_placements = with_paths.len();
        self.path_poses.pathless_prelude_placements = pathless.len();
        self.path_poses.ordinal_prefix_one_placements = self
            .occurrences
            .iter()
            .filter(|(key, (_, carrier))| {
                !rejected.contains(key.as_str())
                    && carrier
                        .is_some_and(DesignComponentOccurrence::has_one_byte_ordinal_prefix_one)
            })
            .count();
        for key in rejected {
            if let Some((_, carrier)) = self.occurrences.remove(&key) {
                if let Some(carrier) = carrier {
                    self.rejected.insert(carrier.id.as_str());
                }
                *self
                    .unplaced
                    .entry(Unplaced::ObjectPoseUnresolved)
                    .or_default() += 1;
            }
        }
    }

    fn retain_unplaced_definitions(&mut self) {
        for (stream, components) in self.sources.components {
            if components.roots.len() == 1 {
                continue;
            }
            for root in components.roots.values() {
                self.naming_space_definition(stream, root);
            }
        }
    }

    fn finish(mut self) -> Result<LocalComponentProjection, cadmpeg_core::CodecError> {
        let fallback_bodies = self
            .sources
            .body_bindings
            .iter()
            .filter(|binding| binding.component_owner.is_none())
            .filter_map(|binding| binding.body.as_ref())
            .collect::<BTreeSet<_>>();
        let instanced_definitions = self
            .occurrences
            .values()
            .map(|(occurrence, _)| occurrence.prototype.as_str())
            .collect::<BTreeSet<_>>();
        let agreed_bodies = agreed_fallback_bodies(
            &self.occurrences,
            &self.parents,
            &self.definitions,
            self.sources,
        );
        let mut stored_definitions = Vec::new();
        for definition in self.definitions.values_mut() {
            if !instanced_definitions.contains(definition.id.as_str()) {
                continue;
            }
            let mut stored_bodies = Vec::new();
            definition.bodies.retain(|body| {
                if fallback_bodies.contains(body) && !agreed_bodies.contains(body) {
                    stored_bodies.push(body.clone());
                    false
                } else {
                    true
                }
            });
            if !stored_bodies.is_empty() {
                let id = ProductDefinitionId::mint(format!("{}/stored-frame", definition.id))
                    .map_err(|error| cadmpeg_core::CodecError::malformed(error.to_string()))?;
                let mut stored = component_definition(id, stored_bodies);
                stored.source_name.clone_from(&definition.source_name);
                stored_definitions.push(stored);
            }
        }
        for definition in stored_definitions {
            self.definitions
                .insert(definition.id.as_str().to_owned(), definition);
        }
        let owned_bodies = self
            .definitions
            .values()
            .flat_map(|definition| &definition.bodies)
            .collect::<BTreeSet<_>>();
        let held = self
            .definitions
            .values()
            .flat_map(|definition| {
                let id = definition.id.as_str();
                definition.bodies.iter().map(move |body| (id, body))
            })
            .collect::<BTreeSet<_>>();
        let mut unbound = BTreeMap::<&str, BTreeSet<BodyId>>::new();
        let mut roster_owners = 0_usize;
        let mut undefined_roster_owners = 0_usize;
        for binding in self.sources.body_bindings {
            let Some(body) = binding.body.as_ref() else {
                continue;
            };
            let Some(stream) = crate::ids::native_stream(binding.id()) else {
                continue;
            };
            let through_roster = binding
                .component_owner
                .as_ref()
                .filter(|owner| owner.roster.is_some());
            let undefined = through_roster.is_some_and(|owner| {
                let Some(record) = owner.component_for(binding.entity_suffix) else {
                    return true;
                };
                let root = self
                    .sources
                    .components
                    .get(stream)
                    .and_then(|components| components.roots.get(&record));
                let id = root.map_or_else(
                    || crate::ids::neutral_component_record_id(stream, record),
                    |root| crate::record_ids::neutral_component_id(&root.context_uuid),
                );
                let implicit = root.is_some() && !self.definitions.contains_key(id.as_str());
                !implicit && !held.contains(&(id.as_str(), body))
            });
            undefined_roster_owners += usize::from(undefined);
            roster_owners += usize::from(through_roster.is_some() && !undefined);
            if (binding.component_owner.is_none() || undefined)
                && self
                    .sources
                    .bodies
                    .is_some_and(|bodies| bodies.contains(body))
                && !owned_bodies.contains(body)
                && self.sources.components.contains_key(stream)
            {
                unbound.entry(stream).or_default().insert(body.clone());
            }
        }
        for (stream, bodies) in unbound {
            let id = ProductDefinitionId::mint(format!("{stream}:product-definition#stored-frame"))
                .map_err(|error| cadmpeg_core::CodecError::malformed(error.to_string()))?;
            let definition = component_definition(id, bodies.into_iter().collect());
            self.definitions
                .insert(definition.id.as_str().to_owned(), definition);
        }
        let stored_frame_occurrences =
            place_uninstanced_definitions(&mut self.occurrences, &self.definitions)?;
        let instance_names = self
            .occurrences
            .values()
            .filter(|(occurrence, carrier)| {
                carrier.is_some_and(|carrier| carrier.instance_name().is_some())
                    && occurrence.name.is_some()
            })
            .count();
        let both_forms = placed_by_both_forms(&self.occurrences, &self.parents);
        let mut occurrences = self.occurrences.into_values().collect::<Vec<_>>();
        occurrences.sort_by(|(left, left_carrier), (right, right_carrier)| {
            (
                left_carrier.map(DesignComponentOccurrence::byte_offset),
                left.id.as_str(),
            )
                .cmp(&(
                    right_carrier.map(DesignComponentOccurrence::byte_offset),
                    right.id.as_str(),
                ))
        });
        let placements = occurrences
            .iter()
            .map(|(occurrence, _)| {
                (
                    occurrence.id.clone(),
                    self.parents.get(occurrence.id.as_str()).cloned(),
                )
            })
            .collect::<Vec<_>>();
        let mut occurrences = occurrences
            .into_iter()
            .map(|(occurrence, _)| occurrence)
            .collect::<Vec<_>>();
        occurrences.sort_by(|left, right| left.id.cmp(&right.id));
        let native_poses = self
            .sources
            .occurrences
            .iter()
            .filter(|carrier| paths::current_pose(carrier, &self.superseded_paths).is_some())
            .count()
            .checked_sub(self.current_poses)
            .and_then(|count| {
                count.checked_sub(
                    self.sources
                        .occurrences
                        .iter()
                        .filter(|carrier| {
                            paths::current_pose(carrier, &self.superseded_paths).is_some()
                                && self.path_poses.applied_carriers.contains(&carrier.id)
                        })
                        .count(),
                )
            })
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "Fusion Design placed more current poses than its carriers hold",
                )
            })?;
        let fallback_owners =
            self.sources
                .body_bindings
                .iter()
                .filter(|binding| {
                    binding.body.is_some()
                        && binding.component_owner.is_none()
                        && !binding.component_owner_unresolved
                        && self.sources.components.contains_key(
                            crate::ids::native_stream(binding.id()).unwrap_or_default(),
                        )
                })
                .count();
        let unresolved_owners = self
            .sources
            .body_bindings
            .iter()
            .filter(|binding| binding.body.is_some() && binding.component_owner_unresolved)
            .count();
        let mut losses: Vec<LossNote> = self
            .unplaced
            .into_iter()
            .map(|(reason, count)| {
                match reason {
                    Unplaced::OwnerUnbound => F3dLossCode::LocalOccurrenceOwnerUnbound,
                    Unplaced::OwnerCycle => F3dLossCode::LocalOccurrenceOwnerCycle,
                    Unplaced::ExpansionLimit => F3dLossCode::LocalOccurrenceExpansionLimit,
                    _ => F3dLossCode::LocalOccurrenceUnplaced,
                }
                .note(if reason == Unplaced::ExpansionLimit {
                    format!(
                        "{count} local instance subtree(s) are not expanded: {}",
                        reason.reason()
                    )
                } else {
                    format!(
                        "{count} local component occurrence(s) are not placed: {}",
                        reason.reason()
                    )
                })
            })
            .collect();
        if !self.cut_sourced.is_empty() {
            losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "in a cycle of the component owner graph, the link of each fixed local component-occurrence frame with a source reference is assumed not to hold: {}",
                self.cut_sourced.join(", ")
            )));
        }
        if !both_forms.is_empty() {
            let components = both_forms
                .iter()
                .map(|(stream, record)| format!("{record} of {stream}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "components with an occurrence that a fixed local component-occurrence frame with a source reference places, itself or through an occurrence above it, and one that no such frame places are assumed to have both occurrences; a path, copy, pattern, insert or external reference that fits several of them is assumed to name the one without such a frame: {components}"
            )));
        }
        if !self.kept_paths.is_empty() {
            let carriers = self
                .kept_paths
                .iter()
                .map(|(stream, record)| format!("{record} of {stream}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "component-path carriers whose occurrence chain passes a fixed local component-occurrence frame with a source reference and leaves its containers are assumed not to be superseded: {carriers}"
            )));
        }
        if self.current_poses != 0 {
            let operations = match self.operation_current_poses {
                0 => String::new(),
                count => format!(
                    ", and the placements that component operations state for {count} of them stay in the native scopes"
                ),
            };
            losses.push(F3dLossCode::LocalOccurrenceCurrentPose.note(format!(
                "{} local occurrence(s) in the root component take their current pose from a component-path carrier; their stored placements stay in the native frames{operations}",
                self.current_poses
            )));
        }
        if self.path_poses.changed != 0 {
            losses.push(F3dLossCode::LocalOccurrencePathPose.note(format!(
                "{} local occurrence(s) take the world pose of their component-path carrier in place of their stored placement; the largest translation change is {:.3} mm",
                self.path_poses.changed, self.path_poses.largest_shift_mm
            )));
        }
        if self.path_poses.inferred_carriers != 0 {
            losses.push(F3dLossCode::LocalOccurrencePathPoseInferred.note(format!(
                "{} component-path carrier(s) name several expanded local occurrences; {} occurrence(s) in {} target(s) take them by the one assignment to distinct occurrences that gives every definition-local pose the same value",
                self.path_poses.inferred_carriers,
                self.path_poses.inferred_instances,
                self.path_poses.inferred_groups
            )));
        }
        if self.path_poses.marked_prelude_placements != 0 {
            losses.push(F3dLossCode::LocalOccurrenceMarkedPreludeAssumed.note(format!(
                "{} local occurrence(s) are placed from the closing matrix of an object-prelude carrier with a source marker and no component-path proof; the reference frame of that matrix is assumed to be the component frame",
                self.path_poses.marked_prelude_placements
            )));
        }
        if self.path_poses.object_prelude_placements != 0 {
            losses.push(F3dLossCode::LocalOccurrenceObjectPreludeAssumed.note(format!(
                "{} local occurrence(s) are placed from the closing matrix of an object-prelude carrier that no component-path carrier names as its target; every component-path carrier of its Design stream names an expanded occurrence, and the reference frame of the closing matrix is assumed to be the component frame",
                self.path_poses.object_prelude_placements
            )));
        }
        if self.path_poses.pathless_prelude_placements != 0 {
            losses.push(F3dLossCode::LocalOccurrencePathlessPreludeAssumed.note(format!(
                "{} local occurrence(s) are placed from the closing matrix of an object-prelude carrier in a Design stream that stores no component-path record; the closing matrix is assumed to be the current local placement in the component frame (DR-530)",
                self.path_poses.pathless_prelude_placements
            )));
        }
        if self.path_poses.ordinal_prefix_one_placements != 0 {
            losses.push(F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed.note(format!(
                "{} local occurrence(s) come from a carrier whose one-byte ordinal prefix is 1; the carrier is placed by the rules of the zero prefix, and the meaning of the value 1 is not known",
                self.path_poses.ordinal_prefix_one_placements
            )));
        }
        if self.path_poses.unresolved != 0 {
            losses.push(F3dLossCode::LocalOccurrencePathPoseUnresolved.note(format!(
                "{} component-path carrier(s) name no unique expanded local occurrence; they are not applied",
                self.path_poses.unresolved
            )));
        }
        if self.path_poses.superseded != 0 {
            losses.push(F3dLossCode::LocalOccurrencePathPoseSuperseded.note(format!(
                "{} component-path carrier(s) store an occurrence chain that the component structure does not contain; their poses are assumed to be older than the present container of the occurrence and stay native; {} occurrence(s) that no other carrier names take the placement in their present container (DR-1244)",
                self.path_poses.superseded,
                self.path_poses.superseded_instances.len()
            )));
        }
        if self.path_poses.disagreeing != 0 {
            losses.push(F3dLossCode::LocalOccurrencePathPoseDisagrees.note(format!(
                "{} local occurrence(s) are named by component-path carriers with different poses; they keep their stored placement",
                self.path_poses.disagreeing
            )));
        }
        if unresolved_owners != 0 {
            losses.push(F3dLossCode::ComponentBodyOwnerUnresolved.note(format!(
                "{unresolved_owners} solved body binding(s) have no unique admitted Body-container component owner."
            )));
        }
        if undefined_roster_owners != 0 {
            losses.push(F3dLossCode::ComponentBodyOwnerUnresolved.note(format!(
                "{undefined_roster_owners} solved body binding(s) keep their stored frames because no product definition of the component definition that the owner roster names holds the body (DR-114)."
            )));
        }
        if roster_owners != 0 {
            losses.push(F3dLossCode::ComponentBodyOwnerRosterAssumed.note(format!(
                "{roster_owners} solved body binding(s) are in a Body container whose owner is not a component definition; the component definition of the roster that lists that owner is assumed to own them, and each occurrence of it places them (DR-114)"
            )));
        }
        if stored_frame_occurrences != 0 {
            losses.push(F3dLossCode::StoredFrameOccurrence.note(format!(
                "{stored_frame_occurrences} component definition(s) own bodies but have no placed occurrence; each is placed once below the document root with the identity transform, so its bodies keep their stored frames"
            )));
        }
        if instance_names != 0 {
            losses.push(F3dLossCode::LocalOccurrenceInstanceNameAssumed.note(format!(
                "{instance_names} local occurrence(s) take the instance name of their carrier frame as their occurrence name; the role of that name is assumed (DR-1100)"
            )));
        }
        if !agreed_bodies.is_empty() {
            losses.push(F3dLossCode::ComponentBodyOwnerPlacementAgreed.note(format!(
                "{} body(ies) without Body-container membership have several candidate owners, and every candidate places them at the stored frame; the owner is unproven and the bodies stay in their entity-cluster component at that placement.",
                agreed_bodies.len()
            )));
        }
        if fallback_owners != 0 {
            losses.push(F3dLossCode::ComponentBodyOwnerFallback.note(format!(
                "{fallback_owners} solved body binding(s) keep their stored frames because their Body-container component ownership is unadmitted."
            )));
        }
        if native_poses != 0 {
            losses.push(F3dLossCode::LocalOccurrenceCurrentPoseNative.note(format!(
                "{native_poses} local occurrence(s) keep their stored placement; the pose of their component-path carrier stays native"
            )));
        }
        for (count, code, message) in [
            (self.derived.carrier_placements, F3dLossCode::FeatureDerivedInstanceCarrierPlacementAssumed,
             "occurrence placement(s) use the carrier matrix because the scope has no unique usable source matrix (DR-486)"),
            (self.derived.unplaced_copies, F3dLossCode::FeatureDerivedInstanceUnplacedSuppressed,
             "occurrence carrier(s) are out of the product because their DerivedInstance scope stores an empty source placement run; their instances are stated as suppressed at the carrier matrix, or at their component-path pose where one applies"),
            (self.derived.scope_placements, F3dLossCode::FeatureDerivedInstanceScopePlacementAssumed,
             "occurrence placement(s) use the scope source matrix in place of a different carrier matrix; both values stay native (DR-486)"),
            (self.derived.context_transforms, F3dLossCode::FeatureDerivedInstanceContextTransformAssumed,
             "DerivedInstance context matrix/matrices stay native and are not composed into the inserted occurrence placements (DR-487)"),
            (self.derived.unrepresentable_placements, F3dLossCode::FeatureDerivedInstancePlacementUnrepresentable,
             "derived source placement(s) exceed finite millimetre coordinates and stay native (DR-486)"),
            (self.derived.definitions, F3dLossCode::FeatureDerivedInstanceDefinitionUnresolved,
             "derived occurrence(s) reference partial component definitions identified by their stream and component record; definition metadata is unresolved (DR-75)"),
        ] {
            if count != 0 {
                losses.push(code.note(format!("{count} {message}.")));
            }
        }
        Ok(LocalComponentProjection {
            definitions: self.definitions.into_values().collect(),
            occurrences,
            placements,
            losses,
        })
    }

    /// Definition identified by a component naming space.
    fn naming_space_definition(
        &mut self,
        stream: &str,
        root: &ComponentDefinition,
    ) -> ProductDefinitionId {
        let id = crate::record_ids::neutral_component_id(&root.context_uuid);
        if !self.definitions.contains_key(id.as_str()) {
            let bodies = self.definition_bodies(stream, root.root_entity);
            let mut definition = component_definition(id.clone(), bodies);
            definition.source_name.clone_from(&root.name);
            self.definitions.insert(id.as_str().to_owned(), definition);
        }
        id
    }

    /// Definition identified by a carrier GUID when no naming space binds the
    /// component record.
    fn guid_definition(&mut self, component_guid: &DesignRelaxedGuidText) -> ProductDefinitionId {
        let id = crate::record_ids::neutral_component_id(component_guid);
        if !self.definitions.contains_key(id.as_str()) {
            self.definitions.insert(
                id.as_str().to_owned(),
                component_definition(id.clone(), Vec::new()),
            );
        }
        id
    }

    fn reference_definition(&mut self, stream: &str, record: u64) -> ProductDefinitionId {
        let id = crate::ids::neutral_component_record_id(stream, record);
        if !self.definitions.contains_key(id.as_str()) {
            let mut bodies = self
                .sources
                .body_bindings
                .iter()
                .filter(|binding| {
                    crate::ids::native_stream(binding.id()) == Some(stream)
                        && binding
                            .component_owner
                            .as_ref()
                            .and_then(|owner| owner.component_for(binding.entity_suffix))
                            == Some(record)
                })
                .filter_map(|binding| binding.body.clone())
                .filter(|body| {
                    self.sources
                        .bodies
                        .is_none_or(|bodies| bodies.contains(body))
                })
                .collect::<Vec<_>>();
            bodies.sort();
            bodies.dedup();
            self.definitions.insert(
                id.as_str().to_owned(),
                component_definition(id.clone(), bodies),
            );
        }
        id
    }

    fn definition_bodies(&self, stream: &str, root_entity: u64) -> Vec<BodyId> {
        let mut bodies = self
            .sources
            .body_bindings
            .iter()
            .filter(|binding| {
                crate::ids::native_stream(binding.id()) == Some(stream)
                    && match &binding.component_owner {
                        Some(owner) => owner
                            .component_for(binding.entity_suffix)
                            .and_then(|component| {
                                self.sources.components.get(stream)?.roots.get(&component)
                            })
                            .is_some_and(|definition| definition.root_entity == root_entity),
                        None => {
                            !binding.component_owner_unresolved
                                && self
                                    .sources
                                    .components
                                    .get(stream)
                                    .is_some_and(|components| {
                                        components
                                            .cluster_owner(binding.entity_suffix)
                                            .is_some_and(|owner| owner.root_entity == root_entity)
                                    })
                        }
                    }
            })
            .filter_map(|binding| binding.body.clone())
            .filter(|body| {
                self.sources
                    .bodies
                    .is_none_or(|bodies| bodies.contains(body))
            })
            .collect::<Vec<_>>();
        bodies.sort();
        bodies.dedup();
        bodies
    }

    fn every_body_has_a_definition(&self) -> bool {
        let mut owned = BTreeSet::new();
        for binding in self.sources.body_bindings {
            let Some(components) = crate::ids::native_stream(binding.id())
                .and_then(|stream| self.sources.components.get(stream))
            else {
                continue;
            };
            let resolved = match &binding.component_owner {
                Some(owner) => owner
                    .component_for(binding.entity_suffix)
                    .is_some_and(|record| components.roots.contains_key(&record)),
                None => {
                    !binding.component_owner_unresolved
                        && components.cluster_owner(binding.entity_suffix).is_some()
                }
            };
            if resolved {
                owned.extend(binding.body.iter().cloned());
            }
        }
        self.sources.bodies.is_some_and(|bodies| {
            bodies.iter().all(|body| {
                self.sources
                    .hidden_bodies
                    .is_some_and(|hidden| hidden.contains(body))
                    || owned.contains(body)
            })
        })
    }
}

/// Where the component-ownership rule places the body of one body-map pair
/// in its Design stream.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Placement {
    /// In the naming space whose root entity this is.
    Definition(u64),
    /// In the component record of this index, which no naming space binds.
    Record(u64),
    /// In the stored-frame group of its stream.
    Group,
}

/// The owner that the component-ownership rule gives the body of a
/// history-only body-map pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HistoryPairOwner {
    /// The current bodies of the live pairs that the rule places with it.
    pub(crate) peers: BTreeSet<BodyId>,
    /// The definition of the naming space bound to its entity cluster.
    pub(crate) definition: Option<ProductDefinitionId>,
    /// The definition proven by the body's `BodyPresentation` terminal
    /// Body-container back-reference chain, when admitted.
    pub(crate) container_owner: Option<ProductDefinitionId>,
}

/// The owner of each history-only pair of `bindings`, by pair id. A
/// history-only pair has no Body-container owner, so its entity cluster
/// places it: in the naming space bound to the cluster, or in the
/// stored-frame group of its stream. A live pair is placed by its
/// Body-container owner, by its entity cluster where it has none, and in the
/// stored-frame group where its owner is unresolved. `bodies` holds the
/// current bodies.
pub(crate) fn history_pair_owners(
    bindings: &[DesignBodyBinding],
    components: &BTreeMap<String, StreamComponents>,
    bodies: Option<&BTreeSet<BodyId>>,
) -> std::collections::HashMap<String, HistoryPairOwner> {
    let cluster = |stream: &str, suffix: u64| {
        components
            .get(stream)
            .and_then(|components| components.cluster_owner(suffix))
    };
    let place = |binding: &DesignBodyBinding| {
        let stream = crate::ids::native_stream(binding.id())?;
        let placement = match &binding.component_owner {
            Some(owner) => {
                let component = owner.component_for(binding.entity_suffix)?;
                match components
                    .get(stream)
                    .and_then(|components| components.roots.get(&component))
                {
                    Some(root) => Placement::Definition(root.root_entity),
                    None => Placement::Record(component),
                }
            }
            None if binding.component_owner_unresolved => Placement::Group,
            None => cluster(stream, binding.entity_suffix).map_or(Placement::Group, |root| {
                Placement::Definition(root.root_entity)
            }),
        };
        Some((stream.to_owned(), placement))
    };
    let mut live = std::collections::HashMap::<_, BTreeSet<BodyId>>::new();
    for binding in bindings.iter().filter(|binding| !binding.history_only) {
        let Some(body) = binding
            .body
            .as_ref()
            .filter(|body| bodies.is_none_or(|bodies| bodies.contains(*body)))
        else {
            continue;
        };
        if let Some(placement) = place(binding) {
            live.entry(placement).or_default().insert(body.clone());
        }
    }
    bindings
        .iter()
        .filter(|binding| binding.history_only)
        .filter_map(|binding| {
            let placement = place(binding)?;
            let definition = cluster(&placement.0, binding.entity_suffix)
                .map(|root| crate::record_ids::neutral_component_id(&root.context_uuid));
            let peers = live.get(&placement).cloned().unwrap_or_default();
            Some((
                binding.id().clone(),
                HistoryPairOwner {
                    peers,
                    definition,
                    container_owner: None,
                },
            ))
        })
        .collect()
}

/// Attach proven Body-container component owners to `history_only` entries in
/// `history_owners` without altering `DesignBodyBinding` invariants.
pub(crate) fn attach_history_container_owners(
    history_owners: &mut std::collections::HashMap<String, HistoryPairOwner>,
    bindings: &[DesignBodyBinding],
    back_owners: &BTreeMap<(String, u64), u64>,
    components: &BTreeMap<String, StreamComponents>,
    definitions: &[ProductDefinition],
) {
    if back_owners.is_empty() {
        return;
    }
    let defined: BTreeSet<&ProductDefinitionId> = definitions
        .iter()
        .map(|definition| &definition.id)
        .collect();
    let document_root =
        cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product-definition#root").ok();
    let single_document_root = document_root
        .as_ref()
        .is_some_and(|root| defined.is_empty() || (defined.len() == 1 && defined.contains(root)));
    for binding in bindings.iter().filter(|binding| binding.history_only) {
        let Some(stream) = crate::ids::native_stream(binding.id()) else {
            continue;
        };
        let Some(&component_id) = back_owners.get(&(stream.to_owned(), binding.entity_suffix))
        else {
            continue;
        };
        let owner = match components.get(stream) {
            Some(stream_components) => {
                let root_match = stream_components.roots.get(&component_id).or_else(|| {
                    let mut matches = stream_components
                        .roots
                        .values()
                        .filter(|root| root.root_entity == component_id);
                    let first = matches.next()?;
                    matches.next().is_none().then_some(first)
                });
                match root_match {
                    Some(root) => {
                        let id = crate::record_ids::neutral_component_id(&root.context_uuid);
                        if defined.contains(&id) {
                            Some(id)
                        } else if stream_components.roots.len() == 1 && single_document_root {
                            document_root.clone()
                        } else {
                            None
                        }
                    }
                    None if stream_components.roots.is_empty() && single_document_root => {
                        document_root.clone()
                    }
                    None => None,
                }
            }
            None if single_document_root => document_root.clone(),
            None => None,
        };
        if let (Some(owner), Some(entry)) = (owner, history_owners.get_mut(binding.id().as_str())) {
            entry.container_owner = Some(owner);
        }
    }
}

/// States on each definition of `model` the part number and the description
/// that its component definition record stores. The file's root definition
/// states those of the root component of the one Design stream that states
/// components, where no occurrence places a definition of that component.
/// An only component is the root component. An empty text states no value.
/// The losses name what the definitions do not state.
pub(crate) fn state_component_properties(
    model: &mut cadmpeg_ir::document::Model,
    components: &BTreeMap<String, StreamComponents>,
) -> Vec<LossNote> {
    let mut definition_at = model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(at, definition)| (definition.id.clone(), at))
        .collect::<BTreeMap<_, _>>();
    let placed = model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.prototype.clone())
        .collect::<BTreeSet<_>>();
    let mut unread = 0;
    let (mut unassigned, mut unplaced) = (Vec::new(), Vec::new());
    for (scope, stream) in components {
        unread += stream.unread_properties;
        let root = stream
            .root_component
            .or_else(|| match stream.roots.len() {
                1 => stream.roots.keys().next().copied(),
                _ => None,
            })
            .filter(|_| components.len() == 1);
        for (record, properties) in &stream.properties {
            unassigned.extend(
                properties
                    .unassigned
                    .iter()
                    .map(|(set, name)| format!("{set:?} {name:?} of {scope} record {record}")),
            );
            let part_number = properties
                .part_number
                .as_ref()
                .filter(|text| !text.is_empty());
            let description = properties
                .description
                .as_ref()
                .filter(|text| !text.is_empty());
            if part_number.is_none() && description.is_none() {
                continue;
            }
            let own = stream
                .roots
                .get(record)
                .map(|root| crate::record_ids::neutral_component_id(&root.context_uuid))
                .filter(|id| definition_at.contains_key(id));
            let file = (root == Some(*record)
                && own.as_ref().is_none_or(|id| !placed.contains(id)))
            .then(|| crate::tree::file_root(model).id.clone());
            if let Some(file) = &file {
                let last = model.product_definitions.len() - 1;
                definition_at.entry(file.clone()).or_insert(last);
            }
            let mut stated = own.is_some() || file.is_some();
            for at in own
                .iter()
                .chain(&file)
                .filter_map(|id| definition_at.get(id))
            {
                let definition = &mut model.product_definitions[*at];
                stated &= state_text(&mut definition.part_number, part_number)
                    & state_text(&mut definition.description, description);
            }
            if !stated {
                unplaced.push(format!("{scope} record {record}"));
            }
        }
    }
    [
        (
            F3dLossCode::ComponentPropertiesUnread,
            unread,
            "component definition record(s) do not have the specified form up to the end of their property groups; a part number or a description that they store is not read".to_owned(),
        ),
        (
            F3dLossCode::ComponentPropertyUnassigned,
            unassigned.len(),
            format!(
                "stored component propert(ies) of a named property set, or of a name other than Part Number and Description, are not stated: {}",
                unassigned.join("; ")
            ),
        ),
        (
            F3dLossCode::ComponentPropertiesUnplaced,
            unplaced.len(),
            format!(
                "component(s) store a part number or a description that no product definition states: {}",
                unplaced.join("; ")
            ),
        ),
    ]
    .into_iter()
    .filter(|(_, count, _)| *count != 0)
    .map(|(code, count, what)| code.note(format!("{count} {what}")))
    .collect()
}

/// States `value` in `field`; false where `field` holds another value.
fn state_text(field: &mut Option<String>, value: Option<&String>) -> bool {
    value.is_none_or(|value| field.get_or_insert_with(|| value.clone()) == value)
}

/// A Fusion component, which holds bodies and occurrences alike and has no
/// kind, stored in its design.
fn component_definition(id: ProductDefinitionId, bodies: Vec<BodyId>) -> ProductDefinition {
    let mut definition = ProductDefinition::new(id, Storage::Embedded);
    definition.bodies = bodies;
    definition
}

/// The occurrence of every top-level `Component Insert`.
///
/// The timeline item run names the top-level inserts. An unlisted scope is an
/// internal operation operand and has no occurrence of its own. A container
/// reference whose role and transform select a top-level insert, or whose
/// placement source is the carrier that the relation of an unbound insert
/// names, places it; any other top-level insert projects an unresolved
/// occurrence from its own placement. The prototype of that occurrence stays
/// unresolved because the source names no target document or object this
/// decoder can identify.
#[derive(Debug, Default)]
pub(crate) struct ComponentInserts {
    /// Occurrence of each placed top-level insert, keyed by scope id.
    occurrences: BTreeMap<String, OccurrenceId>,
    /// Inserts that no container reference places, in scope order.
    unresolved: Vec<UnresolvedComponentInsert>,
    /// Top-level inserts with no container reference whose placement has no
    /// finite millimetre transform.
    unplaced: usize,
    /// Inserts with no container reference that no authored order classifies.
    unordered: usize,
    assumed_containers: usize,
    frame_assumptions: Vec<LossNote>,
}

#[derive(Debug)]
struct UnresolvedComponentInsert {
    id: OccurrenceId,
    scope: String,
    name: String,
    transform: cadmpeg_ir::transform::Transform,
}

impl ComponentInserts {
    /// Decide every `Component Insert` occurrence from the scopes, the
    /// timelines, and the container references.
    ///
    /// Timelines that did not decode are passed as none. Native storage keeps
    /// no record of that failure, so the writer's re-projection would read
    /// the timelines as absent too. The timeline-less rule then decides, and
    /// it orders only a single-family stream.
    pub(crate) fn decide(
        scopes: &[DesignParameterScope],
        timelines: &[DesignFeatureTimeline],
        references: &[crate::records::xref::XrefReference],
    ) -> Self {
        let mut inserts = Self::default();
        if scopes.iter().all(|scope| {
            scope.component_insert_construction().is_none()
                && scope.component_insert_placement().is_none()
        }) {
            return inserts;
        }
        let authored =
            crate::design::feature_project::scope_order::authored_scope_ordinals_per_stream(
                scopes, timelines,
            )
            .ok();
        for scope in scopes {
            let construction = scope.component_insert_construction();
            let partial = scope.component_insert_placement();
            let Some(placement) = construction
                .map(DesignComponentInsertConstruction::transform)
                .or_else(|| partial.map(DesignComponentInsertPlacement::transform))
            else {
                continue;
            };
            let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
            let reference = crate::xref::component_insert_scope_reference(references, scope);
            let Some(authored) = &authored else {
                if reference.is_none() {
                    inserts.unordered += 1;
                }
                continue;
            };
            if !authored.contains_key(&(stream, scope.record_index)) {
                continue;
            }
            if let Some(reference) = reference {
                inserts.occurrences.insert(
                    scope.id.clone(),
                    crate::ids::neutral_xref_occurrence_id(
                        reference.ordinal,
                        reference.occurrence_ordinal,
                    ),
                );
                continue;
            }
            let Some(transform) = neutral_affine(*placement) else {
                inserts.unplaced += 1;
                continue;
            };
            let id = crate::record_ids::neutral_component_insert_occurrence_id(scope);
            if construction.is_some() {
                inserts.occurrences.insert(scope.id.clone(), id.clone());
            }
            inserts.unresolved.push(UnresolvedComponentInsert {
                id,
                scope: scope.id.clone(),
                name: construction.map_or_else(
                    || {
                        scope.label.as_ref().map_or_else(
                            || scope.kind_name().to_owned(),
                            |label| label.value.clone(),
                        )
                    },
                    |value| value.neutron_role.clone(),
                ),
                transform,
            });
            if construction.is_none() {
                inserts.assumed_containers += 1;
                if matches!(
                    scope.canonical_name_frame_length(),
                    Some(256 | 257 | 261 | 267 | 271 | 275 | 385 | 389 | 399)
                ) {
                    inserts.frame_assumptions.push(F3dLossCode::ComponentInsertLegacyFrameAssumed.note(format!(
                        "{} uses its legacy scope-local insertion frame as its unresolved occurrence frame, with the current pose assumed equal to the insertion frame (DR-792).", scope.id
                    )));
                }
            }
        }
        inserts
    }

    /// Resolve native external placements to unique expanded instance paths.
    pub(crate) fn bind_external_paths(
        &mut self,
        references: &[crate::records::xref::XrefReference],
        carriers: &[DesignComponentOccurrence],
        definitions: &[ProductDefinition],
        projected: &[Occurrence],
    ) {
        if self.occurrences.is_empty() {
            return;
        }
        let parents = crate::tree::parent_ids(definitions, projected);
        let sourced = paths::sourced_instances(carriers, projected, &parents);
        self.occurrences.retain(|scope, id| {
            let stream = crate::ids::native_stream(scope).unwrap_or(crate::ids::DEFAULT_STREAM);
            let Some(reference) = references.iter().find(|reference| {
                reference
                    .placement_source
                    .as_ref()
                    .is_some_and(|source| source.stream == stream)
                    && *id
                        == crate::ids::neutral_xref_occurrence_id(
                            reference.ordinal,
                            reference.occurrence_ordinal,
                        )
            }) else {
                return true;
            };
            let Some(occurrence) = crate::xref::unique_occurrence(reference, projected, &sourced)
            else {
                return false;
            };
            *id = occurrence.id.clone();
            true
        });
    }

    /// The occurrence that places the top-level insert `scope`.
    pub(crate) fn occurrence(&self, scope: &str) -> Option<&OccurrenceId> {
        self.occurrences.get(scope)
    }

    /// Top-level occurrences of the inserts that no container reference
    /// places, each of a definition of an unnamed external document.
    pub(crate) fn unresolved_occurrences(
        &self,
    ) -> Result<(Vec<ProductDefinition>, Vec<Occurrence>), cadmpeg_core::CodecError> {
        let mut definitions = Vec::new();
        let mut occurrences = Vec::new();
        for insert in &self.unresolved {
            let definition = ProductDefinitionId::mint(format!("{}/unresolved", insert.id))
                .map_err(|error| cadmpeg_core::CodecError::malformed(error.to_string()))?;
            let mut product = ProductDefinition::new(
                definition.clone(),
                Storage::External(cadmpeg_ir::products::ExternalDocument::default()),
            );
            product.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            definitions.push(product);
            let mut occurrence =
                Occurrence::new(insert.id.clone(), definition, Some(insert.transform));
            occurrence.name = Some(insert.name.clone());
            occurrence.native_ref = native_record_id(insert.scope.clone());
            occurrences.push(occurrence);
        }
        Ok((definitions, occurrences))
    }

    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let mut losses = self.frame_assumptions.clone();
        if self.assumed_containers != 0 {
            losses.push(F3dLossCode::ComponentInsertContainerAssumed.note(format!(
                "{} Component Insert occurrence(s) use their decoded scope placement in the document root with an unresolved prototype; the container frame is assumed (DR-491).", self.assumed_containers
            )));
        }
        if self.unplaced != 0 {
            losses.push(F3dLossCode::ComponentInsertUnplaced.note(format!(
                "{} unresolved Component Insert occurrence(s) were not projected: the placement has no finite millimetre transform.",
                self.unplaced
            )));
        }
        if self.unordered != 0 {
            losses.push(F3dLossCode::ComponentInsertOrderUnknown.note(format!(
                "{} unresolved Component Insert occurrence(s) were not projected: no authored timeline order tells top-level inserts from internal operands.",
                self.unordered
            )));
        }
        losses
    }
}

/// A millimetre placement projected from source centimetres, when it is a
/// finite affine transform.
pub(crate) fn neutral_affine(
    transform: impl Into<[[f64; 4]; 4]>,
) -> Option<cadmpeg_ir::transform::Transform> {
    let source = transform.into();
    if source[3] != [0.0, 0.0, 0.0, 1.0] {
        return None;
    }
    let mut rows = [source[0], source[1], source[2]];
    for row in &mut rows {
        row[3] *= 10.0;
    }
    cadmpeg_ir::transform::Transform::affine(rows)
}

/// A millimetre placement projected from source centimetres.
pub(crate) fn neutral_transform(
    transform: impl Into<[[f64; 4]; 4]>,
) -> Result<cadmpeg_ir::transform::Transform, cadmpeg_core::CodecError> {
    neutral_affine(transform).ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(
            "F3D placement must project to a finite affine transform".into(),
        )
    })
}

#[cfg(test)]
mod tests {
    mod component_properties;
    mod copy_paste;
    mod derived_copies;
    mod instance_names;
    mod legacy_inserts;
    mod owners;
    mod path_poses;

    use crate::design::test_support::identity_matrix;
    use crate::loss::F3dLossCode;
    use crate::records::feature::{
        assembly_features::{
            DesignComponentOccurrence, DesignCopyPasteComponentOperation,
            DesignDerivedInstanceConstruction,
        },
        scope::DesignParameterScope,
    };
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::native::native_record_id;

    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};

    use crate::design::decode::components::{ComponentDefinition, StreamComponents};
    use crate::records::bodies::DesignBodyBinding;
    use crate::records::feature::assembly_features::{
        DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
    };

    const STREAM: &str = "f3d:Design/BulkStream.dat";
    const COMPONENT_CONTEXT: &str = "3df3a877-70e6-45e7-bf55-7d4d5ce42a20";
    const ROOT_CONTEXT: &str = "103b35af-2d83-4986-88b5-95c7fdce0b17";
    const COMPONENT_ROOT: u64 = 160;
    const DOCUMENT_ROOT: u64 = 277;
    const COMPONENT_BODY: &str = "f3d:brep/component.smbh/brep:entity#1";
    const ROOT_BODY: &str = "f3d:brep/root.smbh/brep:entity#1";

    fn project_without_naming_spaces(
        scopes: &[DesignParameterScope],
        occurrences: &[DesignComponentOccurrence],
    ) -> (Vec<ProductDefinition>, Vec<Occurrence>) {
        let components = BTreeMap::new();
        let bodies = BTreeSet::new();
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes,
            occurrences,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap();
        (projection.definitions, projection.occurrences)
    }

    fn guid(text: &str) -> crate::records::mesh::DesignRelaxedGuidText {
        text.to_owned().try_into().expect("GUID")
    }

    /// One component definition record 159 rooted at entity 160, and the root
    /// component record 276 rooted at entity 277 and named by the root instance.
    fn two_component_stream(root_component: Option<u64>) -> BTreeMap<String, StreamComponents> {
        BTreeMap::from([(
            STREAM.to_owned(),
            StreamComponents {
                roots: BTreeMap::from([
                    (
                        159,
                        ComponentDefinition {
                            root_entity: COMPONENT_ROOT,
                            context_uuid: guid(COMPONENT_CONTEXT),
                            name: Some("Bracket".to_owned()),
                        },
                    ),
                    (
                        276,
                        ComponentDefinition {
                            root_entity: DOCUMENT_ROOT,
                            context_uuid: guid(ROOT_CONTEXT),
                            name: None,
                        },
                    ),
                ]),
                root_component,
                ..Default::default()
            },
        )])
    }

    fn ownership_layout(body: u64, component: u64) -> Vec<u8> {
        let mut bytes = 1_u32.to_le_bytes().to_vec();
        for (target, guid) in [
            (
                body,
                crate::records::presentation::BODY_PRESENTATION_TYPE_GUID,
            ),
            (component, crate::records::body_ownership::COMPONENT_GUID),
        ] {
            bytes.push(1);
            bytes.extend_from_slice(&target.to_le_bytes());
            bytes.extend_from_slice(&36_u32.to_le_bytes());
            bytes.extend_from_slice(guid.as_bytes());
            bytes.extend_from_slice(&[0, 0]);
        }
        bytes
    }

    fn binding(offset: u64, entity_suffix: u64, body: &str) -> DesignBodyBinding {
        binding_in(STREAM, offset, entity_suffix, body)
    }

    fn binding_in(stream: &str, offset: u64, entity_suffix: u64, body: &str) -> DesignBodyBinding {
        json::from_value(cadmpeg_core::json!({
            "id": format!("{stream}:design-body-binding#{offset}"),
            "stream": stream.strip_prefix("f3d:").unwrap(),
            "pair_count": 1,
            "pair_ordinal": 0,
            "asm_body_key": 11,
            "asm_body_key_offset": offset,
            "entity_suffix": entity_suffix,
            "entity_suffix_offset": offset + 8,
            "blob_name": "BREP.",
            "blob_name_offset": offset + 32,
            "body": body,
            "component_owner": crate::records::body_ownership::membership(&ownership_layout(entity_suffix, if entity_suffix < DOCUMENT_ROOT { 159 } else { 276 })).unwrap().proof(900, 0, 0).unwrap(),
        }))
        .unwrap()
    }

    fn carrier(
        byte_offset: u64,
        occurrence_guid: &str,
        placement: DesignComponentOccurrencePlacement,
        owner_entity: u64,
    ) -> DesignComponentOccurrence {
        DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: format!("{STREAM}:design-component-occurrence#{byte_offset}"),
            class_tag: crate::records::references::DesignClassTag::try_from("339".to_owned())
                .unwrap(),
            record_index: u32::try_from(byte_offset).unwrap(),
            byte_offset,
            component_record_index: 159,
            component_guid: guid("2ad641b3-9ea3-4e5f-a4da-926c3faeccae"),
            occurrence_guid: guid(occurrence_guid).into(),
            placement,
            owner_entity,
        })
        .unwrap()
    }

    fn placed(ordinal: u32, transform: [[f64; 4]; 4]) -> DesignComponentOccurrencePlacement {
        DesignComponentOccurrencePlacement::Explicit {
            ordinal: std::num::NonZeroU32::new(ordinal).unwrap(),
            transform: transform.try_into().unwrap(),
        }
    }

    fn project_carriers(
        carriers: &[DesignComponentOccurrence],
        components: &BTreeMap<String, StreamComponents>,
        bodies: &[&str],
    ) -> super::LocalComponentProjection {
        let bindings = [
            binding(1000, 194, COMPONENT_BODY),
            binding(2000, 300, ROOT_BODY),
        ];
        let bodies = bodies
            .iter()
            .map(|body| BodyId::mint(*body).unwrap())
            .collect::<BTreeSet<_>>();
        super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: carriers,
            paths: &[],
            components,
            body_bindings: &bindings,
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap()
    }

    fn external_owner_table(owner: u64) -> crate::xref::XrefTable {
        let mut matrix = super::IDENTITY;
        matrix[0][3] = 2.0;
        crate::xref::XrefTable {
            references: vec![crate::records::xref::XrefReference {
                id: "f3d:xref:reference#0".to_owned(),
                ordinal: 0,
                occurrence_ordinal: 0,
                placement_source: Some(crate::records::xref::XrefPlacementSource {
                    frame_bytes: Vec::new().into(),
                    occurrence_guid: None,
                    stream: STREAM.to_owned(),
                    carrier_record_index: 500,
                    owner: Some(crate::records::xref::XrefLocalOwner {
                        target: owner,
                        type_guid: None,
                    }),
                }),
                from: "root.f3d".to_owned().try_into().unwrap(),
                relative_path: "part.f3d".to_owned().try_into().unwrap(),
                neutron_role: "external-role".to_owned().try_into().unwrap(),
                neutron_data: String::new(),
                transform: Some(matrix.try_into().unwrap()),
                ..resolved_role_reference()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn external_owner_repeats_local_children_under_each_containing_instance() {
        let components = two_component_stream(Some(276));
        let mut first = super::IDENTITY;
        first[0] = [0.0, -1.0, 0.0, 3.0];
        first[1] = [1.0, 0.0, 0.0, 4.0];
        let mut second = super::IDENTITY;
        second[0][3] = 8.0;
        let carriers = [
            carrier(
                100,
                "00000000-0000-4000-8000-000000000001",
                placed(1, first),
                DOCUMENT_ROOT,
            ),
            carrier(
                200,
                "00000000-0000-4000-8000-000000000002",
                placed(2, second),
                DOCUMENT_ROOT,
            ),
        ];
        let bodies = BTreeSet::new();
        for count in [1, 2] {
            let mut sources = super::LocalComponentSources {
                hidden_bodies: None,
                scopes: &[],
                occurrences: &carriers[..count],
                paths: &[],
                components: &components,
                body_bindings: &[],
                bodies: Some(&bodies),
                limits: cadmpeg_core::decode::ResourceLimits::default(),
            };
            let local = super::project_local_components(&sources).unwrap();
            let mut table = external_owner_table(COMPONENT_ROOT);
            let external_key = "00000000-0000-4000-8000-000000000009";
            table.references[0]
                .placement_source
                .as_mut()
                .unwrap()
                .occurrence_guid = Some(external_key.to_owned().try_into().unwrap());
            let projection =
                crate::xref_compose::project_occurrences(&table, &sources, &local.occurrences)
                    .unwrap();
            assert!(local.losses.is_empty());
            assert!(projection.losses.is_empty());
            assert_eq!(projection.occurrences.len(), count);
            let mut expanded = cadmpeg_ir::document::Model::default();
            crate::tree::assemble(
                &mut expanded,
                crate::tree::Projected {
                    definitions: local.definitions.clone(),
                    occurrences: local.occurrences.clone(),
                    placements: local.placements.clone(),
                },
                Some(crate::xref::ExternalOccurrenceProjection {
                    definitions: projection.definitions.clone(),
                    occurrences: projection.occurrences.clone(),
                    placements: projection.placements.clone(),
                    losses: Vec::new(),
                }),
            );
            let bindings = super::paths::LocalOccurrencePaths::new(
                &carriers[..count],
                &table.references,
                &expanded.product_definitions,
                &expanded.occurrences,
                &[],
            );
            assert_eq!(
                bindings.ambiguous(STREAM, &[external_key.to_owned()]),
                count == 2
            );
            let stated = crate::tree::stated(
                crate::tree::Projected {
                    definitions: expanded.product_definitions.clone(),
                    occurrences: expanded.occurrences.clone(),
                    placements: Vec::new(),
                },
                None,
            );
            // §8.1: the component owns the external occurrence once, however
            // many occurrences place the component.
            let external = crate::ids::neutral_xref_occurrence_id(0, 0);
            let component = crate::record_ids::neutral_component_id(&guid(COMPONENT_CONTEXT));
            assert_eq!(crate::tree::listed(&stated, &component), [&external]);
            let poses = crate::tree::world_poses(&stated);
            for (index, carrier) in carriers[..count].iter().enumerate() {
                let parent =
                    crate::record_ids::neutral_component_occurrence_id(&carrier.occurrence_guid);
                let instance = crate::ids::nested_xref_occurrence_id(&parent, 0, 0);
                assert_eq!(
                    bindings.resolve(
                        STREAM,
                        &[
                            carrier.occurrence_guid.as_str().to_owned(),
                            external_key.to_owned(),
                        ]
                    ),
                    Some((instance.clone(), 2))
                );
                let world = poses[&instance].rows();
                assert_eq!(
                    [world[0][3], world[1][3]],
                    if index == 0 {
                        [30.0, 60.0]
                    } else {
                        [100.0, 0.0]
                    }
                );
            }
            let external = stated
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == external)
                .unwrap();
            assert_eq!(external.transform.unwrap().rows()[0][3], 20.0);
            if count == 2 {
                sources.limits.max_entities =
                    cadmpeg_core::decode::u64_from_index(local.occurrences.len()) + 1;
                assert!(matches!(
                    crate::xref_compose::project_occurrences(&external_owner_table(COMPONENT_ROOT), &sources, &local.occurrences),
                    Err(cadmpeg_core::CodecError::ResourceLimit(limit)) if limit.operation == "expand F3D external occurrences"
                ));
            }
        }
    }

    #[test]
    fn four_placements_of_one_document_below_a_moved_owner_keep_their_own_poses() {
        let components = two_component_stream(Some(276));
        let mut moved = super::IDENTITY;
        moved[0] = [0.0, -1.0, 0.0, 3.0];
        moved[1] = [1.0, 0.0, 0.0, 4.0];
        let guid = "00000000-0000-4000-8000-000000000001";
        let carriers = [carrier(100, guid, placed(1, moved), DOCUMENT_ROOT)];
        let bodies = BTreeSet::new();
        let sources = super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let local = super::project_local_components(&sources).unwrap();
        let mut table = external_owner_table(COMPONENT_ROOT);
        let template = table.references.remove(0);
        for placement in 0..4_u32 {
            let mut reference = template.clone();
            reference.id = format!("f3d:xref:reference#0-occurrence-{placement}");
            reference.occurrence_ordinal = placement;
            let mut matrix = super::IDENTITY;
            matrix[0][3] = 2.0 + f64::from(placement);
            reference.transform = Some(matrix.try_into().unwrap());
            table.references.push(reference);
        }
        let projection =
            crate::xref_compose::project_occurrences(&table, &sources, &local.occurrences).unwrap();
        let mut model = cadmpeg_ir::document::Model::default();
        let local = crate::tree::Projected {
            definitions: local.definitions.clone(),
            occurrences: local.occurrences.clone(),
            placements: local.placements.clone(),
        };
        crate::tree::assemble(&mut model, local, Some(projection));
        let stated = crate::tree::stated(
            crate::tree::Projected {
                definitions: model.product_definitions.clone(),
                occurrences: model.occurrences.clone(),
                placements: Vec::new(),
            },
            None,
        );
        let poses = crate::tree::world_poses(&stated);
        let parent =
            crate::record_ids::neutral_component_occurrence_id(&carriers[0].occurrence_guid);
        // A placement matrix is relative to the component that holds it; the
        // holder, rotated a quarter turn at 30 mm and 40 mm, carries each
        // placement to its own place.
        for placement in 0..4_u32 {
            let id = crate::ids::neutral_xref_occurrence_id(0, placement);
            let row = stated.occurrences.iter().find(|o| o.id == id).unwrap();
            let shift = 10.0 * (2.0 + f64::from(placement));
            assert!((row.transform.unwrap().rows()[0][3] - shift).abs() < 1e-9);
            let world = poses[&crate::ids::nested_xref_occurrence_id(&parent, 0, placement)].rows();
            assert!((world[0][3] - 30.0).abs() < 1e-9 && (world[1][3] - 40.0 - shift).abs() < 1e-9);
        }
    }

    #[test]
    fn external_root_owner_stays_root_and_unresolved_owners_report_a_loss() {
        let components = two_component_stream(Some(276));
        let bodies = BTreeSet::new();
        let sources = super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &[],
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        for world_carrier in [false, true] {
            for (owner, stream, unresolved) in [
                (DOCUMENT_ROOT, STREAM, false),
                (999, STREAM, true),
                (COMPONENT_ROOT, STREAM, true),
                (DOCUMENT_ROOT, "f3d:OtherDesign/BulkStream.dat", true),
            ] {
                let mut table = external_owner_table(owner);
                table.references[0]
                    .placement_source
                    .as_mut()
                    .unwrap()
                    .stream = stream.to_owned();
                if world_carrier {
                    let mut rows = crate::xref::IDENTITY_ROWS;
                    rows[0][3] = 4.0;
                    table.references[0].current_pose =
                        Some(crate::records::xref::XrefCurrentPose {
                            carrier_record_index: 99,
                            frame_bytes: cadmpeg_ir::native::bytes::NativeBytes::default(),
                            transform: Some(rows.try_into().unwrap()),
                            superseded: false,
                        });
                }
                let projection =
                    crate::xref_compose::project_occurrences(&table, &sources, &[]).unwrap();
                assert_eq!(projection.occurrences.len(), 1);
                assert_eq!(
                    projection.placements,
                    [(projection.occurrences[0].id.clone(), None)]
                );
                assert_eq!(
                    projection.occurrences[0].transform.unwrap().rows()[0][3],
                    if world_carrier { 40.0 } else { 20.0 }
                );
                assert_eq!(
                    projection.losses.len(),
                    usize::from(unresolved) + usize::from(world_carrier)
                );
                if unresolved {
                    assert_eq!(
                        projection.losses[0].code,
                        crate::loss::F3dLossCode::XrefOwnerUnresolved.kind()
                    );
                }
            }
        }
    }

    #[test]
    fn explicit_membership_places_a_late_body_in_its_child_component() {
        let components = two_component_stream(Some(276));
        let body = BodyId::mint(COMPONENT_BODY).unwrap();
        let bodies = BTreeSet::from([body.clone()]);
        let mut binding = binding(1000, 900, COMPONENT_BODY);
        binding.component_owner = Some(
            crate::records::body_ownership::membership(&ownership_layout(900, 159))
                .unwrap()
                .proof(900, 0, 0)
                .unwrap(),
        );
        let bindings = [binding];
        let carriers = [carrier(
            100,
            "00000000-0000-4000-8000-000000000001",
            placed(
                1,
                [
                    [0.0, -1.0, 0.0, 2.0],
                    [1.0, 0.0, 0.0, 3.0],
                    [0.0, 0.0, 1.0, 4.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            ),
            DOCUMENT_ROOT,
        )];
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &bindings,
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap();
        assert!(projection.losses.is_empty());
        let occurrence = projection
            .occurrences
            .iter()
            .find(|occurrence| occurrence.native_ref.is_some())
            .unwrap();
        assert_eq!(
            occurrence.transform.unwrap().rows(),
            [
                [0.0, -1.0, 0.0, 20.0],
                [1.0, 0.0, 0.0, 30.0],
                [0.0, 0.0, 1.0, 40.0],
                [0.0, 0.0, 0.0, 1.0]
            ]
        );

        let child = crate::record_ids::neutral_component_id(&guid(COMPONENT_CONTEXT));
        let root = crate::record_ids::neutral_component_id(&guid(ROOT_CONTEXT));
        assert_eq!(
            projection
                .definitions
                .iter()
                .find(|d| d.id == child)
                .unwrap()
                .bodies,
            [body]
        );
        assert!(projection
            .definitions
            .iter()
            .find(|d| d.id == root)
            .unwrap()
            .bodies
            .is_empty());
    }

    #[test]
    fn missing_component_membership_keeps_stored_frame_and_reports_it() {
        let components = two_component_stream(Some(276));
        let body = BodyId::mint(COMPONENT_BODY).unwrap();
        let bodies = BTreeSet::from([body]);
        let mut binding = binding(1000, 194, COMPONENT_BODY);
        binding.component_owner = None;
        let bindings = [binding];
        let mut transform = super::IDENTITY;
        transform[0][3] = 20.0;
        let carriers = [carrier(
            100,
            "00000000-0000-4000-8000-000000000001",
            placed(1, transform),
            DOCUMENT_ROOT,
        )];
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &bindings,
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap();
        assert_eq!(projection.occurrences.len(), 3);
        assert!(!projection
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::LocalOccurrenceUnplaced.kind()));
        assert_eq!(
            projection
                .definitions
                .iter()
                .flat_map(|definition| &definition.bodies)
                .count(),
            1
        );
        let stored = projection
            .definitions
            .iter()
            .find(|definition| {
                definition
                    .bodies
                    .iter()
                    .any(|body| body.as_str() == COMPONENT_BODY)
            })
            .unwrap();
        let stored_occurrences = projection
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.prototype == stored.id)
            .collect::<Vec<_>>();
        assert_eq!(stored_occurrences.len(), 1);
        assert_eq!(
            stored_occurrences[0].transform,
            Some(cadmpeg_ir::transform::Transform::identity())
        );
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::StoredFrameOccurrence.kind()));
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::ComponentBodyOwnerFallback.kind()));
        let stored_occurrence = stored_occurrences[0].id.clone();
        let stated = crate::tree::stated(projection.into(), None);
        assert!(
            crate::tree::owner_of(&stated, &stored_occurrence)
                .is_some_and(cadmpeg_ir::products::ProductDefinition::is_root),
            "the stored-frame occurrence sits in the root definition"
        );
    }

    #[test]
    fn a_hidden_body_without_membership_uses_its_cluster_and_keeps_placement() {
        let components = two_component_stream(Some(276));
        let body = BodyId::mint(COMPONENT_BODY).unwrap();
        let bodies = BTreeSet::from([body]);
        let mut binding = binding(1000, 194, COMPONENT_BODY);
        binding.component_owner = None;
        let bindings = [binding];
        let carriers = [carrier(
            100,
            "00000000-0000-4000-8000-000000000001",
            DesignComponentOccurrencePlacement::Base,
            DOCUMENT_ROOT,
        )];
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: Some(&bodies),
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &bindings,
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap();
        assert_eq!(projection.occurrences.len(), 3);
        assert_eq!(
            projection
                .definitions
                .iter()
                .flat_map(|definition| &definition.bodies)
                .count(),
            1
        );
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::ComponentBodyOwnerFallback.kind()));
        assert!(!projection
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::LocalOccurrenceUnplaced.kind()));
    }

    #[test]
    fn explicit_membership_and_cluster_fallback_share_one_stream() {
        let components = two_component_stream(Some(276));
        let mut explicit = binding(1000, 901, COMPONENT_BODY);
        explicit.component_owner = Some(
            crate::records::body_ownership::membership(&ownership_layout(901, 159))
                .unwrap()
                .proof(900, 0, 0)
                .unwrap(),
        );
        let mut fallback = binding(1100, 900, ROOT_BODY);
        fallback.component_owner = None;
        let bindings = [explicit, fallback];
        let sources = super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &[],
            paths: &[],
            components: &components,
            body_bindings: &bindings,
            bodies: None,
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let projector = super::Projector::new(&sources);
        assert_eq!(
            projector.definition_bodies(STREAM, COMPONENT_ROOT),
            [BodyId::mint(COMPONENT_BODY).unwrap()]
        );
        assert_eq!(
            projector.definition_bodies(STREAM, DOCUMENT_ROOT),
            [BodyId::mint(ROOT_BODY).unwrap()]
        );
    }

    #[test]
    fn every_body_has_a_definition_counts_an_ordinary_body_without_a_native_key() {
        let components = two_component_stream(Some(276));
        let id = BodyId::mint(COMPONENT_BODY).unwrap();
        let bodies = BTreeSet::from([id.clone()]);
        let bindings = [binding(1000, 194, COMPONENT_BODY)];
        let sources = super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &[],
            paths: &[],
            components: &components,
            body_bindings: &bindings,
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let projector = super::Projector::new(&sources);
        assert_eq!(
            projector.definition_bodies(STREAM, COMPONENT_ROOT),
            vec![id]
        );
        assert!(projector.every_body_has_a_definition());
        let sources = super::LocalComponentSources {
            hidden_bodies: None,
            body_bindings: &[],
            ..sources
        };
        assert!(!super::Projector::new(&sources).every_body_has_a_definition());
    }

    #[test]
    fn root_contained_carriers_are_placed_in_the_root_occurrence_at_their_transform() {
        const FIRST: &str = "9d257e32-3a1f-45da-bbec-cfc658b575dc";
        const SECOND: &str = "d8ea5386-bc3f-4eb1-93af-09024e6db29a";
        // A quarter turn about z followed by a centimetre translation.
        let transform = [
            [0.0, -1.0, 0.0, 0.42],
            [1.0, 0.0, 0.0, 0.98],
            [0.0, 0.0, 1.0, 2.3],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let carriers = [
            carrier(
                100,
                FIRST,
                DesignComponentOccurrencePlacement::Base,
                DOCUMENT_ROOT,
            ),
            carrier(500, SECOND, placed(2, transform), DOCUMENT_ROOT),
        ];
        let projection = project_carriers(
            &carriers,
            &two_component_stream(Some(276)),
            &[COMPONENT_BODY, ROOT_BODY],
        );
        assert!(projection.losses.is_empty(), "{:?}", projection.losses);

        let component = crate::record_ids::neutral_component_id(&guid(COMPONENT_CONTEXT));
        let root = crate::record_ids::neutral_component_id(&guid(ROOT_CONTEXT));
        let definition = |id: &cadmpeg_ir::ids::ProductDefinitionId| {
            projection
                .definitions
                .iter()
                .find(|definition| &definition.id == id)
                .expect("definition")
        };
        assert_eq!(projection.definitions.len(), 2);
        assert_eq!(
            definition(&component).bodies,
            [BodyId::mint(COMPONENT_BODY).unwrap()]
        );
        assert_eq!(definition(&root).bodies, [BodyId::mint(ROOT_BODY).unwrap()]);
        // The component's stored name is its definition's source name.
        assert_eq!(
            definition(&component).source_name.as_deref(),
            Some("Bracket")
        );
        assert_eq!(definition(&root).source_name, None);

        let stated = crate::tree::stated(projection.into(), None);
        let occurrence = |id: cadmpeg_ir::ids::OccurrenceId| {
            stated
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == id)
                .expect("occurrence")
                .clone()
        };
        // §8.1: the root component is the root definition, and holds the
        // occurrences it contains in their stored order.
        assert_eq!(stated.occurrences.len(), 2);
        let root_definition = stated
            .product_definitions
            .iter()
            .find(|definition| definition.id == root)
            .unwrap();
        assert!(root_definition.is_root());
        let first = occurrence(crate::record_ids::neutral_component_occurrence_id(&guid(
            FIRST,
        )));
        let second = occurrence(crate::record_ids::neutral_component_occurrence_id(&guid(
            SECOND,
        )));
        assert_eq!(
            root_definition.occurrences,
            [first.id.clone(), second.id.clone()]
        );
        for child in [&first, &second] {
            assert_eq!(child.prototype, component);
        }
        assert_eq!(
            first.transform,
            Some(cadmpeg_ir::transform::Transform::identity())
        );
        let rows = second.transform.unwrap().rows();
        let expected = [
            [0.0, -1.0, 0.0, 4.2],
            [1.0, 0.0, 0.0, 9.8],
            [0.0, 0.0, 1.0, 23.0],
        ];
        for (row, expected) in rows.iter().zip(expected) {
            for (value, expected) in row.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-12, "{rows:?}");
            }
        }
    }

    #[test]
    fn empty_component_cluster_keeps_its_occurrence_without_taking_root_bodies() {
        const EMPTY_CONTEXT: &str = "00000000-0000-4000-8000-000000000010";
        let mut components = two_component_stream(Some(276));
        let stream = components.get_mut(STREAM).unwrap();
        stream.roots.insert(
            219,
            ComponentDefinition {
                root_entity: 220,
                context_uuid: guid(EMPTY_CONTEXT),
                name: Some("Empty component".to_owned()),
            },
        );
        let mut empty = carrier(
            200,
            "00000000-0000-4000-8000-000000000002",
            placed(1, super::IDENTITY),
            DOCUMENT_ROOT,
        );
        empty.component_record_index = 219;
        let carriers = [
            carrier(
                100,
                "00000000-0000-4000-8000-000000000001",
                DesignComponentOccurrencePlacement::Base,
                DOCUMENT_ROOT,
            ),
            empty,
            carrier(
                300,
                "00000000-0000-4000-8000-000000000003",
                placed(2, super::IDENTITY),
                DOCUMENT_ROOT,
            ),
        ];
        let projection = project_carriers(&carriers, &components, &[COMPONENT_BODY, ROOT_BODY]);
        assert!(projection.losses.is_empty());
        assert_eq!(projection.definitions.len(), 3);
        assert_eq!(projection.occurrences.len(), 4);
        for (context, expected) in [
            (
                COMPONENT_CONTEXT,
                vec![BodyId::mint(COMPONENT_BODY).unwrap()],
            ),
            (EMPTY_CONTEXT, Vec::new()),
            (ROOT_CONTEXT, vec![BodyId::mint(ROOT_BODY).unwrap()]),
        ] {
            let id = crate::record_ids::neutral_component_id(&guid(context));
            let definition = projection
                .definitions
                .iter()
                .find(|definition| definition.id == id)
                .unwrap();
            assert_eq!(definition.bodies, expected);
        }
        let root = crate::record_ids::neutral_component_id(&guid(ROOT_CONTEXT));
        let stated = crate::tree::stated(projection.into(), None);
        for carrier in &carriers {
            let id = crate::record_ids::neutral_component_occurrence_id(&carrier.occurrence_guid);
            assert_eq!(
                crate::tree::owner_of(&stated, &id).map(|owner| &owner.id),
                Some(&root)
            );
        }
        assert!(crate::tree::listed(
            &stated,
            &crate::record_ids::neutral_component_id(&guid(EMPTY_CONTEXT))
        )
        .is_empty());
    }

    #[test]
    fn carriers_the_source_does_not_place_stay_unplaced_with_a_loss() {
        const OCCURRENCE: &str = "443e5aa6-d561-4b5b-9634-661e7da12db3";
        let identity = DesignComponentOccurrencePlacement::Base;
        for (carriers, components, bodies, reason) in [
            (
                [carrier(100, OCCURRENCE, identity, COMPONENT_ROOT)],
                two_component_stream(Some(276)),
                vec![COMPONENT_BODY, ROOT_BODY],
                "owner graph has a cycle",
            ),
            (
                [carrier(100, OCCURRENCE, identity, DOCUMENT_ROOT)],
                two_component_stream(None),
                vec![COMPONENT_BODY, ROOT_BODY],
                "no unique root instance",
            ),
            (
                [carrier(100, OCCURRENCE, identity, DOCUMENT_ROOT)],
                two_component_stream(Some(276)),
                vec![
                    COMPONENT_BODY,
                    ROOT_BODY,
                    "f3d:brep/other.smbh/brep:entity#1",
                ],
                "a model body has no component definition",
            ),
        ] {
            let projection = project_carriers(&carriers, &components, &bodies);
            assert!(projection.occurrences.is_empty(), "{reason}");
            assert_eq!(projection.definitions.len(), 2, "{reason}");
            assert_eq!(projection.losses.len(), 1, "{reason}");
            assert_eq!(
                projection.losses[0].code,
                if reason == "owner graph has a cycle" {
                    crate::loss::F3dLossCode::LocalOccurrenceOwnerCycle.kind()
                } else {
                    crate::loss::F3dLossCode::LocalOccurrenceUnplaced.kind()
                }
            );
            assert!(projection.losses[0].message.contains(reason), "{reason}");
        }
    }

    #[test]
    fn carrier_naming_a_dropped_component_stays_unplaced() {
        const OCCURRENCE: &str = "443e5aa6-d561-4b5b-9634-661e7da12db3";
        let mut dropped = carrier(
            100,
            OCCURRENCE,
            DesignComponentOccurrencePlacement::Base,
            DOCUMENT_ROOT,
        );
        dropped.component_record_index = 999;
        let projection = project_carriers(
            &[dropped],
            &two_component_stream(Some(276)),
            &[COMPONENT_BODY, ROOT_BODY],
        );
        assert!(projection.occurrences.is_empty());
        assert_eq!(projection.definitions.len(), 2);
        assert_eq!(projection.losses.len(), 1);
        assert_eq!(
            projection.losses[0].code,
            crate::loss::F3dLossCode::LocalOccurrenceUnplaced.kind()
        );
        assert!(projection.losses[0]
            .message
            .contains("no naming-space binding"));
    }

    fn nested_fixture() -> (
        Vec<DesignComponentOccurrence>,
        BTreeMap<String, StreamComponents>,
    ) {
        let mut components = two_component_stream(Some(276));
        let stream = components.get_mut(STREAM).unwrap();
        stream.roots.insert(
            100,
            ComponentDefinition {
                root_entity: 101,
                context_uuid: guid("00000000-0000-4000-8000-000000000101"),
                name: Some("Module".to_owned()),
            },
        );
        let parent_transform = [
            [0.0, -1.0, 0.0, 3.0],
            [1.0, 0.0, 0.0, 4.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut parent = carrier(
            100,
            "00000000-0000-4000-8000-000000000001",
            placed(1, parent_transform),
            DOCUMENT_ROOT,
        );
        parent.component_record_index = 100;
        let mut translated = super::IDENTITY;
        translated[0][3] = 1.0;
        (
            vec![
                parent,
                carrier(
                    200,
                    "00000000-0000-4000-8000-000000000002",
                    DesignComponentOccurrencePlacement::Base,
                    101,
                ),
                carrier(
                    300,
                    "00000000-0000-4000-8000-000000000003",
                    placed(2, translated),
                    101,
                ),
            ],
            components,
        )
    }

    #[test]
    fn a_root_contained_carrier_takes_its_component_path_pose() {
        // The module's carrier stores a quarter turn at (3, 4) cm, and its
        // component-path carrier the identity turn at 0.5 cm along x: the
        // module is placed 5 mm along x. Its child's carrier pose stays native.
        let (mut carriers, components) = nested_fixture();
        let pose = |x: f64| {
            let mut rows = super::IDENTITY;
            rows[0][3] = x;
            Some(crate::records::xref::XrefCurrentPose {
                carrier_record_index: 900,
                frame_bytes: Vec::new().into(),
                transform: Some(rows.try_into().unwrap()),
                superseded: false,
            })
        };
        carriers[0].current_pose = pose(0.5);
        carriers[1].current_pose = pose(9.0);
        let empty = BTreeSet::new();
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&empty),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        })
        .unwrap();
        let parent =
            crate::record_ids::neutral_component_occurrence_id(&carriers[0].occurrence_guid);
        let transform = |id: &cadmpeg_ir::ids::OccurrenceId| {
            projection
                .occurrences
                .iter()
                .find(|occurrence| &occurrence.id == id)
                .unwrap()
                .transform
                .unwrap()
                .rows()
        };
        let rows = transform(&parent);
        let expected = [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        for (row, expected) in rows.iter().zip(expected) {
            for (value, expected) in row.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-12, "{rows:?}");
            }
        }
        let child = crate::ids::nested_occurrence_id(
            &parent,
            &crate::record_ids::neutral_component_occurrence_id(&carriers[1].occurrence_guid),
        );
        assert_eq!(
            transform(&child),
            cadmpeg_ir::transform::Transform::identity().rows()
        );
        let codes = projection
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            codes,
            [
                crate::loss::F3dLossCode::LocalOccurrenceCurrentPose.kind(),
                crate::loss::F3dLossCode::LocalOccurrenceCurrentPoseNative.kind(),
            ]
        );
    }

    #[test]
    fn empty_final_body_set_places_local_and_nested_groups_but_pending_bodies_defer() {
        let (carriers, components) = nested_fixture();
        let empty = BTreeSet::new();
        for bodies in [Some(&empty), None] {
            let projection = super::project_local_components(&super::LocalComponentSources {
                hidden_bodies: None,
                scopes: &[],
                occurrences: &carriers,
                paths: &[],
                components: &components,
                body_bindings: &[],
                bodies,
                limits: cadmpeg_core::decode::ResourceLimits::default(),
            })
            .unwrap();
            if bodies.is_some() {
                assert!(projection.losses.is_empty(), "{:?}", projection.losses);
                assert_eq!(projection.definitions.len(), 3);
                assert!(projection
                    .definitions
                    .iter()
                    .all(|definition| definition.bodies.is_empty()));
                assert_eq!(projection.occurrences.len(), 4);
                let stated = crate::tree::stated(projection.into(), None);
                let module = crate::record_ids::neutral_component_id(&guid(
                    "00000000-0000-4000-8000-000000000101",
                ));
                let children = carriers[1..]
                    .iter()
                    .map(|child| {
                        crate::record_ids::neutral_component_occurrence_id(&child.occurrence_guid)
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    crate::tree::listed(&stated, &module),
                    children.iter().collect::<Vec<_>>(),
                    "the module owns its nested occurrences"
                );
            } else {
                assert!(projection.occurrences.is_empty());
                assert_eq!(projection.definitions.len(), 3);
                assert!(projection
                    .definitions
                    .iter()
                    .all(|definition| definition.bodies.is_empty()));
                assert!(projection
                    .losses
                    .iter()
                    .all(|loss| loss.code
                        == crate::loss::F3dLossCode::LocalOccurrenceUnplaced.kind()));
                assert!(projection
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains("body ownership is not known")));
            }
        }
    }

    #[test]
    fn nested_instances_compose_local_frames_and_repeat_shared_prototypes() {
        const TOLERANCE: f64 = 1e-12;
        let (mut carriers, components) = nested_fixture();
        let mut second = carriers[0].clone();
        second.id = format!("{STREAM}:design-component-occurrence#400");
        second.occurrence_guid = guid("00000000-0000-4000-8000-000000000004").into();
        carriers.push(second);
        let projection = project_carriers(&carriers, &components, &[COMPONENT_BODY]);
        assert!(projection.losses.is_empty(), "{:?}", projection.losses);
        assert_eq!(projection.definitions.len(), 3);
        assert_eq!(projection.occurrences.len(), 7);
        let component = crate::record_ids::neutral_component_id(&guid(COMPONENT_CONTEXT));
        assert_eq!(
            projection
                .definitions
                .iter()
                .flat_map(|definition| &definition.bodies)
                .count(),
            1
        );
        let mut expanded = cadmpeg_ir::document::Model::default();
        crate::tree::assemble(
            &mut expanded,
            crate::tree::Projected {
                definitions: projection.definitions.clone(),
                occurrences: projection.occurrences.clone(),
                placements: projection.placements.clone(),
            },
            None,
        );
        let paths = super::paths::LocalOccurrencePaths::new(
            &carriers,
            &[],
            &expanded.product_definitions,
            &expanded.occurrences,
            &[],
        );
        assert!(paths
            .resolve(STREAM, &[carriers[1].occurrence_guid.as_str().to_owned()])
            .is_none());
        // §8.1: the module, placed twice, owns its two children once; the
        // placed instance tree has four leaves.
        let stated = crate::tree::stated(projection.into(), None);
        let module =
            crate::record_ids::neutral_component_id(&guid("00000000-0000-4000-8000-000000000101"));
        let children = [&carriers[1], &carriers[2]].map(|child| {
            crate::record_ids::neutral_component_occurrence_id(&child.occurrence_guid)
        });
        assert_eq!(
            crate::tree::listed(&stated, &module),
            children.iter().collect::<Vec<_>>()
        );
        assert_eq!(stated.occurrences.len(), 4);
        assert!(stated
            .occurrences
            .iter()
            .all(|occurrence| occurrence.overrides.is_empty()));
        let poses = crate::tree::world_poses(&stated);
        for parent in [&carriers[0], &carriers[3]] {
            let parent_id =
                crate::record_ids::neutral_component_occurrence_id(&parent.occurrence_guid);
            for (child, y_min, face_x) in [(&carriers[1], 40.0, 10.0), (&carriers[2], 50.0, 0.0)] {
                let own =
                    crate::record_ids::neutral_component_occurrence_id(&child.occurrence_guid);
                let id = crate::ids::nested_occurrence_id(&parent_id, &own);
                let pose = poses[&id];
                assert_eq!(
                    stated
                        .occurrences
                        .iter()
                        .find(|occurrence| occurrence.id == own)
                        .unwrap()
                        .prototype,
                    component
                );
                assert_eq!(
                    paths.resolve(
                        STREAM,
                        &[
                            parent.occurrence_guid.as_str().to_owned(),
                            child.occurrence_guid.as_str().to_owned()
                        ]
                    ),
                    Some((id, 2))
                );
                let mut min = [f64::INFINITY; 3];
                let mut max = [f64::NEG_INFINITY; 3];
                for x in [0.0, 10.0] {
                    for y in [0.0, 10.0] {
                        for z in [0.0, 10.0] {
                            let point = pose
                                .apply_point(cadmpeg_ir::math::Point3::new(x, y, z))
                                .unwrap()
                                .get();
                            for (axis, value) in [point.x, point.y, point.z].into_iter().enumerate()
                            {
                                min[axis] = min[axis].min(value);
                                max[axis] = max[axis].max(value);
                            }
                        }
                    }
                }
                for (actual, expected) in
                    min.into_iter()
                        .chain(max)
                        .zip([20.0, y_min, 0.0, 30.0, y_min + 10.0, 10.0])
                {
                    assert!((actual - expected).abs() < TOLERANCE);
                }
                for y in [0.0, 10.0] {
                    for z in [0.0, 10.0] {
                        let face = pose
                            .apply_point(cadmpeg_ir::math::Point3::new(face_x, y, z))
                            .unwrap()
                            .get();
                        assert!((face.y - 50.0).abs() < TOLERANCE);
                    }
                }
            }
        }
    }

    #[test]
    fn an_operation_placement_stays_local_beneath_its_containing_instance() {
        const TOLERANCE: f64 = 1e-12;
        let (carriers, components) = nested_fixture();
        let mut transform = super::IDENTITY;
        transform[0][3] = 2.0;
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#600"),
            crate::records::feature::scope::DesignFeatureKind::DerivedInstance,
            600,
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::DerivedInstance(slot) =
            scope.payload_mut()
        {
            *slot = Some(derived_construction(&carriers[2], 601, 600, transform));
        }
        let bodies = BTreeSet::new();
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[scope],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits {
                max_entities: 4,
                ..Default::default()
            },
        })
        .unwrap();
        assert!(projection.losses.iter().any(|loss| loss.code
            == crate::loss::F3dLossCode::FeatureDerivedInstanceScopePlacementAssumed.kind()));
        assert!(!projection.losses.iter().any(|loss| loss.code
            == crate::loss::F3dLossCode::FeatureDerivedInstanceDefinitionUnresolved.kind()));
        let stated = crate::tree::stated(projection.into(), None);
        let parent =
            crate::record_ids::neutral_component_occurrence_id(&carriers[0].occurrence_guid);
        let own = crate::record_ids::neutral_component_occurrence_id(&carriers[2].occurrence_guid);
        assert_eq!(
            crate::tree::owner_of(&stated, &own).map(|owner| owner.id.clone()),
            Some(crate::record_ids::neutral_component_id(&guid(
                "00000000-0000-4000-8000-000000000101"
            ))),
            "the operation-placed occurrence stays in its containing component"
        );
        let rows = crate::tree::world_poses(&stated)
            [&crate::ids::nested_occurrence_id(&parent, &own)]
            .rows();
        assert!((rows[0][3] - 30.0).abs() < TOLERANCE);
        assert!((rows[1][3] - 60.0).abs() < TOLERANCE);
        let local = stated
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == own)
            .unwrap();
        assert!((local.transform.unwrap().rows()[0][3] - 20.0).abs() < TOLERANCE);
    }

    #[test]
    fn occurrence_keys_are_local_to_their_design_stream() {
        const OTHER_STREAM: &str = "f3d:DesignOther/BulkStream.dat";
        let mut components = two_component_stream(Some(276));
        components.insert(OTHER_STREAM.to_owned(), components[STREAM].clone());
        let first = carrier(
            100,
            "00000000-0000-4000-8000-000000000001",
            DesignComponentOccurrencePlacement::Base,
            DOCUMENT_ROOT,
        );
        let mut second = first.clone();
        second.id = format!("{OTHER_STREAM}:design-component-occurrence#100");
        let carriers = [first, second];
        let projection = project_carriers(&carriers, &components, &[]);
        assert!(projection.losses.is_empty());
        assert_eq!(projection.occurrences.len(), 4);
        let stated = crate::tree::stated(projection.into(), None);
        let paths = super::paths::LocalOccurrencePaths::new(
            &carriers,
            &[],
            &stated.product_definitions,
            &stated.occurrences,
            &[],
        );
        let key = vec![carriers[0].occurrence_guid.as_str().to_owned()];
        let first = paths.resolve(STREAM, &key).unwrap().0;
        let second = paths.resolve(OTHER_STREAM, &key).unwrap().0;
        assert_ne!(first, second);
        // Both streams' root components are the one definition of their
        // shared naming space, below the document root; it owns both.
        let root = crate::record_ids::neutral_component_id(&guid(ROOT_CONTEXT));
        for occurrence in [&first, &second] {
            assert_eq!(
                crate::tree::owner_of(&stated, occurrence).map(|owner| &owner.id),
                Some(&root)
            );
        }
    }

    #[test]
    fn deep_identity_owner_chains_resolve_through_the_assembly_graph() {
        let mut components = two_component_stream(Some(276));
        let stream = components.get_mut(STREAM).unwrap();
        let mut carriers = Vec::new();
        let mut owner = DOCUMENT_ROOT;
        for index in 0..64 {
            let record = 1000 + index * 2;
            stream.roots.insert(
                record,
                ComponentDefinition {
                    root_entity: record + 1,
                    context_uuid: guid(&format!("00000000-0000-4000-8000-{record:012}")),
                    name: None,
                },
            );
            let mut child = carrier(
                record,
                &format!("00000000-0000-4000-8001-{record:012}"),
                DesignComponentOccurrencePlacement::Base,
                owner,
            );
            child.component_record_index = record;
            carriers.push(child);
            owner = record + 1;
        }
        let projection = project_carriers(&carriers, &components, &[]);
        assert!(projection.losses.is_empty());
        assert_eq!(projection.occurrences.len(), 65);
        let stated = crate::tree::stated(projection.into(), None);
        let poses = crate::tree::world_poses(&stated);
        assert_eq!(poses.len(), 64);
        for pose in poses.values() {
            assert_eq!(*pose, cadmpeg_ir::transform::Transform::identity());
        }
    }

    #[test]
    fn malformed_owners_and_expansion_limits_have_distinct_losses() {
        let (mut carriers, components) = nested_fixture();
        carriers[1].owner_entity = 999;
        let projection = project_carriers(&carriers, &components, &[]);
        assert_eq!(projection.losses.len(), 1);
        assert_eq!(
            projection.losses[0].code,
            crate::loss::F3dLossCode::LocalOccurrenceOwnerUnbound.kind()
        );
        let (carriers, components) = nested_fixture();
        let bodies = BTreeSet::new();
        let projection = super::project_local_components(&super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &carriers,
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits {
                max_entities: 3,
                ..Default::default()
            },
        })
        .unwrap();
        assert_eq!(projection.occurrences.len(), 3);
        assert_eq!(projection.losses.len(), 1);
        assert_eq!(
            projection.losses[0].code,
            crate::loss::F3dLossCode::LocalOccurrenceExpansionLimit.kind()
        );
        let stated = crate::tree::stated(projection.into(), None);
        assert!(stated
            .occurrences
            .iter()
            .all(|occurrence| { crate::tree::owner_of(&stated, &occurrence.id).is_some() }));
    }

    #[test]
    fn local_component_placement_scales_only_translation_to_millimetres() {
        let transform = [
            [0.0, -1.0, 0.0, 1.25],
            [1.0, 0.0, 0.0, -2.5],
            [0.0, 0.0, 1.0, 3.75],
            [0.0, 0.0, 0.0, 1.0],
        ];
        assert_eq!(
            super::neutral_transform(transform).unwrap().rows(),
            [
                [0.0, -1.0, 0.0, 12.5],
                [1.0, 0.0, 0.0, -25.0],
                [0.0, 0.0, 1.0, 37.5],
                [0.0, 0.0, 0.0, 1.0],
            ]
        );
    }

    #[test]
    fn equal_component_guids_share_one_definition_across_carrier_references() {
        const COMPONENT: &str = "11111111-2222-4333-8444-555555555555";
        const SOURCE: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        const COPY: &str = "aaaaaaaa-bbbb-4ccc-8ddd-ffffffffffff";
        let occurrence = |record_index: u32, component_record_index: u64, occurrence_guid: &str| {
            DesignComponentOccurrence::try_new(
                crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                    id: format!(
                        "f3d:Design/BulkStream.dat:design-component-occurrence#{record_index}"
                    ),
                    class_tag: crate::records::references::DesignClassTag::try_from(
                        "256".to_owned(),
                    )
                    .unwrap(),
                    record_index,
                    byte_offset: u64::from(record_index),
                    component_record_index,
                    component_guid: COMPONENT.to_owned().try_into().expect("GUID"),
                    occurrence_guid: occurrence_guid.to_owned().try_into().expect("GUID"),
                    placement: crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                    owner_entity: 0,
                },
            )
            .unwrap()
        };
        let native_occurrences = [occurrence(100, 700, SOURCE), occurrence(101, 701, COPY)];
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            crate::records::feature::scope::DesignFeatureKind::CopyPaste,
            10,
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::CopyPaste(slot) =
            scope.payload_mut()
        {
            *slot = Some(DesignCopyPasteComponentOperation {
                relation_record_index: 20,
                source_occurrence_record_index: 100,
                copied_occurrence_record_index: 101,
                component_guid: COMPONENT.to_owned().try_into().expect("GUID"),
                source_occurrence_guid: SOURCE.to_owned().try_into().expect("GUID"),
                copied_occurrence_guid: COPY.to_owned().try_into().expect("GUID"),
                source_transform: identity_matrix().try_into().unwrap(),
                source_transform_offset: 0,
                copied_transform: identity_matrix().try_into().unwrap(),
                copied_transform_offset: 0,
            });
        }

        let (definitions, occurrences) =
            project_without_naming_spaces(&[scope], &native_occurrences);

        assert_eq!(definitions.len(), 1);
        assert_eq!(occurrences.len(), 2);
        let definition = definitions[0].id.clone();
        assert!(occurrences
            .iter()
            .all(|occurrence| occurrence.prototype == definition));
    }

    #[test]
    fn derived_instance_projects_its_joined_local_occurrence() {
        const COMPONENT: &str = "11111111-2222-4333-8444-555555555555";
        const OCCURRENCE: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#385",
            crate::records::feature::scope::DesignFeatureKind::DerivedInstance,
            385,
        );
        let native_occurrence = DesignComponentOccurrence::try_new(
            crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "f3d:Design/BulkStream.dat:design-component-occurrence#382".into(),
                class_tag: crate::records::references::DesignClassTag::try_from("380".to_owned())
                    .unwrap(),
                record_index: 382,
                byte_offset: 0,
                component_record_index: 305,
                component_guid: COMPONENT.to_owned().try_into().expect("GUID"),
                occurrence_guid: OCCURRENCE.to_owned().try_into().expect("GUID"),
                placement: crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Explicit {
                    ordinal: std::num::NonZeroU32::MIN,
                    transform: identity_matrix().try_into().unwrap(),
                },
                owner_entity: 0,
            },
        )
        .unwrap();
        if let crate::records::feature::scope::DesignScopePayloadMut::DerivedInstance(slot) =
            scope.payload_mut()
        {
            *slot = Some(derived_construction(
                &native_occurrence,
                383,
                385,
                identity_matrix(),
            ));
        }
        let (definitions, occurrences) = project_without_naming_spaces(
            std::slice::from_ref(&scope),
            std::slice::from_ref(&native_occurrence),
        );
        assert_eq!(definitions.len(), 1);
        assert_eq!(occurrences.len(), 1);
        assert_eq!(
            occurrences[0].id,
            crate::record_ids::neutral_component_occurrence_id(
                &crate::records::mesh::DesignOccurrenceKey::try_from(OCCURRENCE.to_owned())
                    .unwrap()
            )
        );
        assert_eq!(
            occurrences[0].prototype,
            crate::ids::neutral_component_record_id(STREAM, 305)
        );

        let mut held = [scope.clone()];
        let losses = super::placed::tests::placed(
            &mut held,
            &super::paths::LocalOccurrencePaths::default(),
            &occurrences,
        );
        assert!(losses.is_empty());
        let inserted = held[0].placed_occurrences.as_ref().unwrap().clone();
        assert!(inserted.complete());
        assert_eq!(
            inserted.occurrences.as_slice(),
            std::slice::from_ref(&occurrences[0].id)
        );
        let (_, operation_occurrences) =
            project_without_naming_spaces(std::slice::from_ref(&scope), &[]);
        assert_eq!(operation_occurrences.len(), 1);
        let mut held = [scope.clone()];
        let timeline = std::collections::HashSet::from([scope.id.clone()]);
        let losses = super::placed::read(
            &mut held,
            &timeline,
            &super::placed::Sources {
                references: &[],
                paths: &super::paths::LocalOccurrencePaths::new(
                    &[],
                    &[],
                    &[],
                    &operation_occurrences,
                    &[],
                ),
                carriers: &[],
                occurrences: &operation_occurrences,
            },
        );
        assert!(losses.is_empty());
        assert_eq!(held[0].placed_occurrences.as_ref(), Some(&inserted));
    }

    fn derived_construction(
        carrier: &DesignComponentOccurrence,
        relation: u32,
        scope_record: u32,
        transform: [[f64; 4]; 4],
    ) -> DesignDerivedInstanceConstruction {
        use crate::records::feature::assembly_features::{
            DesignDerivedInstanceCarrier, DesignDerivedInstancePlacement,
            DesignDerivedInstanceReference, DesignDerivedInstanceRelation,
            DesignDerivedInstanceSource, DesignDerivedInstanceSourcePlacement,
        };
        DesignDerivedInstanceConstruction {
            reference: DesignDerivedInstanceReference::plain(carrier.component_record_index),
            placements: vec![DesignDerivedInstanceSourcePlacement {
                reference: DesignDerivedInstanceReference::plain(u64::from(relation)),
                placement: DesignDerivedInstancePlacement::Matrix {
                    value: transform.map(|row| row.map(|value| value.try_into().unwrap())),
                    offset: 48,
                },
            }],
            auxiliary_pairs: Vec::new(),
            repeated_references: Vec::new(),
            primary_reference: DesignDerivedInstanceReference::plain(u64::from(relation)),
            context_placement: DesignDerivedInstancePlacement::Identity { flag_offset: 233 },
            trailer_guid: guid("12345678-1234-4234-8234-123456789abc"),
            sources: vec![DesignDerivedInstanceSource {
                reference: DesignDerivedInstanceReference::plain(u64::from(relation)),
                relation: Some(DesignDerivedInstanceRelation {
                    carrier_reference: DesignDerivedInstanceReference::plain(u64::from(
                        carrier.record_index,
                    )),
                    middle_reference: DesignDerivedInstanceReference::plain(1000),
                    scope_reference: DesignDerivedInstanceReference::plain(u64::from(scope_record)),
                    carrier: Some(DesignDerivedInstanceCarrier {
                        component_record_index: carrier.component_record_index,
                        component_guid: carrier.component_guid.clone(),
                        occurrence_guid: carrier.occurrence_guid.clone(),
                        transform: carrier.transform().map_or(
                            crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                            |matrix| matrix.value,
                        ),
                    }),
                }),
            }],
        }
    }

    fn component_insert_scope(record_index: u32, role: &str) -> DesignParameterScope {
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#{record_index}"),
            crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
            record_index,
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(slot) =
            scope.payload_mut()
        {
            slot.construction = Some(
                crate::records::feature::assembly_features::DesignComponentInsertConstruction {
                    relation_record_index: record_index + 1,
                    carrier_record_index: record_index + 2,
                    occurrence_identity: None,
                    neutron_role: role.into(),
                    neutron_role_offset: 0,
                    occurrence_key: None,
                    placement: None,
                },
            );
        }
        scope
    }

    fn placed_component_insert_scope(
        record_index: u32,
        role: &str,
        translation: [f64; 3],
    ) -> DesignParameterScope {
        let mut scope = component_insert_scope(record_index, role);
        let mut matrix = identity_matrix();
        for (row, value) in matrix.iter_mut().zip(translation) {
            row[3] = value;
        }
        if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
            crate::records::feature::assembly_features::DesignComponentInsertScope {
                construction: Some(construction),
                ..
            },
        ) = scope.payload_mut()
        {
            construction.placement = Some(
                crate::records::feature::assembly_features::DesignComponentInsertMatrix {
                    scope: crate::records::identity::Located {
                        value: matrix.try_into().unwrap(),
                        offset: 0,
                    },
                    carrier_offset: None,
                },
            );
        }
        scope
    }

    fn resolved_role_reference() -> crate::records::xref::XrefReference {
        crate::records::xref::XrefReference {
            current_pose: None,
            operation_pose: None,
            contained_poses: Vec::new(),
            owned_poses: Vec::new(),
            hidden_contained: Vec::new(),
            id: "f3d:xref:reference#0-occurrence-0".into(),
            ordinal: 0,
            occurrence_ordinal: 0,
            placement_source: Some(crate::records::xref::XrefPlacementSource {
                frame_bytes: Vec::new().into(),
                occurrence_guid: None,
                stream: STREAM.into(),
                carrier_record_index: 52,
                owner: None,
            }),
            from: "root.f3d".to_owned().try_into().unwrap(),
            relative_path: "part.f3d".to_owned().try_into().unwrap(),
            neutron_role: "resolved-role".to_owned().try_into().unwrap(),
            neutron_data: "data".into(),
            transform: Some(identity_matrix().try_into().unwrap()),
        }
    }

    fn loss_codes(inserts: &super::ComponentInserts) -> Vec<cadmpeg_ir::report::loss::LossKind> {
        inserts.losses().into_iter().map(|loss| loss.code).collect()
    }

    #[test]
    fn external_component_features_and_joint_operands_use_unique_instance_paths() {
        let scope = component_insert_scope(50, "resolved-role");
        let scopes = [scope.clone()];
        let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);
        let table = crate::xref::XrefTable {
            references: vec![resolved_role_reference()],
            ..Default::default()
        };
        let components = BTreeMap::new();
        let bodies = BTreeSet::new();
        let sources = super::LocalComponentSources {
            hidden_bodies: None,
            scopes: &[],
            occurrences: &[],
            paths: &[],
            components: &components,
            body_bindings: &[],
            bodies: Some(&bodies),
            limits: cadmpeg_core::decode::ResourceLimits::default(),
        };
        let base = crate::xref_compose::project_occurrences(&table, &sources, &[])
            .unwrap()
            .occurrences
            .remove(0);
        let mut foreign = table.references[0].clone();
        foreign.id = "f3d:foreign@xref:reference#0-occurrence-0".to_owned();
        foreign.placement_source.as_mut().unwrap().stream =
            "f3d:OtherDesign/BulkStream.dat".to_owned();
        let references = [foreign, table.references[0].clone()];
        let mut projected = Vec::new();
        for count in 1..=2 {
            let mut occurrence = base.clone();
            let parent =
                cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#group-{count}"))
                    .unwrap();
            occurrence.id = crate::ids::nested_xref_occurrence_id(&parent, 0, 0);
            projected.push(occurrence);
            let mut inserts = super::ComponentInserts::decide(&scopes, &timelines, &references);
            inserts.bind_external_paths(&references, &[], &[], &projected);
            let mut held = [scope.clone()];
            let timeline = std::collections::HashSet::from([scope.id.clone()]);
            let losses = super::placed::read(
                &mut held,
                &timeline,
                &super::placed::Sources {
                    references: &table.references,
                    paths: &super::paths::LocalOccurrencePaths::default(),
                    carriers: &[],
                    occurrences: &projected,
                },
            );
            let placed = held[0].placed_occurrences.as_ref().unwrap();
            if count == 1 {
                assert_eq!(inserts.occurrence(&scope.id), Some(&projected[0].id));
                assert!(losses.is_empty());
                assert!(placed.complete());
                assert_eq!(
                    placed.occurrences.as_slice(),
                    std::slice::from_ref(&projected[0].id)
                );
            } else {
                for passed_over in 0..count {
                    let one = crate::xref::unique_occurrence(
                        &table.references[0],
                        &projected,
                        &BTreeSet::from([projected[passed_over].id.clone()]),
                    );
                    assert_eq!(one, Some(&projected[1 - passed_over]));
                }
                assert!(inserts.occurrence(&scope.id).is_none());
                assert!(placed.occurrences.is_empty());
                assert!(!placed.complete());
                assert_eq!(
                    losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
                    [
                        &crate::loss::F3dLossCode::FeatureOccurrencePathUnresolved.kind(),
                        &crate::loss::F3dLossCode::FeatureComponentInsertMembershipAssumed.kind(),
                    ]
                );
            }
        }
    }

    #[test]
    fn unresolved_component_insert_occurrences_follow_scopes_without_features() {
        let unresolved = component_insert_scope(40, "unresolved-role");
        let resolved = component_insert_scope(50, "resolved-role");
        let scopes = [unresolved.clone(), resolved.clone()];
        let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);

        let inserts =
            super::ComponentInserts::decide(&scopes, &timelines, &[resolved_role_reference()]);
        let (definitions, occurrences) = inserts.unresolved_occurrences().unwrap();

        assert_eq!(occurrences.len(), 1);
        assert_eq!(
            occurrences[0].id,
            crate::record_ids::neutral_component_insert_occurrence_id(&unresolved)
        );
        assert_eq!(occurrences[0].native_ref, native_record_id(&unresolved.id));
        assert_eq!(definitions.len(), 1);
        assert_eq!(occurrences[0].prototype, definitions[0].id);
        assert_eq!(
            definitions[0].storage,
            cadmpeg_ir::products::Storage::External(
                cadmpeg_ir::products::ExternalDocument::default()
            )
        );
        assert_eq!(inserts.occurrence(&unresolved.id), Some(&occurrences[0].id));
        assert_eq!(
            inserts.occurrence(&resolved.id),
            Some(&crate::ids::neutral_xref_occurrence_id(0, 0))
        );
        assert!(inserts.losses().is_empty());
    }

    #[test]
    fn an_unlisted_component_insert_scope_is_an_operand_without_an_occurrence() {
        let listed = component_insert_scope(40, "listed-role");
        let operand = component_insert_scope(50, "operand-role");
        let timelines =
            crate::design::test_support::synthetic_feature_timelines(std::slice::from_ref(&listed));

        let inserts =
            super::ComponentInserts::decide(&[listed.clone(), operand.clone()], &timelines, &[]);

        let (_, occurrences) = inserts.unresolved_occurrences().unwrap();
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].native_ref, native_record_id(&listed.id));
        assert_eq!(inserts.occurrence(&operand.id), None);
        assert!(inserts.losses().is_empty());
    }

    #[test]
    fn component_inserts_without_an_authored_order_are_not_projected() {
        let scopes = [
            component_insert_scope(40, "first-role"),
            component_insert_scope(50, "second-role"),
        ];

        let inserts = super::ComponentInserts::decide(&scopes, &[], &[]);

        assert!(inserts.unresolved_occurrences().unwrap().1.is_empty());
        assert_eq!(inserts.occurrence(&scopes[0].id), None);
        assert_eq!(
            loss_codes(&inserts),
            [crate::loss::F3dLossCode::ComponentInsertOrderUnknown.kind()]
        );
    }

    #[test]
    fn a_component_insert_without_a_millimetre_placement_is_skipped_with_a_loss() {
        let unplaced = placed_component_insert_scope(40, "unplaced-role", [1.0e308, 0.0, 0.0]);
        let placed = placed_component_insert_scope(50, "placed-role", [1.0, 2.0, 3.0]);
        let scopes = [unplaced.clone(), placed.clone()];
        let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);

        let inserts = super::ComponentInserts::decide(&scopes, &timelines, &[]);

        let (_, occurrences) = inserts.unresolved_occurrences().unwrap();
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].native_ref, native_record_id(&placed.id));
        assert_eq!(
            occurrences[0].transform.unwrap().rows()[0][3],
            10.0,
            "translation projects to millimetres"
        );
        assert_eq!(inserts.occurrence(&unplaced.id), None);
        assert_eq!(
            loss_codes(&inserts),
            [crate::loss::F3dLossCode::ComponentInsertUnplaced.kind()]
        );
    }

    #[test]
    fn unresolved_component_insert_features_bind_to_their_scope_occurrence() {
        let scope = component_insert_scope(40, "unresolved-role");
        let scopes = std::slice::from_ref(&scope);
        let inserts = super::ComponentInserts::decide(
            scopes,
            &crate::design::test_support::synthetic_feature_timelines(scopes),
            &[],
        );
        let (_, occurrences) = inserts.unresolved_occurrences().unwrap();
        let mut held = [scope.clone()];
        let losses = super::placed::tests::placed(
            &mut held,
            &super::paths::LocalOccurrencePaths::default(),
            &occurrences,
        );
        assert!(losses.is_empty());
        let placed = held[0].placed_occurrences.as_ref().unwrap();
        assert!(placed.complete());
        assert_eq!(
            placed.occurrences,
            [crate::record_ids::neutral_component_insert_occurrence_id(
                &scope
            )]
        );
    }
}
