// SPDX-License-Identifier: Apache-2.0

use super::super::{AnchoredVertexUse, LoopBoundary, LoopRing, PcurveUse};
use super::reverse_uses;
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::ids::{CoedgeId, PcurveId, VertexId};

fn range(ends: [f64; 2]) -> DirectedParameterRange {
    DirectedParameterRange::new(ends).expect("a directed range")
}

fn use_of(name: &str, ends: Option<[f64; 2]>) -> PcurveUse {
    PcurveUse {
        parameter_range: ends.map(range),
        ..PcurveUse::new(PcurveId::mint(format!("test:reversal:pcurve#{name}")).expect("an id"))
    }
}

fn coedge(name: &str) -> CoedgeId {
    CoedgeId::mint(format!("test:reversal:coedge#{name}")).expect("an id")
}

fn pole(name: &str, after: &str, pcurves: Vec<PcurveUse>) -> AnchoredVertexUse {
    AnchoredVertexUse {
        pcurves,
        ..AnchoredVertexUse::new(
            VertexId::mint(format!("test:reversal:vertex#{name}")).expect("an id"),
            coedge(after),
        )
    }
}

#[test]
fn the_uses_of_a_coedge_change_their_order_and_their_direction() {
    let mut uses = vec![use_of("a", Some([0.0, 1.0])), use_of("b", Some([1.0, 2.0]))];
    reverse_uses(&mut uses, |_| Ok::<_, ()>(None)).expect("each use states an interval");
    assert_eq!(
        uses,
        [use_of("b", Some([2.0, 1.0])), use_of("a", Some([1.0, 0.0]))]
    );
}

#[test]
fn an_unstated_interval_comes_from_the_caller() {
    let uses = vec![use_of("a", Some([0.0, 1.0])), use_of("b", None)];
    let mut given = uses.clone();
    reverse_uses(&mut given, |_| Ok::<_, ()>(Some(range([3.0, 4.0])))).expect("an interval");
    assert_eq!(given[0], use_of("b", Some([4.0, 3.0])));
    let mut none = uses.clone();
    reverse_uses(&mut none, |_| Ok::<_, ()>(None)).expect("no interval");
    assert_eq!(none[0], use_of("b", None));
    let mut refused = uses.clone();
    assert_eq!(reverse_uses(&mut refused, |_| Err("none")), Err("none"));
    assert_eq!(refused, uses);
}

#[test]
fn a_pole_stays_between_its_two_coedges() {
    let ring = LoopRing::new(
        vec![coedge("a"), coedge("b"), coedge("c")],
        vec![
            pole("ab", "a", vec![use_of("p", Some([0.0, 1.0]))]),
            pole("bc-first", "b", Vec::new()),
            pole("bc-second", "b", Vec::new()),
            pole("ca", "c", Vec::new()),
        ],
    )
    .expect("a ring");
    let mut boundary = LoopBoundary::Ring(ring.clone());
    boundary
        .reverse(|_| Ok::<_, ()>(None))
        .expect("the ring turns");
    let turned = LoopRing::new(
        vec![coedge("c"), coedge("b"), coedge("a")],
        vec![
            pole("bc-second", "c", Vec::new()),
            pole("bc-first", "c", Vec::new()),
            pole("ab", "b", vec![use_of("p", Some([1.0, 0.0]))]),
            pole("ca", "a", Vec::new()),
        ],
    )
    .expect("a ring");
    assert_eq!(boundary, LoopBoundary::Ring(turned));
    boundary
        .reverse(|_| Ok::<_, ()>(None))
        .expect("the ring turns back");
    assert_eq!(boundary, LoopBoundary::Ring(ring));
}
