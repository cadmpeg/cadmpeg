// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for the `MuJoCo` MJCF XML reader.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Coupling, JointKind, JointMotion};
use cadmpeg_ir::physics::ColliderShape;
use cadmpeg_ir::report::Severity;
use cadmpeg_test_support::assembly::two_cubes;

use crate::MjcfCodec;

fn decode(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    MjcfCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default())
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

const ROBOT_ARM_MJCF: &str = r#"<mujoco model="demo_arm">
  <compiler angle="degree" eulerseq="xyz" coordinate="local" autolimits="true"/>
  <option gravity="0 0 -9.81"/>
  <default>
    <joint damping="0.4" armature="0.02"/>
    <geom friction="0.6 0.005 0.0001"/>
    <default class="arm_link">
      <geom contype="1" conaffinity="1" rgba="0.2 0.4 0.8 1.0"/>
      <joint frictionloss="0.1"/>
      <default class="wrist">
        <joint damping="0.1"/>
      </default>
    </default>
  </default>
  <asset>
    <material name="steel" rgba="0.7 0.72 0.75 1.0" specular="0.8" shininess="0.5" reflectance="0.1"/>
    <mesh name="wedge" scale="1 1 2" vertex="0 0 0  0.1 0 0  0 0.1 0  0 0 0.1" face="0 2 1  0 1 3  1 2 3  0 3 2"/>
  </asset>
  <worldbody>
    <geom name="floor" type="plane" size="5 5 0.1" material="steel"/>
    <body name="base" pos="0 0 0.1" childclass="arm_link">
      <inertial pos="0 0 0.05" mass="5.0" fullinertia="0.2 0.3 0.4 0.01 0.0 0.0"/>
      <geom name="base_box" type="box" size="0.1 0.1 0.05" material="steel"/>
      <body name="link1" pos="0 0 0.2" quat="1 0 0 0">
        <joint name="j_shoulder" type="hinge" pos="0 0 0" axis="0 0 1" range="-90 90" ref="15"/>
        <inertial pos="0 0 0.15" mass="2.0" diaginertia="0.05 0.05 0.02"/>
        <geom name="link1_cap" type="capsule" fromto="0 0 0  0 0 0.3" size="0.04"/>
        <body name="link2" pos="0 0 0.3" euler="0 90 0">
          <joint name="j_lift" type="slide" pos="0 0 0" axis="0 0 1" range="-0.1 0.2" stiffness="10"/>
          <inertial pos="0 0 0.1" mass="1.5" diaginertia="0.02 0.02 0.01"/>
          <geom name="link2_cyl" type="cylinder" size="0.03 0.1" group="0"/>
          <geom name="link2_ball" type="sphere" pos="0 0 0.1" size="0.04" rgba="0.9 0.2 0.2 1.0"/>
          <geom name="link2_wedge" type="mesh" mesh="wedge" pos="0.05 0 0"/>
          <body name="link3" pos="0.1 0 0" axisangle="1 0 0 90" childclass="wrist">
            <joint name="j_wrist" type="hinge" axis="0 1 0" range="-45 45"/>
            <inertial pos="0 0 0" mass="0.5" diaginertia="0.005 0.005 0.005"/>
            <geom name="link3_ell" type="ellipsoid" size="0.03 0.02 0.04" contype="0" conaffinity="0" group="3"/>
            <body name="link4" pos="0 0.1 0" xyaxes="0 1 0  -1 0 0">
              <joint name="j_ball" type="ball"/>
              <inertial pos="0 0 0" mass="0.2" diaginertia="0.001 0.001 0.001"/>
              <geom name="tip_box" type="box" fromto="0 0 0  0 0 0.08" size="0.02 0.02"/>
              <body name="link5" pos="0 0 0.08" zaxis="1 0 0">
                <inertial pos="0 0 0" mass="0.1" diaginertia="0.0005 0.0005 0.0005"/>
              </body>
            </body>
          </body>
        </body>
      </body>
    </body>
  </worldbody>
  <equality>
    <joint joint1="j_wrist" joint2="j_shoulder" polycoef="0 0.5 0 0 0"/>
  </equality>
  <actuator>
    <position name="act_shoulder" joint="j_shoulder" kp="50" kv="5" forcerange="-20 20"/>
    <velocity name="act_lift" joint="j_lift" kv="12" forcerange="-100 100"/>
    <general name="act_wrist" joint="j_wrist" gainprm="10" biastype="affine" biasprm="0.5 -10 -2" forcerange="-15 15"/>
    <motor name="act_motor" joint="j_wrist" gear="2.0" ctrlrange="-5 5"/>
  </actuator>
  <keyframe>
    <key name="initial" ctrl="0.25 0.5 0.1 0.0"/>
  </keyframe>
</mujoco>"#;

#[test]
fn decodes_articulated_robot_arm_cleanly() {
    let decoded = decode(ROBOT_ARM_MJCF.as_bytes()).expect("decode robot arm");
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);

    let ir = decoded.ir();
    assert_eq!(ir.model.physics_scenes.len(), 1);
    let scene = &ir.model.physics_scenes[0];
    assert!(
        (scene.gravity_magnitude.unwrap().get() - 9_810.0).abs() < 1e-6,
        "gravity should be converted to mm/s²"
    );

    // 1 root assembly + 6 bodies.
    assert_eq!(ir.model.product_definitions.len(), 7);
    assert_eq!(ir.model.occurrences.len(), 6);
    assert_eq!(ir.model.mass_properties.len(), 6);
    // 5 moving bodies (link1..link5); base is static child of worldbody.
    assert_eq!(ir.model.rigid_bodies.len(), 5);

    // Verify fullinertia on base converted to kg·mm² with rotated principal axes.
    let base_mp = ir
        .model
        .mass_properties
        .iter()
        .find(|mp| mp.mass.is_some_and(|m| (m.get() - 5.0).abs() < 1e-9))
        .expect("base mass properties");
    let inertia = base_mp.inertia.as_ref().expect("base inertia");
    assert!(
        inertia.axes.is_some(),
        "fullinertia with off-diagonal ixy should produce principal axes"
    );
    let trace_mm2: f64 = inertia.moments.iter().map(|m| m.get()).sum();
    assert!((trace_mm2 - 0.9 * 1e6).abs() < 1e-3, "trace={trace_mm2}");

    // Verify base world placement in mm (z = 0.1 m -> 100 mm).
    let base_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("base"))
        .expect("base occ");
    assert!((base_occ.transform.unwrap().translation().get().z - 100.0).abs() < 1e-6);

    // Verify link1 world placement in mm (z = 0.3 m -> 300 mm).
    let link1_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("link1"))
        .expect("link1 occ");
    assert!((link1_occ.transform.unwrap().translation().get().z - 300.0).abs() < 1e-6);

    // Verify appearances (steel + inline rgba) and explicit material overriding default rgba.
    let steel = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("steel"))
        .expect("steel appearance");
    assert!(ir
        .model
        .appearance_bindings
        .iter()
        .any(|b| b.appearance == steel.id));
    assert!(!ir.model.appearance_bindings.is_empty());

    assert!(decoded.report().geometry_transferred());

    // Verify inline mesh wedge scale (z scaled by 2 -> 200 mm).
    let wedge = ir
        .model
        .tessellations
        .iter()
        .find(|t| match &t.of {
            cadmpeg_ir::tessellation::Meshed::Definition { name, .. } => {
                name.as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some("wedge")
            }
            _ => false,
        })
        .expect("wedge tessellation");
    let max_z = match wedge.mesh() {
        cadmpeg_ir::tessellation::TessellationMesh::List { vertices, .. } => vertices
            .iter()
            .map(|p| p.get().z)
            .fold(f64::NEG_INFINITY, f64::max),
        _ => panic!("expected list mesh"),
    };
    assert!((max_z - 200.0).abs() < 1e-6, "max_z={max_z}");

    // Verify collider primitives (box, capsule fromto, sphere, tip box fromto).
    assert!(ir
        .model
        .colliders
        .iter()
        .any(|c| matches!(c.shape, ColliderShape::Capsule { .. })));
    assert!(ir
        .model
        .colliders
        .iter()
        .any(|c| matches!(c.shape, ColliderShape::Sphere { .. })));
    assert!(ir
        .model
        .colliders
        .iter()
        .any(|c| matches!(c.shape, ColliderShape::Cuboid { .. })));
    // Ellipsoid had contype=0 conaffinity=0 -> disabled collider.
    assert!(ir.model.colliders.iter().any(|c| !c.enabled));

    // Verify joints: hinge (with degree->radian limits & ref), slide (m->mm), ball, rigid, coupling.
    let mut saw_hinge = false;
    let mut saw_slide = false;
    let mut saw_ball = false;
    let mut saw_rigid = false;
    let mut saw_coupling = false;
    for feature in &ir.design.features {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            continue;
        };
        match &joint.kind {
            JointKind::Motion {
                motion,
                limits,
                drives,
                ..
            } => match motion {
                JointMotion::Revolute { .. } if feature.name.as_deref() == Some("j_shoulder") => {
                    saw_hinge = true;
                    let Some(AxisLimits::Rotation {
                        limits: Some(b),
                        rest: Some(rest),
                        ..
                    }) = limits.first()
                    else {
                        panic!("expected rotation limits and rest on j_shoulder");
                    };
                    let (
                        Some(cadmpeg_ir::design::dimension::Dimension::Literal(lo)),
                        Some(cadmpeg_ir::design::dimension::Dimension::Literal(hi)),
                    ) = (&b.min, &b.max)
                    else {
                        panic!("expected literal bounds on j_shoulder");
                    };
                    assert!((lo.get() - (-90.0_f64).to_radians()).abs() < 1e-9);
                    assert!((hi.get() - 90.0_f64.to_radians()).abs() < 1e-9);
                    let cadmpeg_ir::design::dimension::Dimension::Literal(r) = rest else {
                        panic!("expected literal rest");
                    };
                    assert!((r.get() - 15.0_f64.to_radians()).abs() < 1e-9);
                    // Verify default inheritance of damping/armature/frictionloss.
                    assert!(joint
                        .native_options
                        .keys()
                        .any(|k| k.as_str() == "mjcf:damping"));
                    assert!(joint
                        .native_options
                        .keys()
                        .any(|k| k.as_str() == "mjcf:armature"));
                    assert!(joint
                        .native_options
                        .keys()
                        .any(|k| k.as_str() == "mjcf:frictionloss"));
                    // Verify actuator converted to CADIR units (kp=50 -> 50e6).
                    assert_eq!(drives.len(), 1);
                    assert!((drives[0].stiffness.unwrap().get() - 50e6).abs() < 1e-3);
                    assert!((drives[0].damping.unwrap().get() - 5e6).abs() < 1e-3);
                    assert!((drives[0].target_position.unwrap().get() - 0.25).abs() < 1e-9);
                    assert!((drives[0].max_force.unwrap().get() - 20e6).abs() < 1e-3);
                }
                JointMotion::Revolute { .. } if feature.name.as_deref() == Some("j_wrist") => {
                    // Wrist inherited damping=0.1 from nested `wrist` class.
                    let damp = joint
                        .native_options
                        .iter()
                        .find(|(k, _)| k.as_str() == "mjcf:damping")
                        .expect("wrist damping");
                    let cadmpeg_ir::design::options::NativeOption::Real(
                        cadmpeg_ir::design::dimension::Dimension::Literal(val),
                    ) = damp.1
                    else {
                        panic!("expected real damping");
                    };
                    assert!((val.get() - 0.1).abs() < 1e-9);
                    assert_eq!(drives.len(), 2);
                }
                JointMotion::Slider { .. } => {
                    saw_slide = true;
                    let Some(AxisLimits::Translation {
                        limits: Some(b), ..
                    }) = limits.first()
                    else {
                        panic!("expected translation limits on j_lift");
                    };
                    let (
                        Some(cadmpeg_ir::design::dimension::Dimension::Literal(lo)),
                        Some(cadmpeg_ir::design::dimension::Dimension::Literal(hi)),
                    ) = (&b.min, &b.max)
                    else {
                        panic!("expected literal slide bounds");
                    };
                    assert!((lo.get() - (-100.0)).abs() < 1e-6);
                    assert!((hi.get() - 200.0).abs() < 1e-6);
                    assert_eq!(drives.len(), 1);
                    assert!((drives[0].damping.unwrap().get() - 12.0).abs() < 1e-9);
                    assert!((drives[0].target_velocity.unwrap().get() - 500.0).abs() < 1e-6);
                    assert!((drives[0].max_force.unwrap().get() - 100_000.0).abs() < 1e-3);
                }
                JointMotion::Ball => saw_ball = true,
                JointMotion::Rigid => saw_rigid = true,
                _ => {}
            },
            JointKind::Coupling {
                coupling: Coupling::Linear { ratio, offset, .. },
                joints: Some(_),
            } => {
                saw_coupling = true;
                assert!((ratio.get() - 0.5).abs() < 1e-9);
                // ref1=0, c0=0, c1=0.5, ref2=15 deg -> offset = -0.5 * 15 deg
                let expected = -0.5 * 15.0_f64.to_radians();
                assert!((offset.get() - expected).abs() < 1e-9);
            }
            _ => {}
        }
    }
    assert!(saw_hinge && saw_slide && saw_ball && saw_rigid && saw_coupling);
}

#[test]
fn round_trips_two_cubes_through_writer_and_reader_cleanly() {
    let ir = two_cubes();
    let plan = Encoder::plan(&MjcfCodec, EncodeInput::new(&ir, None)).expect("plan");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    let decoded = decode(&bytes).expect("decode written mjcf");
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);
    assert_eq!(decoded.ir().model.occurrences.len(), 1);
    assert_eq!(decoded.ir().model.tessellations.len(), 2);
}

#[test]
fn round_trips_writer_output_for_articulated_model() {
    let decoded_a = decode(ROBOT_ARM_MJCF.as_bytes()).expect("decode a");
    let plan = Encoder::plan(&MjcfCodec, EncodeInput::new(decoded_a.ir(), None)).expect("re-plan");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("re-write");
    let decoded_b = decode(&bytes).expect("decode b");
    assert_clean_check(&decoded_b);
    assert_eq!(decoded_b.ir().model.occurrences.len(), 6);
    assert!(decoded_b
        .report()
        .losses
        .iter()
        .all(|l| l.code.local_code() != "model.decode-pending"));
}

#[test]
fn respects_global_coordinates_and_radian_compiler_flags() {
    let xml = r#"<mujoco model="global_test">
      <compiler angle="radian" coordinate="global" autolimits="false"/>
      <worldbody>
        <body name="p" pos="1 0 0">
          <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/>
          <body name="c" pos="2 0 0">
            <joint name="j" type="hinge" axis="0 0 1" range="-1 1"/>
            <inertial pos="0 0 0" mass="1" diaginertia="1 1 1"/>
          </body>
        </body>
      </worldbody>
    </mujoco>"#;
    let decoded = decode(xml.as_bytes()).expect("decode");
    assert_clean_check(&decoded);
    assert!(decoded.report().losses.is_empty());
    let c_occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("c"))
        .expect("c occ");
    // In global coordinates, pos="2 0 0" means 2000 mm in world frame.
    assert!((c_occ.transform.unwrap().translation().get().x - 2_000.0).abs() < 1e-6);
    // With autolimits="false" and no limited="true", range should not enforce limits.
    let j = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("j"))
        .expect("j feature");
    let FeatureOperation::Joint(joint) = &j.definition.operation else {
        panic!("expected joint");
    };
    let JointKind::Motion { limits, .. } = &joint.kind else {
        panic!("expected motion");
    };
    assert!(limits.is_empty());
}

#[test]
fn reports_honest_losses_for_unsupported_constructs() {
    let xml = r#"<mujoco model="losses_test">
      <include file="missing.xml"/>
      <asset>
        <mesh name="ext" file="part.stl"/>
      </asset>
      <worldbody>
        <geom name="hf" type="hfield" size="1 1 1"/>
        <geom name="ext_g" type="mesh" mesh="ext"/>
        <geom name="bad" type="sphere" size="0.1" pos="not_a_number"/>
      </worldbody>
      <equality>
        <connect body1="a" body2="b" anchor="0 0 0"/>
      </equality>
      <tendon>
        <spatial name="unsupported_rope"/>
      </tendon>
      <sensor/>
      <contact>
        <unknown geom1="a" geom2="b"/>
      </contact>
    </mujoco>"#;
    let decoded = decode(xml.as_bytes()).expect("decode with losses");
    let codes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.local_code())
        .collect();
    for expected in [
        "include.not-followed",
        "mesh.external-not-read",
        "geom.unsupported",
        "attribute.invalid",
        "equality.unsupported",
        "element.unsupported",
    ] {
        assert!(
            codes.contains(&expected),
            "missing loss code {expected} in {codes:?}"
        );
    }
    assert!(!codes.contains(&"model.decode-pending"));
}

#[test]
fn rejects_malformed_xml() {
    let err = decode(b"<mujoco><worldbody><body></mujoco>");
    assert!(err.is_err());
}
