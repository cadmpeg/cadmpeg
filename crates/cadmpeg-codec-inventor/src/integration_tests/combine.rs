// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::report::loss::LossKind;
use serde_json::Value;

use super::*;
use crate::loss::InventorLossCode;
use crate::test_support::{combine::document, test_fixtures::parse};

#[test]
fn combine_decode_dispatches_slots_and_retains_the_target_result() {
    for (value, expected) in [
        (2, BooleanOp::Cut),
        (3, BooleanOp::Join),
        (4, BooleanOp::Intersect),
    ] {
        for keep in [false, true] {
            let bytes = document(value, keep);
            let (ir, _, _) = InventorCodec
                .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
                .expect("synthetic Combine decode")
                .into_parts();
            assert_eq!(ir.design.features.len(), 1);
            let properties = ir
                .native
                .namespace_any("inventor")
                .expect("Inventor native namespace")
                .arena_as::<Value>("pm_dc_feature_properties")
                .expect("synthetic Combine graph");
            let target = properties[4]["id"]
                .as_str()
                .expect("native property identity");
            let tool = properties[5]["id"]
                .as_str()
                .expect("native property identity");
            let feature = &ir.design.features[0];
            let FeatureOperation::Combine(combine) = &feature.definition.operation else {
                panic!("design Combine")
            };
            assert_eq!(combine.op.as_ref(), Some(&expected));
            assert_eq!(
                combine.tools_after,
                Some(if keep {
                    ToolDisposition::Kept
                } else {
                    ToolDisposition::Consumed
                })
            );
            let target_wire = serde_json::to_string(&combine.target).expect("target selection");
            let tool_wire = serde_json::to_string(&combine.tools).expect("tool selection");
            assert!(target_wire.contains(target));
            assert!(tool_wire.contains(tool));
            assert_eq!(properties[0]["kind"]["items"]["references"][0]["index"], 6);
            parse(&[], |ctx, _| {
                let findings = InventorCodec
                    .validate_native(ctx, &ir, None)
                    .expect("native validation");
                assert!(findings.is_empty(), "{findings:?}");
            });
        }
    }
}

#[test]
fn body_selector_validation_checks_decoded_member_links() {
    let (mut ir, _, _) = InventorCodec
        .decode(
            &mut std::io::Cursor::new(document(3, false)),
            &DecodeOptions::default(),
        )
        .expect("synthetic Combine graph")
        .into_parts();
    let properties = ir
        .native
        .namespace_any("inventor")
        .expect("Inventor native namespace")
        .arena_as::<Value>("pm_dc_feature_properties")
        .expect("synthetic Combine graph");
    parse(&[], |ctx, _| {
        for (index, member_finding) in [(0, false), (8, true), (99, true)] {
            for qualified in [false, true] {
                let mut changed = properties.clone();
                changed[0]["kind"]["items"]["references"][0] =
                    json!({"index": index, "qualified": qualified});
                ir.native
                    .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
                    .set_arena(ctx, "pm_dc_feature_properties", &changed)
                    .expect("synthetic Combine graph");
                let findings = InventorCodec
                    .validate_native(ctx, &ir, None)
                    .expect("native validation");
                assert_eq!(
                    findings.iter().any(|finding| finding
                        .message
                        .contains("feature-property record or reference does not resolve")),
                    member_finding
                );
            }
        }
    });
}

/// The codes of the losses that name a retained feature.
fn operand_losses(bytes: Vec<u8>) -> Vec<LossKind> {
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("feature decode");
    assert_eq!(decoded.ir().design.features.len(), 1);
    assert!(matches!(
        decoded.ir().design.features[0].definition.operation,
        FeatureOperation::Native { .. }
    ));
    decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .filter(|code| code.local_code().ends_with("-operands-native"))
        .collect()
}

#[test]
fn a_feature_whose_operands_are_refused_charges_the_loss_of_its_family_once() {
    use crate::test_support::combine::feature_document;
    for (class, slots, code) in [
        (
            "1a7d751fd2119c54a00020803603c8c9",
            20,
            InventorLossCode::FeatureHoleOperandsNative,
        ),
        (
            "12963cb8d1118a2860008bb801f31bb0",
            10,
            InventorLossCode::FeatureShellOperandsNative,
        ),
        (
            "336723c07e40eacb2eff669e9add87f8",
            4,
            InventorLossCode::FeatureCombineOperandsNative,
        ),
        (
            "608ba39ed6117473279943ad7fbe0b63",
            6,
            InventorLossCode::FeatureStitchOperandsNative,
        ),
        (
            "686e16d3334f637161a6a19bdd3d2be8",
            4,
            InventorLossCode::FeatureDeleteFaceOperandsNative,
        ),
        (
            "07bf96d3344d4745cb00a48531198cd7",
            9,
            InventorLossCode::FeatureBendPartOperandsNative,
        ),
    ] {
        assert_eq!(
            operand_losses(feature_document(class, &vec![0; slots], Vec::new())),
            [code.kind()]
        );
    }
}

#[test]
fn a_face_deletion_with_an_unread_heal_mode_keeps_its_faces() {
    use crate::test_support::combine::delete_face_document;
    for controls in [[true, false], [false, false], [false, true]] {
        let decoded = InventorCodec
            .decode(
                &mut std::io::Cursor::new(delete_face_document(controls)),
                &DecodeOptions::default(),
            )
            .expect("DeleteFace decode");
        let [feature] = decoded.ir().design.features.as_slice() else {
            panic!("one DeleteFace feature");
        };
        let FeatureOperation::DeleteFaces(delete) = &feature.definition.operation else {
            panic!(
                "a DeleteFaces operation, not {:?}",
                feature.definition.operation
            );
        };
        assert_eq!(delete.heal, None);
        assert_eq!(delete.native_options.len(), 2);
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == InventorLossCode::FeatureDeleteFaceHealUnread.kind()));
    }
}
