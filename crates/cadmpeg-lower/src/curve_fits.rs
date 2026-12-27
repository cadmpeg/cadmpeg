// SPDX-License-Identifier: Apache-2.0
//! Solved forms for edge curves that state only their construction.
//!
//! A writer whose format has no record for a construction writes its solved
//! form. A curve without one, such as the offset of an ellipse, would cost its
//! edge the curve. It gets a form here within the tolerance of the model.

use std::borrow::Cow;
use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::approximation::Approximator;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};

use crate::edge_ranges::unstated_edge_ranges;

/// A copy of `ir` in which each edge without a range takes the one that its
/// vertices fix, where an edge on a curve of `asked` states none. A fit needs
/// the range, but the document keeps its edges as stated.
fn with_ranges_of(
    context: &DecodeContext<'_>,
    ir: &CadIr,
    index: &ModelIndex<'_>,
    asked: &[(usize, &str)],
) -> Result<Option<CadIr>, ResourceLimit> {
    let asked: HashSet<_> = asked.iter().map(|&(_, id)| id).collect();
    let unranged = ir.geometry.edges.iter().any(|edge| {
        edge.param_range().is_none()
            && edge
                .curve()
                .is_some_and(|curve| asked.contains(curve.as_str()))
    });
    if !unranged {
        return Ok(None);
    }
    let plan = match unstated_edge_ranges(context, index, &ir.geometry, |_| false) {
        Ok(plan) => plan,
        Err(CodecError::ResourceLimit(refusal)) => return Err(refusal),
        Err(_) => None,
    };
    Ok(plan.map(|plan| {
        let mut ranged = ir.clone();
        plan.apply(&mut ranged);
        ranged
    }))
}

/// Gives a solved form to each curve that an edge names, that has none, and
/// whose construction the format has no record for as `unwritten` tells. Returns
/// the curves that got one. A curve that no fit follows within the tolerance
/// stays as it is.
///
/// # Errors
///
/// Returns the resource refusal of a fit.
pub fn with_fitted_curves<'ir>(
    context: &DecodeContext<'_>,
    ir: Cow<'ir, CadIr>,
    unwritten: impl Fn(&ProceduralCurveDefinition) -> bool,
) -> Result<(Cow<'ir, CadIr>, Vec<CurveId>), ResourceLimit> {
    let without_form = |geometry: &CurveGeometry| {
        matches!(geometry, CurveGeometry::Procedural { cache: None, .. })
    };
    if !ir
        .geometry
        .curves
        .iter()
        .any(|curve| without_form(&curve.geometry))
    {
        return Ok((ir, Vec::new()));
    }
    let fits: Vec<_> = {
        let on_edges: HashSet<_> = ir
            .geometry
            .edges
            .iter()
            .filter_map(|edge| edge.curve())
            .collect();
        let index = ModelIndex::new_model_only(&ir);
        let asked: Vec<_> = ir
            .geometry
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
            .map(|(slot, curve)| (slot, curve.id.as_str()))
            .collect();
        let ranged = with_ranges_of(context, &ir, &index, &asked)?;
        let mut approximator = Approximator::new(ranged.as_ref().unwrap_or(&ir), context);
        let ahead: Vec<_> = asked.iter().map(|&(_, id)| id).collect();
        approximator.fit_curves_ahead(&[], &ahead);
        let fits = asked
            .iter()
            .filter_map(|&(slot, id)| Some((slot, approximator.curve(id)?)))
            .collect();
        if let Some(refusal) = approximator.resource_limit() {
            return Err(refusal);
        }
        fits
    };
    if fits.is_empty() {
        return Ok((ir, Vec::new()));
    }
    let mut owned = ir.into_owned();
    let mut fitted = Vec::with_capacity(fits.len());
    for (slot, form) in fits {
        let curve = &mut owned.geometry.curves[slot];
        if let CurveGeometry::Procedural { cache, .. } = &mut curve.geometry {
            *cache = Some(form);
            fitted.push(curve.id.clone());
        }
    }
    Ok((Cow::Owned(owned), fitted))
}

#[cfg(test)]
mod tests;
