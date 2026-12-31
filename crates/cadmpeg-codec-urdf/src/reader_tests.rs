// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for the ROS URDF XML reader.

use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, Coupling, DriveAxis, DriveMode, Joint, JointConnector, JointDrive,
    JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath, PickTarget, Picked, Selection};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::{
    Articulation, Collider, ColliderShape, MassProperties, PhysicsTarget, PrincipalInertia,
    RigidBody,
};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::{Angle, FinitePoint3, FiniteReal, NonNegativeReal, PositiveReal};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument};
use cadmpeg_mechanism::robot::Pose as RobotPose;
use cadmpeg_test_support::assembly::two_cubes;

use crate::math;
use crate::UrdfCodec;

fn decode(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    UrdfCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default())
}

fn assert_clean_check(decoded: &DecodeResult) {
    let report = validate_neutral(decoded.ir()).expect("validate_neutral");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    let warnings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Warning)
        .collect();
    assert!(errors.is_empty(), "check errors: {errors:#?}");
    assert!(warnings.is_empty(), "check warnings: {warnings:#?}");
}

fn loss_codes(decoded: &DecodeResult) -> Vec<String> {
    decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.local_code().to_owned())
        .collect()
}

fn approx(a: f64, b: f64, tol: f64, label: &str) {
    assert!((a - b).abs() <= tol, "{label}: expected {b}, got {a}");
}

fn occ_by_name<'a>(ir: &'a CadIr, name: &str) -> &'a Occurrence {
    ir.model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing occurrence {name}"))
}

fn joint_by_name<'a>(ir: &'a CadIr, name: &str) -> (&'a Feature, &'a Joint) {
    let feat = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing joint feature {name}"));
    let FeatureOperation::Joint(joint) = &feat.definition.operation else {
        panic!("feature {name} is not a Joint");
    };
    (feat, joint)
}

const ARTICULATED_ROBOT_URDF: &str = r#"<?xml version="1.0"?>
<robot name="demo_urdf">
  <material name="cobalt">
    <color rgba="0.1 0.3 0.8 1.0"/>
  </material>
  <link name="world"/>
  <link name="base">
    <inertial>
      <origin xyz="0 0 0.05" rpy="0 0 0"/>
      <mass value="4.0"/>
      <inertia ixx="0.2" ixy="0.02" ixz="0.0" iyy="0.3" iyz="0.0" izz="0.4"/>
    </inertial>
    <visual name="base_vis">
      <origin xyz="0 0 0.05" rpy="0 0 0"/>
      <geometry>
        <box size="0.2 0.2 0.1"/>
      </geometry>
      <material name="cobalt"/>
    </visual>
    <collision name="base_col">
      <origin xyz="0 0 0.05" rpy="0 0 0"/>
      <geometry>
        <box size="0.2 0.2 0.1"/>
      </geometry>
    </collision>
  </link>
  <link name="arm">
    <inertial>
      <origin xyz="0 0 0.15" rpy="0 0 0"/>
      <mass value="2.0"/>
      <inertia ixx="0.05" ixy="0" ixz="0" iyy="0.05" iyz="0" izz="0.01"/>
    </inertial>
    <visual name="arm_vis">
      <origin xyz="0 0 0.15" rpy="0 0 0"/>
      <geometry>
        <cylinder radius="0.04" length="0.3"/>
      </geometry>
      <material name="orange">
        <color rgba="0.9 0.4 0.1 1.0"/>
      </material>
    </visual>
    <collision name="arm_col">
      <origin xyz="0 0 0.15" rpy="0 0 0"/>
      <geometry>
        <cylinder radius="0.04" length="0.3"/>
      </geometry>
    </collision>
  </link>
  <link name="slider">
    <inertial>
      <origin xyz="0 0 0" rpy="0 0 0"/>
      <mass value="1.0"/>
      <inertia ixx="0.01" ixy="0" ixz="0" iyy="0.01" iyz="0" izz="0.01"/>
    </inertial>
    <visual name="tip_vis">
      <geometry>
        <sphere radius="0.05"/>
      </geometry>
      <material name="cobalt"/>
    </visual>
    <collision name="tip_col">
      <geometry>
        <sphere radius="0.05"/>
      </geometry>
    </collision>
  </link>
  <link name="wrist">
    <inertial>
      <mass value="0.5"/>
      <inertia ixx="0.005" ixy="0" ixz="0" iyy="0.005" iyz="0" izz="0.005"/>
    </inertial>
  </link>
  <link name="carriage">
    <inertial>
      <mass value="0.25"/>
      <inertia ixx="0.002" ixy="0" ixz="0" iyy="0.002" iyz="0" izz="0.002"/>
    </inertial>
  </link>
  <link name="free_prop">
    <inertial>
      <mass value="0.5"/>
      <inertia ixx="0.004" ixy="0" ixz="0" iyy="0.004" iyz="0" izz="0.004"/>
    </inertial>
  </link>

  <joint name="base_fixed" type="fixed">
    <parent link="world"/>
    <child link="base"/>
    <origin xyz="1.0 0 0" rpy="0 0 1.5707963267948966"/>
  </joint>
  <joint name="shoulder" type="revolute">
    <parent link="base"/>
    <child link="arm"/>
    <origin xyz="0.5 0 0.1" rpy="0 0 0"/>
    <axis xyz="0 0 1"/>
    <limit lower="-1.2" upper="1.2" effort="50.0" velocity="3.0"/>
    <dynamics damping="0.8" friction="0.1"/>
  </joint>
  <joint name="lift" type="prismatic">
    <parent link="arm"/>
    <child link="slider"/>
    <origin xyz="0 0 0.3" rpy="0 0 0"/>
    <limit lower="-0.05" upper="0.25" effort="20.0" velocity="1.0"/>
    <dynamics damping="1.5" friction="0.0"/>
  </joint>
  <joint name="wrist_spin" type="continuous">
    <parent link="slider"/>
    <child link="wrist"/>
    <origin xyz="0 0 0.1" rpy="0 0 0"/>
    <axis xyz="0 1 0"/>
    <limit effort="10.0" velocity="5.0"/>
    <mimic joint="shoulder" multiplier="-0.5" offset="0.25"/>
  </joint>
  <joint name="planar_xy" type="planar">
    <parent link="wrist"/>
    <child link="carriage"/>
    <origin xyz="0 0.05 0" rpy="0 0 0"/>
    <axis xyz="0 0 1"/>
  </joint>
  <joint name="prop_free" type="floating">
    <parent link="world"/>
    <child link="free_prop"/>
    <origin xyz="0 2.0 0.5" rpy="0 0 0"/>
  </joint>
</robot>"#;

#[test]
fn decodes_articulated_urdf_robot_cleanly() {
    let decoded = decode(ARTICULATED_ROBOT_URDF.as_bytes()).expect("decode");
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);

    let ir = decoded.ir();
    // Root assembly + 7 links (world, base, arm, slider, wrist, carriage, free_prop).
    assert_eq!(ir.model.product_definitions.len(), 8);
    assert_eq!(ir.model.occurrences.len(), 7);

    // Check `world` is grounded and `base` placement reflects Rz(pi/2) * (1, 0, 0).
    let root_id = &ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root definition")
        .id;
    let world_occ = occ_by_name(ir, "world");
    let scope = ir.design.scopes.iter().find(|s| s.definition == *root_id);
    assert_eq!(
        scope
            .and_then(|s| s.occurrences.get(&world_occ.id))
            .and_then(|o| o.grounded),
        Some(true)
    );

    // `arm` is at base (1,0,0) rotated +90 deg about Z, plus local (0.5, 0, 0.1) => (1.0, 0.5, 0.1) m.
    let arm_occ = occ_by_name(ir, "arm");
    let arm_pos = arm_occ.transform.unwrap().affine_rows().map(|r| r[3]);
    approx(arm_pos[0], 1_000.0, 1e-6, "arm.x");
    approx(arm_pos[1], 500.0, 1e-6, "arm.y");
    approx(arm_pos[2], 100.0, 1e-6, "arm.z");

    // Off-diagonal inertia tensor on `base`: ixx=0.2, iyy=0.3, ixy=0.02, izz=0.4 (kg*m^2)
    // Eigenvalues of [[0.2, 0.02], [0.02, 0.3]] are 0.25 +/- sqrt(0.0029).
    let base_occ = occ_by_name(ir, "base");
    let base_mp = ir
        .model
        .mass_properties
        .iter()
        .find(|mp| matches!(&mp.target.entity, PhysicsTarget::Occurrence { occurrence } if occurrence == &base_occ.id))
        .expect("base mass properties");
    approx(base_mp.mass.unwrap().get(), 4.0, 1e-12, "base mass");
    let com = base_mp.center_of_mass.unwrap().get();
    approx(com.z, 50.0, 1e-9, "base com.z (mm)");
    let mut moments: Vec<f64> = base_mp
        .inertia
        .as_ref()
        .unwrap()
        .moments
        .iter()
        .map(|m| m.get())
        .collect();
    moments.sort_by(f64::total_cmp);
    let disc = (0.0025_f64 + 0.0004).sqrt();
    let expected = [(0.25 - disc) * 1e6, (0.25 + disc) * 1e6, 0.4 * 1e6];
    for (got, exp) in moments.iter().zip(expected) {
        approx(*got, exp, 1e-3, "principal moment kg*mm^2");
    }
    assert!(
        base_mp.inertia.as_ref().unwrap().axes.is_some(),
        "off-diagonal inertia should rotate principal axes"
    );

    // Visual appearances and bindings (cobalt library + orange inline).
    assert_eq!(ir.model.appearances.len(), 2);
    assert_eq!(ir.model.appearance_bindings.len(), 3);
    assert!(ir
        .model
        .appearance_bindings
        .iter()
        .all(|b| matches!(b.target.entity, AppearanceTarget::Tessellation(_))));

    // Colliders: box (Cuboid), cylinder (ConvexHull + hidden tessellation), sphere (Sphere).
    assert_eq!(ir.model.colliders.len(), 3);
    assert!(ir
        .model
        .colliders
        .iter()
        .any(|c| matches!(c.shape, ColliderShape::Cuboid { .. })));
    assert!(ir
        .model
        .colliders
        .iter()
        .any(|c| matches!(c.shape, ColliderShape::Sphere { .. })));
    assert!(ir
        .model
        .colliders
        .iter()
        .any(|c| matches!(c.shape, ColliderShape::ConvexHull)));

    // Verify joint motions, default axis on `lift`, limits, damping, and mimic coupling.
    let (_, base_fixed) = joint_by_name(ir, "base_fixed");
    assert!(matches!(
        base_fixed.kind,
        JointKind::Motion {
            motion: JointMotion::Rigid,
            ..
        }
    ));

    let (_, shoulder) = joint_by_name(ir, "shoulder");
    match &shoulder.kind {
        JointKind::Motion {
            motion,
            limits,
            drives,
            ..
        } => {
            assert_eq!(*motion, JointMotion::Revolute { axis: FrameAxis::Z });
            assert_eq!(limits.len(), 1);
            assert_eq!(drives.len(), 1);
            approx(
                drives[0].damping.unwrap().get(),
                0.8 * 1_000_000.0,
                1e-6,
                "rotational damping kg*mm^2/(rad*s)",
            );
        }
        other => panic!("unexpected shoulder kind: {other:?}"),
    }

    let (_, lift) = joint_by_name(ir, "lift");
    match &lift.kind {
        JointKind::Motion {
            motion,
            limits,
            drives,
            ..
        } => {
            assert_eq!(*motion, JointMotion::Slider { axis: FrameAxis::Z });
            match &limits[0] {
                AxisLimits::Translation {
                    limits: Some(bounds),
                    ..
                } => {
                    let Some(Dimension::Literal(lo)) = bounds.min else {
                        panic!("missing min");
                    };
                    let Some(Dimension::Literal(hi)) = bounds.max else {
                        panic!("missing max");
                    };
                    approx(lo.get(), -50.0, 1e-9, "lift min mm");
                    approx(hi.get(), 250.0, 1e-9, "lift max mm");
                }
                other => panic!("unexpected lift limit: {other:?}"),
            }
            approx(
                drives[0].damping.unwrap().get(),
                1.5,
                1e-9,
                "translational damping",
            );
        }
        other => panic!("unexpected lift kind: {other:?}"),
    }
    // Default URDF axis is (1, 0, 0), so lift joint frame Z aligns with +X.
    let f_child_z = match &lift.connectors[1] {
        JointConnector::Frame(c) => *c.resolved.as_ref().unwrap().z_axis.as_raw(),
        other => panic!("unexpected connector: {other:?}"),
    };
    approx(f_child_z.x, 1.0, 1e-9, "default axis X -> frame Z.x");
    approx(f_child_z.y, 0.0, 1e-9, "default axis X -> frame Z.y");
    approx(f_child_z.z, 0.0, 1e-9, "default axis X -> frame Z.z");

    let (_, planar) = joint_by_name(ir, "planar_xy");
    assert!(matches!(
        planar.kind,
        JointKind::Motion {
            motion: JointMotion::Planar { axis: FrameAxis::Z },
            ..
        }
    ));

    let (_, mimic) = joint_by_name(ir, "mimic_wrist_spin_shoulder");
    match &mimic.kind {
        JointKind::Coupling {
            coupling: Coupling::Linear { ratio, offset, .. },
            ..
        } => {
            approx(ratio.get(), -0.5, 1e-12, "mimic ratio");
            approx(offset.get(), 0.25, 1e-12, "mimic offset");
        }
        other => panic!("unexpected mimic kind: {other:?}"),
    }

    // `floating` joint from `world` leaves `free_prop` articulated with joint: None.
    let free_occ = occ_by_name(ir, "free_prop");
    assert!(ir.model.articulations.iter().any(|a| {
        matches!(&a.root.entity, PhysicsTarget::Occurrence { occurrence } if occurrence == &free_occ.id)
            && a.joint.is_none()
    }));
}

#[test]
fn rpy_matches_mechanism_pose_roll_pitch_yaw() {
    for rpy in [
        [0.0, 0.0, 0.0],
        [0.4, -0.25, 1.1],
        [-0.7, 0.6, -2.1],
        [0.0, FRAC_PI_2, 0.3],
    ] {
        let q = math::quat_from_rpy(rpy).expect("quat_from_rpy");
        let p = RobotPose {
            position: [0.0; 3],
            rotation: q,
        };
        let back = p.roll_pitch_yaw();
        let q_back = math::quat_from_rpy(back).expect("quat_from_rpy back");
        let dot: f64 = q.iter().zip(q_back.iter()).map(|(a, b)| a * b).sum();
        approx(dot.abs(), 1.0, 1e-12, "quaternion round-trip");
    }
}

fn build_primitive_robot_ir() -> CadIr {
    let mut ir = CadIr::empty();
    let root_id = crate::ids::root_definition();
    let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.source_name = Some("rt_robot".to_owned());

    let mk_part = |ir: &mut CadIr, idx: usize, name: &str, pos_mm: [f64; 3], mass: f64| {
        let def_id = crate::ids::link_definition(idx, name);
        let occ_id = crate::ids::occurrence(idx, name);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        def.source_name = Some(name.to_owned());
        ir.model.product_definitions.push(def);

        let tf = Transform::affine([
            [1.0, 0.0, 0.0, pos_mm[0]],
            [0.0, 1.0, 0.0, pos_mm[1]],
            [0.0, 0.0, 1.0, pos_mm[2]],
        ])
        .unwrap();
        let mut occ = Occurrence::new(occ_id.clone(), def_id.clone(), Some(tf));
        occ.name = Some(name.to_owned());
        ir.model.occurrences.push(occ);

        let mut mp = MassProperties::new(
            crate::ids::mass_properties(idx, name),
            PhysicsTarget::Occurrence {
                occurrence: occ_id.clone(),
            }
            .into(),
        );
        mp.mass = PositiveReal::new(mass);
        mp.center_of_mass = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0));
        let i = NonNegativeReal::new(0.05 * 1e6).unwrap();
        mp.inertia = Some(PrincipalInertia::new([i, i, i]));
        ir.model.mass_properties.push(mp);

        ir.model.rigid_bodies.push(RigidBody::new(
            crate::ids::rigid_body(idx, name),
            PhysicsTarget::Occurrence {
                occurrence: occ_id.clone(),
            }
            .into(),
            false,
            true,
            false,
        ));
        (def_id, occ_id)
    };

    let (base_def, base_occ) = mk_part(&mut ir, 0, "base", [0.0, 0.0, 0.0], 5.0);
    let (arm_def, arm_occ) = mk_part(&mut ir, 1, "arm", [500.0, 0.0, 0.0], 2.0);
    let (hand_def, hand_occ) = mk_part(&mut ir, 2, "hand", [900.0, 0.0, 0.0], 1.0);

    root_def.occurrences = vec![base_occ.clone(), arm_occ.clone(), hand_occ.clone()];
    ir.model.product_definitions.insert(0, root_def);

    // Colliders on base (box) and arm (sphere), plus visual/sphere on hand.
    ir.model.colliders.push(Collider::new(
        crate::ids::collider(0, "base_box"),
        PhysicsTarget::Definition {
            definition: base_def,
        }
        .into(),
        ColliderShape::Cuboid {
            placement: Transform::identity(),
            size: [
                PositiveReal::new(200.0).unwrap(),
                PositiveReal::new(200.0).unwrap(),
                PositiveReal::new(100.0).unwrap(),
            ],
        },
        true,
    ));
    ir.model.colliders.push(Collider::new(
        crate::ids::collider(1, "arm_ball"),
        PhysicsTarget::Definition {
            definition: arm_def,
        }
        .into(),
        ColliderShape::Sphere {
            center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            radius: PositiveReal::new(60.0).unwrap(),
        },
        true,
    ));
    ir.model.colliders.push(Collider::new(
        crate::ids::collider(2, "hand_ball"),
        PhysicsTarget::Definition {
            definition: hand_def,
        }
        .into(),
        ColliderShape::Sphere {
            center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            radius: PositiveReal::new(40.0).unwrap(),
        },
        true,
    ));

    // Ground `base` and connect `arm` via revolute (with limits & damping) and `hand` via mimic revolute.
    ir.scope_entry(&root_id)
        .occurrences
        .entry(base_occ.clone())
        .or_default()
        .grounded = Some(true);

    let conn = |occ: &cadmpeg_ir::ids::OccurrenceId, x: f64| {
        let path: OccurrencePath = [occ.clone()].into_iter().collect();
        let tf = Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        JointConnector::on_component(Some(path), Anchor::Current, tf)
    };

    let f_hinge = crate::ids::feature("hinge");
    let hinge = Joint::new(
        [conn(&base_occ, 500.0), conn(&arm_occ, 0.0)],
        JointKind::Motion {
            motion: JointMotion::Revolute { axis: FrameAxis::Z },
            axes: None,
            offset: JointOffset::new(),
            limits: vec![AxisLimits::Rotation {
                axis: FrameAxis::Z,
                limits: Bounds::literal(Angle::new(-1.0), Angle::new(1.5))
                    .ok()
                    .flatten(),
                rest: None,
            }],
            drives: vec![JointDrive {
                target_position: FiniteReal::new(0.0),
                target_velocity: FiniteReal::new(0.0),
                stiffness: NonNegativeReal::new(0.0),
                damping: NonNegativeReal::new(2.0 * 1e6),
                max_force: None,
                ..JointDrive::new(DriveAxis::Rotation { axis: FrameAxis::Z }, DriveMode::Force)
            }],
        },
    );
    let mut feat1 = Feature::new(
        f_hinge.clone(),
        FeatureDefinition::new(FeatureOperation::Joint(Box::new(hinge))),
    );
    feat1.name = Some("hinge".to_owned());

    let f_wrist = crate::ids::feature("wrist");
    let wrist = Joint::new(
        [conn(&arm_occ, 400.0), conn(&hand_occ, 0.0)],
        JointKind::Motion {
            motion: JointMotion::Revolute { axis: FrameAxis::Z },
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        },
    );
    let mut feat2 = Feature::new(
        f_wrist.clone(),
        FeatureDefinition::new(FeatureOperation::Joint(Box::new(wrist))),
    );
    feat2.name = Some("wrist".to_owned());

    let f_mimic = crate::ids::feature("mimic");
    let sel = Selection::named(
        Anchor::Current,
        vec![
            Picked::new(PickTarget::Feature(f_hinge)),
            Picked::new(PickTarget::Feature(f_wrist)),
        ],
    )
    .unwrap();
    let mimic = Joint::new(
        [
            JointConnector::on_component(None, Anchor::Current, Transform::identity()),
            JointConnector::on_component(None, Anchor::Current, Transform::identity()),
        ],
        JointKind::Coupling {
            coupling: Coupling::Linear {
                axes: [
                    DriveAxis::Rotation { axis: FrameAxis::Z },
                    DriveAxis::Rotation { axis: FrameAxis::Z },
                ],
                ratio: FiniteReal::new(-0.5).unwrap(),
                offset: FiniteReal::new(0.1).unwrap(),
            },
            joints: Some(sel),
        },
    );
    let mut feat3 = Feature::new(
        f_mimic,
        FeatureDefinition::new(FeatureOperation::Joint(Box::new(mimic))),
    );
    feat3.name = Some("mimic".to_owned());

    ir.add_scope_group(
        &root_id,
        crate::ids::container("joints"),
        vec![feat1, feat2, feat3],
    );
    ir.model.articulations.push(Articulation {
        id: crate::ids::articulation(0, "base"),
        root: PhysicsTarget::Occurrence {
            occurrence: base_occ,
        }
        .into(),
        joint: None,
    });
    ir.finalize();
    ir
}

#[test]
fn writer_to_reader_round_trips_primitives_joints_masses_and_mimic() {
    let ir = build_primitive_robot_ir();
    let plan = Encoder::plan(&UrdfCodec, EncodeInput::new(&ir, None)).expect("plan");
    let mut model_bytes = Vec::new();
    plan.write_each(|output, bytes| {
        if output.name.is_none() {
            model_bytes = bytes.to_vec();
        }
        Ok(())
    })
    .expect("write");

    let decoded = decode(&model_bytes).expect("decode round-trip");
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected round-trip losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);

    let rt = decoded.ir();
    // Poses in mm.
    let arm_pos = occ_by_name(rt, "arm").transform.unwrap().affine_rows();
    approx(arm_pos[0][3], 500.0, 1e-6, "rt arm.x");
    let hand_pos = occ_by_name(rt, "hand").transform.unwrap().affine_rows();
    approx(hand_pos[0][3], 900.0, 1e-6, "rt hand.x");

    // Colliders preserved (1 cuboid + 2 spheres).
    assert_eq!(rt.model.colliders.len(), 3);
    assert_eq!(
        rt.model
            .colliders
            .iter()
            .filter(|c| matches!(c.shape, ColliderShape::Cuboid { .. }))
            .count(),
        1
    );
    assert_eq!(
        rt.model
            .colliders
            .iter()
            .filter(|c| matches!(c.shape, ColliderShape::Sphere { .. }))
            .count(),
        2
    );

    // Masses preserved.
    let mass_of = |name: &str| {
        let occ = occ_by_name(rt, name);
        rt.model
            .mass_properties
            .iter()
            .find(|mp| matches!(&mp.target.entity, PhysicsTarget::Occurrence { occurrence } if occurrence == &occ.id))
            .unwrap()
            .mass
            .unwrap()
            .get()
    };
    approx(mass_of("base"), 5.0, 1e-9, "base mass");
    approx(mass_of("arm"), 2.0, 1e-9, "arm mass");
    approx(mass_of("hand"), 1.0, 1e-9, "hand mass");

    // Revolute limits & damping preserved.
    let (_, hinge) = joint_by_name(rt, "hinge");
    match &hinge.kind {
        JointKind::Motion {
            motion,
            limits,
            drives,
            ..
        } => {
            assert_eq!(*motion, JointMotion::Revolute { axis: FrameAxis::Z });
            assert_eq!(limits.len(), 1);
            approx(
                drives[0].damping.unwrap().get(),
                2.0 * 1e6,
                1e-3,
                "hinge damping",
            );
        }
        other => panic!("unexpected hinge kind: {other:?}"),
    }

    // Mimic coupling preserved.
    let has_mimic = rt.design.features.iter().any(|f| {
        matches!(
            &f.definition.operation,
            FeatureOperation::Joint(j)
                if matches!(
                    &j.kind,
                    JointKind::Coupling {
                        coupling: Coupling::Linear { ratio, offset, .. },
                        ..
                    } if (ratio.get() + 0.5).abs() < 1e-9 && (offset.get() - 0.1).abs() < 1e-9
                )
        )
    });
    assert!(
        has_mimic,
        "round-tripped URDF should preserve mimic coupling"
    );

    // `two_cubes` writes external STL meshes, so reader reports honest `mesh.external-not-read`.
    let cubes_ir = two_cubes();
    let cubes_plan = Encoder::plan(&UrdfCodec, EncodeInput::new(&cubes_ir, None)).expect("plan");
    let mut cubes_xml = Vec::new();
    cubes_plan
        .write_each(|output, bytes| {
            if output.name.is_none() {
                cubes_xml = bytes.to_vec();
            }
            Ok(())
        })
        .expect("write");
    let cubes_decoded = decode(&cubes_xml).expect("decode two_cubes urdf");
    assert_clean_check(&cubes_decoded);
    assert!(
        loss_codes(&cubes_decoded)
            .iter()
            .any(|c| c == "mesh.external-not-read"),
        "expected mesh.external-not-read for external STL meshes"
    );
    assert!(cubes_decoded.ir().model.tessellations.is_empty());
}

#[test]
fn reports_honest_losses_for_external_assets_and_unsupported_elements() {
    let xml = br#"<robot name="losses_demo">
      <material name="tex_mat">
        <texture filename="package://demo_pkg/textures/paint.png"/>
      </material>
      <link name="base">
        <visual>
          <geometry>
            <mesh filename="package://demo_pkg/meshes/base.stl" scale="1 2 3"/>
          </geometry>
          <material name="tex_mat"/>
        </visual>
        <visual>
          <geometry>
            <capsule radius="0.05" length="0.2"/>
          </geometry>
        </visual>
        <visual>
          <geometry>
            <sphere radius="0.05"/>
          </geometry>
          <material name="missing_mat"/>
        </visual>
      </link>
      <gazebo reference="base"/>
      <transmission name="t1"/>
    </robot>"#;
    let decoded = decode(xml).expect("decode");
    assert_clean_check(&decoded);
    let codes = loss_codes(&decoded);
    assert!(
        codes.contains(&"mesh.external-not-read".to_owned()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&"texture.external-not-read".to_owned()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&"element.unsupported".to_owned()),
        "{codes:?}"
    );
    assert!(codes.contains(&"attribute.invalid".to_owned()), "{codes:?}");
    // External mesh must not fabricate tessellation geometry.
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
}

#[test]
fn rejects_cycles_missing_links_and_bad_attributes_cleanly() {
    let cyclic = br#"<robot name="bad_graph">
      <link name="a"/>
      <link name="b"/>
      <link name="c"/>
      <joint name="j_ab" type="fixed"><parent link="a"/><child link="b"/></joint>
      <joint name="j_bc" type="fixed"><parent link="b"/><child link="c"/></joint>
      <joint name="j_ca" type="fixed"><parent link="c"/><child link="a"/></joint>
      <joint name="j_miss" type="fixed"><parent link="nope"/><child link="a"/></joint>
      <joint name="j_self" type="fixed"><parent link="a"/><child link="a"/></joint>
      <joint name="j_bad_rpy" type="revolute">
        <parent link="a"/>
        <child link="b"/>
        <origin xyz="0 0 0" rpy="bad val 0"/>
        <axis xyz="0 0 0"/>
        <limit lower="2.0" upper="1.0"/>
      </joint>
    </robot>"#;
    let decoded = decode(cyclic).expect("decode cyclic");
    assert_clean_check(&decoded);
    let codes = loss_codes(&decoded);
    assert!(codes.contains(&"graph.invalid".to_owned()), "{codes:?}");

    let malformed = b"<robot name=\"broken\"><link name=\"a\">";
    assert!(matches!(
        decode(malformed),
        Err(DecodeFailure::Codec(CodecError::Malformed { .. }))
    ));

    let bad_attrs = br#"<robot name="bad_attrs">
      <link name="a">
        <visual>
          <geometry><box size="-1 1 1"/></geometry>
        </visual>
      </link>
      <link name="b"/>
      <joint name="j" type="revolute">
        <parent link="a"/>
        <child link="b"/>
        <origin rpy="oops"/>
        <axis xyz="0 0 0"/>
        <limit lower="3" upper="1"/>
      </joint>
    </robot>"#;
    let decoded_bad = decode(bad_attrs).expect("decode bad_attrs");
    assert_clean_check(&decoded_bad);
    assert!(
        loss_codes(&decoded_bad).contains(&"attribute.invalid".to_owned()),
        "{:?}",
        loss_codes(&decoded_bad)
    );
}
