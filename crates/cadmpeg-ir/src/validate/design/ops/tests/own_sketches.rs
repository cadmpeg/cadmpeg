// SPDX-License-Identifier: Apache-2.0
//! Picks of a sketch that the picking feature owns (§6.1).

use super::*;
use crate::design::construction::{ConstructionInput, InputReference};
use crate::design::ops::sketch::{Derivation, DerivationMode, EntityForm};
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
        "depend on each other in a cycle",
    );
}

#[test]
fn a_record_of_a_sketch_picks_an_entity_of_that_sketch() {
    for at in [Anchor::Input, Anchor::Current] {
        let mut ir = sketched();
        let mut derived = sketch_entity("derived", PlanarCurve::Point(point(0.0, 0.0)), Vec::new());
        derived.definition = EntityDefinition::Defined {
            form: Box::new(EntityForm::Derived(Box::new(Derivation {
                mode: DerivationMode::Include,
                source: Selection {
                    at,
                    ..named(vec![sketch_entity_pick("line")])
                },
                piece: None,
                link: None,
            }))),
            solved: None,
        };
        ir.design.sketch_entities.push(derived);
        let findings = design_findings(&ir);
        assert!(
            !findings.iter().any(|finding| finding
                .message
                .contains("depend on each other in a cycle")
                || finding.message.contains("does not depend-order before")),
            "{findings:#?}"
        );
    }
}
