// SPDX-License-Identifier: Apache-2.0
//! Compressed B-rep (`156`) and compressed wire (`155`) body normalization hook.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::model::geom::{TopoBody, TopoContext};

use super::compressed::{compressed_brep_to_input, compressed_wire_to_input};
use super::input::{BodyInput, BodyLoss};

/// Converts one compressed body at `body_idx` inside `ctx` into normalized [`BodyInput`].
pub(crate) fn compressed_body_to_input(
    ctx: &TopoContext,
    body_idx: usize,
    losses: &mut Vec<BodyLoss>,
) -> Option<BodyInput> {
    match ctx.bodies.get(body_idx)? {
        TopoBody::BrepDataCompressed(body) => body
            .brep
            .as_deref()
            .map(|b| compressed_brep_to_input(b, losses)),
        TopoBody::SingleWireCompressed(body) => body
            .wire
            .as_deref()
            .map(|w| compressed_wire_to_input(w, losses)),
        TopoBody::BrepData { .. } | TopoBody::SingleWire { .. } => None,
    }
}
