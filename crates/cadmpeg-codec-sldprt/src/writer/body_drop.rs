// SPDX-License-Identifier: Apache-2.0
//! Bodies the B-rep encoder cannot write (§3.4, "Content the target cannot
//! hold"). The generated partitions are encoded again without each body that
//! owns the record an encode failure names (§3.2), until they encode.

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;

use super::body_records::BodyRecords;
use crate::loss::SldprtLossCode;

/// The encoded partitions, the reduced document when bodies were left out,
/// and the losses that name them.
pub(super) struct Encoded<T> {
    pub(super) partitions: T,
    pub(super) reduced: Option<CadIr>,
    pub(super) losses: Vec<LossNote>,
}

/// Run `encode` on `ir`, and on each failure leave out the bodies the failure
/// names. A failure that names no body's record first leaves out the geometry
/// no body owns, then every body. A resource failure, and a failure with
/// nothing left to leave out, is returned. `state` names the
/// configuration whose stored state `ir` is, which the note names; `None` is
/// the current geometry.
pub(super) fn encode_without_unwritable_bodies<T>(
    ir: &CadIr,
    state: Option<&ConfigurationId>,
    encode: impl Fn(&CadIr) -> Result<T, CodecError>,
) -> Result<Encoded<T>, CodecError> {
    let mut reduced: Option<CadIr> = None;
    let mut entries = Vec::new();
    loop {
        let current = reduced.as_ref().unwrap_or(ir);
        let error = match encode(current) {
            Ok(partitions) => {
                let mut losses = Vec::new();
                if !entries.is_empty() {
                    let of = state.map_or_else(String::new, |configuration| {
                        format!(" of the state configuration {configuration} stores")
                    });
                    losses.push(SldprtLossCode::WriterBodiesOmitted.note(format!(
                        "{} body or bodies{of}, or geometry no body owns, cannot be encoded as \
                         SLDPRT B-rep records and are not written: {}",
                        entries.len(),
                        entries.join("; ")
                    )));
                }
                return Ok(Encoded {
                    partitions,
                    reduced,
                    losses,
                });
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => error,
        };
        let reason = error.to_string();
        let named = BodyRecords::new(&current.geometry).named_in(&reason);
        let kept = if named.is_empty() {
            let all = current
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect::<Vec<_>>();
            let stripped = super::body_subset(current, &all)?;
            if record_count(&stripped) < record_count(current) {
                entries.push(format!("geometry no body owns ({reason})"));
                reduced = Some(stripped);
                continue;
            }
            if all.is_empty() {
                return Err(error);
            }
            entries.extend(all.iter().map(|body| entry(current, body, &reason)));
            Vec::new()
        } else {
            entries.extend(named.iter().map(|body| entry(current, body, &reason)));
            current
                .geometry
                .bodies
                .iter()
                .filter(|body| !named.contains(&body.id))
                .map(|body| body.id.clone())
                .collect()
        };
        let mut subset = super::body_subset(current, &kept)?;
        let kept = kept.iter().collect::<HashSet<_>>();
        subset
            .model
            .tessellations
            .retain(|mesh| mesh.of.body().is_none_or(|body| kept.contains(body)));
        reduced = Some(subset);
    }
}

/// The note entry of `body`, left out of `ir` with its tessellations for
/// `reason`.
fn entry(ir: &CadIr, body: &BodyId, reason: &str) -> String {
    let meshes = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| mesh.of.body() == Some(body))
        .map(|mesh| mesh.id.as_str())
        .collect::<Vec<_>>();
    if meshes.is_empty() {
        format!("{} ({reason})", body.as_str())
    } else {
        format!(
            "{} with tessellation {} ({reason})",
            body.as_str(),
            meshes.join(", ")
        )
    }
}

fn record_count(ir: &CadIr) -> usize {
    let geometry = &ir.geometry;
    geometry.surfaces.len()
        + geometry.curves.len()
        + geometry.points.len()
        + geometry.vertices.len()
        + geometry.edges.len()
        + geometry.coedges.len()
        + geometry.loops.len()
        + geometry.faces.len()
        + geometry.shells.len()
        + geometry.regions.len()
        + geometry.pcurves.len()
}
