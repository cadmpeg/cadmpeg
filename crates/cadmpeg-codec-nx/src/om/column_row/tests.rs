// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn column_row_slots_reject_out_of_lane_wire_indices() {
    for value in 0..=u8::MAX {
        let decoded = json::from_value::<super::ColumnRowSlot>(value.into());
        assert_eq!(decoded.is_ok(), value < 4);
        if let Ok(slot) = decoded {
            assert_eq!(json::to_value(slot).unwrap(), cadmpeg_core::json!(value));
        }
    }
}
