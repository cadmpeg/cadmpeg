// SPDX-License-Identifier: Apache-2.0
//! Semantic-writer unit tests.

use crate::SldprtCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
mod anonymous_metadata;
mod capacity;
pub(crate) mod configuration_carriers;
mod digests;
mod edit_refusals;
mod flex_history;
mod foreign_carriers;
mod helix_surfaces;
mod history_names;
mod history_notes;
mod lane_members;
mod metadata_members;
mod normalization;
mod nurbs_edges;
mod parameters_extrude;
mod partial_writes;
mod patterns_history;
mod placed_constructions;
mod record_losses;
mod reductions;
mod reemitted_lanes;
mod round_trip;
mod sketch_tessellation;
mod swobjects;
mod targets;
mod thicken_reference;
mod unbakeable_placements;
mod vertex_records;

/// The losses that planning a write of `ir` reports.
fn plan_losses(ir: &cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    SldprtCodec
        .plan(EncodeInput::new(ir, None))
        .unwrap()
        .report()
        .losses
        .clone()
}

/// The first loss of the local code `code`.
fn loss<'a>(
    losses: &'a [cadmpeg_ir::report::loss::LossNote],
    code: &str,
) -> Option<&'a cadmpeg_ir::report::loss::LossNote> {
    losses.iter().find(|loss| loss.code.local_code() == code)
}
