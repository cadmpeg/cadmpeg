// SPDX-License-Identifier: Apache-2.0
//! Symbolic-thread witness extraction, neutral projection, and native admission.

use super::decode_single_operation;
use crate::test_support::native_findings;
use crate::test_support::set_nx_arena;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::selection::Picks;

fn decode(selector: u8) -> cadmpeg_ir::codec::DecodeResult {
    decode_with_profile(selector, "M Profile")
}

fn decode_with_profile(selector: u8, profile: &str) -> cadmpeg_ir::codec::DecodeResult {
    let mut payload = vec![selector];
    for text in [profile, "M3_x_0.5"] {
        payload.extend([3, u8::try_from(text.len() + 2).unwrap()]);
        payload.extend(text.as_bytes());
        payload.push(0);
    }
    let tuple = [0, 0, 0x2f, 0xb9, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a];
    payload.extend(tuple);
    payload.extend(tuple);
    payload.extend([1, 3, 0xf0, 0, 0xf0, 255, 0xf1, 1, 0, 255]);
    payload.extend(b"\x03\x05Cut\0");
    decode_single_operation("SYMBOLIC_THREAD", payload)
}

#[test]
fn symbolic_thread_pipeline_checks_witness_without_inventing_faces_or_extent() {
    let result = decode(3);
    let wire = json::to_value(
        &result.ir().native.namespace_any("nx").unwrap().arenas()["feature_symbolic_threads"][0],
    )
    .unwrap();
    assert_eq!(wire["construction"]["parameter_class_index"], 3);
    assert_eq!(
        wire["construction"]["coordinates"][2],
        cadmpeg_core::json!({"value":0.1,"raw":"2fb999999999999a"})
    );
    assert_eq!(wire["construction"]["byte_len"], 30);
    let FeatureOperation::Thread(thread) = &result.ir().design.features[0].definition.operation
    else {
        panic!("thread")
    };
    assert!(matches!(thread.face.picks, Picks::Unread));
    assert!(
        matches!(thread.spec.major_diameter, Some(Dimension::Literal(value)) if value.get() == 3.0)
    );
    assert!(thread.spec.length.is_none());
    let (mut ir, _report, fidelity) = result.into_parts();
    let validation =
        cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    crate::test_support::with_decode_context(|ctx| {
        assert!(native_findings(ctx, &ir).is_empty());
        let mut invalid = wire.clone();
        invalid["construction"]["coordinates"][2]["value"] = cadmpeg_core::json!(1.0);
        set_nx_arena(ctx, &mut ir, "feature_symbolic_threads", &[&invalid]);
        let findings = native_findings(ctx, &ir);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("value"));
        let mut null = wire;
        null["construction"] = serde_json::Value::Null;
        set_nx_arena(ctx, &mut ir, "feature_symbolic_threads", &[&null]);
        let findings = native_findings(ctx, &ir);
        assert_eq!(findings.len(), 1);
        assert!(findings[0]
            .message
            .contains("construction: this key states a value"));
    });
    for selector in [0, 1, 4] {
        let result = decode(selector);
        let wire = json::to_value(
            &result.ir().native.namespace_any("nx").unwrap().arenas()["feature_symbolic_threads"]
                [0],
        )
        .unwrap();
        assert!(wire.get("construction").is_none());
        let FeatureOperation::Thread(thread) = &result.ir().design.features[0].definition.operation
        else {
            panic!("thread")
        };
        assert!(thread.spec.major_diameter.is_none());
    }
}

#[test]
fn a_thread_without_a_profile_keeps_its_designation_as_a_native_option() {
    let result = decode_with_profile(3, " ");
    let FeatureOperation::Thread(thread) = &result.ir().design.features[0].definition.operation
    else {
        panic!("thread")
    };
    assert!(thread.spec.standard.is_none());
    assert!(thread
        .native_options
        .iter()
        .any(|(key, _)| key.as_str() == "nx:thread_size"));
}

#[test]
fn symbolic_thread_rejects_ambiguous_duplicated_parameter_class_table() {
    let mut payload = vec![3];
    for text in ["M Profile", "M3_x_0.5"] {
        payload.extend([3, u8::try_from(text.len() + 2).unwrap()]);
        payload.extend(text.as_bytes());
        payload.push(0);
    }
    let tuple = [0, 0, 0x2f, 0xb9, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a];
    payload.extend(tuple);
    payload.extend(tuple);
    payload.extend([1, 3, 0xf0, 0, 0xf0, 255, 0xf1, 1, 0, 255]);
    payload.extend(b"\x03\x05Cut\0");
    let part = crate::test_support::test_om::composed_feature_history_payload_with_classes(
        &[(&[0xff; 4], "SYMBOLIC_THREAD", payload)],
        &["UGS::SYMB_THD_PARMS"],
        &[],
    );
    let result = crate::test_support::decode_prt(crate::test_support::test_prt::ug_part_prt(part));
    let wire = json::to_value(
        &result.ir().native.namespace_any("nx").unwrap().arenas()["feature_symbolic_threads"][0],
    )
    .unwrap();
    assert!(wire.get("construction").is_none());
}
