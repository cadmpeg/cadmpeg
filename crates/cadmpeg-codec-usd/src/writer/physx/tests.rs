// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::{OccurrenceId, SolverSettingsId};
use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::scalar::FiniteReal;

use super::{joint_placeholder, lines, placeholder, resolve, settings_holder};
use crate::schema::physx::Holder;

fn joint_settings(values: Vec<(&str, SolverValue)>) -> SolverSettings {
    solver_settings("physx", "PhysxJointAPI", values)
}

fn solver_settings(solver: &str, schema: &str, values: Vec<(&str, SolverValue)>) -> SolverSettings {
    SolverSettings {
        id: SolverSettingsId::mint("test:model:solver#0").unwrap(),
        solver: solver.to_owned(),
        schema: schema.to_owned(),
        target: SolverTarget::Joint {
            joint: FeatureId::mint("test:model:feature#joint").unwrap(),
        }
        .into(),
        values: values
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn values_return_to_scene_units_by_their_dimension() {
    // Kilogram square millimetres to kilogram square metres; radians per
    // second to degrees per second.
    let settings = joint_settings(vec![
        (
            "physxJoint:armature",
            SolverValue::Real {
                value: FiniteReal::new(2.0e6).unwrap(),
                dimension: Quantity::of(2, 1, 0, 0),
            },
        ),
        (
            "physxJoint:maxJointVelocity",
            SolverValue::Real {
                value: FiniteReal::new(std::f64::consts::PI).unwrap(),
                dimension: Quantity::of(0, 0, 1, -1),
            },
        ),
    ]);
    let (schema, written, unwritten) = lines(&settings, super::super::MILLIMETRES_PER_METRE);
    assert_eq!(schema, "prepend apiSchemas = [\"PhysxJointAPI\"]");
    assert_eq!(unwritten, 0);
    assert!(
        written.contains(&"float physxJoint:armature = 2".to_owned()),
        "{written:?}"
    );
    assert!(
        written.contains(&"float physxJoint:maxJointVelocity = 180".to_owned()),
        "{written:?}"
    );
}

#[test]
fn a_value_with_no_attribute_or_unit_is_not_written() {
    let settings = joint_settings(vec![
        ("physxJoint:unknown", SolverValue::Bool { value: true }),
        (
            "physxJoint:armature",
            SolverValue::Real {
                value: FiniteReal::new(1.0).unwrap(),
                dimension: Quantity::of(3, 0, 0, 0),
            },
        ),
    ]);
    let (_, written, unwritten) = lines(&settings, super::super::MILLIMETRES_PER_METRE);
    assert!(written.is_empty());
    assert_eq!(unwritten, 2);
}

#[test]
fn placeholders_resolve_to_paths_and_unresolved_lines_are_dropped() {
    let occurrence = SolverTarget::Occurrence {
        occurrence: OccurrenceId::mint("test:model:occurrence#0").unwrap(),
    };
    let joint = SolverTarget::Joint {
        joint: FeatureId::mint("test:model:joint#0").unwrap(),
    };
    let text = format!(
        "rel a = [<{}>]\nrel b = [<{}>]\n",
        placeholder(&occurrence).unwrap(),
        placeholder(&joint).unwrap()
    );
    let paths = BTreeMap::from([(placeholder(&occurrence).unwrap(), "/World/Arm".to_owned())]);
    let (resolved, unresolved) = resolve(&text, &paths);
    assert_eq!(resolved, "rel a = [</World/Arm>]\n");
    assert_eq!(unresolved, 1);
}

#[test]
fn a_joint_feature_target_is_the_prim_of_the_joint_that_shares_its_id() {
    let id = "test:model:joint#0";
    let feature = SolverTarget::Joint {
        joint: FeatureId::mint(id).unwrap(),
    };
    let joint = JointId::mint(id).unwrap();
    assert_eq!(
        placeholder(&feature),
        Some(joint_placeholder(joint.as_str()))
    );
}

#[test]
fn a_schema_is_written_only_for_its_own_solver() {
    let newton = solver_settings("newton", "NewtonJointAPI", Vec::new());
    assert_eq!(settings_holder(&newton), Some(Holder::Joint));
    let mujoco = solver_settings("mujoco", "MjcEqualityJointAPI", Vec::new());
    assert_eq!(settings_holder(&mujoco), Some(Holder::Joint));
    let articulation = solver_settings("newton", "NewtonArticulationRootAPI", Vec::new());
    assert_eq!(settings_holder(&articulation), Some(Holder::Articulation));
    for (solver, schema) in [
        ("physx", "NewtonJointAPI"),
        ("newton", "PhysxJointAPI"),
        ("newton", "MjcEqualityJointAPI"),
    ] {
        let settings = solver_settings(solver, schema, Vec::new());
        assert_eq!(settings_holder(&settings), None, "{solver} {schema}");
    }
}

#[test]
fn newton_mimic_values_are_written_in_degrees_with_a_joint_relationship() {
    let leader = SolverTarget::Joint {
        joint: FeatureId::mint("test:model:feature#leader").unwrap(),
    };
    let settings = solver_settings(
        "newton",
        "NewtonMimicAPI",
        vec![
            ("newton:mimicEnabled", SolverValue::Bool { value: true }),
            (
                "newton:mimicJoint",
                SolverValue::Targets {
                    targets: vec![leader.clone().into()],
                },
            ),
            (
                "newton:mimicCoef0",
                SolverValue::Real {
                    value: FiniteReal::new(std::f64::consts::FRAC_PI_2).unwrap(),
                    dimension: Quantity::of(0, 0, 1, 0),
                },
            ),
            (
                "newton:mimicCoef1",
                SolverValue::Real {
                    value: FiniteReal::new(-0.5).unwrap(),
                    dimension: Quantity::of(0, 0, 0, 0),
                },
            ),
        ],
    );
    let (schema, written, unwritten) = lines(&settings, super::super::MILLIMETRES_PER_METRE);
    assert_eq!(schema, "prepend apiSchemas = [\"NewtonMimicAPI\"]");
    assert_eq!(unwritten, 0);
    assert_eq!(
        written,
        [
            "float newton:mimicCoef0 = 90".to_owned(),
            "float newton:mimicCoef1 = -0.5".to_owned(),
            "bool newton:mimicEnabled = 1".to_owned(),
            format!(
                "rel newton:mimicJoint = [<{}>]",
                placeholder(&leader).unwrap()
            ),
        ]
    );
}

#[test]
fn mujoco_solver_parameters_are_written_as_a_double_list() {
    let reals = |values: &[f64]| SolverValue::Reals {
        values: values
            .iter()
            .map(|value| FiniteReal::new(*value).unwrap())
            .collect(),
        dimension: Quantity::of(0, 0, 0, 0),
    };
    let settings = solver_settings(
        "mujoco",
        "MjcEqualityJointAPI",
        vec![
            ("mjc:solref", reals(&[0.02, 1.0])),
            ("mjc:solimp", reals(&[0.9, 0.95, 0.001, 0.5, 2.0])),
        ],
    );
    let (schema, written, unwritten) = lines(&settings, super::super::MILLIMETRES_PER_METRE);
    assert_eq!(schema, "prepend apiSchemas = [\"MjcEqualityJointAPI\"]");
    assert_eq!(unwritten, 0);
    assert_eq!(
        written,
        [
            "uniform double[] mjc:solimp = [0.9, 0.95, 0.001, 0.5, 2]".to_owned(),
            "uniform double[] mjc:solref = [0.02, 1]".to_owned(),
        ]
    );
}

#[test]
fn newton_joint_and_articulation_values_are_written_in_scene_units() {
    // Kilogram square millimetres to kilogram square metres; radians per
    // second to degrees per second.
    let joint = solver_settings(
        "newton",
        "NewtonJointAPI",
        vec![
            (
                "newton:armature",
                SolverValue::Real {
                    value: FiniteReal::new(3.0e6).unwrap(),
                    dimension: Quantity::of(2, 1, 0, 0),
                },
            ),
            (
                "newton:velocityLimit",
                SolverValue::Real {
                    value: FiniteReal::new(std::f64::consts::PI).unwrap(),
                    dimension: Quantity::of(0, 0, 1, -1),
                },
            ),
        ],
    );
    let (_, written, unwritten) = lines(&joint, super::super::MILLIMETRES_PER_METRE);
    assert_eq!(unwritten, 0);
    assert_eq!(
        written,
        [
            "float newton:armature = 3".to_owned(),
            "float newton:velocityLimit = 180".to_owned(),
        ]
    );
    let root = solver_settings(
        "newton",
        "NewtonArticulationRootAPI",
        vec![(
            "newton:selfCollisionEnabled",
            SolverValue::Bool { value: false },
        )],
    );
    let (schema, written, _) = lines(&root, super::super::MILLIMETRES_PER_METRE);
    assert_eq!(
        schema,
        "prepend apiSchemas = [\"NewtonArticulationRootAPI\"]"
    );
    assert_eq!(written, ["bool newton:selfCollisionEnabled = 0".to_owned()]);
}
