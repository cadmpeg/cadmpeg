// SPDX-License-Identifier: Apache-2.0
//! Signature pairing of the bodies that compatibility leaves unmatched.
//!
//! The signature of a body with at least one face is its kind, its face,
//! edge and vertex counts and its faces per surface kind. Unmatched bodies
//! of the two documents with equal signatures form a group. A group with
//! one body of each document pairs them. A larger group pairs each body
//! with its strict nearest body of the other document when that body has it
//! as its strict nearest too, and repeats on the bodies left until no such
//! pair remains or one body of each document remains. The distance of two
//! bodies sums, over area, volume and box measured on both sides, the
//! relative difference of the values; two bodies with no such quantity have
//! no distance.

use std::collections::BTreeMap;

use crate::aggregate::corners;
use crate::report::BodyMeasures;
use crate::select::SurfaceKind;

use super::rows::kind_name;

/// The identity-free facts that a fallback pair must share.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Signature {
    pub(super) kind: &'static str,
    pub(super) faces: usize,
    pub(super) edges: usize,
    pub(super) vertices: usize,
    pub(super) surfaces: BTreeMap<SurfaceKind, usize>,
}

/// The measured values that rank the candidates of one group.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Measures {
    pub(super) area: Option<f64>,
    pub(super) volume: Option<f64>,
    pub(super) bounds: Option<([f64; 3], [f64; 3])>,
}

/// One unmatched body: its side (`false` for the first document), its
/// signature when it has a face, and its measured values.
#[derive(Debug, Clone)]
pub(super) struct Unpaired {
    pub(super) side: bool,
    pub(super) signature: Option<Signature>,
    pub(super) measures: Measures,
}

impl Unpaired {
    /// The fallback facts of `body` on side `side`.
    pub(super) fn of(side: bool, body: &BodyMeasures) -> Self {
        let signature = (*body.faces() > 0).then(|| Signature {
            kind: kind_name(*body.kind()),
            faces: *body.faces(),
            edges: *body.edges(),
            vertices: *body.vertices(),
            surfaces: body.surface_kinds().clone(),
        });
        let scalar = |quantity: Option<&crate::value::Quantity<crate::value::Scalar>>| {
            quantity
                .and_then(|value| value.measured())
                .map(|value| value.value().value.get())
        };
        let bounds = body
            .bbox()
            .measured()
            .or_else(|| {
                body.vertex_box()
                    .as_ref()
                    .and_then(|value| value.measured())
            })
            .map(|value| {
                let aabb = corners(value.value());
                (aabb.min, aabb.max)
            });
        Self {
            side,
            signature,
            measures: Measures {
                area: scalar(body.area().as_ref()),
                volume: scalar(body.volume().as_ref()),
                bounds,
            },
        }
    }
}

/// `|x - y| / max(|x|, |y|)`, and 0 when both are 0.
fn relative(x: f64, y: f64) -> f64 {
    let magnitude = x.abs().max(y.abs());
    if magnitude == 0.0 {
        0.0
    } else {
        (x - y).abs() / magnitude
    }
}

fn diagonal((min, max): ([f64; 3], [f64; 3])) -> f64 {
    (0..3)
        .map(|axis| (max[axis] - min[axis]).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// The distance of two bodies, or `None` when no quantity is measured on
/// both sides. The box term is the largest corner offset relative to the
/// larger box diagonal.
fn distance(a: &Measures, b: &Measures) -> Option<f64> {
    let mut terms = Vec::new();
    for pair in [(a.area, b.area), (a.volume, b.volume)] {
        if let (Some(x), Some(y)) = pair {
            terms.push(relative(x, y));
        }
    }
    if let (Some(first), Some(second)) = (a.bounds, b.bounds) {
        let offset = (0..3)
            .flat_map(|axis| {
                [
                    (first.0[axis] - second.0[axis]).abs(),
                    (first.1[axis] - second.1[axis]).abs(),
                ]
            })
            .fold(0.0, f64::max);
        let size = diagonal(first).max(diagonal(second));
        terms.push(if size == 0.0 {
            relative(offset, 0.0)
        } else {
            offset / size
        });
    }
    (!terms.is_empty()).then(|| terms.iter().sum())
}

/// The member of `others` strictly nearest to `from`, by `measure(from,
/// other)`; `None` when no distance is defined or the least distance ties.
fn strict_nearest(
    from: usize,
    others: &[usize],
    measure: &dyn Fn(usize, usize) -> Option<f64>,
) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    let mut tied = false;
    for &other in others {
        let Some(value) = measure(from, other) else {
            continue;
        };
        match best {
            Some((least, _)) if value > least => {}
            Some((least, _)) if value == least => tied = true,
            _ => {
                best = Some((value, other));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, index)| index)
}

/// The fallback pairs `(a, b)` of `bodies`, by index, in index order of `a`.
pub(super) fn fallback_pairs(bodies: &[Unpaired]) -> Vec<(usize, usize)> {
    let mut groups: BTreeMap<&Signature, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (index, body) in bodies.iter().enumerate() {
        if let Some(signature) = &body.signature {
            let group = groups.entry(signature).or_default();
            if body.side {
                group.1.push(index);
            } else {
                group.0.push(index);
            }
        }
    }
    let measure = |a: usize, b: usize| distance(&bodies[a].measures, &bodies[b].measures);
    let mut pairs = Vec::new();
    for (mut a, mut b) in groups.into_values() {
        loop {
            if let ([first], [second]) = (a.as_slice(), b.as_slice()) {
                pairs.push((*first, *second));
                break;
            }
            let found: Vec<(usize, usize)> = a
                .iter()
                .filter_map(|&first| {
                    let second = strict_nearest(first, &b, &measure)?;
                    let back = strict_nearest(second, &a, &|from, to| measure(to, from))?;
                    (back == first).then_some((first, second))
                })
                .collect();
            if found.is_empty() {
                break;
            }
            let (left, right): (std::collections::HashSet<_>, std::collections::HashSet<_>) =
                found.iter().copied().unzip();
            a.retain(|index| !left.contains(index));
            b.retain(|index| !right.contains(index));
            pairs.extend(found);
        }
    }
    pairs.sort_unstable();
    pairs
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{fallback_pairs, Measures, Signature, Unpaired};
    use crate::select::SurfaceKind;

    fn signature(faces: usize, planes: usize) -> Signature {
        let mut surfaces = BTreeMap::new();
        surfaces.insert(SurfaceKind::Plane, planes);
        if faces > planes {
            surfaces.insert(SurfaceKind::Cylinder, faces - planes);
        }
        Signature {
            kind: "solid",
            faces,
            edges: 2 * faces,
            vertices: faces,
            surfaces,
        }
    }

    fn body(side: bool, signature: Option<Signature>, area: Option<f64>) -> Unpaired {
        Unpaired {
            side,
            signature,
            measures: Measures {
                area,
                ..Measures::default()
            },
        }
    }

    #[test]
    fn one_body_of_each_document_with_equal_signatures_pairs() {
        let bodies = [
            body(false, Some(signature(6, 6)), None),
            body(true, Some(signature(6, 6)), Some(24.0)),
        ];
        assert_eq!(fallback_pairs(&bodies), [(0, 1)]);
    }

    #[test]
    fn distinct_signatures_pair_in_any_order() {
        let forward = [
            body(false, Some(signature(6, 6)), Some(6.0)),
            body(false, Some(signature(3, 2)), Some(9.0)),
            body(true, Some(signature(6, 6)), Some(1.0)),
            body(true, Some(signature(3, 2)), Some(1.0)),
        ];
        assert_eq!(fallback_pairs(&forward), [(0, 2), (1, 3)]);
        let reversed = [
            body(true, Some(signature(3, 2)), Some(1.0)),
            body(true, Some(signature(6, 6)), Some(1.0)),
            body(false, Some(signature(3, 2)), Some(9.0)),
            body(false, Some(signature(6, 6)), Some(6.0)),
        ];
        assert_eq!(fallback_pairs(&reversed), [(2, 0), (3, 1)]);
    }

    #[test]
    fn mismatched_signatures_stay_unmatched() {
        let bodies = [
            body(false, Some(signature(6, 6)), Some(6.0)),
            body(true, Some(signature(6, 5)), Some(6.0)),
        ];
        assert!(fallback_pairs(&bodies).is_empty());
    }

    #[test]
    fn a_shared_signature_pairs_by_nearest_measures() {
        let bodies = [
            body(false, Some(signature(6, 6)), Some(10.0)),
            body(false, Some(signature(6, 6)), Some(20.0)),
            body(true, Some(signature(6, 6)), Some(19.0)),
            body(true, Some(signature(6, 6)), Some(11.0)),
        ];
        assert_eq!(fallback_pairs(&bodies), [(0, 3), (1, 2)]);
    }

    #[test]
    fn a_tie_leaves_the_tied_bodies_unmatched() {
        let bodies = [
            body(false, Some(signature(6, 6)), Some(10.0)),
            body(false, Some(signature(6, 6)), Some(10.0)),
            body(true, Some(signature(6, 6)), Some(10.0)),
            body(true, Some(signature(6, 6)), Some(10.0)),
        ];
        assert!(fallback_pairs(&bodies).is_empty());
    }

    #[test]
    fn bodies_without_a_common_quantity_in_a_larger_group_stay_unmatched() {
        let bodies = [
            body(false, Some(signature(6, 6)), None),
            body(false, Some(signature(6, 6)), None),
            body(true, Some(signature(6, 6)), Some(1.0)),
            body(true, Some(signature(6, 6)), Some(2.0)),
        ];
        assert!(fallback_pairs(&bodies).is_empty());
    }

    #[test]
    fn the_last_body_of_each_document_pairs_after_a_nearest_round() {
        let bodies = [
            body(false, Some(signature(6, 6)), Some(10.0)),
            body(false, Some(signature(6, 6)), None),
            body(true, Some(signature(6, 6)), Some(10.0)),
            body(true, Some(signature(6, 6)), Some(50.0)),
        ];
        assert_eq!(fallback_pairs(&bodies), [(0, 2), (1, 3)]);
    }

    #[test]
    fn no_body_is_used_twice() {
        let bodies = [
            body(false, Some(signature(6, 6)), Some(10.0)),
            body(false, Some(signature(6, 6)), Some(10.5)),
            body(false, Some(signature(6, 6)), Some(30.0)),
            body(true, Some(signature(6, 6)), Some(10.2)),
        ];
        let pairs = fallback_pairs(&bodies);
        assert_eq!(pairs, [(0, 3)]);
        let mut used: Vec<usize> = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        used.sort_unstable();
        used.dedup();
        assert_eq!(used.len(), 2 * pairs.len());
    }

    #[test]
    fn a_body_without_faces_never_pairs() {
        let bodies = [
            body(false, Some(signature(6, 6)), Some(10.0)),
            body(true, None, Some(10.0)),
            body(false, None, None),
            body(true, None, None),
        ];
        assert!(fallback_pairs(&bodies).is_empty());
    }
}
