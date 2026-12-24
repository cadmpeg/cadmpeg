// SPDX-License-Identifier: Apache-2.0
//! Parameter-space curves on swept surfaces that a writer writes as splines.
//!
//! A curve on a swept surface is drawn in the parameters of its construction.
//! The solved form of the surface has other parameters where it states an arc or
//! where it runs over another interval. A writer that writes only the solved
//! form redraws the curve in the parameters of that form.

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_core::decode::ResourceLimit;

use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::arc_chart::ArcChart;
use crate::geometry::pcurve::Pcurve;
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::units::FiniteVector;

/// The parameter-space curves of `ir` on the swept surfaces that `as_solved_form`
/// selects, each redrawn in the parameters of the solved form of its surface.
///
/// A redrawn curve keeps its record and its own parameter. A curve that is the
/// same in both parameters is not in the result, nor is one that cannot be
/// redrawn: it has a point that is not finite, or it is unbounded and has no
/// stated range.
///
/// # Errors
///
/// Returns the resource refusal of `admission`.
pub fn redrawn_pcurves(
    admission: EvaluationAdmission<'_, '_>,
    ir: &CadIr,
    as_solved_form: impl Fn(&ProceduralSurfaceDefinition) -> bool,
) -> Result<Vec<Pcurve>, ResourceLimit> {
    let model = &ir.geometry;
    let constructions: HashMap<_, _> = model
        .procedural_surfaces
        .iter()
        .filter(|construction| {
            let definition = construction.definition();
            matches!(
                definition,
                ProceduralSurfaceDefinition::Revolution(_)
                    | ProceduralSurfaceDefinition::Extrusion(_)
            ) && as_solved_form(definition)
        })
        .map(|construction| (&construction.id, construction))
        .collect();
    if constructions.is_empty() {
        return Ok(Vec::new());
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
            let chart = ArcChart::of_solved_form(&surface.geometry, construction, |id| {
                curves.get(id).copied()
            });
            (!chart.is_identity()).then_some((&surface.id, chart))
        })
        .collect();
    if charts.is_empty() {
        return Ok(Vec::new());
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
    let mut uses = HashMap::new();
    for coedge in &model.coedges {
        let Some(chart) = loops.get(&coedge.owner_loop) else {
            continue;
        };
        let edge_range = edges.get(&coedge.edge).copied().flatten();
        for use_ in &coedge.pcurves {
            let stated = use_.parameter_range.map(DirectedParameterRange::endpoints);
            uses.entry(&use_.pcurve)
                .or_insert_with(|| (*chart, Vec::new(), edge_range))
                .1
                .extend(stated);
        }
    }
    let mut redrawn = Vec::new();
    for pcurve in &model.pcurves {
        let Some((chart, stated, edge_range)) = uses.get(&pcurve.id) else {
            continue;
        };
        let extent = stated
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
            });
        let Some([start, end]) = extent else {
            continue;
        };
        let range = [start.min(end), start.max(end)];
        if let Some(geometry) = chart.redraw(admission, &pcurve.geometry, range)? {
            redrawn.push(Pcurve {
                id: pcurve.id.clone(),
                geometry,
                metadata: pcurve.metadata.clone(),
            });
        }
    }
    Ok(redrawn)
}

/// `ir` with the parameter-space curves on every swept surface redrawn as in
/// [`redrawn_pcurves`], for a writer that writes each swept surface with a
/// solved form only as that form.
///
/// # Errors
///
/// Returns the resource refusal of `admission`.
pub fn with_redrawn_pcurves<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    ir: Cow<'ir, CadIr>,
) -> Result<Cow<'ir, CadIr>, ResourceLimit> {
    let redrawn = redrawn_pcurves(admission, &ir, |_| true)?;
    if redrawn.is_empty() {
        return Ok(ir);
    }
    let mut redrawn: HashMap<_, _> = redrawn
        .into_iter()
        .map(|pcurve| (pcurve.id, pcurve.geometry))
        .collect();
    let mut owned = ir.into_owned();
    for pcurve in &mut owned.geometry.pcurves {
        if let Some(geometry) = redrawn.remove(&pcurve.id) {
            pcurve.geometry = geometry;
        }
    }
    Ok(Cow::Owned(owned))
}

#[cfg(test)]
mod tests;
