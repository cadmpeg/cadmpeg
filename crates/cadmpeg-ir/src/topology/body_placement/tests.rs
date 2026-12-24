// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use cadmpeg_core::decode::test_support::service_decode_context;

use super::super::body_reach::tests::{add_curve, id, placed_composite, twin};
use super::{placed_records, BodyCopies, SharedRecord};
use crate::document::Topology;
use crate::examples::unit_cube;
use crate::ids::CoedgeId;
use crate::topology::body_reach::{is_self_contained, BodyIndex, ReachedIds, UsedRecord};
use crate::topology::{radial_rings, Body, LoopBoundary, LoopRing};
use crate::transform::Transform;

const COPIES: &str = "test:placed";

fn shifted() -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, 25.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("a translation")
}

/// Shifts the second cube.
fn placement(body: &Body) -> Option<Transform> {
    body.id
        .as_str()
        .starts_with("synthetic:twin:")
        .then(shifted)
}

/// The unit cube with a composite curve on its first edge.
fn cube() -> Topology {
    let mut geometry = unit_cube().expect("the example builds").geometry;
    let piece = add_curve(&mut geometry, "piece");
    geometry.curves[0].geometry = placed_composite(&[piece]);
    geometry
}

/// [`cube`] and a second cube whose first edge is the one of the first cube.
fn cubes_on_one_edge() -> Topology {
    let mut geometry = cube();
    geometry.append(twin());
    let own = geometry.edges[0].id.as_str().replace(":cube:", ":twin:");
    for coedge in &mut geometry.coedges {
        if coedge.edge.as_str() == own {
            coedge.edge = geometry.edges[0].id.clone();
        }
    }
    radial_rings::link(&mut geometry.coedges);
    geometry
}

fn reach(geometry: &Topology, body: usize) -> ReachedIds<'_> {
    BodyIndex::new(geometry).reach(UsedRecord::Body(&geometry.bodies[body].id))
}

#[test]
fn bodies_under_one_placement_or_with_no_common_record_need_no_copy() {
    let shared = cubes_on_one_edge();
    assert!(BodyCopies::plan(&shared, COPIES, |_| Some(shifted()))
        .unwrap()
        .is_none());
    let mut apart = cube();
    apart.append(twin());
    assert!(BodyCopies::plan(&apart, COPIES, placement)
        .unwrap()
        .is_none());
}

#[test]
fn a_second_placement_of_a_shared_edge_gets_the_edge_and_all_below_it_as_copies() {
    let ctx = service_decode_context();
    let mut geometry = cubes_on_one_edge();
    let before: BTreeSet<String> = (reach(&geometry, 0).union(&reach(&geometry, 1)))
        .map(|id| (*id).to_owned())
        .collect();
    BodyCopies::plan(&geometry, COPIES, placement)
        .unwrap()
        .expect("the second cube needs copies")
        .make(&ctx, &mut geometry)
        .unwrap();

    let [first, second] = [0, 1].map(|body| reach(&geometry, body));
    assert!(first.is_disjoint(&second));
    assert!(is_self_contained(&ctx, &geometry, &first).unwrap());
    assert!(is_self_contained(&ctx, &geometry, &second).unwrap());
    assert_eq!(geometry.subset(|id| first.contains(id)), cube());
    let copies: BTreeSet<_> = (second.iter())
        .filter(|id| !before.contains(**id))
        .copied()
        .collect();
    let of = |kind: &str, record: &str| format!("{COPIES}:{kind}#{record}@synthetic:twin:body/0");
    let expected = [
        of("curve", "synthetic:cube:curve/0"),
        of("curve", "test:model:curve/piece"),
        of("edge", "synthetic:cube:edge/0"),
        of("point", "synthetic:cube:point/0"),
        of("point", "synthetic:cube:point/1"),
        of("vertex", "synthetic:cube:vertex/0"),
        of("vertex", "synthetic:cube:vertex/1"),
    ];
    assert_eq!(copies, expected.iter().map(String::as_str).collect());
}

#[test]
fn a_coedge_that_two_placed_bodies_use_is_named() {
    let mut geometry = cube();
    geometry.append(twin());
    let coedge: CoedgeId = geometry.coedges[0].id.clone();
    let body = geometry.bodies[1].id.clone();
    let last = geometry.loops.len() - 1;
    geometry.loops[last].boundary = LoopBoundary::Ring(
        LoopRing::new(vec![coedge.clone()], Vec::new()).expect("a ring of one coedge"),
    );
    assert_eq!(
        BodyCopies::plan(&geometry, COPIES, placement).unwrap_err(),
        SharedRecord {
            kind: "coedge",
            id: coedge.to_string(),
            body,
        }
    );
}

#[test]
fn the_placed_records_are_those_that_the_placed_body_uses() {
    let mut geometry = cube();
    geometry.append(twin());
    geometry.curves.push({
        let mut curve = geometry.curves[1].clone();
        curve.id = id("curve", "of-no-body");
        curve
    });
    let placed = placed_records(&geometry, placement);
    let body = &geometry.bodies[1].id;
    assert!(placed.values().all(|record| *record == (shifted(), body)));
    assert_eq!(
        placed.keys().copied().collect::<ReachedIds<'_>>(),
        reach(&geometry, 1)
    );
}
