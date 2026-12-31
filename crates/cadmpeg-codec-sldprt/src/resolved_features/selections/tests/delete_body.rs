// SPDX-License-Identifier: Apache-2.0
//! Compact delete-body selection decode and native-store tests.

use cadmpeg_test_support::bytes::{push_fields, set_fields};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn decode_and_validate_compact_delete_body_selection() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Body-Delete/Keep 1" Type="Body-Delete/Keep " id="41"/></Keywords>"#,
    ));
    let mut payload =
        resolved_feature_classes_with_ids(&[("moDeleteBody_c", "Body-Delete/Keep 1", 41)]);
    payload.extend([0xff, 0xff, 0x01, 0x00]);
    payload.extend(18u16.to_le_bytes());
    payload.extend(b"moDeleteBodyData_c");
    payload.extend([0x08, 0x00]);
    let token = 0x89a4u16;
    let mut state = [0u8; 83];
    state[0..2].copy_from_slice(&token.to_le_bytes());
    set_fields(&mut state, "@2 2b 80 02 00 00 00 00 00 00 u32:287 u32:287");
    state[47..63].fill(0xff);
    payload.extend(state);
    push_fields(
        &mut payload,
        "30 80 u32:1 00*4 u32:11000 00*8 u32:2 u32:287 u32:115",
    );
    payload.extend(u32::MAX.to_le_bytes());
    payload.extend([0; 12]);
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("body delete/keep feature(s)")));
    let native = sldprt_native(decoded.ir());
    let [selection] = native.feature_input_lanes[0].body_selections.as_slice() else {
        panic!("one compact body selection");
    };
    assert_eq!(selection.local_body_ids, [287, 115]);
    assert_eq!(selection.body_state_ids, [287]);
    assert_eq!(
        selection.mode,
        Some(crate::records::BodyRetention::DeleteSelected)
    );

    assert!(selection.feature_ref.starts_with("sldprt:history:feature#"));
    let delete_feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Body-Delete/Keep 1"))
        .expect("delete-body feature");
    let cadmpeg_ir::design::feature::FeatureOperation::DeleteBodies(delete) =
        &delete_feature.definition.operation
    else {
        panic!("delete bodies")
    };
    assert_eq!(
        delete.retain,
        Some(cadmpeg_ir::design::ops::body::Retention::DeleteSelected)
    );
    let cadmpeg_ir::design::selection::Picks::Named(bodies) = &delete.bodies.picks else {
        panic!("named bodies")
    };
    assert_eq!(bodies.as_slice().len(), 2);
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();

    let mut native = native;
    let stored = |native: &crate::native::SldprtNative| {
        native.store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut cadmpeg_ir::NativeNamespace::default(),
            cadmpeg_ir::units::Tolerances::default().linear,
        )
    };
    stored(&native).unwrap();
    let lane = &mut native.feature_input_lanes[0];
    lane.native_payload = [lane.native_payload.as_ref(), &[1, 2, 3, 4]]
        .concat()
        .into();
    stored(&native).expect_err("a body list that does not end its object");
}
