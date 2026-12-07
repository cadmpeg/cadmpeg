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
use cadmpeg_parasolid::records::PrimaryRecords;

use crate::brep::attrib::NativeIdentity;
use crate::brep::graph::{decode_records_with_solves, Brep, DroppedRecord};
use crate::brep::replay_solves::ReplaySolves;
use crate::container::Section;
use crate::loss::SldprtLossCode;

/// The records of one stored state.
pub(crate) struct DecodedState {
    pub(crate) geometry: Topology,
    pub(crate) bodies: Vec<BodyId>,
    pub(crate) faces: Vec<NativeIdentity<FaceId>>,
    pub(crate) body_identities: Vec<NativeIdentity<BodyId>>,
    /// The exactness of the records. A replayed transmit is no file
    /// location, so the records have no provenance.
    pub(crate) annotations: Annotations,
    pub(crate) losses: Vec<LossNote>,
}

/// Decode the transmit that `records` frames, a state of the partition site
/// `section`, with the ids of the site's current records: qualified by
/// `qualifier` where the site is not the active one. A transmit that does not
/// decode gives the reason.
pub(crate) fn decode_state(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    qualifier: Option<&str>,
    records: &PrimaryRecords<'_>,
    solves: &ReplaySolves,
) -> Result<Result<DecodedState, String>, CodecError> {
    solves.next_state();
    let header = match crate::parasolid::stream_header(records.source()) {
        Ok(Some(header)) => header,
        Ok(None) => return Ok(Err("the state transmit has no header".to_owned())),
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => return Ok(Err(error.to_string())),
    };
    let mut brep = match decode_records_with_solves(
        ctx,
        records,
        &header,
        section.source_stream(),
        Some(solves),
    ) {
        Ok(brep) => brep,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => return Ok(Err(error.to_string())),
    };
    if let Some(site) = qualifier {
        brep.qualify_ids(site)?;
    }
    super::bind_opaque_geometry(&mut brep, &section.native_id());
    state_records(brep)
}

fn state_records(mut brep: Brep) -> Result<Result<DecodedState, String>, CodecError> {
    if brep.bodies.is_empty()
        && (!brep.dropped.is_empty()
            || brep.losses.iter().any(|loss| {
                loss.code == SldprtLossCode::GeometryMeshBodyNotTransferred.kind()
                    || loss.code == SldprtLossCode::TopologyOwnershipWithheld.kind()
            }))
    {
        return Ok(Err("the state has no readable body".to_owned()));
    }
    for record in &mut brep.dropped {
        if let DroppedRecord::GivenUp { at, .. } = record {
            *at = None;
        }
    }
    let mut losses = brep.take_losses()?;
    super::append_topology_record_losses(&brep.stats, &mut losses);
    for loss in &mut losses {
        loss.provenance = None;
    }
    let mut annotations = std::mem::take(&mut brep.annotations);
    annotations.retain_provenance(|_| false);
    Ok(Ok(DecodedState {
        bodies: brep.bodies.iter().map(|body| body.id.clone()).collect(),
        faces: std::mem::take(&mut brep.native_face_identities),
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
    }))
}

#[cfg(test)]
mod tests;
