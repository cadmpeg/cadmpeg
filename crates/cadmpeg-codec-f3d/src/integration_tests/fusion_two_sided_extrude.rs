// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save of two-sided distance Extrudes with every sign pair of
//! their side distances, wall-thickness Extrudes, and a drafted Extrude.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, scalar, wire};
use crate::F3dCodec;

fn decoded() -> (serde_json::Value, crate::native::F3dNative) {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_two_sided_signs.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    (
        wire(result.ir()),
        crate::test_support::native_fixture::f3d_native(result.ir()),
    )
}

/// The interval of the solid along the profile normal. The sketch lies on XY,
/// so this is the z range of the body.
fn span(ir: &serde_json::Value, extrude: &serde_json::Value) -> (f64, f64) {
    let direction = &extrude["direction"];
    assert_eq!(direction["kind"], "profile_normal", "{extrude}");
    let sense = match direction["reversed"]["value"].as_bool() {
        Some(true) => -1.0,
        Some(false) => 1.0,
        None => panic!("direction {direction}"),
    };
    assert_eq!(extrude["origin"]["kind"], "profile_plane", "{extrude}");
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    let amount = |key: &str| {
        assert_eq!(span[key]["kind"], "amount", "{extrude}");
        sense * scalar(ir, &span[key]["value"])
    };
    // The start is measured against the direction.
    let (a, b) = (-amount("start"), amount("end"));
    (a.min(b), a.max(b))
}

#[test]
fn two_sided_distances_of_every_sign_pair_span_the_final_bodies() {
    let (ir, _) = decoded();
    // Side one / side two in millimetres, and the z range of the final body.
    for (name, expected) in [
        ("Extrude1", (5.0, 20.0)),   // +20 / -5
        ("Extrude2", (-20.0, -5.0)), // -20 / +5
        ("Extrude3", (-20.0, 5.0)),  // -20 / -5
        ("Extrude4", (-5.0, 20.0)),  // +20 / +5
    ] {
        let extrude = operation(feature(&ir, name), "extrude");
        let (low, high) = span(&ir, extrude);
        assert!(
            (low - expected.0).abs() < 1e-9 && (high - expected.1).abs() < 1e-9,
            "{name}: {low}..{high}, expected {expected:?}: {extrude}"
        );
    }
}

/// Draft and wall thickness are native options of a typed Extrude that does
/// not state all its members.
#[test]
fn drafted_and_wall_thickness_extrudes_keep_their_native_options() {
    let (ir, native) = decoded();
    for (name, options) in [
        (
            "Extrude6",
            &["f3d:Side1WallThickness", "f3d:Side2WallThickness"][..],
        ),
        ("Extrude7", &["f3d:TaperAngle"][..]),
    ] {
        let feature = feature(&ir, name);
        let extrude = operation(feature, "extrude");
        for option in options {
            assert!(!extrude["native_options"][*option].is_null(), "{extrude}");
        }
        assert_eq!(feature["unstated"], "members", "{feature}");
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| Some(scope.id.as_str()) == feature["native_ref"].as_str())
            .unwrap();
        let scopes = std::slice::from_ref(scope);
        let projected = crate::test_support::with_decode_context(|ctx| {
            let timelines = crate::design::test_support::synthetic_feature_timelines(scopes);
            crate::design::feature_project::project_parameter_design_with_edge_identities(
                ctx,
                &crate::design::feature_project::ProjectInputs {
                    native: &native.design_parameters,
                    owners: &native.design_parameter_owners,
                    scopes,
                    timelines: &timelines,
                    construction_groups: &native.design_construction_operand_groups,
                    face_operands: &native.design_face_operands,
                    placements: &native.design_sketch_placements,
                    ..Default::default()
                },
            )
            .unwrap()
        });
        let [projected] = projected.features.as_slice() else {
            panic!("one extrusion")
        };
        assert!(!matches!(
            projected.evaluation.definition(),
            cadmpeg_ir::features::FeatureDefinition::Operation(
                cadmpeg_ir::features::FeatureOperation::Extrude { .. }
            )
        ));
    }
}
