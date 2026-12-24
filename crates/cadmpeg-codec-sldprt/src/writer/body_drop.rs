// SPDX-License-Identifier: Apache-2.0
//! Bodies the B-rep encoder cannot write (§3.4, "Content the target cannot
//! hold"). The generated partitions are encoded again without each body that
//! owns the record an encode failure names (§3.2), until they encode.

use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::edit::ExtentIndex;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;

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
        let named = named_bodies(&current.geometry, &reason)?;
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

/// Bodies that reach a record `message` names as a whole token.
fn named_bodies(geometry: &Topology, message: &str) -> Result<BTreeSet<BodyId>, CodecError> {
    let tokens = message
        .split_whitespace()
        .map(|token| {
            token.trim_matches(|c: char| {
                matches!(c, ',' | ';' | ':' | '.' | '(' | ')' | '\'' | '"' | '`')
            })
        })
        .collect::<HashSet<_>>();
    let extents = ExtentIndex::new(geometry).map_err(CodecError::malformed)?;
    let mut named = BTreeSet::new();
    for body in &geometry.bodies {
        let reached = extents
            .ids(std::slice::from_ref(&body.id))
            .map_err(CodecError::malformed)?;
        if reached.iter().any(|id| tokens.contains(id)) {
            named.insert(body.id.clone());
        }
    }
    Ok(named)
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
