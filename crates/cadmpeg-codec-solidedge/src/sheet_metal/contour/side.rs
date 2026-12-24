// SPDX-License-Identifier: Apache-2.0
//! The side of the profile on which the thickness of a contour flange lies
//! (`docs/formats/solidedge.md` §15.5).

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::document::CadIr;

use crate::psm::{Cluster, TypeTable};
use crate::sketches::current_members::{curve_ends, EPS_ENDPOINT};

type Point = (f64, f64);

/// How the start of the walk of a profile is read.
const FIRST_FREE_END: &str =
    "the walk is read from the free end of the first profile member, with \
                              side value 1 on its left";
const STORED_DIRECTION: &str =
    "the profile has one curve, and the walk is read in its stored direction";
const FIRST_NEIGHBOUR: &str = "the first profile member has a neighbour at each end, and the walk \
                               is read towards the neighbour that is listed first";

/// The chain walk of a profile, relative to one of its curves.
#[derive(Debug, PartialEq, Eq)]
struct Walk {
    /// The walk runs against the stored direction of the curve.
    against: bool,
    /// The assumption that gives the start of the walk.
    assumed: &'static str,
}

/// The curves other than `index` that have an end at end `side` of it, each
/// with the end that joins.
fn neighbours(curves: &[[Point; 2]], index: usize, side: usize) -> Vec<(usize, usize)> {
    let at = curves[index][side];
    curves
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != index)
        .flat_map(|(other, ends)| {
            ends.iter()
                .enumerate()
                .map(move |(end, p)| (other, end, *p))
        })
        .filter(|(_, _, p)| (at.0 - p.0).hypot(at.1 - p.1) <= EPS_ENDPOINT)
        .map(|(other, end, _)| (other, end))
        .collect()
}

/// The walk along the open chain `curves`, which are in member list order,
/// relative to the curve `target`. The walk starts at the free end of the
/// first curve.
fn walk(curves: &[[Point; 2]], target: usize) -> Result<Walk, String> {
    if curves.is_empty() {
        return Err("the profile has no line or arc".to_owned());
    }
    let next = |side| neighbours(curves, 0, side).first().map(|(other, _)| *other);
    let (first, assumed) = match (next(0), next(1)) {
        (None, None) => (false, STORED_DIRECTION),
        (None, Some(_)) => (false, FIRST_FREE_END),
        (Some(_), None) => (true, FIRST_FREE_END),
        (Some(start), Some(end)) => (start < end, FIRST_NEIGHBOUR),
    };
    let mut against = vec![None; curves.len()];
    against[0] = Some(first);
    let mut free_ends = 0_usize;
    let mut pending = vec![(0, first)];
    while let Some((index, flip)) = pending.pop() {
        for side in 0..2 {
            match neighbours(curves, index, side).as_slice() {
                [] => free_ends += 1,
                [(other, end)] => {
                    if against[*other].is_none() {
                        let turned = flip ^ (*end == side);
                        against[*other] = Some(turned);
                        pending.push((*other, turned));
                    }
                }
                _ => return Err("the profile branches at an end".to_owned()),
            }
        }
    }
    if against.iter().any(Option::is_none) {
        return Err("the profile has more than one chain".to_owned());
    }
    if free_ends != 2 {
        return Err("the profile is closed".to_owned());
    }
    against
        .get(target)
        .copied()
        .flatten()
        .map(|against| Walk { against, assumed })
        .ok_or_else(|| "the first curve of the sketch is not in the profile".to_owned())
}

/// The side of the first curve of the sketch of `profile` on which the
/// thickness lies, and the assumption that gives the start of the walk.
/// `left` states that the thickness lies on the left of the walk.
pub(super) fn thickness_side(
    ir: &CadIr,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    profile: u32,
    left: bool,
) -> Result<(WallSide, &'static str), String> {
    let crate::sketches::ProfileSideCurves {
        curves,
        unread,
        clockwise,
    } = crate::sketches::profile_side_curves(cluster, types, profile)?;
    if unread {
        return Err("a profile member does not read".to_owned());
    }
    let chain = curves
        .iter()
        .map(|(_, curve)| match curve {
            PlanarCurve::Line { .. } | PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. } => {
                curve_ends(curve).ok().flatten()
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("the profile holds a curve that is not a line, an arc or an elliptical arc")?;
    let members = curves.iter().map(|(member, _)| *member);
    let (target, (member, curve)) = crate::sketches::written_members(ir, profile, members)
        .first()
        .and_then(|&first| {
            curves
                .iter()
                .enumerate()
                .find(|(_, (member, _))| *member == first)
        })
        .ok_or("the sketch of the profile states no curve")?;
    // The sketch states a clockwise arc in the counterclockwise direction.
    let turned = matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. })
        && clockwise.contains(member);
    let Walk { against, assumed } = walk(&chain, target)?;
    let side = if left ^ against ^ turned {
        WallSide::Left
    } else {
        WallSide::Right
    };
    Ok((side, assumed))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{walk, Walk, FIRST_FREE_END, FIRST_NEIGHBOUR, STORED_DIRECTION};

    const A: (f64, f64) = (0.0, 0.0);
    const B: (f64, f64) = (50.0, 0.0);
    const C: (f64, f64) = (50.0, 30.0);
    const D: (f64, f64) = (80.0, 30.0);

    #[test]
    fn a_single_curve_is_assumed_to_run_in_its_stored_direction() {
        for curve in [[A, B], [B, A]] {
            assert_eq!(
                walk(&[curve], 0).unwrap(),
                Walk {
                    against: false,
                    assumed: STORED_DIRECTION
                }
            );
        }
    }

    #[test]
    fn the_first_listed_curve_starts_the_walk() {
        for (curves, target, against) in [
            (vec![[A, B], [B, C]], 0, false),
            (vec![[A, B], [C, B]], 0, false),
            (vec![[A, B], [C, B]], 1, true),
            (vec![[B, A], [B, C]], 0, true),
            (vec![[B, C], [A, B]], 1, true),
            (vec![[B, C], [B, A]], 1, false),
            (vec![[C, D], [B, C], [A, B]], 2, true),
            (vec![[A, B], [C, D], [B, C]], 1, false),
        ] {
            assert_eq!(
                walk(&curves, target).unwrap(),
                Walk {
                    against,
                    assumed: FIRST_FREE_END
                },
                "{curves:?} {target}"
            );
        }
    }

    #[test]
    fn a_first_curve_inside_the_chain_runs_towards_the_neighbour_listed_first() {
        for (curves, against) in [
            (vec![[B, C], [C, D], [A, B]], false),
            (vec![[B, C], [A, B], [C, D]], true),
        ] {
            assert_eq!(
                walk(&curves, 0).unwrap(),
                Walk {
                    against,
                    assumed: FIRST_NEIGHBOUR
                },
                "{curves:?}"
            );
        }
    }

    #[test]
    fn a_profile_that_is_not_one_open_chain_has_no_direction() {
        for (curves, reason) in [
            (vec![], "no line or arc"),
            (vec![[A, B], [C, D]], "more than one chain"),
            (vec![[A, B], [B, C], [B, D]], "branches"),
            (vec![[A, B], [B, C], [C, A]], "closed"),
        ] {
            let error = walk(&curves, 0).unwrap_err();
            assert!(error.contains(reason), "{curves:?}: {error}");
        }
    }
}
