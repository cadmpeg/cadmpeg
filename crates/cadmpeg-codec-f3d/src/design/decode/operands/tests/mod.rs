// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod construction;
mod construction_candidates;
mod face_sources;
mod fixed_fillet_retention;
mod hole_locations;
mod recipe_structures;
mod recipes;
mod registered_split_face_bounds;
mod selection;
mod split_groups;
mod tail_marker;
mod typed_profile;
mod work_plane_references;
mod work_plane_selections;
mod work_point;

mod body_recipes;
mod body_target_groups;
mod loft_point_groups;
mod past_datum_faces;
mod slotted_face_targets;

mod construction_paths;

mod multiple_profiles;
mod point_data_references;
mod text_selections;

pub(super) fn compact_identity(sketch: u64, point: u64) -> Vec<u8> {
    let mut identity = vec![0; 10];
    identity.extend_from_slice(&sketch.to_le_bytes());
    identity.extend_from_slice(&point.to_le_bytes());
    identity
}
