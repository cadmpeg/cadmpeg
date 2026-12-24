// SPDX-License-Identifier: Apache-2.0
//! `UsdPhysics` records decode in IR units and survive a write.

use cadmpeg_ir::design::construction::{FrameAxis as DesignAxis, InputReference, PostStep};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, Coupling, Joint, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::scalar::{Angle, Length};

use crate::test_support::{decode, encode, solver_value};

/// Relative agreement of a binary32 attribute with its scaled value.
const FLOAT_TOLERANCE: f64 = 1e-6;

/// The design joint of the joint prim at `path`.
fn joint_feature<'ir>(ir: &'ir mut cadmpeg_ir::CadIr, path: &str) -> &'ir mut Joint {
    let id = crate::ids::joint_feature(path);
    let feature = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == id)
        .unwrap_or_else(|| panic!("no joint feature of {path}"));
    let FeatureOperation::Joint(joint) = &mut feature.definition.operation else {
        panic!("{path} is not a joint feature");
    };
    joint
}

fn joints(ir: &cadmpeg_ir::CadIr) -> Vec<&Joint> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(joint.as_ref()),
            _ => None,
        })
        .collect()
}

fn close(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= FLOAT_TOLERANCE * expected.abs().max(1.0)
}

const LAYER: &str = "#usda 1.0\n(\n    metersPerUnit = 0.01\n    kilogramsPerUnit = 2\n)\ndef Xform \"A\" (\n    prepend apiSchemas = [\"PhysicsArticulationRootAPI\"]\n)\n{\n    def Xform \"Base\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\", \"PhysicsMassAPI\"]\n    )\n    {\n        float physics:mass = 3\n        point3f physics:centerOfMass = (0, 0, 1)\n        float3 physics:diagonalInertia = (1, 2, 3)\n        quatf physics:principalAxes = (1, 0, 0, 0)\n    }\n    def Xform \"Arm\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n        bool physics:kinematicEnabled = 1\n    }\n    def PhysicsRevoluteJoint \"Hinge\" (\n        prepend apiSchemas = [\"PhysicsDriveAPI:angular\"]\n    )\n    {\n        rel physics:body0 = </A/Base>\n        rel physics:body1 = </A/Arm>\n        uniform token physics:axis = \"X\"\n        point3f physics:localPos0 = (1, 2, 3)\n        float physics:lowerLimit = -90\n        float physics:upperLimit = 90\n        float drive:angular:physics:stiffness = 10\n        float drive:angular:physics:targetPosition = 45\n    }\n}\n";

#[test]
fn a_joint_with_unread_operands_is_not_written() {
    let mut ir = decode(LAYER).ir().clone();
    let id = crate::ids::joint_feature("/A/Hinge");
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.id == id)
        .unwrap()
        .unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let (text, report) = encode(&ir);
    assert!(!text.contains("PhysicsRevoluteJoint"), "{text}");
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.message.contains(id.as_str()) && loss.message.contains("operands")),
        "{:#?}",
        report.losses
    );
}

#[test]
fn joint_records_state_authored_frame_and_drive_in_design() {
    let result = decode(LAYER);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == crate::ids::joint_feature("/A/Hinge"))
        .expect("hinge feature");
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("joint feature");
    };
    let cadmpeg_ir::design::ops::shared::JointConnector::Frame(frame) = &joint.connectors[0] else {
        panic!("frame connector");
    };
    let origin = frame
        .resolved
        .as_ref()
        .expect("resolved frame")
        .origin
        .get();
    assert!(close(origin.x, 10.0) && close(origin.y, 20.0) && close(origin.z, 30.0));
    let JointKind::Motion { motion, drives, .. } = &joint.kind else {
        panic!("motion joint");
    };
    assert_eq!(
        *motion,
        JointMotion::Revolute {
            axis: DesignAxis::X
        }
    );
    let [drive] = drives.as_slice() else {
        panic!("one drive");
    };
    assert!(matches!(
        drive.axis,
        cadmpeg_ir::design::ops::shared::DriveAxis::Rotation {
            axis: DesignAxis::X
        }
    ));
    assert!(close(
        drive.target_position.unwrap().get(),
        std::f64::consts::FRAC_PI_4
    ));
    assert!(close(
        drive.stiffness.unwrap().get(),
        2000.0 * 180.0 / std::f64::consts::PI
    ));
}

#[test]
fn joint_write_matches_after_json_with_offset_and_bound_limit() {
    let (mut ir, _, _) = decode(LAYER).into_parts();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    let JointKind::Motion { offset, limits, .. } = &mut joint.kind else {
        panic!("motion joint")
    };
    offset.x = Some(Dimension::Literal(Length::new(3.0).unwrap()));
    let [AxisLimits::Rotation {
        limits: Some(bounds),
        ..
    }] = limits.as_mut_slice()
    else {
        panic!("rotation bounds")
    };
    bounds.min = Some(Dimension::Parameter(
        cadmpeg_ir::design::ids::ParameterId::mint("test:design:parameter#limit").unwrap(),
    ));
    let (direct, direct_report) = encode(&ir);
    let json = ir.to_canonical_json().expect("serialize CADIR");
    let saved = cadmpeg_ir::CadIr::from_json(&json).expect("deserialize CADIR");
    let (through_json, json_report) = encode(&saved);
    assert_eq!(direct, through_json);
    assert_eq!(direct_report.losses, json_report.losses);
    assert!(
        direct_report
            .losses
            .iter()
            .any(|loss| loss.message.starts_with("2 joint properties")),
        "{:#?}",
        direct_report.losses
    );
}

#[test]
fn joint_writes_and_losses_match_through_cadir_json() {
    let generic = generic_joint(&[
        ("transX", 1.0, -1.0),
        ("rotX", 1.0, -1.0),
        ("rotY", 1.0, -1.0),
    ]);
    let negative_zero = LAYER
        .replace("physics:lowerLimit = -90", "physics:lowerLimit = -0")
        .replace("physics:targetPosition = 45", "physics:targetPosition = -0")
        .replace(
            "physics:localPos0 = (1, 2, 3)",
            "physics:localPos0 = (-0, 2, 3)",
        );
    for source in [LAYER, COUPLINGS, generic.as_str(), negative_zero.as_str()] {
        let result = decode(source);
        let (direct, direct_report) = encode(result.ir());
        let json = result.ir().to_canonical_json().unwrap();
        let saved = cadmpeg_ir::CadIr::from_json(&json).unwrap();
        let (roundtrip, json_report) = encode(&saved);
        assert_eq!(direct, roundtrip);
        assert_eq!(direct_report.losses, json_report.losses);
    }
}

#[test]
fn joint_conversion_normalizes_signed_zero_in_occurrence_placement() {
    let mut ir = decode(LAYER).ir().clone();
    let occurrence = ir
        .model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == crate::ids::occurrence("/A"))
        .unwrap();
    occurrence.transform = cadmpeg_ir::transform::Transform::affine([
        [1.0, -0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let (direct, report) = encode(&ir);
    let saved = cadmpeg_ir::CadIr::from_json(&ir.to_canonical_json().unwrap()).unwrap();
    let (through_json, json_report) = encode(&saved);
    assert_eq!(direct, through_json);
    assert_eq!(report.losses, json_report.losses);
}

#[test]
fn linear_drive_targets_keep_their_units_through_a_write() {
    let source = LAYER
        .replace("PhysicsRevoluteJoint", "PhysicsPrismaticJoint")
        .replace("PhysicsDriveAPI:angular", "PhysicsDriveAPI:linear")
        .replace("drive:angular:", "drive:linear:")
        .replace(
            "physics:targetPosition = 45",
            "physics:targetPosition = 2\n        float drive:linear:physics:targetVelocity = 3",
        );
    let first = decode(&source);
    let JointKind::Motion { drives, .. } = &joints(first.ir())[0].kind else {
        panic!("motion")
    };
    assert!(close(drives[0].target_position.unwrap().get(), 20.0));
    assert!(close(drives[0].target_velocity.unwrap().get(), 30.0));
    let (text, report) = encode(first.ir());
    assert!(
        text.contains("float drive:linear:physics:targetPosition = 0.02"),
        "{text}"
    );
    assert!(
        text.contains("float drive:linear:physics:targetVelocity = 0.03"),
        "{text}"
    );
    let second = decode(&text);
    let JointKind::Motion { drives, .. } = &joints(second.ir())[0].kind else {
        panic!("motion")
    };
    assert!(close(drives[0].target_position.unwrap().get(), 20.0));
    assert!(close(drives[0].target_velocity.unwrap().get(), 30.0));
    let json = first.ir().to_canonical_json().unwrap();
    let saved = cadmpeg_ir::CadIr::from_json(&json).unwrap();
    let (through_json, json_report) = encode(&saved);
    assert_eq!(text, through_json);
    assert_eq!(report.losses, json_report.losses);
}

#[test]
fn a_force_limit_of_zero_survives_and_an_unusable_one_is_charged() {
    let limited = |value: &str| {
        LAYER.replace(
            "float drive:angular:physics:stiffness = 10",
            &format!(
                "float drive:angular:physics:stiffness = 10\n        float drive:angular:physics:maxForce = {value}"
            ),
        )
    };
    let max_force = |result: &cadmpeg_ir::codec::DecodeResult| {
        let JointKind::Motion { drives, .. } = &joints(result.ir())[0].kind else {
            panic!("motion")
        };
        drives[0]
            .max_force
            .map(cadmpeg_ir::scalar::NonNegativeReal::get)
    };
    let zero = decode(&limited("0"));
    assert_eq!(max_force(&zero), Some(0.0));
    let (text, _) = encode(zero.ir());
    assert!(
        text.contains("float drive:angular:physics:maxForce = 0\n"),
        "{text}"
    );
    assert_eq!(max_force(&decode(&text)), Some(0.0));
    for (value, charged) in [("inf", false), ("-inf", true), ("nan", true), ("-5", true)] {
        let result = decode(&limited(value));
        assert_eq!(max_force(&result), None, "{value}");
        assert_eq!(
            result.report().losses.iter().any(|loss| loss.code
                == crate::loss::UsdLossCode::JointPropertyNotTransferred.kind()
                && loss.message.contains("drive:angular:physics:maxForce")),
            charged,
            "{value}"
        );
    }
}

#[test]
fn unwritable_motion_limit_and_alignment_are_reported() {
    let (mut ir, _, _) = decode(LAYER).into_parts();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    joint.alignment = Some(cadmpeg_ir::design::ops::shared::Alignment::Opposed);
    let JointKind::Motion { motion, drives, .. } = &mut joint.kind else {
        panic!("motion joint")
    };
    *motion = JointMotion::Rigid;
    drives.clear();
    let (direct, report) = encode(&ir);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.message.starts_with("2 joint properties")),
        "{:#?}",
        report.losses
    );
    let json = ir.to_canonical_json().unwrap();
    let saved = cadmpeg_ir::CadIr::from_json(&json).unwrap();
    let (after, saved_report) = encode(&saved);
    assert_eq!(direct, after);
    assert_eq!(report.losses, saved_report.losses);
}

/// A side whose pick is an element of a component, and whose frame is the
/// resolved one, is written on that component.
#[test]
fn a_joint_side_on_an_element_is_written_at_its_resolved_frame() {
    use cadmpeg_ir::design::construction::ConstructionInput;
    use cadmpeg_ir::design::ops::shared::JointConnector;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Selection};

    let (mut ir, _, _) = decode(LAYER).into_parts();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    let (path, _) = joint.connectors[0].component_frame().unwrap();
    let context = path.cloned().map(PickContext::Occurrence);
    let JointConnector::Frame(frame) = &mut joint.connectors[0] else {
        panic!("frame connector")
    };
    frame.inputs = vec![ConstructionInput {
        role: None,
        ..ConstructionInput::coincident(Selection::one(
            Anchor::Current,
            Picked {
                context,
                ..Picked::new(PickTarget::Native { within: None })
            },
        ))
    }];
    frame.after.clear();
    let (text, _) = encode(&ir);
    assert!(
        text.contains("def PhysicsRevoluteJoint \"Hinge\""),
        "{text}"
    );
    let again = decode(&text);
    let (Some(_), frame) = crate::joint::side(&joints(again.ir())[0].connectors[0]).unwrap() else {
        panic!("a side on a component")
    };
    let origin = frame.affine_rows().map(|row| row[3]);
    assert!(close(origin[0], 10.0) && close(origin[1], 20.0) && close(origin[2], 30.0));
}

/// The two frames of a USD joint coincide, so the z axes of an opposed pair
/// agree in the layer.
#[test]
fn the_second_frame_of_an_opposed_joint_is_turned_over() {
    use cadmpeg_ir::design::ops::shared::Alignment;

    let axis = |ir: &cadmpeg_ir::CadIr| {
        let (_, frame) = crate::joint::side(&joints(ir)[0].connectors[1]).unwrap();
        frame.affine_rows().map(|row| row[2])
    };
    let (mut ir, _, _) = decode(LAYER).into_parts();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    let JointKind::Motion {
        motion,
        limits,
        drives,
        ..
    } = &mut joint.kind
    else {
        panic!("motion joint")
    };
    *motion = JointMotion::Revolute {
        axis: DesignAxis::Z,
    };
    limits.clear();
    drives.clear();
    let [x, y, z] = axis(decode(&encode(&ir).0).ir());
    joint_feature(&mut ir, "/A/Hinge").alignment = Some(Alignment::Opposed);
    let opposed = axis(decode(&encode(&ir).0).ir());
    for (found, expected) in opposed.into_iter().zip([-x, -y, -z]) {
        assert!(close(found, expected), "{opposed:?}");
    }
}

#[test]
fn distance_joint_retains_both_authored_bounds() {
    let source = "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Xform \"A\" {}\ndef Xform \"B\" {}\ndef PhysicsDistanceJoint \"Range\" {\n    rel physics:body0 = </A>\n    rel physics:body1 = </B>\n    float physics:minDistance = 2\n    float physics:maxDistance = 5\n}\n";
    let first = decode(source);
    let joint = joints(first.ir())[0];
    let JointKind::Distance {
        distance: None,
        limits:
            Some(Bounds {
                min: Some(Dimension::Literal(min)),
                max: Some(Dimension::Literal(max)),
            }),
    } = &joint.kind
    else {
        panic!("distance bounds: {:?}", joint.kind)
    };
    assert!(close(min.get(), 20.0) && close(max.get(), 50.0));
    let (text, report) = encode(first.ir());
    assert!(text.contains("float physics:minDistance = 0.02"), "{text}");
    assert!(text.contains("float physics:maxDistance = 0.05"), "{text}");
    let json = first.ir().to_canonical_json().unwrap();
    let saved = cadmpeg_ir::CadIr::from_json(&json).unwrap();
    let (through_json, json_report) = encode(&saved);
    assert_eq!(text, through_json);
    assert_eq!(report.losses, json_report.losses);
    let reversed = decode(&source.replace("minDistance = 2", "minDistance = 6"));
    assert!(reversed.report().losses.iter().any(|loss| loss
        .message
        .contains("physics:minDistance and physics:maxDistance (reversed)")));
}

#[test]
fn zero_coupling_ratios_survive_design_and_json() {
    let source = COUPLINGS
        .replace("physics:gearRatio = 2", "physics:gearRatio = 0")
        .replace("physics:ratio = 36", "physics:ratio = 0");
    let result = decode(&source);
    assert_eq!(coupling(result.ir(), true).0, 0.0);
    assert_eq!(coupling(result.ir(), false).0, 0.0);
    let (direct, report) = encode(result.ir());
    assert!(direct.contains("float physics:gearRatio = 0"), "{direct}");
    assert!(direct.contains("float physics:ratio = 0"), "{direct}");
    let json = result.ir().to_canonical_json().unwrap();
    let saved = cadmpeg_ir::CadIr::from_json(&json).unwrap();
    let (after, saved_report) = encode(&saved);
    assert_eq!(direct, after);
    assert_eq!(report.losses, saved_report.losses);
}

#[test]
fn world_joints_under_moved_prims_use_the_stage_frame() {
    let source = r#"#usda 1.0
(
    metersPerUnit = 0.001
)
def Xform "Robot" {
    double3 xformOp:translate = (100, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]
    def Xform "Nested" {
        double3 xformOp:translate = (20, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        def Xform "Body" (
            prepend apiSchemas = ["PhysicsRigidBodyAPI"]
        ) { }
        def PhysicsRevoluteJoint "Hinge" {
            rel physics:body1 = </Robot/Nested/Body>
            point3f physics:localPos0 = (4, 0, 0)
        }
    }
    def PhysicsFixedJoint "Fixed" {
        rel physics:body1 = </Robot/Nested/Body>
        point3f physics:localPos0 = (3, 0, 0)
    }
}
"#;
    let result = decode(source);
    let ir = result.ir();
    for (path, expected) in [("/Robot/Fixed", 3.0), ("/Robot/Nested/Hinge", 4.0)] {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id == crate::ids::joint_feature(path))
            .unwrap();
        assert_eq!(feature.component.as_ref(), Some(&crate::ids::stage()));
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            panic!("joint")
        };
        let cadmpeg_ir::design::ops::shared::JointConnector::Frame(frame) = &joint.connectors[0]
        else {
            panic!("frame")
        };
        assert!(frame.inputs.is_empty());
        assert!(close(
            frame.resolved.as_ref().unwrap().origin.get().x,
            expected
        ));
        let cadmpeg_ir::design::ops::shared::JointConnector::Frame(body) = &joint.connectors[1]
        else {
            panic!("body frame")
        };
        let Some(InputReference::Picks(selection)) = &body.inputs[0].reference else {
            panic!("body pick")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named pick")
        };
        let Some(PickContext::Occurrence(route)) = &picks.as_slice()[0].context else {
            panic!("body route")
        };
        let mut placement = cadmpeg_ir::transform::Transform::identity();
        for step in &route.0 {
            let StepRef::Occurrence(id) = &step.occurrence else {
                panic!("occurrence")
            };
            let occurrence = ir.model.occurrences.iter().find(|o| &o.id == id).unwrap();
            placement = placement.compose(occurrence.transform.unwrap()).unwrap();
        }
        for step in &body.after {
            let PostStep::Fixed(offset) = step else {
                panic!("offset")
            };
            placement = placement.compose(*offset).unwrap();
        }
        assert!(close(placement.affine_rows()[0][3], 120.0));
    }
    let (written, _) = encode(ir);
    let again = decode(&written);
    let written = joints(again.ir());
    assert_eq!(written.len(), 2);
    let sides: Vec<_> = written
        .iter()
        .map(|joint| {
            [
                crate::joint::side(&joint.connectors[0]).unwrap(),
                crate::joint::side(&joint.connectors[1]).unwrap(),
            ]
        })
        .collect();
    assert_eq!(sides[0][1].0, sides[1][1].0);
    let mut world_positions: Vec<_> = sides
        .iter()
        .map(|sides| sides[0].1.affine_rows()[0][3])
        .collect();
    world_positions.sort_by(f64::total_cmp);
    assert!(close(world_positions[0], 3.0));
    assert!(close(world_positions[1], 4.0));
}

#[test]
fn two_body_joint_under_a_moved_prim_keeps_its_component() {
    let source = LAYER.replace("    def Xform \"Base\" (", "    double3 xformOp:translate = (10, 0, 0)\n    uniform token[] xformOpOrder = [\"xformOp:translate\"]\n    def Xform \"Base\" (");
    let result = decode(&source);
    let ir = result.ir();
    let arm = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == crate::ids::occurrence("/A"))
        .unwrap();
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id == crate::ids::joint_feature("/A/Hinge"))
        .unwrap();
    assert_eq!(feature.component.as_ref(), Some(&arm.prototype));
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("joint")
    };
    let cadmpeg_ir::design::ops::shared::JointConnector::Frame(frame) = &joint.connectors[0] else {
        panic!("frame")
    };
    let arm_x = arm.transform.unwrap().affine_rows()[0][3];
    assert!(close(
        arm_x + frame.resolved.as_ref().unwrap().origin.get().x,
        110.0
    ));
}

#[test]
fn repeated_world_joint_is_not_stated_in_the_shared_definition() {
    let source = r#"#usda 1.0
class Xform "Prototype" {
    def Xform "Body" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    ) { }
    def PhysicsRevoluteJoint "Hinge" {
        rel physics:body1 = </Prototype/Body>
        point3f physics:localPos0 = (3, 0, 0)
    }
}
def Xform "First" (
    instanceable = true
    references = </Prototype>
) { }
def Xform "Second" (
    instanceable = true
    references = </Prototype>
) {
    double3 xformOp:translate = (10, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"#;
    let result = decode(source);
    assert!(result
        .ir()
        .design
        .features
        .iter()
        .all(|feature| !matches!(feature.definition.operation, FeatureOperation::Joint(_))));
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("design joint feature")),
        "{:#?}",
        result.report().losses
    );
    let (written, _) = encode(result.ir());
    let again = decode(&written);
    assert!(joints(again.ir()).is_empty());
}

#[test]
fn physics_records_decode_in_ir_units() {
    let result = decode(LAYER);
    let model = &result.ir().model;
    assert_eq!(model.rigid_bodies.len(), 2);
    assert!(model.rigid_bodies.iter().any(|body| body.kinematic));
    assert_eq!(model.articulations.len(), 1);
    let mass = &model.mass_properties[0];
    assert!(close(mass.mass.unwrap().get(), 6.0));
    let center = mass.center_of_mass.unwrap().get();
    assert!(close(center.z, 10.0));
    // kilograms per unit times squared millimetres per unit.
    let moments = mass.inertia.as_ref().unwrap().moments;
    assert!(close(moments[2].get(), 3.0 * 2.0 * 100.0));
    assert!(mass.inertia.as_ref().unwrap().axes.is_none());
    let joint = joints(result.ir())[0];
    let JointKind::Motion {
        motion: JointMotion::Revolute {
            axis: DesignAxis::X,
        },
        limits,
        drives,
        ..
    } = &joint.kind
    else {
        panic!("a revolute joint");
    };
    let [AxisLimits::Rotation {
        limits:
            Some(Bounds {
                max: Some(Dimension::Literal(maximum)),
                ..
            }),
        ..
    }] = limits.as_slice()
    else {
        panic!("rotation limits");
    };
    assert!(close(maximum.get(), std::f64::consts::FRAC_PI_2));
    let (_, frame) = crate::joint::side(&joint.connectors[0]).unwrap();
    let rows = frame.affine_rows();
    assert!(close(rows[0][3], 10.0) && close(rows[2][3], 30.0));
    let drive = &drives[0];
    assert!(matches!(
        drive.axis,
        cadmpeg_ir::design::ops::shared::DriveAxis::Rotation {
            axis: DesignAxis::X
        }
    ));
    assert!(close(
        drive.target_position.unwrap().get(),
        std::f64::consts::FRAC_PI_4
    ));
    let expected = 10.0 * 2.0 * 10.0 * 10.0 * 180.0 / std::f64::consts::PI;
    assert!(close(drive.stiffness.unwrap().get(), expected));
}

#[test]
fn physics_records_survive_a_write() {
    let first = decode(LAYER);
    let (text, report) = encode(first.ir());
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    let second = decode(&text);
    let (before, after) = (&first.ir().model, &second.ir().model);
    assert_eq!(before.rigid_bodies.len(), after.rigid_bodies.len());
    assert_eq!(before.articulations.len(), after.articulations.len());
    assert_eq!(joints(first.ir()).len(), joints(second.ir()).len());
    let masses = |model: &cadmpeg_ir::document::Model| {
        model
            .mass_properties
            .iter()
            .map(|mass| mass.mass.map(cadmpeg_ir::scalar::PositiveReal::get))
            .collect::<Vec<_>>()
    };
    assert_eq!(masses(before), masses(after));
    let one = joints(first.ir())[0];
    let two = joints(second.ir())[0];
    let stiffness = |joint: &Joint| match &joint.kind {
        JointKind::Motion { drives, .. } => drives[0].stiffness.unwrap().get(),
        _ => panic!("motion joint"),
    };
    assert!(close(stiffness(one), stiffness(two)));
    let turn =
        cadmpeg_ir::transform::Transform::affine(crate::joint::alignment(DesignAxis::X)).unwrap();
    for (left, right) in one.connectors.iter().zip(&two.connectors) {
        let (_, left) = crate::joint::side(left).unwrap();
        let (_, right) = crate::joint::side(right).unwrap();
        let expected = left.compose(turn).unwrap();
        for (row_left, row_right) in expected.affine_rows().iter().zip(right.affine_rows()) {
            for (a, b) in row_left.iter().zip(row_right) {
                assert!(close(*a, b), "{a} != {b}");
            }
        }
    }
    assert!(after
        .rigid_bodies
        .iter()
        .all(|body| matches!(body.target.entity, PhysicsTarget::Occurrence { .. })));
}

#[test]
fn a_collider_of_a_brep_body_is_written_on_its_mesh_and_read_back() {
    let mut ir = decode("#usda 1.0\ndef Cylinder \"C\"\n{\n}\n").ir().clone();
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.colliders.push(cadmpeg_ir::physics::Collider {
        id: crate::ids::collider("collider"),
        target: PhysicsTarget::Body { body }.into(),
        shape: cadmpeg_ir::physics::ColliderShape::ConvexHull,
        enabled: true,
        material: None,
    });
    let (written, _) = encode(&ir);
    let mesh = written.split("def Mesh \"Mesh\"").nth(1).expect("a mesh");
    let mesh_head: String = mesh.lines().take_while(|line| line.trim() != "{").collect();
    assert!(mesh_head.contains("PhysicsCollisionAPI"), "{written}");
    assert!(mesh_head.contains("PhysicsMeshCollisionAPI"), "{written}");
    let again = decode(&written);
    assert!(
        !again
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("PhysicsCollisionAPI")),
        "{:#?}",
        again.report().losses
    );
    let model = &again.ir().model;
    assert_eq!(model.colliders.len(), 1);
    assert!(matches!(
        model.colliders[0].target.entity,
        PhysicsTarget::Body { .. }
    ));
    assert!(matches!(
        model.colliders[0].shape,
        cadmpeg_ir::physics::ColliderShape::ConvexHull
    ));
}

fn physx_fixture() -> String {
    std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/physx_arm.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
}

fn real(value: Option<cadmpeg_ir::physics::solver::SolverValue>) -> f64 {
    match value {
        Some(cadmpeg_ir::physics::solver::SolverValue::Real { value, .. }) => value.get(),
        other => panic!("not a real value: {other:?}"),
    }
}

#[test]
fn physx_settings_decode_in_ir_units() {
    let result = decode(&physx_fixture());
    let ir = result.ir();
    // Square centimetres per square second to square millimetres.
    assert!(close(
        real(solver_value(
            ir,
            "PhysxRigidBodyAPI",
            "physxRigidBody:sleepThreshold"
        )),
        50.0
    ));
    // Degrees per second to radians per second.
    assert!(close(
        real(solver_value(
            ir,
            "PhysxRigidBodyAPI",
            "physxRigidBody:maxAngularVelocity"
        )),
        2.0 * std::f64::consts::PI
    ));
    assert!(matches!(
        solver_value(ir, "PhysxRigidBodyAPI", "physxRigidBody:maxLinearVelocity"),
        Some(cadmpeg_ir::physics::solver::SolverValue::Unbounded { negative: false })
    ));
    // A revolute armature is a moment of inertia; a prismatic one a mass.
    let armatures: Vec<f64> = ir
        .model
        .solver_settings
        .iter()
        .filter(|settings| settings.schema == "PhysxJointAPI")
        .filter_map(|settings| settings.values.get("physxJoint:armature"))
        .map(|value| real(Some(value.clone())))
        .collect();
    assert!(
        armatures.iter().any(|value| close(*value, 1.0)),
        "{armatures:?}"
    );
    assert!(
        armatures.iter().any(|value| close(*value, 0.5)),
        "{armatures:?}"
    );
    let shoulder = crate::ids::joint_feature("/Arm/Shoulder");
    assert!(matches!(
        solver_value(ir, "PhysxMimicJointAPI:transX", "physxMimicJoint:transX:referenceJoint"),
        Some(cadmpeg_ir::physics::solver::SolverValue::Targets { targets })
            if matches!(targets.as_slice(), [target] if matches!(
                &target.entity,
                cadmpeg_ir::physics::solver::SolverTarget::Joint { joint } if *joint == shoulder
            ))
    ));
    assert!(
        result.report().losses.iter().all(|loss| !loss
            .message
            .contains("solver properties were not transferred")),
        "{:#?}",
        result.report().losses
    );
    let scene = &ir.model.physics_scenes[0];
    assert!(close(scene.gravity_magnitude.unwrap().get(), 9810.0));
}

#[test]
fn physx_settings_survive_a_write() {
    let first = decode(&physx_fixture());
    let (text, report) = encode(first.ir());
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("solver properties")),
        "{:#?}",
        report.losses
    );
    let second = decode(&text);
    let (before, after) = (&first.ir().model, &second.ir().model);
    assert_eq!(before.solver_settings.len(), after.solver_settings.len());
    for settings in &before.solver_settings {
        let again = after
            .solver_settings
            .iter()
            .find(|candidate| {
                candidate.schema == settings.schema
                    && candidate.values.len() == settings.values.len()
            })
            .unwrap_or_else(|| panic!("{} was not written\n{text}", settings.schema));
        for (name, value) in &settings.values {
            match (value, again.values.get(name)) {
                (
                    cadmpeg_ir::physics::solver::SolverValue::Real {
                        value: left,
                        dimension,
                    },
                    Some(cadmpeg_ir::physics::solver::SolverValue::Real {
                        value: right,
                        dimension: other,
                    }),
                ) => {
                    assert_eq!(dimension, other, "{name}");
                    assert!(close(right.get(), left.get()), "{name}: {left:?} {right:?}");
                }
                (
                    cadmpeg_ir::physics::solver::SolverValue::Targets { .. },
                    Some(cadmpeg_ir::physics::solver::SolverValue::Targets { .. }),
                ) => {}
                (left, right) => assert_eq!(Some(left), right, "{name}"),
            }
        }
    }
    assert_eq!(before.physics_scenes.len(), after.physics_scenes.len());
}

/// Each physics joint is a design joint feature in the stage's scope: the
/// feature of a joint under the arm prim belongs to the arm's definition, and
/// its motion names the joint's axis.
#[test]
fn physics_joints_are_design_joint_features() {
    let result = decode(&physx_fixture());
    let ir = result.ir();
    let arm = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == crate::ids::occurrence("/Arm"))
        .expect("the arm occurrence");
    let motion = |path: &str| {
        let id = crate::ids::joint_feature(path);
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == id)
            .unwrap_or_else(|| panic!("no joint feature of {path}"));
        assert_eq!(feature.component.as_ref(), Some(&arm.prototype), "{path}");
        assert_eq!(feature.name.as_deref(), path.rsplit('/').next(), "{path}");
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            panic!("{path} is not a joint feature");
        };
        joint.kind.clone()
    };
    assert!(matches!(
        motion("/Arm/Shoulder"),
        JointKind::Motion {
            motion: JointMotion::Revolute { axis: DesignAxis::X },
            limits,
            ..
        } if matches!(limits.as_slice(), [AxisLimits::Rotation { axis: DesignAxis::X, .. }])
    ));
    assert!(matches!(
        motion("/Arm/Grip"),
        JointKind::Motion {
            motion: JointMotion::Slider { axis: DesignAxis::X },
            limits,
            ..
        } if matches!(limits.as_slice(), [AxisLimits::Translation { axis: DesignAxis::X, .. }])
    ));
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == crate::ids::stage())
        .expect("the stage's scope");
    assert_eq!(scope.roots, [crate::ids::joint_group()]);
    let report = cadmpeg_ir::validate::validate_neutral(ir).expect("validate");
    assert_eq!(report.error_count(), 0, "{:#?}", report.findings);
}

/// Decodes `text` at `depth`.
fn decode_at(
    text: &str,
    depth: cadmpeg_core::decode::DecodeDepth,
) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::Codec;
    let options = cadmpeg_ir::codec::DecodeOptions {
        demand: depth.into(),
        ..Default::default()
    };
    crate::UsdCodec
        .decode(&mut std::io::Cursor::new(text.as_bytes()), &options)
        .expect("decode")
}

/// The `decode/depth.not-delivered` losses of `result`.
fn depth_losses(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<&str> {
    cadmpeg_test_support::losses::charged(&result.report().losses, "decode/depth.not-delivered")
}

/// A decode at geometry depth leaves out the joints, which are design
/// features, and the `PhysX` settings that target them, and charges
/// `decode/depth.not-delivered` for `design` in their place.
#[test]
fn a_geometry_decode_of_joints_charges_the_undelivered_design() {
    use cadmpeg_core::decode::DecodeDepth;
    let result = decode_at(&physx_fixture(), DecodeDepth::Geometry);
    let ir = result.ir();
    assert!(!ir.scope().design);
    assert!(ir.design.features.is_empty());
    assert!(solver_value(ir, "PhysxJointAPI", "physxJoint:armature").is_none());
    assert!(ir.model.solver_settings.iter().all(|settings| !matches!(
        settings.target.entity,
        cadmpeg_ir::physics::solver::SolverTarget::Joint { .. }
    )));
    let losses = depth_losses(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("design records"), "{}", losses[0]);
    for loss in &result.report().losses {
        for property in [
            "/Arm/Shoulder.physxJoint:armature",
            "/Arm/Grip.physxMimicJoint:transX:referenceJoint",
        ] {
            assert!(!loss.message.contains(property), "{}", loss.message);
        }
    }
}

/// A decode that delivers the design states the joints and charges no
/// depth loss.
#[test]
fn a_design_decode_of_joints_charges_no_depth_loss() {
    let result = decode_at(&physx_fixture(), cadmpeg_core::decode::DecodeDepth::Design);
    assert!(!result.ir().design.features.is_empty());
    assert!(
        depth_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

/// A stage without joints holds no design, so neither depth charges one.
#[test]
fn a_stage_without_joints_charges_no_depth_loss() {
    use cadmpeg_core::decode::DecodeDepth;
    let layer = "#usda 1.0\ndef Xform \"Base\" (\n    prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n)\n{\n}\n";
    for depth in [DecodeDepth::Geometry, DecodeDepth::Design] {
        let result = decode_at(layer, depth);
        assert!(joints(result.ir()).is_empty());
        assert!(
            depth_losses(&result).is_empty(),
            "{depth}: {:#?}",
            result.report().losses
        );
    }
}

/// A saved document holds the joints only as design joint features. A write
/// from it keeps the joints, their `PhysX` settings, and the mimic coupling
/// that names the shoulder joint.
#[test]
fn joints_and_their_physx_settings_survive_a_saved_document() {
    let first = decode(&physx_fixture());
    let saved = cadmpeg_ir::CadIr::from_json(
        &first
            .ir()
            .to_canonical_json()
            .expect("serialize the document"),
    )
    .expect("read the document");
    let (text, report) = encode(&saved);
    assert!(
        report.losses.iter().all(|loss| {
            !loss.message.contains("solver properties") && !loss.message.contains("joints")
        }),
        "{:#?}",
        report.losses
    );
    let second = decode(&text);
    let ir = second.ir();
    assert_eq!(joints(ir).len(), joints(first.ir()).len(), "{text}");
    assert_eq!(
        ir.model.solver_settings.len(),
        first.ir().model.solver_settings.len(),
        "{text}"
    );
    let Some(cadmpeg_ir::physics::solver::SolverValue::Targets { targets }) = solver_value(
        ir,
        "PhysxMimicJointAPI:transX",
        "physxMimicJoint:transX:referenceJoint",
    ) else {
        panic!("no mimic reference joint:\n{text}");
    };
    let [target] = targets.as_slice() else {
        panic!("{targets:?}");
    };
    let cadmpeg_ir::physics::solver::SolverTarget::Joint { joint } = &target.entity else {
        panic!("{target:?}");
    };
    let referenced = ir
        .design
        .features
        .iter()
        .find(|feature| &feature.id == joint)
        .expect("the referenced joint feature");
    assert_eq!(referenced.name.as_deref(), Some("Shoulder"));
}

const COUPLINGS: &str = "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Xform \"Rig\"\n{\n    def Xform \"Base\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n    }\n    def Xform \"A\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n    }\n    def Xform \"B\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n    }\n    def Xform \"Rack\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n    }\n    def PhysicsRevoluteJoint \"HingeA\"\n    {\n        rel physics:body0 = </Rig/Base>\n        rel physics:body1 = </Rig/A>\n    }\n    def PhysicsRevoluteJoint \"HingeB\"\n    {\n        rel physics:body0 = </Rig/Base>\n        rel physics:body1 = </Rig/B>\n    }\n    def PhysicsPrismaticJoint \"Track\"\n    {\n        rel physics:body0 = </Rig/Base>\n        rel physics:body1 = </Rig/Rack>\n    }\n    def PhysxPhysicsGearJoint \"Gear\"\n    {\n        rel physics:body0 = </Rig/A>\n        rel physics:body1 = </Rig/B>\n        float physics:gearRatio = 2\n        rel physics:hinge0 = </Rig/HingeA>\n        rel physics:hinge1 = </Rig/HingeB>\n    }\n    def PhysxPhysicsRackAndPinionJoint \"Pinion\"\n    {\n        rel physics:body0 = </Rig/A>\n        rel physics:body1 = </Rig/Rack>\n        float physics:ratio = 36\n        rel physics:hinge = </Rig/HingeA>\n        rel physics:prismatic = </Rig/Track>\n    }\n}\n";

fn coupling(ir: &cadmpeg_ir::CadIr, gear: bool) -> (f64, Vec<String>) {
    joints(ir)
        .into_iter()
        .find_map(|joint| {
            let JointKind::Coupling {
                coupling,
                joints: Some(selection),
            } = &joint.kind
            else {
                return None;
            };
            let ratio = match coupling {
                Coupling::Gear {
                    ratio: Some(Dimension::Literal(ratio)),
                    ..
                } if gear => ratio.get(),
                Coupling::RackPinion {
                    ratio: Some(Dimension::Literal(ratio)),
                    ..
                } if !gear => ratio.get(),
                _ => return None,
            };
            let Picks::Named(members) = &selection.picks else {
                return None;
            };
            let targets = members
                .as_slice()
                .iter()
                .map(|pick| match &pick.target {
                    cadmpeg_ir::design::selection::PickTarget::Feature(feature) => {
                        feature.to_string()
                    }
                    _ => panic!("coupled feature"),
                })
                .collect();
            Some((ratio, targets))
        })
        .expect("a coupling joint")
}

#[test]
fn gear_and_rack_joints_couple_their_joints_and_survive_a_write() {
    let first = decode(COUPLINGS);
    let model = first.ir();
    // PhysX turns B the other way at twice A's angle: a ratio of -2.
    let (gear_ratio, gear_joints) = coupling(model, true);
    assert!(close(gear_ratio, -2.0));
    assert_eq!(
        gear_joints,
        [
            crate::ids::joint_feature("/Rig/HingeA"),
            crate::ids::joint_feature("/Rig/HingeB")
        ]
        .map(|id| id.to_string())
    );
    // 36 degrees per centimetre is π / 50 radians per millimetre.
    let (rack_ratio, rack_joints) = coupling(model, false);
    assert!(close(rack_ratio, std::f64::consts::PI / 50.0));
    assert_eq!(
        rack_joints,
        [
            crate::ids::joint_feature("/Rig/HingeA"),
            crate::ids::joint_feature("/Rig/Track")
        ]
        .map(|id| id.to_string())
    );
    let (text, _) = encode(first.ir());
    assert!(text.contains("def PhysxPhysicsGearJoint"), "{text}");
    assert!(text.contains("float physics:gearRatio = 2"), "{text}");
    assert!(text.contains("float physics:ratio = 3600"), "{text}");
    let second = decode(&text);
    let again = second.ir();
    assert!(close(coupling(again, true).0, -2.0));
    assert!(close(coupling(again, false).0, rack_ratio));
    assert_eq!(coupling(again, true).1.len(), 2);
    assert_eq!(coupling(again, false).1.len(), 2);
    assert!(
        second
            .report()
            .losses
            .iter()
            .all(|loss| !loss.message.contains("coupled joints")),
        "{:#?}",
        second.report().losses
    );
}

/// A coupling joint needs the joints it couples. Where one of them is given
/// up, the couplings that name it leave the document with it, named in its
/// `record.unreadable` and charged nothing of their own.
#[test]
fn couplings_of_a_given_up_hinge_are_dropped_with_it() {
    let text = COUPLINGS.replacen(
        "rel physics:body1 = </Rig/A>\n    }\n    def PhysicsRevoluteJoint \"HingeB\"",
        "rel physics:body1 = </Rig/Missing>\n    }\n    def PhysicsRevoluteJoint \"HingeB\"",
        1,
    );
    assert_ne!(text, COUPLINGS);
    let result = decode(&text);
    let gone = ["/Rig/HingeA", "/Rig/Gear", "/Rig/Pinion"];
    for path in gone {
        let feature = crate::ids::joint_feature(path);
        assert!(
            result
                .ir()
                .design
                .features
                .iter()
                .all(|record| record.id != feature),
            "{path}"
        );
    }
    for path in ["/Rig/HingeB", "/Rig/Track"] {
        let feature = crate::ids::joint_feature(path);
        assert!(
            result
                .ir()
                .design
                .features
                .iter()
                .any(|record| record.id == feature),
            "{path}"
        );
    }
    let mut dropped = [
        crate::ids::joint("/Rig/Gear").to_string(),
        crate::ids::joint("/Rig/Pinion").to_string(),
    ];
    dropped.sort();
    let charges: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .map(|loss| (&loss.code, loss.message.as_str()))
        .collect();
    let unreadable = cadmpeg_ir::unknown::part::record_unreadable_kind();
    assert_eq!(
        charges,
        [(
            &unreadable,
            format!(
                "record {} given up: the joint names a body that is no prim of the stage; \
                 dropped=[{}]",
                crate::ids::joint("/Rig/HingeA"),
                dropped.join(", ")
            )
            .as_str()
        )]
    );
}

/// A coupling relationship that targets a prim that is no transferred joint
/// gives the coupling up: an empty coupled list would state that it acts on
/// its connectors directly.
#[test]
fn a_coupling_whose_relationship_names_no_joint_is_given_up() {
    let text = COUPLINGS.replacen(
        "rel physics:hinge1 = </Rig/HingeB>",
        "rel physics:hinge1 = </Rig/Base>",
        1,
    );
    assert_ne!(text, COUPLINGS);
    let result = decode(&text);
    let gear = crate::ids::joint("/Rig/Gear");
    assert!(result
        .ir()
        .design
        .features
        .iter()
        .all(|feature| feature.id != crate::ids::joint_feature("/Rig/Gear")));
    assert_eq!(coupling(result.ir(), false).1.len(), 2);
    let charges: Vec<&str> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        charges,
        [format!(
            "record {gear} given up: the joint couples a joint that \
             is not a transferred joint; dropped=[]"
        )]
    );
}

/// A negative `physics:gearRatio` turns both gears the same way, as an
/// internal gear does: a positive ratio, written back as it was read. A
/// negative rack ratio moves the rack against the pinion's turn.
#[test]
fn couplings_that_turn_the_same_way_keep_their_sign() {
    let source = COUPLINGS
        .replace("physics:gearRatio = 2", "physics:gearRatio = -0.5")
        .replace("physics:ratio = 36", "physics:ratio = -36");
    let first = decode(&source);
    let model = first.ir();
    assert!(close(coupling(model, true).0, 0.5));
    assert!(close(
        coupling(model, false).0,
        -std::f64::consts::PI / 50.0
    ));
    let (text, _) = encode(first.ir());
    assert!(text.contains("float physics:gearRatio = -0.5"), "{text}");
    assert!(text.contains("float physics:ratio = -3600"), "{text}");
}

#[test]
fn a_gear_stated_by_its_radii_writes_the_ratio_of_the_radii() {
    let mut ir = decode(COUPLINGS).ir().clone();
    let JointKind::Coupling { coupling, .. } = &mut joint_feature(&mut ir, "/Rig/Gear").kind else {
        panic!("the gear is a coupling");
    };
    *coupling = Coupling::Gear {
        ratio: None,
        radii: [30.0, 12.0].map(|radius| Length::new(radius).map(Dimension::Literal)),
    };
    let (text, _) = encode(&ir);
    assert!(text.contains("float physics:gearRatio = 2.5"), "{text}");
}

#[test]
fn initial_velocities_survive_a_write_and_unread_body_properties_are_reported() {
    let text = "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Xform \"A\" (\n    prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n)\n{\n    vector3f physics:velocity = (10, 0, 0)\n    vector3f physics:angularVelocity = (0, 0, 90)\n    bool physics:startsAsleep = 1\n    rel physics:simulationOwner = </Scene>\n}\n";
    let first = decode(text);
    let body = &first.ir().model.rigid_bodies[0];
    let velocity = body.linear_velocity.unwrap().get();
    assert!(close(velocity.x, 100.0));
    assert!(close(
        body.angular_velocity.unwrap().get().z,
        std::f64::consts::FRAC_PI_2
    ));
    assert!(body.starts_asleep);
    assert!(
        first
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("/A.physics:simulationOwner")),
        "{:#?}",
        first.report().losses
    );
    let (written, _) = encode(first.ir());
    assert!(
        written.contains("vector3f physics:velocity = (0.1, 0, 0)"),
        "{written}"
    );
    assert!(
        written.contains("vector3f physics:angularVelocity = (0, 0, 90)"),
        "{written}"
    );
    let second = decode(&written);
    let again = &second.ir().model.rigid_bodies[0];
    assert!(close(again.linear_velocity.unwrap().get().x, 100.0));
    assert!(again.starts_asleep);
}

/// A cylindrical joint is a generic joint that locks the other four degrees of
/// freedom and limits the two it leaves free: the turn about z in degrees and
/// the travel along z in metres.
#[test]
fn a_cylindrical_joint_limits_its_free_axes() {
    fn bounds<Q>(min: Q, max: Q) -> Bounds<Q> {
        Bounds {
            min: Some(Dimension::Literal(min)),
            max: Some(Dimension::Literal(max)),
        }
    }
    let mut ir = decode(LAYER).ir().clone();
    let angle = |value: f64| Angle::new(value).unwrap();
    let length = |value: f64| Length::new(value).unwrap();
    joint_feature(&mut ir, "/A/Hinge").kind = JointKind::Motion {
        motion: JointMotion::Cylindrical {
            axis: DesignAxis::X,
        },
        axes: None,
        offset: JointOffset {
            x: None,
            y: None,
            z: None,
            angle: None,
        },
        limits: vec![
            AxisLimits::Rotation {
                axis: DesignAxis::X,
                limits: Some(bounds(
                    angle(-std::f64::consts::FRAC_PI_6),
                    angle(std::f64::consts::FRAC_PI_3),
                )),
                rest: None,
            },
            AxisLimits::Translation {
                axis: DesignAxis::X,
                limits: Some(bounds(length(0.0), length(20.0))),
                rest: None,
            },
        ],
        drives: Vec::new(),
    };
    let (text, _) = encode(&ir);
    let prim = text
        .split("def PhysicsJoint")
        .nth(1)
        .unwrap_or_else(|| panic!("no generic joint:\n{text}"));
    for axis in ["transX", "transY", "rotX", "rotY", "rotZ", "transZ"] {
        assert!(
            prim.contains(&format!("\"PhysicsLimitAPI:{axis}\"")),
            "{text}"
        );
    }
    let value = |name: &str| -> f64 {
        let at = prim
            .find(&format!("float {name} = "))
            .unwrap_or_else(|| panic!("no {name}:\n{text}"));
        prim[at + name.len() + 9..]
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap()
    };
    assert!(close(value("limit:rotZ:physics:low"), -30.0), "{text}");
    assert!(close(value("limit:rotZ:physics:high"), 60.0), "{text}");
    assert!(close(value("limit:transZ:physics:low"), 0.0), "{text}");
    assert!(close(value("limit:transZ:physics:high"), 0.02), "{text}");
}

/// The `BrepArray` box with a mass of 2 kg centred at (5, 10, 15) mm, set on
/// its one body.
fn box_with_mass() -> cadmpeg_ir::CadIr {
    let text = std::fs::read_to_string(format!(
        "{}/tests/golden/fixtures/brep_array_box.usda",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let mut ir = decode(&text).ir().clone();
    let body = ir.geometry.bodies[0].id.clone();
    ir.model
        .mass_properties
        .push(cadmpeg_ir::physics::MassProperties {
            id: cadmpeg_ir::ids::MassPropertiesId::try_from("test:usd:mass#box".to_owned())
                .expect("an id"),
            target: PhysicsTarget::Body { body }.into(),
            mass: cadmpeg_ir::scalar::PositiveReal::new(2.0),
            density: None,
            center_of_mass: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                5.0, 10.0, 15.0,
            )),
            inertia: None,
            material: None,
        });
    ir
}

/// A body written as a group of prims (its B-rep and its mesh) carries its
/// mass on the group prim, in kilograms and metres.
#[test]
fn a_group_body_carries_its_mass() {
    let (text, report) = encode(&box_with_mass());
    let group = text
        .split("def Xform")
        .find(|prim| prim.contains("def BrepArray"))
        .expect("the body's group prim");
    let head = group.split('{').next().unwrap_or_default();
    assert!(head.contains("PhysicsMassAPI"), "{text}");
    assert!(group.contains("float physics:mass = 2\n"), "{text}");
    assert!(
        group.contains("point3f physics:centerOfMass = (0.005, 0.01, 0.015)"),
        "{text}"
    );
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::UsdLossCode::ExportPhysicsNotWritten.kind()));
}

/// A body with a transform of its own is a group prim whose space is not the
/// body's: its mass is not written, and a loss names the body.
#[test]
fn a_transformed_group_body_reports_its_mass() {
    let mut ir = box_with_mass();
    ir.geometry.bodies[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("a transform"),
    );
    let (text, report) = encode(&ir);
    assert!(!text.contains("physics:mass"), "{text}");
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::UsdLossCode::ExportPhysicsNotWritten.kind()));
}

/// Moments of inertia about scaled axes keep the rotation of the axes. Those
/// about axes that no rotation gives are left out, and a loss names them.
#[test]
fn moments_about_axes_without_a_rotation_are_reported() {
    let quarter = |z: f64| {
        cadmpeg_ir::transform::Transform::affine([
            [0.0, -2.0, 0.0, 0.0],
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, z, 0.0],
        ])
        .expect("a transform")
    };
    let mut ir = box_with_mass();
    let moment = cadmpeg_ir::scalar::NonNegativeReal::new(1.0).expect("a moment");
    ir.model.mass_properties[0].inertia = Some(cadmpeg_ir::physics::PrincipalInertia {
        moments: [moment; 3],
        axes: Some(quarter(2.0)),
    });
    let not_written = |report: &cadmpeg_ir::report::export::ExportReport| {
        cadmpeg_test_support::losses::charged_local(&report.losses, "export.physics-not-written")
            .iter()
            .any(|note| note.contains("test:usd:mass#box"))
    };
    let (text, report) = encode(&ir);
    assert!(
        text.contains("quatf physics:principalAxes = (0.70710677, 0, 0, 0.70710677)"),
        "{text}"
    );
    assert!(!not_written(&report));

    ir.model.mass_properties[0]
        .inertia
        .as_mut()
        .expect("the inertia")
        .axes = Some(quarter(-2.0));
    let (text, report) = encode(&ir);
    assert!(text.contains("float physics:mass = 2\n"), "{text}");
    assert!(!text.contains("physics:diagonalInertia"), "{text}");
    assert!(!text.contains("physics:principalAxes"), "{text}");
    assert!(not_written(&report), "{:#?}", report.losses);
}

/// `LAYER` with its hinge replaced by a generic joint that applies
/// `PhysicsLimitAPI` with `limits`: `(instance, low, high)` in degrees and
/// scene units (centimetres), low above high locking the axis.
fn generic_joint(limits: &[(&str, f64, f64)]) -> String {
    use std::fmt::Write as _;
    let start = LAYER.find("    def PhysicsRevoluteJoint").unwrap();
    let end = start + LAYER[start..].find("    }\n}\n").unwrap() + "    }\n".len();
    let schemas: Vec<String> = limits
        .iter()
        .map(|(instance, _, _)| format!("\"PhysicsLimitAPI:{instance}\""))
        .collect();
    let mut values = String::new();
    for (instance, low, high) in limits {
        writeln!(values, "        float limit:{instance}:physics:low = {low}").unwrap();
        writeln!(
            values,
            "        float limit:{instance}:physics:high = {high}"
        )
        .unwrap();
    }
    let joint = format!(
        "    def PhysicsJoint \"Joint\" (\n        prepend apiSchemas = [{}]\n    )\n    {{\n        rel physics:body0 = </A/Base>\n        rel physics:body1 = </A/Arm>\n{values}    }}\n",
        schemas.join(", ")
    );
    format!("{}{joint}{}", &LAYER[..start], &LAYER[end..])
}

const LOCKED: [(&str, f64, f64); 4] = [
    ("transX", 1.0, -1.0),
    ("transY", 1.0, -1.0),
    ("rotX", 1.0, -1.0),
    ("rotY", 1.0, -1.0),
];

fn joint_kind(source: &str) -> (JointKind, Vec<String>) {
    let result = decode(source);
    let kind = joints(result.ir())[0].kind.clone();
    let losses = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.clone())
        .collect();
    (kind, losses)
}

fn range(limits: &[AxisLimits], rotation: bool) -> (f64, f64) {
    limits
        .iter()
        .find_map(|limit| match limit {
            AxisLimits::Rotation {
                axis: DesignAxis::Z,
                limits:
                    Some(Bounds {
                        min: Some(Dimension::Literal(min)),
                        max: Some(Dimension::Literal(max)),
                    }),
                ..
            } if rotation => Some((min.get(), max.get())),
            AxisLimits::Translation {
                axis: DesignAxis::Z,
                limits:
                    Some(Bounds {
                        min: Some(Dimension::Literal(min)),
                        max: Some(Dimension::Literal(max)),
                    }),
                ..
            } if !rotation => Some((min.get(), max.get())),
            _ => None,
        })
        .expect("a range")
}

/// A generic joint that locks every axis but `rotZ` and `transZ` is a
/// cylindrical joint along its Z axis: `rotZ` from -30 to 60 degrees is -π/6
/// to π/3, and `transZ` from 0 to 2 cm is 0 to 20 mm. Its limits are read,
/// and no degree of freedom is reported lost.
#[test]
fn a_generic_joint_free_along_and_about_z_is_a_cylindrical_joint() {
    let mut limits = LOCKED.to_vec();
    limits.extend([("rotZ", -30.0, 60.0), ("transZ", 0.0, 2.0)]);
    let (kind, losses) = joint_kind(&generic_joint(&limits));
    let JointKind::Motion {
        motion: JointMotion::Cylindrical {
            axis: DesignAxis::Z,
        },
        limits,
        ..
    } = kind
    else {
        panic!("a cylindrical joint: {kind:?}");
    };
    let (low, high) = range(&limits, true);
    assert!(close(low, -std::f64::consts::PI / 6.0) && close(high, std::f64::consts::PI / 3.0));
    let (low, high) = range(&limits, false);
    assert!(close(low, 0.0) && close(high, 20.0));
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("degrees of freedom") && !loss.contains("limit:")),
        "{losses:#?}"
    );
}

/// Locking `transZ` as well leaves a revolute joint about Z, and locking
/// `rotZ` a slider along Z; a free axis with no limit has none.
#[test]
fn a_generic_joint_free_about_or_along_z_is_a_revolute_or_slider_joint() {
    let mut limits = LOCKED.to_vec();
    limits.extend([("rotZ", -90.0, 90.0), ("transZ", 1.0, -1.0)]);
    let (kind, _) = joint_kind(&generic_joint(&limits));
    let JointKind::Motion {
        motion: JointMotion::Revolute {
            axis: DesignAxis::Z,
        },
        limits,
        ..
    } = kind
    else {
        panic!("a revolute joint: {kind:?}");
    };
    let (low, high) = range(&limits, true);
    assert!(close(low, -std::f64::consts::FRAC_PI_2) && close(high, std::f64::consts::FRAC_PI_2));
    let mut limits = LOCKED.to_vec();
    limits.push(("rotZ", 1.0, -1.0));
    let (kind, _) = joint_kind(&generic_joint(&limits));
    assert!(
        matches!(
            kind,
            JointKind::Motion { motion: JointMotion::Slider { axis: DesignAxis::Z }, ref limits, .. } if limits.is_empty()
        ),
        "{kind:?}"
    );
}

#[test]
fn generic_native_joint_preserves_freedoms_and_limits() {
    let limits = [
        ("transX", 1.0, -1.0),
        ("transY", 0.0, 5.0),
        ("rotX", 1.0, -1.0),
        ("rotY", 1.0, -1.0),
    ];
    let result = decode(&generic_joint(&limits));
    let mut ir = result.ir().clone();
    let joint = joint_feature(&mut ir, "/A/Joint");
    assert!(matches!(
        &joint.kind,
        JointKind::Motion {
            motion: JointMotion::Native(_),
            ..
        }
    ));
    let (text, _) = encode(result.ir());
    let after = decode(&text);
    let written = after
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(&joint.kind),
            _ => None,
        })
        .expect("written joint feature");
    let JointKind::Motion {
        motion: JointMotion::Native(_),
        limits,
        ..
    } = written
    else {
        panic!("native motion")
    };
    assert_eq!(limits.len(), 4);
    assert!(limits
        .iter()
        .any(|limit| matches!(limit, AxisLimits::Translation {
        axis: DesignAxis::Y, limits: Some(Bounds { max: Some(Dimension::Literal(value)), .. }), ..
    } if close(value.get(), 50.0))));
}

/// A distance limit is reported lost while the stated freedoms remain.
#[test]
fn a_generic_joint_with_a_distance_limit_reports_it_lost() {
    let mut limits = LOCKED.to_vec();
    limits.push(("distance", 0.0, 5.0));
    let (kind, losses) = joint_kind(&generic_joint(&limits));
    assert!(
        matches!(
            kind,
            JointKind::Motion {
                motion: JointMotion::Cylindrical {
                    axis: DesignAxis::Z
                },
                ..
            }
        ),
        "{kind:?}"
    );
    for lost in ["limit:distance:physics:low", "limit:distance:physics:high"] {
        assert!(
            losses.iter().any(|loss| loss.contains(lost)),
            "{lost}: {losses:#?}"
        );
    }
}

/// A cylindrical joint written as a generic joint reads back as a cylindrical
/// joint with its limits: -π/6 to π/3 and 0 to 20 mm.
#[test]
fn a_cylindrical_joint_survives_a_write() {
    let mut limits = LOCKED.to_vec();
    limits.extend([("rotZ", -30.0, 60.0), ("transZ", 0.0, 2.0)]);
    let first = decode(&generic_joint(&limits));
    let (text, _) = encode(first.ir());
    assert!(text.contains("def PhysicsJoint"), "{text}");
    let (kind, _) = joint_kind(&text);
    let JointKind::Motion {
        motion: JointMotion::Cylindrical {
            axis: DesignAxis::Z,
        },
        limits,
        ..
    } = kind
    else {
        panic!("a cylindrical joint: {kind:?}");
    };
    let (low, high) = range(&limits, true);
    assert!(close(low, -std::f64::consts::PI / 6.0) && close(high, std::f64::consts::PI / 3.0));
    let (low, high) = range(&limits, false);
    assert!(close(low, 0.0) && close(high, 20.0));
}

/// An infinite bound still participates in the lock test (`low > high`):
/// `transZ` at `(0, -inf)` locks translation along Z, leaving a revolute
/// joint about Z with no `limit:transZ` loss.
#[test]
fn an_infinite_lock_bound_locks_the_axis_as_a_revolute_joint() {
    let mut limits = LOCKED.to_vec();
    limits.push(("transZ", 0.0, f64::NEG_INFINITY));
    let (kind, losses) = joint_kind(&generic_joint(&limits));
    assert!(
        matches!(
            kind,
            JointKind::Motion { motion: JointMotion::Revolute { axis: DesignAxis::Z }, ref limits, .. } if limits.is_empty()
        ),
        "{kind:?}"
    );
    assert!(
        losses.iter().all(|loss| !loss.contains("limit:transZ")),
        "{losses:#?}"
    );
}

/// A `NaN` limit bound is a value of its float type that has no reading as a
/// bound: a pinned decode keeps the joint and reports the bound lost.
#[test]
fn a_nan_limit_bound_is_reported_lost_under_a_pinned_decode() {
    use cadmpeg_ir::codec::Codec as _;

    use crate::loss::UsdLossCode;

    let mut limits = LOCKED.to_vec();
    limits.push(("rotZ", f64::NAN, 60.0));
    let source = generic_joint(&limits).replace("NaN", "nan");
    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.strictness.pinned = true;
    let result = crate::UsdCodec
        .decode(&mut std::io::Cursor::new(source.as_bytes()), &options)
        .expect("a pinned decode");
    let losses = &result.report().losses;
    assert_eq!(joints(result.ir()).len(), 1);
    assert!(
        losses.iter().any(
            |loss| loss.code == UsdLossCode::JointPropertyNotTransferred.kind()
                && loss.message.contains("limit:rotZ:physics:low (NaN)")
        ),
        "{losses:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::AttributeValueMalformed.kind()),
        "{losses:#?}"
    );
}

const MESH_RIG: &str = "#usda 1.0\ndef Xform \"Rig\"\n{\n    def Mesh \"Base\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    }\n    def Mesh \"Arm\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 2), (1, 0, 2), (0, 1, 2)]\n    }\n    def PhysicsRevoluteJoint \"Hinge\"\n    {\n        rel physics:body0 = </Rig/Base>\n        rel physics:body1 = </Rig/Arm>\n    }\n}\n";

/// The `export:value.unwritable` notes of `report`.
fn unwritable(report: &cadmpeg_ir::report::export::ExportReport) -> Vec<&str> {
    cadmpeg_test_support::losses::charged(&report.losses, "export/value.unwritable")
}

/// A joint whose body prim is left out for a point past the binary32 range
/// is left out with it: no written relationship names a prim the layer
/// does not hold.
#[test]
fn a_joint_to_a_prim_left_out_is_left_out_with_it() {
    let (mut ir, _, _) = decode(MESH_RIG).into_parts();
    let (written, _) = encode(&ir);
    let target = written
        .lines()
        .find_map(|line| line.trim().strip_prefix("rel physics:body1 = <"))
        .and_then(|rest| rest.strip_suffix('>'))
        .expect("the joint names its second body")
        .to_owned();
    let arm = ir
        .model
        .tessellations
        .iter()
        .position(|tessellation| tessellation.id.as_str().contains("Arm"))
        .expect("the arm mesh");
    ir.model.tessellations[arm]
        .edit_vertices(|point| {
            point.x = 1e300;
            Ok(())
        })
        .expect("a finite point");
    let (text, report) = encode(&ir);
    assert!(!text.contains("def Mesh \"Arm\""), "{text}");
    assert!(!text.contains(&format!("<{target}")), "{text}");
    assert!(!text.contains("PhysicsRevoluteJoint"), "{text}");
    let notes = unwritable(&report);
    assert!(
        notes.iter().any(|note| note.contains(&target))
            && notes.iter().any(|note| note.contains("Hinge")),
        "{:#?}",
        report.losses
    );
    let read = decode(&text);
    assert!(joints(read.ir()).is_empty());
    assert_eq!(read.ir().model.rigid_bodies.len(), 1);
}

/// A mass past the binary32 range is left out; its body stays and takes
/// the fallback mass.
#[test]
fn a_mass_past_the_binary32_range_is_left_out_and_its_body_stays() {
    let (mut ir, _, _) = decode(LAYER).into_parts();
    ir.model.mass_properties[0].mass = cadmpeg_ir::scalar::PositiveReal::new(1e39);
    let (text, report) = encode(&ir);
    assert!(!text.contains("physics:mass"), "{text}");
    let notes = unwritable(&report);
    assert!(
        notes.len() == 1 && notes[0].contains("/A/Base.physics:mass"),
        "{:#?}",
        report.losses
    );
    let read = decode(&text);
    assert_eq!(read.ir().model.rigid_bodies.len(), 2);
    assert_eq!(joints(read.ir()).len(), 1);
    assert!(read
        .ir()
        .model
        .mass_properties
        .iter()
        .all(|mass| mass.mass.is_none()));
}

#[test]
fn reversed_joint_bounds_are_reported() {
    let source = LAYER
        .replace("physics:lowerLimit = -90", "physics:lowerLimit = 90")
        .replace("physics:upperLimit = 90", "physics:upperLimit = -90");
    let (_, losses) = joint_kind(&source);
    assert!(
        losses.iter().any(|loss| loss.contains("reversed")),
        "{losses:?}"
    );
}

#[test]
fn generic_motion_forms_survive_a_write() {
    let cases: &[(&[&str], JointMotion)] = &[
        (&[], JointMotion::Rigid),
        (
            &["rotX"],
            JointMotion::Revolute {
                axis: DesignAxis::X,
            },
        ),
        (
            &["transY"],
            JointMotion::Slider {
                axis: DesignAxis::Y,
            },
        ),
        (
            &["transX", "rotX"],
            JointMotion::Cylindrical {
                axis: DesignAxis::X,
            },
        ),
        (
            &["transX", "transY", "rotZ"],
            JointMotion::Planar {
                axis: DesignAxis::Z,
            },
        ),
        (
            &["transX", "rotY"],
            JointMotion::PinSlot {
                axis: DesignAxis::Y,
                slide: DesignAxis::X,
            },
        ),
        (&["rotX", "rotY", "rotZ"], JointMotion::Ball),
    ];
    for (free, expected) in cases {
        let limits: Vec<_> = ["transX", "transY", "transZ", "rotX", "rotY", "rotZ"]
            .into_iter()
            .map(|axis| {
                if free.contains(&axis) {
                    (axis, -10.0, 20.0)
                } else {
                    (axis, 1.0, -1.0)
                }
            })
            .collect();
        let decoded = decode(&generic_joint(&limits));
        let (text, report) = encode(decoded.ir());
        assert!(report.losses.is_empty(), "{report:?}");
        let written = decode(&text);
        for ir in [decoded.ir(), written.ir()] {
            let kind = ir
                .design
                .features
                .iter()
                .find_map(|feature| match &feature.definition.operation {
                    FeatureOperation::Joint(joint) => Some(&joint.kind),
                    _ => None,
                })
                .expect("joint feature");
            let JointKind::Motion { motion, limits, .. } = kind else {
                panic!("motion")
            };
            assert_eq!(motion, expected);
            assert_eq!(limits.len(), free.len());
        }
    }
}

#[test]
fn spherical_options_survive_a_write() {
    let source = LAYER.replace("PhysicsRevoluteJoint", "PhysicsSphericalJoint")
        .replace("        uniform token physics:axis = \"X\"\n", "        uniform token physics:axis = \"Y\"\n        float physics:coneAngle0Limit = 30\n        float physics:coneAngle1Limit = 60\n        float physics:breakForce = 4\n        float physics:breakTorque = 5\n        bool physics:collisionEnabled = 1\n        bool physics:excludeFromArticulation = 1\n");
    let first = decode(&source);
    assert!(
        !first
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("physics:axis")),
        "{:?}",
        first.report().losses
    );
    let (text, _) = encode(first.ir());
    for property in [
        "uniform token physics:axis = \"Y\"",
        "coneAngle0Limit",
        "coneAngle1Limit",
        "breakForce",
        "breakTorque",
        "collisionEnabled",
        "excludeFromArticulation",
    ] {
        assert!(text.contains(property), "missing {property}: {text}");
    }
    let second = decode(&text);
    let options = |ir: &cadmpeg_ir::CadIr| {
        ir.design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Joint(joint) => Some(joint.native_options.clone()),
                _ => None,
            })
            .unwrap()
    };
    let before = options(first.ir());
    let after = options(second.ir());
    for (key, value) in before {
        match (value, after.get(&key).unwrap()) {
            (
                cadmpeg_ir::design::options::NativeOption::Real(Dimension::Literal(a)),
                cadmpeg_ir::design::options::NativeOption::Real(Dimension::Literal(b)),
            ) => assert!(close(a.get(), b.get())),
            (
                cadmpeg_ir::design::options::NativeOption::Angle(Dimension::Literal(a)),
                cadmpeg_ir::design::options::NativeOption::Angle(Dimension::Literal(b)),
            ) => assert!(close(a.get(), b.get())),
            (a, b) => assert_eq!(&a, b),
        }
    }
}

#[test]
fn spherical_axis_authorship_survives_a_write() {
    for axis in [Some("X"), Some("Y"), Some("Z"), None] {
        let property =
            axis.map(|axis| format!("        uniform token physics:axis = \"{axis}\"\n"));
        let source = LAYER
            .replace("PhysicsRevoluteJoint", "PhysicsSphericalJoint")
            .replace(
                "        uniform token physics:axis = \"X\"\n",
                property.as_deref().unwrap_or(""),
            );
        let first = decode(&source);
        let (text, _) = encode(first.ir());
        match axis {
            Some(axis) => assert!(
                text.contains(&format!("uniform token physics:axis = \"{axis}\"")),
                "{text}"
            ),
            None => assert!(!text.contains("physics:axis"), "{text}"),
        }
    }
}
