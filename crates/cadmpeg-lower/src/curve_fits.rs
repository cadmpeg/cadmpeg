// SPDX-License-Identifier: Apache-2.0
//! Solved forms for edge curves that state only their construction.
//!
//! A writer whose format has no record for a construction writes its solved
//! form. A curve without one, such as the offset of an ellipse, would cost its
//! edge the curve. It gets a form here within the tolerance of the model.

use std::borrow::Cow;
use std::collections::HashSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::approximation::Approximator;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::topology::Edge;

use crate::edge_ranges::unstated_edge_ranges;

/// A document whose edge curves have a solved form.
#[derive(Debug)]
pub struct FittedCurves<'ir> {
    /// The document. An edge on a fitted curve that stated no range states
    /// the one between its vertices.
    pub ir: Cow<'ir, CadIr>,
    /// The curves that got a form.
    pub curves: Vec<CurveId>,
    /// What those ranges assume or change, one text for each vertex or edge.
    pub assumptions: Vec<String>,
}

/// States in `ir` the range between its vertices for each edge on one of
/// `curves` that states none.
fn state_ranges_on(
    context: &DecodeContext<'_>,
    ir: &mut Cow<'_, CadIr>,
    curves: &HashSet<CurveId>,
    names_edge_uses: &impl Fn(&Edge) -> bool,
    assumptions: &mut Vec<String>,
) -> Result<(), CodecError> {
    let asked = |edge: &Edge| edge.curve().is_some_and(|curve| curves.contains(curve));
    let open = |edge: &Edge| edge.param_range().is_none() && asked(edge);
    if !ir.geometry.edges.iter().any(open) {
        return Ok(());
    }
    let index = ModelIndex::new_model_only(ir);
    let plan = unstated_edge_ranges(context, &index, &ir.geometry, asked, names_edge_uses)?;
    let Some(plan) = plan else {
        return Ok(());
    };
    assumptions.extend(
        plan.widened_texts(" mm")
            .map(|(vertex, text)| format!("vertex {vertex}: {text}")),
    );
    assumptions.extend(
        plan.assumed_arc_texts()
            .chain(plan.off_curve_texts(" mm"))
            .map(|(edge, text)| format!("edge {edge}: {text}")),
    );
    plan.apply(ir.to_mut());
    Ok(())
}

/// Gives a solved form to each curve that an edge names, that has none, and
/// whose construction the format has no record for as `unwritten` tells. A
/// curve that no fit follows within the tolerance stays as it is, and so does
/// one with an edge whose range its vertices do not fix. The ends of an edge
/// that `names_edge_uses` accepts are not exchanged.
///
/// # Errors
///
/// Returns the errors of the ranges and the resource refusal of a fit.
pub fn with_fitted_curves<'ir>(
    context: &DecodeContext<'_>,
    ir: Cow<'ir, CadIr>,
    unwritten: impl Fn(&ProceduralCurveDefinition) -> bool,
    names_edge_uses: impl Fn(&Edge) -> bool,
) -> Result<FittedCurves<'ir>, CodecError> {
    let without_form = |geometry: &CurveGeometry| {
        matches!(geometry, CurveGeometry::Procedural { cache: None, .. })
    };
    let unfitted = |ir| FittedCurves {
        ir,
        curves: Vec::new(),
        assumptions: Vec::new(),
    };
    if !ir
        .geometry
        .curves
        .iter()
        .any(|curve| without_form(&curve.geometry))
    {
        return Ok(unfitted(ir));
    }
    let asked: Vec<(usize, CurveId)> = {
        let on_edges: HashSet<_> = ir
            .geometry
            .edges
            .iter()
            .filter_map(|edge| edge.curve())
            .collect();
        let index = ModelIndex::new_model_only(&ir);
        ir.geometry
            .curves
            .iter()
            .enumerate()
            .filter(|(_, curve)| {
                without_form(&curve.geometry)
                    && on_edges.contains(&curve.id)
                    && index
                        .procedural_curves_for_curve(curve.id.as_str(), StandardIndex)
                        .and_then(|constructions| constructions.first())
                        .is_some_and(|construction| unwritten(construction.definition()))
            })
            .map(|(slot, curve)| (slot, curve.id.clone()))
            .collect()
    };
    if asked.is_empty() {
        return Ok(unfitted(ir));
    }
    let named: HashSet<_> = asked.iter().map(|(_, id)| id.clone()).collect();
    let mut assumptions = Vec::new();
    let mut ranged = Cow::Borrowed(ir.as_ref());
    state_ranges_on(
        context,
        &mut ranged,
        &named,
        &names_edge_uses,
        &mut assumptions,
    )?;
    let fits: Vec<_> = {
        let mut approximator = Approximator::new(&ranged, context);
        let ahead: Vec<_> = asked.iter().map(|(_, id)| id.as_str()).collect();
        approximator.fit_curves_ahead(&[], &ahead);
        let fits = asked
            .iter()
            .filter_map(|(slot, id)| Some((*slot, approximator.curve(id.as_str())?)))
            .collect();
        if let Some(refusal) = approximator.resource_limit() {
            return Err(refusal.into());
        }
        fits
    };
    if fits.is_empty() {
        return Ok(unfitted(ir));
    }
    let ranged = match ranged {
        Cow::Owned(ranged) => Some(ranged),
        Cow::Borrowed(_) => None,
    };
    let mut owned: Cow<'ir, CadIr> = Cow::Owned(ranged.unwrap_or_else(|| ir.into_owned()));
    let state = |ir: &mut CadIr, slot: usize, form: Option<SolvedCurveGeometry>| {
        if let CurveGeometry::Procedural { cache, .. } = &mut ir.geometry.curves[slot].geometry {
            *cache = form;
        }
    };
    let mut curves = HashSet::new();
    for (slot, form) in &fits {
        curves.insert(owned.geometry.curves[*slot].id.clone());
        state(owned.to_mut(), *slot, Some(form.clone()));
    }
    // A form places the vertices of an edge whose construction does not.
    state_ranges_on(
        context,
        &mut owned,
        &curves,
        &names_edge_uses,
        &mut assumptions,
    )?;
    let open: HashSet<_> = owned
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_none() && edge.ends.is_some())
        .filter_map(|edge| edge.curve().cloned())
        .collect();
    let mut fitted = Vec::with_capacity(fits.len());
    for (slot, _) in fits {
        let id = owned.geometry.curves[slot].id.clone();
        if open.contains(&id) {
            state(owned.to_mut(), slot, None);
        } else {
            fitted.push(id);
        }
    }
    Ok(FittedCurves {
        ir: owned,
        curves: fitted,
        assumptions,
    })
}

#[cfg(test)]
mod tests;
