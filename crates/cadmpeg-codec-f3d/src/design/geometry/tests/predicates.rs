// SPDX-License-Identifier: Apache-2.0

use super::super::*;
#[test]
fn numerical_audit_area_keeps_translated_square() {
    for offset in [0., 1e8] {
        let p = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
            .map(|p| Point2::new(offset + p[0], offset + p[1]));
        assert_eq!(signed_polygon_area(&p), 1.);
    }
}
