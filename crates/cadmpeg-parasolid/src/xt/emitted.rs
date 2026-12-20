// SPDX-License-Identifier: Apache-2.0
//! Record readers and B-rep projection passes that host decodes share.
//!
//! [`project`] holds the B-rep projection chain and its completion passes.
//! [`carrier`], [`spline`], [`topology`], [`attribute`], and [`entity`] read
//! the records that these passes use. [`replay_solves`] keeps the exact
//! solves that the decodes of the saved states of one site share.

pub mod attribute;
pub(crate) mod blend_fit;
pub(crate) mod blend_surface;
pub mod carrier;
pub(crate) mod chart_refine;
pub mod entity;
pub mod evaluate;
pub mod fit;
pub mod inverse_cache;
pub mod lane_refusal;
pub mod pole_hull;
pub mod project;
pub mod replay_solves;
pub mod spline;
pub(crate) mod support;
pub mod topology;
