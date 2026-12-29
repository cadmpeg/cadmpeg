// SPDX-License-Identifier: Apache-2.0
//! Parse Design metadata and bulk-stream byte frames by domain.

mod assembly;
pub(crate) mod body;
pub(crate) mod body_consumers;
mod body_recipe_table;
pub(crate) mod body_reference_tails;
pub(crate) mod canvas;
pub(crate) mod component_bodies;
pub(crate) mod component_contexts;
pub(crate) mod component_items;
pub(crate) mod component_properties;
pub(crate) mod components;
pub(crate) mod configuration_root;
pub(crate) mod decal;
pub(crate) mod deleted_members;
pub(crate) mod derived_base;
pub(crate) mod derived_context;
pub(crate) mod dimension_frames;
mod entity_offsets;
pub(crate) mod external_derive;
pub(crate) mod hidden_occurrences;
pub(crate) mod image;
pub(crate) mod inline_mesh;
mod item_tail;
pub(crate) mod joint_motion;
pub(crate) mod mesh;
pub(crate) mod mesh_operations;
pub(crate) mod meta;
pub(crate) mod new_component;
pub(crate) mod occurrence_path;
pub(crate) mod operands;
pub(crate) mod own_reference;
pub(crate) mod parameters;
mod patch;
pub(crate) mod placement_construction;
pub(crate) mod presentation;
pub(crate) mod record;
pub(crate) mod removed_occurrences;
pub(crate) mod scope_tables;
pub(crate) mod scopes;
mod sheet_metal_rule_record;
pub(crate) mod sheet_metal_settings;
pub(crate) mod sketch;
pub(crate) mod sketch_component_place;
pub(crate) mod sketch_derivations;
pub(crate) mod sketch_owners;
pub(crate) mod surface_trim;
pub(crate) mod text;
pub(crate) mod timeline_group;
pub(crate) mod units;
pub(crate) mod up_axis;

pub(super) struct SliceCache<V> {
    entry: Option<(usize, usize, u64, V)>,
}

impl<V> SliceCache<V> {
    pub(super) const fn new() -> Self {
        Self { entry: None }
    }

    pub(super) fn with<T, R>(
        &mut self,
        items: &[T],
        fingerprint: impl FnOnce(&[T]) -> u64,
        build: impl FnOnce() -> V,
        read: impl FnOnce(&mut V) -> R,
    ) -> R {
        let key = (items.as_ptr().addr(), items.len(), fingerprint(items));
        let matches = self
            .entry
            .as_ref()
            .is_some_and(|(ptr, len, hash, _)| (*ptr, *len, *hash) == key);
        if !matches {
            self.entry = Some((key.0, key.1, key.2, build()));
        }
        read(&mut self.entry.as_mut().expect("cache populated").3)
    }
}

pub(super) fn decode_design_bulk_streams(
    scan: &crate::container::ContainerScan<'_>,
    mut visit: impl FnMut(usize, &str, &[u8]) -> Result<(), cadmpeg_core::CodecError>,
) -> Result<(), cadmpeg_core::CodecError> {
    for (entry_ordinal, entry) in scan.entries.iter().enumerate().filter(|(_, entry)| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        visit(entry_ordinal, &entry.name, scan.entry_bytes(&entry.name)?)?;
    }
    Ok(())
}
