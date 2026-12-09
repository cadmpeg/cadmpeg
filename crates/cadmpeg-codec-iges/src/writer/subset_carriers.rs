// SPDX-License-Identifier: Apache-2.0
//! Solved subset curves that state no interval, bounded on the subset's own
//! parameter.
//!
//! A subset curve runs on the local parameter from its first trim, so its
//! solved carrier, the subset's local cache of its source, runs over
//! `[0, last - first]`. A reader that keeps the carrier solved leaves that
//! interval implied; the writer states it, as subset lowering does for the
//! carriers it restates.

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::CadIr;

/// `ir` with each curve that states no interval and whose solved geometry is
/// its subset construction's local cache of the subset's source given the
/// interval `[0, last - first]` of that construction's trims.
pub(super) fn bound_subset_carriers(ir: &CadIr) -> Cow<'_, CadIr> {
    let geometry = &ir.geometry;
    let curves = geometry
        .curves
        .iter()
        .enumerate()
        .map(|(index, curve)| (curve.id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let curve = |id: &str| curves.get(id).map(|index| &geometry.curves[*index]);
    let mut owners = HashMap::<&str, Option<usize>>::new();
    for (index, curve) in geometry.curves.iter().enumerate() {
        if let Some(construction) = curve.geometry.procedural_construction() {
            owners
                .entry(construction.as_str())
                .and_modify(|owner| *owner = None)
                .or_insert(Some(index));
        }
    }
    let mut bounds = Vec::new();
    for procedural in &geometry.procedural_curves {
        let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
            continue;
        };
        let Some((index, carrier)) = owners
            .get(procedural.id.as_str())
            .copied()
            .flatten()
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
        let [first, last] = subset.parameter_range().endpoints();
        if let Some(range) = IncreasingParameterInterval::new([0.0, last - first]) {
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
