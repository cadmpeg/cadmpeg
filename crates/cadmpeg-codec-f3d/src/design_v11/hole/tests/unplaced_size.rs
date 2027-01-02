// SPDX-License-Identifier: Apache-2.0
//! A hole size that names no standard.

use super::*;

#[test]
fn a_hole_size_without_a_standard_name_stays_in_native_options() {
    let stated = document(DesignHoleExtent {
        leading_word: Some(located(HOLE_TAP_CLEARANCE)),
        standard: Some(DesignHoleStandard {
            offset: 0,
            standard: String::new(),
            fit: "Normal".to_owned(),
            size: "M4".to_owned(),
            fastener: "Socket Head".to_owned(),
        }),
        ..extent()
    })
    .stated();
    assert_eq!(hole(&stated).standard, None);
    for name in ["f3d:hole_fit", "f3d:hole_size", "f3d:hole_fastener"] {
        assert!(
            hole(&stated)
                .native_options
                .keys()
                .any(|key| key.as_str() == name),
            "{name}: {:?}",
            hole(&stated).native_options
        );
    }
}
