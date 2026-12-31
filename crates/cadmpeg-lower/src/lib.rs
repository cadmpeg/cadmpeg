// SPDX-License-Identifier: Apache-2.0
//! Lowering of a neutral CAD model to what a target format can state.
//!
//! A writer knows what its format can express. This crate holds the reasoning
//! that every writer must agree on: what a missing construct costs the rest of
//! the model, and how geometry is restated without a change of shape. It reads
//! `cadmpeg-ir`, depends on no codec, and no decoder depends on it.

pub mod capacity;
pub mod curve_fits;
pub mod edge_ranges;
pub mod edge_recovery;
pub mod edits;
pub mod freeze;
pub mod joined_knots;
pub mod lowering;
pub mod parameter_line;
pub mod parameter_table;
pub mod placed_bodies;
pub mod point_uses;
pub mod record_edits;
pub mod revolved_trace;
pub mod solved_carriers;
pub mod solved_form_pcurves;
pub mod subset_lowering;
pub mod use_intervals;
