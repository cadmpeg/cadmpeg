// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose `Assemble` scopes store associated tail references
//! with a closing self-reference, and the state of a suppressed joint.

use cadmpeg_test_support::decode::demanding;
use std::io::Cursor;

use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::F3dCodec;

#[test]
fn an_assemble_scope_with_associated_tail_references_projects_its_joint() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_revolute_limits.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
            )
        })
        .count();
    assert_eq!(joints, 1);

    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut joints = native.design_parameter_scopes.iter().filter_map(|scope| {
        scope.assembly_alignment().and_then(|alignment| {
            alignment
                .tail_links
                .as_ref()
                .map(|run| (scope, alignment, run))
        })
    });
    let (scope, alignment, links) = joints.next().expect("a scope with associated references");
    assert!(joints.next().is_none());
    let operand_frames = alignment.operand_frames().expect("operand frames");
    let targets = links
        .references
        .iter()
        .map(|reference| reference.value)
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        [scope.record_index, operand_frames[1].reference_record_index]
    );

    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::F3dLossCode::AssemblyJointMotionUndecoded.kind()),
        "{:#?}",
        result.report().losses
    );
    let joints = super::fusion_joint_record_lanes::joint_motions(result.ir());
    let [(
        cadmpeg_ir::design::ops::shared::JointMotion::Revolute {
            axis: cadmpeg_ir::design::construction::FrameAxis::Z,
        },
        limits,
    )] = joints.as_slice()
    else {
        panic!("one revolute joint: {joints:?}")
    };
    let [cadmpeg_ir::design::ops::shared::AxisLimits::Rotation {
        limits: Some(bounds),
        ..
    }] = limits.as_slice()
    else {
        panic!("rotation limits: {limits:?}")
    };
    let (minimum, maximum) =
        super::fusion_joint_record_lanes::literal_bounds(bounds, cadmpeg_ir::scalar::Angle::get);
    assert!((minimum + 30f64.to_radians()).abs() < 1e-12, "{limits:?}");
    assert!((maximum - 60f64.to_radians()).abs() < 1e-12, "{limits:?}");
}

#[test]
fn geometry_depth_charges_omitted_joints() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_revolute_limits.f3d");
    let result = demanding(
        &F3dCodec,
        &bytes[..],
        cadmpeg_core::decode::DecodeDepth::Geometry,
    )
    .unwrap();
    assert!(result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "decode/depth.not-delivered"
            && loss.message.contains("design")));
}

#[test]
fn a_joint_with_a_suppressed_timeline_item_projects_suppressed_without_an_assumption() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_suppressed.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
            )
        })
        .collect::<Vec<_>>();
    let [joint] = joints.as_slice() else {
        panic!("one joint: {joints:#?}")
    };
    assert_eq!(
        joint.suppressed,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(true))
    );

    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let flags = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.assembly_alignment().is_some())
        .map(|scope| scope.tail_flags.expect("the state of the feature"))
        .collect::<Vec<_>>();
    let [flags] = flags.as_slice() else {
        panic!("one joint scope: {flags:#?}")
    };
    assert_eq!(flags.stored_state(), [1, 1, 0]);
    assert!(flags.no_result);
    assert!(!flags.rolled_back);

    for code in [
        crate::loss::F3dLossCode::AssemblyJointSuppressionAssumed,
        crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed,
        crate::loss::F3dLossCode::AssemblyJointActivationAssumed,
        crate::loss::F3dLossCode::AssemblyJointMotionRecordUnbound,
        crate::loss::F3dLossCode::AssemblyJointStateNative,
    ] {
        assert!(
            result
                .report()
                .losses
                .iter()
                .all(|loss| loss.code != code.kind()),
            "{:#?}",
            result.report().losses
        );
    }
}

#[test]
fn the_light_bulb_of_a_joint_with_a_suppressed_timeline_item_reaches_its_feature() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_suppressed.f3d");
    let decode = |bytes: &[u8]| {
        F3dCodec
            .decode(&mut Cursor::new(bytes.to_vec()), &DecodeOptions::default())
            .expect("decode the corpus file")
    };
    let scopes =
        crate::test_support::native_fixture::f3d_native(decode(bytes).ir()).design_parameter_scopes;
    let unlit = crate::test_support::zip_fixture::with_scan(bytes, |scan| {
        let types = crate::design::decode::meta::decode_types(scan).unwrap();
        let motions =
            crate::design::decode::joint_motion::decode_joint_motions(scan, &scopes, &types)
                .unwrap();
        assert!(motions.unnamed.is_empty());
        let [motion] = motions.motions.as_slice() else {
            panic!("one joint motion: {:#?}", motions.motions)
        };
        let state = motion.activation.expect("the state of the joint");
        assert!(state.locked.is_none());
        assert!(!state.suppressed.value && state.light_bulb.value);

        let entry = scan
            .entries
            .iter()
            .find(|entry| {
                scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
            })
            .expect("a Design stream");
        let mut stream = scan.entry_bytes(&entry.name).unwrap().to_vec();
        stream[usize::try_from(state.light_bulb.offset).unwrap()] = 0;
        super::configuration_wire::replaced(bytes, &entry.name, &stream)
    });

    let result = decode(&unlit);
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            cadmpeg_ir::design::feature::FeatureOperation::Joint(joint) => Some((feature, joint)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(feature, joint)] = joints.as_slice() else {
        panic!("one joint: {joints:#?}")
    };
    assert_eq!(
        feature.suppressed,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(true))
    );
    let name = CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "joint_light_bulb").unwrap();
    assert_eq!(
        joint.native_options.get(&name),
        Some(&NativeOption::Bool(
            cadmpeg_ir::design::dimension::Dimension::Literal(false)
        ))
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::AssemblyJointStateNative.kind()));
}

#[test]
fn tmp_probe() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/f3d");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        eprintln!("TMPFILE {name} {}", bytes.len());
        let result = F3dCodec.decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default());
        if let Ok(result) = result {
            for loss in &result.report().losses {
                let code = format!("{:?}", loss.code);
                if code.contains("assembly") || code.contains("chamfer") {
                    eprintln!("TMPLOSS {name} {code}");
                }
            }
        }
    }
}
