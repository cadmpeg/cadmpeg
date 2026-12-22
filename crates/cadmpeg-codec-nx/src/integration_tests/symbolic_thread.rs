// SPDX-License-Identifier: Apache-2.0
//! Symbolic-thread witness extraction, neutral projection, and native admission.

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, CodecBackend, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::selection::Picks;

fn decode(selector: u8) -> cadmpeg_ir::codec::DecodeResult {
    let mut payload = vec![selector];
    for text in ["M Profile", "M3_x_0.5"] {
        payload.extend([3, u8::try_from(text.len() + 2).unwrap()]);
        payload.extend(text.as_bytes());
        payload.push(0);
    }
    // Shifted binary64 0.1 gives a point at z=25mm; preserve both copies.
    let tuple = [0, 0, 0x2f, 0xb9, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a];
    payload.extend(tuple);
    payload.extend(tuple);
    payload.extend([1, 3, 0xf0, 0, 0xf0, 255, 0xf1, 1, 0, 255]);
    payload.extend(b"\x03\x05Cut\0");
    let part = crate::test_support::test_om::composed_feature_history_payload(
        &[(&[0xff; 4], "SYMBOLIC_THREAD", payload)],
        &[],
    );
    let file =
        crate::test_support::test_prt::prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", part)]);
    crate::NxCodec
        .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
        .unwrap()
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
    let validation = cadmpeg_ir::validate_neutral_with_source_fidelity(&ir, &fidelity).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    crate::test_support::with_decode_context(|ctx| {
        assert!(<crate::NxCodec as CodecBackend>::validate_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            &ir,
            None
        )
        .unwrap()
        .is_empty());
        let mut invalid = wire.clone();
        invalid["construction"]["coordinates"][2]["value"] = cadmpeg_core::json!(1.0);
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
            .set_arena(ctx, "feature_symbolic_threads", &[invalid])
            .unwrap();
        let findings = <crate::NxCodec as CodecBackend>::validate_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            &ir,
            None,
        )
        .unwrap();
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("value"));
        let mut null = wire;
        null["construction"] = serde_json::Value::Null;
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
            .set_arena(ctx, "feature_symbolic_threads", &[null])
            .unwrap();
        let findings = <crate::NxCodec as CodecBackend>::validate_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            &ir,
            None,
        )
        .unwrap();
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
