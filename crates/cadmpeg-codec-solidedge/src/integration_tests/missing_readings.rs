// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::Picks;

use crate::feature_list::feature_id;
use crate::loss::SolidEdgeLossCode;
use crate::test_support::missing_readings::{
    construction, construction_surface, external_extent, external_extent_objects, external_record,
    text_entries, FRAME, TEXTS,
};
use crate::test_support::{decode, design_errors, feature_with_groups};

const EXTERNAL: &str = "CLSID_JExtRefObject";
const POINT: [f64; 3] = [0.01, 0.02, 0.03];
const EPS_MM: f64 = 1e-9;
const KEYS: [&str; 3] = [
    "key-point-source-document",
    "key-point-source-occurrence",
    "key-point-own-occurrence",
];

fn charged(result: &DecodeResult, code: SolidEdgeLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code)
}

fn feature(result: &DecodeResult) -> &Feature {
    result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == feature_id(10))
        .unwrap()
}

fn extrude(result: &DecodeResult) -> &Extrude {
    let FeatureOperation::Extrude(extrude) = &feature(result).definition.operation else {
        panic!("expected extrusion");
    };
    extrude
}

fn assert_point(result: &DecodeResult, both: bool) {
    let limit = match extrude(result).span.as_ref().unwrap() {
        Span::Between { end, .. } if !both => end,
        Span::Symmetric {
            limit: Some(limit), ..
        } if both => limit,
        other => panic!("unexpected span {other:?}"),
    };
    let Limit::ToPoint(point) = limit.as_ref() else {
        panic!("expected point limit");
    };
    let position = point.resolved.as_ref().unwrap().get();
    for (found, expected) in [(position.x, 10.0), (position.y, 20.0), (position.z, 30.0)] {
        assert!((found - expected).abs() < EPS_MM);
    }
    let depth = (position.x - FRAME.origin[0] * 1000.0) * FRAME.normal[0]
        + (position.y - FRAME.origin[1] * 1000.0) * FRAME.normal[1]
        + (position.z - FRAME.origin[2] * 1000.0) * FRAME.normal[2];
    assert!((depth - 30.0).abs() < EPS_MM);
    let InputReference::Picks(selection) = point.inputs[0].reference.as_ref().unwrap() else {
        panic!("expected pick reference");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected native pick");
    };
    assert_eq!(
        picks.as_slice()[0].witness.as_ref().unwrap().point,
        point.resolved
    );
    assert!(!charged(result, SolidEdgeLossCode::FeatureExtentUnread));
    assert!(charged(
        result,
        SolidEdgeLossCode::FeatureExternalVertexAssumed
    ));
    assert!(design_errors(result).is_empty());
}

fn valid_body(vertex_class: bool) -> Vec<u8> {
    let mut body = external_record(POINT, vertex_class);
    body.extend(text_entries(&TEXTS));
    body
}

#[test]
fn external_point_and_three_texts_decode_without_vertex_geometry_class() {
    for side in [1.0, 2.0, 3.0] {
        let result = decode(external_extent(valid_body(false), EXTERNAL, side));
        assert_point(&result, side == 3.0);
        for (key, expected) in KEYS.into_iter().zip(TEXTS) {
            let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key).unwrap();
            let Some(NativeOption::Text(Dimension::Literal(text))) =
                extrude(&result).native_options.get(&key)
            else {
                panic!("expected link text");
            };
            assert_eq!(text.as_str(), expected);
        }
    }
}

#[test]
fn external_vertex_geometry_record_keeps_its_point_reading() {
    let result = decode(external_extent(valid_body(true), EXTERNAL, 2.0));
    assert_point(&result, false);
    assert!(charged(
        &result,
        SolidEdgeLossCode::FeatureKeyPointPickAssumed
    ));
}

#[test]
fn unread_link_texts_keep_the_finite_point_and_charge_the_assumption() {
    let mut cases = Vec::new();
    let mut at = 0;
    for text in TEXTS {
        let mut texts = text_entries(&TEXTS);
        texts[at + 4..at + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        cases.push(texts);
        at += 8 + text.encode_utf16().count() * 2;
    }
    let mut invalid_utf16 = text_entries(&TEXTS);
    invalid_utf16[8..10].copy_from_slice(&0xd800_u16.to_le_bytes());
    cases.push(invalid_utf16);
    cases.push(text_entries(&[" ", TEXTS[1], TEXTS[2]]));
    cases.push(text_entries(&["", TEXTS[1], TEXTS[2]]));
    let mut trailing = text_entries(&TEXTS);
    trailing.push(0);
    cases.push(trailing);
    cases.push(vec![0; 7]);
    cases.push(Vec::new());
    for texts in cases {
        let mut body = external_record(POINT, false);
        body.extend(texts);
        let result = decode(external_extent(body, EXTERNAL, 2.0));
        assert_point(&result, false);
        for key in KEYS {
            let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key).unwrap();
            assert!(!extrude(&result).native_options.contains_key(&key));
        }
    }
}

#[test]
fn nonfinite_external_points_remain_unresolved() {
    for vertex_class in [false, true] {
        for coordinate in 0..3 {
            for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
                let mut point = POINT;
                point[coordinate] = invalid;
                let mut body = external_record(point, vertex_class);
                body.extend(text_entries(&TEXTS));
                let result = decode(external_extent(body, EXTERNAL, 2.0));
                assert_refused(&result);
            }
        }
    }
}

fn assert_refused(result: &DecodeResult) {
    assert!(charged(result, SolidEdgeLossCode::FeatureExtentUnread));
    assert!(!charged(
        result,
        SolidEdgeLossCode::FeatureExternalVertexAssumed
    ));
    assert!(matches!(
        feature(result).definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
}

#[test]
fn truncated_external_point_record_or_missing_geometry_identifier_is_refused() {
    let record = external_record(POINT, false);
    for kept in [0, 16, 31, 32, 39, 47, 55, 63] {
        let result = decode(external_extent(record[..kept].to_vec(), EXTERNAL, 2.0));
        assert_refused(&result);
    }
}

#[test]
fn external_point_fallback_is_limited_to_external_reference_objects() {
    for class in ["CLSID_JMTopologyProxy", "CLSID_JMembassy", "CLSID_JMPart"] {
        let result = decode(external_extent(valid_body(false), class, 2.0));
        assert_refused(&result);
    }
}

#[test]
fn missing_or_wrong_extent_and_vertex_references_remain_refused() {
    for vertex in [false, true] {
        for reference in [0_u32, 9999] {
            let (mut feature, mut objects, classes) =
                external_extent_objects(valid_body(false), EXTERNAL, 2.0);
            if vertex {
                let extent = objects.iter_mut().find(|o| o.id == 402).unwrap();
                extent.body[192..196].copy_from_slice(&reference.to_le_bytes());
            } else {
                let end = feature.len() - 220;
                feature[end + 184..end + 188].copy_from_slice(&reference.to_le_bytes());
            }
            assert_refused(&decode(feature_with_groups(feature, objects, &classes)));
        }
    }
    let (feature, mut objects, classes) = external_extent_objects(valid_body(false), EXTERNAL, 2.0);
    objects.iter_mut().find(|o| o.id == 402).unwrap().form = 19;
    assert_refused(&decode(feature_with_groups(feature, objects, &classes)));
}

#[test]
fn construction_state_bit_states_suppressed_and_active_native_features() {
    for (state, suppressed) in [
        (0x10, true),
        (0x00, false),
        (0x0500_0010, true),
        (0x0500_0008, false),
    ] {
        let result = decode(construction(state, None));
        let feature = feature(&result);
        assert_eq!(feature.suppressed, Some(Dimension::Literal(suppressed)));
        assert!(charged(
            &result,
            SolidEdgeLossCode::FeatureConstructionStateAssumed
        ));
        assert!(!charged(
            &result,
            SolidEdgeLossCode::FeatureSuppressionUnread
        ));
        assert!(charged(&result, SolidEdgeLossCode::FeatureKindUnknown));
        assert!(matches!(
            feature.definition.operation,
            FeatureOperation::Native { .. }
        ));
    }
}

#[test]
fn truncated_construction_state_leaves_suppression_unstated() {
    for kept in [0, 4, 5, 6, 7] {
        let result = decode(construction(0x10, Some(kept)));
        assert_eq!(feature(&result).suppressed, None);
        assert!(charged(
            &result,
            SolidEdgeLossCode::FeatureSuppressionUnread
        ));
        assert!(!charged(
            &result,
            SolidEdgeLossCode::FeatureConstructionStateAssumed
        ));
    }
}

#[test]
fn construction_state_keeps_a_readable_surface_operation() {
    for (state, suppressed) in [(0x10, true), (0, false)] {
        let result = decode(construction_surface(state));
        assert_eq!(
            feature(&result).suppressed,
            Some(Dimension::Literal(suppressed))
        );
        let Some(Span::Between { end, .. }) = &extrude(&result).span else {
            panic!("expected one-sided surface");
        };
        let Limit::Amount(Dimension::Literal(depth)) = end.as_ref() else {
            panic!("expected finite depth");
        };
        assert!((depth.get() - 30.0).abs() < EPS_MM);
        assert!(charged(
            &result,
            SolidEdgeLossCode::FeatureConstructionStateAssumed
        ));
        assert!(charged(
            &result,
            SolidEdgeLossCode::FeatureConstructionExtrudeAssumed
        ));
        assert!(!charged(
            &result,
            SolidEdgeLossCode::FeatureSuppressionUnread
        ));
    }
}

#[test]
fn truncated_extent_or_vertex_slot_remains_refused() {
    for vertex in [false, true] {
        let (mut feature, mut objects, classes) =
            external_extent_objects(valid_body(false), EXTERNAL, 2.0);
        if vertex {
            objects
                .iter_mut()
                .find(|o| o.id == 402)
                .unwrap()
                .body
                .truncate(195);
        } else {
            feature.truncate(feature.len() - 33);
        }
        assert_refused(&decode(feature_with_groups(feature, objects, &classes)));
    }
}

#[test]
fn external_link_text_counts_are_utf16_code_units() {
    let texts = [
        "source-\u{1f4d0}",
        "source-\u{1f4d0}:1",
        "receiving-\u{00e9}:1",
    ];
    let mut body = external_record(POINT, false);
    body.extend(text_entries(&texts));
    let result = decode(external_extent(body, EXTERNAL, 2.0));
    assert_point(&result, false);
    for (key, expected) in KEYS.into_iter().zip(texts) {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key).unwrap();
        let Some(NativeOption::Text(Dimension::Literal(text))) =
            extrude(&result).native_options.get(&key)
        else {
            panic!("expected UTF-16LE link text");
        };
        assert_eq!(text.as_str(), expected);
    }
}

#[test]
fn external_vertex_geometry_point_keeps_reading_without_link_texts() {
    let result = decode(external_extent(external_record(POINT, true), EXTERNAL, 2.0));
    assert_point(&result, false);
}

#[test]
fn external_object_with_two_point_records_is_refused() {
    for vertex_class in [false, true] {
        let mut body = external_record(POINT, vertex_class);
        body.extend(external_record([0.5, 0.25, 0.125], vertex_class));
        body.extend(text_entries(&TEXTS));
        assert_refused(&decode(external_extent(body, EXTERNAL, 2.0)));
    }
}
