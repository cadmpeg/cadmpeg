// SPDX-License-Identifier: Apache-2.0
//! The native arenas of a Fusion model: how each is stored, read, and kept with
//! a model that is written back over its source file.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::{parallelism, Schedule};
use cadmpeg_ir::{CadIr, NativeConvertError, NativeNamespace};
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::history::{
    store_bulletin_boards, store_delta_states, store_entity_changes, store_histories,
    store_history_records,
};
use super::F3dNative;
use crate::records::{
    dimension_locus_arenas::{DesignDimensionLocusPairs, DesignDimensionNullLocusPairs},
    dimension_null_locus_wire,
    dimensions::DesignDimensionLocusPair,
};

type Store = fn(
    &F3dNative,
    &DecodeContext<'_>,
    &mut NativeNamespace,
    &str,
) -> Result<(), NativeConvertError>;
type Assign = Box<dyn FnOnce(&mut F3dNative) + Send>;
pub(super) type Read = fn(
    &DecodeContext<'_>,
    &NativeNamespace,
    Option<&mut Vec<String>>,
) -> Result<Assign, NativeConvertError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retention {
    /// The records stay in a compacted document.
    Kept,
    /// The source file states the records, and the model can link to them. A
    /// compacted document keeps the linked ones.
    Linked,
    /// The source file states the records, and the model links to none of them.
    SourceOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trait {
    /// Compaction leaves out only the records of the root document and the
    /// design row in which a member states itself.
    RootOnly,
    /// The projection of a standalone document reads the arena.
    UntilStandalone,
    /// The projection of an archive member reads the arena.
    UntilArchive,
    /// Validation of a compacted document reads the arena.
    Validated,
}

pub(super) struct Arena {
    pub(super) name: &'static str,
    pub(super) store: Store,
    /// None for the arenas that the model holds inside `asm_histories`.
    pub(super) read: Option<Read>,
    /// Adds the records that only the second model holds.
    pub(super) merge: fn(&mut F3dNative, &F3dNative),
    retention: Retention,
    traits: &'static [Trait],
}

/// The records of one arena as a field of [`F3dNative`].
pub(super) trait ArenaTable: Sized {
    type Row: Clone;
    /// The record that the arena holds.
    type Stored: DeserializeOwned + Send;

    fn rows(&self) -> &[Self::Row];
    fn rows_mut(&mut self) -> &mut Vec<Self::Row>;
    fn from_stored(stored: Vec<Self::Stored>) -> Result<Self, NativeConvertError>;
    fn store(
        &self,
        ctx: &DecodeContext<'_>,
        namespace: &mut NativeNamespace,
        name: &str,
    ) -> Result<(), NativeConvertError>;
}

impl<T: Clone + Serialize + DeserializeOwned + Send + Sync> ArenaTable for Vec<T> {
    type Row = T;
    type Stored = T;

    fn rows(&self) -> &[T] {
        self
    }

    fn rows_mut(&mut self) -> &mut Vec<T> {
        self
    }

    fn from_stored(stored: Vec<T>) -> Result<Self, NativeConvertError> {
        Ok(stored)
    }

    fn store(
        &self,
        ctx: &DecodeContext<'_>,
        namespace: &mut NativeNamespace,
        name: &str,
    ) -> Result<(), NativeConvertError> {
        store_rows(ctx, namespace, name, self)
    }
}

impl ArenaTable for DesignDimensionLocusPairs {
    type Row = DesignDimensionLocusPair;
    type Stored = DesignDimensionLocusPair;

    fn rows(&self) -> &[Self::Row] {
        self
    }

    fn rows_mut(&mut self) -> &mut Vec<Self::Row> {
        self.pairs_mut()
    }

    fn from_stored(stored: Vec<Self::Stored>) -> Result<Self, NativeConvertError> {
        Self::try_from(stored).map_err(NativeConvertError::InvalidCollection)
    }

    fn store(
        &self,
        ctx: &DecodeContext<'_>,
        namespace: &mut NativeNamespace,
        name: &str,
    ) -> Result<(), NativeConvertError> {
        store_rows(ctx, namespace, name, self)
    }
}

impl ArenaTable for DesignDimensionNullLocusPairs {
    type Row = DesignDimensionLocusPair;
    type Stored = dimension_null_locus_wire::Entry;

    fn rows(&self) -> &[Self::Row] {
        self
    }

    fn rows_mut(&mut self) -> &mut Vec<Self::Row> {
        self.pairs_mut()
    }

    fn from_stored(stored: Vec<Self::Stored>) -> Result<Self, NativeConvertError> {
        Self::try_from(stored).map_err(NativeConvertError::InvalidCollection)
    }

    fn store(
        &self,
        ctx: &DecodeContext<'_>,
        namespace: &mut NativeNamespace,
        name: &str,
    ) -> Result<(), NativeConvertError> {
        let wires = self
            .iter()
            .map(dimension_null_locus_wire::BorrowedWire::from);
        namespace.set_arena_from(ctx, name, wires)
    }
}

fn store_rows<T: Serialize + Sync>(
    ctx: &DecodeContext<'_>,
    namespace: &mut NativeNamespace,
    name: &str,
    rows: &[T],
) -> Result<(), NativeConvertError> {
    const BATCH: usize = 256;
    const TWO_BATCHES: usize = 2 * BATCH;
    let batch = if rows.len() < TWO_BATCHES { 1 } else { BATCH };
    namespace.set_arena_forked(ctx, Schedule::at_once(parallelism()), name, rows, batch)
}

/// Takes the rows of `source` when `target` has none.
fn adopt<T: ArenaTable>(target: &mut T, source: &T) {
    if target.rows().is_empty() {
        target.rows_mut().extend_from_slice(source.rows());
    }
}

/// Adds the rows of `source` whose identifier `target` does not hold. The rows
/// that both hold take the order of `source`.
fn merge_by_id<T: ArenaTable>(target: &mut T, source: &T, id: impl Fn(&T::Row) -> &str) {
    if target.rows().is_empty() || source.rows().is_empty() {
        return adopt(target, source);
    }
    let target = target.rows_mut();
    let mut by_id: std::collections::BTreeMap<String, T::Row> = target
        .drain(..)
        .map(|row| (id(&row).to_owned(), row))
        .collect();
    for row in source.rows() {
        let held = by_id.remove(id(row));
        target.push(held.unwrap_or_else(|| row.clone()));
    }
    target.extend(by_id.into_values());
}

pub(super) fn read_rows<T: DeserializeOwned + Send>(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
    name: &str,
    skipped: Option<&mut Vec<String>>,
) -> Result<Vec<T>, NativeConvertError> {
    if skipped.is_none() {
        return namespace.arena_as_for_decode_par(ctx, name);
    }
    collect_rows(
        ctx,
        name,
        namespace.arena_iter_as_for_decode(ctx, name),
        skipped,
    )
}

/// The records of `rows`. A record that does not convert is named in `skipped`,
/// or refuses the arena without it.
pub(super) fn collect_rows<T>(
    ctx: &DecodeContext<'_>,
    name: &str,
    rows: impl Iterator<Item = Result<T, NativeConvertError>>,
    mut skipped: Option<&mut Vec<String>>,
) -> Result<Vec<T>, NativeConvertError> {
    let mut records = Vec::new();
    for row in rows {
        match (row, skipped.as_deref_mut()) {
            (Ok(record), _) => records.push(record),
            (Err(error), Some(skipped)) if ctx.resource_refusal().is_none() => {
                skipped.push(format!("{name}: {error}"));
            }
            (Err(error), _) => return Err(error),
        }
    }
    Ok(records)
}

fn read_table<T: ArenaTable + Send + 'static>(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
    name: &str,
    skipped: Option<&mut Vec<String>>,
    field: fn(&mut F3dNative) -> &mut T,
) -> Result<Assign, NativeConvertError> {
    let table = T::from_stored(read_rows(ctx, namespace, name, skipped)?)?;
    Ok(Box::new(move |native| *field(native) = table))
}

macro_rules! store {
    ($name:ident table) => {
        |native, ctx, namespace, name| ArenaTable::store(&native.$name, ctx, namespace, name)
    };
    ($name:ident optional) => {
        |native, ctx, namespace, name| match native.$name.as_slice() {
            [] if !namespace.arenas().contains_key(name) => Ok(()),
            rows => store_rows(ctx, namespace, name, rows),
        }
    };
    ($name:ident $kind:ident($store:expr)) => {
        $store
    };
}

macro_rules! read {
    ($name:ident apart $store:tt) => {
        None
    };
    ($name:ident $($kind:tt)+) => {
        Some(|ctx, namespace, skipped| {
            read_table(ctx, namespace, stringify!($name), skipped, |native| {
                &mut native.$name
            })
        })
    };
}

macro_rules! retention {
    (kept) => {
        Retention::Kept
    };
    (linked $id:tt) => {
        Retention::Linked
    };
    (source_only) => {
        Retention::SourceOnly
    };
}

macro_rules! merge {
    ($name:ident linked($id:expr); $($kind:tt)+) => {
        |target, source| merge_by_id(&mut target.$name, &source.$name, $id)
    };
    ($name:ident source_only; optional) => {
        |target, source| adopt(&mut target.$name, &source.$name)
    };
    ($name:ident source_only; table) => {
        |target, source| adopt(&mut target.$name, &source.$name)
    };
    ($name:ident $($rest:tt)+) => {
        |_, _| {}
    };
}

macro_rules! arenas {
    ($(
        $name:ident: $kind:ident $(($store:expr))?, $retention:ident $(($id:expr))? $(, $trait:ident)*;
    )+) => {
        /// The native arenas in name order.
        pub const F3D_ARENA_NAMES: &[&str] = &[$(stringify!($name)),+];

        pub(super) const ARENAS: &[Arena] = &[$(
            Arena {
                name: stringify!($name),
                store: store!($name $kind $(($store))?),
                read: read!($name $kind $(($store))?),
                merge: merge!($name $retention $(($id))?; $kind $(($store))?),
                retention: retention!($retention $(($id))?),
                traits: &[$(Trait::$trait),*],
            },
        )+];
    };
}

// `table`: a field of `F3dNative` holds the records. `optional`: a table that
// adds no arena without records. `stored_by`: the field has its own writer.
// `apart`: the records are inside `asm_histories`.
arenas! {
    act_component_links: table, source_only;
    act_entities: table, source_only;
    act_guids: table, source_only;
    act_registry_channels: table, source_only;
    act_table_references: table, source_only;
    asm_bulletin_boards: apart(store_bulletin_boards), source_only;
    asm_delta_states: apart(store_delta_states), kept;
    asm_entity_changes: apart(store_entity_changes), source_only;
    asm_face_boundaries: table, source_only;
    asm_histories: stored_by(store_histories), kept, Validated;
    asm_history_records: apart(store_history_records), source_only;
    body_native_keys: table, kept;
    body_visibilities: table, source_only, RootOnly, UntilStandalone;
    cam_operation_definitions: optional, source_only;
    cam_operations: optional, linked(|r| r.id.as_str());
    cam_parameters: optional, source_only;
    cam_setup_definitions: optional, source_only;
    cam_setups: optional, linked(|r| r.id.as_str());
    cam_tool_definitions: optional, source_only;
    cam_tool_documents: optional, source_only;
    cam_tools: optional, linked(|r| r.id.as_str());
    construction_recipes: table, kept, Validated;
    creation_timestamps: table, source_only, RootOnly;
    derived_references: table, source_only;
    design_body_bindings: table, source_only, UntilArchive;
    design_body_bounds: table, source_only;
    design_body_members: table, kept;
    design_body_recipe_operands: table, source_only, UntilArchive;
    design_body_reference_tails: table, source_only;
    design_canvas_images: table, linked(|r| &r.id);
    design_component_naming_spaces: table, source_only, UntilStandalone;
    design_component_occurrences: table, linked(|r| &r.id);
    design_component_paths: table, source_only;
    design_configurations: table, kept, Validated;
    design_construction_operand_groups: table, source_only, UntilArchive;
    design_construction_operand_identities: table, source_only;
    design_decal_images: table, linked(|r| &r.id);
    design_derived_contexts: table, linked(|r| &r.id);
    design_dimension_annotation_frames: table, linked(|r| &r.id);
    design_dimension_locus_groups: table, linked(|r| &r.id), Validated;
    design_dimension_locus_pairs: table, linked(|r| &r.id), Validated;
    design_dimension_null_locus_pairs: table, linked(|r| &r.id), Validated;
    design_dimension_presentation_frames: table, linked(|r| &r.id);
    design_dimension_recipe_records: table, source_only, UntilArchive;
    design_edge_identity_operands: table, source_only, UntilArchive;
    design_edge_operands: table, source_only, UntilArchive;
    design_edge_treatment_vertex_operands: table, source_only, UntilArchive;
    design_entity_headers: table, kept, Validated;
    design_entity_selection_operands: table, source_only, UntilArchive;
    design_extrude_selection_groups: table, source_only;
    design_extrude_selection_members: table, source_only;
    design_face_operands: table, source_only, UntilArchive;
    design_face_source_groups: table, kept, Validated;
    design_feature_timelines: table, linked(|r| r.id());
    design_fillet_radius_groups: table, source_only, UntilArchive;
    design_hidden_occurrences: table, source_only;
    design_inline_meshes: table, linked(|r| &r.id);
    design_intent_failures: table, kept, Validated;
    design_joint_motions: table, source_only, UntilArchive;
    design_loft_legacy_body_carriers: table, source_only;
    design_material_assignments: table, source_only;
    design_mesh_features: table, linked(|r| &r.id);
    design_new_components: table, linked(|r| &r.id);
    design_parameter_companions: table, kept, Validated;
    design_parameter_owners: table, kept, Validated;
    design_parameter_scopes: table, kept, Validated;
    design_parameters: table, kept, Validated;
    design_placement_constructions: table, source_only, UntilArchive;
    design_profile_curve_selections: table, source_only, UntilArchive;
    design_record_headers: table, kept, Validated;
    design_sheet_metal_settings: table, linked(|r| r.id());
    design_sketch_placements: table, linked(|r| &r.id), Validated;
    design_surface_trim_operations: table, source_only, UntilArchive;
    design_timeline_groups: table, source_only, UntilArchive;
    design_types: table, kept, Validated;
    display_poses: table, source_only, UntilStandalone;
    edge_continuities: table, source_only, RootOnly;
    edge_ownerships: table, source_only, RootOnly;
    face_native_keys: table, source_only;
    face_sidedness: table, source_only, RootOnly;
    lost_edge_references: table, source_only, RootOnly;
    mesh_surface_sentinels: table, source_only, RootOnly;
    persistent_design_links: table, kept, Validated;
    persistent_references: table, source_only, RootOnly;
    persistent_subentity_tags: table, kept, Validated;
    sketch_curve_identities: table, kept, Validated;
    sketch_curve_links: table, source_only, RootOnly;
    sketch_derivations: table, source_only, UntilArchive;
    sketch_geometry_groups: table, source_only;
    sketch_points: table, kept, Validated;
    sketch_relations: table, kept, Validated;
    sketch_surfaces: table, linked(|r| &r.id), Validated;
    sketch_texts: table, kept;
    tolerant_coedge_parameters: table, source_only, RootOnly;
    tolerant_edge_tails: table, source_only, RootOnly;
    tolerant_vertex_tails: table, source_only, RootOnly;
    transform_hints: table, source_only, RootOnly;
    vertex_ownerships: table, source_only, RootOnly;
    wire_topologies: table, source_only, RootOnly;
    xref_designs: table, source_only, RootOnly, UntilStandalone;
    xref_references: table, linked(|r| &r.id);
}

fn arena(name: &str) -> Option<&'static Arena> {
    let at = F3D_ARENA_NAMES.binary_search(&name).ok()?;
    ARENAS.get(at)
}

fn has_trait(name: &str, wanted: &[Trait]) -> bool {
    arena(name).is_some_and(|arena| arena.traits.iter().any(|held| wanted.contains(held)))
}

impl F3dNative {
    pub fn is_compacted_validation_arena(name: &str) -> bool {
        has_trait(name, &[Trait::Validated])
    }

    pub fn is_standalone_only_source_backed(name: &str) -> bool {
        has_trait(name, &[Trait::RootOnly])
    }

    pub fn is_source_backed_arena(name: &str) -> bool {
        arena(name).is_some_and(|arena| arena.retention != Retention::Kept)
    }

    pub fn is_never_linked_source_backed(name: &str) -> bool {
        arena(name).is_some_and(|arena| arena.retention == Retention::SourceOnly)
    }

    pub fn kept_until_standalone_compact(name: &str) -> bool {
        has_trait(name, &[Trait::UntilStandalone])
    }

    pub fn kept_until_f3z_compact(name: &str) -> bool {
        has_trait(
            name,
            &[Trait::RootOnly, Trait::UntilStandalone, Trait::UntilArchive],
        )
    }

    pub fn is_namespace_compacted(namespace: &NativeNamespace) -> bool {
        !namespace.arenas().iter().any(|(name, records)| {
            let name = name.as_str();
            Self::is_never_linked_source_backed(name)
                && records.iter().any(|record| {
                    !Self::is_standalone_only_source_backed(name)
                        || crate::ids::is_root_identity(record.id())
                })
        })
    }

    /// Whether `namespace` is without the records that compaction leaves out of
    /// `baseline`, which holds `stated`.
    pub fn is_source_image_compacted(
        baseline: &CadIr,
        stated: &NativeNamespace,
        namespace: &NativeNamespace,
    ) -> bool {
        if !Self::is_namespace_compacted(namespace) {
            return false;
        }
        if !Self::is_namespace_compacted(stated) {
            return true;
        }
        let linked =
            cadmpeg_ir::native_refs::targets(&baseline.model, &baseline.design, &baseline.process);
        let ids = |namespace: &'_ NativeNamespace| {
            namespace
                .arenas()
                .iter()
                .filter(|(name, _)| Self::is_source_backed_arena(name.as_str()))
                .flat_map(|(_, records)| records.iter().map(|record| record.id().to_owned()))
                .collect::<std::collections::HashSet<_>>()
        };
        let mut left_out = ids(stated);
        left_out.retain(|id| !linked.contains(id.as_str()));
        !left_out.is_empty() && left_out.is_disjoint(&ids(namespace))
    }

    pub fn merge_missing_source_backed(&mut self, baseline: &Self) {
        for arena in ARENAS {
            (arena.merge)(self, baseline);
        }
    }
}

#[cfg(test)]
mod tests;
