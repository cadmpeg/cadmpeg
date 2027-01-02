// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::test_support::service_decode_context;

use super::{is_self_contained, BodyIndex, UsedRecord};
use crate::test_support::topology::{add_curve, cube_with_every_use, twin};

#[test]
fn a_body_uses_what_its_topology_names_and_no_body_that_shares_a_radial_ring() {
    let ctx = service_decode_context();
    let cube = cube_with_every_use();
    let mut both = cube.clone();
    both.append(twin());
    add_curve(&mut both, "of-no-body");
    let beyond = both.coedges.len() - 1;
    both.coedges[beyond].radial_next = both.coedges[0].radial_next.clone();
    both.coedges[0].radial_next = both.coedges[beyond].id.clone();

    let reached = BodyIndex::new(&both).reach(UsedRecord::Body(&both.bodies[0].id));
    assert_eq!(both.subset(|id| reached.contains(id)), cube);
    let part = BodyIndex::new(&both).part([UsedRecord::Body(&both.bodies[0].id)]);
    assert_eq!(part, cube);
    assert_eq!(BodyIndex::new(&both).subset(&reached), cube);
    let mut retained = both.clone();
    retained.cut_to(|id| reached.contains(id));
    assert_eq!(retained, cube);
    assert!(is_self_contained(&ctx, &cube, &reached).unwrap());
    assert!(!is_self_contained(&ctx, &both, &reached).unwrap());
}

#[test]
fn a_set_with_a_missing_or_a_repeated_record_is_not_self_contained() {
    let ctx = service_decode_context();
    let cube = cube_with_every_use();
    let reached = BodyIndex::new(&cube).reach(UsedRecord::Body(&cube.bodies[0].id));
    let mut missing = cube.clone();
    missing.surfaces.pop();
    assert!(!is_self_contained(&ctx, &missing, &reached).unwrap());
    let mut repeated = cube.clone();
    repeated.points.push(cube.points[0].clone());
    assert!(!is_self_contained(&ctx, &repeated, &reached).unwrap());
}
