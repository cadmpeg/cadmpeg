// SPDX-License-Identifier: Apache-2.0
//! Whether a round or a chamfer stops at its stored edges
//! (`docs/formats/solidedge.md` §7.3).

use cadmpeg_ir::design::selection::{
    MemberOrder, Picked, Picks, Propagation, RuleTerm, Selection, SelectionRule,
};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::units::FinitePoint3;

use super::EPS_SAME_VERTEX_MM;

/// The shape of a stored edge.
struct Edge {
    straight: bool,
    /// The two ends. `None` is a closed edge.
    ends: Option<[FinitePoint3; 2]>,
}

/// The stored edge of `pick`. `None` where its geometry does not read.
fn edge(pick: &Picked) -> Option<Edge> {
    let witness = pick.witness.as_ref()?;
    let straight = witness.direction.is_some();
    // A full circle has no ends. Another curve without ends does not state
    // where it stops.
    let closed = witness
        .curves
        .iter()
        .any(|curve| matches!(curve, InlineCurve::Circle(_)));
    (witness.endpoints.is_some() || closed).then_some(Edge {
        straight,
        ends: witness.endpoints,
    })
}

/// What the stored edges of a round state about where it stops.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The round stops at its stored edges.
    Stated,
    /// The round is assumed to stop at its stored edges.
    Assumed,
    Unknown,
}

/// Where the round that stores the edges `picks` in all its sets stops.
fn stop(picks: &[&Picked]) -> Stop {
    let Some(edges) = picks
        .iter()
        .map(|pick| edge(pick))
        .collect::<Option<Vec<_>>>()
    else {
        return Stop::Unknown;
    };
    let open = |index: usize, end: &FinitePoint3| {
        !edges.iter().enumerate().any(|(other, edge)| {
            other != index
                && edge
                    .ends
                    .iter()
                    .flatten()
                    .any(|met| end.get().vector_from(met.get()).norm() <= EPS_SAME_VERTEX_MM)
        })
    };
    let mut found = Stop::Stated;
    for (index, edge) in edges.iter().enumerate() {
        if edge.ends.iter().flatten().any(|end| open(index, end)) {
            if !edge.straight {
                return Stop::Unknown;
            }
            found = Stop::Assumed;
        }
    }
    found
}

/// States that the round with the edge selections `sets` stops at its stored
/// edges, where the edges allow it, and returns whether that is assumed. Other
/// selections stay as they are.
pub(super) fn state_round_stop<O: MemberOrder>(sets: &mut [&mut Selection<O>]) -> bool {
    let mut picks = Vec::new();
    for set in sets.iter() {
        let Picks::Named(seeds) = &set.picks else {
            return false;
        };
        picks.extend(seeds.as_slice());
    }
    let stop = stop(&picks);
    if stop == Stop::Unknown {
        return false;
    }
    stop_at_edges(sets);
    stop == Stop::Assumed
}

/// States each selection of named edges in `sets` with propagation off.
pub(super) fn stop_at_edges<O: MemberOrder>(sets: &mut [&mut Selection<O>]) {
    for set in sets {
        set.picks = match std::mem::replace(&mut set.picks, Picks::Unread) {
            Picks::Named(seeds) => Picks::Rule {
                terms: vec![RuleTerm {
                    rule: SelectionRule::Explicit,
                    seeds,
                    propagation: Some(Propagation::Off),
                }],
                excluded: Vec::new(),
                resolved: None,
            },
            other => other,
        };
    }
}
