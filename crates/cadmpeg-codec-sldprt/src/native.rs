// SPDX-License-Identifier: Apache-2.0
//! SOLIDWORKS native feature-history records.
#![deny(clippy::disallowed_methods)]

use serde::{ser::SerializeMap, Deserialize, Serialize};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_ir::native::catalogue::{Catalogue, FamilyRow, Phase};

use std::collections::{HashMap, HashSet};

use crate::records::{
    FeatureHistory, FeatureInputBodySelection, FeatureInputClass, FeatureInputEdgeSelection,
    FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, FeatureInputName,
    FeatureInputReference, FeatureInputRelationBinding, FeatureInputRelationInstance,
    FeatureInputScalar, FeatureInputSurfaceSelection, PmiDimension,
};

use crate::resolved_features::feature_sources::FeatureSources;

pub(crate) const SLDPRT_ARENA_NAMES: &[&str] = &[
    "configurations",
    "feature_histories",
    "feature_input_body_selections",
    "feature_input_classes",
    "feature_input_edge_selections",
    "feature_input_generated_surface_identities",
    "feature_input_lanes",
    "feature_input_names",
    "feature_input_references",
    "feature_input_relation_bindings",
    "feature_input_relation_instances",
    "feature_input_scalars",
    "feature_input_surface_selections",
    "features",
    "pmi_dimensions",
    "sketch_input_entities",
];

type SldprtFamilyRow = FamilyRow<SldprtNative, (), cadmpeg_ir::NativeNamespace, ()>;

struct HistoryArenaView<'a>(&'a FeatureHistory);

impl Serialize for HistoryArenaView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.0.id)?;
        if self.0.part_name.is_some() {
            map.serialize_entry("part_name", &self.0.part_name)?;
        }
        if !self.0.properties.is_empty() {
            map.serialize_entry("properties", &self.0.properties)?;
        }
        if !self.0.content.is_empty() {
            map.serialize_entry("content", &self.0.content)?;
        }
        map.serialize_entry("configurations", NO_ENTRIES)?;
        map.serialize_entry("features", NO_ENTRIES)?;
        map.end()
    }
}

/// An empty array for the native sections this view leaves unpopulated.
const NO_ENTRIES: &[()] = &[];

struct LaneArenaView<'a>(&'a FeatureInputLane);

impl Serialize for LaneArenaView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.0.id)?;
        if self.0.configuration.is_some() {
            map.serialize_entry("configuration", &self.0.configuration)?;
        }
        map.serialize_entry("native_payload", &self.0.native_payload)?;
        for field in [
            "classes",
            "names",
            "scalars",
            "relation_bindings",
            "relation_instances",
            "body_selections",
            "edge_selections",
            "surface_selections",
            "generated_surface_identities",
            "references",
            "sketch_entities",
        ] {
            map.serialize_entry(field, NO_ENTRIES)?;
        }
        map.end()
    }
}

const SERIALIZE_CHUNK: usize = 512;
const NATIVE_PAR_MIN: usize = SERIALIZE_CHUNK;
const NATIVE_PAR_BYTES: usize = 256 * 1024;

fn set_arena_forked<T: Serialize + Sync>(
    namespace: &mut cadmpeg_ir::native::NativeNamespace,
    ctx: &DecodeContext<'_>,
    name: &str,
    records: &[T],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    set_arena_forked_with_estimate(
        namespace,
        ctx,
        name,
        records,
        cadmpeg_core::parallelism::Schedule::default(),
        records.len().checked_mul(256),
    )
}

#[cfg(test)]
pub(crate) fn set_arena_forked_with_schedule<T: Serialize + Sync>(
    namespace: &mut cadmpeg_ir::native::NativeNamespace,
    ctx: &DecodeContext<'_>,
    name: &str,
    records: &[T],
    schedule: cadmpeg_core::parallelism::Schedule,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    set_arena_forked_with_estimate(
        namespace,
        ctx,
        name,
        records,
        schedule,
        records.len().checked_mul(256),
    )
}

fn set_arena_forked_with_estimate<T: Serialize + Sync>(
    namespace: &mut cadmpeg_ir::native::NativeNamespace,
    ctx: &DecodeContext<'_>,
    name: &str,
    records: &[T],
    schedule: cadmpeg_core::parallelism::Schedule,
    total_estimated_bytes: Option<usize>,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let bytes_trigger = total_estimated_bytes.is_none_or(|bytes| bytes >= NATIVE_PAR_BYTES);
    if records.len() <= 1
        || schedule.runs_serially()
        || (records.len() < NATIVE_PAR_MIN && !bytes_trigger)
    {
        return namespace.set_arena_from(ctx, name, records.iter());
    }
    let effective_schedule = if records.len() < NATIVE_PAR_MIN {
        cadmpeg_core::parallelism::Schedule {
            serial_span: std::time::Duration::ZERO,
            workers: schedule.workers.min(4),
        }
    } else {
        schedule
    };
    let workers = effective_schedule.workers.max(1);
    let chunk_size = if records.len() >= NATIVE_PAR_MIN {
        SERIALIZE_CHUNK
    } else {
        records.len().div_ceil(workers).max(1)
    };
    let chunks = records.chunks(chunk_size).collect::<Vec<_>>();
    let converted = ctx.map_ordered_with(effective_schedule, &chunks, |ctx, chunk| {
        cadmpeg_ir::native::arena_from(
            ctx,
            chunk.iter().map(Ok::<_, cadmpeg_ir::NativeConvertError>),
        )
    });
    let mut arena = Vec::new();
    if arena.try_reserve_exact(records.len()).is_err() {
        return namespace.set_arena_from(ctx, name, records.iter());
    }
    for (index, chunk) in converted.into_iter().enumerate() {
        let source = match chunk {
            Ok(chunk) => {
                arena.extend(chunk);
                continue;
            }
            Err(cadmpeg_ir::NativeConvertError::WriteRecord { ordinal, source }) => {
                cadmpeg_ir::NativeConvertError::WriteRecord {
                    ordinal: index * chunk_size + ordinal,
                    source,
                }
            }
            Err(
                source @ cadmpeg_ir::NativeConvertError::Resource(
                    cadmpeg_core::CodecError::ResourceLimit(_),
                ),
            ) => return Err(source),
            Err(source) => source,
        };
        return Err(cadmpeg_ir::NativeConvertError::Arena {
            arena: name.to_owned(),
            source: Box::new(source),
        });
    }
    namespace.set_arena_records(name, arena)
}

macro_rules! lane_family {
    ($arena:literal, $field:ident) => {
        SldprtFamilyRow {
            arena: $arena,
            exactness: (),
            phase: Phase::ArenaOnly,
            emit: |ctx, model, row, namespace| {
                let records = model
                    .feature_input_lanes
                    .iter()
                    .flat_map(|lane| lane.$field.iter())
                    .collect::<Vec<_>>();
                set_arena_forked(namespace, ctx, row.arena, &records)
            },
            len: |model| {
                model
                    .feature_input_lanes
                    .iter()
                    .map(|lane| lane.$field.len())
                    .sum()
            },
            counts_toward_emptiness: true,
        }
    };
}

const SLDPRT_FAMILIES: &[SldprtFamilyRow] = &[
    SldprtFamilyRow {
        arena: "feature_histories",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            let estimated_bytes =
                model
                    .feature_histories
                    .iter()
                    .try_fold(0_usize, |acc, history| {
                        let props = history.properties.len().checked_mul(64)?.checked_add(128)?;
                        let item = history.content.len().checked_mul(256)?.checked_add(props)?;
                        acc.checked_add(item)
                    });
            let records = model
                .feature_histories
                .iter()
                .map(HistoryArenaView)
                .collect::<Vec<_>>();
            set_arena_forked_with_estimate(
                namespace,
                ctx,
                row.arena,
                &records,
                cadmpeg_core::parallelism::Schedule::default(),
                estimated_bytes,
            )
        },
        len: |model| model.feature_histories.len(),
        counts_toward_emptiness: true,
    },
    SldprtFamilyRow {
        arena: "pmi_dimensions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            set_arena_forked(namespace, ctx, row.arena, &model.pmi_dimensions)
        },
        len: |model| model.pmi_dimensions.len(),
        counts_toward_emptiness: true,
    },
    SldprtFamilyRow {
        arena: "configurations",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            let records = model
                .feature_histories
                .iter()
                .flat_map(|history| history.configurations.iter())
                .collect::<Vec<_>>();
            set_arena_forked(namespace, ctx, row.arena, &records)
        },
        len: |model| {
            model
                .feature_histories
                .iter()
                .map(|history| history.configurations.len())
                .sum()
        },
        counts_toward_emptiness: true,
    },
    SldprtFamilyRow {
        arena: "features",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            let records = model
                .feature_histories
                .iter()
                .flat_map(|history| history.features.iter())
                .collect::<Vec<_>>();
            set_arena_forked(namespace, ctx, row.arena, &records)
        },
        len: |model| {
            model
                .feature_histories
                .iter()
                .map(|history| history.features.len())
                .sum()
        },
        counts_toward_emptiness: true,
    },
    SldprtFamilyRow {
        arena: "feature_input_lanes",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            let estimated_bytes =
                model
                    .feature_input_lanes
                    .iter()
                    .try_fold(0_usize, |acc, lane| {
                        let item = lane.native_payload.len().checked_mul(4)?.checked_add(128)?;
                        acc.checked_add(item)
                    });
            let records = model
                .feature_input_lanes
                .iter()
                .map(LaneArenaView)
                .collect::<Vec<_>>();
            set_arena_forked_with_estimate(
                namespace,
                ctx,
                row.arena,
                &records,
                cadmpeg_core::parallelism::Schedule::default(),
                estimated_bytes,
            )
        },
        len: |model| model.feature_input_lanes.len(),
        counts_toward_emptiness: true,
    },
    lane_family!("feature_input_body_selections", body_selections),
    lane_family!("feature_input_edge_selections", edge_selections),
    lane_family!("feature_input_surface_selections", surface_selections),
    lane_family!(
        "feature_input_generated_surface_identities",
        generated_surface_identities
    ),
    lane_family!("feature_input_classes", classes),
    lane_family!("feature_input_names", names),
    lane_family!("feature_input_scalars", scalars),
    lane_family!("feature_input_references", references),
    lane_family!("feature_input_relation_bindings", relation_bindings),
    lane_family!("feature_input_relation_instances", relation_instances),
    lane_family!("sketch_input_entities", sketch_entities),
];

const SLDPRT_CATALOGUE: Catalogue<'static, SldprtNative, (), cadmpeg_ir::NativeNamespace, ()> =
    Catalogue::new(SLDPRT_FAMILIES);

/// Byte-wise string equality, usable in a constant expression.
const fn arena_name_eq(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// `true` when `name` is the arena of one declared family row.
const fn family_declares(name: &str) -> bool {
    let mut index = 0;
    while index < SLDPRT_FAMILIES.len() {
        if arena_name_eq(SLDPRT_FAMILIES[index].arena, name) {
            return true;
        }
        index += 1;
    }
    false
}

/// `true` when `name` is one of the pinned arena names.
const fn pinned_declares(name: &str) -> bool {
    let mut index = 0;
    while index < SLDPRT_ARENA_NAMES.len() {
        if arena_name_eq(SLDPRT_ARENA_NAMES[index], name) {
            return true;
        }
        index += 1;
    }
    false
}

/// The pinned arena list and the emitted family table state the same arenas.
///
/// `Catalogue::emit_all` runs every row and each row writes `row.arena`, so
/// this agreement is exactly the statement that a store leaves every pinned
/// arena present. The check is a constant expression, so a family added or
/// removed without the matching pinned name fails the build.
const fn arena_names_agree_with_families() -> bool {
    if SLDPRT_ARENA_NAMES.len() != SLDPRT_FAMILIES.len() {
        return false;
    }
    let mut index = 0;
    while index < SLDPRT_ARENA_NAMES.len() {
        if !family_declares(SLDPRT_ARENA_NAMES[index]) {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    while index < SLDPRT_FAMILIES.len() {
        if !pinned_declares(SLDPRT_FAMILIES[index].arena) {
            return false;
        }
        index += 1;
    }
    true
}

const _: () = assert!(
    arena_names_agree_with_families(),
    "SLDPRT_ARENA_NAMES and SLDPRT_FAMILIES state different arenas"
);

/// SOLIDWORKS records retained outside the format-neutral model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SldprtNative {
    /// Parametric construction-history timelines decoded from the source part.
    pub(crate) feature_histories: Vec<FeatureHistory>,
    /// Native feature-input byte streams retained for parametric replay and rewrite.
    pub(crate) feature_input_lanes: Vec<FeatureInputLane>,
    /// Semantic dimensions decoded from `PMISemanticDataDB`.
    pub(crate) pmi_dimensions: Vec<PmiDimension>,
}

pub(crate) mod lanes;

impl SldprtNative {
    /// Loads the records of `namespace` in the session `ctx`; `linear` is the
    /// linear tolerance of the document that holds it, under which its
    /// relation instances are derived.
    pub(crate) fn load_in(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        linear: cadmpeg_ir::scalar::PositiveLength,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        // Reconstruction adds the record root above a field's containers.
        let nesting = ctx
            .policy()
            .limits
            .max_recursion_depth
            .checked_add(1)
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "the recursion limit leaves no level for the record root",
                )
            })?;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        ctx.with_arena_nesting(&arena, nesting, |ctx| {
            Self::load_with_context(ctx, namespace, linear)
        })
    }

    pub(crate) fn load_with_context(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        linear: cadmpeg_ir::scalar::PositiveLength,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_with_expected_lanes(ctx, namespace, linear).map(|(native, _)| native)
    }

    pub(crate) fn load_with_expected_lanes(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        linear: cadmpeg_ir::scalar::PositiveLength,
    ) -> Result<(Self, Vec<(usize, FeatureInputLane)>), cadmpeg_ir::NativeConvertError> {
        macro_rules! read_arena {
            ($name:literal) => {
                namespace.arena_as_for_decode(ctx, $name)?
            };
        }
        let lane_wires: Vec<crate::records::FeatureInputLaneWire> =
            read_arena!("feature_input_lanes");
        let mut native = Self {
            feature_histories: read_arena!("feature_histories"),
            feature_input_lanes: lane_wires
                .into_iter()
                .map(crate::records::FeatureInputLaneWire::admit)
                .collect::<Result<Vec<_>, _>>()?,
            pmi_dimensions: read_arena!("pmi_dimensions"),
        };
        let configurations: Vec<crate::records::Configuration> = read_arena!("configurations");
        let features: Vec<crate::records::Feature> = read_arena!("features");
        let entity_wires: Vec<crate::records::SketchInputEntityWire> =
            read_arena!("sketch_input_entities");
        let classes: Vec<FeatureInputClass> = read_arena!("feature_input_classes");
        let body_selections: Vec<FeatureInputBodySelection> =
            read_arena!("feature_input_body_selections");
        let edge_selections: Vec<FeatureInputEdgeSelection> =
            read_arena!("feature_input_edge_selections");
        let surface_selections: Vec<FeatureInputSurfaceSelection> =
            read_arena!("feature_input_surface_selections");
        let generated_surface_identities: Vec<FeatureInputGeneratedSurfaceIdentity> =
            read_arena!("feature_input_generated_surface_identities");
        let names: Vec<FeatureInputName> = read_arena!("feature_input_names");
        let references: Vec<FeatureInputReference> = read_arena!("feature_input_references");
        let relation_bindings: Vec<FeatureInputRelationBinding> =
            read_arena!("feature_input_relation_bindings");
        let relation_wires: Vec<crate::records::FeatureInputRelationInstanceWire> =
            read_arena!("feature_input_relation_instances");
        let relation_instances = relation_wires
            .into_iter()
            .map(crate::records::FeatureInputRelationInstanceWire::admit)
            .collect::<Result<Vec<_>, _>>()?;
        let scalars: Vec<FeatureInputScalar> = read_arena!("feature_input_scalars");
        let history_ids = native
            .feature_histories
            .iter()
            .map(|history| history.id.as_str())
            .collect::<HashSet<_>>();
        if let Some(record) = configurations
            .iter()
            .find(|record| !history_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "configuration {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = features
            .iter()
            .find(|record| !history_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature {} references {}",
                record.id, record.parent
            )));
        }
        let mut features_by_id = HashMap::new();
        for record in &features {
            features_by_id.entry(record.id.as_str()).or_insert(record);
        }
        let feature_ids = features_by_id.keys().copied().collect::<HashSet<_>>();
        let lane_ids = native
            .feature_input_lanes
            .iter()
            .map(|lane| lane.id.as_str())
            .collect::<HashSet<_>>();
        let lane_payloads = native
            .feature_input_lanes
            .iter()
            .map(|lane| (lane.id.as_str(), lane.native_payload.as_slice()))
            .collect::<HashMap<_, _>>();
        if let Some(record) = entity_wires
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "sketch input entity {} references {}",
                record.id, record.parent
            )));
        }
        let mut entities = Vec::new();
        for wire in entity_wires {
            let Some(payload) = lane_payloads.get(wire.parent.as_str()).copied() else {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "sketch input entity {} references lane {} without a payload",
                    wire.id, wire.parent
                )));
            };
            entities.push(
                crate::records::SketchInputEntity::try_from_wire(wire, payload)
                    .map_err(cadmpeg_ir::NativeConvertError::InvalidOwner)?,
            );
        }
        if let Some(record) = classes
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input class {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = body_selections
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input body selection {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = edge_selections
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input edge selection {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = surface_selections
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input surface selection {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = generated_surface_identities
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input generated surface identity {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = names
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input name {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = scalars
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input scalar {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = scalars.iter().find(|record| {
            record
                .feature_ref
                .as_deref()
                .is_some_and(|feature| !feature_ids.contains(feature))
        }) {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input scalar {} references missing feature {}",
                record.id,
                record.feature_ref.as_deref().unwrap_or_default()
            )));
        }
        if let Some(record) = references
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input reference {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = relation_bindings
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input relation binding {} references {}",
                record.id, record.parent
            )));
        }
        if let Some(record) = relation_instances
            .iter()
            .find(|record| !lane_ids.contains(record.parent.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input relation instance {} references {}",
                record.id, record.parent
            )));
        }
        let name_ids = names
            .iter()
            .map(|record| record.id.as_str())
            .collect::<HashSet<_>>();
        if let Some(record) = body_selections.iter().find(|record| {
            !name_ids.contains(record.object_name_ref.as_str())
                || !feature_ids.contains(record.feature_ref.as_str())
                || record.local_body_ids.is_empty()
        }) {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input body selection {} has unresolved ownership",
                record.id
            )));
        }
        if let Some(record) = edge_selections.iter().find(|record| {
            !name_ids.contains(record.object_name_ref.as_str())
                || !feature_ids.contains(record.feature_ref.as_str())
                || record.local_edge_ids.is_empty()
        }) {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input edge selection {} has unresolved ownership",
                record.id
            )));
        }
        if let Some(record) = surface_selections.iter().find(|record| {
            !name_ids.contains(record.object_name_ref.as_str())
                || !feature_ids.contains(record.feature_ref.as_str())
                || record.components.is_empty()
                || record
                    .producer_feature_refs
                    .iter()
                    .any(|producer| !feature_ids.contains(producer.as_str()))
                || record
                    .terminal_feature_ref
                    .as_deref()
                    .is_some_and(|feature| !feature_ids.contains(feature))
                || record.endpoint_selector().is_some_and(|selector| {
                    usize::try_from(record.offset)
                        .ok()
                        .and_then(|offset| offset.checked_sub(4))
                        .and_then(|offset| {
                            lane_payloads
                                .get(record.parent.as_str())
                                .and_then(|payload| View::u32_le_at(payload, offset))
                        })
                        != Some(selector)
                })
        }) {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input surface selection {} has unresolved ownership",
                record.id
            )));
        }
        if let Some(record) = scalars
            .iter()
            .find(|record| !name_ids.contains(record.name.as_str()))
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input scalar {} references name {}",
                record.id, record.name
            )));
        }
        let references_by_id = references
            .iter()
            .map(|record| (record.id.as_str(), record))
            .collect::<HashMap<_, _>>();
        let ids = RecordIds::new(&classes, &scalars, &names);
        if let Some(record) = relation_bindings.iter().find(|record| {
            !ids.classes.contains_key(record.class_ref.as_str())
                || !ids.scalars.contains_key(record.scalar_ref.as_str())
                || record
                    .feature_ref
                    .as_deref()
                    .is_some_and(|feature| !feature_ids.contains(feature))
        }) {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input relation binding {} has an unresolved class or scalar",
                record.id
            )));
        }
        if let Some(record) = relation_instances.iter().find(|record| {
            !ids.classes.contains_key(record.class_ref.as_str())
                || !feature_ids.contains(record.feature_ref.as_str())
                || record.scalar_refs().is_empty()
                || (record.scalar_refs().len() > 3
                    && !repeated_circle_display_shape_valid(record, &ids))
                || ids
                    .classes
                    .get(record.class_ref.as_str())
                    .is_none_or(|class| {
                        !matches!(
                            crate::classification::native_object_class(&class.name),
                            crate::classification::NativeClassKind::SketchRelation(family)
                                if family == record.family
                        )
                    })
                || record
                    .scalar_refs()
                    .iter()
                    .any(|scalar| !ids.scalars.contains_key(scalar.as_str()))
                || record.parameter_scalar_ref().is_some_and(|id| {
                    ids.scalars.get(id).is_none_or(|(_, scalar)| {
                        scalar.role != crate::records::FeatureInputScalarRole::Driving
                    })
                })
                || record.display_scalar_ref().is_some_and(|id| {
                    ids.scalars.get(id).is_none_or(|(_, scalar)| {
                        scalar.role != crate::records::FeatureInputScalarRole::Display
                    })
                })
        }) {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "feature-input relation instance {} has an unresolved class, feature, or scalar",
                record.id
            )));
        }
        for scalar in &scalars {
            for operand in &scalar.operands {
                let Some(reference) = references_by_id.get(operand.reference_ref.as_str()) else {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input scalar {} references missing cell {}",
                        scalar.id, operand.reference_ref
                    )));
                };
                if reference.offset != operand.offset
                    || reference.kind != operand.kind
                    || reference.object_index != operand.entity_index
                {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input scalar {} has inconsistent cell {}",
                        scalar.id, operand.reference_ref
                    )));
                }
            }
        }
        let configurations_by_parent =
            group_by_parent(&configurations, |record| record.parent.as_str());
        let features_by_parent = group_by_parent(&features, |record| record.parent.as_str());
        let classes_by_parent = group_by_parent(&classes, |record| record.parent.as_str());
        let names_by_parent = group_by_parent(&names, |record| record.parent.as_str());
        let scalars_by_parent = group_by_parent(&scalars, |record| record.parent.as_str());
        let references_by_parent = group_by_parent(&references, |record| record.parent.as_str());
        let relation_bindings_by_parent =
            group_by_parent(&relation_bindings, |record| record.parent.as_str());
        let relation_instances_by_parent =
            group_by_parent(&relation_instances, |record| record.parent.as_str());
        let body_selections_by_parent =
            group_by_parent(&body_selections, |record| record.parent.as_str());
        let edge_selections_by_parent =
            group_by_parent(&edge_selections, |record| record.parent.as_str());
        let surface_selections_by_parent =
            group_by_parent(&surface_selections, |record| record.parent.as_str());
        let generated_surface_identities_by_parent =
            group_by_parent(&generated_surface_identities, |record| {
                record.parent.as_str()
            });
        let entities_by_parent = group_by_parent(&entities, |record| record.parent());
        for history in &mut native.feature_histories {
            history.configurations = children(&configurations_by_parent, &history.id);
            history.configurations.sort_by_key(|left| left.ordinal);
            if let Some(pair) = history
                .configurations
                .windows(2)
                .find(|pair| pair[0].ordinal == pair[1].ordinal)
            {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "SolidWorks history {} repeats configuration ordinal {}",
                    history.id, pair[1].ordinal
                )));
            }
            history.features = children(&features_by_parent, &history.id);
            history.features.sort_by_key(|left| left.ordinal);
            if let Some(pair) = history
                .features
                .windows(2)
                .find(|pair| pair[0].ordinal == pair[1].ordinal)
            {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "SolidWorks history {} repeats feature ordinal {}",
                    history.id, pair[1].ordinal
                )));
            }
        }
        for lane in &mut native.feature_input_lanes {
            lane.classes = children(&classes_by_parent, &lane.id);
            lane.classes.sort_by_key(|left| left.ordinal);
            lane.names = children(&names_by_parent, &lane.id);
            lane.names.sort_by_key(|left| left.ordinal);
            lane.scalars = children(&scalars_by_parent, &lane.id);
            lane.scalars.sort_by_key(|left| left.ordinal);
            lane.references = children(&references_by_parent, &lane.id);
            lane.references.sort_by_key(|left| left.ordinal);
            lane.relation_bindings = children(&relation_bindings_by_parent, &lane.id);
            lane.relation_bindings.sort_by_key(|left| left.ordinal);
            lane.relation_instances = children(&relation_instances_by_parent, &lane.id);
            lane.relation_instances.sort_by_key(|left| left.ordinal);
            lane.body_selections = children(&body_selections_by_parent, &lane.id);
            lane.body_selections.sort_by_key(|left| left.ordinal);
            for record in &lane.body_selections {
                if body_selection_disagrees_with_payload(lane, record) {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input body selection {} disagrees with its payload",
                        record.id
                    )));
                }
            }
            lane.edge_selections = children(&edge_selections_by_parent, &lane.id);
            lane.edge_selections.sort_by_key(|left| left.ordinal);
            lane.surface_selections = children(&surface_selections_by_parent, &lane.id);
            lane.surface_selections.sort_by_key(|left| left.ordinal);
            let lane_features = FeatureSources::for_lane(&features, lane);
            let edge_owners =
                crate::resolved_features::selections::edge_owners::OwnerFeatures::for_lane(
                    &lane_features,
                    lane,
                );
            for record in &lane.edge_selections {
                if edge_selection_disagrees_with_payload(
                    ctx,
                    lane,
                    record,
                    &lane_features,
                    &edge_owners,
                )? {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input edge selection {} disagrees with its payload",
                        record.id
                    )));
                }
                let references = match usize::try_from(record.offset) {
                    Ok(offset) => {
                        let variable_fillet =
                            features_by_id.get(record.feature_ref.as_str()).is_some_and(
                                |feature| crate::history::project::modify::variable_fillet(feature),
                            );
                        crate::resolved_features::selections::compact_edge_reference_list_for_feature(
                            &lane.native_payload, offset, variable_fillet,
                        )
                    }
                    Err(_) => None,
                };
                let disagreement = references.unwrap_or_default() != record.references;
                if disagreement {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input edge selection {} disagrees with its payload",
                        record.id
                    )));
                }
            }
            for record in &lane.surface_selections {
                if surface_selection_disagrees_with_payload(ctx, lane, record, &lane_features)? {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input surface selection {} disagrees with its payload",
                        record.id
                    )));
                }
            }
            let mut records = children(&generated_surface_identities_by_parent, &lane.id);
            records.sort_by_key(|left| left.ordinal);
            lane.generated_surface_identities = records;
            if generated_surface_identities_disagree_with_payload(lane)? {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input lane {} generated surface identities disagree with its payload",
                    lane.id
                )));
            }
            lane.sketch_entities = children(&entities_by_parent, &lane.id);
            lane.sketch_entities
                .sort_by_key(super::records::SketchInputEntity::ordinal);
        }
        let expected_lanes = lanes::admit(&native, ctx, linear)?;
        Ok((native, expected_lanes))
    }

    pub(crate) fn store(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        // Load admits every record against the lane payload it is derived from;
        // that is the boundary a hand-written namespace crosses. Store holds the
        // relations between records that no single payload derives.
        for history in &self.feature_histories {
            if let Some(record) = history
                .configurations
                .iter()
                .find(|record| record.parent != history.id)
            {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "configuration {} references {} instead of {}",
                    record.id, record.parent, history.id
                )));
            }
            if let Some(record) = history
                .features
                .iter()
                .find(|record| record.parent != history.id)
            {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature {} references {} instead of {}",
                    record.id, record.parent, history.id
                )));
            }
        }
        let features = self
            .feature_histories
            .iter()
            .flat_map(|history| history.features.iter())
            .collect::<Vec<_>>();
        let feature_ids = features
            .iter()
            .map(|feature| feature.id.as_str())
            .collect::<HashSet<_>>();
        for lane in &self.feature_input_lanes {
            let name_ids = lane
                .names
                .iter()
                .map(|record| record.id.as_str())
                .collect::<HashSet<_>>();
            let references_by_id = lane
                .references
                .iter()
                .map(|record| (record.id.as_str(), record))
                .collect::<HashMap<_, _>>();
            let ids = RecordIds::new(&lane.classes, &lane.scalars, &lane.names);
            if let Some(record) = lane.classes.iter().find(|record| record.parent != lane.id) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input class {} references {} instead of {}",
                    record.id, record.parent, lane.id
                )));
            }
            if let Some(record) = lane.names.iter().find(|record| record.parent != lane.id) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input name {} references {} instead of {}",
                    record.id, record.parent, lane.id
                )));
            }
            if let Some(record) = lane.scalars.iter().find(|record| record.parent != lane.id) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input scalar {} references {} instead of {}",
                    record.id, record.parent, lane.id
                )));
            }
            for record in &lane.body_selections {
                let invalid = record.parent != lane.id
                    || !name_ids.contains(record.object_name_ref.as_str())
                    || !feature_ids.contains(record.feature_ref.as_str())
                    || record.local_body_ids.is_empty();
                if invalid {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input body selection {} has inconsistent ownership",
                        record.id
                    )));
                }
                let invalid = body_state_ids_disagree_with_payload(lane, record)
                    || body_selection_disagrees_with_payload(lane, record);
                if invalid {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input body selection {} has inconsistent ownership",
                        record.id
                    )));
                }
            }
            let lane_features = FeatureSources::for_lane_iter(features.iter().copied(), lane);
            let edge_owners =
                crate::resolved_features::selections::edge_owners::OwnerFeatures::for_lane(
                    &lane_features,
                    lane,
                );
            for record in &lane.edge_selections {
                let invalid = record.parent != lane.id
                    || !name_ids.contains(record.object_name_ref.as_str())
                    || !feature_ids.contains(record.feature_ref.as_str())
                    || record.local_edge_ids.is_empty();
                if invalid
                    || edge_selection_disagrees_with_payload(
                        ctx,
                        lane,
                        record,
                        &lane_features,
                        &edge_owners,
                    )?
                {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input edge selection {} has inconsistent ownership",
                        record.id
                    )));
                }
            }
            for record in &lane.surface_selections {
                let invalid = record.parent != lane.id
                    || !name_ids.contains(record.object_name_ref.as_str())
                    || !feature_ids.contains(record.feature_ref.as_str())
                    || record.components.is_empty();
                if invalid
                    || surface_selection_disagrees_with_payload(ctx, lane, record, &lane_features)?
                {
                    return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                        "feature-input surface selection {} has inconsistent ownership",
                        record.id
                    )));
                }
            }
            if let Some(record) = lane.scalars.iter().find(|record| {
                record
                    .feature_ref
                    .as_deref()
                    .is_some_and(|feature| !feature_ids.contains(feature))
            }) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input scalar {} references missing feature {}",
                    record.id,
                    record.feature_ref.as_deref().unwrap_or_default()
                )));
            }
            if let Some(record) = lane
                .references
                .iter()
                .find(|record| record.parent != lane.id)
            {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input reference {} references {} instead of {}",
                    record.id, record.parent, lane.id
                )));
            }
            if let Some(record) = lane.relation_bindings.iter().find(|record| {
                record.parent != lane.id
                    || !ids.classes.contains_key(record.class_ref.as_str())
                    || !ids.scalars.contains_key(record.scalar_ref.as_str())
                    || record
                        .feature_ref
                        .as_deref()
                        .is_some_and(|feature| !feature_ids.contains(feature))
            }) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input relation binding {} has inconsistent ownership",
                    record.id
                )));
            }
            if let Some(record) = lane.relation_instances.iter().find(|record| {
                record.parent != lane.id
                    || !ids.classes.contains_key(record.class_ref.as_str())
                    || !feature_ids.contains(record.feature_ref.as_str())
                    || !relation_instance_shape_valid(record, &ids)
                    || record
                        .scalar_refs()
                        .iter()
                        .any(|scalar| !ids.scalars.contains_key(scalar.as_str()))
                    || record.parameter_scalar_ref().is_some_and(|id| {
                        ids.scalars.get(id).is_none_or(|(_, scalar)| {
                            scalar.role != crate::records::FeatureInputScalarRole::Driving
                        })
                    })
                    || record.display_scalar_ref().is_some_and(|id| {
                        ids.scalars.get(id).is_none_or(|(_, scalar)| {
                            scalar.role != crate::records::FeatureInputScalarRole::Display
                        })
                    })
            }) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input relation instance {} has inconsistent ownership",
                    record.id
                )));
            }
            if let Some(record) = lane.relation_bindings.iter().find(|record| {
                ids.scalars
                    .get(record.scalar_ref.as_str())
                    .is_some_and(|(_, scalar)| scalar.feature_ref != record.feature_ref)
            }) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input relation binding {} disagrees with its scalar owner",
                    record.id
                )));
            }
            if let Some(record) = lane
                .scalars
                .iter()
                .find(|record| !name_ids.contains(record.name.as_str()))
            {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "feature-input scalar {} references name {}",
                    record.id, record.name
                )));
            }
            let sketch_entities = lane
                .sketch_entities
                .iter()
                .map(|record| (record.id(), record))
                .collect::<HashMap<_, _>>();
            let mut entities_by_feature = HashMap::<Option<&str>, Vec<_>>::new();
            for entity in &lane.sketch_entities {
                entities_by_feature
                    .entry(entity.feature_ref.as_deref())
                    .or_default()
                    .push(entity);
            }
            for scalar in &lane.scalars {
                let resolved_operands =
                    crate::resolved_features::operands::resolve_scalar_operand_markers(
                        entities_by_feature
                            .get(&scalar.feature_ref.as_deref())
                            .into_iter()
                            .flatten()
                            .copied(),
                        &scalar.operands,
                    );
                for (operand, resolved) in scalar.operands.iter().zip(resolved_operands) {
                    let Some(reference) = references_by_id.get(operand.reference_ref.as_str())
                    else {
                        return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                            "feature-input scalar {} references missing cell {}",
                            scalar.id, operand.reference_ref
                        )));
                    };
                    if reference.offset != operand.offset
                        || reference.kind != operand.kind
                        || reference.object_index != operand.entity_index
                    {
                        return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                            "feature-input scalar {} has inconsistent cell {}",
                            scalar.id, operand.reference_ref
                        )));
                    }
                    if let Some(entity_ref) = operand.entity_ref.as_deref() {
                        let Some(target) = sketch_entities.get(entity_ref) else {
                            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                                "feature-input scalar {} references missing sketch marker {}",
                                scalar.id, entity_ref
                            )));
                        };
                        if resolved != Some(*target) {
                            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                                "feature-input scalar {} has inconsistent sketch marker {}",
                                scalar.id, entity_ref
                            )));
                        }
                    }
                }
            }
            if let Some(record) = lane.sketch_entities.iter().find(|record| {
                record.parent() != lane.id
                    || record
                        .feature_ref
                        .as_deref()
                        .is_some_and(|feature| !feature_ids.contains(feature))
            }) {
                return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                    "sketch input entity {} has inconsistent lane or feature ownership",
                    record.id()
                )));
            }
            for record in &lane.sketch_entities {
                for link in record.links() {
                    let Some(target) = sketch_entities.get(link.entity_ref.as_str()) else {
                        return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                            "sketch input entity {} references missing local-link target {}",
                            record.id(),
                            link.entity_ref
                        )));
                    };
                    if target.feature_ref != record.feature_ref
                        || target.local_id() != Some(u32::from(link.local_id))
                    {
                        return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                            "sketch input entity {} has inconsistent local-link target {}",
                            record.id(),
                            link.entity_ref
                        )));
                    }
                }
            }
        }
        let history_lanes = self
            .feature_input_lanes
            .iter()
            .filter(|lane| !crate::resolved_features::assembly::is_supplemental_config_lane(lane))
            .collect::<Vec<_>>();
        let expected_classes = crate::resolved_features::classes::history_classes(
            &self.feature_histories,
            &history_lanes,
        );
        if features
            .iter()
            .zip(expected_classes)
            .any(|(feature, expected)| feature.input_class.as_deref() != expected)
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(
                "history feature classes do not match the feature-input index".into(),
            ));
        }
        SLDPRT_CATALOGUE.emit_all(ctx, self, namespace)?;
        Ok(())
    }
}

fn generated_surface_identities_disagree_with_payload(
    lane: &FeatureInputLane,
) -> Result<bool, cadmpeg_ir::NativeConvertError> {
    Ok(lane.generated_surface_identities
        != crate::resolved_features::selections::generated_surface_identities(lane)?)
}

fn body_state_ids_disagree_with_payload(
    lane: &FeatureInputLane,
    record: &FeatureInputBodySelection,
) -> bool {
    crate::resolved_features::selections::compact_body_state_ids_for_selection(lane, record)
        != record.body_state_ids
}

/// `true` when a body selection disagrees with the compact selection in its lane payload.
fn body_selection_disagrees_with_payload(
    lane: &FeatureInputLane,
    record: &FeatureInputBodySelection,
) -> bool {
    let selection = match usize::try_from(record.offset) {
        Ok(offset) => crate::resolved_features::selections::compact_body_selection_at(
            &lane.native_payload,
            offset,
        ),
        Err(_) => None,
    };
    selection.as_ref() != Some(&record.local_body_ids)
        || crate::resolved_features::selections::compact_body_retention_mode_for_selection(
            lane, record,
        ) != record.mode
}

/// `true` when an edge selection disagrees with the compact selection in its lane payload.
///
/// `edge_features` are the history features with this lane's object sources.
fn edge_selection_disagrees_with_payload(
    ctx: &DecodeContext<'_>,
    lane: &FeatureInputLane,
    record: &FeatureInputEdgeSelection,
    edge_features: &FeatureSources<'_>,
    edge_owners: &crate::resolved_features::selections::edge_owners::OwnerFeatures<'_>,
) -> Result<bool, cadmpeg_ir::NativeConvertError> {
    Ok(match usize::try_from(record.offset) {
        Ok(offset) => crate::resolved_features::selections::compact_edge_selection_at(
            ctx,
            &lane.native_payload,
            offset,
        )?,
        Err(_) => None,
    }
    .as_ref()
        != Some(&record.local_edge_ids)
        || match usize::try_from(record.offset) {
            Ok(offset) => crate::resolved_features::selections::compact_edge_component_path_at(
                ctx,
                &lane.native_payload,
                offset,
            )?,
            Err(_) => None,
        }
        .unwrap_or_default()
            != record.components
        || match usize::try_from(record.offset) {
            Ok(offset) => crate::resolved_features::selections::compact_edge_producer_features_at(
                ctx,
                &lane.native_payload,
                offset,
                &record.components,
                edge_features,
                edge_owners,
                &record.feature_ref,
            )?,
            Err(_) => Vec::new(),
        } != record.producer_feature_refs
        || match usize::try_from(record.offset) {
            Ok(offset) => crate::resolved_features::selections::compact_edge_owner_feature_at(
                ctx,
                &lane.native_payload,
                offset,
                &record.components,
                edge_owners,
                &record.feature_ref,
            )?,
            Err(_) => None,
        } != record.terminal_feature_ref)
}

/// `true` when a surface selection disagrees with the compact reference in its lane payload.
///
/// `surface_features` are the history features with this lane's object sources.
fn surface_selection_disagrees_with_payload(
    ctx: &DecodeContext<'_>,
    lane: &FeatureInputLane,
    record: &FeatureInputSurfaceSelection,
    surface_features: &FeatureSources<'_>,
) -> Result<bool, cadmpeg_ir::NativeConvertError> {
    // An offset no index can name names no byte of the payload in memory, so
    // the selection states nothing the payload agrees with.
    let matches_payload = match usize::try_from(record.offset) {
        Ok(offset) => crate::resolved_features::selections::surface_reference_matches_at(
            ctx,
            &lane.native_payload,
            offset,
            &record.components,
        )?,
        Err(_) => false,
    };
    Ok(!matches_payload
        || crate::resolved_features::component_paths::surface_selection_producer_features(
            &record.components,
            record.terminal_feature_ref.as_deref(),
            surface_features,
        ) != record.producer_feature_refs
        || match usize::try_from(record.offset) {
            Ok(offset) => {
                crate::resolved_features::selections::surface_selection_terminal_feature_at(
                    &lane.native_payload,
                    offset,
                    &record.components,
                    surface_features,
                )
            }
            Err(_) => None,
        } != record.terminal_feature_ref)
}

/// References to `records` grouped by parent id, each group in source order.
fn group_by_parent<'a, T>(
    records: &'a [T],
    parent: impl Fn(&'a T) -> &'a str,
) -> HashMap<&'a str, Vec<&'a T>> {
    let mut groups = HashMap::<&str, Vec<&T>>::new();
    for record in records {
        groups.entry(parent(record)).or_default().push(record);
    }
    groups
}

/// Copies of the records grouped under `parent`, in source order.
fn children<T: Clone>(groups: &HashMap<&str, Vec<&T>>, parent: &str) -> Vec<T> {
    groups
        .get(parent)
        .map(|records| records.iter().map(|&record| record.clone()).collect())
        .unwrap_or_default()
}

/// Class, scalar, and name records keyed by id. Each id maps to its first
/// record, which is the record a front-to-back search finds; a scalar also
/// keeps its position in the source list.
struct RecordIds<'a> {
    classes: HashMap<&'a str, &'a FeatureInputClass>,
    scalars: HashMap<&'a str, (usize, &'a FeatureInputScalar)>,
    names: HashMap<&'a str, &'a FeatureInputName>,
}

impl<'a> RecordIds<'a> {
    fn new(
        classes: &'a [FeatureInputClass],
        scalars: &'a [FeatureInputScalar],
        names: &'a [FeatureInputName],
    ) -> Self {
        let mut ids = Self {
            classes: HashMap::new(),
            scalars: HashMap::new(),
            names: HashMap::new(),
        };
        for class in classes {
            ids.classes.entry(class.id.as_str()).or_insert(class);
        }
        for (position, scalar) in scalars.iter().enumerate() {
            ids.scalars
                .entry(scalar.id.as_str())
                .or_insert((position, scalar));
        }
        for name in names {
            ids.names.entry(name.id.as_str()).or_insert(name);
        }
        ids
    }
}

fn relation_instance_shape_valid(
    record: &FeatureInputRelationInstance,
    ids: &RecordIds<'_>,
) -> bool {
    if record.scalar_refs().is_empty() {
        return false;
    }
    let Some(class) = ids.classes.get(record.class_ref.as_str()) else {
        return false;
    };
    if !matches!(
        crate::classification::native_object_class(&class.name),
        crate::classification::NativeClassKind::SketchRelation(family)
            if family == record.family
    ) {
        return false;
    }
    for scalar_ref in record.scalar_refs() {
        let Some((_, scalar)) = ids.scalars.get(scalar_ref.as_str()) else {
            return false;
        };
        if scalar.feature_ref.as_deref() != Some(record.feature_ref.as_str()) {
            return false;
        }
    }
    let repeated_circle_display = repeated_circle_display_shape_valid(record, ids);
    if record.scalar_refs().len() > 3 && !repeated_circle_display {
        return false;
    }
    let scalar_operands_match = |scalar: &crate::records::FeatureInputScalar| {
        scalar
            .operands
            .iter()
            .map(|operand| (operand.kind, operand.entity_index))
            .eq(record
                .operands
                .iter()
                .map(|operand| (operand.kind, operand.entity_index)))
            || (record.family == crate::records::FeatureInputRelationFamily::CircleDiameter
                && matches!(record.operands.as_slice(), [first, _]
                    if matches!(scalar.operands.as_slice(), [candidate]
                        if candidate.kind == first.kind
                            && candidate.entity_index == first.entity_index)))
            || (repeated_circle_display
                && matches!(record.operands.as_slice(), [first]
                    if matches!(scalar.operands.as_slice(), [candidate]
                        if candidate.kind == first.kind)))
    };
    let Some((_, first)) = ids.scalars.get(record.scalar_refs()[0].as_str()) else {
        return false;
    };
    if first.offset != record.offset || !scalar_operands_match(first) {
        return false;
    }
    let mut last_operand_position = None;
    let mut detached = None;
    for scalar_ref in record.scalar_refs() {
        let Some(&(position, scalar)) = ids.scalars.get(scalar_ref.as_str()) else {
            return false;
        };
        if scalar.operands.is_empty() {
            if detached.replace((position, scalar)).is_some() {
                return false;
            }
        } else {
            if last_operand_position.is_some_and(|previous| position != previous + 1)
                || !scalar_operands_match(scalar)
            {
                return false;
            }
            last_operand_position = Some(position);
        }
    }
    let Some(last_operand_position) = last_operand_position else {
        return false;
    };
    detached.is_none_or(|(position, scalar)| {
        record.parameter_scalar_ref() == Some(scalar.id.as_str())
            && position > last_operand_position
    })
}

fn repeated_circle_display_shape_valid(
    record: &FeatureInputRelationInstance,
    ids: &RecordIds<'_>,
) -> bool {
    // A run can end with the operandless driving scalar of its dimension.
    let (run, parameter) = match record.parameter_scalar_ref() {
        Some(parameter) => match record.scalar_refs().split_last() {
            Some((last, run)) if last == parameter => match ids.scalars.get(parameter) {
                Some((_, scalar))
                    if scalar.operands.is_empty()
                        && scalar.role == crate::records::FeatureInputScalarRole::Driving =>
                {
                    (run, Some(scalar))
                }
                _ => return false,
            },
            _ => return false,
        },
        None => (record.scalar_refs(), None),
    };
    if record.family != crate::records::FeatureInputRelationFamily::CircleDiameter
        || record.display_scalar_ref().is_some()
        || run.len() < 2
        || record.operands.len() != 1
    {
        return false;
    }
    let scalar_name_value = |scalar: &FeatureInputScalar| {
        ids.names
            .get(scalar.name.as_str())
            .map(|name| name.value.as_str())
    };
    let Some((_, first)) = ids.scalars.get(run[0].as_str()) else {
        return false;
    };
    let Some(first_name) = scalar_name_value(first) else {
        return false;
    };
    if parameter.is_some_and(|parameter| scalar_name_value(parameter) != Some(first_name)) {
        return false;
    }
    let mut previous_ordinal = None;
    // Every accepted scalar has one operand, so distinct display entities are a
    // set of the accepted operand entity indices.
    let mut entity_indices = HashSet::new();
    run.iter().all(|scalar_id| {
        let Some((_, scalar)) = ids.scalars.get(scalar_id.as_str()) else {
            return false;
        };
        if previous_ordinal.is_some_and(|ordinal: u32| {
            scalar.ordinal.checked_sub(ordinal) != Some(1)
                && !(ordinal == u32::MAX && scalar.ordinal == ordinal)
        }) {
            return false;
        }
        previous_ordinal = Some(scalar.ordinal);
        let [operand] = scalar.operands.as_slice() else {
            return false;
        };
        scalar.role == crate::records::FeatureInputScalarRole::Display
            && operand.kind == record.operands[0].kind
            && scalar_name_value(scalar) == Some(first_name)
            && entity_indices.insert(operand.entity_index)
    })
}

#[cfg(test)]
mod tests;
