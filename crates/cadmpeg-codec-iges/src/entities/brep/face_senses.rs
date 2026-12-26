// SPDX-License-Identifier: Apache-2.0
//! Face senses that contradict the loops of their closed shell.
//!
//! A Type 508 loop keeps the face on its left about the support normal, and
//! the Type 510 or Type 514 sense puts that loop into the shell. Where the
//! loops of a closed shell use each edge once in each direction, they agree on
//! one side of the shell. A face whose sense then puts its outer loop
//! clockwise about its own normal states the wrong sense.

use super::super::trimming::winding::{model_loop_winding, BoundaryWinding};
use super::BrepSharedContext;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::draft::ModelDraft;
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::topology::{Coedge, Edge, Face, FaceBoundary, Loop, Sense};
use std::collections::BTreeMap;

struct Boundaries<'a> {
    loops: BTreeMap<&'a str, &'a Loop>,
    coedges: BTreeMap<&'a str, &'a Coedge>,
    edges: BTreeMap<&'a str, &'a Edge>,
}

impl Boundaries<'_> {
    /// The sense of `face` that its loops give, where every loop has a winding
    /// and all of them give the same sense.
    fn sense_from_loops(
        &self,
        face: &Face,
        shared: &BrepSharedContext<'_, '_>,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<Sense>, CodecError> {
        let (outer, inner) = match face.loops.boundary() {
            Some(FaceBoundary::Classified { outer, inner }) => (outer, inner),
            Some(FaceBoundary::Unspecified([only])) => (only, &[][..]),
            _ => return Ok(None),
        };
        let ir = shared.ir;
        let Some(support) = shared
            .surface_positions
            .get(face.surface.as_str())
            .and_then(|position| ir.geometry.surfaces.get(*position))
            .and_then(|surface| surface.geometry.solved())
        else {
            return Ok(None);
        };
        let mut agreed = None;
        for (loop_id, is_outer) in
            std::iter::once((outer, true)).chain(inner.iter().map(|id| (id, false)))
        {
            let Some(curves) = self.loops.get(loop_id.as_str()).and_then(|loop_| {
                loop_
                    .coedges()
                    .iter()
                    .map(|id| {
                        let coedge = self.coedges.get(id.as_str())?;
                        let edge = self.edges.get(coedge.edge.as_str())?;
                        let position = shared.curve_positions.get(edge.curve()?.as_str())?;
                        let curve = ir.geometry.curves.get(*position)?;
                        Some((&curve.geometry, edge.param_range()?.get(), coedge.sense))
                    })
                    .collect::<Option<Vec<_>>>()
            }) else {
                return Ok(None);
            };
            let sense = match model_loop_winding(&curves, is_outer, support, shared.tolerance, ctx)?
            {
                BoundaryWinding::Kept => Sense::Forward,
                BoundaryWinding::Reversed => Sense::Reversed,
                BoundaryWinding::Unresolved(_) => return Ok(None),
            };
            if agreed.is_some_and(|agreed| agreed != sense) {
                return Ok(None);
            }
            agreed = Some(sense);
        }
        Ok(agreed)
    }
}

/// Gives each face of `draft` the sense that its loops give, in each shell
/// where more faces state that sense than state its opposite. Elsewhere the
/// loops may be the side in error, and the faces keep their stated senses.
/// Returns, for each shell changed, the number of faces changed and of faces
/// that agreed.
pub(super) fn settle(
    draft: &mut ModelDraft,
    shared: &BrepSharedContext<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<(usize, usize)>, CodecError> {
    let topology = draft.geometry();
    let boundaries = Boundaries {
        loops: topology.loops.iter().map(|x| (x.id.as_str(), x)).collect(),
        coedges: topology
            .coedges
            .iter()
            .map(|x| (x.id.as_str(), x))
            .collect(),
        edges: topology.edges.iter().map(|x| (x.id.as_str(), x)).collect(),
    };
    let mut shells = BTreeMap::<&ShellId, (Vec<usize>, usize)>::new();
    for (position, face) in topology.faces.iter().enumerate() {
        let Some(sense) = boundaries.sense_from_loops(face, shared, ctx)? else {
            continue;
        };
        let (opposed, agreeing) = shells.entry(&face.shell).or_default();
        if sense == face.sense {
            *agreeing += 1;
        } else {
            opposed.push(position);
        }
    }
    let settled = shells
        .into_values()
        .filter(|(opposed, agreeing)| !opposed.is_empty() && opposed.len() < *agreeing)
        .collect::<Vec<_>>();
    let mut changed = Vec::new();
    for (opposed, agreeing) in settled {
        for position in &opposed {
            let face = &mut draft.geometry_mut().faces[*position];
            face.sense = face.sense.reversed();
        }
        changed.push((opposed.len(), agreeing));
    }
    Ok(changed)
}
