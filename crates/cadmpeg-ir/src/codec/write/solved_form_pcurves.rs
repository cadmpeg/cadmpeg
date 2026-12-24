// SPDX-License-Identifier: Apache-2.0
//! Parameter-space curves on swept surfaces that a writer writes as splines.
//!
//! A curve on a swept surface is drawn in the parameters of its construction.
//! The solved form of the surface has other parameters where it states an arc or
//! where it runs over another interval. A writer that writes only the solved
//! form redraws the curve in the parameters of that form.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;

use super::listed_message;
use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::arc_chart::ArcChart;
use crate::geometry::pcurve::Pcurve;
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::Surface;
use crate::ids::PcurveId;
use crate::units::FiniteVector;

/// The parameter-space curves on swept surfaces in the parameters of the solved
/// forms.
#[derive(Debug, Default)]
pub struct RedrawnPcurves {
    /// The curves that have other parameters on the solved form. Each keeps its
    /// record and its own parameter.
    pub curves: Vec<Pcurve>,
    /// The curves that have no image on the solved form: one with a point that
    /// is not finite, and one that is unbounded and has no stated range.
    pub undrawn: Vec<PcurveId>,
}

impl RedrawnPcurves {
    /// Whether every curve is the same on the solved form.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.curves.is_empty() && self.undrawn.is_empty()
    }

    /// States the redrawn curves in `ir` and removes the undrawn ones with
    /// their uses. Returns the curves removed.
    pub fn apply(self, ir: &mut CadIr) -> Vec<PcurveId> {
        let mut redrawn: HashMap<_, _> = self
            .curves
            .into_iter()
            .map(|pcurve| (pcurve.id, pcurve.geometry))
            .collect();
        for pcurve in &mut ir.geometry.pcurves {
            if let Some(geometry) = redrawn.remove(&pcurve.id) {
                pcurve.geometry = geometry;
            }
        }
        if !self.undrawn.is_empty() {
            let undrawn: HashSet<_> = self.undrawn.iter().collect();
            let geometry = &mut ir.geometry;
            for coedge in &mut geometry.coedges {
                coedge
                    .pcurves
                    .retain(|use_| !undrawn.contains(&use_.pcurve));
            }
            for boundary in &mut geometry.loops {
                boundary.retain_vertex_pcurves(|use_| !undrawn.contains(&use_.pcurve));
            }
            geometry
                .pcurves
                .retain(|pcurve| !undrawn.contains(&pcurve.id));
        }
        self.undrawn
    }
}

/// The message of the loss for the curves that a `format` writer leaves out
/// because they are [`RedrawnPcurves::undrawn`]. `None` when there is none.
#[must_use]
pub fn undrawn_message(format: &str, undrawn: &[PcurveId]) -> Option<String> {
    listed_message(
        format,
        "leaves out each parameter-space curve that has no image on the spline that states its \
         swept surface",
        undrawn.iter().map(ToString::to_string),
    )
}

/// The parameter-space curves of `ir` on each swept surface that
/// `as_solved_form` selects with its construction, redrawn in the parameters of
/// the solved form of the surface.
///
/// The curves at the boundary vertices of a loop are redrawn with those of its
/// coedges.
///
/// # Errors
///
/// Returns the resource refusal of `admission`.
pub fn redrawn_pcurves(
    admission: EvaluationAdmission<'_, '_>,
    ir: &CadIr,
    as_solved_form: impl Fn(&Surface, &ProceduralSurfaceDefinition) -> bool,
) -> Result<RedrawnPcurves, ResourceLimit> {
    let model = &ir.geometry;
    let constructions: HashMap<_, _> = model
        .procedural_surfaces
        .iter()
        .filter(|construction| {
            matches!(
                construction.definition(),
                ProceduralSurfaceDefinition::Revolution(_)
                    | ProceduralSurfaceDefinition::Extrusion(_)
            )
        })
        .map(|construction| (&construction.id, construction))
        .collect();
    if constructions.is_empty() {
        return Ok(RedrawnPcurves::default());
    }
    let curves: HashMap<_, _> = model
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect();
    let charts: HashMap<_, _> = model
        .surfaces
        .iter()
        .filter_map(|surface| {
            let construction = constructions.get(surface.geometry.procedural_construction()?)?;
            if !as_solved_form(surface, construction.definition()) {
                return None;
            }
            let chart = ArcChart::of_solved_form(&surface.geometry, construction, |id| {
                curves.get(id).copied()
            });
            (!chart.is_identity()).then_some((&surface.id, chart))
        })
        .collect();
    if charts.is_empty() {
        return Ok(RedrawnPcurves::default());
    }
    let mut loops = HashMap::new();
    for face in &model.faces {
        if let Some(chart) = charts.get(&face.surface) {
            loops.extend(face.loops.stated().map(|id| (id, chart)));
        }
    }
    let edges: HashMap<_, _> = model
        .edges
        .iter()
        .map(|edge| (&edge.id, edge.param_range()))
        .collect();
    let on_edges = model.coedges.iter().filter_map(|coedge| {
        let chart = *loops.get(&coedge.owner_loop)?;
        let edge_range = edges.get(&coedge.edge).copied().flatten();
        Some(
            coedge
                .pcurves
                .iter()
                .map(move |use_| (use_, chart, edge_range)),
        )
    });
    let at_vertices = model.loops.iter().filter_map(|boundary| {
        let chart = *loops.get(&boundary.id)?;
        Some(
            boundary
                .vertex_pcurves()
                .map(move |use_| (use_, chart, None)),
        )
    });
    let mut uses = HashMap::new();
    for (use_, chart, edge_range) in on_edges.flatten().chain(at_vertices.flatten()) {
        let stated = use_.parameter_range.map(DirectedParameterRange::endpoints);
        uses.entry(&use_.pcurve)
            .or_insert_with(|| (chart, Vec::new(), edge_range))
            .1
            .extend(stated);
    }
    let mut redrawn = RedrawnPcurves::default();
    for pcurve in &model.pcurves {
        let Some((chart, stated, edge_range)) = uses.get(&pcurve.id) else {
            continue;
        };
        let range = stated
            .iter()
            .copied()
            .reduce(|[start, end], [first, last]| {
                [
                    start.min(end).min(first.min(last)),
                    start.max(end).max(first.max(last)),
                ]
            })
            .or_else(|| {
                pcurve
                    .parameter_range()
                    .or(*edge_range)
                    .map(FiniteVector::get)
            })
            .map(|[start, end]| [start.min(end), start.max(end)]);
        match chart.redraw(admission, &pcurve.geometry, range)? {
            Some(geometry) => redrawn.curves.push(Pcurve {
                id: pcurve.id.clone(),
                geometry,
                metadata: pcurve.metadata.clone(),
            }),
            None => redrawn.undrawn.push(pcurve.id.clone()),
        }
    }
    Ok(redrawn)
}

/// `ir` with [`redrawn_pcurves`] applied to every swept surface, and the curves
/// that it removes, for a writer that writes each swept surface with a solved
/// form only as that form.
///
/// # Errors
///
/// Returns the resource refusal of `admission`.
pub fn with_redrawn_pcurves<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    ir: Cow<'ir, CadIr>,
) -> Result<(Cow<'ir, CadIr>, Vec<PcurveId>), ResourceLimit> {
    let redrawn = redrawn_pcurves(admission, &ir, |_, _| true)?;
    if redrawn.is_empty() {
        return Ok((ir, Vec::new()));
    }
    let mut owned = ir.into_owned();
    let undrawn = redrawn.apply(&mut owned);
    Ok((Cow::Owned(owned), undrawn))
}

#[cfg(test)]
mod tests;
