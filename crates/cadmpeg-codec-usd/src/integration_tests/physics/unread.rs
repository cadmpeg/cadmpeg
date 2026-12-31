// SPDX-License-Identifier: Apache-2.0
//! Overflowing physics values and partially unmapped physics relationships.

use crate::test_support::decode;

#[test]
fn finite_physics_values_that_overflow_after_scaling_are_reported() {
    let rack = r#"#usda 1.0
(
    metersPerUnit = 1e-6
)
def Xform "A"
{
}
def Xform "B"
{
}
def Xform "C"
{
}
def PhysicsRevoluteJoint "H"
{
    rel physics:body0 = </A>
    rel physics:body1 = </B>
}
def PhysicsPrismaticJoint "P"
{
    rel physics:body0 = </B>
    rel physics:body1 = </C>
}
def PhysxPhysicsRackAndPinionJoint "R"
{
    rel physics:body0 = </A>
    rel physics:body1 = </C>
    rel physics:hinge = </H>
    rel physics:prismatic = </P>
    double physics:ratio = 1e308
}
"#;
    let decoded = decode(rack);
    let losses = &decoded.report().losses;
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::UsdLossCode::JointPropertyNotTransferred.kind()
                && loss.message.contains("physics:ratio")
        }),
        "missing physics:ratio overflow loss: {losses:#?}"
    );

    let body = r#"#usda 1.0
(
    metersPerUnit = 1
    kilogramsPerUnit = 1e12
)
def PhysicsScene "S"
{
    double physics:gravityMagnitude = 1e306
}
def Material "M" (
    prepend apiSchemas = ["PhysicsMaterialAPI"]
)
{
    double physics:density = 1e308
}
def Xform "A" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI", "PhysicsMassAPI", "PhysicsCollisionAPI"]
)
{
    double3 physics:velocity = (1e306, 0, 0)
    double physics:mass = 1e306
    double physics:density = 1e308
    double3 physics:centerOfMass = (1e306, 0, 0)
    double3 physics:diagonalInertia = (1e306, 1, 1)
    double4 physics:principalAxes = (1e200, 0, 0, 0)
    rel material:binding:physics = </M>
}
def Xform "B" (
    prepend apiSchemas = ["PhysicsMassAPI"]
)
{
    quatf physics:principalAxes = (1, 0, 0, 0)
}
def PhysicsFixedJoint "BreakJoint"
{
    rel physics:body0 = </A>
    rel physics:body1 = </B>
    double physics:breakForce = 1e303
    double physics:breakTorque = 1e300
}
def Xform "Host"
{
    def Cube "BigCube" (
        prepend apiSchemas = ["PhysicsCollisionAPI"]
    )
    {
        uniform token purpose = "guide"
        double size = 1e306
    }
    def Sphere "BigSphere" (
        prepend apiSchemas = ["PhysicsCollisionAPI"]
    )
    {
        uniform token purpose = "guide"
        double radius = 1e306
    }
    def Capsule "BigCapsule" (
        prepend apiSchemas = ["PhysicsCollisionAPI"]
    )
    {
        uniform token purpose = "guide"
        double radius = 1
        double height = 1e306
    }
}
"#;
    let decoded = decode(body);
    let losses = &decoded.report().losses;
    for name in [
        "physics:gravityMagnitude",
        "physics:velocity",
        "physics:mass",
        "physics:density",
        "physics:centerOfMass",
        "physics:diagonalInertia",
        "/M.physics:density",
        "/A.physics:principalAxes",
        "/B.physics:principalAxes",
        "/Host/BigCube.size",
        "/Host/BigSphere.radius",
        "/Host/BigCapsule.height",
    ] {
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::UsdLossCode::PhysicsPropertyNotTransferred.kind()
                    && loss.message.contains(name)
            }),
            "missing overflow loss for {name}: {losses:#?}"
        );
    }
    for name in ["physics:breakForce", "physics:breakTorque"] {
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::UsdLossCode::JointPropertyNotTransferred.kind()
                    && loss.message.contains(name)
            }),
            "missing joint overflow loss for {name}: {losses:#?}"
        );
    }
}

#[test]
fn partially_unmapped_physics_material_binding_is_reported() {
    let referenced = r#"#usda 1.0
def Xform "Sub"
{
    def Material "Mat" (prepend apiSchemas = ["PhysicsMaterialAPI"]) {}
    def Xform "Col" (prepend apiSchemas = ["PhysicsCollisionAPI"])
    {
        rel material:binding:physics = [</Sub/Mat>, </Other/Mat>]
    }
}
"#;
    let root = r#"#usda 1.0
def Xform "Placed" (
    references = @./sub.usda@</Sub>
)
{
}
"#;
    let files = crate::test_support::Files(vec![("sub.usda", referenced.as_bytes())]);
    let decoded = crate::test_support::decode_with(root, &files);
    let losses = &decoded.report().losses;
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::UsdLossCode::MaterialNotTransferred.kind()
                && loss.message.contains("material:binding:physics")
                && loss.message.contains("/Other/Mat")
        }),
        "expected unmapped material:binding:physics loss: {losses:#?}"
    );
}

#[test]
fn colliders_take_no_material_from_a_binding_with_an_unmapped_target() {
    let referenced = r#"#usda 1.0
def Xform "Sub"
{
    def Material "Mat" (prepend apiSchemas = ["PhysicsMaterialAPI"])
    {
        float physics:staticFriction = 0.5
    }
    def Cube "Bound" (prepend apiSchemas = ["PhysicsCollisionAPI"])
    {
        rel material:binding = </Sub/Mat>
    }
    def Cube "PhysicsUnmapped" (prepend apiSchemas = ["PhysicsCollisionAPI"])
    {
        rel material:binding:physics = </Other/Mat>
        rel material:binding = </Sub/Mat>
    }
    def Cube "PartlyUnmapped" (prepend apiSchemas = ["PhysicsCollisionAPI"])
    {
        rel material:binding = [</Sub/Mat>, </Other/Mat>]
    }
}
"#;
    let root = r#"#usda 1.0
def Xform "Placed" (
    references = @./sub.usda@</Sub>
)
{
}
"#;
    let files = crate::test_support::Files(vec![("sub.usda", referenced.as_bytes())]);
    let decoded = crate::test_support::decode_with(root, &files);
    let bound: std::collections::BTreeMap<_, _> = decoded
        .ir()
        .model
        .colliders
        .iter()
        .map(|collider| {
            let name = ["Bound", "PhysicsUnmapped", "PartlyUnmapped"]
                .into_iter()
                .find(|name| collider.id.as_str().ends_with(name));
            (name, collider.material.is_some())
        })
        .collect();
    assert_eq!(
        bound,
        [
            (Some("Bound"), true),
            (Some("PhysicsUnmapped"), false),
            (Some("PartlyUnmapped"), false),
        ]
        .into()
    );
}

#[test]
fn partially_unmapped_body_and_coupling_relationships_are_rejected_as_unreadable() {
    let referenced = r#"#usda 1.0
def Xform "Sub"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsRevoluteJoint "H1"
    {
        rel physics:body0 = </Sub/A>
        rel physics:body1 = </Sub/B>
    }
    def PhysicsFixedJoint "Split"
    {
        rel physics:body0 = [</Sub/A>, </Other/B>]
        rel physics:body1 = </Sub/B>
    }
    def PhysxPhysicsGearJoint "Gear"
    {
        rel physics:body0 = </Sub/A>
        rel physics:body1 = </Sub/B>
        rel physics:hinge0 = </Sub/H1>
        rel physics:hinge1 = </Other/H2>
        float physics:gearRatio = 2
    }
}
"#;
    let root = r#"#usda 1.0
def Xform "Placed" (
    references = @./sub.usda@</Sub>
)
{
}
"#;
    let files = crate::test_support::Files(vec![("sub.usda", referenced.as_bytes())]);
    let decoded = crate::test_support::decode_with(root, &files);
    let split_id = crate::ids::joint("/Placed/Split");
    let split_feature = crate::ids::joint_feature("/Placed/Split");
    let gear_id = crate::ids::joint("/Placed/Gear");
    assert!(
        decoded
            .ir()
            .design
            .features
            .iter()
            .all(|feature| feature.id != split_feature),
        "Split joint should be rejected"
    );
    let losses = &decoded.report().losses;
    assert!(
        losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
                && loss.message.contains(split_id.as_str())
        }),
        "Split should be Unreadable: {losses:#?}"
    );
    assert!(
        losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
                && loss.message.contains(gear_id.as_str())
        }),
        "Gear should be Unreadable: {losses:#?}"
    );
}

#[test]
fn negative_friction_and_restitution_of_a_material_are_reported() {
    let decoded = decode(
        r#"#usda 1.0
def Material "M" (
    prepend apiSchemas = ["PhysicsMaterialAPI"]
)
{
    float physics:staticFriction = -1
    float physics:dynamicFriction = -1
    float physics:restitution = -1
}
"#,
    );
    let materials = &decoded.ir().model.physical_materials;
    assert_eq!(materials.len(), 1);
    assert_eq!(materials[0].static_friction, None);
    assert_eq!(materials[0].dynamic_friction, None);
    assert_eq!(materials[0].restitution, None);
    let dropped = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::UsdLossCode::PhysicsPropertyNotTransferred.kind())
        .map(|loss| loss.message.as_str())
        .collect::<String>();
    for name in ["staticFriction", "dynamicFriction", "restitution"] {
        assert!(dropped.contains(&format!("/M.physics:{name}")), "{dropped}");
    }
}
