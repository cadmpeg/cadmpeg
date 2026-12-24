// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Extrudes to a cylinder face that the profile meets
//! twice. One ends at the near side of the cylinder, and one at the far side.

use crate::test_support::design_facts::{feature, operation, wire};

/// Whether `Extrude2` ends at the farthest place of its target.
fn ends_farthest(bytes: &'static [u8]) -> bool {
    let result = super::corpus_decode(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    let end = &extrude["span"]["end"];
    assert_eq!(end["kind"], "to_geometry", "{extrude}");
    let far = &end["value"]["far"];
    assert_eq!(far["kind"], "literal", "{extrude}");
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::FeatureExtrudeTargetWordAssumed.kind()),
        "the word is settled"
    );
    far["value"].as_bool().expect("a flag")
}

#[test]
fn an_extrusion_ends_at_the_near_or_the_far_side_of_a_cylinder() {
    assert!(!ends_farthest(include_bytes!(
        "../../../../corpus/f3d/extrude_to_cylinder_face.f3d"
    )));
    assert!(ends_farthest(include_bytes!(
        "../../../../corpus/f3d/extrude_to_cylinder_far_side.f3d"
    )));
}
