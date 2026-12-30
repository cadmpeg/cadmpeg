// SPDX-License-Identifier: Apache-2.0
//! Joints of an articulation that slide and have one more freedom, written as
//! chains of joints with one freedom.

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Joint, JointKind, JointMotion};
use cadmpeg_ir::CadIr;

use super::close;
use crate::loss::UsdLossCode;
use crate::test_support::{decode, encode};

/// An arm that `lines` hold to a base with the freedoms that `locked` leaves.
/// The arm stands 3 along x, 5 along z, and turned by 30 degrees.
fn source(locked: &[&str], lines: &str) -> String {
    let limits = locked.iter().fold(String::new(), |lines, axis| {
        lines + &format!("\"PhysicsLimitAPI:{axis}\", ")
    });
    let locks = locked.iter().fold(String::new(), |lines, axis| {
        lines
            + &format!("float limit:{axis}:physics:low = 1\nfloat limit:{axis}:physics:high = -1\n")
    });
    format!(
        r#"#usda 1.0
(
    metersPerUnit = 0.001
    upAxis = "Z"
)
def Xform "A"
{{
    def Xform "Base" (prepend apiSchemas = ["PhysicsRigidBodyAPI", "PhysicsArticulationRootAPI"])
    {{
    }}
    def Xform "Arm" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {{
        double3 xformOp:translate = (3, 0, 5)
        double xformOp:rotateZ = 30
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateZ"]
    }}
    def PhysicsJoint "Joint" (
        prepend apiSchemas = [{limits}"PhysicsLimitAPI:rotZ", "PhysicsDriveAPI:rotZ"]
    )
    {{
        rel physics:body0 = </A/Base>
        rel physics:body1 = </A/Arm>
        {locks}
        {lines}
        float limit:rotZ:physics:low = -90
        float limit:rotZ:physics:high = 90
        float drive:rotZ:physics:targetPosition = 45
        float drive:rotZ:physics:stiffness = 2
    }}
}}
"#
    )
}

fn joint(ir: &mut CadIr) -> &mut Joint {
    ir.design
        .features
        .iter_mut()
        .find_map(|feature| match &mut feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(&mut **joint),
            _ => None,
        })
        .expect("the joint is a design joint")
}

/// The document of `source` as another format states it, whose joints name no
/// USD prim type.
fn document(source: &str) -> CadIr {
    let mut ir = decode(source).ir().clone();
    joint(&mut ir).native_options.clear();
    ir
}

/// The text of the prim `name` without that of the prims after it.
fn prim<'a>(text: &'a str, kind: &str, name: &str) -> &'a str {
    let start = text
        .find(&format!("def {kind} \"{name}\""))
        .unwrap_or_else(|| panic!("{kind} {name}: {text}"));
    let rest = &text[start..];
    let end = rest[4..].find("def ").map_or(rest.len(), |end| end + 4);
    &rest[..end]
}

const PLANAR: [&str; 3] = ["transZ", "rotX", "rotY"];
const CYLINDRICAL: [&str; 4] = ["transX", "transY", "rotX", "rotY"];

#[test]
fn a_cylindrical_joint_of_an_articulation_is_a_slide_and_a_turn_with_a_link_between_them() {
    let ir = document(&source(&CYLINDRICAL, ""));
    let (text, _) = encode(&ir);
    assert!(!text.contains("def PhysicsJoint "), "{text}");

    let link = prim(&text, "Xform", "Joint_Link");
    for line in [
        "\"PhysicsRigidBodyAPI\", \"PhysicsMassAPI\", \"CadmpegJointLinkAPI\"",
        "float physics:mass = ",
        // The link stands on the axis of the base, as far along it as the arm.
        "(0, 0, 0.005, 1))",
        "\"!resetXformStack!\"",
    ] {
        assert!(link.contains(line), "{line}: {link}");
    }
    let slide = prim(&text, "PhysicsPrismaticJoint", "Joint");
    for line in [
        "rel physics:body0 = </A/Base>",
        "/Joint_Link>",
        "uniform token physics:axis = \"Z\"",
        "float state:linear:physics:position = 0.005",
    ] {
        assert!(slide.contains(line), "{line}: {slide}");
    }
    assert!(!slide.contains("physics:lowerLimit"), "{slide}");
    let turn = prim(&text, "PhysicsRevoluteJoint", "Joint_1");
    for line in [
        "/Joint_Link>",
        "rel physics:body1 = </A/Arm>",
        "uniform token physics:axis = \"Z\"",
        "float physics:lowerLimit = -90",
        "float physics:upperLimit = 90",
        "float state:angular:physics:position = 30",
        "float drive:angular:physics:targetPosition = 45",
        "float drive:angular:physics:stiffness = 2",
    ] {
        assert!(turn.contains(line), "{line}: {turn}");
    }
}

#[test]
fn a_planar_joint_slides_along_two_axes_of_the_first_frame_before_it_turns() {
    let limit = "float limit:transY:physics:low = -4\nfloat limit:transY:physics:high = 4";
    let planar = source(&PLANAR, limit).replace(
        "\"PhysicsLimitAPI:rotZ\"",
        "\"PhysicsLimitAPI:transY\", \"PhysicsLimitAPI:rotZ\"",
    );
    let (text, _) = encode(&document(&planar));
    let first = prim(&text, "PhysicsPrismaticJoint", "Joint");
    assert!(first.contains("physics:axis = \"X\""), "{first}");
    assert!(
        first.contains("float state:linear:physics:position = 0.003"),
        "{first}"
    );
    let second = prim(&text, "PhysicsPrismaticJoint", "Joint_1");
    for line in [
        "physics:axis = \"Y\"",
        "float physics:lowerLimit = -0.004",
        "float physics:upperLimit = 0.004",
    ] {
        assert!(second.contains(line), "{line}: {second}");
    }
    let turn = prim(&text, "PhysicsRevoluteJoint", "Joint_2");
    assert!(turn.contains("rel physics:body1 = </A/Arm>"), "{turn}");
    assert_eq!(text.matches("\"CadmpegJointLinkAPI\"").count(), 2, "{text}");
}

#[test]
fn the_parts_of_a_chain_do_not_collide_with_each_other() {
    let (text, _) = encode(&document(&source(&PLANAR, "")));
    let arm = prim(&text, "Xform", "Arm");
    assert!(arm.contains("\"PhysicsFilteredPairsAPI\""), "{arm}");
    assert!(
        arm.contains("rel physics:filteredPairs = [</A/Base>]"),
        "{arm}"
    );
}

#[test]
fn a_chain_is_read_as_the_joint_that_it_states() {
    for (locked, motion) in [
        (
            CYLINDRICAL.as_slice(),
            JointMotion::Cylindrical { axis: FrameAxis::Z },
        ),
        (
            PLANAR.as_slice(),
            JointMotion::Planar { axis: FrameAxis::Z },
        ),
        (
            ["transY", "transZ", "rotX", "rotY"].as_slice(),
            JointMotion::PinSlot {
                axis: FrameAxis::Z,
                slide: FrameAxis::X,
            },
        ),
    ] {
        let mut ir = document(&source(locked, ""));
        let (text, _) = encode(&ir);
        assert!(text.contains("CadmpegJointLinkAPI"), "{text}");
        let read = decode(&text);
        let losses = &read.report().losses;
        assert!(losses.is_empty(), "{losses:#?}");
        let mut read = read.ir().clone();
        assert_eq!(read.model.occurrences.len(), ir.model.occurrences.len());
        assert_eq!(read.model.rigid_bodies.len(), ir.model.rigid_bodies.len());
        assert!(read.model.mass_properties.is_empty());
        assert!(read.model.solver_settings.is_empty());

        let (read, stated) = (joint(&mut read).clone(), joint(&mut ir).clone());
        let [(found, limits, drives), (_, stated_limits, stated_drives)] =
            [&read, &stated].map(|joint| match &joint.kind {
                JointKind::Motion {
                    motion,
                    limits,
                    drives,
                    ..
                } => (motion, limits, drives),
                other => panic!("{other:#?}"),
            });
        assert_eq!(*found, motion);
        assert_eq!(limits, stated_limits);
        let ([drive], [stated_drive]) = (drives.as_slice(), stated_drives.as_slice()) else {
            panic!("{drives:#?}");
        };
        assert_eq!(drive.axis, stated_drive.axis);
        assert_eq!(drive.target_position, stated_drive.target_position);
        let [stiffness, stated_stiffness] =
            [drive, stated_drive].map(|drive| drive.stiffness.expect("the drive is stiff").get());
        assert!(close(stiffness, stated_stiffness), "{drive:#?}");
        assert_eq!(read.connectors, stated.connectors);
        assert!(read.native_options.is_empty(), "{read:#?}");
    }
}

#[test]
fn a_joint_outside_an_articulation_is_one_prim_that_states_its_free_axes() {
    let free = source(&CYLINDRICAL, "").replace(", \"PhysicsArticulationRootAPI\"", "");
    let (text, _) = encode(&document(&free));
    let joint = prim(&text, "PhysicsJoint", "Joint");
    assert!(joint.contains("\"PhysicsLimitAPI:transZ\""), "{joint}");
    assert!(!joint.contains("limit:transZ:"), "{joint}");
    assert!(!text.contains("CadmpegJointLinkAPI"), "{text}");
}

/// The number of joints in `ir`, and whether a component stands for the link.
fn parts(ir: &CadIr) -> (usize, bool) {
    let joints = ir
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)));
    let mut placed = ir.model.occurrences.iter();
    let link = placed.any(|placed| placed.id.as_str().ends_with("Joint_Link"));
    (joints.count(), link)
}

#[test]
fn a_link_with_one_joint_is_a_body() {
    let (text, _) = encode(&document(&source(&CYLINDRICAL, "")));
    assert_eq!(parts(decode(&text).ir()), (1, false));
    let cut = text.replacen(
        "def PhysicsRevoluteJoint \"Joint_1\"",
        "over \"Joint_1\"",
        1,
    );
    assert_ne!(cut, text);
    assert_eq!(parts(decode(&cut).ir()), (1, true));
}

#[test]
fn a_collision_filter_of_the_source_is_reported() {
    let filtered = source(&CYLINDRICAL, "").replace(
        "\"Arm\" (prepend apiSchemas = [",
        "\"Arm\" (prepend apiSchemas = [\"PhysicsFilteredPairsAPI\", ",
    );
    let filtered = filtered.replace(
        "double3 xformOp:translate",
        "rel physics:filteredPairs = </A/Base>\n        double3 xformOp:translate",
    );
    let read = decode(&filtered);
    let losses = &read.report().losses;
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == UsdLossCode::ApiSchemaNotTransferred.kind()),
        "{losses:#?}"
    );
}

#[test]
fn a_planar_joint_that_cannot_turn_is_two_slides() {
    let still = source(&PLANAR, "")
        .replace("xformOp:rotateZ = 30", "xformOp:rotateZ = 0")
        .replace("physics:low = -90", "physics:low = 0")
        .replace("physics:high = 90", "physics:high = 0")
        .replace(", \"PhysicsDriveAPI:rotZ\"", "")
        .replace("float drive:rotZ:physics:targetPosition = 45", "")
        .replace("float drive:rotZ:physics:stiffness = 2", "");
    let mut ir = document(&still);
    let (text, _) = encode(&ir);
    assert_eq!(text.matches("def PhysicsPrismaticJoint ").count(), 2);
    assert!(!text.contains("def PhysicsRevoluteJoint "), "{text}");
    let mut read = decode(&text).ir().clone();
    assert_eq!(joint(&mut read).kind, joint(&mut ir).kind);
}

#[test]
fn a_joint_that_holds_the_root_of_an_articulation_stays_one_prim() {
    let rooted = source(&CYLINDRICAL, "")
        .replace(", \"PhysicsArticulationRootAPI\"", "")
        .replace(
            "\"PhysicsDriveAPI:rotZ\"",
            "\"PhysicsDriveAPI:rotZ\", \"PhysicsArticulationRootAPI\"",
        )
        .replace("rel physics:body0 = </A/Base>", "");
    let (text, _) = encode(&document(&rooted));
    let joint = prim(&text, "PhysicsJoint", "Joint");
    assert!(joint.contains("\"PhysicsArticulationRootAPI\""), "{joint}");
}

#[test]
fn a_chain_that_states_more_than_one_joint_does_is_read_as_its_parts() {
    let ir = document(&source(&CYLINDRICAL, ""));
    let (text, _) = encode(&ir);
    let link = ("Xform", "Joint_Link");
    let slide = ("PhysicsPrismaticJoint", "Joint");
    let turn = ("PhysicsRevoluteJoint", "Joint_1");
    let axis = "uniform token physics:axis";
    let slid = "float state:linear:physics:position = 0.005";
    let turned = "float state:angular:physics:position = 30";
    for ((kind, name), at, line) in [
        (slide, slid, "float state:linear:physics:position = 0.007"),
        (turn, turned, "float state:angular:physics:position = 10"),
        (link, "(0, 0, 0.005, 1))", "(0, 0.001, 0.005, 1))"),
        (
            link,
            "float physics:mass",
            "float3 physics:velocity = (1, 0, 0)",
        ),
        (
            link,
            "float physics:mass",
            "point3f physics:centerOfMass = (1, 0, 0)",
        ),
        (link, "float physics:mass", "float physics:density = 5"),
        (slide, axis, "bool physics:jointEnabled = 0"),
        (slide, axis, "bool physics:excludeFromArticulation = 1"),
        (slide, axis, "bool physics:collisionEnabled = 1"),
        (turn, axis, "float physics:breakForce = 5"),
        (turn, axis, "float state:angular:physics:velocity = 5"),
        (
            slide,
            axis,
            "float physics:lowerLimit = 1\nfloat physics:upperLimit = -1",
        ),
    ] {
        let stated = prim(&text, kind, name);
        // A state or a place is another one, and any other line is added.
        let edited = if line.contains("position") || line.starts_with('(') {
            stated.replacen(at, line, 1)
        } else {
            stated.replacen(at, &format!("{line}\n{at}"), 1)
        };
        assert_ne!(edited, stated);
        let read = decode(&text.replacen(stated, &edited, 1));
        assert_eq!(parts(read.ir()), (2, true), "{line}");
    }
}

#[test]
fn a_chain_far_from_the_origin_is_read_as_one_joint() {
    // 100 m, where single precision rounds to more than the resolution of a
    // stated position.
    let far = source(&CYLINDRICAL, "")
        .replace("(3, 0, 5)", "(100003.0123, 0.0457, 100005.0789)")
        .replace(
            "rel physics:body1 = </A/Arm>",
            "rel physics:body1 = </A/Arm>\n        point3f physics:localPos0 = (100003.0123, 0.0457, 0)",
        );
    let (text, _) = encode(&document(&far));
    assert_eq!(parts(decode(&text).ir()), (1, false), "{text}");
}

#[test]
fn a_turn_is_compared_in_degrees_in_a_layer_of_metres() {
    let (text, _) = encode(&document(&source(&CYLINDRICAL, "")));
    assert!(text.contains("metersPerUnit = 1\n"), "{text}");
    let turned = "float state:angular:physics:position = 30";
    for (stated, joints) in [("30.0001", 1), ("30.5", 2), ("390", 2)] {
        let edited = text.replacen(turned, &turned.replace("30", stated), 1);
        assert_ne!(edited, text);
        assert_eq!(parts(decode(&edited).ir()).0, joints, "{stated}");
    }
}
