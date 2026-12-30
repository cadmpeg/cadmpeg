// SPDX-License-Identifier: Apache-2.0
//! The couplings of joints, as `PhysX` and Newton read them.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::shared::{
    Coupling, DriveAxis, DriveMode, JointDrive, JointKind, JointMotion,
};
use cadmpeg_ir::queries::followers::followers;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::CadIr;

use super::joint_feature;
use crate::test_support::{decode, encode};

/// A driven hinge `HingeL`, a hinge `HingeF` that stands at 30° and turns twice
/// as fast the other way, and a slide `Track` that stands at 0.05 m and moves
/// 1 m for 900° of `HingeL`.
const COUPLED: &str = include_str!("../../../tests/simulation/coupled.usda");

const ABOUT: DriveAxis = DriveAxis::Rotation { axis: FrameAxis::Z };
const ALONG: DriveAxis = DriveAxis::Translation { axis: FrameAxis::Z };

/// The text of the prim `name`, without the prims after it.
fn prim<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text.find(&format!("\"{name}\" (")).or_else(|| {
        let bare = format!("\"{name}\"\n");
        text.find(&bare)
    });
    let rest = &text[start.unwrap_or_else(|| panic!("no prim {name} in {text}"))..];
    &rest[..rest.find("}\n").unwrap_or(rest.len())]
}

/// The number that the property `name` of a prim states.
fn number(prim: &str, name: &str) -> f64 {
    let stated = prim
        .split_once(&format!("{name} = "))
        .unwrap_or_else(|| panic!("no {name} in {prim}"))
        .1;
    stated.lines().next().unwrap().parse().unwrap()
}

/// Asserts the number to the precision of a USD float.
fn assert_number(prim: &str, name: &str, expected: f64) {
    let found = number(prim, name);
    assert!(
        (found - expected).abs() <= 1e-6 * expected.abs().max(1.0),
        "{name} is {found}, not {expected}, in {prim}"
    );
}

/// The two coefficients of the tendon `name`.
fn tendon(text: &str, name: &str) -> [f64; 2] {
    let prim = prim(text, name);
    let list = prim.split_once("mjc:path:coef = [").unwrap().1;
    let list = list.split_once(']').unwrap().0;
    let (first, second) = list.split_once(", ").unwrap();
    [first, second].map(|value| value.parse().unwrap())
}

fn coupled(coupling: Coupling, at: &str) -> CadIr {
    let mut ir = decode(COUPLED).ir().clone();
    let JointKind::Coupling { coupling: held, .. } = &mut joint_feature(&mut ir, at).kind else {
        panic!("a coupling");
    };
    *held = coupling;
    ir
}

fn linear(axes: [DriveAxis; 2], ratio: f64, offset: f64) -> Coupling {
    let [ratio, offset] = [ratio, offset].map(|value| FiniteReal::new(value).unwrap());
    Coupling::Linear {
        axes,
        ratio,
        offset,
    }
}

fn joint_losses(ir: &CadIr) -> Vec<String> {
    let (_, report) = encode(ir);
    let losses = report.losses.iter().map(|loss| loss.message.clone());
    losses.filter(|loss| loss.contains(" joint")).collect()
}

#[test]
fn a_joint_that_follows_has_its_zero_where_its_leader_is_at_zero() {
    let first = decode(COUPLED);
    let (text, _) = encode(first.ir());
    let hinge = prim(&text, "HingeF");
    assert_number(hinge, "physics:lowerLimit", -750.0);
    assert_number(hinge, "physics:upperLimit", 690.0);
    let slide = prim(&text, "Track");
    assert_number(slide, "physics:lowerLimit", -1.05);
    assert_number(slide, "physics:upperLimit", 0.95);
    assert!(!text.contains("PhysicsJointStateAPI"), "{text}");
    let leader = prim(&text, "HingeL");
    assert_number(leader, "physics:lowerLimit", -720.0);

    // The bodies stand where they stood: each joint of the written stage is at
    // zero, and its coupling has no offset left.
    let again = decode(&text);
    let found = followers(again.ir(), |_| true);
    assert_eq!(found.len(), 2);
    for follower in found {
        assert!(follower.offset.abs() < 1e-4, "{follower:?}");
    }
}

#[test]
fn a_drive_of_a_joint_that_follows_aims_at_the_same_place() {
    let mut ir = decode(COUPLED).ir().clone();
    let hinge = joint_feature(&mut ir, "/World/HingeF");
    let JointKind::Motion { drives, .. } = &mut hinge.kind else {
        panic!("a motion");
    };
    let mut drive = JointDrive::new(ABOUT, DriveMode::Force);
    drive.target_position = FiniteReal::new(std::f64::consts::FRAC_PI_2);
    drives.push(drive);
    let (text, _) = encode(&ir);
    let hinge = prim(&text, "HingeF");
    assert_number(hinge, "drive:angular:physics:targetPosition", 60.0);
}

#[test]
fn turns_couple_by_a_gear_and_a_mimic() {
    let belt = Coupling::Belt {
        ratio: None,
        radii: [15.0, 10.0].map(|radius| Length::new(radius).map(Dimension::Literal)),
    };
    let relation = linear([ABOUT, ABOUT], 0.25, 0.0);
    let source = decode(COUPLED).ir().clone();
    for (ir, rate) in [
        (source, -2.0),
        (coupled(belt, "/World/Turns"), 1.5),
        (coupled(relation, "/World/Turns"), 0.25),
    ] {
        let (text, _) = encode(&ir);
        assert!(
            text.contains("def PhysxPhysicsGearJoint \"Turns\""),
            "{text}"
        );
        assert_number(prim(&text, "Turns"), "physics:gearRatio", -rate);
        let hinge = prim(&text, "HingeF");
        assert!(hinge.contains("\"NewtonMimicAPI\""), "{hinge}");
        assert_number(hinge, "newton:mimicCoef1", rate);
        assert!(!hinge.contains("newton:mimicCoef0"), "{hinge}");
        assert!(
            hinge.contains("rel newton:mimicJoint = [</World/Physics/HingeL>]"),
            "{hinge}"
        );
        assert!(!prim(&text, "HingeL").contains("NewtonMimicAPI"), "{text}");
    }
}

#[test]
fn a_turn_and_a_slide_couple_by_a_rack_and_a_tendon() {
    let screw = Coupling::Screw {
        pitch: Length::new(400.0).map(Dimension::Literal),
    };
    let relation = linear([ABOUT, ALONG], -20.0, 0.0);
    let source = decode(COUPLED).ir().clone();
    // The travel of the slide in metres per radian of the hinge.
    for (ir, rate) in [
        (source, 1.0 / 900_f64.to_radians()),
        (coupled(screw, "/World/Slides"), 0.4 / std::f64::consts::TAU),
        (coupled(relation, "/World/Slides"), -0.02),
    ] {
        let (text, report) = encode(&ir);
        let rack = prim(&text, "Slides");
        assert!(
            text.contains("def PhysxPhysicsRackAndPinionJoint \"Slides\""),
            "{text}"
        );
        let ratio = number(rack, "physics:ratio");
        assert!(((ratio * rate).to_radians() - 1.0).abs() < 1e-6, "{ratio}");
        assert!(!prim(&text, "Track").contains("NewtonMimicAPI"), "{text}");
        let coefficients = tendon(&text, "Slides_1");
        assert_eq!(coefficients[0], 1.0);
        assert!((coefficients[1] + rate).abs() < 1e-9, "{coefficients:?}");
        let losses: Vec<_> = report.losses.iter().map(|loss| &loss.message).collect();
        assert!(
            !losses.iter().any(|loss| loss.contains(" joint")),
            "{losses:?}"
        );
    }
}

#[test]
fn a_slide_that_leads_a_turn_is_the_prismatic_joint_of_the_rack() {
    let mut ir = decode(COUPLED).ir().clone();
    for (at, axis) in [("/World/HingeL", ALONG), ("/World/Track", ABOUT)] {
        let motion = if axis == ALONG {
            JointMotion::Slider { axis: FrameAxis::Z }
        } else {
            JointMotion::Revolute { axis: FrameAxis::Z }
        };
        let JointKind::Motion {
            motion: held,
            limits,
            drives,
            ..
        } = &mut joint_feature(&mut ir, at).kind
        else {
            panic!("a motion");
        };
        *held = motion;
        limits.clear();
        drives.clear();
    }
    let slides = joint_feature(&mut ir, "/World/Slides");
    let JointKind::Coupling { coupling, .. } = &mut slides.kind else {
        panic!("a coupling");
    };
    // A quarter radian for each millimetre.
    *coupling = linear([ALONG, ABOUT], 0.25, 0.0);
    let (text, _) = encode(&ir);
    let rack = prim(&text, "Slides");
    assert_number(rack, "physics:ratio", 250_f64.to_degrees());
    assert!(
        rack.contains("rel physics:hinge = </") && rack.contains("Track>"),
        "{rack}"
    );
    let coefficients = tendon(&text, "Slides_1");
    assert!((coefficients[1] + 250.0).abs() < 1e-9, "{coefficients:?}");
}

/// A slide `Track` that follows a slide `HingeL` at three times its travel, plus
/// 10 mm.
fn two_slides() -> CadIr {
    let mut ir = coupled(linear([ALONG, ALONG], 3.0, 10.0), "/World/Slides");
    let JointKind::Motion {
        motion,
        limits,
        drives,
        ..
    } = &mut joint_feature(&mut ir, "/World/HingeL").kind
    else {
        panic!("a motion");
    };
    *motion = JointMotion::Slider { axis: FrameAxis::Z };
    limits.clear();
    drives.clear();
    let turns = crate::ids::joint_feature("/World/Turns");
    ir.design.features.retain(|feature| feature.id != turns);
    ir
}

#[test]
fn two_slides_couple_by_a_mimic_alone() {
    let ir = two_slides();
    let (text, report) = encode(&ir);
    assert!(!text.contains("\"Slides"), "{text}");
    let track = prim(&text, "Track");
    assert_number(track, "newton:mimicCoef1", 3.0);
    // The relation puts the slide at 10 mm where its leader is at zero.
    assert_number(track, "physics:lowerLimit", -1.01);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.message.contains(" joint")),
        "{:#?}",
        report.losses
    );
}

#[test]
fn a_mimic_that_physx_does_not_read_is_reported() {
    let mut ir = two_slides();
    let JointKind::Motion { limits, .. } = &mut joint_feature(&mut ir, "/World/Track").kind else {
        panic!("a motion");
    };
    limits.clear();
    let losses = joint_losses(&ir);
    assert!(losses[0].starts_with("1 joints have"), "{losses:?}");
}

#[test]
fn a_coupling_of_a_joint_that_is_not_written_is_not_written() {
    let mut ir = decode(COUPLED).ir().clone();
    let JointKind::Motion { offset, .. } = &mut joint_feature(&mut ir, "/World/Track").kind else {
        panic!("a motion");
    };
    let held = ParameterId::mint("test:design:parameter#held").unwrap();
    offset.x = Some(Dimension::Parameter(held));
    let (text, _) = encode(&ir);
    assert!(!text.contains("RackAndPinion"), "{text}");
    assert!(!text.contains("MjcTendon"), "{text}");
    let losses = joint_losses(&ir);
    assert!(losses[0].starts_with("2 joints have"), "{losses:?}");
}

#[test]
fn a_mimic_and_a_start_position_of_the_source_stay() {
    let mimic = "(\n        prepend apiSchemas = [\"NewtonMimicAPI\", \"PhysicsJointStateAPI:angular\"]\n    )\n    {\n        rel newton:mimicJoint = </World/HingeL>\n        float newton:mimicCoef0 = 30\n        float newton:mimicCoef1 = -2\n        float state:angular:physics:position = 30\n";
    let source = COUPLED.replace(
        "def PhysicsRevoluteJoint \"HingeF\"\n    {\n",
        &format!("def PhysicsRevoluteJoint \"HingeF\" {mimic}"),
    );
    assert_ne!(source, COUPLED);
    let (text, _) = encode(decode(&source).ir());
    let hinge = prim(&text, "HingeF");
    assert_number(hinge, "newton:mimicCoef0", 30.0);
    assert_number(hinge, "physics:lowerLimit", -720.0);
    assert_number(hinge, "state:angular:physics:position", 30.0);
    assert_eq!(text.matches("newton:mimicCoef1").count(), 1, "{text}");
}

#[test]
fn a_spring_without_a_target_still_pulls_to_the_old_zero() {
    let source = COUPLED.replace(
        "def PhysicsRevoluteJoint \"HingeF\"\n    {\n",
        "def PhysicsRevoluteJoint \"HingeF\" (\n        prepend apiSchemas = [\"PhysicsDriveAPI:angular\"]\n    )\n    {\n        float drive:angular:physics:stiffness = 100\n",
    );
    assert_ne!(source, COUPLED);
    let mut ir = decode(&source).ir().clone();
    let JointKind::Motion { drives, .. } = &mut joint_feature(&mut ir, "/World/HingeF").kind else {
        panic!("a motion");
    };
    drives[0].target_position = None;
    // The other hinge has a motor, too, and leads as the first one.
    let (text, _) = encode(&ir);
    let hinge = prim(&text, "HingeF");
    assert_number(hinge, "drive:angular:physics:targetPosition", -30.0);
}

#[test]
fn a_start_position_of_the_source_leaves_the_gear_alone_to_physx() {
    let source = COUPLED.replace(
        "def PhysicsRevoluteJoint \"HingeF\"\n    {\n",
        "def PhysicsRevoluteJoint \"HingeF\" (\n        prepend apiSchemas = [\"PhysicsJointStateAPI:angular\"]\n    )\n    {\n        float state:angular:physics:position = 390\n",
    );
    assert_ne!(source, COUPLED);
    let (text, _) = encode(decode(&source).ir());
    assert_number(prim(&text, "HingeF"), "physics:lowerLimit", -720.0);
    assert!(!text.contains("NewtonMimicAPI"), "{text}");
    assert_eq!(tendon(&text, "Turns_1"), [1.0, 2.0]);
    let turns = prim(&text, "Turns_1");
    let start = 390_f64.to_radians();
    assert_number(turns, "mjc:range:min", start - 1e-6);
}

#[test]
fn the_zero_of_a_slide_moves_by_a_length_of_the_scene_on_a_scaled_body() {
    let source = COUPLED
        .replace(
            "    def Xform \"Leader\" (",
            "    def Xform \"Rail\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n        double3 xformOp:scale = (0.01, 0.01, 0.01)\n        uniform token[] xformOpOrder = [\"xformOp:scale\"]\n    }\n    def Xform \"Leader\" (",
        )
        .replace(
            "rel physics:body0 = </World/Base>\n        rel physics:body1 = </World/Slide>\n        uniform token physics:axis = \"Z\"\n        point3f physics:localPos0 = (0, 1, 0)",
            "rel physics:body0 = </World/Rail>\n        rel physics:body1 = </World/Slide>\n        uniform token physics:axis = \"Z\"\n        point3f physics:localPos0 = (0, 100, 0)",
        );
    let (text, _) = encode(decode(&source).ir());
    let track = prim(&text, "Track");
    assert!(track.contains("physics:localPos0 = (0, 100, 5)"), "{track}");
}

#[test]
fn joints_of_two_articulations_couple_by_a_tendon() {
    let source = COUPLED.replace(
        "rel physics:body0 = </World/Base>\n        rel physics:body1 = </World/Follower>",
        "rel physics:body1 = </World/Follower>",
    );
    assert_ne!(source, COUPLED);
    let (text, _) = encode(decode(&source).ir());
    assert!(text.contains("def PhysxPhysicsGearJoint"), "{text}");
    assert!(!text.contains("NewtonMimicAPI"), "{text}");
    assert_eq!(tendon(&text, "Turns_1"), [1.0, 2.0]);
}

#[test]
fn a_coupling_without_a_fixed_ratio_is_not_written_and_is_reported() {
    let native = Coupling::Native(NonBlankString::new("differential").unwrap());
    let ir = coupled(native, "/World/Turns");
    let losses = joint_losses(&ir);
    assert!(losses[0].starts_with("1 joints have"), "{losses:?}");
    let ir = coupled(Coupling::Screw { pitch: None }, "/World/Slides");
    let losses = joint_losses(&ir);
    assert!(losses[0].starts_with("1 joints have"), "{losses:?}");
    let (text, _) = encode(&ir);
    assert!(!text.contains("RackAndPinion"), "{text}");
}
