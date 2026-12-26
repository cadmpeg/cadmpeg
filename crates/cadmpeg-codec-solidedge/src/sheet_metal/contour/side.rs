// SPDX-License-Identifier: Apache-2.0
//! The side of the profile on which the thickness of a contour flange lies
//! (`docs/formats/solidedge.md` §15.5).

use std::collections::BTreeSet;

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::document::CadIr;

use crate::psm::{Cluster, TypeTable};
use crate::sketches::current_members::curve_ends;
use crate::sketches::member_chain::{joints, orient_open_chain, ChainAnchor};

type Point = (f64, f64);

const FIRST_FREE_END: &str =
    "the walk is read from the free end of the first profile member, with \
                              side value 1 on its left";
const STORED_DIRECTION: &str =
    "the profile has one curve, and the walk is read in its stored direction";
const INTERIOR_START: &str = "the first profile member has a neighbour at each end, and the walk \
                              is read towards the stored start of that member";

#[derive(Debug, PartialEq, Eq)]
struct Walk {
    against: bool,
    assumed: &'static str,
}

fn anchor_note(anchor: ChainAnchor) -> &'static str {
    match anchor {
        ChainAnchor::SingleCurve => STORED_DIRECTION,
        ChainAnchor::FreeEnd => FIRST_FREE_END,
        ChainAnchor::Interior => INTERIOR_START,
    }
}

fn walk_chain(
    curves: &[[Point; 2]],
    member_keys: &[u32],
    written: &[u32],
    clockwise: &BTreeSet<u32>,
) -> Result<Walk, String> {
    let found = chains(&joints(curves.iter().copied()));
    let links = match found.as_slice() {
        [] => return Err("the profile has no line or arc".to_owned()),
        [Chain::Open(links)] => links,
        [Chain::Closed(_)] => return Err("the profile is closed".to_owned()),
        [Chain::Branched(_)] => return Err("the profile branches at an end".to_owned()),
        _ => return Err("the profile has more than one chain".to_owned()),
    };
    let unstated = "the first curve of the sketch is not in the profile";
    let orientation = orient_open_chain(links, member_keys, written, clockwise)
        .map_err(|_| unstated.to_owned())?;
    Ok(Walk {
        against: orientation.reverse,
        assumed: anchor_note(orientation.anchor),
    })
}

#[cfg(test)]
fn walk(curves: &[[Point; 2]], target: usize) -> Result<Walk, String> {
    let keys: Vec<u32> = (0..curves.len())
        .map(|i| u32::try_from(i).unwrap_or(u32::MAX))
        .collect();
    let target_key = u32::try_from(target).map_err(|_| "invalid target".to_owned())?;
    walk_chain(curves, &keys, &[target_key], &BTreeSet::new())
}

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
    let member_keys: Vec<u32> = curves.iter().map(|(member, _)| *member).collect();
    let written = crate::sketches::written_members(ir, profile, member_keys.iter().copied());
    let Some(&first) = written.first() else {
        return Err("the sketch of the profile states no curve".to_owned());
    };
    let curved_cw: BTreeSet<u32> = curves
        .iter()
        .filter(|(member, curve)| {
            matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Ellipse { .. })
                && clockwise.contains(member)
        })
        .map(|(member, _)| *member)
        .collect();
    let Walk { against, assumed } = walk_chain(&chain, &member_keys, &[first], &curved_cw)?;
    let side = if left ^ against {
        WallSide::Left
    } else {
        WallSide::Right
    };
    Ok((side, assumed))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{walk, Walk, FIRST_FREE_END, INTERIOR_START};

    const A: (f64, f64) = (0.0, 0.0);
    const B: (f64, f64) = (50.0, 0.0);
    const C: (f64, f64) = (50.0, 30.0);
    const D: (f64, f64) = (80.0, 30.0);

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
    fn a_first_curve_inside_the_chain_runs_towards_its_stored_start() {
        for curves in [vec![[B, C], [C, D], [A, B]], vec![[B, C], [A, B], [C, D]]] {
            assert_eq!(
                walk(&curves, 0).unwrap(),
                Walk {
                    against: true,
                    assumed: INTERIOR_START
                },
                "{curves:?}"
            );
        }
    }

    #[test]
    fn interior_first_member_agrees_with_open_side_walk_towards_stored_start() {
        // Middle segment [B, C] listed first, with end-neighbor [C, D] before start-neighbor [A, B].
        // Walking towards stored start of FirstMember sets against = true (matching extents/open_side).
        let walked = walk(&[[B, C], [C, D], [A, B]], 0).unwrap();
        assert!(
            walked.against,
            "interior FirstMember should walk towards stored start matching extents/open_side"
        );
    }
}
