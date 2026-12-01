// SPDX-License-Identifier: Apache-2.0
//! Picks of a sketch that the picking feature owns (§6.1).

use super::*;
use crate::design::construction::{ConstructionInput, InputReference};
use crate::design::selection::Ordered;

#[test]
fn a_feature_picks_a_sketch_of_its_own() {
    let owned = |picks: Selection<Ordered>| {
        let mut operation = extrude();
        operation.profile = named(vec![sketch_pick()]);
        let mut ir = with(FeatureOperation::Extrude(Box::new(operation)));
        ir.design.sketches.push(Sketch {
            plane: SketchPlane::Placed(Box::new(Construction {
                inputs: vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(picks)),
                    value: None,
                    reversed: None,
                }],
                ..empty_construction()
            })),
            ..profile_sketch()
        });
        ir
    };
    assert_no_design_finding(&owned(unread()));
    assert_warning(
        &owned(named(vec![sketch_pick()])),
        "a back-edge of a dependency cycle",
    );
}
