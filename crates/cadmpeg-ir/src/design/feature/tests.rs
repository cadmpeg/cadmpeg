// SPDX-License-Identifier: Apache-2.0
//! The native geometry statement on the wire.

use super::{FeatureOperation, NativeGeometry};
use cadmpeg_core::serde_erase::json;

#[test]
fn native_geometry_round_trips_with_unknown_absent() {
    for (geometry, wire) in [
        (None, None),
        (Some(NativeGeometry::None), Some("none")),
        (Some(NativeGeometry::Unread), Some("unread")),
    ] {
        let mut operation = FeatureOperation::native(crate::codec_name!("test:object"));
        let FeatureOperation::Native {
            geometry: field, ..
        } = &mut operation
        else {
            panic!("native operation");
        };
        *field = geometry;
        let value = json::to_value(&operation).unwrap();
        match wire {
            Some(wire) => assert_eq!(value["value"]["geometry"].as_str(), Some(wire)),
            None => assert!(value["value"].get("geometry").is_none()),
        }
        assert_eq!(
            json::from_value::<FeatureOperation>(value).unwrap(),
            operation
        );
    }
}
