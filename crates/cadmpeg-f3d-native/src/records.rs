// SPDX-License-Identifier: Apache-2.0
//! Fusion parametric-design records and links to the solved B-rep.

#![deny(clippy::disallowed_methods)]

#[macro_use]
mod identity_rewrite;

/// The base type of every data model object, as the writer spells it. Readers
/// compare type GUIDs without regard to case.
pub const DATA_MODEL_BASE_TYPE_GUID: &str = "CB844AB6-240D-4fc9-9C9F-3679DC896D6F";

pub const DESIGN_LENGTH_TO_MILLIMETRE: f64 =
    cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;

pub mod act;
pub mod bodies;
pub mod body_ownership;
pub mod body_reference_tail;
pub mod cam;
pub mod canvas;
pub mod component_path;
pub mod configuration;
pub mod decal;
pub mod design_intent;
pub mod dimension_locus_arenas;
pub mod dimension_null_locus_wire;
pub mod dimensions;
pub mod entity_header;
pub mod feature;
mod frame_chain;
pub mod hidden_occurrences;
pub mod identity;
pub mod inline_mesh;
pub mod mesh;
pub mod parameters;
pub mod placement_construction;
pub mod presentation;
pub mod recipes;
pub mod references;
pub mod scene;
pub mod serde_column;
pub mod sheet_metal_settings;
pub mod sketch_geometry;
pub mod sketch_links;
pub mod sketch_placement;
pub mod sketch_relations;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
pub mod topology;
pub mod xref;
