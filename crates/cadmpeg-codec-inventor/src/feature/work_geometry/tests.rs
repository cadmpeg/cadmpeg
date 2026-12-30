// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use cadmpeg_ir::math::{Point3, Vector3};

use super::frame;
use crate::feature::tests::{segment, test_label, work_axis, work_point};
use crate::feature::PmDcFeatureProperty;
use crate::label::{ClassId, PmDcFeatureLabel};

fn properties(
    records: &[PmDcFeatureProperty],
) -> HashMap<(&str, u32), Option<&PmDcFeatureProperty>> {
    records
        .iter()
        .map(|record| {
            (
                (
                    record.identity.segment_token.as_str(),
                    record.identity.record_ordinal,
                ),
                Some(record),
            )
        })
        .collect()
}

fn label(owner: u32, parts: &[u32]) -> PmDcFeatureLabel {
    let one_based = parts.iter().map(|ordinal| ordinal + 1).collect::<Vec<_>>();
    test_label(
        owner,
        7,
        ClassId::try_from("0".repeat(32)).expect("class"),
        &one_based,
    )
}

#[test]
fn frame_takes_the_point_origin_and_the_axis_directions_in_label_order() {
    let records = vec![
        work_axis(11, [0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        work_axis(12, [0.0, 0.0, 0.0], [0.0, 2.0, 0.0]),
        work_axis(13, [0.0, 0.0, 0.0], [0.0, 0.0, 2.0]),
        work_point(14, [1.0, 2.0, 3.0]),
    ];
    let map = properties(&records);
    let token = segment();
    let label = label(10, &[11, 12, 13, 14]);
    let admitted = frame(Some(&label), token.as_str(), &map).expect("orthonormal frame");
    assert_eq!(admitted.origin.get(), Point3::new(10.0, 20.0, 30.0));
    assert_eq!(Vector3::from(admitted.x_axis), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(Vector3::from(admitted.y_axis), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(Vector3::from(admitted.z_axis), Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn frame_refuses_axes_that_are_not_a_right_handed_orthonormal_frame() {
    let token = segment();
    for (spans, why) in [
        (
            vec![[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 0.0]],
            "zero span",
        ),
        (
            vec![[2.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0]],
            "parallel axes",
        ),
        (
            vec![[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, -2.0]],
            "left-handed",
        ),
        (vec![[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]], "two axes"),
    ] {
        let mut records = spans
            .iter()
            .enumerate()
            .map(|(index, span)| {
                work_axis(
                    11 + u32::try_from(index).expect("fixture index fits u32"),
                    [0.0; 3],
                    *span,
                )
            })
            .collect::<Vec<_>>();
        records.push(work_point(20, [0.0; 3]));
        let map = properties(&records);
        let parts = records
            .iter()
            .map(|record| record.identity.record_ordinal)
            .collect::<Vec<_>>();
        let label = label(10, &parts);
        assert!(frame(Some(&label), token.as_str(), &map).is_none(), "{why}");
    }
}
