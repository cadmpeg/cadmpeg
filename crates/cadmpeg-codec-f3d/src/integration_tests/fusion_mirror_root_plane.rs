// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a body Mirror in a turned component across a
//! construction plane of the root component.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, wire};

const EPS_PLANE: f64 = 1.0e-6;

#[test]
fn a_mirror_across_a_root_plane_states_the_plane_in_its_own_component() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/mirror_body_root_plane.f3d"
    ));
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let mirror = operation(feature(&ir, "Mirror"), "pattern");
    assert_eq!(picks(&mirror["seeds"]["bodies"]).len(), 1, "{mirror}");
    let plane = &mirror["layout"]["value"]["plane"]["resolved"];
    let number = |field: &str, axis: &str| {
        plane[field][axis]
            .as_f64()
            .unwrap_or_else(|| panic!("{mirror} {losses:#?}"))
    };
    // Fusion reads the seed at x = 0 to 20 mm and the copy at x = 80 to
    // 100 mm in the component, with equal y and z.
    let middle = f64::midpoint(0.0, 100.0);
    assert!(
        (number("origin", "x") - middle).abs() < EPS_PLANE,
        "{plane}"
    );
    assert!((number("normal", "x").abs() - 1.0).abs() < EPS_PLANE);
    assert!(number("normal", "y").abs() < EPS_PLANE, "{plane}");
    assert!(number("normal", "z").abs() < EPS_PLANE, "{plane}");
    for code in [
        F3dLossCode::FeatureMirrorOriginPlaneFrameAssumed,
        F3dLossCode::FeatureMirrorWorkPlaneFrameAssumed,
    ] {
        assert!(losses.iter().all(|loss| loss.code != code.kind()));
    }
}
