// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

pub(super) mod body_selection;
mod direct_face;
mod extrude_fallbacks;
mod loft;
mod parameter_cycles;
mod pattern;
mod reverse_normal;
mod revolve_axis_candidates;
mod spatial_profiles;
mod timeline;
mod treatments;
