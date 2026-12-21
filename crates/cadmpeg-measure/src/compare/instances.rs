// SPDX-License-Identifier: Apache-2.0
//! The world instances of a document's bodies and their comparison.
//!
//! An instance is a path of occurrences from a root definition. Its
//! placement is `T(o₁) ∘ … ∘ T(oₙ)`. `T(oⱼ)` is the transform of `oⱼ`, the
//! identity where it states none, replaced by the transform a nested
//! override of an occurrence above it states for the path from that
//! occurrence to `oⱼ`; where two occurrences above it state one, the outer
//! one holds (`docs/cadir-v11.md` §8.1). Suppression resolves the same way,
//! and a suppressed instance, or one of a definition whose `active` is
//! `Some(false)`, places nothing. An instance shows the
//! bodies of its prototype, or the bodies that a definition above it lists
//! for its path in `instance_bodies`, the outermost such definition first. A
//! root definition's bodies, and a body that no definition lists, are placed
//! once at the identity.

use std::collections::BTreeMap;

use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::{Operand, Row, Rule};
use crate::instances::enumerate_instances;
use crate::value::Unit;

/// The placements of each body of a document, by body ID, or `None` when an
/// occurrence chain repeats, a placement does not compose to a finite
/// transform, or the instances exceed `MAX_COMPARE_INSTANCES`.
pub(super) fn world_instances(ir: &CadIr) -> Option<BTreeMap<&str, Vec<Transform>>> {
    let instances = enumerate_instances(ir).ok()?;
    let mut placed: BTreeMap<&str, Vec<Transform>> = BTreeMap::new();
    for instance in instances {
        placed
            .entry(instance.body.as_str())
            .or_default()
            .push(instance.placement);
    }
    Some(placed)
}

/// The distance by which `b` moves a point of a box of diagonal `scale`
/// away from where `a` places it, bounded by the translation difference
/// plus `scale` times the largest difference of a linear coefficient.
fn deviation(a: Transform, b: Transform, scale: f64) -> f64 {
    let (a, b) = (a.affine_rows(), b.affine_rows());
    let mut translation = 0.0_f64;
    let mut linear = 0.0_f64;
    for row in 0..3 {
        let shift = a[row][3] - b[row][3];
        translation += shift * shift;
        for column in 0..3 {
            linear = linear.max((a[row][column] - b[row][column]).abs());
        }
    }
    translation.sqrt() + scale * linear
}

/// The instance rows of two documents whose bodies `pairs` pairs: the
/// instance count of the paired bodies, and whether each pair's instances
/// in one document match its instances in the other one to one within
/// `tolerance`.
pub(super) fn instance_rows(
    a: &BTreeMap<&str, Vec<Transform>>,
    b: &BTreeMap<&str, Vec<Transform>>,
    pairs: &[(&str, &str)],
    scale: f64,
    tolerance: f64,
) -> Vec<Row> {
    let empty = Vec::new();
    let mut counts = [0_usize; 2];
    let mut matched = true;
    let mut largest = 0.0_f64;
    for (body_a, body_b) in pairs {
        let first = a.get(body_a).unwrap_or(&empty);
        let second = b.get(body_b).unwrap_or(&empty);
        counts[0] += first.len();
        counts[1] += second.len();
        if first.len() != second.len() {
            matched = false;
            continue;
        }
        // Rank by translation for pruning, but break ties by the current
        // swap_remove slot, not by rank or original input order.
        let x = |i: usize| second[i].affine_rows()[0][3];
        let mut order: Vec<_> = (0..second.len()).collect();
        order.sort_unstable_by(|&a, &b| x(a).total_cmp(&x(b)));
        let mut active: std::collections::BTreeSet<_> = (0..order.len()).collect();
        let mut free: Vec<_> = (0..second.len()).collect();
        let mut slot = free.clone();
        for placement in first {
            let tx = placement.affine_rows()[0][3];
            let mid = order.partition_point(|&i| x(i) < tx);
            let mut best = f64::INFINITY;
            let mut chosen = None;
            let mut consider = |rank: usize| {
                let i = order[rank];
                let dx = tx - x(i);
                // Match deviation's rounding, including underflow.
                if (dx * dx).sqrt() > best {
                    return false;
                }
                let distance = deviation(*placement, second[i], scale);
                if chosen
                    .is_none_or(|(_, at)| distance.total_cmp(&best).then(slot[i].cmp(&at)).is_lt())
                {
                    best = distance;
                    chosen = Some((rank, slot[i]));
                }
                true
            };
            for &rank in active.range(mid..) {
                if !consider(rank) {
                    break;
                }
            }
            for &rank in active.range(..mid).rev() {
                if !consider(rank) {
                    break;
                }
            }
            if let Some((rank, at)) = chosen {
                largest = largest.max(best);
                active.remove(&rank);
                free.swap_remove(at);
                if let Some(&moved) = free.get(at) {
                    slot[moved] = at;
                }
            }
        }
    }
    let agrees = matched && largest <= tolerance;
    vec![
        Row {
            quantity: "instances".to_owned(),
            unit: None,
            a: Some(Operand::Count(counts[0])),
            b: Some(Operand::Count(counts[1])),
            difference: None,
            tolerance: None,
            rule: Rule::Exact,
            agrees: Some(counts[0] == counts[1]),
            cause: None,
        },
        Row {
            quantity: "instance_placement".to_owned(),
            unit: Some(Unit::Millimeter),
            a: None,
            b: None,
            difference: matched.then_some(largest),
            tolerance: Some(tolerance),
            rule: Rule::Equal,
            agrees: Some(agrees),
            cause: None,
        },
    ]
}

#[cfg(test)]
mod tests;
