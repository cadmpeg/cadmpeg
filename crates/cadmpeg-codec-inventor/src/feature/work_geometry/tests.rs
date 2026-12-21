// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;

use super::{
    axis, frame, native_losses, point, AXIS_NATIVE_KIND, FRAME_NATIVE_KIND, POINT_NATIVE_KIND,
};
use crate::feature::node::{Node, NodeKind};
use crate::feature::tests::{reference_list, segment, test_header, test_label};
use crate::feature::{
    ClassId, PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeaturePropertyPayload, WORK_AXIS_TYPE, WORK_POINT_TYPE,
};
use crate::record_identity::{Located, RecordTypeId};

fn finite(values: [f64; 3]) -> [FiniteReal; 3] {
    values.map(|value| FiniteReal::new(value).expect("finite"))
}

fn work_axis(ordinal: u32, origin: [f64; 3], span: [f64; 3]) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: 19,
            header: test_header(),
            kind: PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0,
                values: vec![0; 3],
                references: reference_list(&[]),
                marker: false,
                origin: finite(origin),
                span: finite(span),
                state: 0,
            },
        },
        RecordTypeId::from_bytes(WORK_AXIS_TYPE),
        segment(),
        ordinal,
    )
}

fn work_point(ordinal: u32, origin: [f64; 3]) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: 19,
            header: test_header(),
            kind: PmDcFeaturePropertyKind::WorkPoint {
                entity_flags: 0,
                values: vec![0; 3],
                origin: finite(origin),
                references: [reference_list(&[]), reference_list(&[])],
            },
        },
        RecordTypeId::from_bytes(WORK_POINT_TYPE),
        segment(),
        ordinal,
    )
}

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
fn axis_converts_centimetres_and_normalizes_the_span() {
    let record = work_axis(3, [1.0, 2.0, 3.0], [0.0, 0.0, 2.0]);
    let PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } = &record.kind else {
        panic!("work axis")
    };
    let admitted = axis(origin, span).expect("nonzero span");
    assert_eq!(admitted.origin.get(), Point3::new(10.0, 20.0, 30.0));
    assert_eq!(
        Vector3::from(admitted.direction),
        Vector3::new(0.0, 0.0, 1.0)
    );
}

#[test]
fn axis_refuses_a_zero_span() {
    let record = work_axis(3, [0.0; 3], [0.0; 3]);
    let PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } = &record.kind else {
        panic!("work axis")
    };
    assert!(axis(origin, span).is_none());
}

#[test]
fn point_converts_centimetres() {
    let record = work_point(3, [1.5, -2.0, 0.25]);
    let PmDcFeaturePropertyKind::WorkPoint { origin, .. } = &record.kind else {
        panic!("work point")
    };
    assert_eq!(
        point(origin).expect("finite origin").get(),
        Point3::new(15.0, -20.0, 2.5)
    );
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

#[test]
fn frame_refuses_a_label_without_exactly_one_point() {
    let token = segment();
    let records = vec![
        work_axis(11, [0.0; 3], [2.0, 0.0, 0.0]),
        work_axis(12, [0.0; 3], [0.0, 2.0, 0.0]),
        work_axis(13, [0.0; 3], [0.0, 0.0, 2.0]),
        work_point(14, [0.0; 3]),
        work_point(15, [1.0; 3]),
    ];
    let map = properties(&records);
    let label = label(10, &[11, 12, 13, 14, 15]);
    assert!(frame(Some(&label), token.as_str(), &map).is_none());
    assert!(frame(None, token.as_str(), &map).is_none());
}

fn node(kind: NodeKind) -> Node {
    Node::new(
        &work_axis(3, [0.0; 3], [1.0, 0.0, 0.0]).identity,
        "inventor:pmdc:feature-property#generated-3".to_owned(),
        0,
        None,
        kind,
    )
    .expect("node")
}

#[test]
fn native_losses_charge_each_work_geometry_node_that_stays_native() {
    let nodes = vec![
        node(NodeKind::WorkAxis(None)),
        node(NodeKind::WorkPoint(None)),
        node(NodeKind::WorkFrame(None)),
        node(NodeKind::WorkAxis(Some(
            axis(&finite([0.0; 3]), &finite([1.0, 0.0, 0.0])).expect("axis"),
        ))),
    ];
    let losses = native_losses(&nodes);
    assert_eq!(losses.len(), 3);
    let codes = losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [
            "feature.work-axis-span-native",
            "feature.work-point-origin-native",
            "feature.work-frame-axes-native",
        ]
    );
    for (node, family) in nodes.iter().zip([
        Some(AXIS_NATIVE_KIND),
        Some(POINT_NATIVE_KIND),
        Some(FRAME_NATIVE_KIND),
        None,
    ]) {
        assert_eq!(
            node.native(&crate::feature::operation::Operations::new()),
            family
        );
    }
}
