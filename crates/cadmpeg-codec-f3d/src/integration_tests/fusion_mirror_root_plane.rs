// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a body Mirror in a turned component across a
//! construction plane of the root component, and a save of one Mirror of bodies
//! in three components across an origin plane of the root component.

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use serde_json::Value;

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
    let [input] = rows(&mirror["layout"]["value"]["plane"]["inputs"]) else {
        panic!("one input: {mirror}")
    };
    let [pick] = picks(&input["reference"]["value"]) else {
        panic!("one pick: {input}")
    };
    assert_eq!(pick["target"]["kind"], "datum", "{pick}");
    assert_reached_from_the_root(pick);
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

/// `pick` lies in the root component, which places the component of the Mirror.
fn assert_reached_from_the_root(pick: &Value) {
    let context = &pick["context"];
    assert_eq!(context["kind"], "in_context", "{pick}");
    assert_eq!(rows(&context["value"]["own"]).len(), 1, "{pick}");
    assert!(context["value"]["target"].is_null(), "{pick}");
}

#[test]
fn a_mirror_across_a_root_origin_plane_names_the_plane_and_its_component() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/mirror_bodies_root_origin_plane.f3d"
    ));
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    // Fusion reads each copy in the frame of its component. The middle between
    // it and the seed is y = -5 mm in A, x = -10 mm in B and y = 0 mm in the
    // root component.
    let mut expected: Vec<(&str, f64, bool)> =
        vec![("y", -5.0, true), ("x", -10.0, true), ("y", 0.0, false)];
    for feature in rows(&ir["design"]["features"]) {
        if feature["definition"]["operation"]["kind"] != "pattern" {
            continue;
        }
        let plane = &operation(feature, "pattern")["layout"]["value"]["plane"];
        let [input] = rows(&plane["inputs"]) else {
            panic!("one input: {plane}")
        };
        let [pick] = picks(&input["reference"]["value"]) else {
            panic!("one pick: {input}")
        };
        assert_eq!(pick["target"]["kind"], "principal", "{pick}");
        assert_eq!(pick["target"]["value"]["entity"], "xz_plane", "{pick}");
        let number = |field: &str, axis: &str| plane["resolved"][field][axis].as_f64().unwrap();
        let at = expected.iter().position(|(axis, height, _)| {
            (number("normal", axis).abs() - 1.0).abs() < EPS_PLANE
                && (number("origin", axis) - height).abs() < EPS_PLANE
        });
        let (_, _, elsewhere) = expected.remove(at.unwrap_or_else(|| panic!("{plane}")));
        if elsewhere {
            assert_reached_from_the_root(pick);
        } else {
            assert!(pick["context"].is_null(), "{pick}");
        }
    }
    assert!(expected.is_empty(), "{expected:?} {losses:#?}");
}
