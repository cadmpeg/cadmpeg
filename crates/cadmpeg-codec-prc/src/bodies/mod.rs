// SPDX-License-Identifier: Apache-2.0
//! Shared exact-body lowering from normalized plain or compressed PRC bodies
//! into neutral CADIR topology arenas.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod compress;
mod compressed;
mod compressed_geom;
pub(crate) mod curves;
pub(crate) mod input;
pub(crate) mod lift;
pub(crate) mod math;
pub(crate) mod plain;
pub(crate) mod surfaces;
#[cfg(test)]
mod tests;
pub(crate) mod topology;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::PrcLossCode;
use crate::model::geom::{TopoBody, TopoContext};

#[cfg(test)]
use input::BodyInput;
pub(crate) use input::{BodyBuildContext, BodyLoss};

/// Lowers one normalized [`BodyInput`] into `topology`, returning its minted
/// [`BodyId`] when at least one face, wire edge, or free vertex was admitted.
#[cfg(test)]
pub(crate) fn lower_body(
    ctx: &DecodeContext<'_>,
    build: &BodyBuildContext,
    input: BodyInput,
    topology: &mut Topology,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BodyId>, CodecError> {
    let mut body_losses = Vec::new();
    let res = topology::assemble_body(ctx, build, input, topology, &mut body_losses);
    for item in body_losses {
        losses.push(loss_to_note(item));
    }
    res
}

/// Where one body stands in the file.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BodySlot {
    pub(crate) stream: usize,
    pub(crate) file_structure: usize,
    pub(crate) context: usize,
    pub(crate) body: usize,
}

/// Lowers one body slot inside `topo_ctx` (plain or compressed) into
/// `topology`. Returns the body, when it has one, and the number of faces the
/// source lists for it.
pub(crate) fn lower_context_body(
    ctx: &DecodeContext<'_>,
    slot: BodySlot,
    unit_mm: f64,
    topo_ctx: &TopoContext,
    topology: &mut Topology,
    losses: &mut Vec<LossNote>,
) -> Result<(Option<BodyId>, usize), CodecError> {
    let BodySlot {
        stream: stream_index,
        file_structure: file_structure_index,
        context: context_index,
        body: body_index,
    } = slot;
    let build = BodyBuildContext {
        stream_index,
        file_structure_index,
        context_index,
        body_index,
        unit_mm,
        context_scale: topo_ctx.scale.unwrap_or(1.0),
        context_tolerance: (topo_ctx.tolerance.is_finite() && topo_ctx.tolerance > 0.0)
            .then_some(topo_ctx.tolerance),
    };
    let mut body_losses = Vec::new();
    let input = match topo_ctx.bodies.get(body_index) {
        Some(TopoBody::BrepData { .. } | TopoBody::SingleWire { .. }) => {
            plain::plain_body_to_input(topo_ctx, body_index, &mut body_losses)
        }
        Some(TopoBody::BrepDataCompressed(_) | TopoBody::SingleWireCompressed(_)) => {
            compress::compressed_body_to_input(topo_ctx, body_index, &mut body_losses)
        }
        None => None,
    };
    let Some(input) = input else {
        for item in body_losses {
            losses.push(loss_to_note(item));
        }
        return Ok((None, 0));
    };
    let faces = input.faces.len();
    let res = topology::assemble_body(ctx, &build, input, topology, &mut body_losses);
    for item in body_losses {
        losses.push(loss_to_note(item));
    }
    Ok((res?, faces))
}

fn loss_to_note(loss: BodyLoss) -> LossNote {
    match loss {
        BodyLoss::InvalidScale(msg) => PrcLossCode::GeometryContextScaleInvalid.note(msg),
        BodyLoss::CurveApproximated(msg) => PrcLossCode::GeometryCurveApproximated.note(msg),
        BodyLoss::CurveUnsupported(msg) => PrcLossCode::GeometryCurveUnsupported.note(msg),
        BodyLoss::SurfaceUnsupported(msg) => PrcLossCode::GeometrySurfaceUnsupported.note(msg),
        BodyLoss::PcurveUnsupported(msg) => PrcLossCode::GeometryPcurveUnsupported.note(msg),
        BodyLoss::FaceIncomplete(msg) => PrcLossCode::GeometryFaceIncomplete.note(msg),
        BodyLoss::LoopMalformed(msg) => PrcLossCode::GeometryLoopMalformed.note(msg),
        BodyLoss::TopologyMalformed(msg) => PrcLossCode::GeometryTopologyMalformed.note(msg),
        BodyLoss::WireAdjusted(msg) => PrcLossCode::GeometryWireAdjusted.note(msg),
    }
}
