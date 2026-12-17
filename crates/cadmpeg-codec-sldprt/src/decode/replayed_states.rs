// SPDX-License-Identifier: Apache-2.0
//! The decode of one stored state of a partition site: the partition
//! transmit that the replay of the site's Deltas stream writes for a mark
//! (`docs/formats/sldprt.md` §3.4), decoded as the site's
//! current state is.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::brep::attrib::NativeIdentity;
use crate::brep::site::Brep;
use crate::brep::xt_host::{decode_written_with_solves, WrittenDecode};
use crate::container::Section;
use crate::loss::SldprtLossCode;
use cadmpeg_parasolid::deltas::replay::Written;
use cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves;

/// The records of one stored state.
pub(crate) struct DecodedState {
    pub(crate) geometry: Topology,
    pub(crate) bodies: Vec<BodyId>,
    pub(crate) faces: Vec<NativeIdentity<FaceId>>,
    pub(crate) merged_faces: Vec<NativeIdentity<FaceId>>,
    pub(crate) body_identities: Vec<NativeIdentity<BodyId>>,
    /// The exactness of the records. A replayed transmit is no file
    /// location, so the records have no provenance.
    pub(crate) annotations: Annotations,
    pub(crate) losses: Vec<LossNote>,
}

/// Result of decoding one written state transmit.
pub(crate) enum WrittenState {
    /// Written transmit reframed cleanly.
    State(Result<Box<DecodedState>, String>),
    /// Written transmit failed reframing.
    Reframe,
}

/// Decode a written state transmit, dropping `written` as soon as the XT
/// driver finishes parsing it so the raw transmit bytes do not stay resident
/// during boundary completion.
pub(crate) fn decode_written_state(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    qualifier: Option<&str>,
    written: Written,
    solves: &ReplaySolves,
) -> Result<WrittenState, CodecError> {
    let _active_state = solves.begin_state();
    let brep = match decode_written_with_solves(ctx, written, section.source_stream(), solves)? {
        WrittenDecode::Decoded(Ok(brep)) => *brep,
        WrittenDecode::Decoded(Err(reason)) => return Ok(WrittenState::State(Err(reason))),
        WrittenDecode::Reframe => return Ok(WrittenState::Reframe),
    };
    Ok(WrittenState::State(
        finish_decoded_state(ctx, section, qualifier, brep)?.map(Box::new),
    ))
}

fn finish_decoded_state(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    qualifier: Option<&str>,
    mut brep: Brep,
) -> Result<Result<DecodedState, String>, CodecError> {
    if let Some(site) = qualifier {
        brep.qualify_ids(ctx, site)?;
    }
    super::bind_opaque_geometry(&mut brep, &section.native_id());
    Ok(state_records(brep))
}

fn state_records(mut brep: Brep) -> Result<DecodedState, String> {
    if brep.bodies.is_empty()
        && (!brep.given_up.is_empty()
            || brep.losses.iter().any(|loss| {
                loss.code == SldprtLossCode::GeometryMeshBodyNotTransferred.kind()
                    || loss.code == SldprtLossCode::TopologyOwnershipWithheld.kind()
            }))
    {
        return Err("the state has no readable body".to_owned());
    }
    let mut losses = brep.take_losses();
    losses.extend(brep.given_up.iter().map(GivenUpPart::loss));
    super::append_topology_record_losses(&brep.stats, &mut losses);
    for loss in &mut losses {
        loss.provenance = None;
    }
    let mut annotations = std::mem::take(&mut brep.annotations);
    annotations.retain_provenance(|_| false);
    Ok(DecodedState {
        bodies: brep.bodies.iter().map(|body| body.id.clone()).collect(),
        faces: std::mem::take(&mut brep.native_face_identities),
        merged_faces: std::mem::take(&mut brep.native_merged_face_identities),
        body_identities: std::mem::take(&mut brep.native_body_identities),
        annotations,
        losses,
        geometry: Topology {
            bodies: brep.bodies,
            regions: brep.regions,
            shells: brep.shells,
            faces: brep.faces,
            loops: brep.loops,
            coedges: brep.coedges,
            edges: brep.edges,
            vertices: brep.vertices,
            points: brep.points,
            surfaces: brep.surfaces,
            procedural_surfaces: brep.procedural_surfaces,
            curves: brep.curves,
            procedural_curves: brep.procedural_curves,
            pcurves: brep.pcurves,
            ..Topology::default()
        },
    })
}

#[cfg(test)]
mod tests;
