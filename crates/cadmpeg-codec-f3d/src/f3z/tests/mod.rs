// SPDX-License-Identifier: Apache-2.0
//! F3Z merge and archive tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

mod archive;
mod component_insert;
mod fidelity;
mod layers;
mod recovery;
mod sketches;

mod work_axes;
