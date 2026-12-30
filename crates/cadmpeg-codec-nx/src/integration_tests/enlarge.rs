// SPDX-License-Identifier: Apache-2.0
//! ENLARGE extraction, unresolved semantics, and registered native admission.

use super::decode_single_operation;
use crate::test_support::native_findings;
use crate::test_support::set_nx_arena;
use cadmpeg_core::serde_erase::json;

fn decode(selector: u8) -> cadmpeg_ir::codec::DecodeResult {
    let mut prefix = vec![selector, 0, 0, 1, 0, 0xf0, 0, 0xf1, 1, 0, 0x80, 0];
    prefix.extend([0, 0, 0, 0, 0, 0, 0xff, 0, 5, 2, 0xa0, 0x4c, 0x4a, 1, 5]);
    prefix.extend([0x2f, 0xf0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    prefix.extend([1, 3, 8, 2, 0xf0, 2, 0xf0, 3, 0xf0, 4, 0xf0, 5]);
    prefix.extend([
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0,
    ]);
    decode_single_operation("ENLARGE", prefix)
}

#[test]
fn enlarge_pipeline_resolves_the_owning_class_without_inventing_face_roles() {
    let result = decode(3);
    let namespace = result.ir().native.namespace_any("nx").unwrap();
    let records = &namespace.arenas()["feature_enlarge_construction_envelopes"];
    assert_eq!(records.len(), 1);
    let wire = json::to_value(&records[0]).unwrap();
    assert_eq!(wire["parameter_class_index"], 3);
    assert_eq!(wire["scalars"], cadmpeg_core::json!([1.0, 0.0, 0.0, 0.0]));
    assert_eq!(
        wire["raw_scalars"],
        cadmpeg_core::json!(["2ff0000000000000", "00", "00", "00"])
    );
    assert_eq!(wire["byte_len"], 63);
    let cadmpeg_ir::design::feature::FeatureOperation::Extend(extend) =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("extend operation")
    };
    assert!(matches!(
        extend.edges.picks,
        cadmpeg_ir::design::selection::Picks::Unread
    ));
    assert!(extend.method.is_none());
    let (mut ir, _report, fidelity) = result.into_parts();
    let validation =
        cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    crate::test_support::with_decode_context(|ctx| {
        assert!(native_findings(ctx, &ir).is_empty());
        let mut invalid = wire;
        invalid["scalars"][0] = cadmpeg_core::json!(2.0);
        set_nx_arena(
            ctx,
            &mut ir,
            "feature_enlarge_construction_envelopes",
            &[&invalid],
        );
        let findings = native_findings(ctx, &ir);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("values must match raw_values"));
    });
    for selector in [0, 1, 4] {
        let result = decode(selector);
        assert!(!result
            .ir()
            .native
            .namespace_any("nx")
            .unwrap()
            .arenas()
            .contains_key("feature_enlarge_construction_envelopes"));
    }
}

#[test]
fn enlarge_rejects_ambiguous_duplicated_parameter_class_table() {
    let mut prefix = vec![3, 0, 0, 1, 0, 0xf0, 0, 0xf1, 1, 0, 0x80, 0];
    prefix.extend([0, 0, 0, 0, 0, 0, 0xff, 0, 5, 2, 0xa0, 0x4c, 0x4a, 1, 5]);
    prefix.extend([0x2f, 0xf0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    prefix.extend([1, 3, 8, 2, 0xf0, 2, 0xf0, 3, 0xf0, 4, 0xf0, 5]);
    prefix.extend([
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0,
    ]);
    let part = crate::test_support::test_om::composed_feature_history_payload_with_classes(
        &[(&[0xff; 4], "ENLARGE", prefix)],
        &["UGS::MODIFYSRF_isotrim_parms"],
        &[],
    );
    let result = crate::test_support::decode_prt(crate::test_support::test_prt::ug_part_prt(part));
    assert!(!result
        .ir()
        .native
        .namespace_any("nx")
        .unwrap()
        .arenas()
        .contains_key("feature_enlarge_construction_envelopes"));
}
