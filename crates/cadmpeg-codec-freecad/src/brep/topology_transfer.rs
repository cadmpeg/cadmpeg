// SPDX-License-Identifier: Apache-2.0
//! `FreeCAD` adapter over [`cadmpeg_brep::topology_transfer`].

use cadmpeg_brep::topology_transfer::TopologyOccurrence;
use cadmpeg_brep::{BrepLoss, BrepPayloadRef, TransferProfile};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::brep::ShapePayloadRecord;
use crate::loss::FreecadLossCode;

fn model_id(kind: &str, parent: &str, child: &str) -> String {
    crate::native::model_id(kind, parent, child)
}

pub(crate) fn freecad_profile() -> TransferProfile<'static> {
    TransferProfile {
        model_id,
        association: crate::application_geometry::association,
        empty_shell_message: "FreeCAD shell has no faces and no wire edges",
        curve_nesting_label: "FreeCAD curve transfer nesting",
        surface_nesting_label: "FreeCAD surface transfer nesting",
        make_loss: &from_brep_loss,
    }
}

fn from_brep_loss(loss: BrepLoss) -> LossNote {
    match loss {
        BrepLoss::LocationIdentityBounded { message } => {
            FreecadLossCode::TopologyLocationIdentityBounded.note(message)
        }
        BrepLoss::RecordRepeated { message } => {
            FreecadLossCode::TopologyRecordRepeated.note(message)
        }
        BrepLoss::FaceSurfaceUnstated { message } => {
            FreecadLossCode::TopologyFaceSurfaceUnstated.note(message)
        }
        BrepLoss::NonBoundaryIncidenceRetained { message } => {
            FreecadLossCode::TopologyNonBoundaryIncidenceRetained.note(message)
        }
        BrepLoss::FaceBoundaryUnstated { message } => {
            FreecadLossCode::TopologyFaceBoundaryUnstated.note(message)
        }
        BrepLoss::ZeroAreaSeamFace { message } => {
            FreecadLossCode::TopologyZeroAreaSeamFace.note(message)
        }
        BrepLoss::PcurveLocationAmbiguous { message } => {
            FreecadLossCode::PcurveLocationAmbiguous.note(message)
        }
        BrepLoss::PcurveNotTransferred { message } => {
            FreecadLossCode::PcurveNotTransferred.note(message)
        }
        BrepLoss::FreeVertexIncidenceRetained { message } => {
            FreecadLossCode::TopologyFreeVertexIncidenceRetained.note(message)
        }
        BrepLoss::WireOwnershipRetained { message } => {
            FreecadLossCode::TopologyWireOwnershipRetained.note(message)
        }
    }
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: &ShapePayloadRecord,
    source_object: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<TopologyOccurrence>, CodecError> {
    let profile = freecad_profile();
    let payload_ref = BrepPayloadRef {
        id: &payload.id,
        property: &payload.property,
        payload: &payload.payload,
    };
    cadmpeg_brep::topology_transfer::transfer(ctx, ir, payload_ref, source_object, &profile, losses)
}

pub(crate) fn transfer_selection(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: &ShapePayloadRecord,
    source_object: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<TopologyOccurrence>, CodecError> {
    let profile = freecad_profile();
    let payload_ref = BrepPayloadRef {
        id: &payload.id,
        property: &payload.property,
        payload: &payload.payload,
    };
    cadmpeg_brep::topology_transfer::transfer_selection(
        ctx,
        ir,
        payload_ref,
        source_object,
        &profile,
        losses,
    )
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod given_up_shape_tests;

#[cfg(test)]
mod pcurve_selection_tests;

#[cfg(test)]
mod trimmed_curve_tests;

#[cfg(test)]
mod trimmed_support_tests;

#[cfg(test)]
mod unstated_face_tests;
