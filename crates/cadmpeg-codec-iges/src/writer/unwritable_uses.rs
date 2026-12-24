// SPDX-License-Identifier: Apache-2.0
//! Edge uses whose parameter curves IGES cannot write as they are stated.
//!
//! IGES writes a curve over an interval, so a use that states none takes the
//! interval over which its curve reaches the ends of its edge. On a face of a
//! B-rep the two uses of a seam need their curves, so a seam use without such
//! an interval takes that of its edge, and the writer then checks its ends.
//! Another use without one is written without its curve.
//!
//! IGES writes a parameter curve as a spline, so on a face of a B-rep a use
//! whose curve has no spline form is written without it too, except on a seam.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::codec::write::use_intervals::UseIntervals;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::solved::SplineFormError;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::{CoedgeId, FaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Coedge, Edge, Face, PcurveUse};
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;
use cadmpeg_ir::CadIr;

use super::covered_uses::{over, referenced_pcurves};
use super::records::TopologyIndex;
use super::{effective_topology_tolerance, topology_edge_explicit_tolerance};
use crate::entities::curve_conversion::TURN_ARCS;
use crate::loss::IgesLossCode;

/// The range of `pcurve`, used by `coedge` on `edge` with no interval, whose ends
/// the writer admits at the ends of the edge curve.
fn reached_range(
    uses: &UseIntervals<'_, '_, '_>,
    index: &TopologyIndex<'_>,
    coedge: &Coedge,
    edge: &Edge,
    pcurve: &Pcurve,
) -> Result<Option<DirectedParameterRange>, ResourceLimit> {
    let Some(range) = uses.directed_range(coedge, pcurve)? else {
        return Ok(None);
    };
    let tolerance = effective_topology_tolerance(topology_edge_explicit_tolerance(index, edge));
    Ok(uses
        .curve_end_misses(coedge, pcurve, range.endpoints())?
        .and_then(|misses| misses.within(tolerance))
        .map(|_| range))
}

/// A model whose edge uses have curves that IGES writes.
pub(super) struct WritableUses<'ir> {
    pub(super) ir: Cow<'ir, CadIr>,
    /// A loss for each curve that is left out, with the coedge that lost it.
    pub(super) losses: Vec<(CoedgeId, LossNote)>,
}

impl<'ir> WritableUses<'ir> {
    pub(super) fn unchanged(ir: &'ir CadIr) -> Self {
        Self {
            ir: Cow::Borrowed(ir),
            losses: Vec::new(),
        }
    }

    /// `ir` without the curves of the coedges in `omitted`, each with its face,
    /// for `reason`.
    fn without(mut ir: CadIr, omitted: &BTreeMap<CoedgeId, FaceId>, reason: &str) -> Self {
        let mut losses = Vec::new();
        let mut removed = BTreeSet::new();
        for coedge in &mut ir.geometry.coedges {
            let Some(face) = omitted.get(&coedge.id) else {
                continue;
            };
            for use_ in coedge.pcurves.drain(..) {
                let loss = IgesLossCode::WriterPcurveOmitted.note(format!(
                    "parameter curve {} of coedge {} on face {face} was not written: {reason}; IGES writes the model-space edge",
                    use_.pcurve, coedge.id
                ));
                losses.push((coedge.id.clone(), loss));
                removed.insert(use_.pcurve);
            }
        }
        let referenced = referenced_pcurves(&ir.geometry);
        ir.geometry.pcurves.retain(|pcurve| {
            !removed.contains(&pcurve.id) || referenced.contains(pcurve.id.as_str())
        });
        Self {
            ir: Cow::Owned(ir),
            losses,
        }
    }
}

/// The coedges of `face`, each with whether the face uses its edge once.
fn face_uses<'ir>(index: &TopologyIndex<'ir>, face: &'ir Face) -> Vec<(&'ir Coedge, bool)> {
    let members = face
        .loops
        .stated()
        .filter_map(|id| index.loops.get(id.as_str()))
        .flat_map(|item| item.coedges())
        .filter_map(|id| index.coedges.get(id.as_str()).copied())
        .collect::<Vec<_>>();
    let mut counts = BTreeMap::new();
    for coedge in &members {
        *counts.entry(coedge.edge.as_str()).or_insert(0_usize) += 1;
    }
    members
        .into_iter()
        .map(|coedge| (coedge, counts[coedge.edge.as_str()] == 1))
        .collect()
}

/// Whether `pcurve` has no spline over its interval: its kind has none, or a
/// conic makes more than a turn.
fn lacks_spline_form(pcurve: &Pcurve) -> bool {
    if matches!(pcurve.geometry, PcurveGeometry::Nurbs { .. }) {
        return false;
    }
    pcurve.parameter_range().is_some_and(|range| {
        matches!(
            pcurve.geometry.to_nurbs(range.get(), TURN_ARCS),
            Err(SplineFormError::Kind | SplineFormError::Arcs { .. })
        )
    })
}

/// The B-rep `ir`, whose curves state their intervals, without each curve that
/// has no spline form, where its face uses the edge once.
pub(super) fn omit_formless_uses(ir: &CadIr) -> WritableUses<'_> {
    let geometry = &ir.geometry;
    let formless = geometry
        .pcurves
        .iter()
        .filter(|pcurve| lacks_spline_form(pcurve))
        .map(|pcurve| &pcurve.id)
        .collect::<BTreeSet<_>>();
    if formless.is_empty() {
        return WritableUses::unchanged(ir);
    }
    let index = TopologyIndex::new(ir);
    let omitted = geometry
        .faces
        .iter()
        .flat_map(|face| {
            face_uses(&index, face)
                .into_iter()
                .filter(|(coedge, once)| {
                    *once
                        && coedge
                            .pcurves
                            .iter()
                            .any(|use_| formless.contains(&use_.pcurve))
                })
                .map(|(coedge, _)| (coedge.id.clone(), face.id.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    if omitted.is_empty() {
        return WritableUses::unchanged(ir);
    }
    WritableUses::without(
        ir.clone(),
        &omitted,
        "a curve of the chain has no spline form over its interval",
    )
}

/// `ir` with an interval on each edge use that states none and whose curve
/// reaches its edge. Where `brep`, each other such use loses its curve, or takes
/// the interval of its edge where the edge is a seam of the face.
pub(super) fn bound_or_omit_uses<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    brep: bool,
) -> Result<WritableUses<'ir>, ResourceLimit> {
    let geometry = &ir.geometry;
    let rangeless = geometry
        .pcurves
        .iter()
        .filter(|pcurve| pcurve.parameter_range().is_none())
        .map(|pcurve| (&pcurve.id, pcurve))
        .collect::<BTreeMap<_, _>>();
    let unbounded = |use_: &PcurveUse| {
        rangeless
            .get(&use_.pcurve)
            .copied()
            .filter(|_| use_.parameter_range.is_none())
    };
    if !geometry
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .any(|use_| unbounded(use_).is_some())
    {
        return Ok(WritableUses::unchanged(ir));
    }
    let index = TopologyIndex::new(ir);
    let uses = UseIntervals::new(ir, EvaluationAdmission::Write(ctx), COINCIDENCE_TOLERANCE);
    let mut reached = BTreeMap::new();
    let mut omitted = BTreeMap::new();
    let mut stated = BTreeMap::new();
    for face in &geometry.faces {
        for (coedge, once) in face_uses(&index, face) {
            let Some(edge) = index.edges.get(coedge.edge.as_str()).copied() else {
                continue;
            };
            for (position, use_) in coedge.pcurves.iter().enumerate() {
                let Some(pcurve) = unbounded(use_) else {
                    continue;
                };
                if let Some(range) = reached_range(&uses, &index, coedge, edge, pcurve)? {
                    reached.insert((coedge.id.clone(), position), range);
                    continue;
                }
                match (coedge.pcurves.as_slice(), edge.param_range()) {
                    _ if !brep => {}
                    _ if once => {
                        omitted.insert(coedge.id.clone(), face.id.clone());
                    }
                    ([_], Some(range)) => {
                        stated.insert(&pcurve.id, over(pcurve, pcurve.id.clone(), range));
                    }
                    _ => {}
                }
            }
        }
    }
    if reached.is_empty() && omitted.is_empty() && stated.is_empty() {
        return Ok(WritableUses::unchanged(ir));
    }
    let mut result = ir.clone();
    for pcurve in &mut result.geometry.pcurves {
        if let Some(bounded) = stated.remove(&pcurve.id) {
            *pcurve = bounded;
        }
    }
    for coedge in &mut result.geometry.coedges {
        for (position, use_) in coedge.pcurves.iter_mut().enumerate() {
            if let Some(range) = reached.get(&(coedge.id.clone(), position)) {
                use_.parameter_range = Some(*range);
            }
        }
    }
    Ok(WritableUses::without(
        result,
        &omitted,
        "the curve chain states no interval and reaches the ends of the edge over none",
    ))
}
