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
    // `PhysX` refuses a rack whose first body is not the one that turns.
    assert!(
        rack.contains("rel physics:body0 = </World/Slide>")
            && rack.contains("rel physics:body1 = </World/Leader>"),
        "{rack}"
    );
    let coefficients = tendon(&text, "Slides_1");
    assert!((coefficients[1] + 250.0).abs() < 1e-9, "{coefficients:?}");
}

/// The coupled scene with the slide along X, `beside` metres along Y from the
/// axis of the hinge.
fn crossed(beside: f64) -> String {
    let (before, track) = COUPLED.split_once("\"Track\"").unwrap();
    let track = track.replacen("axis = \"Z\"", "axis = \"X\"", 1).replacen(
        "localPos0 = (0, 1, 0)",
        &format!("localPos0 = (0, {beside}, 0)"),
        1,
    );
    format!("{before}\"Track\"{track}").replace(
        "translate = (0, 1, 0.05)",
        &format!("translate = (0.05, {beside}, 0)"),
    )
}

/// `PhysX` turns the ratio around where the pinion moves against the slide. A
/// pinion that turns about Z moves its far side, at a positive Y, along -X.
#[test]
fn a_rack_moves_as_physx_moves_it_on_each_side_of_its_pinion() {
    let turn = 1.0 / 900_f64.to_radians();
    for (place, rate) in [(-1.0, turn), (0.0, turn), (1.0, -turn)] {
        let source = decode(&crossed(place));
        let (text, _) = encode(source.ir());
        let coefficients = tendon(&text, "Slides_1");
        assert!(
            (coefficients[1] + rate).abs() < 1e-9,
            "{place}: {coefficients:?}"
        );
        assert_number(prim(&text, "Slides"), "physics:ratio", 900.0);
        // On the axis of the pinion, rounding would choose the way.
        let frame = prim(&text, "Track").split_once("localPos0 = (").unwrap().1;
        let beside: f64 = frame.split(", ").nth(1).unwrap().parse().unwrap();
        if place == 0.0 {
            assert!((-0.01..-1e-4).contains(&beside), "{beside}");
        } else {
            assert_eq!(beside, place);
        }
        let (again, _) = encode(decode(&text).ir());
        assert_eq!(tendon(&again, "Slides_1"), coefficients, "{place}");
    }
}

/// `text` with a prim `name` like `like`, in which `edits` replace text.
fn with_like(text: &str, like: &str, name: &str, edits: &[(&str, &str)]) -> String {
    let at = text.find(&format!("\"{like}\"")).unwrap();
    let at = text[..at].rfind("    def ").unwrap();
    let end = at + text[at..].find("\n    }\n").unwrap() + 7;
    let mut copy = text[at..end].replacen(like, name, 1);
    for (from, to) in edits {
        assert!(copy.contains(from), "{from} in {copy}");
        copy = copy.replace(from, to);
    }
    format!("{}{copy}{}", &text[..end], &text[end..])
}

/// Two pinions on one side of a rack, whose axes are opposite. No place of the
/// slide has both of them move along it.
#[test]
fn racks_of_pinions_with_opposite_axes_share_a_slide() {
    let back = "axis = \"Z\"\n        quatf physics:localRot0 = (0, 1, 0, 0)\n        \
                quatf physics:localRot1 = (0, 1, 0, 0)";
    let source = with_like(
        &crossed(-1.0),
        "HingeF",
        "HingeB",
        &[("/World/Follower", "/World/Back"), ("axis = \"Z\"", back)],
    );
    let source = with_like(&source, "Follower", "Back", &[]);
    let source = with_like(
        &source,
        "Slides",
        "SlidesB",
        &[("HingeL", "HingeB"), ("/World/Leader", "/World/Back")],
    );
    let (text, _) = encode(decode(&source).ir());
    for name in ["Slides", "SlidesB"] {
        assert_number(prim(&text, name), "physics:ratio", 900.0);
    }
    // Track and HingeB follow HingeL.
    for text in [&source, &text] {
        let scene = decode(text);
        let rate = |name: &str| {
            let found = followers(scene.ir(), |_| true).into_iter();
            let mut found = found.filter(|row| row.follower.feature.name.as_deref() == Some(name));
            found.next().unwrap().rate
        };
        let along = 1000.0 / 900_f64.to_radians();
        assert!((rate("Track") - along).abs() < 1e-6, "{}", rate("Track"));
        assert!((rate("HingeB") + 1.0).abs() < 1e-6, "{}", rate("HingeB"));
    }
}

/// `PhysX` refuses a rack whose first body is not on the hinge.
#[test]
fn a_pinion_that_is_fixed_to_its_shaft_couples_by_the_shaft() {
    let source = with_like(COUPLED, "Leader", "Key", &[]);
    let source = with_like(
        &source,
        "Track",
        "Keyed",
        &[
            ("PhysicsPrismaticJoint", "PhysicsFixedJoint"),
            ("/World/Base", "/World/Leader"),
            ("/World/Slide", "/World/Key"),
            ("uniform token physics:axis = \"Z\"", ""),
            ("point3f physics:localPos0 = (0, 1, 0)", ""),
            ("float physics:lowerLimit = -1", ""),
            ("float physics:upperLimit = 1", ""),
        ],
    );
    let (before, rack) = source.split_once("\"Slides\"").unwrap();
    let rack = rack.replacen("/World/Leader", "/World/Key", 1);
    let (text, _) = encode(decode(&format!("{before}\"Slides\"{rack}")).ir());
    let rack = prim(&text, "Slides");
    assert!(
        rack.contains("rel physics:body0 = </World/Leader>")
            && rack.contains("rel physics:body1 = </World/Slide>"),
        "{rack}"
    );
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
fn a_disabled_coupling_stays_disabled_and_nothing_follows() {
    for (kind, name) in [
        ("PhysxPhysicsGearJoint", "Turns"),
        ("PhysxPhysicsRackAndPinionJoint", "Slides"),
    ] {
        let head = format!("def {kind} \"{name}\"\n    {{\n");
        let off = format!("{head}        bool physics:jointEnabled = 0\n");
        let source = COUPLED.replace(&head, &off);
        assert_ne!(source, COUPLED);
        let first = decode(&source);
        assert_eq!(followers(first.ir(), |_| true).len(), 1);
        let (text, _) = encode(first.ir());
        let coupling = prim(&text, name);
        assert!(coupling.contains("physics:jointEnabled = 0"), "{coupling}");
    }
}

#[test]
fn a_joint_that_a_parameter_suppresses_is_written_disabled() {
    let mut ir = decode(COUPLED).ir().clone();
    assert!(!encode(&ir).0.contains("physics:jointEnabled = 0"));
    let followed = followers(&ir, |_| true);
    let id = followed[0].coupling.id.clone();
    drop(followed);
    cadmpeg_ir::test_support::suppress_by_parameter(&mut ir, &id);
    let (text, _) = encode(&ir);
    assert!(text.contains("physics:jointEnabled = 0"), "{text}");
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
