// SPDX-License-Identifier: Apache-2.0

use super::{read, solver, uncarried, Dim, Freedom, Read};
use crate::schema::tests::{with_layer, with_prim};

#[test]
fn a_joint_attribute_takes_the_unit_of_the_joint_freedom() {
    with_prim(
        "float physxJoint:armature = 2\n    float physxJoint:maxJointVelocity = inf",
        |prim, issues| {
            let angular = read(prim, "PhysxJointAPI", Some(Freedom::Angular), issues);
            assert!(angular.contains(&(
                "physxJoint:armature".to_owned(),
                Read::Real(2.0, Dim::new(2, 1, 0, 0, false))
            )));
            assert!(angular.contains(&(
                "physxJoint:maxJointVelocity".to_owned(),
                Read::Real(f64::INFINITY, Dim::new(0, 0, 1, -1, true))
            )));
            let linear = read(prim, "PhysxJointAPI", Some(Freedom::Linear), issues);
            assert!(linear.contains(&(
                "physxJoint:armature".to_owned(),
                Read::Real(2.0, Dim::new(0, 1, 0, 0, false))
            )));
        },
    );
}

#[test]
fn an_instance_name_states_the_freedom_and_names_the_attributes() {
    with_prim(
        "float physxLimit:transX:stiffness = 5\n    float physxLimit:rotY:stiffness = 7",
        |prim, issues| {
            assert_eq!(
                read(prim, "PhysxLimitAPI:transX", None, issues),
                [(
                    "physxLimit:transX:stiffness".to_owned(),
                    Read::Real(5.0, Dim::new(0, 1, 0, -2, false))
                )]
            );
            assert_eq!(
                read(prim, "PhysxLimitAPI:rotY", None, issues),
                [(
                    "physxLimit:rotY:stiffness".to_owned(),
                    Read::Real(7.0, Dim::new(2, 1, -1, -2, true))
                )]
            );
        },
    );
}

#[test]
fn a_mimic_gearing_is_the_follower_unit_over_the_reference_unit() {
    with_prim(
        "float physxMimicJoint:transX:gearing = 0.5\n    uniform token physxMimicJoint:transX:referenceJointAxis = \"rotZ\"",
        |prim, issues| {
            let values = read(prim, "PhysxMimicJointAPI:transX", None, issues);
            assert!(values.contains(&(
                "physxMimicJoint:transX:gearing".to_owned(),
                Read::Real(0.5, Dim::new(1, 0, -1, 0, true))
            )));
        },
    );
}

#[test]
fn a_force_vector_takes_the_unit_of_the_force_mode() {
    with_prim(
        "vector3f physxForce:force = (1, 2, 3)\n    uniform token physxForce:mode = \"force\"",
        |prim, issues| {
            let values = read(prim, "PhysxForceAPI", None, issues);
            assert!(values.contains(&(
                "physxForce:force".to_owned(),
                Read::Reals(vec![1.0, 2.0, 3.0], Dim::new(1, 1, 0, -2, false))
            )));
        },
    );
}

#[test]
fn each_carried_schema_belongs_to_its_solver() {
    assert_eq!(solver("PhysxJointAPI"), Some("physx"));
    assert_eq!(solver("NewtonMimicAPI"), Some("newton"));
    assert_eq!(solver("MjcEqualityJointAPI"), Some("mujoco"));
    assert_eq!(solver("MjcSceneAPI"), None);
}

#[test]
fn a_newton_joint_attribute_is_in_degrees_on_an_angular_joint() {
    with_prim(
        "float newton:damping = 2\n    float newton:velocityLimit = 90\n    float newton:mimicCoef0 = 10\n    float newton:mimicCoef1 = -1",
        |prim, issues| {
            let joint = read(prim, "NewtonJointAPI", Some(Freedom::Angular), issues);
            assert!(joint.contains(&(
                "newton:damping".to_owned(),
                Read::Real(2.0, Dim::new(2, 1, -1, -1, true))
            )));
            assert!(joint.contains(&(
                "newton:velocityLimit".to_owned(),
                Read::Real(90.0, Dim::new(0, 0, 1, -1, true))
            )));
            let mimic = read(prim, "NewtonMimicAPI", Some(Freedom::Angular), issues);
            assert!(mimic.contains(&(
                "newton:mimicCoef0".to_owned(),
                Read::Real(10.0, Dim::new(0, 0, 1, 0, true))
            )));
            assert!(mimic.contains(&(
                "newton:mimicCoef1".to_owned(),
                Read::Real(-1.0, Dim::new(0, 0, 0, 0, false))
            )));
        },
    );
}

#[test]
fn mujoco_solver_parameters_are_lists_with_no_unit() {
    with_prim(
        "uniform double[] mjc:solref = [0.02, 1]\n    uniform double[] mjc:solimp = [0.9, 0.95, 0.001, 0.5, 2]",
        |prim, issues| {
            let values = read(prim, "MjcEqualityJointAPI", None, issues);
            assert!(values.contains(&(
                "mjc:solref".to_owned(),
                Read::Reals(vec![0.02, 1.0], Dim::new(0, 0, 0, 0, false))
            )));
            assert!(values.contains(&(
                "mjc:solimp".to_owned(),
                Read::Reals(vec![0.9, 0.95, 0.001, 0.5, 2.0], Dim::new(0, 0, 0, 0, false))
            )));
        },
    );
}

#[test]
fn a_property_of_another_applied_schema_in_the_namespace_is_carried() {
    with_layer(
        "#usda 1.0\ndef Xform \"A\" (\n    prepend apiSchemas = [\"NewtonJointAPI\", \"NewtonMimicAPI\"]\n)\n{\n    float newton:armature = 1\n    float newton:mimicCoef1 = 2\n    float newton:unknown = 3\n}\n",
        |stage, _| {
            assert_eq!(
                uncarried(&stage.prims[0], "NewtonJointAPI"),
                ["newton:unknown"]
            );
        },
    );
}
