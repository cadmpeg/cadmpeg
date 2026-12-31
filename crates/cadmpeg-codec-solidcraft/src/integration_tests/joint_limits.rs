// SPDX-License-Identifier: Apache-2.0
//! The values and the limits of a joint, read and written back, and the colour
//! index of a component.

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Joint, JointKind};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::CadIr;
use serde_json::Value;

fn pair(kind: &str, flip: bool, values: &Value, limits: &Value) -> Value {
    let snap = json!({"type": "frame", "origin": [0.0, 0.0, 0.0], "x": [1.0, 0.0, 0.0],
        "z": [0.0, 0.0, 1.0]});
    json!({
        "format": "solidcraft/87", "name": "Pair", "units": "mm", "params": [], "features": [],
        "components": [{"id": 1, "name": "Part", "parent": 0, "identification_color_index": 3}],
        "occurrences": [{"id": 1, "component": 1, "parent": 0}, {"id": 2, "component": 1, "parent": 0}],
        "assembly": {"joints": [
            {"id": 1, "name": "Joint", "kind": kind, "flip": flip, "values": values,
             "limits": limits, "offset_xy": [1.0, 2.0], "offset": 5.0, "angle": 0.5,
             "a": {"occurrence": 1, "snap": snap}, "b": {"occurrence": 2, "snap": snap}}
        ]}
    })
}

fn joint(ir: &CadIr) -> &Joint {
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature")
    };
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("a joint")
    };
    joint
}

fn written(ir: &CadIr) -> Result<Value, EncodeError> {
    let plan = crate::test_support::encoder().plan(
        EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
    )?;
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)?;
    let document: Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    Ok(document["assembly"]["joints"][0].clone())
}

#[test]
fn a_joint_with_limits_is_written_as_it_was_read() {
    for (kind, values, limits) in [
        ("revolute", json!([-0.25]), json!([[-0.5, 1.0]])),
        ("revolute", json!([0.25]), json!([null])),
        ("slider", json!([2.0]), json!([[0.0, 10.0]])),
        (
            "cylindrical",
            json!([0.25, 7.0]),
            json!([null, [-5.0, 5.0]]),
        ),
        (
            "cylindrical",
            json!([0.25, 7.0]),
            json!([[-0.5, 1.0], [-5.0, 8.0]]),
        ),
    ] {
        for flip in [false, true] {
            let ir = crate::test_support::design_ir(&pair(kind, flip, &values, &limits));
            let record = written(&ir).unwrap();
            assert_eq!(record["kind"], kind);
            assert_eq!(record["flip"], flip);
            assert_eq!(record["values"], values, "{kind}");
            assert_eq!(record["limits"], limits, "{kind}");
            assert_eq!(record["offset"], 5.0);
            assert_eq!(record["angle"], 0.5);
        }
    }
}

#[test]
fn the_limits_of_a_joint_start_where_its_frames_meet() {
    for flip in [false, true] {
        for limits in [
            json!([[-0.5, 1.0], [0.0, 10.0]]),
            json!([[1.0, -0.5], [10.0, 0.0]]),
        ] {
            let ir = crate::test_support::design_ir(&pair(
                "cylindrical",
                flip,
                &json!([0.25, 2.0]),
                &limits,
            ));
            let JointKind::Motion { limits: found, .. } = &joint(&ir).kind else {
                panic!("a motion")
            };
            let [AxisLimits::Rotation {
                limits: Some(turn), ..
            }, AxisLimits::Translation {
                limits: Some(slide),
                ..
            }] = found.as_slice()
            else {
                panic!("two limits")
            };
            let angle = |value| Some(Dimension::Literal(Angle::new(value).unwrap()));
            let length = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
            assert_eq!((&turn.min, &turn.max), (&angle(0.0), &angle(1.5)));
            assert_eq!((&slide.min, &slide.max), (&length(5.0), &length(15.0)));
        }
    }
}

#[test]
fn a_joint_limit_with_one_side_costs_only_the_limit() {
    let mut ir = crate::test_support::design_ir(&pair(
        "revolute",
        false,
        &json!([0.0]),
        &json!([[-0.5, 1.0]]),
    ));
    let FeatureOperation::Joint(joint) = &mut ir.design.features[0].definition.operation else {
        panic!("a joint")
    };
    let JointKind::Motion { limits, .. } = &mut joint.kind else {
        panic!("a motion")
    };
    let [AxisLimits::Rotation {
        limits: Some(limits),
        ..
    }] = limits.as_mut_slice()
    else {
        panic!("one limit")
    };
    limits.max = None;
    let record = written(&ir).unwrap();
    assert_eq!(record["kind"], "revolute");
    assert_eq!(record["limits"], json!([null]));
}

#[test]
fn a_reversed_joint_limit_is_not_written() {
    let mut ir = crate::test_support::design_ir(&pair(
        "revolute",
        false,
        &json!([0.0]),
        &json!([[-0.5, 1.0]]),
    ));
    let FeatureOperation::Joint(joint) = &mut ir.design.features[0].definition.operation else {
        panic!("a joint")
    };
    let JointKind::Motion { limits, .. } = &mut joint.kind else {
        panic!("a motion")
    };
    let [AxisLimits::Rotation {
        limits: Some(limits),
        ..
    }] = limits.as_mut_slice()
    else {
        panic!("one limit")
    };
    std::mem::swap(&mut limits.min, &mut limits.max);
    let record = written(&ir).unwrap();
    assert_eq!(record["limits"], json!([null]));
}

#[test]
fn a_relation_joint_is_written_as_it_was_read() {
    for kind in ["parallel", "perpendicular", "angle"] {
        for flip in [false, true] {
            let ir = crate::test_support::design_ir(&pair(kind, flip, &json!([]), &json!([])));
            let record = written(&ir).unwrap();
            assert_eq!(record["kind"], kind);
            assert_eq!(record["flip"], flip);
            assert_eq!(record["a"]["occurrence"], 1);
            assert_eq!(record["b"]["occurrence"], 2);
            if kind == "angle" {
                assert_eq!(record["angle"], 0.5);
            }
        }
    }
}
