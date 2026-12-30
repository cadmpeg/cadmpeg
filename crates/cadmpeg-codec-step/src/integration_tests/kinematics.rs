// SPDX-License-Identifier: Apache-2.0
//! Integration tests for AP242 assembly constraints, kinematic joint frames,
//! motion trajectories, and ISO 10303-4442 Domain Model XML actuation checks (`#5568`).

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossKind;

use crate::kinematics::{
    compare_actuations_semantic, edit_actuation_direction, edit_occurrence_placement,
    emit_dm_actuation_xml, evaluate_fixed_marker_in_parent, evaluate_marker_at_joint_value,
    mat4_translation, resolve_static_occurrence_placement, validate_dm_actuation_xml,
    validate_kinematics, StepActuationAxis, StepActuationDirection, StepActuationDirectionState,
    StepActuationKind, StepDomainModelFamily, StepJointUnit, StepKinematicsRecord,
    StepXmlActuationRecord,
};
use crate::loss::StepLossCode;
use crate::native::KINEMATICS_ARENA;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, RuleOutcome, ValidationRequest,
};
use crate::{KinematicsExportPolicy, StepCodec, StepSchema, StepWriteOptions};

fn wrap_step(schema: &str, data_lines: &[&str]) -> Vec<u8> {
    let mut out = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('AP242 kinematics'),'2;1');\nFILE_NAME('kinematics.stp','1970-01-01T00:00:00',(''),(''),'cadmpeg','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n"
    );
    for line in data_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out.into_bytes()
}

fn mat4_csv(m: [f64; 16]) -> String {
    m.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn decode_kinematics(bytes: &[u8]) -> (StepKinematicsRecord, Vec<LossKind>) {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode STEP kinematics fixture");
    let losses: Vec<LossKind> = decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.clone())
        .collect();
    let arena = decoded
        .ir()
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get(KINEMATICS_ARENA))
        .expect("kinematics arena present");
    assert_eq!(arena.len(), 1, "expected exactly one kinematics record");
    let val = cadmpeg_core::serde_erase::json::to_value(&arena[0]).expect("serialize record");
    let rec: StepKinematicsRecord =
        cadmpeg_core::serde_erase::json::from_value(val).expect("deserialize record");
    (rec, losses)
}

fn encode_roundtrip(
    source_bytes: &[u8],
    schema: StepSchema,
    policy: KinematicsExportPolicy,
) -> Result<(Vec<u8>, Vec<LossKind>), String> {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(source_bytes), &DecodeOptions::default())
        .expect("decode source");
    let writer_codec = StepCodec {
        options: StepWriteOptions {
            kinematics_policy: policy,
            ..StepWriteOptions::default()
        },
    };
    let descriptor = schema.descriptor();
    let req = TargetRequest::Explicit(descriptor.id.as_str());
    let plan = writer_codec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(req))
        .map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    let report = plan.write_to(&mut out).map_err(|e| format!("{e}"))?;
    let losses = report.losses.into_iter().map(|l| l.code).collect();
    Ok((out, losses))
}

fn assert_vec3_approx(actual: [f64; 3], expected: [f64; 3], tol: f64) {
    assert!(
        (actual[0] - expected[0]).abs() <= tol
            && (actual[1] - expected[1]).abs() <= tol
            && (actual[2] - expected[2]).abs() <= tol,
        "expected {expected:?} (+/- {tol}), got {actual:?}"
    );
}

fn build_fixture1_lines(
    unit: &str,
    lo: &str,
    hi: &str,
    pose_val: &str,
    base_tx: f64,
) -> Vec<String> {
    let base_m = mat4_csv(mat4_translation([base_tx, 0.0, 0.0]));
    let id_m = mat4_csv(mat4_translation([0.0, 0.0, 0.0]));
    let pivot_m = mat4_csv(mat4_translation([10.0, 0.0, 0.0]));
    vec![
        "#1=LENGTH_UNIT();".to_owned(),
        format!(
            "#10=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:scope:scope=fixture_arm');"
        ),
        format!(
            "#11=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:occ:id=base;prod=p_base;label=base;m={base_m}');"
        ),
        format!(
            "#12=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:occ:id=arm_1;prod=p_arm;label=arm_1;parent=base;m={id_m}');"
        ),
        format!(
            "#13=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:occ:id=arm_2;prod=p_arm;label=arm_2;parent=base;m={id_m}');"
        ),
        "#14=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:marker:occ=arm_1;name=tip;p=30,0,0;unit=mm');".to_owned(),
        "#15=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:marker:occ=arm_2;name=tip;p=30,0,0;unit=mm');".to_owned(),
        "#16=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:link:id=l_base;name=base_link;occ=base;ground=1');".to_owned(),
        "#17=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:link:id=l_arm1;name=arm1_link;occ=arm_1;ground=0');".to_owned(),
        "#18=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:link:id=l_arm2;name=arm2_link;occ=arm_2;ground=0');".to_owned(),
        format!(
            "#19=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_rev;name=arm1_rev;kind=revolute;l1=l_base;l2=l_arm1;o1=base;o2=arm_1;f1={pivot_m};f2={pivot_m};axis=0,0,1;sense=1;unit={unit};ref=0;lo={lo};hi={hi};lim_unit={unit}');"
        ),
        "#20=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:pose:id=pose_ref;name=reference;ref=1');".to_owned(),
        format!(
            "#21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:pose_val:pose=pose_ref;joint=j_rev;v=0;unit={unit}');"
        ),
        "#22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:pose:id=pose_open;name=open_90;ref=0');".to_owned(),
        format!(
            "#23=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:pose_val:pose=pose_open;joint=j_rev;v={pose_val};unit={unit}');"
        ),
    ]
}

fn assert_no_kinematics_losses(losses: &[LossKind], context: &str) {
    let kin: Vec<&LossKind> = losses
        .iter()
        .filter(|l| l.namespace() == "step" && l.local_code().starts_with("kinematics."))
        .collect();
    assert!(
        kin.is_empty(),
        "unexpected kinematics losses during {context}: {kin:?}"
    );
}

#[test]
fn fixture1_revolute_joint_degrees_round_trip() {
    let lines = build_fixture1_lines("degree", "-30", "90", "90", 0.0);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let src = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &refs);

    let (exported, exp_losses) = encode_roundtrip(
        &src,
        StepSchema::Ap242Edition3,
        KinematicsExportPolicy::RefuseLossy,
    )
    .expect("lossless AP242-E3 round trip");
    assert_no_kinematics_losses(&exp_losses, "AP242-E3 export");

    let (rec, dec_losses) = decode_kinematics(&exported);
    assert_no_kinematics_losses(&dec_losses, "AP242-E3 re-decode");
    assert_eq!(rec.joints.len(), 1);
    let joint = &rec.joints[0];
    assert_eq!(joint.first_occurrence_id.as_deref(), Some("base"));
    assert_eq!(joint.second_occurrence_id.as_deref(), Some("arm_1"));
    assert_eq!(joint.positive_sense, 1.0);
    assert_eq!(joint.value_unit, StepJointUnit::Degrees);
    assert_eq!(joint.reference_value, 0.0);
    let lim = joint.limits.as_ref().expect("joint limits");
    assert_eq!(lim.lower, Some(-30.0));
    assert_eq!(lim.upper, Some(90.0));
    assert_eq!(lim.unit, StepJointUnit::Degrees);

    assert_eq!(rec.poses.len(), 2);
    let open = rec
        .poses
        .iter()
        .find(|p| p.name == "open_90")
        .expect("open_90 pose");
    assert!(!open.is_reference);
    assert_eq!(open.joint_values[0].value, 90.0);

    let p_rot = evaluate_marker_at_joint_value(
        &rec,
        "j_rev",
        "arm_1",
        "tip",
        90.0,
        &StepJointUnit::Degrees,
    )
    .expect("evaluate arm_1 marker at +90 deg");
    assert_vec3_approx(p_rot, [10.0, 20.0, 0.0], 1e-9);
    let converted = StepJointUnit::Degrees
        .convert_to(90.0, &StepJointUnit::Radians)
        .expect("deg to rad");
    assert!((converted - std::f64::consts::FRAC_PI_2).abs() <= 1e-12);

    let p_fixed =
        evaluate_fixed_marker_in_parent(&rec, "arm_2", "tip").expect("evaluate fixed arm_2 marker");
    assert_vec3_approx(p_fixed, [30.0, 0.0, 0.0], 1e-9);
}

#[test]
fn fixture2_revolute_joint_radians_and_translated_base() {
    let half_pi = std::f64::consts::FRAC_PI_2;
    let lo = (-std::f64::consts::FRAC_PI_6).to_string();
    let hi = half_pi.to_string();
    let lines = build_fixture1_lines("radian", &lo, &hi, &hi, 100.0);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let src = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &refs);

    let (exported, _) = encode_roundtrip(
        &src,
        StepSchema::Ap242Edition3,
        KinematicsExportPolicy::RefuseLossy,
    )
    .expect("AP242-E3 export");
    let (rec, losses) = decode_kinematics(&exported);
    assert_no_kinematics_losses(&losses, "fixture2 re-decode");
    assert_eq!(rec.joints[0].value_unit, StepJointUnit::Radians);

    let p_rot = evaluate_marker_at_joint_value(
        &rec,
        "j_rev",
        "arm_1",
        "tip",
        half_pi,
        &StepJointUnit::Radians,
    )
    .expect("evaluate arm_1 marker in radians with translated base");
    assert_vec3_approx(p_rot, [110.0, 20.0, 0.0], 1e-9);

    let p_fixed =
        evaluate_fixed_marker_in_parent(&rec, "arm_2", "tip").expect("evaluate fixed arm_2 marker");
    assert_vec3_approx(p_fixed, [130.0, 0.0, 0.0], 1e-9);
}

#[test]
fn fixture3_edit_placement_preserves_reference_config_separately_from_pose() {
    let lines = build_fixture1_lines("degree", "-30", "90", "45", 0.0);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let src = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &refs);
    let (mut rec, _) = decode_kinematics(&src);

    let joint_before = rec.joints[0].clone();
    let pose_before = rec
        .poses
        .iter()
        .find(|p| p.pose_id == "pose_open")
        .cloned()
        .expect("pose_open");

    edit_occurrence_placement(&mut rec, "base", mat4_translation([250.0, -40.0, 10.0]))
        .expect("edit base placement");

    // Joint definition, attachment frames, and reference value stay untouched.
    assert_eq!(rec.joints[0], joint_before);
    assert_eq!(rec.joints[0].reference_value, 0.0);
    // Sampled pose stays strictly separate from reference config.
    let pose_after = rec
        .poses
        .iter()
        .find(|p| p.pose_id == "pose_open")
        .expect("pose_open");
    assert_eq!(pose_after, &pose_before);
    assert_eq!(pose_after.joint_values[0].value, 45.0);

    // Marker reflects edited base placement while joint reference stays 0.
    let p_rot = evaluate_marker_at_joint_value(
        &rec,
        "j_rev",
        "arm_1",
        "tip",
        90.0,
        &StepJointUnit::Degrees,
    )
    .expect("marker after placement edit");
    assert_vec3_approx(p_rot, [260.0, -20.0, 10.0], 1e-9);
}

#[test]
fn fixture4_missing_endpoint_unknown_unit_unsupported_coupling() {
    let base_m = mat4_csv(mat4_translation([50.0, 0.0, 0.0]));
    let lines = [
        format!(
            "#10=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:occ:id=base;prod=p_base;label=base;m={base_m}');"
        ),
        "#11=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:link:id=l_base;name=base;occ=base;ground=1');".to_owned(),
        "#12=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_missing;name=broken;kind=revolute;l1=l_base;l2=l_gone;o1=base;o2=occ_gone;unit=degree;ref=0');".to_owned(),
        "#13=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_unit;name=bad_unit;kind=revolute;l1=l_base;l2=l_base;o1=base;o2=base;unit=furlongs;ref=0');".to_owned(),
        "#14=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_coup;name=bad_coup;kind=coupled;l1=l_base;l2=l_base;o1=base;o2=base;unit=radian;ref=0;coup_kind=nonholonomic_cam;coup_ok=0;coup_err=nonlinear cam table unsupported');".to_owned(),
    ];
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let src = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &refs);

    let (rec, losses) = decode_kinematics(&src);
    assert!(losses.contains(&StepLossCode::KinematicsMissingEndpoint.kind()));
    assert!(losses.contains(&StepLossCode::KinematicsUnknownUnit.kind()));
    assert!(losses.contains(&StepLossCode::KinematicsUnsupportedCoupling.kind()));

    let diags = validate_kinematics(&rec);
    assert!(diags.iter().any(|d| d.affected_path == "joint:j_missing"
        && d.code == "kinematics.missing-endpoint"
        && d.restriction.contains("static placements remain usable")));
    assert!(diags.iter().any(|d| d.affected_path == "joint:j_unit"
        && d.code == "kinematics.unknown-unit"
        && d.restriction.contains("furlongs")));
    assert!(diags.iter().any(|d| d.affected_path == "joint:j_coup"
        && d.code == "kinematics.unsupported-coupling"
        && d.restriction.contains("nonlinear cam table")));

    // Unambiguous static placement remains usable without claiming the broken joint survived.
    let base_world = resolve_static_occurrence_placement(&rec, "base").expect("base placement");
    assert_vec3_approx(
        [base_world[3], base_world[7], base_world[11]],
        [50.0, 0.0, 0.0],
        1e-9,
    );
    let err = evaluate_marker_at_joint_value(
        &rec,
        "j_missing",
        "base",
        "tip",
        0.0,
        &StepJointUnit::Degrees,
    )
    .expect_err("broken joint must not pretend it survived");
    assert_eq!(err.code, "kinematics.missing-endpoint");
}

#[test]
fn extensions_joints_loops_contact_constraints_motion_and_record_order_invariance() {
    let mut lines = vec![
        "#10=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:occ:id=o1;label=base');",
        "#11=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:occ:id=o2;label=slider');",
        "#12=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:link:id=l1;name=base;occ=o1;ground=1');",
        "#13=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:link:id=l2;name=slider;occ=o2;ground=0');",
        "#14=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_pris;name=slide;kind=prismatic;l1=l1;l2=l2;o1=o1;o2=o2;axis=1,0,0;sense=1;unit=mm;ref=0;lo=0;hi=50;lim_unit=mm');",
        "#15=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_gear;name=gear;kind=gear;l1=l1;l2=l2;o1=o1;o2=o2;unit=radian;ref=0;coup_kind=gear;coup_ratio=2.5;coup_ok=1');",
        "#16=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_rack;name=rack;kind=rack_and_pinion;l1=l1;l2=l2;o1=o1;o2=o2;unit=mm;ref=0;coup_kind=rack_and_pinion;coup_pitch=5;coup_ok=1');",
        "#17=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_screw;name=lead;kind=screw;l1=l1;l2=l2;o1=o1;o2=o2;unit=mm;ref=0;coup_kind=screw;coup_pitch=2;coup_ok=1');",
        "#18=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_contact;name=cam;kind=contact;l1=l1;l2=l2;o1=o1;o2=o2;unit=radian;ref=0;contact=face:cam_profile');",
        "#19=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:joint:id=j_rigid;name=lock;kind=rigid;l1=l1;l2=l2;o1=o1;o2=o2;unit=radian;ref=0');",
        "#20=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:loop:id=lp1;name=four_bar;joints=j_pris,j_gear;closed=1');",
        "#21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:constraint:id=c1;name=face_dist;kind=distance;o1=o1;g1=face_a;o2=o2;g2=face_b;offset=12.5;unit=mm;sense=1');",
        "#22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:constraint:id=c2;name=bore_conc;kind=concentric;o1=o1;g1=cyl_a;o2=o2;g2=cyl_b');",
        "#23=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:motion:id=m1;name=sweep;joint=j_pris;link=l2;interp=linear');",
        "#24=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:motion_sample:motion=m1;t=0;v=0;unit=mm');",
        "#25=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_kinematics','cadmpeg.kinematics.v1:motion_sample:motion=m1;t=1.5;v=25;unit=mm');",
    ];
    let forward_bytes = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &lines);
    lines.reverse();
    let reversed_bytes = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &lines);

    let (fwd, fwd_losses) = decode_kinematics(&forward_bytes);
    let (rev, rev_losses) = decode_kinematics(&reversed_bytes);
    assert_no_kinematics_losses(&fwd_losses, "forward decode");
    assert_no_kinematics_losses(&rev_losses, "reversed decode");
    assert_eq!(
        fwd, rev,
        "decoded kinematics must be record-order independent"
    );
    assert_eq!(fwd.loops.len(), 1);
    assert!(fwd.loops[0].is_closed);
    assert_eq!(fwd.constraints.len(), 2);
    assert_eq!(fwd.motions.len(), 1);
    assert_eq!(fwd.motions[0].samples.len(), 2);
}

#[test]
fn refuse_lossy_and_best_effort_on_older_step_targets() {
    let lines = build_fixture1_lines("degree", "-30", "90", "90", 0.0);
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let src = wrap_step("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF", &refs);

    for target in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        let msg = encode_roundtrip(&src, target, KinematicsExportPolicy::RefuseLossy)
            .expect_err("older schema must refuse lossy export");
        assert!(
            msg.contains("joint:j_rev"),
            "refusal must name unrepresentable joint for {target:?}: {msg}"
        );

        let (_bytes, losses) = encode_roundtrip(&src, target, KinematicsExportPolicy::BestEffort)
            .expect("best-effort older target export");
        assert!(
            losses.contains(&StepLossCode::KinematicsSchemaUnavailable.kind()),
            "expected schema-unavailable loss for {target:?}: {losses:?}"
        );
    }

    for ap242 in [
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let (_bytes, losses) = encode_roundtrip(&src, ap242, KinematicsExportPolicy::RefuseLossy)
            .expect("AP242 target preserves kinematics");
        assert_no_kinematics_losses(&losses, &format!("{ap242:?} export"));
    }
}

#[test]
fn pure_ap242_standalone_validation_without_sidecar() {
    let schema = StepSchema::Ap242Edition3.file_schema();
    // Syntactically valid Part 21 exchange with an under-specified closed loop fails
    // standalone kinematic validation without requiring a source sidecar.
    let bytes = wrap_step(
        schema,
        &[
            "#1=KINEMATIC_LINK('base');",
            "#2=KINEMATIC_LINK('arm');",
            "#3=KINEMATIC_JOINT('hinge',#1,#2);",
            "#4=KINEMATIC_LOOP('loop1',(#3));",
        ],
    );
    let report =
        validate_part21_bytes(&bytes, &ValidationRequest::new("fixture", Some("AP242-E3")));
    assert!(
        report
            .findings_for("AP242-E3::kinematic_and_assembly_constraints")
            .iter()
            .any(|f| f.result == RuleOutcome::Fail && f.affected_instance_path.contains("loop:")),
        "standalone validator must catch unresolved loop without sidecar: {:?}",
        report.findings
    );

    // Dangling Part 21 instance reference is also caught by record integrity validation.
    let dangling = wrap_step(
        schema,
        &[
            "#1=KINEMATIC_LINK('base');",
            "#2=KINEMATIC_LINK('arm');",
            "#3=KINEMATIC_JOINT('hinge',#1,#2);",
            "#4=KINEMATIC_LOOP('loop1',(#3,#999));",
        ],
    );
    let dangling_report = validate_part21_bytes(
        &dangling,
        &ValidationRequest::new("dangling", Some("AP242-E3")),
    );
    assert!(dangling_report.has_failure("AP242-E3::part21_record_integrity"));

    let clean = wrap_step(
        schema,
        &[
            "#1=KINEMATIC_LINK('base');",
            "#2=KINEMATIC_LINK('arm');",
            "#3=KINEMATIC_JOINT('hinge',#1,#2);",
            "#4=KINEMATIC_LOOP('loop1',(#3,#3));",
        ],
    );
    let clean_report =
        validate_part21_bytes(&clean, &ValidationRequest::new("clean", Some("AP242-E3")));
    assert!(!clean_report.has_failure("AP242-E3::kinematic_and_assembly_constraints"));
}

#[test]
fn dm_xml_actuation_matrix_1_to_5() {
    let row_name_rx = "<Probe uid=\"p\"><Name><CharacterString>test</CharacterString></Name><Rx>positive_only</Rx></Probe>";
    let row_rx_no_name = "<Probe uid=\"p\"><Rx>positive_only</Rx></Probe>";
    let row_dm5_rx = "<Probe uid=\"p\"><ActuationAlongOrAroundAxis>Rx</ActuationAlongOrAroundAxis><Direction>positive_only</Direction><Name><CharacterString>test</CharacterString></Name></Probe>";
    let row_dm5_tx = "<Probe uid=\"p\"><ActuationAlongOrAroundAxis>Tx</ActuationAlongOrAroundAxis><Direction>positive_only</Direction><Name><CharacterString>test</CharacterString></Name></Probe>";
    let row_dm1_ux = "<Probe uid=\"p\"><Name><CharacterString>test</CharacterString></Name><Ux>positive_only</Ux></Probe>";
    let row_dm5_ux = "<Probe uid=\"p\"><ActuationAlongOrAroundAxis>Ux</ActuationAlongOrAroundAxis><Direction>positive_only</Direction><Name><CharacterString>test</CharacterString></Name></Probe>";

    // Row 1: Name, Rx=positive_only -> DM 1-2 Pass, DM 3-4 Pass, DM 5 Fail
    assert!(validate_dm_actuation_xml(row_name_rx, StepDomainModelFamily::Dm1To2).is_ok());
    assert!(validate_dm_actuation_xml(row_name_rx, StepDomainModelFamily::Dm3To4).is_ok());
    assert!(validate_dm_actuation_xml(row_name_rx, StepDomainModelFamily::Dm5).is_err());

    // Row 2: Rx=positive_only without Name -> DM 1-2 Pass, DM 3-4 Fail, DM 5 Fail
    assert!(validate_dm_actuation_xml(row_rx_no_name, StepDomainModelFamily::Dm1To2).is_ok());
    assert!(validate_dm_actuation_xml(row_rx_no_name, StepDomainModelFamily::Dm3To4).is_err());
    assert!(validate_dm_actuation_xml(row_rx_no_name, StepDomainModelFamily::Dm5).is_err());

    // Row 3: DM 5 Rx -> DM 1-2 Fail, DM 3-4 Fail, DM 5 Pass
    assert!(validate_dm_actuation_xml(row_dm5_rx, StepDomainModelFamily::Dm1To2).is_err());
    assert!(validate_dm_actuation_xml(row_dm5_rx, StepDomainModelFamily::Dm3To4).is_err());
    assert!(validate_dm_actuation_xml(row_dm5_rx, StepDomainModelFamily::Dm5).is_ok());

    // Row 4: DM 5 Tx -> DM 1-2 Fail, DM 3-4 Fail, DM 5 Pass
    assert!(validate_dm_actuation_xml(row_dm5_tx, StepDomainModelFamily::Dm1To2).is_err());
    assert!(validate_dm_actuation_xml(row_dm5_tx, StepDomainModelFamily::Dm3To4).is_err());
    assert!(validate_dm_actuation_xml(row_dm5_tx, StepDomainModelFamily::Dm5).is_ok());

    // Row 5: Ux -> Fail in ALL DM 1-5
    assert!(validate_dm_actuation_xml(row_dm1_ux, StepDomainModelFamily::Dm1To2).is_err());
    assert!(validate_dm_actuation_xml(row_dm1_ux, StepDomainModelFamily::Dm3To4).is_err());
    assert!(validate_dm_actuation_xml(row_dm5_ux, StepDomainModelFamily::Dm5).is_err());
}

#[test]
fn dm_xml_mechanism_reversal_sense_edit_swap_and_absent_vs_unactuated() {
    let xml_fwd = r#"<Uos>
  <ActuatedDirection uid="rot_x" joint="j_wrist" occurrence="arm_1">
    <ActuationAlongOrAroundAxis>Rx</ActuationAlongOrAroundAxis>
    <Direction>positive_only</Direction>
    <Name><CharacterString>wrist_rot</CharacterString></Name>
  </ActuatedDirection>
  <ActuatedDirection uid="trans_x" joint="j_wrist" occurrence="arm_1">
    <ActuationAlongOrAroundAxis>Tx</ActuationAlongOrAroundAxis>
    <Direction>negative_only</Direction>
    <Name><CharacterString>wrist_slide</CharacterString></Name>
  </ActuatedDirection>
</Uos>"#;

    let xml_rev = r#"<Uos>
  <ActuatedDirection uid="trans_x" joint="j_wrist" occurrence="arm_1">
    <ActuationAlongOrAroundAxis>Tx</ActuationAlongOrAroundAxis>
    <Direction>negative_only</Direction>
    <Name><CharacterString>wrist_slide</CharacterString></Name>
  </ActuatedDirection>
  <ActuatedDirection uid="rot_x" joint="j_wrist" occurrence="arm_1">
    <ActuationAlongOrAroundAxis>Rx</ActuationAlongOrAroundAxis>
    <Direction>positive_only</Direction>
    <Name><CharacterString>wrist_rot</CharacterString></Name>
  </ActuatedDirection>
</Uos>"#;

    let mut recs_fwd =
        validate_dm_actuation_xml(xml_fwd, StepDomainModelFamily::Dm5).expect("valid DM5 fwd");
    let recs_rev =
        validate_dm_actuation_xml(xml_rev, StepDomainModelFamily::Dm5).expect("valid DM5 rev");
    compare_actuations_semantic(&recs_fwd, &recs_rev)
        .expect("reversing XML record order must preserve semantics");

    // Edit only the sense of rotation; translation stays negative_only.
    edit_actuation_direction(
        &mut recs_fwd,
        "rot_x",
        StepActuationDirectionState::Specified(StepActuationDirection::NegativeOnly),
    )
    .expect("edit rotation sense");
    let regen_xml =
        emit_dm_actuation_xml(&recs_fwd, StepDomainModelFamily::Dm5).expect("regenerate DM5 XML");
    let re_read =
        validate_dm_actuation_xml(&regen_xml, StepDomainModelFamily::Dm5).expect("re-read DM5");
    assert_eq!(re_read.len(), 2);
    let rot = re_read.iter().find(|r| r.uid == "rot_x").expect("rot_x");
    let tr = re_read
        .iter()
        .find(|r| r.uid == "trans_x")
        .expect("trans_x");
    assert_eq!(rot.kind, StepActuationKind::Rotation);
    assert_eq!(rot.axis, StepActuationAxis::X);
    assert_eq!(
        rot.direction,
        StepActuationDirectionState::Specified(StepActuationDirection::NegativeOnly)
    );
    assert_eq!(tr.kind, StepActuationKind::Translation);
    assert_eq!(tr.axis, StepActuationAxis::X);
    assert_eq!(
        tr.direction,
        StepActuationDirectionState::Specified(StepActuationDirection::NegativeOnly)
    );

    // Swapping Rx and Tx MUST fail semantic comparison even though XML schema passes.
    let xml_swapped = xml_fwd
        .replace(">Rx<", ">__TMP__<")
        .replace(">Tx<", ">Rx<")
        .replace(">__TMP__<", ">Tx<");
    let swapped =
        validate_dm_actuation_xml(&xml_swapped, StepDomainModelFamily::Dm5).expect("schema passes");
    let errs = compare_actuations_semantic(&recs_rev, &swapped)
        .expect_err("Rx<->Tx swap must fail semantic comparison");
    assert!(
        errs.iter().any(|e| e.contains("rotation vs translation")),
        "expected rotation vs translation mismatch: {errs:?}"
    );

    // Absent direction vs ExplicitUnactuated MUST stay distinct.
    let absent = StepXmlActuationRecord {
        uid: "a1".to_owned(),
        name: Some("axis_a".to_owned()),
        owning_joint_id: Some("j1".to_owned()),
        occurrence_id: Some("o1".to_owned()),
        kind: StepActuationKind::Rotation,
        axis: StepActuationAxis::Z,
        direction: StepActuationDirectionState::Absent,
        schema_family: Some(StepDomainModelFamily::Dm5),
    };
    let explicit_unactuated = StepXmlActuationRecord {
        direction: StepActuationDirectionState::Specified(
            StepActuationDirection::ExplicitUnactuated,
        ),
        ..absent.clone()
    };
    assert!(compare_actuations_semantic(&[absent], &[explicit_unactuated]).is_err());

    // Unnamed actuation cannot be exported silently to DM 3-4; error names the link.
    let unnamed = StepXmlActuationRecord {
        uid: "link_missing_name".to_owned(),
        name: None,
        owning_joint_id: Some("j1".to_owned()),
        occurrence_id: Some("o1".to_owned()),
        kind: StepActuationKind::Rotation,
        axis: StepActuationAxis::X,
        direction: StepActuationDirectionState::Specified(StepActuationDirection::PositiveOnly),
        schema_family: Some(StepDomainModelFamily::Dm1To2),
    };
    let dm34_errs = emit_dm_actuation_xml(&[unnamed], StepDomainModelFamily::Dm3To4)
        .expect_err("DM 3-4 requires Name");
    assert!(
        dm34_errs.iter().any(|e| e.contains("link_missing_name")),
        "error must name unrepresentable link: {dm34_errs:?}"
    );
}
