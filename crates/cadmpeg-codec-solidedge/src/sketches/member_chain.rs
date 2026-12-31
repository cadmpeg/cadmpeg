// SPDX-License-Identifier: Apache-2.0
//! The chains that the members of a profile make, and the walk along an open
//! one, which its first listed member sets (`docs/formats/solidedge.md` §6.2,
//! §15.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_ir::design::regions::chains::Link;
use cadmpeg_ir::math::point_grid::PointGrid;

use super::current_members::EPS_ENDPOINT;

pub(crate) fn joints(ends: impl IntoIterator<Item = [(f64, f64); 2]>) -> Vec<[usize; 2]> {
    let mut points = PointGrid::<(f64, f64), 2>::new(EPS_ENDPOINT);
    ends.into_iter()
        .map(|ends| ends.map(|end| points.weld(end)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FirstMember {
    reversed: bool,
    pub(crate) beside: [Option<usize>; 2],
}

impl FirstMember {
    pub(crate) fn of(links: &[Link]) -> Option<Self> {
        let at = (0..links.len()).min_by_key(|at| links[*at].curve)?;
        let reversed = links[at].reversed;
        let link = |at: Option<usize>| Some(links.get(at?)?.curve);
        let mut beside = [link(at.checked_sub(1)), link(at.checked_add(1))];
        if reversed {
            beside.swap(0, 1);
        }
        Some(Self { reversed, beside })
    }

    pub(crate) fn runs_against(
        &self,
        links: &[Link],
        against: bool,
        member: usize,
    ) -> Option<bool> {
        let link = links.iter().find(|link| link.curve == member)?;
        Some(against ^ self.reversed ^ link.reversed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainAnchor {
    SingleCurve,
    FreeEnd,
    Interior,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenChainOrientation {
    pub(crate) reverse: bool,
    /// Whether the walk goes from the last link to the first.
    pub(crate) against_links: bool,
    pub(crate) anchor: ChainAnchor,
}

/// Orient an open sketch chain anchored at its lowest-indexed [`FirstMember`],
/// walking from a free end or towards the stored start when the first member
/// has neighbours at both ends (`docs/formats/solidedge.md` §6.2, §15.5).
pub(crate) fn orient_open_chain(
    links: &[Link],
    member_keys: &[u32],
    written: &[u32],
    clockwise: &BTreeSet<u32>,
) -> Result<OpenChainOrientation, &'static str> {
    let first = FirstMember::of(links).ok_or("empty chain")?;
    let (first_against, anchor) = match first.beside {
        [None, None] => (false, ChainAnchor::SingleCurve),
        [None, Some(_)] => (false, ChainAnchor::FreeEnd),
        [Some(_), None] => (true, ChainAnchor::FreeEnd),
        [Some(_), Some(_)] => (true, ChainAnchor::Interior),
    };
    let (stated, is_clockwise) = written
        .iter()
        .find_map(|key| {
            let link = links.iter().find(|link| member_keys[link.curve] == *key)?;
            Some((link.curve, clockwise.contains(key)))
        })
        .ok_or("the sketch states no curve of an open chain")?;
    let against = first
        .runs_against(links, first_against, stated)
        .ok_or("chain direction does not read")?;
    Ok(OpenChainOrientation {
        reverse: against ^ is_clockwise,
        against_links: first_against ^ first.reversed,
        anchor,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::regions::chains::{chains, Chain};

    use super::{joints, FirstMember};

    #[test]
    fn the_first_listed_member_knows_what_joins_its_stored_ends() {
        let [a, b, c, d] = [(0.0, 0.0), (1.0, 0.0), (2.0, 1.0), (3.0, 1.0)];
        for (curves, beside, last_against) in [
            (vec![[b, c], [c, d], [a, b]], [Some(2), Some(1)], false),
            (vec![[c, b], [c, d], [a, b]], [Some(1), Some(2)], true),
            (vec![[a, b], [c, d], [c, b]], [None, Some(2)], true),
            (vec![[a, b]], [None, None], false),
        ] {
            let last = curves.len() - 1;
            let found = chains(&joints(curves));
            let [Chain::Open(links)] = found.as_slice() else {
                panic!("one open chain");
            };
            let first = FirstMember::of(links).expect("a first member");
            assert_eq!(first.beside, beside);
            assert_eq!(first.runs_against(links, false, last), Some(last_against));
            assert_eq!(first.runs_against(links, true, last), Some(!last_against));
        }
    }
}
