// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::topology::Unstated;

use crate::loss::SolidEdgeLossCode;
use crate::test_support::{decode, design_errors, feature_with_groups, Object};

const CLASSES: [&str; 9] = [
    "ReferencePlaneObject",
    "CLSID_JMConstruction",
    "CLSID_JMGroup",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JMSketch3D",
    "CLSID_JLine",
    "CLSID_JPointSet",
    "CLSID_JMCoordinateSystem",
];

fn construction_body(name: &[u8]) -> Vec<u8> {
    let mut body = vec![0_u8; 64];
    body.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    body.extend_from_slice(name);
    body
}

fn line_body(start: [f64; 3], dir: [f64; 3], len: f64) -> Vec<u8> {
    let mut body = vec![0_u8; 77 - 8];
    body[0] = 3;
    for (i, v) in start.into_iter().enumerate() {
        let at = 1 + i * 8;
        body[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in dir.into_iter().enumerate() {
        let at = 25 + i * 8;
        body[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    body[49..57].copy_from_slice(&0.0_f64.to_le_bytes());
    body[57..65].copy_from_slice(&len.to_le_bytes());
    body
}

fn sketch_3d_doc(with_sketch: bool, include_unread: bool) -> cadmpeg_ir::codec::DecodeResult {
    let mut body = construction_body(b"JMSketch3DFeatureRecompute\0");
    body.resize(body.len() + 88, 0);
    body.extend_from_slice(&0x10_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&200_u32.to_le_bytes());
    let mut extra = Vec::new();
    if with_sketch {
        let mut sk = vec![0_u8; 16 - 4];
        let ids: Vec<u32> = if include_unread {
            vec![310, 311]
        } else {
            vec![310]
        };
        sk.extend_from_slice(&u32::try_from(ids.len()).unwrap().to_le_bytes());
        sk.resize(sk.len() + ids.len().div_ceil(8), 0);
        for id in &ids {
            sk.extend_from_slice(&id.to_le_bytes());
        }
        extra.push(Object {
            id: 200,
            form: 5,
            flags: 0,
            body: sk,
        });
        extra.push(Object {
            id: 310,
            form: 6,
            flags: 0,
            body: line_body([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.05),
        });
        if include_unread {
            extra.push(Object {
                id: 311,
                form: 0,
                flags: 0,
                body: vec![0_u8; 32],
            });
        }
    } else {
        extra.push(Object {
            id: 200,
            form: 0,
            flags: 0,
            body: vec![0_u8; 32],
        });
    }
    decode(feature_with_groups(body, extra, &CLASSES))
}

fn curve_by_table_doc(points: &[[f64; 3]], valid_class: bool) -> cadmpeg_ir::codec::DecodeResult {
    let mut body = construction_body(b"JMCurveByTableFeatureAssocFunc\0");
    body.resize(body.len() + 60, 0);
    body.extend_from_slice(&0x10_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&200_u32.to_le_bytes());
    body.extend_from_slice(&[0_u8; 16]);
    body.extend_from_slice(&0x10_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&201_u32.to_le_bytes());
    let mut ps = vec![0_u8; 408 - 8];
    ps.extend_from_slice(&u32::try_from(points.len()).unwrap().to_le_bytes());
    for pt in points {
        for v in pt {
            ps.extend_from_slice(&v.to_le_bytes());
        }
    }
    let extra = vec![
        Object {
            id: 200,
            form: if valid_class { 7 } else { 0 },
            flags: 0,
            body: ps,
        },
        Object {
            id: 201,
            form: 8,
            flags: 0,
            body: vec![0_u8; 16],
        },
    ];
    decode(feature_with_groups(body, extra, &CLASSES))
}

#[test]
fn spatial_sketch_reads_lines_marks_unread_members_and_refuses_wrong_class() {
    let clean = sketch_3d_doc(true, false);
    assert!(matches!(
        &clean.ir().design.features[0].definition.operation,
        FeatureOperation::SpatialSketch(_)
    ));
    assert_eq!(clean.ir().design.spatial_sketches.len(), 1);
    assert_eq!(clean.ir().design.spatial_sketch_entities.len(), 1);
    assert_eq!(clean.ir().design.features[0].unstated, None);
    assert!(clean.report().losses.iter().any(|l| l.code.local_code()
        == SolidEdgeLossCode::FeatureSpatialSketchAssumed
            .note("")
            .code
            .local_code()));
    assert!(design_errors(&clean).is_empty());

    let partial = sketch_3d_doc(true, true);
    assert_eq!(
        partial.ir().design.features[0].unstated,
        Some(Unstated::Members)
    );
    assert_eq!(partial.ir().design.spatial_sketch_entities.len(), 1);

    let refused = sketch_3d_doc(false, false);
    assert!(matches!(
        &refused.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(refused
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "feature.extent-unread"));
}

#[test]
fn curve_by_table_reads_closed_and_open_splines_and_refuses_bad_table() {
    let closed = curve_by_table_doc(
        &[
            [0.0, 0.0, 0.0],
            [0.1, 0.0, 0.0],
            [0.1, 0.1, 0.0],
            [0.0, 0.0, 0.0],
        ],
        true,
    );
    let FeatureOperation::Curve(curve) = &closed.ir().design.features[0].definition.operation
    else {
        panic!("expected curve");
    };
    let CurveDefinition::Spline(spline) = &curve.definition else {
        panic!("expected spline");
    };
    assert_eq!(spline.closed, Some(Dimension::Literal(true)));
    assert_eq!(spline.points.len(), 3);
    assert!(closed.report().losses.iter().any(|l| l.code.local_code()
        == SolidEdgeLossCode::FeatureCurveByTableAssumed
            .note("")
            .code
            .local_code()));
    assert!(design_errors(&closed).is_empty());

    let open = curve_by_table_doc(&[[0.0, 0.0, 0.0], [0.1, 0.0, 0.0]], true);
    let FeatureOperation::Curve(curve) = &open.ir().design.features[0].definition.operation else {
        panic!("expected curve");
    };
    let CurveDefinition::Spline(spline) = &curve.definition else {
        panic!("expected spline");
    };
    assert_eq!(spline.closed, Some(Dimension::Literal(false)));
    assert_eq!(spline.points.len(), 2);

    for refused in [
        curve_by_table_doc(&[[0.0, 0.0, 0.0]], true),
        curve_by_table_doc(&[[0.0, 0.0, 0.0], [0.1, 0.0, 0.0]], false),
    ] {
        assert!(matches!(
            &refused.ir().design.features[0].definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
    }
}

#[test]
fn curve_by_table_and_sketch_3d_charge_entity_budget() {
    use std::io::Cursor;

    use cadmpeg_core::decode::ResourceDimension;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let mut body = construction_body(b"JMCurveByTableFeatureAssocFunc\0");
    body.resize(body.len() + 60, 0);
    body.extend_from_slice(&0x10_u32.to_le_bytes());
    body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    body.extend_from_slice(&200_u32.to_le_bytes());
    let mut ps = vec![0_u8; 408 - 8];
    let count = 250_u32;
    ps.extend_from_slice(&count.to_le_bytes());
    for i in 0..count {
        for v in [f64::from(i) * 0.001, 0.0, 0.0] {
            ps.extend_from_slice(&v.to_le_bytes());
        }
    }
    let curve_bytes = feature_with_groups(
        body,
        vec![Object {
            id: 200,
            form: 7,
            flags: 0,
            body: ps,
        }],
        &CLASSES,
    );
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 200;
    let err = crate::SolidEdgeCodec
        .decode(&mut Cursor::new(curve_bytes), &options)
        .unwrap_err();
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
    ));

    let mut sk_body = construction_body(b"JMSketch3DFeatureRecompute\0");
    sk_body.resize(sk_body.len() + 88, 0);
    sk_body.extend_from_slice(&0x10_u32.to_le_bytes());
    sk_body.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    sk_body.extend_from_slice(&200_u32.to_le_bytes());
    let mut sk = vec![0_u8; 16 - 4];
    sk.extend_from_slice(&count.to_le_bytes());
    sk.resize(sk.len() + usize::try_from(count).unwrap().div_ceil(8), 0);
    for i in 0..count {
        sk.extend_from_slice(&(1000 + i).to_le_bytes());
    }
    let sk_bytes = feature_with_groups(
        sk_body,
        vec![Object {
            id: 200,
            form: 5,
            flags: 0,
            body: sk,
        }],
        &CLASSES,
    );
    let err = crate::SolidEdgeCodec
        .decode(&mut Cursor::new(sk_bytes), &options)
        .unwrap_err();
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
    ));
}
