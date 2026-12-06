// SPDX-License-Identifier: Apache-2.0
//! Where the name of a sketch stands (§6.1).

use super::*;

#[test]
fn a_sketch_that_a_sketch_feature_owns_has_no_name_and_one_in_another_feature_may() {
    let beside = "the sketch has a name, and its owner";
    let mut ir = extruding(|_| {});
    assert_no_design_finding(&ir);
    ir.design.sketches[0].name = Some("Sketch1".to_owned());
    assert_finding(&ir, beside);
    ir.design.sketches[0].owner = feature("extrude");
    assert_no_finding_containing(&ir, beside);
}
