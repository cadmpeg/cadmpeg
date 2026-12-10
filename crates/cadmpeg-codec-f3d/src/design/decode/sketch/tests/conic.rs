// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::sketch::{
    decode_conic, SketchCurveClass, SKETCH_CONIC_TYPE, SKETCH_CURVE_BASE_TYPE,
    TXT_TAG_OUTLINE_CURVE_TOKEN,
};
use crate::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_ir::math::Point3;

/// A conic payload: 133 leading bytes, rho, a marked reference, `01 00`, the
/// degree, the outline-curve token, the three arrays, an f64, two Boolean
/// bytes, and the first and last knots.
fn conic_payload(rho: f64, degree: u32, weights: [f64; 3], last_knot: f64) -> Vec<u8> {
    let knots = [0.0, 0.0, 0.0, 4.5, 4.5, 4.5];
    let poles = [[0.0, 0.0, 0.0], [2.0, 2.0, 0.0], [4.0, 0.0, 0.0]];
    let mut payload = vec![0; 133];
    payload.extend_from_slice(&rho.to_le_bytes());
    payload.push(1);
    payload.extend_from_slice(&236u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    payload.extend_from_slice(&[1, 0]);
    payload.extend_from_slice(&degree.to_le_bytes());
    payload.extend_from_slice(&TXT_TAG_OUTLINE_CURVE_TOKEN);
    let mut array = |values: &[f64], count: u32| {
        payload.extend_from_slice(&count.to_le_bytes());
        payload.extend_from_slice(&count.to_le_bytes());
        payload.extend_from_slice(&8u32.to_le_bytes());
        for value in values {
            payload.extend_from_slice(&value.to_le_bytes());
        }
    };
    array(&knots, 6);
    array(&weights, 3);
    array(&poles.concat(), 3);
    payload.extend_from_slice(&1.0e-12f64.to_le_bytes());
    payload.extend_from_slice(&[1, 1]);
    payload.extend_from_slice(&0.0f64.to_le_bytes());
    payload.extend_from_slice(&last_knot.to_le_bytes());
    payload
}

#[test]
fn the_conic_type_selects_the_conic_grammar() {
    assert_eq!(
        SketchCurveClass::of(
            SKETCH_CONIC_TYPE.0,
            SKETCH_CONIC_TYPE.1,
            SKETCH_CONIC_TYPE.2
        ),
        Some(SketchCurveClass::Conic)
    );
    assert_eq!(
        SketchCurveClass::of(SKETCH_CONIC_TYPE.0, 0, SKETCH_CONIC_TYPE.2),
        None
    );
}

#[test]
fn a_conic_reads_its_rational_quadratic_poles_in_millimetres() {
    let geometry = decode_conic(&conic_payload(0.6, 2, [1.0, 1.5, 1.0], 4.5), 0)
        .expect("conic parse")
        .expect("conic geometry");
    let SketchCurveGeometry::Conic { rho, geometry } = geometry else {
        panic!("conic geometry");
    };
    assert_eq!(rho.get(), 0.6);
    assert_eq!(geometry.degree(), 2);
    assert_eq!(geometry.knots(), [0.0, 0.0, 0.0, 4.5, 4.5, 4.5]);
    assert_eq!(
        geometry.poles().points().copied().collect::<Vec<_>>(),
        [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(20.0, 20.0, 0.0),
            Point3::new(40.0, 0.0, 0.0),
        ]
    );
    assert_eq!(
        geometry.poles().weights().collect::<Vec<_>>(),
        [1.0, 1.5, 1.0]
    );
}

#[test]
fn a_conic_keeps_weights_that_do_not_follow_its_rho() {
    let geometry = decode_conic(&conic_payload(0.6, 2, [1.0, 2.0, 1.0], 4.5), 0)
        .expect("conic parse")
        .expect("conic geometry");
    let SketchCurveGeometry::Conic { geometry, .. } = geometry else {
        panic!("conic geometry");
    };
    assert_eq!(
        geometry.poles().weights().collect::<Vec<_>>(),
        [1.0, 2.0, 1.0]
    );
}

#[test]
fn a_conic_reads_an_array_whose_capacity_exceeds_its_count() {
    let mut payload = conic_payload(0.6, 2, [1.0, 1.5, 1.0], 4.5);
    let knot_capacity_at = 133 + 8 + 11 + 2 + 4 + 8 + 4;
    payload[knot_capacity_at..knot_capacity_at + 4].copy_from_slice(&7u32.to_le_bytes());
    assert!(decode_conic(&payload, 0).expect("conic parse").is_some());
}

#[test]
fn a_conic_outside_its_framing_has_no_geometry() {
    let token_at = 133 + 8 + 11 + 2 + 4;
    let mut cases = vec![
        conic_payload(1.0, 2, [1.0, 1.5, 1.0], 4.5),
        conic_payload(0.6, 3, [1.0, 1.5, 1.0], 4.5),
        conic_payload(0.6, 2, [1.0, 1.5, 1.0], 4.0),
    ];
    let base = conic_payload(0.6, 2, [1.0, 1.5, 1.0], 4.5);
    let mut wrong_token = base.clone();
    wrong_token[token_at] ^= 1;
    cases.push(wrong_token);
    let mut unmarked = base.clone();
    unmarked[133 + 8] = 0;
    cases.push(unmarked);
    let mut flag = base.clone();
    flag[133 + 8 + 11] = 0;
    cases.push(flag);
    let mut boolean = base.clone();
    let booleans_at = base.len() - 18;
    boolean[booleans_at] = 2;
    cases.push(boolean);
    let mut first_knot = base.clone();
    let first_knot_at = base.len() - 16;
    first_knot[first_knot_at..first_knot_at + 8].copy_from_slice(&1.0f64.to_le_bytes());
    cases.push(first_knot);
    for payload in cases {
        assert!(decode_conic(&payload, 0).expect("conic parse").is_none());
    }
}

#[test]
fn a_conic_record_reads_its_geometry_and_names_its_unread_construction_state() {
    use crate::design::test_support::{design_type, primary_record};
    use crate::test_support::lp_ascii;

    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&9u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (name, value) in [("crv_primary_id", 9u64), ("crv_secondary_id", 0)] {
        lp_ascii(&mut bytes, name);
        lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    assert_eq!(bytes.len(), 133);
    bytes.extend_from_slice(&conic_payload(0.6, 2, [1.0, 1.5, 1.0], 4.5)[133..]);
    let meta = crate::metastream::MetaStream {
        types: vec![design_type(
            SKETCH_CONIC_TYPE.0,
            None,
            SKETCH_CONIC_TYPE.1,
            SKETCH_CONIC_TYPE.2,
            vec![9],
        )],
        records: vec![primary_record(9, 0)],
        secondary_records: Vec::new(),
    };
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let curves = super::super::decode_sketch_curve_identities_from_stream(
        &bytes,
        &meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    assert!(given_up.is_empty());
    let [curve] = curves.as_slice() else {
        panic!("one curve");
    };
    assert!(matches!(
        curve.geometry,
        Some(SketchCurveGeometry::Conic { .. })
    ));
    assert_eq!(curve.construction, None);
    assert_eq!(curve.tail_marker, None);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [crate::loss::F3dLossCode::SketchConicConstructionAssumed.kind()]
    );
}

/// The 42-byte curve tail of a sketch curve with two point references, with
/// curve flag `a`, reference flag `b`, the u32 construction flag, and the byte
/// that projected geometry can store as `0`.
fn curve_tail(a: u8, b: u8, construction: u32, projected: u8) -> Vec<u8> {
    let mut tail = vec![0, 0, 0, a, b, 0, 0];
    tail.extend_from_slice(&construction.to_le_bytes());
    tail.extend_from_slice(&[1, 0, 0, 0, 0, projected]);
    tail.extend_from_slice(&[0; 12]);
    tail.extend_from_slice(&1.0f32.to_le_bytes());
    tail.extend_from_slice(&1.0f32.to_le_bytes());
    tail.extend_from_slice(&[0; 5]);
    tail
}

/// A conic record with identity 9 whose frame ends with a nested class-member
/// sequence of the sketch-curve base type: the indexed header, eight zero
/// bytes, `tail`, and a marked reference to the sketch container.
fn conic_stream_with_tail(tail: &[u8]) -> (Vec<u8>, crate::metastream::MetaStream) {
    use crate::design::test_support::{design_type, primary_record};
    use crate::test_support::lp_ascii;

    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&9u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (name, value) in [("crv_primary_id", 9u64), ("crv_secondary_id", 0)] {
        lp_ascii(&mut bytes, name);
        lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&conic_payload(0.6, 2, [1.0, 1.5, 1.0], 4.5)[133..]);
    for reference in [232u32, 230, 228] {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.push(0);
    let nested_at = bytes.len();
    lp_ascii(&mut bytes, "257");
    bytes.extend_from_slice(&9u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(tail);
    bytes.push(1);
    bytes.extend_from_slice(&202u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(
                SKETCH_CONIC_TYPE.0,
                Some(SKETCH_CURVE_BASE_TYPE.0),
                SKETCH_CONIC_TYPE.1,
                SKETCH_CONIC_TYPE.2,
                vec![9],
            ),
            design_type(
                SKETCH_CURVE_BASE_TYPE.0,
                None,
                SKETCH_CURVE_BASE_TYPE.1,
                SKETCH_CURVE_BASE_TYPE.2,
                Vec::new(),
            ),
        ],
        records: vec![primary_record(9, 0)],
        secondary_records: vec![primary_record(9, nested_at)],
    };
    (bytes, meta)
}

fn decode_conic_stream(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> (
    crate::records::sketch_geometry::SketchCurveIdentity,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let mut curves = super::super::decode_sketch_curve_identities_from_stream(
        bytes,
        meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    assert!(given_up.is_empty());
    assert_eq!(curves.len(), 1);
    let curve = curves.remove(0);
    assert!(matches!(
        curve.geometry,
        Some(SketchCurveGeometry::Conic { .. })
    ));
    (curve, losses)
}

#[test]
fn a_conic_reads_the_construction_flag_of_its_nested_curve_tail() {
    for (flag, construction) in [(0, false), (1, true)] {
        let (bytes, meta) = conic_stream_with_tail(&curve_tail(0, 0, flag, 1));
        let (curve, losses) = decode_conic_stream(&bytes, &meta);
        assert_eq!(curve.construction, Some(construction), "flag {flag}");
        assert!(losses.is_empty(), "flag {flag}: {losses:?}");
    }
}

#[test]
fn a_conic_tail_of_another_shape_keeps_the_construction_state_unread() {
    let mut cases = [
        curve_tail(1, 0, 1, 1),
        curve_tail(0, 1, 1, 1),
        curve_tail(0, 0, 2, 1),
        curve_tail(0, 0, 1, 0),
    ]
    .into_iter()
    .map(|tail| conic_stream_with_tail(&tail))
    .collect::<Vec<_>>();
    let base = || conic_stream_with_tail(&curve_tail(0, 0, 1, 1));
    let nested_at = |meta: &crate::metastream::MetaStream| {
        usize::try_from(meta.secondary_records[0].bulk_offset).unwrap()
    };
    // Head zero run, pad, zero pair, marker, four-byte zero run, first f32,
    // five-byte zero run, container marker, container zero run.
    for offset in [11, 19, 24, 30, 31, 48, 56, 61, 66] {
        let (mut bytes, meta) = base();
        let at = nested_at(&meta) + offset;
        bytes[at] = if bytes[at] == 1 { 2 } else { 1 };
        cases.push((bytes, meta));
    }
    let (mut bytes, meta) = base();
    bytes.pop();
    cases.push((bytes, meta));
    let (mut bytes, meta) = base();
    bytes.push(0);
    cases.push((bytes, meta));
    let edits: [fn(&mut crate::metastream::MetaStream); 3] = [
        |meta| {
            meta.types[1].type_guid = "00000000-0000-0000-0000-000000000001"
                .to_owned()
                .try_into()
                .expect("type GUID");
        },
        |meta| meta.types[1].version = 8,
        |meta| meta.types[1].module = "MSketch".into(),
    ];
    for edit in edits {
        let (bytes, mut meta) = base();
        edit(&mut meta);
        cases.push((bytes, meta));
    }
    for (index, (bytes, meta)) in cases.iter().enumerate() {
        let (curve, losses) = decode_conic_stream(bytes, meta);
        assert_eq!(curve.construction, None, "case {index}");
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [crate::loss::F3dLossCode::SketchConicConstructionAssumed.kind()],
            "case {index}"
        );
    }
}
