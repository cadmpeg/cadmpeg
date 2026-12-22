// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::BooleanOp;
use serde_json::Value;

use super::*;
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
