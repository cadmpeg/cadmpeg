// SPDX-License-Identifier: Apache-2.0
//! The number of solids that the file saves for the active configuration.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::{BodyKind, Unstated};

use super::super::{saved_solids, states_each_body};
use crate::brep::site::Brep;
use crate::loss::SldprtLossCode;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::{owned_triangle, triangle_sheet};
use crate::SldprtCodec;

/// A part whose one partition holds two solids, and their ids.
fn two_solids() -> (CadIr, Vec<BodyId>) {
    let body = triangle_sheet(&[owned_triangle(0, 500, 0.0), owned_triangle(200, 501, 10.0)])
        .stream_body();
    let (ir, _, _) = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap()
        .into_parts();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(bodies.len(), 2);
    assert!(ir
        .geometry
        .bodies
        .iter()
        .all(|body| body.kind == BodyKind::Solid));
    (ir, bodies)
}

#[test]
fn a_surface_body_is_no_saved_solid() {
    let (mut ir, bodies) = two_solids();
    let partitions = [(0, bodies.clone())];
    assert_eq!(saved_solids(&ir, &partitions, &bodies), Some(2));
    ir.geometry.bodies[1].kind = BodyKind::Sheet;
    assert_eq!(saved_solids(&ir, &partitions, &bodies), Some(1));
}

#[test]
fn a_body_that_is_not_fully_stated_leaves_the_count_unread() {
    let (ir, bodies) = two_solids();
    let partitions = [(0, bodies.clone())];
    let mut mixed = ir.clone();
    mixed.geometry.bodies[1].kind = BodyKind::General;
    assert_eq!(saved_solids(&mixed, &partitions, &bodies), None);
    let mut partial = ir;
    partial.geometry.bodies[1].unstated = Some(Unstated::Members);
    assert_eq!(saved_solids(&partial, &partitions, &bodies), None);
}

#[test]
fn a_body_outside_the_active_partition_leaves_the_count_unread() {
    let (ir, bodies) = two_solids();
    let [own, other] = bodies.as_slice() else {
        panic!("two bodies")
    };
    let own = vec![own.clone()];
    assert_eq!(saved_solids(&ir, &[(0, own.clone())], &bodies), None);
    assert_eq!(saved_solids(&ir, &[(1, bodies.clone())], &bodies), None);
    assert_eq!(saved_solids(&ir, &[(0, bodies.clone())], &[]), None);
    let partitions = [(0, own.clone()), (1, vec![other.clone()])];
    assert_eq!(saved_solids(&ir, &partitions, &own), Some(1));
    let repeated = [(0, own.clone()), (0, vec![other.clone()])];
    assert_eq!(saved_solids(&ir, &repeated, &own), None);
}

#[test]
fn a_body_left_out_or_derived_leaves_the_geometry_incomplete() {
    assert!(states_each_body(&Brep::default()));
    let mut derived = Brep::default();
    derived.stats.synthetic_body_grouping = true;
    assert!(!states_each_body(&derived));
    let mut unclaimed = Brep::default();
    unclaimed.stats.unclaimed_faces = 1;
    assert!(!states_each_body(&unclaimed));
    for code in [
        SldprtLossCode::TopologyOwnershipWithheld,
        SldprtLossCode::GeometryImportedBodiesNotTransferred,
        SldprtLossCode::GeometryBodiesNotTransferred,
        SldprtLossCode::ConfigActivePartitionUnread,
    ] {
        let mut withheld = Brep::default();
        withheld.losses.push(code.note("a body is left out"));
        assert!(!states_each_body(&withheld));
    }
}
