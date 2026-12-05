// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::TransformStep;

fn bundle(mode: &str, output: &str, limit: &str, reverse: bool) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["featureType"] = json!("moveFace");
            value["features"][2]["parameters"] = json!([
                {"parameterId":"outputType","value":output},
                {"parameterId":"moveFaceType","value":mode},
                {"parameterId":"limitType","value":limit},
                {"parameterId":"oppositeDirection","value":reverse},
                {"parameterId":"moveFaces","queries":[{"deterministicIds":["face"]}]},
                {"parameterId":"direction","queries":[{"deterministicIds":["upright"]}]},
                {"parameterId":"axis","queries":[{"deterministicIds":["upright"]}]},
                {"parameterId":"offsetDistance","expression":"3 mm"},
                {"parameterId":"translationDistance","expression":"7 mm"},
                {"parameterId":"angle","expression":"90 deg"}
            ]);
        }
    })
}

#[test]
fn face_offset_moves_along_signed_normal() {
    for reverse in [false, true] {
        let result = review::decode(&bundle("OFFSET", "MOVE", "BLIND", reverse));
        let operation = &result
            .ir()
            .design
            .features
            .iter()
            .find(|f| matches!(f.definition.operation, FeatureOperation::Offset(_)))
            .unwrap()
            .definition
            .operation;
        let FeatureOperation::Offset(offset) = operation else {
            unreachable!()
        };
        let Some(Dimension::Literal(distance)) = &offset.sets[0].distance else {
            panic!("literal offset")
        };
        assert_eq!(distance.get(), if reverse { -3.0 } else { 3.0 });
        review::validate(result);
    }
}

#[test]
fn face_translation_uses_direction_and_blind_distance() {
    let result = review::decode(&bundle("TRANSLATE", "MOVE", "BLIND", true));
    let moved = result
        .ir()
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            FeatureOperation::MoveFaces(m) => Some(m),
            _ => None,
        })
        .unwrap();
    let TransformStep::Translate {
        direction,
        distance: Some(Dimension::Literal(distance)),
    } = &moved.transformation.steps[0]
    else {
        panic!("translation")
    };
    assert_eq!(distance.get(), -7.0);
    assert!(direction.resolved.is_some());
    review::validate(result);
}

#[test]
fn face_rotation_uses_axis_and_signed_angle() {
    let result = review::decode(&bundle("ROTATE", "MOVE", "BLIND", true));
    let moved = result
        .ir()
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            FeatureOperation::MoveFaces(m) => Some(m),
            _ => None,
        })
        .unwrap();
    let TransformStep::Rotate {
        axis,
        angle: Some(Dimension::Literal(angle)),
    } = &moved.transformation.steps[0]
    else {
        panic!("rotation")
    };
    assert!((angle.get() + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!(axis.resolved.is_some());
    review::validate(result);
}

#[test]
fn face_creation_and_entity_limits_retain_native_controls() {
    for (output, limit) in [("CREATE", "BLIND"), ("MOVE", "UP_TO_ENTITY")] {
        let result = review::decode(&bundle("TRANSLATE", output, limit, false));
        assert_eq!(
            review::design_operation(result.ir(), "Corner round")["kind"],
            "native"
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|l| l.code.to_string() == "onshape/move-face.native"));
        review::validate(result);
    }
}
