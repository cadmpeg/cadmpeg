// SPDX-License-Identifier: Apache-2.0
//! `EXTRACT_FACE` extraction and composed neutral, fidelity, and native admission.

use super::decode_single_operation;
use crate::test_support::native_findings;
use crate::test_support::set_nx_arena;
use cadmpeg_core::serde_erase::json;

fn decode(selector: u8) -> cadmpeg_ir::codec::DecodeResult {
    let mut prefix = vec![selector, 0, 0, 1, 0];
    for _ in 0..4 {
        prefix.extend([1, 0, 0, 0, 0]);
    }
    prefix.extend([0; 6]);
    prefix.extend([1, 3, 7, 0, 0x80, 1, 7, 0, 0x80, 1]);
    prefix.extend([1, 1, 255, 0, 0, 0, 0, 0, 0, 3, 4, 0xc3, 0xa9, 0]);
    decode_single_operation("EXTRACT_FACE", prefix)
}

#[test]
fn extract_face_pipeline_retains_relations_without_inventing_authored_face_roles() {
    let result = decode(3);
    let records = &result.ir().native.namespace_any("nx").unwrap().arenas()
        ["feature_extract_face_construction_envelopes"];
    assert_eq!(records.len(), 1);
    let wire = json::to_value(&records[0]).unwrap();
    let relation = cadmpeg_core::json!({"key":7,"left":{"object_index":0,"raw_object_index":"00"},"right":{"object_index":1,"raw_object_index":"8001"}});
    assert_eq!(
        wire["lanes"],
        cadmpeg_core::json!([[relation.clone(), relation], []])
    );
    assert_eq!(wire["navigator_text"], "é");
    assert_eq!(wire["byte_len"], 55);
    let cadmpeg_ir::design::feature::FeatureOperation::Extract(extract) =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("extract operation")
    };
    assert!(matches!(
        extract.source.picks,
        cadmpeg_ir::design::selection::Picks::Unread
    ));
    assert_eq!(extract.reversed, None);
    let (mut ir, _report, fidelity) = result.into_parts();
    let validation =
        cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    crate::test_support::with_decode_context(|ctx| {
        assert!(native_findings(ctx, &ir).is_empty());
        let mut invalid = wire;
        invalid["lanes"][0][0]["right"]["object_index"] = cadmpeg_core::json!(2);
        set_nx_arena(
            ctx,
            &mut ir,
            "feature_extract_face_construction_envelopes",
            &[&invalid],
        );
        let findings = native_findings(ctx, &ir);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("value or width mismatch"));
    });
    for selector in [0, 1, 4] {
        assert!(!decode(selector)
            .ir()
            .native
            .namespace_any("nx")
            .unwrap()
            .arenas()
            .contains_key("feature_extract_face_construction_envelopes"));
    }
}

#[test]
fn extract_face_rejects_ambiguous_duplicated_parameter_class_table() {
    let mut prefix = vec![3, 0, 0, 1, 0];
    for _ in 0..4 {
        prefix.extend([1, 0, 0, 0, 0]);
    }
    prefix.extend([0; 6]);
    prefix.extend([1, 3, 7, 0, 0x80, 1, 7, 0, 0x80, 1]);
    prefix.extend([1, 1, 255, 0, 0, 0, 0, 0, 0, 3, 4, 0xc3, 0xa9, 0]);
    let part = crate::test_support::test_om::composed_feature_history_payload_with_classes(
        &[(&[0xff; 4], "EXTRACT_FACE", prefix)],
        &["UGS::ModlFeature::ExtractFaceParms"],
        &[],
    );
    let result = crate::test_support::decode_prt(crate::test_support::test_prt::ug_part_prt(part));
    assert!(!result
        .ir()
        .native
        .namespace_any("nx")
        .unwrap()
        .arenas()
        .contains_key("feature_extract_face_construction_envelopes"));
}
