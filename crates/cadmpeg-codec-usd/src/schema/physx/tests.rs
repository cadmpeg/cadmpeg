// SPDX-License-Identifier: Apache-2.0

use super::{applied, read, uncarried, Carried, Dim, Read};
use crate::schema::tests::with_layer;
use crate::test_support::prim_layer;

#[test]
fn an_instance_name_states_the_freedom_and_names_the_attributes() {
    with_layer(
        &prim_layer(
            "float physxLimit:transX:stiffness = 5\n    float physxLimit:rotY:stiffness = 7",
        ),
        |stage, issues| {
            let prim = &stage.prims[0];
            assert_eq!(
                read(
                    stage,
                    prim,
                    "PhysxLimitAPI:transX",
                    None,
                    issues,
                    &mut Vec::new()
                ),
                [(
                    "physxLimit:transX:stiffness".to_owned(),
                    Read::Real(5.0, Dim::new(0, 1, 0, -2, false))
                )]
            );
            assert_eq!(
                read(
                    stage,
                    prim,
                    "PhysxLimitAPI:rotY",
                    None,
                    issues,
                    &mut Vec::new()
                ),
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
    with_layer(
        &prim_layer("float physxMimicJoint:transX:gearing = 0.5\n    uniform token physxMimicJoint:transX:referenceJointAxis = \"rotZ\""),
        |stage, issues| {
            let prim = &stage.prims[0];
            let values = read(stage, prim, "PhysxMimicJointAPI:transX", None, issues, &mut Vec::new());
            assert!(values.contains(&(
                "physxMimicJoint:transX:gearing".to_owned(),
                Read::Real(0.5, Dim::new(1, 0, -1, 0, true))
            )));
        },
    );
}

#[test]
fn a_force_vector_takes_the_unit_of_the_force_mode() {
    with_layer(
        &prim_layer(
            "vector3f physxForce:force = (1, 2, 3)\n    uniform token physxForce:mode = \"force\"",
        ),
        |stage, issues| {
            let prim = &stage.prims[0];
            let values = read(stage, prim, "PhysxForceAPI", None, issues, &mut Vec::new());
            assert!(values.contains(&(
                "physxForce:force".to_owned(),
                Read::Reals(vec![1.0, 2.0, 3.0], Dim::new(1, 1, 0, -2, false))
            )));
        },
    );
}

#[test]
fn a_property_of_another_applied_schema_in_the_namespace_is_carried() {
    with_layer(
        "#usda 1.0\ndef Xform \"A\" (\n    prepend apiSchemas = [\"NewtonJointAPI\", \"NewtonMimicAPI\"]\n)\n{\n    float newton:armature = 1\n    float newton:mimicCoef1 = 2\n    float newton:unknown = 3\n}\n",
        |stage, _| {
            let prim = &stage.prims[0];
            let carried = Carried::by(&applied(prim));
            assert_eq!(
                uncarried(prim, "NewtonJointAPI", &carried),
                ["newton:unknown"]
            );
        },
    );
}

#[test]
fn an_array_is_no_single_value() {
    with_layer(
        &prim_layer("float[] physxLimit:transX:stiffness = [5, 6]"),
        |stage, issues| {
            let prim = &stage.prims[0];
            assert_eq!(
                read(
                    stage,
                    prim,
                    "PhysxLimitAPI:transX",
                    None,
                    issues,
                    &mut Vec::new()
                ),
                []
            );
            assert_eq!(issues.malformed.len(), 1);
        },
    );
}
