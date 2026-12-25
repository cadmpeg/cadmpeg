// SPDX-License-Identifier: Apache-2.0
//! The chains that the members of a profile make, and the walk along an open
//! one, which its first listed member sets (`docs/formats/solidedge.md` §6.2,
//! §15.5).

use cadmpeg_ir::design::regions::chains::Link;
use cadmpeg_ir::math::point_grid::PointGrid;

use super::current_members::EPS_ENDPOINT;

/// The joints at the ends of each curve. Curve ends that are one point have
/// one joint.
pub(crate) fn joints(ends: impl IntoIterator<Item = [(f64, f64); 2]>) -> Vec<[usize; 2]> {
    let mut points = PointGrid::<(f64, f64), 2>::new(EPS_ENDPOINT);
    ends.into_iter()
        .map(|ends| ends.map(|end| points.weld(end)))
        .collect()
}

/// The first listed member of an open chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FirstMember {
    reversed: bool,
    /// The members that join its stored start and its stored end.
    pub(crate) beside: [Option<usize>; 2],
}

impl FirstMember {
    /// The member of the open chain `links` that comes first in the list.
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

    /// Whether the walk that runs this member against its stored direction, or
    /// along it where `against` is false, runs `member` of the same chain
    /// against its own.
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
