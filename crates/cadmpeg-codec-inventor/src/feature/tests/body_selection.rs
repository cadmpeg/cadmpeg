// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_fixtures::{content_at, parse};

#[test]
fn body_selector_rejects_wrong_marker_and_unbounded_count() {
    for (list, reason) in [
        (vec![8, 0, 0, 0x30, 0, 0, 0, 0], "marker"),
        (
            vec![
                2, 0, 0, 0x30, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0,
            ],
            "count exceeds remaining payload",
        ),
    ] {
        let mut bytes = content_at(9, 16, &[]);
        bytes.extend(list);
        parse(&bytes, |ctx, view| {
            let error =
                super::super::feature_property_parser(super::super::motion::BODY_SELECTION_TYPE)
                    .expect("body selector parser")
                    .parse(ctx, view, 16)
                    .expect_err("invalid body selector");
            assert!(error.to_string().contains(reason));
        });
    }
}
