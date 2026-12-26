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
