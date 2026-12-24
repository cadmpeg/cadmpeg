// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of a Pipe that cuts a block and of one that intersects it.

use crate::test_support::design_facts::{bodies_after, feature, operation, resolved_bodies, wire};

/// `Pipe1` applies `boolean_op` to the one body that `Extrude1` makes.
fn targets_its_block(bytes: &'static [u8], boolean_op: &str) {
    let result = crate::test_support::native_fixture::decode_full(bytes);
    let wire = wire(result.ir());
    let sweep = operation(feature(&wire, "Pipe1"), "sweep");
    let boolean = &sweep["output"]["boolean"];
    assert_eq!(boolean["op"]["kind"], boolean_op, "{sweep}");
    let targets: Vec<_> = bodies_after(&wire, feature(&wire, "Extrude1"))
        .into_iter()
        .collect();
    assert_eq!(targets.len(), 1);
    assert_eq!(resolved_bodies(&boolean["targets"]), targets);
}

#[test]
fn a_pipe_that_cuts_targets_its_block() {
    targets_its_block(include_bytes!("../../../../corpus/f3d/pipe_cut.f3d"), "cut");
}

#[test]
fn a_pipe_that_intersects_targets_its_block() {
    targets_its_block(
        include_bytes!("../../../../corpus/f3d/pipe_intersect.f3d"),
        "intersect",
    );
}
