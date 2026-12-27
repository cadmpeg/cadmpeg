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
//!
//! A reader takes points that lie farther apart than Global field 19 as two
//! points. A curve that meets its edge or vertex only within a wider tolerance
//! of its face or of its own fit is left out, and the face stays. Where the
//! faces are written as trimmed surfaces, the boundary states curves for all of
//! its edges or for none. On a plane `exact::state_pcurves` computes the one
//! that is left out; on another support the whole boundary goes without.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, FaceId, LoopId, PcurveId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Coedge, Edge, Face, PcurveUse};
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;
use cadmpeg_ir::CadIr;
use cadmpeg_lower::use_intervals::UseIntervals;

use super::covered_uses::{over, referenced_pcurves};
use super::degrade::ends_the_write;
use super::records::{use_allowance, TopologyIndex};
use super::{
    coedge_edge, coedge_orientation, edge_carrier, edge_span, least_resolution, spline_pcurve,
    vertex_orientation,
};
use crate::loss::IgesLossCode;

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
    let tolerance = use_allowance(index, coedge, edge);
    Ok(uses
        .curve_end_misses(coedge, pcurve, range.endpoints())?
        .and_then(|misses| misses.within(tolerance))
        .map(|_| range))
}

pub(super) struct WritableUses<'ir> {
    pub(super) ir: Cow<'ir, CadIr>,
    pub(super) losses: Vec<(CoedgeId, LossNote)>,
    /// The charges for the curves of vertex uses.
    pub(super) vertex_losses: Vec<LossNote>,
}

impl<'ir> WritableUses<'ir> {
    pub(super) fn unchanged(ir: &'ir CadIr) -> Self {
        Self {
            ir: Cow::Borrowed(ir),
            losses: Vec::new(),
            vertex_losses: Vec::new(),
        }
    }

    fn without(ir: CadIr, omitted: &BTreeMap<CoedgeId, FaceId>, reason: &str) -> Self {
        Self::without_uses(ir, omitted, &BTreeMap::new(), reason)
    }

    /// `ir` without the curves of the coedges `omitted`, and without the named
    /// curves of the vertex uses of each loop.
    fn without_uses(
        mut ir: CadIr,
        omitted: &BTreeMap<CoedgeId, FaceId>,
        of_vertices: &BTreeMap<LoopId, BTreeSet<PcurveId>>,
        reason: &str,
    ) -> Self {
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
        let mut vertex_losses = Vec::new();
        for loop_ in &mut ir.geometry.loops {
            let Some(apart) = of_vertices.get(&loop_.id) else {
                continue;
            };
            loop_.retain_vertex_pcurves(|use_| !apart.contains(&use_.pcurve));
            for pcurve in apart {
                vertex_losses.push(IgesLossCode::WriterPcurveOmitted.note(format!(
                    "parameter curve {pcurve} of a vertex use of loop {} on face {} was not written: {reason}; IGES writes the vertex use",
                    loop_.id, loop_.face
                )));
                removed.insert(pcurve.clone());
            }
        }
        let referenced = referenced_pcurves(&ir.geometry);
        ir.geometry.pcurves.retain(|pcurve| {
            !removed.contains(&pcurve.id) || referenced.contains(pcurve.id.as_str())
        });
        Self {
            ir: Cow::Owned(ir),
            losses,
            vertex_losses,
        }
    }
}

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

fn lacks_spline_form(pcurve: &Pcurve) -> bool {
    pcurve.parameter_range().is_some_and(|range| {
        matches!(
            spline_pcurve(pcurve, range),
            Err(CodecError::NotImplemented(_))
        )
    })
}

pub(super) fn omit_formless_uses(ir: &CadIr, brep: bool) -> WritableUses<'_> {
    if !brep {
        return WritableUses::unchanged(ir);
    }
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

/// The value of `result`. Another check reports a record that is not complete.
fn settled<T>(result: Result<T, CodecError>) -> Result<Option<T>, CodecError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if ends_the_write(&error) => Err(error),
        Err(_) => Ok(None),
    }
}

fn coedge_lies_apart<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    (face, surface): (&Face, &'a Surface),
    coedge: &'a Coedge,
) -> Result<bool, CodecError> {
    let edge = coedge_edge(index, coedge)?;
    let (.., geometry) = edge_carrier(index, edge)?;
    let span = edge_span(ctx, index, edge, &geometry)?;
    coedge_orientation(ctx, index, (face, surface), (coedge, edge), &span)
        .lies_apart(&coedge.pcurves)
}

pub(super) fn omit_apart_uses<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    brep: bool,
) -> Result<WritableUses<'ir>, CodecError> {
    let geometry = &ir.geometry;
    let least = least_resolution(ir);
    let wide_faces = geometry
        .faces
        .iter()
        .any(|face| face.tolerance.is_some_and(|wide| wide.get() > least));
    let wide_fits = geometry
        .pcurves
        .iter()
        .any(|pcurve| pcurve.fit_tolerance().is_some_and(|fit| fit.get() > least));
    if !wide_faces && !wide_fits {
        return Ok(WritableUses::unchanged(ir));
    }
    let index = TopologyIndex::new(ir);
    let mut omitted = BTreeMap::new();
    let mut of_vertices = BTreeMap::<LoopId, BTreeSet<PcurveId>>::new();
    for face in &geometry.faces {
        let Some(surface) = index.surfaces.get(face.surface.as_str()).copied() else {
            continue;
        };
        let uses = face_uses(&index, face);
        let mut apart = Vec::new();
        for (coedge, once) in &uses {
            if (*once || !brep)
                && settled(coedge_lies_apart(ctx, &index, (face, surface), coedge))? == Some(true)
            {
                apart.push(*coedge);
            }
        }
        if brep {
            for loop_ in face
                .loops
                .stated()
                .filter_map(|id| index.loops.get(id.as_str()).copied())
            {
                for (vertex, _, pcurves) in loop_.vertex_occurrences() {
                    let Some(vertex) = index.vertices.get(vertex.as_str()).copied() else {
                        continue;
                    };
                    let lies_apart =
                        vertex_orientation(ctx, &index, (face, surface), loop_, vertex)
                            .and_then(|orientation| orientation.lies_apart(pcurves));
                    if settled(lies_apart)? == Some(true) {
                        of_vertices
                            .entry(loop_.id.clone())
                            .or_default()
                            .extend(pcurves.iter().map(|use_| use_.pcurve.clone()));
                    }
                }
            }
        } else if !apart.is_empty()
            && !matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
        {
            apart = uses.into_iter().map(|(coedge, _)| coedge).collect();
        }
        omitted.extend(
            apart
                .into_iter()
                .map(|coedge| (coedge.id.clone(), face.id.clone())),
        );
    }
    if omitted.is_empty() && of_vertices.is_empty() {
        return Ok(WritableUses::unchanged(ir));
    }
    Ok(WritableUses::without_uses(
        ir.clone(),
        &omitted,
        &of_vertices,
        "a curve of the boundary meets its edge only within a face or fit tolerance above the resolution of the file",
    ))
}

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
