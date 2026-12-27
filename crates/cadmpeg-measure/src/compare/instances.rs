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

use super::{CompareCause, Operand, Row, Rule};
use crate::instances::enumerate_instances;
use crate::value::Unit;

// resource-cap: MAX_EXACT_MATCHING_INSTANCES = N
const MAX_EXACT_MATCHING_INSTANCES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchUnavailable {
    BudgetExceeded,
    NonFinite,
}

impl MatchUnavailable {
    const fn cause(self) -> CompareCause {
        let _ = self;
        CompareCause::Unavailable
    }
}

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

fn min_bottleneck_distance(
    first: &[Transform],
    second: &[Transform],
    scale: f64,
) -> Result<f64, MatchUnavailable> {
    let n = first.len();
    if n == 0 {
        return Ok(0.0);
    }
    if !scale.is_finite() {
        return Err(MatchUnavailable::NonFinite);
    }
    let x = |i: usize| second[i].affine_rows()[0][3];
    let mut order: Vec<_> = (0..n).collect();
    order.sort_unstable_by(|&a, &b| x(a).total_cmp(&x(b)));
    let mut active: std::collections::BTreeSet<_> = (0..n).collect();
    let mut greedy_max = 0.0_f64;
    let mut min_second_best = f64::INFINITY;
    for placement in first {
        let tx = placement.affine_rows()[0][3];
        let mid = order.partition_point(|&i| x(i) < tx);
        let mut best = f64::INFINITY;
        let mut second_best = f64::INFINITY;
        let mut chosen = None;
        let mut non_finite = false;
        let mut consider = |rank: usize| {
            let i = order[rank];
            let dx = (tx - x(i)).abs();
            if dx > second_best {
                return false;
            }
            let distance = deviation(*placement, second[i], scale);
            if !distance.is_finite() {
                non_finite = true;
                return false;
            }
            if distance < best {
                second_best = best;
                best = distance;
                chosen = Some(rank);
            } else if distance < second_best {
                second_best = distance;
            }
            true
        };
        for &rank in active.range(mid..) {
            if !consider(rank) {
                break;
            }
        }
        if !non_finite {
            for &rank in active.range(..mid).rev() {
                if !consider(rank) {
                    break;
                }
            }
        }
        if non_finite {
            return Err(MatchUnavailable::NonFinite);
        }
        let Some(rank) = chosen else {
            return Err(MatchUnavailable::NonFinite);
        };
        greedy_max = greedy_max.max(best);
        min_second_best = min_second_best.min(second_best);
        active.remove(&rank);
    }
    if !greedy_max.is_finite() {
        return Err(MatchUnavailable::NonFinite);
    }
    if greedy_max <= min_second_best {
        return Ok(greedy_max);
    }
    if n > MAX_EXACT_MATCHING_INSTANCES {
        return Err(MatchUnavailable::BudgetExceeded);
    }
    // Placements are close enough that greedy matching can depend on order;
    // binary search the minimum bottleneck distance with bipartite matching.
    let mut distances = Vec::with_capacity(n * n);
    for (i, a) in first.iter().enumerate() {
        for (j, b) in second.iter().enumerate() {
            let d = deviation(*a, *b, scale);
            if !d.is_finite() {
                return Err(MatchUnavailable::NonFinite);
            }
            distances.push((i, j, d));
        }
    }
    let mut candidates: Vec<f64> = distances.iter().map(|&(_, _, d)| d).collect();
    candidates.sort_unstable_by(f64::total_cmp);
    candidates.dedup();
    let mut adj: Vec<Vec<(usize, f64)>> = (0..n).map(|_| Vec::with_capacity(n)).collect();
    for (i, j, d) in distances {
        adj[i].push((j, d));
    }
    let mut low = 0_usize;
    let mut high = candidates.len();
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        let threshold = candidates[mid - 1];
        let feasible = cadmpeg_core::matching::complete(n, |i| {
            adj[i]
                .iter()
                .filter(move |&&(_, d)| d <= threshold)
                .map(|&(j, _)| j)
        })
        .is_some();
        if feasible {
            high = mid;
        } else {
            low = mid;
        }
    }
    Ok(candidates[low])
}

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
    let mut unavailable = None;
    for (body_a, body_b) in pairs {
        let first = a.get(body_a).unwrap_or(&empty);
        let second = b.get(body_b).unwrap_or(&empty);
        counts[0] += first.len();
        counts[1] += second.len();
        if first.len() != second.len() {
            matched = false;
            continue;
        }
        if unavailable.is_none() {
            match min_bottleneck_distance(first, second, scale) {
                Ok(distance) => largest = largest.max(distance),
                Err(reason) => unavailable = Some(reason),
            }
        }
    }
    let placement_row = match unavailable {
        Some(reason) => Row {
            quantity: "instance_placement".to_owned(),
            unit: Some(Unit::Millimeter),
            a: None,
            b: None,
            difference: None,
            tolerance: Some(tolerance),
            rule: Rule::NotCompared,
            agrees: None,
            cause: Some(reason.cause()),
        },
        None => Row {
            quantity: "instance_placement".to_owned(),
            unit: Some(Unit::Millimeter),
            a: None,
            b: None,
            difference: matched.then_some(largest),
            tolerance: Some(tolerance),
            rule: Rule::Equal,
            agrees: Some(matched && largest <= tolerance),
            cause: None,
        },
    };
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
        placement_row,
    ]
}

#[cfg(test)]
mod tests;
