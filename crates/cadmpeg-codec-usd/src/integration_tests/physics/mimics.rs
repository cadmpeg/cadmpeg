// SPDX-License-Identifier: Apache-2.0
//! `NewtonMimicAPI`, `PhysxMimicJointAPI`, and narrow-range fixed `MjcTendon`
//! couplings decode to `Coupling::Linear`, deduplicate agreeing statements,
//! report conflicts, and round-trip without duplicating statements.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Coupling, DriveAxis, JointKind};
use cadmpeg_ir::queries::followers::followers;
use cadmpeg_ir::CadIr;

use super::{close, decode_at, depth_losses};
use crate::loss::UsdLossCode;
use crate::test_support::{decode, encode};

const COUPLED: &str = include_str!("../../../tests/simulation/coupled.usda");
const SIM_MIMIC: &str = include_str!("../../../tests/simulation/mimic.usda");

fn linear_couplings(ir: &CadIr) -> Vec<(&Feature, [DriveAxis; 2], f64, f64)> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| {
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                return None;
            };
            let JointKind::Coupling {
                coupling:
                    Coupling::Linear {
                        axes,
                        ratio,
                        offset,
                    },
                ..
            } = &joint.kind
            else {
                return None;
            };
            Some((feature, *axes, ratio.get(), offset.get()))
        })
        .collect()
}

fn coupling_count(ir: &CadIr) -> usize {
    ir.design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Joint(joint)
                    if matches!(joint.kind, JointKind::Coupling { .. })
            )
        })
        .count()
}

fn assert_valid(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    assert_eq!(report.error_count(), 0, "{:#?}", report.findings);
    assert_eq!(report.warning_count(), 0, "{:#?}", report.findings);
}

fn issue_mimic_stage(follower_header: &str, follower_body: &str) -> String {
    format!(
        r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{{
    def Cube "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI", "PhysicsCollisionAPI"])
    {{
        double size = 0.1
    }}
    def Cube "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI", "PhysicsCollisionAPI"])
    {{
        double size = 0.1
        double3 xformOp:translate = (0.5, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }}
    def PhysicsRevoluteJoint "J1"
    {{
        rel physics:body1 = </W/A>
        uniform token physics:axis = "Z"
    }}
    def PhysicsRevoluteJoint "J2" {follower_header}
    {{
        rel physics:body1 = </W/B>
        point3f physics:localPos0 = (0.5, 0, 0)
        uniform token physics:axis = "Z"
{follower_body}
    }}
}}
"#
    )
}

#[test]
fn newton_mimic_reads_rate_offset_and_suppressed_state() {
    let source = issue_mimic_stage(
        "(prepend apiSchemas = [\"NewtonMimicAPI\"])",
        "        rel newton:mimicJoint = </W/J1>\n        float newton:mimicCoef1 = 2",
    );
    let result = decode(&source);
    let ir = result.ir();
    assert_valid(ir);
    let linear = linear_couplings(ir);
    assert_eq!(linear.len(), 1);
    let (feature, axes, ratio, offset) = linear[0];
    assert!(axes[0].is_rotation() && axes[1].is_rotation());
    assert!(close(ratio, 2.0), "{ratio}");
    assert!(close(offset, 0.0), "{offset}");
    assert_eq!(feature.suppressed, Some(Dimension::Literal(false)));
    let found = followers(ir, |_| true);
    assert_eq!(found.len(), 1);
    assert!(close(found[0].rate, 2.0), "{found:?}");
    assert!(close(found[0].offset, 0.0), "{found:?}");

    let (written, report) = encode(ir);
    assert!(!written.contains("PhysxPhysicsGearJoint"), "{written}");
    assert!(!written.contains("MjcTendon"), "{written}");
    assert_eq!(written.matches("NewtonMimicAPI").count(), 1, "{written}");
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::ExportJointNotWritten.kind()),
        "{:#?}",
        report.losses
    );
    let again = decode(&written);
    assert_valid(again.ir());
    assert_eq!(coupling_count(again.ir()), 1);
    assert!(close(linear_couplings(again.ir())[0].2, 2.0));

    // Explicit offset and MjcEqualityJointAPI (implies NewtonMimicAPI).
    let with_offset = issue_mimic_stage(
        "(prepend apiSchemas = [\"MjcEqualityJointAPI\"])",
        "        rel newton:mimicJoint = </W/J1>\n        float newton:mimicCoef0 = 30\n        float newton:mimicCoef1 = -1.5",
    );
    let with_offset = decode(&with_offset);
    assert_valid(with_offset.ir());
    let (_, _, ratio, offset) = linear_couplings(with_offset.ir())[0];
    assert!(close(ratio, -1.5), "{ratio}");
    assert!(close(offset, 30_f64.to_radians()), "{offset}");

    // Disabled mimic produces a suppressed coupling and no active follower.
    let disabled = issue_mimic_stage(
        "(prepend apiSchemas = [\"NewtonMimicAPI\"])",
        "        bool newton:mimicEnabled = 0\n        rel newton:mimicJoint = </W/J1>\n        float newton:mimicCoef1 = 2",
    );
    let disabled = decode(&disabled);
    assert_valid(disabled.ir());
    let linear = linear_couplings(disabled.ir());
    assert_eq!(linear.len(), 1);
    assert_eq!(linear[0].0.suppressed, Some(Dimension::Literal(true)));
    assert!(followers(disabled.ir(), |_| true).is_empty());

    let (written_disabled, report_disabled) = encode(disabled.ir());
    assert!(
        written_disabled.contains("bool newton:mimicEnabled = 0"),
        "{written_disabled}"
    );
    assert!(
        !written_disabled.contains("PhysxPhysicsGearJoint"),
        "{written_disabled}"
    );
    assert!(
        report_disabled
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::ExportJointNotWritten.kind()),
        "{:#?}",
        report_disabled.losses
    );
    let again_disabled = decode(&written_disabled);
    let linear_again = linear_couplings(again_disabled.ir());
    assert_eq!(linear_again.len(), 1);
    assert_eq!(linear_again[0].0.suppressed, Some(Dimension::Literal(true)));
}

#[test]
fn physx_mimic_inverts_gearing_and_offset_across_multi_apply_instances() {
    let source = issue_mimic_stage(
        "(prepend apiSchemas = [\"PhysxMimicJointAPI:rotZ\"])",
        "        rel physxMimicJoint:rotZ:referenceJoint = </W/J1>\n        uniform token physxMimicJoint:rotZ:referenceJointAxis = \"rotZ\"\n        float physxMimicJoint:rotZ:gearing = 2\n        float physxMimicJoint:rotZ:offset = 45",
    );
    let result = decode(&source);
    assert_valid(result.ir());
    let linear = linear_couplings(result.ir());
    assert_eq!(linear.len(), 1);
    let (_, _, ratio, offset) = linear[0];
    assert!(close(ratio, -2.0), "{ratio}");
    assert!(close(offset, -45_f64.to_radians()), "{offset}");
    let found = followers(result.ir(), |_| true);
    assert_eq!(found.len(), 1);
    assert!(close(found[0].rate, -2.0), "{found:?}");

    let (written, report) = encode(result.ir());
    assert!(!written.contains("PhysxPhysicsGearJoint"), "{written}");
    assert!(!written.contains("NewtonMimicAPI"), "{written}");
    assert_eq!(
        written.matches("PhysxMimicJointAPI:rotZ").count(),
        1,
        "{written}"
    );
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::ExportJointNotWritten.kind()),
        "{:#?}",
        report.losses
    );

    // Simulation fixture with gearing = -2 gives rate = +2.
    let sim = decode(SIM_MIMIC);
    assert_valid(sim.ir());
    let sim_linear = linear_couplings(sim.ir());
    assert_eq!(sim_linear.len(), 1);
    assert!(close(sim_linear[0].2, 2.0), "{sim_linear:?}");
    assert!(close(sim_linear[0].3, 0.0), "{sim_linear:?}");

    // Prismatic-to-prismatic with PhysxMimicJointAPI:transX in cm, omitting referenceJointAxis.
    let slides = r#"#usda 1.0
(
    metersPerUnit = 0.01
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsPrismaticJoint "P1"
    {
        rel physics:body1 = </W/A>
        uniform token physics:axis = "X"
    }
    def PhysicsPrismaticJoint "P2" (prepend apiSchemas = ["PhysxMimicJointAPI:transX"])
    {
        rel physics:body1 = </W/B>
        uniform token physics:axis = "X"
        rel physxMimicJoint:transX:referenceJoint = </W/P1>
        float physxMimicJoint:transX:gearing = -3
        float physxMimicJoint:transX:offset = 2.5
    }
}
"#;
    let slides = decode(slides);
    assert_valid(slides.ir());
    let (_, axes, ratio, offset) = linear_couplings(slides.ir())[0];
    assert!(!axes[0].is_rotation() && !axes[1].is_rotation());
    assert!(close(ratio, 3.0), "{ratio}");
    assert!(close(offset, -25.0), "{offset}");
}

#[test]
fn mixed_revolute_and_prismatic_mimics_convert_units_for_both_directions() {
    let deg = std::f64::consts::PI / 180.0;
    let scale = 10.0; // metersPerUnit = 0.01 (1 cm = 10 mm)

    let cases: &[(&str, &str, &str, &str, f64, f64)] = &[
        // Revolute leader -> Prismatic follower (Newton): 0.5 cm/deg = 5/deg mm/rad, 3 cm = 30 mm.
        (
            "PhysicsRevoluteJoint",
            "PhysicsPrismaticJoint",
            "NewtonMimicAPI",
            "rel newton:mimicJoint = </W/L>\n        float newton:mimicCoef1 = 0.5\n        float newton:mimicCoef0 = 3",
            0.5 * scale / deg,
            3.0 * scale,
        ),
        // Revolute leader -> Prismatic follower (PhysX): negated.
        (
            "PhysicsRevoluteJoint",
            "PhysicsPrismaticJoint",
            "PhysxMimicJointAPI:transX",
            "rel physxMimicJoint:transX:referenceJoint = </W/L>\n        uniform token physxMimicJoint:transX:referenceJointAxis = \"rotZ\"\n        float physxMimicJoint:transX:gearing = 0.5\n        float physxMimicJoint:transX:offset = 3",
            -0.5 * scale / deg,
            -3.0 * scale,
        ),
        // Prismatic leader -> Revolute follower (Newton): 15 deg/cm = 15*deg/10 rad/mm, 60 deg = 60*deg rad.
        (
            "PhysicsPrismaticJoint",
            "PhysicsRevoluteJoint",
            "NewtonMimicAPI",
            "rel newton:mimicJoint = </W/L>\n        float newton:mimicCoef1 = 15\n        float newton:mimicCoef0 = 60",
            15.0 * deg / scale,
            60.0 * deg,
        ),
        // Prismatic leader -> Revolute follower (PhysX): negated.
        (
            "PhysicsPrismaticJoint",
            "PhysicsRevoluteJoint",
            "PhysxMimicJointAPI:rotZ",
            "rel physxMimicJoint:rotZ:referenceJoint = </W/L>\n        uniform token physxMimicJoint:rotZ:referenceJointAxis = \"transX\"\n        float physxMimicJoint:rotZ:gearing = 15\n        float physxMimicJoint:rotZ:offset = 60",
            -15.0 * deg / scale,
            -60.0 * deg,
        ),
    ];

    for &(leader_type, follower_type, schema, attrs, expected_ratio, expected_offset) in cases {
        let source = format!(
            r#"#usda 1.0
(
    metersPerUnit = 0.01
    upAxis = "Z"
)
def Xform "W"
{{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {{}}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {{}}
    def {leader_type} "L"
    {{
        rel physics:body1 = </W/A>
        uniform token physics:axis = "Z"
    }}
    def {follower_type} "F" (prepend apiSchemas = ["{schema}"])
    {{
        rel physics:body1 = </W/B>
        uniform token physics:axis = "X"
        {attrs}
    }}
}}
"#
        );
        let first = decode(&source);
        assert_valid(first.ir());
        let linear = linear_couplings(first.ir());
        assert_eq!(linear.len(), 1, "{schema}");
        assert!(
            close(linear[0].2, expected_ratio),
            "{schema}: ratio {} != {expected_ratio}",
            linear[0].2
        );
        assert!(
            close(linear[0].3, expected_offset),
            "{schema}: offset {} != {expected_offset}",
            linear[0].3
        );

        let (written, report) = encode(first.ir());
        assert!(
            !written.contains("PhysxPhysicsRackAndPinionJoint"),
            "{schema}:\n{written}"
        );
        assert!(!written.contains("MjcTendon"), "{schema}:\n{written}");
        assert!(
            report
                .losses
                .iter()
                .all(|loss| loss.code != UsdLossCode::ExportJointNotWritten.kind()),
            "{schema}: {:#?}",
            report.losses
        );

        let second = decode(&written);
        assert_valid(second.ir());
        let linear_again = linear_couplings(second.ir());
        assert_eq!(linear_again.len(), 1, "{schema}:\n{written}");
        assert!(
            close(linear_again[0].2, expected_ratio),
            "{schema} round-trip: ratio {} != {expected_ratio}",
            linear_again[0].2
        );
        assert!(
            close(linear_again[0].3, expected_offset),
            "{schema} round-trip: offset {} != {expected_offset}",
            linear_again[0].3
        );
    }
}

#[test]
fn fixed_narrow_range_tendon_reads_as_linear_coupling_in_all_unit_pairs() {
    let source = r#"#usda 1.0
(
    metersPerUnit = 0.01
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "B1" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B2" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B3" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B4" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B5" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B6" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Scope "Physics"
    {
        def PhysicsRevoluteJoint "R1"
        {
            rel physics:body1 = </W/B1>
        }
        def PhysicsRevoluteJoint "R2"
        {
            rel physics:body1 = </W/B2>
        }
        def PhysicsPrismaticJoint "P1"
        {
            rel physics:body1 = </W/B3>
        }
        def PhysicsPrismaticJoint "P2"
        {
            rel physics:body1 = </W/B4>
        }
        def PhysicsRevoluteJoint "R3"
        {
            rel physics:body1 = </W/B5>
        }
        def PhysicsPrismaticJoint "P3"
        {
            rel physics:body1 = </W/B6>
        }

        def MjcTendon "RotRot"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/R2>, </W/Physics/R1>]
            uniform double[] mjc:path:coef = [1, -2]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = 0.499999
            uniform double mjc:range:max = 0.500001
        }
        def MjcTendon "TransTrans"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/P2>, </W/Physics/P1>]
            uniform double[] mjc:path:coef = [2, -6]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = 3.999999
            uniform double mjc:range:max = 4.000001
        }
        def MjcTendon "RotToTrans"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/P3>, </W/Physics/R3>]
            uniform double[] mjc:path:coef = [1, -0.5]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = 1.999999
            uniform double mjc:range:max = 2.000001
        }
        def MjcTendon "TransToRot"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/R1>, </W/Physics/P1>]
            uniform double[] mjc:path:coef = [1, -3]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = 0.249999
            uniform double mjc:range:max = 0.250001
        }
    }
}
"#;
    let decoded = decode(source);
    assert_valid(decoded.ir());
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::PrimTypeNotTransferred.kind()),
        "{:#?}",
        decoded.report().losses
    );
    let linear = linear_couplings(decoded.ir());
    assert_eq!(linear.len(), 4);
    let by_name = |name: &str| {
        linear
            .iter()
            .find(|(f, _, _, _)| f.name.as_deref() == Some(name))
            .copied()
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let (_, _, r, o) = by_name("RotRot");
    assert!(close(r, 2.0) && close(o, 0.5), "{r} {o}");
    let (_, _, r, o) = by_name("TransTrans");
    assert!(close(r, 3.0) && close(o, 20.0), "{r} {o}");
    let (_, _, r, o) = by_name("RotToTrans");
    assert!(close(r, 5.0) && close(o, 20.0), "{r} {o}");
    let (_, _, r, o) = by_name("TransToRot");
    assert!(close(r, 0.3) && close(o, 0.25), "{r} {o}");

    // At Geometry depth, valid tendons charge undelivered design, not PrimTypeNotTransferred.
    let geom = decode_at(source, cadmpeg_core::decode::DecodeDepth::Geometry);
    assert_eq!(depth_losses(&geom).len(), 1);
    assert!(
        geom.report()
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::PrimTypeNotTransferred.kind()),
        "{:#?}",
        geom.report().losses
    );
}

#[test]
fn non_coupling_tendons_remain_untransferred() {
    let source = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "C" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Scope "Physics"
    {
        def PhysicsRevoluteJoint "J1"
        {
            rel physics:body1 = </W/A>
        }
        def PhysicsRevoluteJoint "J2"
        {
            rel physics:body1 = </W/B>
        }
        def PhysicsRevoluteJoint "J3"
        {
            rel physics:body1 = </W/C>
        }

        def MjcTendon "Spatial"
        {
            uniform token mjc:type = "spatial"
            rel mjc:path = [</W/Physics/J1>, </W/Physics/J2>]
            uniform double[] mjc:path:coef = [1, -1]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = -1e-6
            uniform double mjc:range:max = 1e-6
        }
        def MjcTendon "ThreeJoints"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/J1>, </W/Physics/J2>, </W/Physics/J3>]
            uniform double[] mjc:path:coef = [1, -1, 1]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = -1e-6
            uniform double mjc:range:max = 1e-6
        }
        def MjcTendon "Unlimited"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/J1>, </W/Physics/J2>]
            uniform double[] mjc:path:coef = [1, -1]
            uniform token mjc:limited = "false"
            uniform double mjc:range:min = -1e-6
            uniform double mjc:range:max = 1e-6
        }
        def MjcTendon "WideRange"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/J1>, </W/Physics/J2>]
            uniform double[] mjc:path:coef = [1, -1]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = -0.1
            uniform double mjc:range:max = 0.1
        }
    }
}
"#;
    let decoded = decode(source);
    assert_valid(decoded.ir());
    assert_eq!(coupling_count(decoded.ir()), 0);
    let skipped: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == UsdLossCode::PrimTypeNotTransferred.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert!(skipped[0].contains("MjcTendon 4"), "{skipped:?}");
}

#[test]
fn agreeing_gear_mimic_and_tendon_deduplicate_including_reversed_order() {
    // One relation stated three ways: Gear, NewtonMimicAPI, and reversed MjcTendon.
    let triple = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Scope "Physics"
    {
        def PhysicsRevoluteJoint "J1"
        {
            rel physics:body1 = </W/A>
            uniform token physics:axis = "Z"
        }
        def PhysicsRevoluteJoint "J2" (prepend apiSchemas = ["NewtonMimicAPI"])
        {
            rel physics:body1 = </W/B>
            uniform token physics:axis = "Z"
            rel newton:mimicJoint = </W/Physics/J1>
            float newton:mimicCoef1 = -2
        }
        def PhysxPhysicsGearJoint "Gear"
        {
            rel physics:body0 = </W/A>
            rel physics:body1 = </W/B>
            rel physics:hinge0 = </W/Physics/J1>
            rel physics:hinge1 = </W/Physics/J2>
            float physics:gearRatio = 2
        }
        def MjcTendon "ReversedTendon"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/J1>, </W/Physics/J2>]
            uniform double[] mjc:path:coef = [1, 0.5]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = -1e-6
            uniform double mjc:range:max = 1e-6
        }
    }
}
"#;
    let decoded = decode(triple);
    assert_valid(decoded.ir());
    assert_eq!(coupling_count(decoded.ir()), 1);
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::CouplingConflict.kind()
                && loss.code != UsdLossCode::PrimTypeNotTransferred.kind()),
        "{:#?}",
        decoded.report().losses
    );

    // Reversed reciprocal agreement with non-zero offset:
    // J2 = 2 * J1 + 30 deg  <=>  J1 = 0.5 * J2 - 15 deg (PhysX: J1 + (-0.5) * J2 + 15 deg = 0).
    let reversed = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsRevoluteJoint "J1" (prepend apiSchemas = ["PhysxMimicJointAPI:rotZ"])
    {
        rel physics:body1 = </W/A>
        uniform token physics:axis = "Z"
        rel physxMimicJoint:rotZ:referenceJoint = </W/J2>
        uniform token physxMimicJoint:rotZ:referenceJointAxis = "rotZ"
        float physxMimicJoint:rotZ:gearing = -0.5
        float physxMimicJoint:rotZ:offset = 15
    }
    def PhysicsRevoluteJoint "J2" (prepend apiSchemas = ["NewtonMimicAPI"])
    {
        rel physics:body1 = </W/B>
        uniform token physics:axis = "Z"
        rel newton:mimicJoint = </W/J1>
        float newton:mimicCoef1 = 2
        float newton:mimicCoef0 = 30
    }
}
"#;
    let reversed = decode(reversed);
    assert_valid(reversed.ir());
    assert_eq!(coupling_count(reversed.ir()), 1);
    assert!(
        reversed
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::CouplingConflict.kind()),
        "{:#?}",
        reversed.report().losses
    );

    // Round-trip of a cadmpeg-written coupled USD file: 2 couplings in, 2 after read, no duplicates on re-write.
    let initial = decode(COUPLED);
    let (p0, _) = encode(initial.ir());
    let d0 = decode(&p0);
    assert_valid(d0.ir());
    assert_eq!(coupling_count(d0.ir()), 2);
    assert!(
        d0.report()
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::CouplingConflict.kind()
                && loss.code != UsdLossCode::PrimTypeNotTransferred.kind()),
        "{:#?}",
        d0.report().losses
    );
    let (p1, _) = encode(d0.ir());
    assert_eq!(p1.matches("PhysxPhysicsGearJoint").count(), 1, "{p1}");
    assert_eq!(
        p1.matches("PhysxPhysicsRackAndPinionJoint").count(),
        1,
        "{p1}"
    );
    assert_eq!(p1.matches("NewtonMimicAPI").count(), 1, "{p1}");
    assert_eq!(p1.matches("def MjcTendon").count(), 1, "{p1}");
    let d1 = decode(&p1);
    assert_valid(d1.ir());
    assert_eq!(coupling_count(d1.ir()), 2);
}

#[test]
fn conflicting_couplings_report_coupling_conflict_loss() {
    // 1. Gear vs NewtonMimicAPI with disagreeing rate.
    let rate_conflict = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsRevoluteJoint "J1"
    {
        rel physics:body1 = </W/A>
    }
    def PhysicsRevoluteJoint "J2" (prepend apiSchemas = ["NewtonMimicAPI"])
    {
        rel physics:body1 = </W/B>
        rel newton:mimicJoint = </W/J1>
        float newton:mimicCoef1 = -3
    }
    def PhysxPhysicsGearJoint "Gear"
    {
        rel physics:body0 = </W/A>
        rel physics:body1 = </W/B>
        rel physics:hinge0 = </W/J1>
        rel physics:hinge1 = </W/J2>
        float physics:gearRatio = 2
    }
}
"#;
    // 2. Gear vs NewtonMimicAPI with disagreeing offset.
    let offset_conflict = rate_conflict.replace(
        "float newton:mimicCoef1 = -3",
        "float newton:mimicCoef1 = -2\n        float newton:mimicCoef0 = 45",
    );
    // 3. Enabled Gear vs disabled NewtonMimicAPI.
    let enabled_conflict = rate_conflict.replace(
        "float newton:mimicCoef1 = -3",
        "bool newton:mimicEnabled = 0\n        float newton:mimicCoef1 = -2",
    );
    // 4. NewtonMimicAPI vs PhysxMimicJointAPI with opposite sign.
    let mimic_conflict = issue_mimic_stage(
        "(prepend apiSchemas = [\"NewtonMimicAPI\", \"PhysxMimicJointAPI:rotZ\"])",
        "        rel newton:mimicJoint = </W/J1>\n        float newton:mimicCoef1 = 2\n        rel physxMimicJoint:rotZ:referenceJoint = </W/J1>\n        uniform token physxMimicJoint:rotZ:referenceJointAxis = \"rotZ\"\n        float physxMimicJoint:rotZ:gearing = 2",
    );
    // 5. Rack-and-pinion vs MjcTendon with disagreeing rate.
    let tendon_conflict = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Scope "Physics"
    {
        def PhysicsRevoluteJoint "H"
        {
            rel physics:body1 = </W/A>
            uniform token physics:axis = "Z"
        }
        def PhysicsPrismaticJoint "P"
        {
            rel physics:body1 = </W/B>
            uniform token physics:axis = "Z"
        }
        def PhysxPhysicsRackAndPinionJoint "Rack"
        {
            rel physics:body0 = </W/A>
            rel physics:body1 = </W/B>
            rel physics:hinge = </W/Physics/H>
            rel physics:prismatic = </W/Physics/P>
            float physics:ratio = 180
        }
        def MjcTendon "Tendon"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/P>, </W/Physics/H>]
            uniform double[] mjc:path:coef = [1, -1]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = -1e-6
            uniform double mjc:range:max = 1e-6
        }
    }
}
"#;

    for (label, source) in [
        ("rate", rate_conflict),
        ("offset", offset_conflict.as_str()),
        ("enabled", enabled_conflict.as_str()),
        ("mimic", mimic_conflict.as_str()),
        ("tendon", tendon_conflict),
    ] {
        let decoded = decode(source);
        assert_valid(decoded.ir());
        assert_eq!(coupling_count(decoded.ir()), 1, "{label}");
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == UsdLossCode::CouplingConflict.kind()),
            "{label}: expected CouplingConflict loss, got {:#?}",
            decoded.report().losses
        );
    }
}

#[test]
fn unauthored_mimic_rate_uses_schema_default_and_driven_follower_round_trips() {
    // Unauthored newton:mimicCoef1 defaults to 1, and driven follower must not
    // cause a second mimic or tendon on re-encode.
    let newton_default = issue_mimic_stage(
        "(prepend apiSchemas = [\"NewtonMimicAPI\", \"PhysicsDriveAPI:angular\"])",
        "        rel newton:mimicJoint = </W/J1>\n        float drive:angular:physics:stiffness = 10",
    );
    let first = decode(&newton_default);
    assert_valid(first.ir());
    let linear = linear_couplings(first.ir());
    assert_eq!(linear.len(), 1);
    assert!(close(linear[0].2, 1.0), "{linear:?}");
    assert!(close(linear[0].3, 0.0), "{linear:?}");
    let (written, report) = encode(first.ir());
    assert!(!written.contains("PhysxPhysicsGearJoint"), "{written}");
    assert!(!written.contains("MjcTendon"), "{written}");
    assert_eq!(written.matches("NewtonMimicAPI").count(), 1, "{written}");
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::ExportJointNotWritten.kind()),
        "{:#?}",
        report.losses
    );

    // Unauthored physxMimicJoint:*:gearing defaults to 1 -> rate = -1.
    let physx_default = issue_mimic_stage(
        "(prepend apiSchemas = [\"PhysxMimicJointAPI:rotZ\"])",
        "        rel physxMimicJoint:rotZ:referenceJoint = </W/J1>\n        uniform token physxMimicJoint:rotZ:referenceJointAxis = \"rotZ\"",
    );
    let physx = decode(&physx_default);
    assert_valid(physx.ir());
    let physx_linear = linear_couplings(physx.ir());
    assert_eq!(physx_linear.len(), 1);
    assert!(close(physx_linear[0].2, -1.0), "{physx_linear:?}");
    assert!(close(physx_linear[0].3, 0.0), "{physx_linear:?}");
}

#[test]
fn physx_mimic_couples_an_axis_of_a_multi_dof_joint() {
    let deg = std::f64::consts::PI / 180.0;
    let source = r#"#usda 1.0
(
    metersPerUnit = 0.01
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def PhysicsJoint "Cyl" (
        prepend apiSchemas = [
            "PhysicsLimitAPI:transX",
            "PhysicsLimitAPI:transY",
            "PhysicsLimitAPI:rotX",
            "PhysicsLimitAPI:rotY",
        ]
    )
    {
        rel physics:body1 = </W/A>
        float limit:transX:physics:low = 1
        float limit:transX:physics:high = -1
        float limit:transY:physics:low = 1
        float limit:transY:physics:high = -1
        float limit:rotX:physics:low = 1
        float limit:rotX:physics:high = -1
        float limit:rotY:physics:low = 1
        float limit:rotY:physics:high = -1
    }
    def PhysicsPrismaticJoint "Slide" (
        prepend apiSchemas = ["PhysxMimicJointAPI:transZ"]
    )
    {
        rel physics:body1 = </W/B>
        uniform token physics:axis = "Z"
        rel physxMimicJoint:transZ:referenceJoint = </W/Cyl>
        uniform token physxMimicJoint:transZ:referenceJointAxis = "rotZ"
        float physxMimicJoint:transZ:gearing = 0.1
        float physxMimicJoint:transZ:offset = 2
    }
}
"#;
    let decoded = decode(source);
    assert_valid(decoded.ir());
    let linear = linear_couplings(decoded.ir());
    assert_eq!(linear.len(), 1);
    assert!(linear[0].1[0].is_rotation() && !linear[0].1[1].is_rotation());
    assert!(close(linear[0].2, -0.1 * 10.0 / deg), "{linear:?}");
    assert!(close(linear[0].3, -20.0), "{linear:?}");
}

#[test]
fn zero_width_tendon_reads_and_reports_extra_tendon_properties() {
    let source = r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Z"
)
def Xform "W"
{
    def Xform "A" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Xform "B" (prepend apiSchemas = ["PhysicsRigidBodyAPI"]) {}
    def Scope "Physics"
    {
        def PhysicsRevoluteJoint "J1"
        {
            rel physics:body1 = </W/A>
        }
        def PhysicsRevoluteJoint "J2"
        {
            rel physics:body1 = </W/B>
        }
        def MjcTendon "Exact"
        {
            uniform token mjc:type = "fixed"
            rel mjc:path = [</W/Physics/J2>, </W/Physics/J1>]
            uniform double[] mjc:path:coef = [1, -2]
            uniform token mjc:limited = "true"
            uniform double mjc:range:min = 0.25
            uniform double mjc:range:max = 0.25
            uniform double mjc:stiffness = 10
        }
    }
}
"#;
    let decoded = decode(source);
    assert_valid(decoded.ir());
    let linear = linear_couplings(decoded.ir());
    assert_eq!(linear.len(), 1);
    assert!(close(linear[0].2, 2.0) && close(linear[0].3, 0.25));
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != UsdLossCode::PrimTypeNotTransferred.kind()),
        "{:#?}",
        decoded.report().losses
    );
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == UsdLossCode::SolverPropertyNotTransferred.kind()
                && loss.message.contains("/W/Physics/Exact.mjc:stiffness")
        }),
        "{:#?}",
        decoded.report().losses
    );
}
