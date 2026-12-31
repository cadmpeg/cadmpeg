// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 2 MJCF decoding: `inertiafromgeom`,
//! closed-loop `<weld>` / `<connect>` constraints, `<camera>` saved views,
//! `<site>` datum frames, material bindings, `<tendon><fixed>`, `<contact>`,
//! and `<sensor>` metadata.

use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::shared::{JointKind, JointMotion};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::views::ViewProjection;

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

fn find_mp<'a>(
    decoded: &'a DecodeResult,
    body_name: &str,
) -> &'a cadmpeg_ir::physics::MassProperties {
    let occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some(body_name))
        .unwrap_or_else(|| panic!("missing occurrence {body_name}"));
    decoded
        .ir()
        .model
        .mass_properties
        .iter()
        .find(|mp| match &mp.target.entity {
            cadmpeg_ir::physics::PhysicsTarget::Occurrence { occurrence } => occurrence == &occ.id,
            _ => false,
        })
        .unwrap_or_else(|| panic!("missing mass properties for {body_name}"))
}

#[test]
fn inertiafromgeom_computes_exact_analytic_primitives_and_mesh() {
    // Unit-ish box (0.2 x 0.4 x 0.6 m), sphere (r=0.1), cylinder (r=0.1, h=0.2),
    // capsule (r=0.1, h=0.2), ellipsoid (0.1, 0.2, 0.3), and closed cube mesh (side 0.2 m).
    let xml = r#"<mujoco model="inertia_primitives">
      <compiler inertiafromgeom="auto" inertiagrouprange="0 2"/>
      <default>
        <geom density="1000"/>
      </default>
      <asset>
        <mesh name="unit_cube"
          vertex="-0.1 -0.1 -0.1  0.1 -0.1 -0.1  0.1 0.1 -0.1  -0.1 0.1 -0.1
                  -0.1 -0.1  0.1  0.1 -0.1  0.1  0.1 0.1  0.1  -0.1 0.1  0.1"
          face="0 2 1  0 3 2  4 5 6  4 6 7  0 1 5  0 5 4  2 3 7  2 7 6  0 4 7  0 7 3  1 2 6  1 6 5"/>
      </asset>
      <worldbody>
        <body name="b_box">
          <geom type="box" size="0.1 0.2 0.3"/>
          <geom type="sphere" size="5.0" group="3"/>
        </body>
        <body name="b_sphere">
          <geom type="sphere" size="0.1"/>
        </body>
        <body name="b_cyl">
          <geom type="cylinder" size="0.1 0.2"/>
        </body>
        <body name="b_cap">
          <geom type="capsule" fromto="0 0 -0.2  0 0 0.2" size="0.1"/>
        </body>
        <body name="b_ell">
          <geom type="ellipsoid" size="0.1 0.2 0.3" mass="2.0"/>
        </body>
        <body name="b_mesh">
          <geom type="mesh" mesh="unit_cube"/>
        </body>
        <body name="b_explicit">
          <inertial pos="0 0 0" mass="99.0" diaginertia="1 2 3"/>
          <geom type="box" size="0.1 0.1 0.1"/>
        </body>
      </worldbody>
    </mujoco>"#;

    let decoded = decode(xml.as_bytes()).expect("decode");
    assert!(
        decoded.report().losses.is_empty(),
        "losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);

    // Box: V = 0.2*0.4*0.6 = 0.048 m^3, m = 48 kg. Group 3 sphere ignored.
    let mp_box = find_mp(&decoded, "b_box");
    assert!((mp_box.mass.unwrap().get() - 48.0).abs() < 1e-9);
    let mut m_box: Vec<f64> = mp_box
        .inertia
        .as_ref()
        .unwrap()
        .moments
        .iter()
        .map(|v| v.get() / 1e6)
        .collect();
    m_box.sort_by(f64::total_cmp);
    // I = m*(a^2+b^2)/12 -> 48*(0.04+0.16)/12=0.8, 48*(0.04+0.36)/12=1.6, 48*(0.16+0.36)/12=2.08
    assert!((m_box[0] - 0.8).abs() < 1e-9);
    assert!((m_box[1] - 1.6).abs() < 1e-9);
    assert!((m_box[2] - 2.08).abs() < 1e-9);

    // Sphere: V = 4/3 * pi * 0.001, m = rho * V, I = 0.4 * m * r^2
    let mp_sph = find_mp(&decoded, "b_sphere");
    let m_sph_exp = (4.0 / 3.0) * PI * 0.1_f64.powi(3) * 1_000.0;
    assert!((mp_sph.mass.unwrap().get() - m_sph_exp).abs() < 1e-9);
    let i_sph_exp = 0.4 * m_sph_exp * 0.01 * 1e6;
    for m in mp_sph.inertia.as_ref().unwrap().moments {
        assert!((m.get() - i_sph_exp).abs() < 1e-3);
    }

    // Cylinder: V = pi * 0.01 * 0.4, m = rho * V, I_z = 0.5*m*r^2, I_xy = m*(3r^2 + L^2)/12
    let mp_cyl = find_mp(&decoded, "b_cyl");
    let m_cyl_exp = PI * 0.01 * 0.4 * 1_000.0;
    assert!((mp_cyl.mass.unwrap().get() - m_cyl_exp).abs() < 1e-9);
    let mut cyl_m: Vec<f64> = mp_cyl
        .inertia
        .as_ref()
        .unwrap()
        .moments
        .iter()
        .map(|v| v.get() / 1e6)
        .collect();
    cyl_m.sort_by(f64::total_cmp);
    assert!((cyl_m[0] - 0.5 * m_cyl_exp * 0.01).abs() < 1e-9);
    assert!((cyl_m[1] - m_cyl_exp * (0.03 + 0.16) / 12.0).abs() < 1e-9);

    // Capsule: exact cylinder + two hemispherical end-caps Steiner formula.
    let mp_cap = find_mp(&decoded, "b_cap");
    let r = 0.1_f64;
    let h = 0.2_f64;
    let vc = 2.0 * PI * r * r * h;
    let vs = (4.0 / 3.0) * PI * r * r * r;
    let mc = vc * 1_000.0;
    let ms = vs * 1_000.0;
    let m_cap_exp = mc + ms;
    assert!((mp_cap.mass.unwrap().get() - m_cap_exp).abs() < 1e-9);
    let mut cap_m: Vec<f64> = mp_cap
        .inertia
        .as_ref()
        .unwrap()
        .moments
        .iter()
        .map(|v| v.get() / 1e6)
        .collect();
    cap_m.sort_by(f64::total_cmp);
    let i_cap_z = 0.5 * mc * r * r + 0.4 * ms * r * r;
    let i_cap_xy =
        mc * (3.0 * r * r + 4.0 * h * h) / 12.0 + ms * (0.4 * r * r + h * h + 0.75 * h * r);
    assert!((cap_m[0] - i_cap_z).abs() < 1e-9);
    assert!((cap_m[1] - i_cap_xy).abs() < 1e-9);

    // Ellipsoid: explicit mass = 2.0 kg overrides density.
    let mp_ell = find_mp(&decoded, "b_ell");
    assert!((mp_ell.mass.unwrap().get() - 2.0).abs() < 1e-9);
    let mut ell_m: Vec<f64> = mp_ell
        .inertia
        .as_ref()
        .unwrap()
        .moments
        .iter()
        .map(|v| v.get() / 1e6)
        .collect();
    ell_m.sort_by(f64::total_cmp);
    assert!((ell_m[0] - 0.2 * 2.0 * (0.01 + 0.04)).abs() < 1e-9);
    assert!((ell_m[1] - 0.2 * 2.0 * (0.01 + 0.09)).abs() < 1e-9);
    assert!((ell_m[2] - 0.2 * 2.0 * (0.04 + 0.09)).abs() < 1e-9);

    // Mesh cube of side 0.2 m: V = 0.008 m^3, m = 8 kg, I = m*s^2/6 = 8*0.04/6.
    let mp_mesh = find_mp(&decoded, "b_mesh");
    assert!((mp_mesh.mass.unwrap().get() - 8.0).abs() < 1e-9);
    let i_mesh_exp = 8.0 * 0.04 / 6.0 * 1e6;
    for m in mp_mesh.inertia.as_ref().unwrap().moments {
        assert!((m.get() - i_mesh_exp).abs() < 1e-2);
    }

    // Auto mode preserves explicit <inertial>.
    let mp_exp = find_mp(&decoded, "b_explicit");
    assert!((mp_exp.mass.unwrap().get() - 99.0).abs() < 1e-9);
}

#[test]
fn inertiafromgeom_true_false_steiner_and_honest_failure() {
    // Two offset boxes compose via parallel-axis theorem in `true` mode.
    let xml_true = r#"<mujoco model="ifg_true">
      <compiler inertiafromgeom="true"/>
      <worldbody>
        <body name="dumbbell">
          <inertial pos="0 0 0" mass="999" diaginertia="1 1 1"/>
          <geom type="box" pos="0 0 -1.0" size="0.5 0.5 0.5" mass="1.0"/>
          <geom type="box" pos="0 0  1.0" size="0.5 0.5 0.5" mass="1.0"/>
        </body>
        <body name="only_plane">
          <geom type="plane" size="2 2 0.1"/>
        </body>
      </worldbody>
    </mujoco>"#;

    let decoded = decode(xml_true.as_bytes()).expect("decode true");
    assert_clean_check(&decoded);
    let mp = find_mp(&decoded, "dumbbell");
    assert!((mp.mass.unwrap().get() - 2.0).abs() < 1e-9);
    // Each 1 kg unit cube has I_local = 1/6; shifted by d = 1 m adds 1*1^2 = 1 to I_xx, I_yy.
    let mut moments: Vec<f64> = mp
        .inertia
        .as_ref()
        .unwrap()
        .moments
        .iter()
        .map(|v| v.get() / 1e6)
        .collect();
    moments.sort_by(f64::total_cmp);
    assert!((moments[0] - 2.0 / 6.0).abs() < 1e-9);
    assert!((moments[1] - (2.0 / 6.0 + 2.0)).abs() < 1e-9);
    assert!((moments[2] - (2.0 / 6.0 + 2.0)).abs() < 1e-9);
    // Plane-only body emits honest `inertia.not-derived` loss.
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "inertia.not-derived"));

    // False mode does not synthesize inertia when <inertial> is omitted.
    let xml_false = r#"<mujoco model="ifg_false">
      <compiler inertiafromgeom="false"/>
      <worldbody>
        <body name="bare">
          <geom type="sphere" size="0.1"/>
        </body>
      </worldbody>
    </mujoco>"#;
    let decoded_f = decode(xml_false.as_bytes()).expect("decode false");
    assert_clean_check(&decoded_f);
    assert!(decoded_f.ir().model.mass_properties.is_empty());
    assert!(decoded_f.report().losses.is_empty());
}

#[test]
fn closed_loop_four_bar_weld_and_connect_validate_cleanly() {
    let xml = r#"<mujoco model="four_bar_loop">
      <default>
        <equality active="true"/>
      </default>
      <worldbody>
        <body name="crank" pos="0 0 0">
          <joint name="j_crank" type="hinge" axis="0 0 1"/>
          <geom type="capsule" fromto="0 0 0  0.5 0 0" size="0.02"/>
          <body name="coupler" pos="0.5 0 0">
            <joint name="j_coupler" type="hinge" axis="0 0 1"/>
            <geom type="capsule" fromto="0 0 0  0.5 0 0" size="0.02"/>
          </body>
        </body>
        <body name="rocker" pos="1.0 0 0">
          <joint name="j_rocker" type="hinge" axis="0 0 1"/>
          <geom type="capsule" fromto="0 0 0  0 0.3 0" size="0.02"/>
        </body>
        <body name="anchor_plate" pos="0 0 0.5">
          <geom type="box" size="0.1 0.1 0.05"/>
        </body>
      </worldbody>
      <equality>
        <connect name="loop_ball" body1="coupler" body2="rocker" anchor="0.5 0 0"/>
        <weld name="ground_weld" body1="anchor_plate" active="false"/>
      </equality>
    </mujoco>"#;

    let decoded = decode(xml.as_bytes()).expect("decode loop");
    assert!(
        decoded.report().losses.is_empty(),
        "losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);

    let mut saw_connect = false;
    let mut saw_weld = false;
    for feature in &decoded.ir().design.features {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            continue;
        };
        if feature.name.as_deref() == Some("loop_ball") {
            saw_connect = true;
            assert!(matches!(
                joint.kind,
                JointKind::Motion {
                    motion: JointMotion::Ball,
                    ..
                }
            ));
            let [_, f2] = joint
                .placed_frames(|id| {
                    decoded
                        .ir()
                        .model
                        .occurrences
                        .iter()
                        .find(|o| &o.id == id)
                        .and_then(|o| o.transform)
                })
                .expect("placed frames");
            let t2 = f2.translation().get();
            assert!((t2.x - 1_000.0).abs() < 1e-6);
            assert!(t2.y.abs() < 1e-6);
        }
        if feature.name.as_deref() == Some("ground_weld") {
            saw_weld = true;
            assert!(matches!(
                joint.kind,
                JointKind::Motion {
                    motion: JointMotion::Rigid,
                    ..
                }
            ));
            assert!(joint
                .native_options
                .keys()
                .any(|k| k.as_str() == "mjcf:active"));
        }
    }
    assert!(saw_connect && saw_weld);
}

#[test]
fn cameras_sites_materials_tendons_contacts_and_sensors_lower_cleanly() {
    let xml = r#"<mujoco model="rich_scene">
      <default>
        <camera fovy="60"/>
        <site group="1" type="sphere" size="0.02"/>
      </default>
      <asset>
        <material name="glow" rgba="0.1 0.8 0.2 1.0" specular="0.5" emission="0.4"/>
      </asset>
      <worldbody>
        <geom name="world_box" type="box" pos="0 0 -0.1" size="1 1 0.05" material="glow"/>
        <camera name="world_cam" pos="0 -2 1" xyaxes="1 0 0  0 0.4472136 0.8944272"/>
        <site name="origin_site" pos="0 0 0.2"/>
        <body name="arm" pos="0 0 0.5">
          <joint name="j1" type="hinge" axis="0 0 1"/>
          <joint name="j2" type="hinge" axis="0 1 0"/>
          <geom name="arm_geom" type="sphere" size="0.1" material="glow"/>
          <site name="tip_site" fromto="0 0 0  0 0 0.4" rgba="1 0 0 1"/>
          <camera name="target_cam" pos="1 0 0" mode="targetbody" target="target_box" orthographic="true" fovy="1.5"/>
          <camera name="com_cam" pos="0 1 0" mode="targetbodycom" target="target_box"/>
        </body>
        <body name="target_box" pos="2 0 0.5">
          <geom name="tgt_geom" type="box" size="0.1 0.1 0.1"/>
        </body>
      </worldbody>
      <tendon>
        <fixed name="coupled_t" range="-1 1" stiffness="5.0" damping="0.2">
          <joint joint="j1" coef="1.0"/>
          <joint joint="j2" coef="-0.5"/>
        </fixed>
      </tendon>
      <contact>
        <exclude body1="arm" body2="target_box"/>
        <pair geom1="arm_geom" geom2="tgt_geom" condim="4" friction="0.8 0.01"/>
      </contact>
      <sensor>
        <jointpos name="j1_pos" joint="j1"/>
      </sensor>
    </mujoco>"#;

    let decoded = decode(xml.as_bytes()).expect("decode rich scene");
    assert!(
        decoded.report().losses.is_empty(),
        "losses: {:#?}",
        decoded.report().losses
    );
    assert_clean_check(&decoded);

    let ir = decoded.ir();
    // 3 saved views, exactly one home view.
    assert_eq!(ir.model.saved_views.len(), 3);
    assert_eq!(ir.model.saved_views.iter().filter(|v| v.home).count(), 1);
    let world_cam = ir
        .model
        .saved_views
        .iter()
        .find(|v| v.name.as_deref() == Some("world_cam"))
        .unwrap();
    match world_cam.camera.as_ref().unwrap().projection {
        ViewProjection::Perspective { field_of_view } => {
            assert!((field_of_view.get() - 60.0_f64.to_radians()).abs() < 1e-9);
        }
        ViewProjection::Orthographic { .. } => panic!("expected perspective"),
    }
    let ortho_cam = ir
        .model
        .saved_views
        .iter()
        .find(|v| v.name.as_deref() == Some("target_cam"))
        .unwrap();
    match ortho_cam.camera.as_ref().unwrap().projection {
        ViewProjection::Orthographic { height } => {
            assert!((height.get() - 1_500.0).abs() < 1e-6);
        }
        ViewProjection::Perspective { .. } => panic!("expected orthographic"),
    }
    // Check targetbody camera points at (2000, 0, 500) mm.
    let tgt_pt = ortho_cam.camera.as_ref().unwrap().target.get();
    assert!((tgt_pt.x - 2_000.0).abs() < 1e-6);
    assert!((tgt_pt.z - 500.0).abs() < 1e-6);

    // Material emission property stored.
    let glow = ir
        .model
        .appearances
        .iter()
        .find(|a| a.name.as_deref() == Some("glow"))
        .expect("glow material");
    assert!(glow.properties.keys().any(|k| k.as_str() == "emission"));

    // 2 site DatumElement::Frame features.
    let site_frames: Vec<_> = ir
        .design
        .features
        .iter()
        .filter(|f| {
            matches!(
                &f.definition.operation,
                FeatureOperation::Datum(d) if matches!(d.element, DatumElement::Frame(_))
            )
        })
        .collect();
    assert_eq!(site_frames.len(), 2);

    // Structured attributes for tendon, contact exclude/pair, and sensor.
    let attr_names: Vec<&str> = ir
        .model
        .attributes
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert!(attr_names.contains(&"mjcf:tendon:fixed"));
    assert!(attr_names.contains(&"mjcf:tendon:fixed:params"));
    assert!(attr_names.contains(&"mjcf:contact:exclude"));
    assert!(attr_names.contains(&"mjcf:contact:pair"));
    assert!(attr_names.contains(&"mjcf:sensor:jointpos"));
    let t_attr = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "mjcf:tendon:fixed")
        .unwrap();
    assert_eq!(
        t_attr.values.first().and_then(|v| v.as_ref()),
        Some(&AttributeValue::String("coupled_t".to_owned()))
    );
}
