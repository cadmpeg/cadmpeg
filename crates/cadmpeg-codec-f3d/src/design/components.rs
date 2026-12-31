// SPDX-License-Identifier: Apache-2.0
//! Project exact local component operations into neutral product structure.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod owners;
pub(crate) mod paths;
pub(crate) mod placed;
pub(crate) mod suppressed;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_asm::units::LEN_TO_MM;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;

use crate::design::decode::components::{ComponentDefinition, StreamComponents};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::xref::pose_rows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::component_path::DesignComponentPath;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::{
    assembly::DesignAssemblyOperandQualifier,
    assembly_features::{
        DesignComponentInsertConstruction, DesignComponentInsertPlacement,
        DesignComponentOccurrence, DesignComponentOccurrencePlacement,
    },
    scope::DesignParameterScope,
};
use cadmpeg_f3d_native::records::identity::is_chainable;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::sketch_placement::placements_agree;

pub(crate) struct LocalComponentSources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) occurrences: &'a [DesignComponentOccurrence],
    pub(crate) paths: &'a [DesignComponentPath],
    pub(crate) components: &'a BTreeMap<String, StreamComponents>,
    pub(crate) body_bindings: &'a [DesignBodyBinding],
    pub(crate) bodies: Option<&'a BTreeSet<BodyId>>,
    pub(crate) hidden_bodies: Option<&'a BTreeSet<BodyId>>,
    pub(crate) limits: cadmpeg_core::decode::ResourceLimits,
}

#[derive(Debug)]
pub(crate) struct LocalComponentProjection {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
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
        .filter_map(|components| components.stated_root())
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

#[cfg(test)]
pub(crate) fn project_local_components(
    sources: &LocalComponentSources<'_>,
) -> Result<LocalComponentProjection, cadmpeg_core::CodecError> {
    project_local_components_with_types(sources, &[])
}

pub(crate) fn project_local_components_with_types(
    sources: &LocalComponentSources<'_>,
    types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) -> Result<LocalComponentProjection, cadmpeg_core::CodecError> {
    let mut projector = Projector::new(sources);
    let mut types_by_stream = std::collections::HashMap::new();
    let mut qualifier_placed = BTreeSet::new();
    let mut unplaced_copies = Vec::new();
    for scope in sources.scopes {
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap_or_default();
        let relation_only = scope.assembly_alignment().is_some_and(|alignment| {
            if scope.kind()
                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt
                && !super::assembly::rigid_as_built_scope(scope)
            {
                return true;
            }
            let compact_as_built = super::assembly::compact_placement_as_built_scope(scope);
            if !compact_as_built && alignment.frame_sense.is_none() {
                return false;
            }
            let stream_types = types_by_stream.entry(stream).or_insert_with(|| {
                cadmpeg_f3d_native::ids::stream_entry_name(stream)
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
            cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment::operand_qualifiers,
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
                        root.pose().rows()
                    }),
                );
                if pose.is_some() {
                    projector.current_poses.insert(&root.id);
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
            );
            projector.place(
                stream,
                ComponentIdentity::CarrierGuid(&operation.component_guid),
                &operation.copied_occurrence_guid,
                operation.copied_transform,
            );
        }
        if let Some(construction) = scope.derived_instance_construction() {
            if construction.places_no_source() {
                unplaced_copies.push((stream, scope.id.as_str(), construction));
            } else {
                projector.place_derived(stream, &scope.id, construction);
            }
        }
        let Some(
            cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternInstances::Components {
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
            );
        }
    }
    for (stream, scope, construction) in unplaced_copies {
        projector.place_derived(stream, scope, construction);
    }
    projector.path_poses.operation_placed = projector
        .occurrences
        .keys()
        .filter(|key| !qualifier_placed.contains(*key))
        .cloned()
        .collect();
    projector.place_root_contained_carriers();
    projector.attach_root_occurrences();
    projector.expand_nested_carriers();
    projector.apply_path_poses();
    projector.reject_unproven_object_poses();
    projector.retain_unplaced_definitions();
    projector.finish()
}

const STORED_FRAME_OCCURRENCE_SUFFIX: &str = "/stored-frame-occurrence";

/// Whether `occurrence` is the seed of a pattern of the component
/// `component_guid`: its Base occurrence.
pub(crate) fn is_pattern_seed(
    occurrence: &DesignComponentOccurrence,
    component_guid: &str,
) -> bool {
    occurrence
        .component_guid
        .as_str()
        .eq_ignore_ascii_case(component_guid)
        && matches!(
            occurrence.placement(),
            DesignComponentOccurrencePlacement::Base
        )
}

/// The occurrence ordinal of the copy that pattern instance `instance` makes.
/// The seed is instance 0.
pub(crate) fn pattern_copy_ordinal(instance: usize) -> Option<u32> {
    u32::try_from(instance).ok()?.checked_add(1)
}

pub(crate) fn is_stored_frame_occurrence(occurrence: &Occurrence) -> bool {
    occurrence
        .id
        .as_str()
        .ends_with(STORED_FRAME_OCCURRENCE_SUFFIX)
}

fn place_uninstanced_definitions(
    occurrences: &mut BTreeMap<String, (Occurrence, Option<&DesignComponentOccurrence>)>,
    definitions: &BTreeMap<String, ProductDefinition>,
) -> Result<NamedRecords, cadmpeg_core::CodecError> {
    if occurrences.is_empty() {
        return Ok(NamedRecords::default());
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
    Ok(uninstanced
        .iter()
        .map(ProductDefinitionId::as_str)
        .collect())
}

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
    crate::tree::world_pose(&chain).ok()
}

fn is_world_identity(transform: cadmpeg_ir::transform::Transform) -> bool {
    transform.agrees_with(
        cadmpeg_ir::transform::Transform::identity(),
        EPS_PATH_POSE_SHIFT_MM,
        EPS_PATH_POSE_LINEAR,
    )
}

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
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(sibling.id()) else {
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
                || cadmpeg_f3d_native::ids::neutral_component_record_id(stream, record),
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
            cadmpeg_f3d_native::ids::native_stream(binding.id()),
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
    PoseOutOfRange,
}

impl Unplaced {
    fn reason(self) -> &'static str {
        match self {
            Self::ObjectPoseUnresolved => "the object-prelude placement has no independent component-path proof of its body frame",
            Self::PoseOutOfRange => "the stored placement has no finite millimetre pose",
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
    carrier_placements: NamedRecords,
    unplaced_copies: NamedRecords,
    scope_placements: NamedRecords,
    context_transforms: NamedRecords,
    definitions: NamedRecords,
    unrepresentable_placements: NamedRecords,
}

fn carrier_ids(carriers: &[&DesignComponentOccurrence]) -> NamedRecords {
    carriers.iter().map(|carrier| carrier.id.as_str()).collect()
}

struct Projector<'a> {
    sources: &'a LocalComponentSources<'a>,
    native_by_guid: BTreeMap<(String, String), Option<&'a DesignComponentOccurrence>>,
    shared_guids: BTreeSet<String>,
    definitions: BTreeMap<String, ProductDefinition>,
    occurrences: BTreeMap<String, (Occurrence, Option<&'a DesignComponentOccurrence>)>,
    parents: BTreeMap<String, OccurrenceId>,
    unplaced: BTreeMap<Unplaced, NamedRecords>,
    rejected: BTreeSet<&'a str>,
    current_poses: BTreeSet<&'a str>,
    operation_current_poses: usize,
    path_poses: PathPoseOutcome,
    chain_findings: paths::ChainFindings<'a>,
    derived: DerivedProjectionLosses,
}

const EPS_PATH_POSE_AGREE: f64 = 1.0e-6;
const EPS_PATH_POSE_SHIFT_MM: f64 = 1.0e-4;
const EPS_PATH_POSE_LINEAR: f64 = 1.0e-6;

const EPS_PATH_POSE_LOCAL_REL: f64 = 1.0e-6;
// resource-cap: MAX_PATH_ASSIGNMENT_STEPS = 4
const MAX_PATH_ASSIGNMENT_STEPS: usize = 100_000;

enum PathJob<'p> {
    Single(usize, [[f64; 4]; 4], Vec<&'p DesignComponentPath>),
    Group(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum JobOrder {
    Single(usize),
    Group(std::cmp::Reverse<usize>),
}

type LocalChoice = (usize, cadmpeg_ir::transform::Transform);

struct AssignmentSearch<'s> {
    options: &'s [Vec<LocalChoice>],
    order: &'s [usize],
    chosen: Vec<LocalChoice>,
    steps: usize,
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
            let Some(steps) = self.steps.checked_add(1_usize) else {
                return;
            };
            self.steps = steps;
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

#[derive(Default)]
struct PathPoseOutcome {
    unresolved: NamedRecords,
    disagreeing: NamedRecords,
    changed: NamedRecords,
    /// Largest translation change, in millimetres.
    largest_shift_mm: f64,
    inferred_carriers: NamedRecords,
    inferred_instances: usize,
    inferred_groups: usize,
    marked_prelude_placements: NamedRecords,
    object_prelude_placements: NamedRecords,
    pathless_prelude_placements: NamedRecords,
    ordinal_prefix_one_placements: NamedRecords,
    path_streams: BTreeSet<String>,
    operation_placed: BTreeSet<String>,
    applied_carriers: BTreeSet<String>,
    applied_instances: BTreeSet<String>,
    path_targets: BTreeSet<String>,
    blocked_streams: BTreeSet<String>,
    superseded: BTreeMap<paths::Supersession, NamedRecords>,
    superseded_instances: BTreeMap<String, paths::Supersession>,
    unresolved_chains: NamedRecords,
}

struct PathInstance {
    key: String,
    stream: String,
    record: u64,
    ancestors: Vec<u64>,
}

impl PathInstance {
    fn closes(&self, chain: &[u64]) -> bool {
        chain.split_last().is_some_and(|(target, containers)| {
            *target == self.record && containers.iter().eq(self.ancestors.iter().rev())
        })
    }
}

impl<'a> Projector<'a> {
    fn new(sources: &'a LocalComponentSources<'a>) -> Self {
        let native_by_guid = cadmpeg_core::decode::unique_btree_index(
            sources.occurrences.iter().map(|occurrence| {
                (
                    (
                        cadmpeg_f3d_native::ids::native_stream(&occurrence.id)
                            .unwrap_or_default()
                            .to_owned(),
                        occurrence.occurrence_guid.as_str().to_ascii_lowercase(),
                    ),
                    occurrence,
                )
            }),
        );
        let shared_guids =
            cadmpeg_core::decode::repeated_keys(native_by_guid.keys().map(|(_, key)| key.clone()));
        Self {
            sources,
            native_by_guid,
            shared_guids,
            definitions: BTreeMap::new(),
            occurrences: BTreeMap::new(),
            parents: BTreeMap::new(),
            unplaced: BTreeMap::new(),
            rejected: BTreeSet::new(),
            current_poses: BTreeSet::new(),
            operation_current_poses: 0,
            path_poses: PathPoseOutcome::default(),
            chain_findings: paths::chain_findings(
                sources.paths,
                sources.occurrences,
                sources.components,
            ),
            derived: DerivedProjectionLosses::default(),
        }
    }

    fn occurrence_id(
        &self,
        stream: &str,
        key: &impl cadmpeg_f3d_native::records::mesh::OccurrenceIdentity,
    ) -> OccurrenceId {
        if self
            .shared_guids
            .contains(&key.identity_text().to_ascii_lowercase())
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
            .get_key_value(cadmpeg_f3d_native::ids::native_stream(&carrier.id)?)?;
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
    ) -> Option<&'c cadmpeg_f3d_native::records::xref::XrefCurrentPose> {
        paths::current_pose(carrier, &self.chain_findings.superseded)
    }

    fn root_contained_pose(&self, carrier: &DesignComponentOccurrence) -> Option<[[f64; 4]; 4]> {
        let (_, components) = self.stream_components(carrier)?;
        let root = components.stated_root()?;
        let rows = pose_rows(self.current_pose(carrier)?.transform);
        (root.root_entity == carrier.owner_entity).then_some(rows)
    }

    fn pose_placed_carrier(&mut self, key: &str, carrier: &'a DesignComponentOccurrence) {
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
        self.current_poses.insert(&carrier.id);
        if let Some(next) = self.operation_current_poses.checked_add(1_usize) {
            self.operation_current_poses = next;
        }
    }

    fn place(
        &mut self,
        stream: &str,
        component: ComponentIdentity<'_>,
        occurrence_guid: &impl cadmpeg_f3d_native::records::mesh::OccurrenceIdentity,
        transform: impl Into<[[f64; 4]; 4]>,
    ) {
        let occurrence_id = self.occurrence_id(stream, occurrence_guid);
        if self.occurrences.contains_key(occurrence_id.as_str()) {
            return;
        }
        let Some(transform) = neutral_affine(transform) else {
            self.unplaced
                .entry(Unplaced::PoseOutOfRange)
                .or_default()
                .push(occurrence_id.as_str());
            return;
        };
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
                    self.derived.definitions.push(occurrence_id.as_str());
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
    }

    fn place_derived(
        &mut self,
        stream: &str,
        scope: &str,
        construction: &cadmpeg_f3d_native::records::feature::assembly_features::DesignDerivedInstanceConstruction,
    ) {
        use cadmpeg_f3d_native::records::feature::assembly_features::DesignDerivedInstancePlacement;

        if construction.component_mirror.is_none()
            && matches!(
                construction.context_placement,
                DesignDerivedInstancePlacement::Matrix { .. }
            )
        {
            self.derived.context_transforms.push(scope);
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
                    if !posed && !placements_agree(value, carrier_transform) {
                        self.derived.scope_placements.push(occurrence.as_str());
                    }
                    value
                }
                _ if neutral_affine(carrier_transform).is_some() => {
                    if unplaced_copy {
                        self.derived.unplaced_copies.push(occurrence.as_str());
                    } else if !posed {
                        self.derived.carrier_placements.push(occurrence.as_str());
                    }
                    carrier_transform
                }
                _ => {
                    self.derived
                        .unrepresentable_placements
                        .push(occurrence.as_str());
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
            );
            if unplaced_copy {
                if let Some((placed, _)) = self.occurrences.get_mut(occurrence.as_str()) {
                    placed.suppressed = Some(true);
                }
            }
        }
    }

    fn place_root_contained_carriers(&mut self) {
        let bodies_owned = match self.sources.bodies {
            None => Err(Unplaced::BodiesPending),
            Some(_) if !self.every_body_has_a_definition() => Err(Unplaced::BodyOutsideComponents),
            Some(_) => Ok(()),
        };
        for carrier in self.sources.occurrences {
            if self.rejected.contains(carrier.id.as_str())
                && self
                    .current_pose(carrier)
                    .is_none_or(|pose| neutral_affine(pose_rows(pose.transform)).is_none())
            {
                continue;
            }
            if self
                .stream_components(carrier)
                .is_some_and(|(_, components)| {
                    components
                        .stated_root()
                        .is_some_and(|root| root.root_entity != carrier.owner_entity)
                })
            {
                continue;
            }
            let occurrence_id = self.occurrence_id(
                cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
                &carrier.occurrence_guid,
            );
            if self.occurrences.contains_key(occurrence_id.as_str()) {
                self.pose_placed_carrier(occurrence_id.as_str(), carrier);
                continue;
            }
            let unplaced = if self
                .native_by_guid
                .get(&(
                    cadmpeg_f3d_native::ids::native_stream(&carrier.id)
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
                match self
                    .stream_components(carrier)
                    .and_then(|(_, components)| components.stated_root())
                {
                    None => Some(Unplaced::NoRootComponent),
                    Some(_) if self.carrier_definition(carrier).is_none() => {
                        Some(Unplaced::DefinitionUnbound)
                    }
                    Some(_) => bodies_owned.err(),
                }
            };
            if let Some(reason) = unplaced {
                self.unplaced.entry(reason).or_default().push(&carrier.id);
                self.rejected.insert(carrier.id.as_str());
                continue;
            }
            let current_pose = self.current_pose(carrier);
            let transform = match current_pose {
                Some(pose) => {
                    self.current_poses.insert(&carrier.id);
                    pose_rows(pose.transform)
                }
                None => carrier.pose().rows(),
            };
            self.place(
                cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
                ComponentIdentity::CarrierGuid(&carrier.component_guid),
                &carrier.occurrence_guid,
                transform,
            );
            if current_pose.is_some() {
                self.path_poses
                    .applied_instances
                    .insert(occurrence_id.as_str().to_owned());
            }
        }
    }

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
                    cadmpeg_f3d_native::ids::native_stream(&carrier.id) == Some(stream.as_str())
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

    fn expand_nested_carriers(&mut self) {
        let mut operation_placements = BTreeMap::new();
        for carrier in self.sources.occurrences {
            let nested = self
                .stream_components(carrier)
                .is_some_and(|(_, components)| {
                    components
                        .stated_root()
                        .is_some_and(|root| root.root_entity != carrier.owner_entity)
                });
            if nested {
                let id = self.occurrence_id(
                    cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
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
            let Some(root) = components.stated_root() else {
                continue;
            };
            let owners = cadmpeg_core::decode::unique_keys(
                components
                    .roots
                    .values()
                    .map(|definition| definition.root_entity),
            );
            let mut children = BTreeMap::<u64, Vec<&DesignComponentOccurrence>>::new();
            for carrier in self.sources.occurrences.iter().filter(|carrier| {
                cadmpeg_f3d_native::ids::native_stream(&carrier.id) == Some(stream.as_str())
            }) {
                let key = (
                    stream.clone(),
                    carrier.occurrence_guid.as_str().to_ascii_lowercase(),
                );
                let rejection = if self.native_by_guid.get(&key).copied().flatten().is_none() {
                    Some(Unplaced::RepeatedGuid)
                } else if !owners.contains(&carrier.owner_entity) {
                    Some(Unplaced::OwnerUnbound)
                } else {
                    None
                };
                if let Some(reason) = rejection {
                    if self.rejected.insert(carrier.id.as_str()) {
                        self.unplaced.entry(reason).or_default().push(&carrier.id);
                    }
                    self.occurrences.remove(
                        self.occurrence_id(
                            cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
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
            for definition in std::iter::once(root).chain(components.roots.values()) {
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
            for carrier in &cyclic {
                self.unplaced
                    .entry(Unplaced::OwnerCycle)
                    .or_default()
                    .push(carrier);
            }
            for carrier in children
                .values()
                .flatten()
                .filter(|carrier| cyclic.contains(carrier.id.as_str()))
            {
                self.occurrences.remove(
                    self.occurrence_id(
                        cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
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
                            self.unplaced
                                .entry(Unplaced::DefinitionUnbound)
                                .or_default()
                                .push(&carrier.id);
                        }
                        continue;
                    };
                    let native_id = self.occurrence_id(
                        cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
                        &carrier.occurrence_guid,
                    );
                    let nested = entity != root.root_entity;
                    if !nested && !self.occurrences.contains_key(native_id.as_str()) {
                        continue;
                    }
                    reached.insert(carrier.id.as_str());
                    let next_depth = if depth >= self.sources.limits.max_recursion_depth
                        || cadmpeg_core::decode::u64_from_index(self.occurrences.len())
                            >= self.sources.limits.max_entities
                    {
                        None
                    } else {
                        depth.checked_add(1_u64)
                    };
                    let Some(next_depth) = next_depth else {
                        limited.insert(target.root_entity);
                        self.unplaced
                            .entry(Unplaced::ExpansionLimit)
                            .or_default()
                            .push(&carrier.id);
                        continue;
                    };
                    let id = if nested {
                        cadmpeg_f3d_native::ids::nested_occurrence_id(&parent, &native_id)
                    } else {
                        native_id.clone()
                    };
                    if nested {
                        let placed = operation_placements
                            .get(carrier.id.as_str())
                            .copied()
                            .or_else(|| {
                                let rows = carrier.pose().rows();
                                Some((neutral_affine(rows)?, None))
                            });
                        let Some((transform, suppressed)) = placed else {
                            self.unplaced
                                .entry(Unplaced::PoseOutOfRange)
                                .or_default()
                                .push(&carrier.id);
                            continue;
                        };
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
                    stack.push((id, target.root_entity, next_depth));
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
                    cadmpeg_f3d_native::ids::native_stream(&carrier.id).unwrap_or_default(),
                    &carrier.occurrence_guid,
                );
                self.occurrences.remove(native_id.as_str());
                if !reached.contains(carrier.id.as_str())
                    && !cyclic.contains(carrier.id.as_str())
                    && !limited.contains(&carrier.owner_entity)
                {
                    self.unplaced
                        .entry(Unplaced::OwnerUninstanced)
                        .or_default()
                        .push(&carrier.id);
                }
            }
        }
    }

    fn world_of(&self, key: &str) -> Option<cadmpeg_ir::transform::Transform> {
        world_in(&self.occurrences, &self.parents, key)
    }

    fn apply_path_poses(&mut self) {
        self.path_poses.path_streams = self
            .sources
            .paths
            .iter()
            .filter_map(|path| cadmpeg_f3d_native::ids::native_stream(&path.id))
            .map(str::to_owned)
            .collect();
        if self.sources.paths.is_empty() {
            return;
        }
        let mut carriers = BTreeMap::<(&str, u64), &DesignComponentOccurrence>::new();
        for carrier in self.sources.occurrences {
            if let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&carrier.id) {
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
                }
                parent = self.parents.get(above_key.as_str());
            }
            instances.push(PathInstance {
                key: key.clone(),
                stream: stream.to_owned(),
                record: u64::from(carrier.record_index),
                ancestors,
            });
        }
        let mut resolved = BTreeMap::<usize, Vec<&DesignComponentPath>>::new();
        let mut ambiguous = Vec::<(&DesignComponentPath, Vec<usize>)>::new();
        let mut superseded_only = BTreeMap::<usize, paths::Supersession>::new();
        for path in self.sources.paths {
            use cadmpeg_f3d_native::records::component_path::DesignComponentPathElementKind as Kind;
            let stream = cadmpeg_f3d_native::ids::native_stream(&path.id).unwrap_or_default();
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
                self.path_poses.unresolved.push(&path.id);
                self.path_poses.blocked_streams.insert(stream.to_owned());
                continue;
            };
            if let Some(carrier) = carriers.get(&(stream, *target)) {
                self.path_poses.path_targets.insert(carrier.id.clone());
            }
            let root_contained = carriers.get(&(stream, *target)).is_some_and(|carrier| {
                self.stream_components(carrier)
                    .and_then(|(_, stream_components)| stream_components.stated_root())
                    .is_some_and(|root| root.root_entity == carrier.owner_entity)
            });
            let unresolved_chains = self
                .chain_findings
                .unresolved_chains
                .contains(&(stream, path.carrier_record_index));
            if root_contained
                && carriers
                    .get(&(stream, *target))
                    .is_some_and(|carrier| self.current_pose(carrier).is_some())
                && instances
                    .iter()
                    .any(|instance| instance.stream == stream && instance.record == *target)
            {
                if unresolved_chains {
                    self.path_poses.unresolved_chains.push(&path.id);
                }
                continue;
            }
            let named = occurrences
                .iter()
                .copied()
                .filter(|record| record != target)
                .collect::<BTreeSet<_>>();
            let closing = self
                .sources
                .components
                .get(stream)
                .and_then(|components| paths::occurrence_chain(path, components))
                .filter(|chain| {
                    instances.iter().any(|instance| {
                        instance.stream == stream
                            && instance.record == *target
                            && instance.closes(chain)
                    })
                });
            let matching = instances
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
            let superseded = self
                .chain_findings
                .superseded
                .get(&(stream, path.carrier_record_index))
                .copied();
            if !matching.is_empty() {
                if unresolved_chains {
                    self.path_poses.unresolved_chains.push(&path.id);
                }
                if let Some(supersession) = superseded {
                    self.path_poses
                        .superseded
                        .entry(supersession)
                        .or_default()
                        .push(&path.id);
                    for ordinal in matching {
                        superseded_only
                            .entry(ordinal)
                            .and_modify(|found| *found = supersession.max(*found))
                            .or_insert(supersession);
                    }
                    continue;
                }
            }
            match matching.as_slice() {
                [] => {
                    self.path_poses.unresolved.push(&path.id);
                    self.path_poses.blocked_streams.insert(stream.to_owned());
                }
                [ordinal] => resolved.entry(*ordinal).or_default().push(path),
                _ => ambiguous.push((path, matching)),
            }
        }
        let claimed = resolved.keys().copied().collect::<BTreeSet<_>>();
        for (ordinal, supersession) in superseded_only {
            if !claimed.contains(&ordinal)
                && !ambiguous
                    .iter()
                    .any(|(_, candidates)| candidates.contains(&ordinal))
            {
                self.path_poses
                    .superseded_instances
                    .insert(instances[ordinal].key.clone(), supersession);
            }
        }
        let rows_of = |path: &DesignComponentPath| pose_rows(path.transform);
        let mut jobs = Vec::new();
        for (ordinal, paths) in resolved {
            let first = rows_of(paths[0]);
            let pose = cadmpeg_ir::transform::Transform::from_matrix(first);
            let agree = paths.iter().all(|path| {
                cadmpeg_ir::transform::Transform::from_matrix(rows_of(path))
                    .zip(pose)
                    .is_some_and(|(left, right)| {
                        left.agrees_with(right, EPS_PATH_POSE_AGREE, EPS_PATH_POSE_AGREE)
                    })
            });
            if agree {
                jobs.push((
                    instances[ordinal].ancestors.len(),
                    JobOrder::Single(ordinal),
                    PathJob::Single(ordinal, first, paths),
                ));
            } else {
                self.path_poses.disagreeing.push(&instances[ordinal].key);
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
            let depth = carriers
                .iter()
                .flat_map(|(_, candidates)| candidates)
                .map(|ordinal| instances[*ordinal].ancestors.len())
                .max()
                .unwrap_or_default();
            jobs.push((
                depth,
                JobOrder::Group(std::cmp::Reverse(index)),
                PathJob::Group(index),
            ));
        }
        let groups = groups.into_values().collect::<Vec<_>>();
        jobs.sort_by_key(|(depth, order, _)| (*depth, *order));
        for (_, _, job) in jobs {
            match job {
                PathJob::Single(ordinal, rows, paths) => {
                    let key = instances[ordinal].key.as_str();
                    if let Some(local) = self.path_local_pose(key, rows) {
                        self.set_path_pose(key, local);
                    } else {
                        for path in paths {
                            self.path_poses.unresolved.push(&path.id);
                        }
                        self.path_poses
                            .blocked_streams
                            .insert(instances[ordinal].stream.clone());
                    }
                }
                PathJob::Group(index) => {
                    self.infer_path_group(&instances, &groups[index], &claimed, &rows_of);
                }
            }
        }
    }

    /// `inverse(parent world) * pose` for the occurrence `key`, in
    /// millimetres, with the parent's corrections already applied.
    fn path_local_pose(
        &self,
        key: &str,
        rows: [[f64; 4]; 4],
    ) -> Option<cadmpeg_ir::transform::Transform> {
        if !self.occurrences.contains_key(key) {
            return None;
        }
        let parent_world = match self.parents.get(key) {
            None => cadmpeg_ir::transform::Transform::identity(),
            Some(parent) => self.world_of(parent.as_str())?,
        };
        crate::tree::pose_below(parent_world, neutral_affine(rows)?).ok()
    }

    fn set_path_pose(&mut self, key: &str, local: cadmpeg_ir::transform::Transform) {
        let Some((occurrence, carrier)) = self.occurrences.get_mut(key) else {
            return;
        };
        let stored = occurrence.transform.unwrap_or_default();
        if !local.agrees_with(stored, EPS_PATH_POSE_SHIFT_MM, EPS_PATH_POSE_LINEAR) {
            let local_t = local.translation().get();
            let stored_t = stored.translation().get();
            let shift = cadmpeg_ir::math::Vector3::new(
                local_t.x - stored_t.x,
                local_t.y - stored_t.y,
                local_t.z - stored_t.z,
            )
            .norm();
            self.path_poses.changed.push(key);
            self.path_poses.largest_shift_mm = self.path_poses.largest_shift_mm.max(shift);
        }
        if let Some(carrier) = carrier {
            self.path_poses.applied_carriers.insert(carrier.id.clone());
        }
        self.path_poses.applied_instances.insert(key.to_owned());
        occurrence.transform = Some(local);
    }

    fn infer_path_group(
        &mut self,
        instances: &[PathInstance],
        carriers: &[(&DesignComponentPath, Vec<usize>)],
        claimed: &BTreeSet<usize>,
        rows_of: &dyn Fn(&DesignComponentPath) -> [[f64; 4]; 4],
    ) {
        let mut options = Vec::new();
        for (path, candidates) in carriers {
            let mut row = Vec::new();
            for ordinal in candidates {
                if claimed.contains(ordinal) {
                    continue;
                }
                let key = instances[*ordinal].key.as_str();
                if let Some(local) = self.path_local_pose(key, rows_of(path)) {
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
                    self.path_poses
                        .blocked_streams
                        .insert(instances[ordinal].stream.clone());
                    let key = instances[ordinal].key.as_str();
                    if let Some(local) = self.path_local_pose(key, rows_of(carriers[carrier].0)) {
                        self.set_path_pose(key, local);
                    }
                }
                for (path, _) in carriers {
                    self.path_poses.inferred_carriers.push(&path.id);
                }
                if let Some(next) = self
                    .path_poses
                    .inferred_instances
                    .checked_add(assignment.len())
                {
                    self.path_poses.inferred_instances = next;
                }
                if let Some(next) = self.path_poses.inferred_groups.checked_add(1_usize) {
                    self.path_poses.inferred_groups = next;
                }
            }
            _ => {
                for (path, candidates) in carriers {
                    self.path_poses.unresolved.push(&path.id);
                    for &ordinal in candidates {
                        self.path_poses
                            .blocked_streams
                            .insert(instances[ordinal].stream.clone());
                    }
                }
            }
        }
    }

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

    fn pathless_stream(&self, carrier: &DesignComponentOccurrence) -> bool {
        self.stream_components(carrier)
            .is_some_and(|(stream, components)| {
                components.stored_paths == 0
                    && components.unadmitted_paths == 0
                    && !self.path_poses.path_streams.contains(stream)
            })
    }

    fn reject_unproven_object_poses(&mut self) {
        let unnamed = |key: &String, carrier: &DesignComponentOccurrence| {
            carrier.needs_object_pose_proof()
                && carrier.transform().is_some()
                && !self.path_poses.applied_instances.contains(key)
                && !self.path_poses.superseded_instances.contains_key(key)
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
            .map(|(key, _)| key.as_str())
            .collect();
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
        self.path_poses.object_prelude_placements = carrier_ids(&with_paths);
        self.path_poses.pathless_prelude_placements = carrier_ids(&pathless);
        self.path_poses.ordinal_prefix_one_placements = self
            .occurrences
            .iter()
            .filter(|(key, (_, carrier))| {
                !rejected.contains(key.as_str())
                    && carrier
                        .is_some_and(DesignComponentOccurrence::has_one_byte_ordinal_prefix_one)
            })
            .map(|(key, _)| key.as_str())
            .collect();
        for key in rejected {
            if let Some((_, carrier)) = self.occurrences.remove(&key) {
                if let Some(carrier) = carrier {
                    self.rejected.insert(carrier.id.as_str());
                }
                self.unplaced
                    .entry(Unplaced::ObjectPoseUnresolved)
                    .or_default()
                    .push(&key);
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
        let mut roster_owners = NamedRecords::default();
        let mut undefined_roster_owners = NamedRecords::default();
        for binding in self.sources.body_bindings {
            let Some(body) = binding.body.as_ref() else {
                continue;
            };
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(binding.id()) else {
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
                    || cadmpeg_f3d_native::ids::neutral_component_record_id(stream, record),
                    |root| crate::record_ids::neutral_component_id(&root.context_uuid),
                );
                let implicit = root.is_some() && !self.definitions.contains_key(id.as_str());
                !implicit && !held.contains(&(id.as_str(), body))
            });
            if undefined {
                undefined_roster_owners.push(binding.id());
            } else if through_roster.is_some() {
                roster_owners.push(binding.id());
            }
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
            .map(|(occurrence, _)| occurrence.id.as_str())
            .collect::<NamedRecords>();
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
            .filter(|carrier| {
                paths::current_pose(carrier, &self.chain_findings.superseded).is_some()
                    && !self.current_poses.contains(carrier.id.as_str())
                    && !self.path_poses.applied_carriers.contains(&carrier.id)
            })
            .map(|carrier| carrier.id.as_str())
            .collect::<NamedRecords>();
        let fallback_owners = self
            .sources
            .body_bindings
            .iter()
            .filter(|binding| {
                binding.body.is_some()
                    && binding.component_owner.is_none()
                    && !binding.component_owner_unresolved
                    && self.sources.components.contains_key(
                        cadmpeg_f3d_native::ids::native_stream(binding.id()).unwrap_or_default(),
                    )
            })
            .map(|binding| binding.id().as_str())
            .collect::<NamedRecords>();
        let unresolved_owners = self
            .sources
            .body_bindings
            .iter()
            .filter(|binding| binding.body.is_some() && binding.component_owner_unresolved)
            .map(|binding| binding.id().as_str())
            .collect::<NamedRecords>();
        let mut losses: Vec<LossNote> = self
            .unplaced
            .into_iter()
            .map(|(reason, carriers)| {
                match reason {
                    Unplaced::OwnerUnbound => F3dLossCode::LocalOccurrenceOwnerUnbound,
                    Unplaced::OwnerCycle => F3dLossCode::LocalOccurrenceOwnerCycle,
                    Unplaced::ExpansionLimit => F3dLossCode::LocalOccurrenceExpansionLimit,
                    _ => F3dLossCode::LocalOccurrenceUnplaced,
                }
                .note_records(
                    &carriers,
                    &if reason == Unplaced::ExpansionLimit {
                        format!(
                            "local instance subtree(s) are not expanded: {}.",
                            reason.reason()
                        )
                    } else {
                        format!(
                            "local component occurrence(s) are not placed: {}.",
                            reason.reason()
                        )
                    },
                )
            })
            .collect();
        if !self.chain_findings.kept.is_empty() {
            let carriers = self
                .chain_findings
                .kept
                .iter()
                .map(|(stream, record)| format!("{record} of {stream}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "component-path carriers whose occurrence chain passes a fixed local component-occurrence frame with a source reference and leaves its containers are assumed not to be superseded: {carriers}"
            )));
        }
        if !self.current_poses.is_empty() {
            let operations = match self.operation_current_poses {
                0 => String::new(),
                count => format!(
                    ", and the placements that component operations state for {count} of them stay in the native scopes"
                ),
            };
            losses.push(F3dLossCode::LocalOccurrenceCurrentPose.note_records(
                &self.current_poses.iter().copied().collect(),
                &format!(
                    "local occurrence(s) in the root component take their current pose from a component-path carrier; their stored placements stay in the native frames{operations}."
                ),
            ));
        }
        if !self.path_poses.changed.is_empty() {
            losses.push(F3dLossCode::LocalOccurrencePathPose.note_records(
                &self.path_poses.changed,
                &format!(
                    "local occurrence(s) take the world pose of their component-path carrier in place of their stored placement; the largest translation change is {:.3} mm.",
                    self.path_poses.largest_shift_mm,
                ),
            ));
        }
        if !self.path_poses.inferred_carriers.is_empty() {
            losses.push(F3dLossCode::LocalOccurrencePathPoseInferred.note_records(
                &self.path_poses.inferred_carriers,
                &format!(
                    "component-path carrier(s) name several expanded local occurrences; {} occurrence(s) in {} target(s) take them by the one assignment to distinct occurrences that gives every definition-local pose the same value.",
                    self.path_poses.inferred_instances,
                    self.path_poses.inferred_groups,
                ),
            ));
        }
        if !self.path_poses.marked_prelude_placements.is_empty() {
            losses.push(F3dLossCode::LocalOccurrenceMarkedPreludeAssumed.note_records(
                &self.path_poses.marked_prelude_placements,
                "local occurrence(s) are placed from the closing matrix of an object-prelude carrier with a source marker and no component-path proof; the reference frame of that matrix is assumed to be the component frame.",
            ));
        }
        if !self.path_poses.object_prelude_placements.is_empty() {
            losses.push(F3dLossCode::LocalOccurrenceObjectPreludeAssumed.note_records(
                &self.path_poses.object_prelude_placements,
                "local occurrence(s) are placed from the closing matrix of an object-prelude carrier that no component-path carrier names as its target; every component-path carrier of its Design stream names an expanded occurrence, and the reference frame of the closing matrix is assumed to be the component frame.",
            ));
        }
        if !self.path_poses.pathless_prelude_placements.is_empty() {
            losses.push(F3dLossCode::LocalOccurrencePathlessPreludeAssumed.note_records(
                &self.path_poses.pathless_prelude_placements,
                "local occurrence(s) are placed from the closing matrix of an object-prelude carrier in a Design stream that stores no component-path record; the closing matrix is assumed to be the current local placement in the component frame (DR-530).",
            ));
        }
        if !self.path_poses.ordinal_prefix_one_placements.is_empty() {
            losses.push(F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed.note_records(
                &self.path_poses.ordinal_prefix_one_placements,
                "local occurrence(s) come from a carrier whose one-byte ordinal prefix is 1; the carrier is placed by the rules of the zero prefix, and the meaning of the value 1 is not known.",
            ));
        }
        if !self.path_poses.unresolved.is_empty() {
            losses.push(F3dLossCode::LocalOccurrencePathPoseUnresolved.note_records(
                &self.path_poses.unresolved,
                "component-path carrier(s) name no unique expanded local occurrence, or their pose gives no finite placement; they are not applied.",
            ));
        }
        for (supersession, carriers) in &self.path_poses.superseded {
            let instances = self
                .path_poses
                .superseded_instances
                .values()
                .filter(|found| *found == supersession)
                .count();
            losses.push(F3dLossCode::LocalOccurrencePathPoseSuperseded.note_records(
                carriers,
                &match supersession {
                    paths::Supersession::OccurrenceMoved => format!(
                        "component-path carrier(s) state by occurrence numbers a chain from before the move of their occurrence into another component; their poses are older than the present container and stay native; {instances} occurrence(s) that no other carrier names take the placement in their present container."
                    ),
                    paths::Supersession::Assumed => format!(
                        "component-path carrier(s) store an occurrence chain that the component structure does not contain; their poses are assumed to be older than the present container of the occurrence and stay native; {instances} occurrence(s) that no other carrier names take the placement in their present container (DR-1244)."
                    ),
                },
            ));
        }
        if !self.path_poses.unresolved_chains.is_empty() {
            losses.push(F3dLossCode::LocalOccurrencePathChainUnresolved.note_records(
                &self.path_poses.unresolved_chains,
                "component-path carrier(s) close with references or occurrence numbers that give no chain of local occurrences to their target; their elements select the occurrence, and the chain is assumed not to be superseded (DR-1244).",
            ));
        }
        if !self.path_poses.disagreeing.is_empty() {
            losses.push(F3dLossCode::LocalOccurrencePathPoseDisagrees.note_records(
                &self.path_poses.disagreeing,
                "local occurrence(s) are named by component-path carriers with different poses; they keep their stored placement.",
            ));
        }
        if !unresolved_owners.is_empty() {
            losses.push(F3dLossCode::ComponentBodyOwnerUnresolved.note_records(
                &unresolved_owners,
                "solved body binding(s) have no unique admitted Body-container component owner.",
            ));
        }
        if !undefined_roster_owners.is_empty() {
            losses.push(F3dLossCode::ComponentBodyOwnerUnresolved.note_records(
                &undefined_roster_owners,
                "solved body binding(s) keep their stored frames because no product definition of the component definition that the owner roster names holds the body (DR-114).",
            ));
        }
        if !roster_owners.is_empty() {
            losses.push(F3dLossCode::ComponentBodyOwnerRosterAssumed.note_records(
                &roster_owners,
                "solved body binding(s) are in a Body container whose owner is not a component definition; the component definition of the roster that lists that owner is assumed to own them, and each occurrence of it places them (DR-114).",
            ));
        }
        if !stored_frame_occurrences.is_empty() {
            losses.push(F3dLossCode::StoredFrameOccurrence.note_records(
                &stored_frame_occurrences,
                "component definition(s) own bodies but have no placed occurrence; each is placed once below the document root with the identity transform, so its bodies keep their stored frames.",
            ));
        }
        if !instance_names.is_empty() {
            losses.push(F3dLossCode::LocalOccurrenceInstanceNameAssumed.note_records(
                &instance_names,
                "local occurrence(s) take the instance name of their carrier frame as their occurrence name; the role of that name is assumed (DR-1100).",
            ));
        }
        if !agreed_bodies.is_empty() {
            losses.push(F3dLossCode::ComponentBodyOwnerPlacementAgreed.note_records(
                &agreed_bodies.iter().map(BodyId::as_str).collect(),
                "body(ies) without Body-container membership have several candidate owners, and every candidate places them at the stored frame; the owner is unproven and the bodies stay in their entity-cluster component at that placement.",
            ));
        }
        if !fallback_owners.is_empty() {
            losses.push(F3dLossCode::ComponentBodyOwnerFallback.note_records(
                &fallback_owners,
                "solved body binding(s) keep their stored frames because their Body-container component ownership is unadmitted.",
            ));
        }
        if !native_poses.is_empty() {
            losses.push(F3dLossCode::LocalOccurrenceCurrentPoseNative.note_records(
                &native_poses,
                "local occurrence(s) keep their stored placement; the pose of their component-path carrier stays native.",
            ));
        }
        for (records, code, message) in [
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
            if !records.is_empty() {
                losses.push(code.note_records(&records, &format!("{message}.")));
            }
        }
        Ok(LocalComponentProjection {
            definitions: self.definitions.into_values().collect(),
            occurrences,
            placements,
            losses,
        })
    }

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
        let id = cadmpeg_f3d_native::ids::neutral_component_record_id(stream, record);
        if !self.definitions.contains_key(id.as_str()) {
            let mut bodies = self
                .sources
                .body_bindings
                .iter()
                .filter(|binding| {
                    cadmpeg_f3d_native::ids::native_stream(binding.id()) == Some(stream)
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
                cadmpeg_f3d_native::ids::native_stream(binding.id()) == Some(stream)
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
            let Some(components) = cadmpeg_f3d_native::ids::native_stream(binding.id())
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Placement {
    Definition(u64),
    Record(u64),
    Group,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HistoryPairOwner {
    pub(crate) peers: BTreeSet<BodyId>,
    pub(crate) definition: Option<ProductDefinitionId>,
    pub(crate) container_owner: Option<ProductDefinitionId>,
    pub(crate) root_component: Option<ProductDefinitionId>,
}

fn document_root_component(
    components: &BTreeMap<String, StreamComponents>,
) -> Option<ProductDefinitionId> {
    let mut streams = components
        .values()
        .filter(|components| !components.roots.is_empty());
    let stream = streams.next().filter(|_| streams.next().is_none())?;
    let root = stream.root()?;
    Some(crate::record_ids::neutral_component_id(&root.context_uuid))
}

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
        let stream = cadmpeg_f3d_native::ids::native_stream(binding.id())?;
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
    let root_component = document_root_component(components);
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
                    root_component: root_component.clone(),
                },
            ))
        })
        .collect()
}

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
    let root_component = document_root_component(components);
    let single_document_root = document_root
        .as_ref()
        .is_some_and(|root| defined.is_empty() || (defined.len() == 1 && defined.contains(root)));
    for binding in bindings.iter().filter(|binding| binding.history_only) {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(binding.id()) else {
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
                        let named_root = stream_components.root_component.is_some()
                            && root_component.as_ref() == Some(&id);
                        if defined.contains(&id) || named_root {
                            Some(id)
                        } else if single_document_root && stream_components.root() == Some(root) {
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
    let mut unread = 0_usize;
    let (mut unassigned, mut unplaced) = (Vec::new(), Vec::new());
    for (scope, stream) in components {
        if let Some(next) = unread.checked_add(stream.unread_properties) {
            unread = next;
        }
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
            if let Some((file, position)) = file.as_ref().and_then(|file| {
                model
                    .product_definitions
                    .iter()
                    .rposition(|definition| definition.id == *file)
                    .map(|position| (file, position))
            }) {
                definition_at.entry(file.clone()).or_insert(position);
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

fn state_text(field: &mut Option<String>, value: Option<&String>) -> bool {
    value.is_none_or(|value| field.get_or_insert_with(|| value.clone()) == value)
}

fn component_definition(id: ProductDefinitionId, bodies: Vec<BodyId>) -> ProductDefinition {
    let mut definition = ProductDefinition::new(id, Storage::Embedded);
    definition.bodies = bodies;
    definition
}

#[derive(Debug, Default)]
pub(crate) struct ComponentInserts {
    occurrences: BTreeMap<String, OccurrenceId>,
    unresolved: Vec<UnresolvedComponentInsert>,
    unplaced: NamedRecords,
    moved: NamedRecords,
    unordered: NamedRecords,
    ambiguous: Vec<(String, Vec<String>)>,
    assumed_containers: NamedRecords,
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
    pub(crate) fn decide(
        scopes: &[DesignParameterScope],
        timelines: &[DesignFeatureTimeline],
        references: &[cadmpeg_f3d_native::records::xref::XrefReference],
    ) -> Self {
        let mut inserts = Self::default();
        if scopes.iter().all(|scope| {
            scope.component_insert_construction().is_none()
                && scope.component_insert_placement().is_none()
        }) {
            return inserts;
        }
        let authored = crate::design::features::ordinals(scopes, timelines);
        for scope in scopes {
            let construction = scope.component_insert_construction();
            let partial = scope.component_insert_placement();
            let Some(placement) = construction
                .map(DesignComponentInsertConstruction::transform)
                .or_else(|| partial.map(DesignComponentInsertPlacement::transform))
            else {
                continue;
            };
            let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
                .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
            let reference = match crate::xref::component_insert_scope_reference(references, scope) {
                crate::xref::InsertReferenceMatch::One(reference) => Some(reference),
                crate::xref::InsertReferenceMatch::None => None,
                crate::xref::InsertReferenceMatch::Ambiguous(candidates) => {
                    inserts.ambiguous.push((
                        scope.id.clone(),
                        candidates
                            .into_iter()
                            .map(|candidate| candidate.id.clone())
                            .collect(),
                    ));
                    continue;
                }
            };
            if authored
                .unread_streams
                .iter()
                .any(|(unread, _)| *unread == stream)
            {
                if reference.is_none() {
                    inserts.unordered.push(&scope.id);
                }
                continue;
            }
            if !authored
                .positions
                .contains_key(&(stream, scope.record_index))
            {
                continue;
            }
            if let Some(reference) = reference {
                inserts.occurrences.insert(
                    scope.id.clone(),
                    cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(
                        reference.ordinal,
                        reference.occurrence_ordinal,
                    ),
                );
                continue;
            }
            let Some(transform) = neutral_affine(*placement) else {
                inserts.unplaced.push(&scope.id);
                continue;
            };
            let id = crate::record_ids::neutral_component_insert_occurrence_id(scope);
            if let Some(construction) = construction {
                inserts.occurrences.insert(scope.id.clone(), id.clone());
                if construction
                    .placement
                    .as_ref()
                    .is_some_and(|placement| placement.carrier_offset.is_none())
                {
                    inserts.moved.push(&scope.id);
                }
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
                inserts.assumed_containers.push(&scope.id);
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

    pub(crate) fn bind_external_paths(
        &mut self,
        references: &[cadmpeg_f3d_native::records::xref::XrefReference],
        projected: &[Occurrence],
    ) {
        self.occurrences.retain(|scope, id| {
            let stream = cadmpeg_f3d_native::ids::native_stream(scope)
                .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
            let Some(reference) = references.iter().find(|reference| {
                reference
                    .placement_source
                    .as_ref()
                    .is_some_and(|source| source.stream == stream)
                    && *id
                        == cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(
                            reference.ordinal,
                            reference.occurrence_ordinal,
                        )
            }) else {
                return true;
            };
            let Some(occurrence) = crate::xref::unique_occurrence(reference, projected) else {
                return false;
            };
            *id = occurrence.id.clone();
            true
        });
    }

    pub(crate) fn occurrence(&self, scope: &str) -> Option<&OccurrenceId> {
        self.occurrences.get(scope)
    }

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
                Storage::External(cadmpeg_ir::ExternalDocument::default()),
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
        if !self.assumed_containers.is_empty() {
            losses.push(F3dLossCode::ComponentInsertContainerAssumed.note_records(
                &self.assumed_containers,
                "Component Insert occurrence(s) use their decoded scope placement in the document root with an unresolved prototype; the container frame is assumed (DR-491).",
            ));
        }
        if !self.unplaced.is_empty() {
            losses.push(F3dLossCode::ComponentInsertUnplaced.note_records(
                &self.unplaced,
                "unresolved Component Insert occurrence(s) were not projected: the placement has no finite millimetre transform.",
            ));
        }
        if !self.moved.is_empty() {
            losses.push(F3dLossCode::ComponentInsertCurrentPoseAssumed.note_records(
                &self.moved,
                "unresolved Component Insert occurrence(s) stand at the insertion frame of their scope: their carrier does not repeat that matrix, so the current placement can be another one.",
            ));
        }
        if !self.unordered.is_empty() {
            losses.push(F3dLossCode::ComponentInsertOrderUnknown.note_records(
                &self.unordered,
                "unresolved Component Insert occurrence(s) were not projected: no authored timeline order tells top-level inserts from internal operands.",
            ));
        }
        for (scope, candidates) in &self.ambiguous {
            losses.push(F3dLossCode::FeatureComponentInsertAmbiguous.note(format!(
                "component insert {scope} matches multiple xref references ({}): no unresolved occurrence was added",
                candidates.join(", ")
            )));
        }
        losses
    }
}

/// The millimetre transform of a stored motion, which no other pose follows.
pub(crate) fn neutral_motion(
    transform: impl Into<[[f64; 4]; 4]>,
) -> Option<cadmpeg_ir::transform::Transform> {
    cadmpeg_ir::transform::Transform::from_matrix(transform.into())?
        .scaled_translation(PositiveReal::new(LEN_TO_MM)?)
}

/// The millimetre pose of a stored placement in a chain of placements.
pub(crate) fn neutral_affine(
    transform: impl Into<[[f64; 4]; 4]>,
) -> Option<cadmpeg_ir::transform::Transform> {
    let rows = transform.into();
    is_chainable(&rows).then(|| neutral_motion(rows))?
}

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
    mod suppressed_items;

    use crate::design::test_support::identity_matrix;
    use crate::loss::F3dLossCode;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_f3d_native::records::feature::{
        assembly_features::{
            DesignComponentOccurrence, DesignCopyPasteComponentOperation,
            DesignDerivedInstanceConstruction,
        },
        scope::DesignParameterScope,
    };
    use cadmpeg_ir::native::native_record_id;

    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};

    use crate::design::decode::components::{ComponentDefinition, StreamComponents};
    use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
    use cadmpeg_f3d_native::records::feature::assembly_features::{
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

    fn guid(text: &str) -> cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText {
        text.to_owned().try_into().expect("GUID")
    }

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
                cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID,
            ),
            (
                component,
                cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID,
            ),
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
            "component_owner": cadmpeg_f3d_native::records::body_ownership::membership(&ownership_layout(entity_suffix, if entity_suffix < DOCUMENT_ROOT { 159 } else { 276 })).unwrap().proof(900, 0, 0).unwrap(),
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
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "339".to_owned(),
            )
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
        let mut matrix = crate::xref::IDENTITY_ROWS;
        matrix[0][3] = 2.0;
        crate::xref::XrefTable {
            references: vec![cadmpeg_f3d_native::records::xref::XrefReference {
                id: "f3d:xref:reference#0".to_owned(),
                ordinal: 0,
                occurrence_ordinal: 0,
                placement_source: Some(cadmpeg_f3d_native::records::xref::XrefPlacementSource {
                    frame_bytes: Vec::new().into(),
                    occurrence_guid: None,
                    stream: STREAM.to_owned(),
                    carrier_record_index: 500,
                    owner: Some(cadmpeg_f3d_native::records::xref::XrefLocalOwner {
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
        let mut first = crate::xref::IDENTITY_ROWS;
        first[0] = [0.0, -1.0, 0.0, 3.0];
        first[1] = [1.0, 0.0, 0.0, 4.0];
        let mut second = crate::xref::IDENTITY_ROWS;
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
                    at_current_pose: projection.at_current_pose.clone(),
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
            let external = cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(0, 0);
            let component = crate::record_ids::neutral_component_id(&guid(COMPONENT_CONTEXT));
            assert_eq!(crate::tree::listed(&stated, &component), [&external]);
            let poses = crate::tree::world_poses(&stated);
            for (index, carrier) in carriers[..count].iter().enumerate() {
                let parent =
                    crate::record_ids::neutral_component_occurrence_id(&carrier.occurrence_guid);
                let instance = cadmpeg_f3d_native::ids::nested_xref_occurrence_id(&parent, 0, 0);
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
        let mut moved = crate::xref::IDENTITY_ROWS;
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
            let mut matrix = crate::xref::IDENTITY_ROWS;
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
        for placement in 0..4_u32 {
            let id = cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(0, placement);
            let row = stated.occurrences.iter().find(|o| o.id == id).unwrap();
            let shift = 10.0 * (2.0 + f64::from(placement));
            assert!((row.transform.unwrap().rows()[0][3] - shift).abs() < 1e-9);
            let world = poses
                [&cadmpeg_f3d_native::ids::nested_xref_occurrence_id(&parent, 0, placement)]
                .rows();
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
                        Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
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
            cadmpeg_f3d_native::records::body_ownership::membership(&ownership_layout(900, 159))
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
        let mut transform = crate::xref::IDENTITY_ROWS;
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
    fn root_contained_carriers_are_placed_in_the_root_occurrence_at_their_transform() {
        const FIRST: &str = "9d257e32-3a1f-45da-bbec-cfc658b575dc";
        const SECOND: &str = "d8ea5386-bc3f-4eb1-93af-09024e6db29a";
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
            placed(1, crate::xref::IDENTITY_ROWS),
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
                placed(2, crate::xref::IDENTITY_ROWS),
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
    fn a_cycle_through_the_root_is_cut_at_the_record_that_leads_back() {
        let identity = DesignComponentOccurrencePlacement::Base;
        let placed = carrier(
            100,
            "00000000-0000-4000-8000-000000000001",
            identity,
            DOCUMENT_ROOT,
        );
        let mut back = carrier(
            200,
            "00000000-0000-4000-8000-000000000002",
            identity,
            COMPONENT_ROOT,
        );
        back.component_record_index = 276;
        let carriers = [placed, back];
        let projection = project_carriers(
            &carriers,
            &two_component_stream(Some(276)),
            &[COMPONENT_BODY, ROOT_BODY],
        );
        let [loss] = projection.losses.as_slice() else {
            panic!("one cycle loss: {:?}", projection.losses);
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::LocalOccurrenceOwnerCycle.kind()
        );
        let [placed, back] = carriers
            .map(|carrier| {
                crate::record_ids::neutral_component_occurrence_id(&carrier.occurrence_guid)
            })
            .map(|id| projection.occurrences.iter().any(|item| item.id == id));
        assert!(placed && !back);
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
        let mut translated = crate::xref::IDENTITY_ROWS;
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
        let (mut carriers, components) = nested_fixture();
        let pose = |x: f64| {
            let mut rows = crate::xref::IDENTITY_ROWS;
            rows[0][3] = x;
            Some(cadmpeg_f3d_native::records::xref::XrefCurrentPose {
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
        let child = cadmpeg_f3d_native::ids::nested_occurrence_id(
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
                let id = cadmpeg_f3d_native::ids::nested_occurrence_id(&parent_id, &own);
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
        let mut transform = crate::xref::IDENTITY_ROWS;
        transform[0][3] = 2.0;
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#600"),
            cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DerivedInstance,
            600,
        )
        .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::DerivedInstance(
            slot,
        ) = scope.payload_mut()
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
            [&cadmpeg_f3d_native::ids::nested_occurrence_id(&parent, &own)]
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
    fn equal_component_guids_share_one_definition_across_carrier_references() {
        const COMPONENT: &str = "11111111-2222-4333-8444-555555555555";
        const SOURCE: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        const COPY: &str = "aaaaaaaa-bbbb-4ccc-8ddd-ffffffffffff";
        let occurrence = |record_index: u32, component_record_index: u64, occurrence_guid: &str| {
            DesignComponentOccurrence::try_new(
                cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                    id: format!(
                        "f3d:Design/BulkStream.dat:design-component-occurrence#{record_index}"
                    ),
                    class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                        "256".to_owned(),
                    )
                    .unwrap(),
                    record_index,
                    byte_offset: u64::from(record_index),
                    component_record_index,
                    component_guid: COMPONENT.to_owned().try_into().expect("GUID"),
                    occurrence_guid: occurrence_guid.to_owned().try_into().expect("GUID"),
                    placement: cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                    owner_entity: 0,
                },
            )
            .unwrap()
        };
        let native_occurrences = [occurrence(100, 700, SOURCE), occurrence(101, 701, COPY)];
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::CopyPaste,
            10,
        )
        .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::CopyPaste(slot) =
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
                source_transform_offset: Some(0),
                copied_transform: identity_matrix().try_into().unwrap(),
                copied_transform_offset: Some(0),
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
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#385",
            cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::DerivedInstance,
            385,
        )
        .unwrap();
        let native_occurrence = DesignComponentOccurrence::try_new(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "f3d:Design/BulkStream.dat:design-component-occurrence#382".into(),
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("380".to_owned())
                    .unwrap(),
                record_index: 382,
                byte_offset: 0,
                component_record_index: 305,
                component_guid: COMPONENT.to_owned().try_into().expect("GUID"),
                occurrence_guid: OCCURRENCE.to_owned().try_into().expect("GUID"),
                placement: cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Explicit {
                    ordinal: std::num::NonZeroU32::MIN,
                    transform: identity_matrix().try_into().unwrap(),
                },
                owner_entity: 0,
            },
        )
        .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::DerivedInstance(
            slot,
        ) = scope.payload_mut()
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
                &cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey::try_from(
                    OCCURRENCE.to_owned()
                )
                .unwrap()
            )
        );
        assert_eq!(
            occurrences[0].prototype,
            cadmpeg_f3d_native::ids::neutral_component_record_id(STREAM, 305)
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
        use cadmpeg_f3d_native::records::feature::assembly_features::{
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
            component_mirror: None,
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
                            cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                            |matrix| matrix.value,
                        ),
                    }),
                }),
            }],
        }
    }

    fn component_insert_scope(record_index: u32, role: &str) -> DesignParameterScope {
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#{record_index}"),
            cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::ComponentInsert,
            record_index,
        )
        .unwrap();
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
            slot,
        ) = scope.payload_mut()
        {
            slot.construction = Some(
                cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction {
                    relation_record_index: record_index + 1,
                    carrier_record_index: record_index + 2,
                    occurrence_identity: None,
                    neutron_role: role.into(),
                    neutron_role_offset: 0,
                    occurrence_key: None,
                    carrier_moved: false,
                    key_yields: false,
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
        carrier_offset: Option<u64>,
    ) -> DesignParameterScope {
        let mut scope = component_insert_scope(record_index, role);
        let mut matrix = identity_matrix();
        for (row, value) in matrix.iter_mut().zip(translation) {
            row[3] = value;
        }
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertScope {
                construction: Some(construction),
                ..
            },
        ) = scope.payload_mut()
        {
            construction.placement = Some(
                cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertMatrix {
                    scope: cadmpeg_f3d_native::records::identity::Located {
                        value: matrix.try_into().unwrap(),
                        offset: 0,
                    },
                    carrier_offset,
                },
            );
        }
        scope
    }

    fn resolved_role_reference() -> cadmpeg_f3d_native::records::xref::XrefReference {
        cadmpeg_f3d_native::records::xref::XrefReference {
            current_pose: None,
            operation_pose: None,
            contained_poses: Vec::new(),
            owned_poses: Vec::new(),
            hidden_contained: Vec::new(),
            id: "f3d:xref:reference#0-occurrence-0".into(),
            ordinal: 0,
            occurrence_ordinal: 0,
            placement_source: Some(cadmpeg_f3d_native::records::xref::XrefPlacementSource {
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
            occurrence.id = cadmpeg_f3d_native::ids::nested_xref_occurrence_id(&parent, 0, 0);
            projected.push(occurrence);
            let mut inserts = super::ComponentInserts::decide(&scopes, &timelines, &references);
            inserts.bind_external_paths(&references, &projected);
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
            cadmpeg_ir::products::Storage::External(cadmpeg_ir::ExternalDocument::default())
        );
        assert_eq!(inserts.occurrence(&unresolved.id), Some(&occurrences[0].id));
        assert_eq!(
            inserts.occurrence(&resolved.id),
            Some(&cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(0, 0))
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
    fn a_stream_without_an_authored_order_keeps_the_inserts_of_the_others() {
        let mut unordered = component_insert_scope(60, "unordered-role");
        unordered.id = "f3d:Other/BulkStream.dat:design-parameter-scope#60".into();
        let mut duplicate = unordered.clone();
        duplicate.id = "f3d:Other/BulkStream.dat:design-parameter-scope#61".into();
        let placed = placed_component_insert_scope(40, "placed-role", [1.0, 2.0, 3.0], Some(1));
        let timelines =
            crate::design::test_support::synthetic_feature_timelines(std::slice::from_ref(&placed));
        let scopes = [placed.clone(), unordered, duplicate];

        let inserts = super::ComponentInserts::decide(&scopes, &timelines, &[]);

        let (_, occurrences) = inserts.unresolved_occurrences().unwrap();
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].native_ref, native_record_id(&placed.id));
        assert_eq!(
            loss_codes(&inserts),
            [crate::loss::F3dLossCode::ComponentInsertOrderUnknown.kind()]
        );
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
    fn an_unresolved_insert_whose_carrier_states_another_matrix_is_charged() {
        for (carrier_offset, moved) in [(Some(1), false), (None, true)] {
            let scopes = [placed_component_insert_scope(
                40,
                "role",
                [1.0, 2.0, 3.0],
                carrier_offset,
            )];
            let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);

            let inserts = super::ComponentInserts::decide(&scopes, &timelines, &[]);

            assert_eq!(inserts.unresolved_occurrences().unwrap().1.len(), 1);
            let expected =
                moved.then(|| crate::loss::F3dLossCode::ComponentInsertCurrentPoseAssumed.kind());
            assert_eq!(loss_codes(&inserts), Vec::from_iter(expected));
        }
    }

    #[test]
    fn a_component_insert_without_a_millimetre_placement_is_skipped_with_a_loss() {
        let unplaced =
            placed_component_insert_scope(40, "unplaced-role", [1.0e308, 0.0, 0.0], Some(1));
        let placed = placed_component_insert_scope(50, "placed-role", [1.0, 2.0, 3.0], Some(1));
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
}
