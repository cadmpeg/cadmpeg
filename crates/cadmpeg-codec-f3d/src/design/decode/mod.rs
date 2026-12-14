// SPDX-License-Identifier: Apache-2.0
//! Parse Design metadata and bulk-stream byte frames by domain.

mod assembly;
pub(crate) mod body;
pub(crate) mod body_consumers;
pub(crate) mod body_reference_tails;
pub(crate) mod canvas;
pub(crate) mod component_bodies;
pub(crate) mod components;
pub(crate) mod configuration_root;
pub(crate) mod decal;
pub(crate) mod deleted_members;
pub(crate) mod derived_base;
pub(crate) mod dimension_frames;
pub(crate) mod external_derive;
pub(crate) mod hidden_occurrences;
mod image;
pub(crate) mod joint_motion;
pub(crate) mod mesh;
pub(crate) mod mesh_operations;
pub(crate) mod meta;
pub(crate) mod new_component;
pub(crate) mod operands;
pub(crate) mod parameters;
mod patch;
pub(crate) mod placement_construction;
pub(crate) mod presentation;
pub(crate) mod record;
pub(crate) mod scopes;
pub(crate) mod sheet_metal_settings;
pub(crate) mod sketch;
pub(crate) mod sketch_derivations;
pub(crate) mod sketch_owners;
pub(crate) mod surface_trim;
pub(crate) mod text;
pub(crate) mod timeline_group;
pub(crate) mod units;
pub(crate) mod up_axis;
