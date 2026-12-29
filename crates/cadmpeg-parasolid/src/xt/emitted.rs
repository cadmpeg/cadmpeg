// SPDX-License-Identifier: Apache-2.0
//! Record readers and B-rep projection passes that host decodes share.
//!
//! [`project`] holds the B-rep projection chain and its completion passes.
//! [`carrier`], [`spline`], and [`topology`] read the records that these
//! passes use. [`replay_solves`] keeps the exact solves that the decodes of
//! the saved states of one site share.

pub(crate) mod blend_fit;
mod blend_patches;
pub(crate) mod blend_surface;
pub mod carrier;
pub(crate) mod chart_refine;
pub mod evaluate;
pub mod fit;
pub mod inverse_cache;
pub mod lane_refusal;
pub(crate) mod polar_fit;
pub mod project;
pub mod replay_solves;
mod spine_samples;
pub mod spline;
pub(crate) mod support;
pub mod topology;
