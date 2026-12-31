// SPDX-License-Identifier: Apache-2.0
//! The settings of the Newton and `MuJoCo` solver schemas decode in IR units
//! and survive a write.

use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};

use crate::loss::UsdLossCode;
use crate::test_support::{decode, decode_with, encode, solver_value, Files};

const FLOAT_TOLERANCE: f64 = 1e-6;

fn close(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= FLOAT_TOLERANCE * expected.abs().max(1.0)
}

fn real(value: Option<SolverValue>) -> f64 {
    match value {
        Some(SolverValue::Real { value, .. }) => value.get(),
        other => panic!("not a real value: {other:?}"),
    }
}

const NEWTON_ARM: &str = r#"#usda 1.0
(
    kilogramsPerUnit = 1
    metersPerUnit = 0.01
    upAxis = "Z"
)

def Xform "Arm" (
    prepend apiSchemas = ["PhysicsArticulationRootAPI", "NewtonArticulationRootAPI"]
)
{
    bool newton:selfCollisionEnabled = 0

    def PhysicsScene "Scene" (
        prepend apiSchemas = ["NewtonSceneAPI"]
    )
    {
        uniform int newton:timeStepsPerSecond = 500
    }

    def Xform "Base" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
    }

    def Xform "Upper" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
        double3 xformOp:translate = (0, 0, 2)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def Xform "Lower" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
        double3 xformOp:translate = (0, 0, 4)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def PhysicsRevoluteJoint "Shoulder" (
        prepend apiSchemas = ["NewtonJointAPI"]
    )
    {
        rel physics:body0 = </Arm/Base>
        rel physics:body1 = </Arm/Upper>
        uniform token physics:axis = "X"
        float newton:armature = 0.01
        float newton:velocityLimit = 180
    }

    def PhysicsRevoluteJoint "Elbow" (
        prepend apiSchemas = ["NewtonJointAPI", "NewtonMimicAPI", "MjcEqualityJointAPI"]
    )
    {
        rel physics:body0 = </Arm/Upper>
        rel physics:body1 = </Arm/Lower>
        uniform token physics:axis = "X"
        float newton:damping = 2
        bool newton:mimicEnabled = 1
        rel newton:mimicJoint = </Arm/Shoulder>
        float newton:mimicCoef0 = 90
        float newton:mimicCoef1 = -0.5
        uniform double[] mjc:solref = [0.02, 1]
        uniform double[] mjc:solimp = [0.9, 0.95, 0.001, 0.5, 2]
    }
}
"#;

fn settings_of<'ir>(ir: &'ir cadmpeg_ir::CadIr, schema: &str) -> &'ir SolverSettings {
    ir.model
        .solver_settings
        .iter()
        .find(|settings| settings.schema == schema)
        .unwrap_or_else(|| panic!("no {schema} settings"))
}

#[test]
fn newton_and_mujoco_settings_decode_in_ir_units() {
    let result = decode(NEWTON_ARM);
    let ir = result.ir();
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| !loss.message.contains("solver properties")
                && !loss.message.contains("API schemas")),
        "{:#?}",
        result.report().losses
    );
    for (schema, solver) in [
        ("NewtonArticulationRootAPI", "newton"),
        ("NewtonSceneAPI", "newton"),
        ("NewtonJointAPI", "newton"),
        ("NewtonMimicAPI", "newton"),
        ("MjcEqualityJointAPI", "mujoco"),
    ] {
        assert_eq!(settings_of(ir, schema).solver, solver, "{schema}");
    }
    assert!(matches!(
        settings_of(ir, "NewtonArticulationRootAPI").target.entity,
        SolverTarget::Articulation { .. }
    ));
    assert_eq!(
        solver_value(
            ir,
            "NewtonArticulationRootAPI",
            "newton:selfCollisionEnabled"
        ),
        Some(SolverValue::Bool { value: false })
    );
    assert_eq!(
        solver_value(ir, "NewtonSceneAPI", "newton:timeStepsPerSecond"),
        Some(SolverValue::Integer { value: 500 })
    );
    assert!(close(
        real(solver_value(ir, "NewtonJointAPI", "newton:armature")),
        1.0
    ));
    assert!(close(
        real(solver_value(ir, "NewtonJointAPI", "newton:velocityLimit")),
        std::f64::consts::PI
    ));
    assert!(close(
        real(solver_value(ir, "NewtonMimicAPI", "newton:mimicCoef0")),
        std::f64::consts::FRAC_PI_2
    ));
    assert!(close(
        real(solver_value(ir, "NewtonMimicAPI", "newton:mimicCoef1")),
        -0.5
    ));
    let shoulder = crate::ids::joint_feature("/Arm/Shoulder");
    assert!(matches!(
        solver_value(ir, "NewtonMimicAPI", "newton:mimicJoint"),
        Some(SolverValue::Targets { targets })
            if matches!(targets.as_slice(), [target] if matches!(
                &target.entity,
                SolverTarget::Joint { joint } if *joint == shoulder
            ))
    ));
    let Some(SolverValue::Reals { values, dimension }) =
        solver_value(ir, "MjcEqualityJointAPI", "mjc:solref")
    else {
        panic!("no solref");
    };
    assert_eq!(
        dimension,
        cadmpeg_ir::design::units::Quantity::of(0, 0, 0, 0)
    );
    assert_eq!(
        values.iter().map(|value| value.get()).collect::<Vec<_>>(),
        [0.02, 1.0]
    );
}

#[test]
fn newton_and_mujoco_settings_survive_a_write() {
    let first = decode(NEWTON_ARM);
    let (text, report) = encode(first.ir());
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("solver properties")),
        "{:#?}",
        report.losses
    );
    let elbow = text
        .lines()
        .skip_while(|line| !line.contains("PhysicsRevoluteJoint \"Elbow\""))
        .find(|line| line.contains("prepend apiSchemas"))
        .unwrap_or_else(|| panic!("no elbow schemas\n{text}"));
    for schema in ["NewtonJointAPI", "NewtonMimicAPI", "MjcEqualityJointAPI"] {
        assert!(elbow.contains(&format!("\"{schema}\"")), "{elbow}");
    }
    for line in [
        "\"PhysicsArticulationRootAPI\", \"NewtonArticulationRootAPI\"",
        "\"NewtonSceneAPI\"",
        "bool newton:selfCollisionEnabled = 0",
        "uniform int newton:timeStepsPerSecond = 500",
        "float newton:mimicCoef0 = 90",
        "float newton:mimicCoef1 = -0.5",
        "float newton:velocityLimit = 180",
        "uniform double[] mjc:solref = [0.02, 1]",
        "uniform double[] mjc:solimp = [0.9, 0.95, 0.001, 0.5, 2]",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    let mimic = text
        .lines()
        .find(|line| line.contains("rel newton:mimicJoint"))
        .unwrap_or_else(|| panic!("no mimic relationship\n{text}"));
    assert!(mimic.trim_end().ends_with("Shoulder>]"), "{mimic}");
    let second = decode(&text);
    let (before, after) = (&first.ir().model, &second.ir().model);
    assert_eq!(before.solver_settings.len(), after.solver_settings.len());
    for settings in &before.solver_settings {
        let again = after
            .solver_settings
            .iter()
            .find(|candidate| {
                candidate.schema == settings.schema
                    && candidate.values.keys().eq(settings.values.keys())
            })
            .unwrap_or_else(|| panic!("{} was not written\n{text}", settings.schema));
        assert_eq!(again.solver, settings.solver);
        for (name, value) in &settings.values {
            match (value, again.values.get(name)) {
                (
                    SolverValue::Real {
                        value: left,
                        dimension,
                    },
                    Some(SolverValue::Real {
                        value: right,
                        dimension: other,
                    }),
                ) => {
                    assert_eq!(dimension, other, "{name}");
                    assert!(close(right.get(), left.get()), "{name}: {left:?} {right:?}");
                }
                (SolverValue::Targets { .. }, Some(SolverValue::Targets { .. })) => {}
                (left, right) => assert_eq!(Some(left), right, "{name}"),
            }
        }
    }
}

const BUILT_INS: &str = r#"#usda 1.0
(
    kilogramsPerUnit = 1
    metersPerUnit = 0.01
)

def Xform "Arm" (
    prepend apiSchemas = ["NewtonArticulationRootAPI"]
)
{
    bool newton:selfCollisionEnabled = 0

    def Xform "Base" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
    }

    def Xform "Upper" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
    }

    def Xform "Lower" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
    }

    def PhysicsRevoluteJoint "Shoulder" (
        prepend apiSchemas = ["MjcJointAPI"]
    )
    {
        rel physics:body0 = </Arm/Base>
        rel physics:body1 = </Arm/Upper>
        uniform double mjc:armature = 0.5
        float newton:damping = 2
    }

    def PhysicsRevoluteJoint "Elbow" (
        prepend apiSchemas = ["MjcEqualityJointAPI"]
    )
    {
        rel physics:body0 = </Arm/Upper>
        rel physics:body1 = </Arm/Lower>
        rel newton:mimicJoint = </Arm/Shoulder>
        float newton:mimicCoef0 = 0
        float newton:mimicCoef1 = 2
        uniform double[] mjc:solref = [0.02, 1]
    }
}
"#;

#[test]
fn a_newton_articulation_root_is_an_articulation() {
    let result = decode(BUILT_INS);
    let ir = result.ir();
    assert_eq!(ir.model.articulations.len(), 1, "{:#?}", ir.model);
    assert!(matches!(
        settings_of(ir, "NewtonArticulationRootAPI").target.entity,
        SolverTarget::Articulation { .. }
    ));
    assert_eq!(
        solver_value(
            ir,
            "NewtonArticulationRootAPI",
            "newton:selfCollisionEnabled"
        ),
        Some(SolverValue::Bool { value: false })
    );
}

#[test]
fn the_newton_properties_of_mujoco_joint_schemas_are_read() {
    let result = decode(BUILT_INS);
    let ir = result.ir();
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| !loss.message.contains("solver properties")
                && !loss.message.contains("API schemas")),
        "{:#?}",
        result.report().losses
    );
    assert!(close(
        real(solver_value(ir, "MjcJointAPI", "mjc:armature")),
        50.0
    ));
    assert_eq!(settings_of(ir, "NewtonJointAPI").solver, "newton");
    assert!(solver_value(ir, "NewtonJointAPI", "newton:damping").is_some());
    let shoulder = crate::ids::joint_feature("/Arm/Shoulder");
    assert!(matches!(
        solver_value(ir, "NewtonMimicAPI", "newton:mimicJoint"),
        Some(SolverValue::Targets { targets })
            if matches!(targets.as_slice(), [target] if matches!(
                &target.entity,
                SolverTarget::Joint { joint } if *joint == shoulder
            ))
    ));
    assert!(close(
        real(solver_value(ir, "NewtonMimicAPI", "newton:mimicCoef1")),
        2.0
    ));
}

#[test]
fn unmapped_solver_relationship_target_in_referenced_layer_is_reported() {
    let referenced = r#"#usda 1.0
def Xform "Sub"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsRevoluteJoint "J" (
        prepend apiSchemas = ["NewtonMimicAPI", "PhysxMimicJointAPI:rotZ"]
    )
    {
        rel physics:body0 = </Sub/A>
        rel physics:body1 = </Sub/B>
        rel newton:mimicJoint = </Other/Leader>
        rel physxMimicJoint:rotZ:referenceJoint = </Other/Leader>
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
    let files = Files(vec![("sub.usda", referenced.as_bytes())]);
    let decoded = decode_with(root, &files);
    let losses = &decoded.report().losses;
    for name in ["newton:mimicJoint", "physxMimicJoint:rotZ:referenceJoint"] {
        assert!(
            losses.iter().any(|loss| {
                loss.code == UsdLossCode::SolverPropertyNotTransferred.kind()
                    && loss.message.contains(name)
            }),
            "missing loss for {name}: {losses:#?}"
        );
    }
}

#[test]
fn partially_unmapped_mimic_relationship_and_unmapped_coef_are_reported() {
    let referenced = r#"#usda 1.0
def Xform "Sub"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsRevoluteJoint "Leader"
    {
        rel physics:body0 = </Sub/A>
        rel physics:body1 = </Sub/B>
    }
    def PhysicsRevoluteJoint "Partial" (
        prepend apiSchemas = ["NewtonMimicAPI", "PhysxMimicJointAPI:rotZ"]
    )
    {
        rel physics:body0 = </Sub/A>
        rel physics:body1 = </Sub/B>
        rel newton:mimicJoint = [</Sub/Leader>, </Other/Leader>]
        rel physxMimicJoint:rotZ:referenceJoint = [</Sub/Leader>, </Other/Leader>]
        float newton:mimicCoef1 = 3
    }
    def PhysicsPrismaticJoint "OnlyUnmapped" (
        prepend apiSchemas = ["NewtonMimicAPI"]
    )
    {
        rel physics:body0 = </Sub/A>
        rel physics:body1 = </Sub/B>
        rel newton:mimicJoint = </Other/Leader>
        float newton:mimicCoef1 = 2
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
    let files = Files(vec![("sub.usda", referenced.as_bytes())]);
    let decoded = decode_with(root, &files);
    let losses = &decoded.report().losses;
    for name in [
        "newton:mimicJoint",
        "physxMimicJoint:rotZ:referenceJoint",
        "newton:mimicCoef1",
    ] {
        assert!(
            losses.iter().any(|loss| {
                loss.code == UsdLossCode::SolverPropertyNotTransferred.kind()
                    && loss.message.contains(name)
            }),
            "missing loss for {name}: {losses:#?}"
        );
    }
    assert!(
        solver_value(decoded.ir(), "NewtonMimicAPI", "newton:mimicCoef1").is_none(),
        "newton:mimicCoef1 should not assume follower unit when its leader did not map"
    );
}

#[test]
fn unknown_solver_and_binding_tokens_are_reported() {
    let source = r#"#usda 1.0
def Xform "A" (
    prepend apiSchemas = ["PhysicsRigidBodyAPI", "PhysxForceAPI"]
)
{
    vector3f physxForce:force = (1, 2, 3)
    uniform token physxForce:mode = "impulse"
    rel material:binding = </Red> (bindMaterialAs = "strong")
}
def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
def PhysicsRevoluteJoint "J" (
    prepend apiSchemas = ["PhysxMimicJointAPI:rotZ"]
)
{
    rel physics:body0 = </A>
    rel physics:body1 = </B>
    float physxMimicJoint:rotZ:gearing = 0.5
    uniform token physxMimicJoint:rotZ:referenceJointAxis = "bogus"
}
def Material "Red"
{
    token outputs:surface.connect = </Red/S.outputs:surface>
    def Shader "S"
    {
        uniform token info:id = "UsdPreviewSurface"
        color3f inputs:diffuseColor = (1, 0, 0)
        token outputs:surface
    }
}
"#;
    let decoded = decode(source);
    let losses = &decoded.report().losses;
    for name in ["physxForce:mode", "physxMimicJoint:rotZ:referenceJointAxis"] {
        assert!(
            losses.iter().any(|loss| {
                loss.code == UsdLossCode::SolverPropertyNotTransferred.kind()
                    && loss.message.contains(name)
            }),
            "missing solver token loss for {name}: {losses:#?}"
        );
    }
    assert!(
        losses.iter().any(|loss| {
            loss.code == UsdLossCode::MaterialNotTransferred.kind()
                && loss.message.contains("bindMaterialAs")
        }),
        "missing binding token loss for bindMaterialAs: {losses:#?}"
    );
    assert!(solver_value(decoded.ir(), "PhysxForceAPI", "physxForce:force").is_some());
    assert!(solver_value(
        decoded.ir(),
        "PhysxMimicJointAPI:rotZ",
        "physxMimicJoint:rotZ:gearing"
    )
    .is_some());
}
