// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::transform::Transform;

use super::quaternion;

/// Agreement of a quaternion component with its closed form.
const COMPONENT_TOLERANCE: f64 = 1e-12;

#[test]
fn a_quarter_turn_about_x_is_its_half_angle_quaternion() {
    let rotation = Transform::affine([
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 0.0, -1.0, 6.0],
        [0.0, 1.0, 0.0, 7.0],
    ])
    .unwrap();
    let half = std::f64::consts::FRAC_PI_4;
    let expected = [half.cos(), half.sin(), 0.0, 0.0];
    for (found, expected) in quaternion(&rotation).unwrap().iter().zip(expected) {
        assert!(
            (found - expected).abs() <= COMPONENT_TOLERANCE,
            "{found} != {expected}"
        );
    }
}

#[test]
fn a_half_turn_keeps_a_unit_quaternion() {
    let rotation = Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let [w, x, y, z] = quaternion(&rotation).unwrap();
    assert!(w.abs() <= COMPONENT_TOLERANCE);
    assert!(x.abs() <= COMPONENT_TOLERANCE && y.abs() <= COMPONENT_TOLERANCE);
    assert!((z.abs() - 1.0).abs() <= COMPONENT_TOLERANCE);
}

#[test]
fn a_frame_that_is_no_rotation_has_no_quaternion() {
    let frame = |shear: f64| {
        Transform::affine([
            [1.0, shear, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    };
    assert!(quaternion(&frame(0.5)).is_none());
    assert!(quaternion(&frame(1e-7)).is_some());
}

#[test]
fn overflowed_break_torque_is_not_written_as_inf() {
    use cadmpeg_ir::codec::write::SceneOptions;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::scalar::PositiveReal;

    let source = crate::test_support::decode(
        "#usda 1.0\n\
         def Xform \"A\"\n{\n    def Cube \"A\" {}\n}\n\
         def Xform \"B\"\n{\n    def Cube \"B\" {}\n}\n\
         def Scope \"Physics\"\n{\n\
             def PhysicsRevoluteJoint \"Hinge\"\n{\n\
                 rel physics:body0 = </A>\n\
                 rel physics:body1 = </B>\n\
                 uniform token physics:axis = \"Z\"\n\
             }\n\
         }\n",
    );
    let mut ir = source.ir().clone();
    let joint = ir
        .design
        .features
        .iter_mut()
        .find_map(|f| match &mut f.definition.operation {
            FeatureOperation::Joint(joint) => Some(joint),
            _ => None,
        })
        .expect("a joint");
    joint.native_options.insert(
        cadmpeg_ir::codec_name!("usd:physics:breakTorque"),
        NativeOption::Real(Dimension::Literal(
            cadmpeg_ir::scalar::FiniteReal::new(1e305).expect("finite"),
        )),
    );
    if let cadmpeg_ir::design::ops::shared::JointKind::Motion { drives, .. } = &mut joint.kind {
        let big = cadmpeg_ir::scalar::NonNegativeReal::new(1e308).expect("non-negative");
        drives.push(cadmpeg_ir::design::ops::shared::JointDrive {
            stiffness: Some(big),
            damping: Some(big),
            max_force: Some(big),
            ..cadmpeg_ir::design::ops::shared::JointDrive::new(
                cadmpeg_ir::design::ops::shared::DriveAxis::Rotation {
                    axis: cadmpeg_ir::design::construction::FrameAxis::Z,
                },
                cadmpeg_ir::design::ops::shared::DriveMode::Force,
            )
        });
    }
    let scene = SceneOptions {
        meters_per_unit: Some(PositiveReal::new(1e-9).expect("positive")),
        ..SceneOptions::DEFAULT
    };
    let (text, report) = crate::test_support::encode_with(&ir, scene);
    assert!(!text.contains("inf"), "wrote literal inf:\n{text}");
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportJointNotWritten.kind()),
        "expected unwritten loss, got {:?}",
        report.losses
    );
}

#[test]
fn overflowed_scaled_physics_values_are_not_written_as_inf() {
    use cadmpeg_ir::codec::write::SceneOptions;
    use cadmpeg_ir::ids::{MassPropertiesId, PhysicalMaterialId, PhysicsSceneId, RigidBodyId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::physics::{
        MassProperties, PhysicalMaterial, PhysicsScene, PhysicsTarget, PrincipalInertia, RigidBody,
    };
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
    use cadmpeg_ir::scalar::{NonNegativeReal, PositiveReal};

    let source = crate::test_support::decode(
        "#usda 1.0\n\
         def Xform \"A\"\n{\n    def Cube \"A\" {}\n}\n\
         def Xform \"B\"\n{\n    def Cube \"B\" {}\n}\n\
         def Scope \"Physics\"\n{\n\
             def PhysicsRevoluteJoint \"Hinge\"\n{\n\
                 rel physics:body0 = </A>\n\
                 rel physics:body1 = </B>\n\
                 point3f physics:localPos0 = (1e30, 0, 0)\n\
                 uniform token physics:axis = \"Z\"\n\
             }\n\
         }\n",
    );
    let mut ir = source.ir().clone();
    let occ = ir.model.occurrences[0].id.clone();
    let target = PhysicsTarget::Occurrence { occurrence: occ };
    ir.model.rigid_bodies.push(RigidBody {
        linear_velocity: Some(FiniteVector3::new(Vector3::new(1e305, 0.0, 0.0)).unwrap()),
        ..RigidBody::new(
            RigidBodyId::mint("test:model:rb#0").unwrap(),
            target.clone().into(),
            false,
            true,
            false,
        )
    });
    ir.model.mass_properties.push(MassProperties {
        density: Some(PositiveReal::new(1e305).unwrap()),
        center_of_mass: Some(FinitePoint3::new(Point3::new(1e305, 0.0, 0.0)).unwrap()),
        inertia: Some(PrincipalInertia::new(
            [NonNegativeReal::new(1e305).unwrap(); 3],
        )),
        ..MassProperties::new(
            MassPropertiesId::mint("test:model:mass#0").unwrap(),
            target.into(),
        )
    });
    ir.model.physics_scenes.push(PhysicsScene {
        gravity_magnitude: Some(NonNegativeReal::new(1e305).unwrap()),
        ..PhysicsScene::new(PhysicsSceneId::mint("test:model:scene#0").unwrap())
    });
    ir.model.physical_materials.push(PhysicalMaterial {
        density: Some(PositiveReal::new(1e305).unwrap()),
        ..PhysicalMaterial::new(PhysicalMaterialId::mint("test:model:mat#0").unwrap())
    });
    let scene = SceneOptions {
        meters_per_unit: Some(PositiveReal::new(1e-9).expect("positive")),
        ..SceneOptions::DEFAULT
    };
    let (text, report) = crate::test_support::encode_with(&ir, scene);
    assert!(
        !text.contains("inf"),
        "wrote literal inf in physics output:\n{text}"
    );
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportPhysicsNotWritten.kind()),
        "expected ExportPhysicsNotWritten loss, got {:?}",
        report.losses
    );
}

#[test]
fn overflowed_angular_velocity_and_collider_sizes_are_not_written_as_inf() {
    use cadmpeg_ir::codec::write::SceneOptions;
    use cadmpeg_ir::ids::{ColliderId, RigidBodyId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget, RigidBody};
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, PositiveReal};

    let source = crate::test_support::decode(
        "#usda 1.0\n\
         def Xform \"A\"\n{\n    def Cube \"A\" {}\n}\n",
    );
    let mut ir = source.ir().clone();
    let occurrence = ir.model.occurrences[0].id.clone();
    let target = PhysicsTarget::Occurrence { occurrence };
    ir.model.rigid_bodies.push(RigidBody {
        angular_velocity: Some(FiniteVector3::new(Vector3::new(1e307, 0.0, 0.0)).unwrap()),
        ..RigidBody::new(
            RigidBodyId::mint("test:model:rb#0").unwrap(),
            target.clone().into(),
            false,
            true,
            false,
        )
    });
    ir.model.colliders.push(Collider::new(
        ColliderId::mint("test:model:collider#0").unwrap(),
        target.into(),
        ColliderShape::Sphere {
            center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            radius: PositiveReal::new(1e305).unwrap(),
        },
        true,
    ));
    let scene = SceneOptions {
        meters_per_unit: Some(PositiveReal::new(1e-9).expect("positive")),
        ..SceneOptions::DEFAULT
    };
    let (text, _) = crate::test_support::encode_with(&ir, scene);
    assert!(!text.contains("inf"), "wrote literal inf:\n{text}");
}

#[test]
fn an_angular_velocity_that_a_placement_turns_into_no_vector_is_counted_as_unwritten() {
    let source = crate::test_support::decode(
        "#usda 1.0\n\
         def Xform \"A\" (\n    prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n)\n{\n    \
         def Xform \"B\" (\n        prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]\n    )\n    {\n        \
         vector3f physics:angularVelocity = (10, 0, 0)\n        \
         uniform token[] xformOpOrder = [\"!resetXformStack!\"]\n        def Cube \"C\" {}\n    }\n    \
         def Cube \"D\" {}\n}\n",
    );
    let mut ir = source.ir().clone();
    let outer = (ir.model.occurrences.iter_mut())
        .find(|occurrence| occurrence.name.as_deref() == Some("A"))
        .expect("outer occurrence");
    outer.transform = cadmpeg_ir::transform::Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let (text, report) =
        crate::test_support::encode_with(&ir, cadmpeg_ir::codec::write::SceneOptions::DEFAULT);

    assert!(!text.contains("physics:angularVelocity"), "{text}");
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::UsdLossCode::ExportPhysicsNotWritten.kind()),
        "{:?}",
        report.losses
    );
}
