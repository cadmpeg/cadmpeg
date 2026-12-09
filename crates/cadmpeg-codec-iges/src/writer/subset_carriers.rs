// SPDX-License-Identifier: Apache-2.0
//! Solved subset curves that state no interval, bounded on the subset's own
//! parameter.
//!
//! The local cache of a subset over `[a, b]` runs over `[0, b - a]`. The
//! writer states that interval on a curve that states none, so the written
//! curve keeps the subset's trim. The directrix of an extrusion or a
//! revolution keeps no stated interval: its surface's own interval bounds it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::CadIr;

/// `ir` with each curve that states no interval, is no directrix of an
/// extrusion or a revolution, and whose solved geometry is its subset
/// construction's local cache of the subset's source given the interval
/// `[0, b - a]` of the subset's parameter range `[a, b]`.
pub(super) fn bound_subset_carriers(ir: &CadIr) -> Cow<'_, CadIr> {
    let geometry = &ir.geometry;
    let curves = geometry
        .curves
        .iter()
        .enumerate()
        .map(|(index, curve)| (curve.id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let curve = |id: &str| curves.get(id).map(|index| &geometry.curves[*index]);
    let owners = geometry.procedural_curve_owners();
    let directrices = geometry
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Extrusion(definition) => {
                Some(definition.directrix().as_str())
            }
            ProceduralSurfaceDefinition::Revolution(definition) => {
                Some(definition.directrix().as_str())
            }
            _ => None,
        })
        .collect::<HashSet<_>>();
    let mut bounds = Vec::new();
    for procedural in &geometry.procedural_curves {
        let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
            continue;
        };
        let Some((index, carrier)) = owners
            .get(procedural.id.as_str())
            .filter(|owner| !directrices.contains(owner.as_str()))
            .and_then(|owner| curves.get(owner.as_str()).copied())
            .map(|index| (index, &geometry.curves[index]))
            .filter(|(_, curve)| curve.parameter_range.is_none())
        else {
            continue;
        };
        let Some(source) =
            curve(subset.source().as_str()).and_then(|curve| curve.geometry.solved())
        else {
            continue;
        };
        if subset.local_cache(source).as_ref() != carrier.geometry.solved() {
            continue;
        }
        let [a, b] = subset.parameter_range().endpoints();
        if let Some(range) = IncreasingParameterInterval::new([0.0, b - a]) {
            bounds.push((index, range));
        }
    }
    if bounds.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut bounded = ir.clone();
    for (index, range) in bounds {
        bounded.geometry.curves[index].parameter_range = Some(range);
    }
    Cow::Owned(bounded)
}

#[cfg(test)]
mod tests;
