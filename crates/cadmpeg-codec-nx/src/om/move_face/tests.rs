// SPDX-License-Identifier: Apache-2.0
use super::{CoreView, MoveFaceCore};
use crate::test_support::test_bytes::with_byte;
use cadmpeg_core::serde_erase::json;

use crate::test_support::move_face::core;

#[test]
fn move_face_core_wire_rejects_incomplete_storage_and_trailing_lane() {
    let bytes = core(4);
    for len in 0..bytes.len() - 1 {
        assert!(CoreView::parse(&bytes[..len]).is_none(), "prefix {len}");
    }
    let wire = json::to_value(cadmpeg_ir::native::bytes::NativeBytes::from(bytes.clone())).unwrap();
    let decoded: MoveFaceCore = json::from_value(wire.clone()).unwrap();
    assert_eq!(decoded.as_bytes().len(), bytes.len());
    assert_eq!(json::to_value(decoded).unwrap(), wire);
    let mut extra = bytes.clone();
    extra.extend([1, 2]);
    assert!(json::from_value::<MoveFaceCore>(
        json::to_value(cadmpeg_ir::native::bytes::NativeBytes::from(extra)).unwrap()
    )
    .is_err());
    let view = CoreView::parse(&bytes).unwrap();
    for at in [
        0,
        view.relation_start + 1,
        view.groups_start + 2,
        view.images_start,
        view.images_start + 6,
        bytes.len() - 3,
    ] {
        assert!(
            CoreView::parse(&with_byte(&bytes, at, 0)).is_none(),
            "mutation {at}"
        );
    }
}

#[test]
fn move_face_retained_core_honors_native_serialization_limits() {
    #[derive(serde::Serialize)]
    struct Record {
        id: &'static str,
        core: MoveFaceCore,
    }
    let bytes = cadmpeg_ir::native::bytes::NativeBytes::from(core(2));
    let value = json::to_value(bytes).unwrap();
    let record = Record {
        id: "nx:feature:core#0",
        core: json::from_value(value.clone()).unwrap(),
    };
    let wire = cadmpeg_core::json!({"id": record.id, "core": value});
    cadmpeg_test_support::native_serialization::assert_native_limit(&record, wire);
}
