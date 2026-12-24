// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save of a Pipe that intersects a block.

use crate::test_support::design_facts::{bodies_after, feature, operation, resolved_bodies, wire};

#[test]
fn a_pipe_that_intersects_targets_its_block() {
    let result = crate::test_support::native_fixture::decode_full(include_bytes!(
        "../../../../corpus/f3d/pipe_intersect.f3d"
    ));
    let wire = wire(result.ir());
    let sweep = operation(feature(&wire, "Pipe1"), "sweep");
    let boolean = &sweep["output"]["boolean"];
    assert_eq!(boolean["op"]["kind"], "intersect", "{sweep}");
    let targets: Vec<_> = bodies_after(&wire, feature(&wire, "Extrude1"))
        .into_iter()
        .collect();
    assert_eq!(targets.len(), 1);
    assert_eq!(resolved_bodies(&boolean["targets"]), targets);
}
