// SPDX-License-Identifier: Apache-2.0
//! Find the curves of a sketch that lie apart from the others.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use super::{entities_share_carrier, near_pairs, ArrangementCurveKind, ProfileGeometryWork};
use crate::design::sketches::SketchEntity;
use cadmpeg_ir::design::regions::EPS_CUT_MM;
use cadmpeg_ir::disjoint_set::{root, roots, union_to_least};

/// Whether each curve lies apart: the curves that meet, directly or through
/// others, make a group, and another group has more curves. A curve that meets
/// no other one always lies apart.
pub(crate) fn detached_curves(
    curves: &[&SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<bool>> {
    let eps_cut = tolerance.max(EPS_CUT_MM);
    let bounds = curves
        .iter()
        .map(|curve| curve.geometry.bounds())
        .collect::<Vec<_>>();
    let kinds = curves
        .iter()
        .map(|curve| ArrangementCurveKind::of(curve))
        .collect::<Vec<_>>();
    let mut parents = (0..curves.len()).collect::<Vec<_>>();
    let mut met = Vec::new();
    for (index, other) in near_pairs(&bounds, eps_cut, work)? {
        if root(&mut parents, index) == root(&mut parents, other)
            || entities_share_carrier(&[curves[index], curves[other]], eps_cut)
        {
            continue;
        }
        let (Some(left), Some(right)) = (&kinds[index], &kinds[other]) else {
            continue;
        };
        if !left.meet(right, eps_cut, &mut met) {
            return None;
        }
        if met.drain(..).next().is_some() {
            union_to_least(&mut parents, index, other);
        }
    }
    let groups = roots(parents);
    let mut sizes = BTreeMap::<usize, usize>::new();
    for group in &groups {
        let size = sizes.entry(*group).or_default();
        *size = size.checked_add(1_usize)?;
    }
    let largest = sizes.values().copied().max().unwrap_or(0);
    Some(
        groups
            .iter()
            .map(|group| largest < 2 || sizes[group] < largest)
            .collect(),
    )
}
