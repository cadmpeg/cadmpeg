// SPDX-License-Identifier: Apache-2.0
//! `Scope` containers that hold only physics prims do not become assembly
//! components, regardless of name or nesting, while scopes with parts or
//! empty scopes remain components.

use cadmpeg_ir::CadIr;

use super::joints;
use crate::loss::UsdLossCode;
use crate::test_support::{decode, encode};

const COUPLED: &str = include_str!("../../../tests/simulation/coupled.usda");

fn occurrence_names(ir: &CadIr) -> Vec<&str> {
    let mut names: Vec<&str> = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occurrence| occurrence.name.as_deref())
        .collect();
    names.sort_unstable();
    names
}

fn physics_prim_lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with("def ") && line.contains("\"Physics"))
        .collect()
}

#[test]
fn coupled_physics_scope_with_tendon_round_trips_without_extra_groups() {
    let initial = decode(COUPLED);
    let (p0, _) = encode(initial.ir());
    assert!(p0.contains("def MjcTendon"), "expected tendon:\n{p0}");
    assert_eq!(physics_prim_lines(&p0), ["def Scope \"Physics\""], "{p0}");

    let d0 = decode(&p0);
    let (p1, _) = encode(d0.ir());
    let d1 = decode(&p1);
    let (p2, _) = encode(d1.ir());
    let d2 = decode(&p2);

    for (label, text, decoded) in [("p1", &p1, &d1), ("p2", &p2, &d2)] {
        assert_eq!(
            physics_prim_lines(text),
            ["def Scope \"Physics\""],
            "{label}:\n{text}"
        );
        assert!(
            !text.contains("Physics_1") && !text.contains("Physics_2"),
            "{label}:\n{text}"
        );
        assert_eq!(
            occurrence_names(decoded.ir()),
            occurrence_names(initial.ir()),
            "{label}"
        );
        assert_eq!(
            decoded.ir().model.product_definitions.len(),
            initial.ir().model.product_definitions.len(),
            "{label}"
        );
        assert_eq!(
            joints(decoded.ir()).len(),
            joints(initial.ir()).len(),
            "{label}"
        );
        assert_eq!(
            decoded.ir().model.physics_scenes.len(),
            initial.ir().model.physics_scenes.len(),
            "{label}"
        );
        assert_eq!(
            decoded.ir().model.rigid_bodies.len(),
            initial.ir().model.rigid_bodies.len(),
            "{label}"
        );
        let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
        assert_eq!(validation.error_count(), 0, "{label}: {validation:#?}");
        assert_eq!(validation.warning_count(), 0, "{label}: {validation:#?}");
    }
}

#[test]
fn physics_scope_with_scene_materials_joints_and_tendon_preserves_records() {
    let source = r#"#usda 1.0
(
    metersPerUnit = 0.01
    kilogramsPerUnit = 1
    upAxis = "Z"
)
def Xform "Base" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
    def Mesh "Geom" (
        prepend apiSchemas = ["PhysicsCollisionAPI", "MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        uniform token subdivisionScheme = "none"
        rel material:binding:physics = </Physics/Steel>
    }
}
def Xform "Arm" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
}
def Xform "Slider" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
}
def Scope "Physics"
{
    def PhysicsScene "Scene"
    {
        vector3f physics:gravityDirection = (0, 0, -1)
        float physics:gravityMagnitude = 981
    }
    def Material "Steel" (
        prepend apiSchemas = ["PhysicsMaterialAPI"]
    )
    {
        float physics:density = 0.00785
        float physics:staticFriction = 0.6
    }
    def PhysicsRevoluteJoint "Hinge"
    {
        rel physics:body0 = </Base>
        rel physics:body1 = </Arm>
        uniform token physics:axis = "Z"
    }
    def PhysicsPrismaticJoint "Slide"
    {
        rel physics:body0 = </Base>
        rel physics:body1 = </Slider>
        uniform token physics:axis = "Z"
    }
    def PhysxPhysicsRackAndPinionJoint "Link"
    {
        rel physics:body0 = </Arm>
        rel physics:body1 = </Slider>
        float physics:ratio = 900
        rel physics:hinge = </Physics/Hinge>
        rel physics:prismatic = </Physics/Slide>
    }
    def MjcTendon "Link_1"
    {
        uniform token mjc:type = "fixed"
        rel mjc:path = [</Physics/Slide>, </Physics/Hinge>]
        uniform double[] mjc:path:coef = [1, -0.06366197723675814]
        uniform token mjc:limited = "true"
        uniform double mjc:range:min = -1e-6
        uniform double mjc:range:max = 1e-6
    }
}
"#;
    let d0 = decode(source);
    assert_eq!(occurrence_names(d0.ir()), ["Arm", "Base", "Geom", "Slider"]);
    assert_eq!(d0.ir().model.physics_scenes.len(), 1);
    assert_eq!(d0.ir().model.physical_materials.len(), 1);
    assert_eq!(joints(d0.ir()).len(), 3);

    let (p1, _) = encode(d0.ir());
    let d1 = decode(&p1);
    let (p2, _) = encode(d1.ir());
    let d2 = decode(&p2);

    for (label, text, decoded) in [("p1", &p1, &d1), ("p2", &p2, &d2)] {
        assert_eq!(
            physics_prim_lines(text),
            ["def Scope \"Physics\""],
            "{label}:\n{text}"
        );
        assert_eq!(
            occurrence_names(decoded.ir()),
            ["Arm", "Base", "Geom", "Slider"],
            "{label}"
        );
        assert_eq!(decoded.ir().model.physics_scenes.len(), 1, "{label}");
        assert_eq!(decoded.ir().model.physical_materials.len(), 1, "{label}");
        assert_eq!(joints(decoded.ir()).len(), 3, "{label}");
    }
}

#[test]
fn renamed_and_nested_physics_scopes_with_collision_groups_are_not_components() {
    let source = r#"#usda 1.0
def Xform "Base" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
    def Mesh "Geom" (
        prepend apiSchemas = ["PhysicsCollisionAPI", "MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        uniform token subdivisionScheme = "none"
        rel material:binding:physics = </RigPhysics/Materials/Rubber>
    }
}
def Xform "Link" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
}
def Scope "RigPhysics"
{
    def PhysicsScene "World"
    {
        vector3f physics:gravityDirection = (0, 0, -1)
    }
    def Scope "Materials"
    {
        def Material "Rubber" (
            prepend apiSchemas = ["PhysicsMaterialAPI"]
        )
        {
            float physics:staticFriction = 0.9
        }
    }
    def Scope "Joints"
    {
        def PhysicsRevoluteJoint "Hinge"
        {
            rel physics:body0 = </Base>
            rel physics:body1 = </Link>
            uniform token physics:axis = "Z"
        }
        def PhysicsD6Joint "CustomD6"
        {
            rel physics:body0 = </Base>
            rel physics:body1 = </Link>
        }
    }
    def Scope "Groups"
    {
        def PhysicsCollisionGroup "NoSelf"
        {
        }
    }
}
"#;
    let decoded = decode(source);
    assert_eq!(occurrence_names(decoded.ir()), ["Base", "Geom", "Link"]);
    assert_eq!(decoded.ir().model.physics_scenes.len(), 1);
    assert_eq!(decoded.ir().model.physical_materials.len(), 1);
    assert_eq!(joints(decoded.ir()).len(), 1);
    let skipped: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == UsdLossCode::PrimTypeNotTransferred.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!(
        skipped[0].contains("PhysicsCollisionGroup 1") && skipped[0].contains("PhysicsD6Joint 1"),
        "{skipped:?}"
    );
}

#[test]
fn scope_holding_a_part_and_a_joint_stays_a_component() {
    let with_mesh = r#"#usda 1.0
def Xform "Base" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
}
def Scope "SubAssembly"
{
    def Mesh "Plate" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        uniform token subdivisionScheme = "none"
    }
    def PhysicsRevoluteJoint "Hinge"
    {
        rel physics:body0 = </Base>
        rel physics:body1 = </SubAssembly/Plate>
    }
}
"#;
    let decoded = decode(with_mesh);
    assert_eq!(
        occurrence_names(decoded.ir()),
        ["Base", "Plate", "SubAssembly"]
    );
    assert_eq!(joints(decoded.ir()).len(), 1);

    let with_xform = r#"#usda 1.0
def Xform "Base" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI"]
)
{
}
def Scope "SubAssembly"
{
    def Xform "Arm" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
        def PhysicsRevoluteJoint "Hinge"
        {
            rel physics:body0 = </Base>
            rel physics:body1 = </SubAssembly/Arm>
        }
    }
}
"#;
    let decoded = decode(with_xform);
    assert_eq!(
        occurrence_names(decoded.ir()),
        ["Arm", "Base", "SubAssembly"]
    );
    assert_eq!(decoded.ir().model.rigid_bodies.len(), 2);
    assert_eq!(joints(decoded.ir()).len(), 1);
}

#[test]
fn empty_scope_and_external_scope_stay_components() {
    let source = r#"#usda 1.0
def Scope "Empty"
{
}
def Scope "Outer"
{
    def PhysicsScene "Scene"
    {
    }
    def Scope "NestedEmpty"
    {
    }
}
def Scope "External" (
    references = @parts/sub.usda@</Part>
)
{
    def PhysicsScene "ExternalScene"
    {
    }
}
"#;
    let decoded = decode(source);
    assert_eq!(
        occurrence_names(decoded.ir()),
        [
            "Empty",
            "External",
            "NestedEmpty",
            "Outer",
            "parts/sub.usda"
        ]
    );
    assert_eq!(decoded.ir().model.physics_scenes.len(), 2);
}
