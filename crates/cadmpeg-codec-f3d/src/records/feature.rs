// SPDX-License-Identifier: Apache-2.0
//! Typed modeling-feature scopes, operations, and source operands.

pub(crate) mod align;
pub(crate) mod assembly;
pub(crate) mod assembly_features;
pub(crate) mod base_feature;
pub(crate) mod body_ops;
pub(crate) mod boundary_fill;
pub(crate) mod chamfer_set;
pub(crate) mod coil;
pub(crate) mod combine;
pub(crate) mod component_item;
pub(crate) mod datum_input;
pub(crate) mod deleted_members;
pub(crate) mod derived_base;
pub(crate) mod direct_face;
pub(crate) mod direction_frame;
pub(crate) mod emboss;
pub(crate) mod extrude;
pub(crate) mod fillet_set;
pub(crate) mod fixed_parameters;
pub(crate) mod form_evidence;
pub(crate) mod geometric_relationship;
pub(crate) mod hole;
pub(crate) mod input_state;
pub(crate) mod item_name;
pub(crate) mod joint_motion;
pub(crate) mod mesh_face_groups;
pub(crate) mod mesh_operation;
pub(crate) mod mesh_sources;
pub(crate) mod mesh_tessellation;
pub(crate) mod mirror;
pub(crate) mod motion_link;
pub(crate) mod new_component;
pub(crate) mod occurrence_transfer;
pub(crate) mod owner;
pub(crate) mod path_features;
pub(crate) mod patterns;
pub(crate) mod position;
pub(crate) mod primitives;
pub(crate) mod rib;
pub(crate) mod scope;
pub(crate) mod scope_joint;
pub(crate) mod scope_layout;
pub(crate) mod sheet_metal;
pub(crate) mod silhouette_split;
pub(crate) mod split_face;
pub(crate) mod surface_ops;
pub(crate) mod swept_selection;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
pub(crate) mod thread;
pub(crate) mod timeline_group;
pub(crate) mod unstitch;
pub(crate) mod work_axes;
pub(crate) mod work_geometry;
