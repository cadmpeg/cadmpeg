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
        let mut free: Vec<Transform> = second.clone();
        for placement in first {
            let nearest = free
                .iter()
                .enumerate()
                .map(|(at, other)| (at, deviation(*placement, *other, scale)))
                .min_by(|left, right| left.1.total_cmp(&right.1));
            if let Some((at, distance)) = nearest {
                largest = largest.max(distance);
                free.swap_remove(at);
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
