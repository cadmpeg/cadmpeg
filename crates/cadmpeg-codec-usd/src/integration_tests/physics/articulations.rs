// SPDX-License-Identifier: Apache-2.0
//! The bodies and joints of an articulation, in the order and at the place
//! that a simulator reads.

use cadmpeg_ir::codec::write::SceneOptions;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{JointKind, JointMotion};
use cadmpeg_ir::ids::MassPropertiesId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::{MassProperties, PhysicsTarget};
use cadmpeg_ir::scalar::{FinitePoint3, PositiveReal};
use cadmpeg_ir::up_axis::UpAxis;

use super::close;
use crate::test_support::{decode, encode, encode_with};

/// A base that a fixed joint holds to the world and two arms on hinges, with
/// the articulation root on the fixed joint. The first hinge names its arm
/// first, and the third hinge closes a loop.
const FIXED_BASE: &str = r#"#usda 1.0
(
    metersPerUnit = 0.001
)
def Xform "A"
{
    def Xform "Base" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
    }
    def Xform "Left" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
    }
    def Xform "Right" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
    }
    def PhysicsFixedJoint "Ground" (
        prepend apiSchemas = ["PhysicsArticulationRootAPI", "NewtonArticulationRootAPI"]
    )
    {
        rel physics:body1 = </A/Base>
        bool newton:selfCollisionEnabled = 0
    }
    def PhysicsRevoluteJoint "One"
    {
        rel physics:body0 = </A/Left>
        rel physics:body1 = </A/Base>
        uniform token physics:axis = "X"
        point3f physics:localPos0 = (1, 2, 3)
        point3f physics:localPos1 = (4, 5, 6)
        float physics:lowerLimit = -90
        float physics:upperLimit = 30
    }
    def PhysicsRevoluteJoint "Two"
    {
        rel physics:body0 = </A/Base>
        rel physics:body1 = </A/Right>
        uniform token physics:axis = "Z"
    }
    def PhysicsRevoluteJoint "Z_Loop"
    {
        rel physics:body0 = </A/Left>
        rel physics:body1 = </A/Right>
        uniform token physics:axis = "Z"
    }
}
"#;

/// The text of the prim `name` in `text`, without the prims after it.
fn prim<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text
        .find(&format!("\"{name}\""))
        .unwrap_or_else(|| panic!("no prim {name} in {text}"));
    let rest = &text[start..];
    &rest[..rest.find("}\n").unwrap_or(rest.len())]
}

#[test]
fn an_articulation_root_on_a_joint_is_the_body_that_the_joint_holds_to_the_world() {
    let first = decode(FIXED_BASE);
    let [articulation] = first.ir().model.articulations.as_slice() else {
        panic!("one articulation: {:#?}", first.ir().model.articulations);
    };
    let ground = crate::ids::joint_feature("/A/Ground");
    assert_eq!(articulation.joint.as_ref(), Some(&ground));
    let PhysicsTarget::Occurrence { occurrence } = &articulation.root.entity else {
        panic!("an occurrence: {articulation:#?}");
    };
    assert_eq!(occurrence, &crate::ids::occurrence("/A/Base"));

    let (text, _) = encode(first.ir());
    let written = prim(&text, "Ground");
    assert!(written.contains("PhysicsArticulationRootAPI"), "{text}");
    assert!(
        written.contains("newton:selfCollisionEnabled = 0"),
        "{text}"
    );
    assert_eq!(text.matches("PhysicsArticulationRootAPI").count(), 1);
    let again = decode(&text);
    assert_eq!(again.ir().model.articulations.len(), 1);
    assert!(again.ir().model.articulations[0].joint.is_some());
}

#[test]
fn an_articulation_root_on_a_joint_between_two_bodies_is_reported() {
    let source = FIXED_BASE.replace(
        "rel physics:body1 = </A/Base>\n        bool",
        "rel physics:body0 = </A/Left>\n        rel physics:body1 = </A/Base>\n        bool",
    );
    assert_ne!(source, FIXED_BASE);
    let result = decode(&source);
    assert!(result.ir().model.articulations.is_empty());
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("/A/Ground: PhysicsArticulationRootAPI")));
}

#[test]
fn a_joint_of_an_articulation_names_the_body_it_holds_second_and_keeps_its_motion() {
    let first = decode(FIXED_BASE);
    let (text, _) = encode(first.ir());
    let written = prim(&text, "One");
    let at = |name: &str| {
        written
            .find(name)
            .unwrap_or_else(|| panic!("{name}: {written}"))
    };
    assert!(at("physics:body0") < at("Base>") && at("Base>") < at("physics:body1"));
    assert!(written.contains("physics:lowerLimit = -90"), "{written}");
    assert!(written.contains("physics:upperLimit = 30"), "{written}");
    assert!(prim(&text, "Z_Loop").contains("physics:excludeFromArticulation = 1"));
    assert!(!written.contains("excludeFromArticulation"), "{written}");

    // Where the hinge turns by an angle, Left is at the same place in Base.
    let second = decode(&text);
    let place = |ir: &cadmpeg_ir::CadIr, base: usize, angle: f64| {
        let id = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("One"))
            .unwrap();
        let FeatureOperation::Joint(joint) = &id.definition.operation else {
            panic!("a joint");
        };
        let JointKind::Motion {
            motion: JointMotion::Revolute { axis },
            ..
        } = &joint.kind
        else {
            panic!("a hinge");
        };
        let onto = crate::joint::alignment(*axis);
        let (sin, cos) = angle.sin_cos();
        let turn = cadmpeg_ir::transform::Transform::affine([
            [cos, -sin, 0.0, 0.0],
            [sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let frames = [0, 1].map(|side| {
            let (_, frame) = joint.connectors[side].component_frame().unwrap();
            frame.compose(onto).unwrap()
        });
        let second_in_first = frames[0]
            .compose(turn)
            .unwrap()
            .compose(frames[1].try_inverse_affine().unwrap())
            .unwrap();
        if base == 0 {
            second_in_first
        } else {
            second_in_first.try_inverse_affine().unwrap()
        }
    };
    for angle in [0.0, 0.4, -1.1] {
        let before = place(first.ir(), 1, angle).affine_rows();
        let after = place(second.ir(), 0, angle).affine_rows();
        for (before, after) in before.iter().flatten().zip(after.iter().flatten()) {
            assert!(close(*before, *after), "{before} != {after}");
        }
    }
}

#[test]
fn a_joint_that_the_source_keeps_out_of_the_articulation_stays_out() {
    let source = FIXED_BASE.replace(
        "rel physics:body1 = </A/Right>\n        uniform token physics:axis = \"Z\"\n    }\n    def PhysicsRevoluteJoint \"Z_Loop\"",
        "rel physics:body1 = </A/Right>\n        uniform token physics:axis = \"Z\"\n        bool physics:excludeFromArticulation = 1\n    }\n    def PhysicsRevoluteJoint \"Z_Loop\"",
    );
    assert_ne!(source, FIXED_BASE);
    let (text, _) = encode(decode(&source).ir());
    assert!(prim(&text, "Two").contains("physics:excludeFromArticulation = 1"));
    assert!(!prim(&text, "Z_Loop").contains("excludeFromArticulation"));
}

#[test]
fn a_joint_with_a_motion_of_its_first_body_keeps_its_order_and_leaves_the_articulation() {
    let slot = ["transY", "transZ", "rotX", "rotY"];
    let schemas = slot
        .map(|axis| format!("\"PhysicsLimitAPI:{axis}\""))
        .join(", ");
    let locks = slot
        .map(|axis| format!("float limit:{axis}:physics:low = 1\n        float limit:{axis}:physics:high = -1\n"))
        .join("        ");
    let source = FIXED_BASE
        .replace(
            "def PhysicsRevoluteJoint \"One\"",
            &format!("def PhysicsJoint \"One\" (prepend apiSchemas = [{schemas}])"),
        )
        .replace(
            "        uniform token physics:axis = \"X\"\n",
            &format!("        {locks}"),
        )
        .replace(
            "        float physics:lowerLimit = -90\n        float physics:upperLimit = 30\n",
            "",
        );
    let (text, _) = encode(decode(&source).ir());
    let written = prim(&text, "One");
    assert!(written.contains("rel physics:body0 = </A/Left>"), "{text}");
    assert!(written.contains("excludeFromArticulation = 1"), "{text}");
}

/// A rigid body inside a rigid body, each at 10 mm along x, that a hinge
/// connects. The inner one leaves the transforms above it.
const NESTED: &str = r#"#usda 1.0
(
    defaultPrim = "A"
    metersPerUnit = 0.001
    upAxis = "Z"
)
def Xform "A"
{
    def Xform "Outer" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
        double3 xformOp:translate = (10, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        def Xform "Inner" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
        {
            vector3f physics:velocity = (0, 5, 0)
            double3 xformOp:translate = (20, 0, 0)
            uniform token[] xformOpOrder = ["!resetXformStack!", "xformOp:translate"]
        }
        def Xform "Fixed"
        {
            double3 xformOp:translate = (0, 3, 0)
            uniform token[] xformOpOrder = ["xformOp:translate"]
        }
    }
    def Xform "Other" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
    }
    def PhysicsRevoluteJoint "Hinge"
    {
        rel physics:body0 = </A/Outer/Fixed>
        rel physics:body1 = </A/Other>
        uniform token physics:axis = "Z"
    }
}
"#;

#[test]
fn a_rigid_body_inside_another_leaves_the_transforms_above_it() {
    let first = decode(NESTED);
    let (text, _) = encode(first.ir());
    assert_eq!(text.matches("!resetXformStack!").count(), 1, "{text}");
    let inner = &text[text.find("\"Inner\"").unwrap()..];
    assert!(inner.contains("(0.02, 0, 0, 1)"), "{text}");
    assert!(inner.contains("physics:velocity = (0, 0.005, 0)"), "{text}");
    let place = |ir: &cadmpeg_ir::CadIr| {
        let id = crate::ids::occurrence("/A/Outer/Inner");
        let mut placed = ir.model.occurrences.iter();
        placed.find(|placed| placed.id == id).unwrap().transform
    };
    assert_eq!(place(first.ir()), place(decode(&text).ir()));
}

#[test]
fn a_joint_on_a_prim_inside_a_rigid_body_is_on_that_body() {
    let (text, _) = encode(decode(NESTED).ir());
    assert_eq!(text.matches("PhysicsRigidBodyAPI").count(), 3, "{text}");
    let hinge = prim(&text, "Hinge");
    assert!(hinge.contains("rel physics:body0 = </A/Outer>"), "{text}");
    assert!(
        hinge.contains("physics:localPos0 = (0, 0.003, 0)"),
        "{text}"
    );
}

#[test]
fn a_turned_model_keeps_its_joints_to_the_world() {
    let first = decode(FIXED_BASE);
    let scene = SceneOptions {
        up_axis: Some(UpAxis::Z),
        ..SceneOptions::DEFAULT
    };
    let (text, _) = encode_with(first.ir(), scene);
    // The world side of the ground is a quarter turn about x from the base.
    let ground = prim(&text, "Ground");
    assert!(
        ground.contains("physics:localRot0 = (0.70710677, 0.70710677, 0, 0)"),
        "{text}"
    );
}

#[test]
fn a_mass_record_of_an_occurrence_holds_before_one_of_its_definition() {
    let mut ir = decode(NESTED).into_parts().0;
    let id = crate::ids::occurrence("/A/Other");
    let mut placed = ir.model.occurrences.iter();
    let definition = placed
        .find(|placed| placed.id == id)
        .unwrap()
        .prototype
        .clone();
    let mut state = |key: &str, target: PhysicsTarget, mass: Option<f64>, center: f64| {
        ir.model.mass_properties.push(MassProperties {
            mass: mass.and_then(PositiveReal::new),
            center_of_mass: FinitePoint3::new(Point3::new(center, 0.0, 0.0)),
            ..MassProperties::new(
                MassPropertiesId::mint(format!("test:model:mass#{key}")).unwrap(),
                target.into(),
            )
        });
    };
    state(
        "a",
        PhysicsTarget::Definition { definition },
        Some(4.0),
        1.0,
    );
    state("b", PhysicsTarget::Occurrence { occurrence: id }, None, 2.0);
    let (text, _) = encode(&ir);
    let other = prim(&text, "Other");
    assert_eq!(text.matches("physics:mass = 4").count(), 1, "{text}");
    assert!(
        other.contains("physics:centerOfMass = (0.002, 0, 0)"),
        "{text}"
    );
    assert_eq!(text.matches("physics:centerOfMass").count(), 1, "{text}");
}

/// An arm on a base, turned 200 degrees about their hinge and 4 mm along a
/// slider.
const PLACED: &str = r#"#usda 1.0
(
    defaultPrim = "A"
    metersPerUnit = 0.001
    upAxis = "Z"
)
def Xform "A"
{
    def Xform "Base" (prepend apiSchemas = ["PhysicsRigidBodyAPI", "PhysicsArticulationRootAPI"])
    {
    }
    def Xform "Arm" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
        double xformOp:rotateZ = 200
        uniform token[] xformOpOrder = ["xformOp:rotateZ"]
    }
    def Xform "Slide" (prepend apiSchemas = ["PhysicsRigidBodyAPI"])
    {
        double3 xformOp:translate = (0, 0, 4)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
    def PhysicsRevoluteJoint "Hinge"
    {
        rel physics:body0 = </A/Base>
        rel physics:body1 = </A/Arm>
        uniform token physics:axis = "Z"
        float physics:lowerLimit = 90
        float physics:upperLimit = 270
    }
    def PhysicsPrismaticJoint "Rail"
    {
        rel physics:body0 = </A/Slide>
        rel physics:body1 = </A/Base>
        uniform token physics:axis = "Z"
    }
}
"#;

#[test]
fn a_joint_states_the_coordinate_at_which_its_components_are_placed() {
    let (text, _) = encode(decode(PLACED).ir());
    let hinge = prim(&text, "Hinge");
    assert!(hinge.contains("PhysicsJointStateAPI:angular"), "{text}");
    assert!(
        hinge.contains("float state:angular:physics:position = 200"),
        "{text}"
    );
    // The base is 4 mm below the slide, and stays so when it is named first.
    let rail = prim(&text, "Rail");
    assert!(rail.contains("rel physics:body0 = </A/Base>"), "{text}");
    assert!(
        rail.contains("float state:linear:physics:position = -0.004"),
        "{text}"
    );
    let (again, _) = encode(decode(&text).ir());
    assert_eq!(again.matches("physics:position = ").count(), 2, "{again}");
}

#[test]
fn a_joint_at_its_zero_states_no_coordinate() {
    let (text, _) = encode(decode(FIXED_BASE).ir());
    assert!(!text.contains("PhysicsJointStateAPI"), "{text}");
}

/// An arm at `place` that the joint `joint` holds to a base. The joint names
/// the arm first and locks the freedoms `locked`.
fn arm(place: &str, joint: &str, locked: &[&str], lines: &str) -> String {
    let limits: Vec<_> = locked
        .iter()
        .map(|axis| format!("\"PhysicsLimitAPI:{axis}\""))
        .collect();
    let locks: Vec<_> = locked
        .iter()
        .map(|axis| {
            format!("float limit:{axis}:physics:low = 1\nfloat limit:{axis}:physics:high = -1\n")
        })
        .collect();
    let locks = locks.concat();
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
        {place}
    }}
    def {joint} "Joint" (prepend apiSchemas = [{}])
    {{
        rel physics:body0 = </A/Arm>
        rel physics:body1 = </A/Base>
        {locks}{lines}
    }}
}}
"#,
        limits.join(", ")
    )
}

#[test]
fn a_plane_joint_in_the_other_order_has_its_coordinates_in_the_new_first_frame() {
    let place = "double3 xformOp:translate = (10, 4, 0)\n\
                 double xformOp:rotateZ = 90\n\
                 uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:rotateZ\"]";
    let source = arm(place, "PhysicsJoint", &["transZ", "rotX", "rotY"], "");
    let (text, _) = encode(decode(&source).ir());
    let joint = prim(&text, "Joint");
    // The frame on the base is turned over about x, so it sees the arm at
    // (10, -4), turned the other way.
    for line in [
        "rel physics:body0 = </A/Base>",
        "quatf physics:localRot0 = (0, 1, 0, 0)",
        "float state:transX:physics:position = 0.01\n",
        "float state:transY:physics:position = -0.004",
        "float state:rotZ:physics:position = -90",
    ] {
        assert!(joint.contains(line), "{line}: {joint}");
    }
}

#[test]
fn a_joint_about_x_in_the_other_order_keeps_its_limits_and_its_coordinate() {
    let place = "double xformOp:rotateX = -30\n\
                 uniform token[] xformOpOrder = [\"xformOp:rotateX\"]";
    let source = arm(
        place,
        "PhysicsJoint",
        &["transY", "transZ", "rotY", "rotZ"],
        "float limit:rotX:physics:low = -10\nfloat limit:rotX:physics:high = 90",
    )
    .replace(
        "[\"PhysicsLimitAPI",
        "[\"PhysicsLimitAPI:rotX\", \"PhysicsLimitAPI",
    );
    let (text, _) = encode(decode(&source).ir());
    let joint = prim(&text, "Joint");
    // Both frames turn over about y, which reverses the x axis.
    for line in [
        "rel physics:body0 = </A/Base>",
        "quatf physics:localRot0 = (0, 0, 1, 0)",
        "float limit:rotX:physics:low = -10",
        "float limit:rotX:physics:high = 90",
        "float state:rotX:physics:position = 30",
    ] {
        assert!(joint.contains(line), "{line}: {joint}");
    }
}

#[test]
fn a_coordinate_is_the_turn_that_the_limits_hold() {
    let turned = PLACED.replace("physics:lowerLimit = 90", "physics:lowerLimit = 330");
    let turned = turned.replace("physics:upperLimit = 270", "physics:upperLimit = 390");
    let turned = turned.replace("rotateZ = 200", "rotateZ = 0");
    let (text, _) = encode(decode(&turned).ir());
    let hinge = prim(&text, "Hinge");
    assert!(
        hinge.contains("float state:angular:physics:position = 360"),
        "{text}"
    );

    let place = "double xformOp:rotateZ = 160\n\
                 uniform token[] xformOpOrder = [\"xformOp:rotateZ\"]";
    let source = arm(
        place,
        "PhysicsJoint",
        &["transX", "transY", "transZ", "rotX", "rotY"],
        "float limit:rotZ:physics:low = 90\nfloat limit:rotZ:physics:high = 270",
    )
    .replace(
        "[\"PhysicsLimitAPI",
        "[\"PhysicsLimitAPI:rotZ\", \"PhysicsLimitAPI",
    );
    let (text, _) = encode(decode(&source).ir());
    // The base is at -160 degrees in the arm.
    assert!(
        prim(&text, "Joint").contains("float state:rotZ:physics:position = 200"),
        "{text}"
    );
}

#[test]
fn a_distance_joint_is_outside_the_articulation() {
    let source = FIXED_BASE.replace(
        "PhysicsRevoluteJoint \"Z_Loop\"",
        "PhysicsDistanceJoint \"Z_Loop\"",
    );
    let source = source.replace(
        "rel physics:body1 = </A/Right>\n        uniform token physics:axis = \"Z\"\n    }\n}",
        "rel physics:body1 = </A/Right>\n        float physics:maxDistance = 5\n    }\n}",
    );
    let (text, _) = encode(decode(&source).ir());
    let distance = prim(&text, "Z_Loop");
    assert!(
        distance.contains("physics:excludeFromArticulation = 1"),
        "{text}"
    );
}
