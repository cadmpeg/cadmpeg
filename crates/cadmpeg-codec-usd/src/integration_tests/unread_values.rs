// SPDX-License-Identifier: Apache-2.0
//! Values that the decoder does not read, or reads by assumption, are named
//! in a loss.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::physics::solver::{SolverTarget, SolverValue};
use cadmpeg_ir::physics::ColliderShape;

use crate::test_support::{decode, decode_with, encode, solver_value, Files};

#[track_caller]
fn assert_named(result: &DecodeResult, code: &str, name: &str, expected: bool) {
    let losses = &result.report().losses;
    let found = losses
        .iter()
        .any(|loss| loss.code.to_string().ends_with(code) && loss.message.contains(name));
    assert_eq!(found, expected, "{code} {name}: {losses:#?}");
}

const JOINT_PROPERTY: &str = "physics.joint-property-not-transferred";
const MATERIAL: &str = "appearance.material-not-transferred";
const PHYSICS_PROPERTY: &str = "physics.property-not-transferred";

fn rig(joint: &str) -> String {
    format!(
        "#usda 1.0\n(\n    metersPerUnit = 0.01\n)\ndef Xform \"A\"\n{{\n}}\ndef Xform \"B\"\n{{\n}}\ndef Xform \"C\"\n{{\n}}\n{joint}"
    )
}

fn joint_of(kind: &str, schemas: &str, body: &str) -> String {
    rig(&format!(
        "def {kind} \"J\" (\n    prepend apiSchemas = [{schemas}]\n)\n{{\n    rel physics:body0 = </A>\n    rel physics:body1 = </B>\n{body}\n}}\n"
    ))
}

fn joint_count(result: &DecodeResult) -> usize {
    result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)))
        .count()
}

#[test]
fn a_drive_value_that_does_not_transfer_is_named() {
    for (field, value, named) in [
        ("stiffness", "-5", true),
        ("damping", "nan", true),
        ("targetPosition", "nan", true),
        ("targetVelocity", "inf", true),
        ("stiffness", "5", false),
        ("type", "\"velocity\"", true),
        ("type", "\"force\"", false),
    ] {
        let name = format!("drive:angular:physics:{field}");
        let declared = if field == "type" {
            "uniform token"
        } else {
            "float"
        };
        let result = decode(&joint_of(
            "PhysicsRevoluteJoint",
            "\"PhysicsDriveAPI:angular\"",
            &format!("    {declared} {name} = {value}"),
        ));
        assert_eq!(joint_count(&result), 1);
        assert_named(&result, JOINT_PROPERTY, &name, named);
    }
}

#[test]
fn a_joint_limit_that_is_no_number_is_named_and_an_infinite_one_is_no_limit() {
    for (kind, name) in [
        ("PhysicsRevoluteJoint", "physics:lowerLimit"),
        ("PhysicsPrismaticJoint", "physics:upperLimit"),
        ("PhysicsDistanceJoint", "physics:minDistance"),
        ("PhysicsDistanceJoint", "physics:maxDistance"),
    ] {
        for (value, named) in [("nan", true), ("inf", false)] {
            let result = decode(&joint_of(kind, "", &format!("    float {name} = {value}")));
            assert_eq!(joint_count(&result), 1);
            assert_named(&result, JOINT_PROPERTY, name, named);
        }
    }
}

#[test]
fn only_limits_that_bound_can_be_reversed() {
    for (lower, reversed) in [("10", true), ("inf", false), ("-10", false)] {
        let limits =
            format!("    float physics:lowerLimit = {lower}\n    float physics:upperLimit = 5");
        let result = decode(&joint_of("PhysicsRevoluteJoint", "", &limits));
        assert_named(&result, JOINT_PROPERTY, "(reversed)", reversed);
    }
}

#[test]
fn an_axis_token_that_is_not_read_is_named() {
    for (token, named) in [("z", true), ("-Z", true), ("Z", false)] {
        let result = decode(&joint_of(
            "PhysicsRevoluteJoint",
            "",
            &format!("    uniform token physics:axis = \"{token}\""),
        ));
        assert_named(&result, JOINT_PROPERTY, "physics:axis", named);
    }
}

#[test]
fn a_joint_side_that_names_no_one_body_gives_the_joint_up() {
    let joint = |target: &str| {
        rig(&format!(
            "def PhysicsFixedJoint \"J\"\n{{\n    rel physics:body0 = {target}\n    rel physics:body1 = </A>\n}}\n"
        ))
    };
    let given_up = |result: &DecodeResult| {
        result.report().losses.iter().any(|loss| {
            cadmpeg_ir::unknown::part::gives_up(&loss.code) && loss.message.contains('J')
        })
    };
    for (target, kept) in [("</B>", true), ("None", true), ("[</B>, </C>]", false)] {
        let result = decode(&joint(target));
        assert_eq!(joint_count(&result), usize::from(kept), "{target}");
        assert_eq!(given_up(&result), !kept, "{target}");
    }

    let part = "#usda 1.0\n(\n    defaultPrim = \"P\"\n)\ndef Xform \"P\"\n{\n    def Xform \"A\"\n    {\n    }\n    def PhysicsFixedJoint \"J\"\n    {\n        rel physics:body0 = </Other/B>\n        rel physics:body1 = </P/A>\n    }\n}\ndef Xform \"Other\"\n{\n    def Xform \"B\"\n    {\n    }\n}\n";
    let root = "#usda 1.0\ndef Xform \"R\" (\n    references = @./part.usda@\n)\n{\n}\n";
    let result = decode_with(root, &Files(vec![("part.usda", part.as_bytes())]));
    assert_eq!(joint_count(&result), 0);
    assert!(given_up(&result), "{:#?}", result.report().losses);
}

const PLATE: &str = "        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n";

#[test]
fn a_physics_material_binding_that_does_not_resolve_is_named() {
    for (target, schemas, named) in [
        ("/Looks/Missing", "\"PhysicsCollisionAPI\"", true),
        ("/Looks/Plain", "\"PhysicsCollisionAPI\"", true),
        ("/Looks/Rubber", "\"PhysicsCollisionAPI\"", false),
        ("/Looks/Rubber", "\"PhysicsRigidBodyAPI\"", true),
        (
            "/Looks/Rubber>, </Looks/Plain",
            "\"PhysicsCollisionAPI\"",
            true,
        ),
    ] {
        let result = decode(&format!(
            "#usda 1.0\ndef Scope \"Looks\"\n{{\n    def Material \"Plain\"\n    {{\n    }}\n    def Material \"Rubber\" (\n        prepend apiSchemas = [\"PhysicsMaterialAPI\"]\n    )\n    {{\n    }}\n}}\ndef Mesh \"M\" (\n    prepend apiSchemas = [{schemas}]\n)\n{{\n{PLATE}    rel material:binding:physics = [<{target}>]\n}}\n"
        ));
        assert_named(&result, MATERIAL, "material:binding:physics", named);
        let bound = |collider: &cadmpeg_ir::physics::Collider| collider.material.is_some();
        assert_eq!(result.ir().model.colliders.iter().any(bound), !named);
    }
}

#[test]
fn an_approximation_has_effect_only_with_its_schema() {
    for (schemas, hull) in [
        ("\"PhysicsCollisionAPI\"", false),
        ("\"PhysicsCollisionAPI\", \"PhysicsMeshCollisionAPI\"", true),
    ] {
        let result = decode(&format!(
            "#usda 1.0\ndef Mesh \"M\" (\n    prepend apiSchemas = [{schemas}]\n)\n{{\n{PLATE}    uniform token physics:approximation = \"convexHull\"\n}}\n"
        ));
        let [collider] = result.ir().model.colliders.as_slice() else {
            panic!("one collider");
        };
        let expected = if hull {
            ColliderShape::ConvexHull
        } else {
            ColliderShape::Exact
        };
        assert_eq!(collider.shape, expected);
        assert_named(&result, PHYSICS_PROPERTY, "physics:approximation", !hull);
    }
}

/// `follower = coef0 + coef1 · leader`, so the coefficient has the unit of
/// the follower over that of its leader.
#[test]
fn a_mimic_coefficient_between_a_slide_and_a_turn_has_their_units() {
    let degrees = std::f64::consts::PI / 180.0;
    let millimetres = 10.0;
    for (follower, leader, factor) in [
        (
            "PhysicsPrismaticJoint",
            "PhysicsRevoluteJoint",
            millimetres / degrees,
        ),
        (
            "PhysicsRevoluteJoint",
            "PhysicsPrismaticJoint",
            degrees / millimetres,
        ),
        ("PhysicsRevoluteJoint", "PhysicsRevoluteJoint", 1.0),
        ("PhysicsPrismaticJoint", "PhysicsPrismaticJoint", 1.0),
    ] {
        let source = rig(&format!(
            "def {leader} \"L\"\n{{\n    rel physics:body0 = </A>\n    rel physics:body1 = </B>\n}}\ndef {follower} \"F\" (\n    prepend apiSchemas = [\"NewtonMimicAPI\"]\n)\n{{\n    rel physics:body0 = </B>\n    rel physics:body1 = </C>\n    rel newton:mimicJoint = </L>\n    float newton:mimicCoef1 = 2\n}}\n"
        ));
        let first = decode(&source);
        let second = decode(&encode(first.ir()).0);
        for result in [&first, &second] {
            let Some(SolverValue::Real { value, .. }) =
                solver_value(result.ir(), "NewtonMimicAPI", "newton:mimicCoef1")
            else {
                panic!("no coefficient");
            };
            assert!(
                (value.get() - 2.0 * factor).abs() <= 1e-6 * factor,
                "{follower} {leader}: {value:?} {factor}"
            );
        }
        assert!(matches!(
            solver_value(second.ir(), "NewtonMimicAPI", "newton:mimicJoint"),
            Some(SolverValue::Targets { targets })
                if matches!(targets[0].entity, SolverTarget::Joint { .. })
        ));
    }
}

fn textured(image: &str, output: &str, input: &str) -> String {
    format!(
        "#usda 1.0\ndef Mesh \"M\" (\n    prepend apiSchemas = [\"MaterialBindingAPI\"]\n)\n{{\n{PLATE}    rel material:binding = </Looks/W>\n}}\ndef Scope \"Looks\"\n{{\n    def Material \"W\"\n    {{\n        token outputs:surface.connect = </Looks/W/S.outputs:surface>\n        def Shader \"S\"\n        {{\n            uniform token info:id = \"UsdPreviewSurface\"\n            {input}.connect = </Looks/W/T.{output}>\n            token outputs:surface\n        }}\n        def Shader \"T\"\n        {{\n            uniform token info:id = \"UsdUVTexture\"\n            asset inputs:file = @./wood.png@\n            {image}\n            float3 outputs:rgb\n            float outputs:g\n        }}\n    }}\n}}\n"
    )
}

#[test]
fn a_texture_value_that_the_model_does_not_state_is_named() {
    const COLOR: (&str, &str) = ("outputs:rgb", "color3f inputs:diffuseColor");
    const SCALAR: (&str, &str) = ("outputs:g", "float inputs:roughness");
    const WHOLE: (&str, &str) = ("outputs:rgb", "float inputs:roughness");
    const NORMAL: (&str, &str) = ("outputs:rgb", "normal3f inputs:normal");
    for (image, (output, input), named) in [
        ("token inputs:wrapS = \"repeat\"", COLOR, None),
        ("token inputs:wrapT = \"clamp\"", COLOR, None),
        ("token inputs:wrapS = \"mirror\"", COLOR, Some("mirror")),
        ("token inputs:wrapT = \"black\"", COLOR, Some("black")),
        (
            "float4 inputs:scale = (0.5, 0.5, 0.5, 1)",
            COLOR,
            Some("inputs:scale"),
        ),
        (
            "float4 inputs:bias = (0, 0.25, 0, 0)",
            SCALAR,
            Some("inputs:bias"),
        ),
        ("float4 inputs:bias = (0.25, 0, 0, 0)", SCALAR, None),
        ("float4 inputs:scale = (1, 1, 1, 0.5)", COLOR, None),
        ("float4 inputs:scale = (1, 0.5, 1, 1)", WHOLE, None),
        (
            "float4 inputs:scale = (0.5, 1, 1, 1)",
            WHOLE,
            Some("inputs:scale"),
        ),
        (
            "float4 inputs:scale = (2, 2, 2, 1)\n            float4 inputs:bias = (-1, -1, -1, 0)",
            NORMAL,
            None,
        ),
        (
            "float4 inputs:scale = (2, -2, 2, 1)\n            float4 inputs:bias = (-1, 1, -1, 0)",
            NORMAL,
            Some("inputs:scale"),
        ),
    ] {
        let result = decode_with(
            &textured(image, output, input),
            &Files(vec![("wood.png", b"wood")]),
        );
        assert_eq!(result.ir().model.appearances[0].textures.len(), 1);
        assert_named(
            &result,
            "appearance.texture-value-approximated",
            named.unwrap_or(""),
            named.is_some(),
        );
    }
}

/// CADIR §3.3: every part that ends before the point where reading fails is
/// read.
#[test]
fn prims_that_end_before_a_syntax_error_are_read() {
    let mesh = |name: &str| format!("def Mesh \"{name}\"\n{{\n{PLATE}}}\n");
    let complete = [mesh("First"), mesh("Second")].concat();
    let unclosed = format!("def Mesh \"Third\"\n{{\n{PLATE}");
    let broken = "def Mesh \"Third\"\n{\n    int[] faceVertexCounts = [3 4]\n}\n";
    for tail in [unclosed.as_str(), broken, "def Mesh \"Third"] {
        for text in [
            format!("#usda 1.0\n{complete}{tail}"),
            format!("#usda 1.0\ndef Xform \"World\"\n{{\n{complete}{tail}"),
        ] {
            let result = decode(&text);
            assert_eq!(result.ir().model.tessellations.len(), 2, "{text}");
            let given_up = result
                .report()
                .losses
                .iter()
                .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
                .count();
            assert_eq!(given_up, 1, "{:#?}", result.report().losses);
        }
    }
}
