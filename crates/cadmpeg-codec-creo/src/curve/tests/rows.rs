// SPDX-License-Identifier: Apache-2.0

use crate::curve::depdb_cross_section_rows;
use crate::curve::expression_records;
use crate::curve::fc02_short_pcurve_endpoints;
use crate::curve::fc05_cylinder_cap_pairs;
use crate::curve::fc05_scalar;
use crate::curve::parameter_records;
use crate::curve::parameter_records_with_face_ids;
use crate::curve::pcurve_endpoints;
use crate::curve::prototype_pcurve_endpoints;
use crate::curve::prototype_topology_rows;
use crate::curve::prototypes;
use crate::curve::row_terminator;
use crate::curve::topology_rows;
use crate::curve::topology_rows_with_face_ids;
use crate::curve::topology_suffix_candidates;
use crate::curve::topology_suffix_with_face_ids;
use crate::curve::two_chart_pcurve_samples as decode_two_chart_pcurve_samples;
use crate::curve::CurveExpressionHelix;
use crate::curve::CurveParameterOpaqueSpan;
use crate::curve::CurveParameterRecord;
use crate::curve::CurveParameterScalar;
use crate::curve::CurvePrototype;
use crate::curve::CurvePrototypeTopology;
use crate::curve::CurveTopologyRow;
use crate::curve::DepdbCurveSuffix;
use crate::curve::Fc02ShortPcurveEndpoints;
use crate::curve::Fc05Circle;
use crate::curve::Fc05CylinderCapPair;
use crate::curve::TopologySuffixCandidate;
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;
use std::num::NonZeroU32;

fn two_chart_pcurve_samples(
    payload: &[u8],
    face_ids: Option<&BTreeSet<u32>>,
) -> Vec<crate::curve::TwoChartPcurveSamples> {
    crate::decode::with_service_context(|ctx| {
        decode_two_chart_pcurve_samples(ctx, payload, face_ids, &mut Vec::new())
    })
    .expect("bounded sampled pcurves")
}

fn expression_helix(record: &crate::curve::CurveExpressionRecord) -> Option<CurveExpressionHelix> {
    crate::decode::with_service_context(|ctx| crate::curve::expression_helix(ctx, record))
        .expect("decode the expression helix")
}

fn one_prototype_pcurve_input() -> Vec<u8> {
    let mut payload = b"crv_array\0crv_id\0\x07crv_pnt_arr\0\xf9\x02\x04".to_vec();
    payload.extend_from_slice(&[0x12; 8]);
    payload
}

#[test]
fn prototype_pcurve_endpoint_record_preserves_eight_slots() {
    let payload = one_prototype_pcurve_input();
    let records = prototype_pcurve_endpoints(&payload, &mut Vec::new());
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].curve_id, 7);
    assert_eq!(
        records[0].face_0_endpoints,
        [[std::f64::consts::FRAC_PI_2; 2]; 2]
    );
    assert_eq!(
        records[0].face_1_endpoints,
        [[std::f64::consts::FRAC_PI_2; 2]; 2]
    );
}

fn pcurve_quarter_turn_lane_input() -> (CurveParameterRecord, CurveTopologyRow) {
    let mut record = parameter_record(7);
    record.body = vec![0x12; 8];
    record.scalar_tokens = (0..8)
        .map(|offset| CurveParameterScalar {
            value: std::f64::consts::FRAC_PI_2,
            raw: vec![0x12],
            offset,
        })
        .collect();
    let topology = CurveTopologyRow {
        id: 7,
        type_byte: 0,
        feature_id: 1,
        directions: [1, 1],
        faces: [NonZeroU32::new(2), NonZeroU32::new(3)],
        next_edges: [7, 7],
        offset: 1,
    };
    (record, topology)
}

#[test]
fn pcurve_endpoints_preserve_eight_quarter_turn_slots() {
    let (record, topology) = pcurve_quarter_turn_lane_input();
    let endpoints = pcurve_endpoints(&[record], &[topology], &mut Vec::new());
    assert_eq!(endpoints.len(), 1);
    assert_eq!(
        endpoints[0].face_0_endpoints,
        [[std::f64::consts::FRAC_PI_2; 2]; 2]
    );
    assert_eq!(
        endpoints[0].face_1_endpoints,
        [[std::f64::consts::FRAC_PI_2; 2]; 2]
    );
}

fn parameter_record(curve_id: u32) -> CurveParameterRecord {
    CurveParameterRecord {
        curve_id,
        type_byte: 0,
        body: Vec::new(),
        scalar_tokens: Vec::new(),
        references: Vec::new(),
        opaque_spans: Vec::new(),
        reference_geometry: [0, 0],
        offset: usize::try_from(curve_id).expect("fixture index fits usize"),
        body_offset: usize::try_from(curve_id).expect("fixture index fits usize"),
        suffix_offset: usize::try_from(curve_id).expect("fixture index fits usize"),
        count_framed: false,
    }
}

#[test]
fn typed_parameter_rows_require_unique_identity() {
    let unique = parameter_record(7);
    assert_eq!(
        crate::identity::uniquely_identified_rows(std::slice::from_ref(&unique), |record| record
            .curve_id,)
        .len(),
        1
    );
    let duplicates = [unique.clone(), unique];
    assert!(
        crate::identity::uniquely_identified_rows(&duplicates, |record| record.curve_id).is_empty()
    );
}

#[test]
fn positional_pcurve_repeat_without_a_preceding_scalar_is_retained_with_a_loss() {
    let (mut record, topology) = pcurve_quarter_turn_lane_input();
    record.body[0] = 0xe4;
    record.scalar_tokens[0] = CurveParameterScalar {
        value: 1.0,
        raw: vec![0xe4],
        offset: 0,
    };
    let mut losses = Vec::new();
    assert!(pcurve_endpoints(&[record], &[topology], &mut losses).is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PcurveScalarFrameUnresolved.kind()
    );
}

#[test]
fn pcurve_endpoint_slots_must_be_finite() {
    let nan = [0xed, 0x7f, 0xf8, 0, 0, 0, 0, 0, 0];
    let mut record = parameter_record(7);
    record.body.extend_from_slice(&nan);
    record.body.extend([0x0f; 7]);
    record.scalar_tokens.push(CurveParameterScalar {
        value: f64::NAN,
        raw: nan.to_vec(),
        offset: 0,
    });
    for offset in nan.len()..record.body.len() {
        record.scalar_tokens.push(CurveParameterScalar {
            value: 0.0,
            raw: vec![0x0f],
            offset,
        });
    }
    let topology = CurveTopologyRow {
        id: 7,
        type_byte: 0,
        feature_id: 1,
        directions: [1, 1],
        faces: [std::num::NonZeroU32::new(2), std::num::NonZeroU32::new(3)],
        next_edges: [7, 7],
        offset: 1,
    };

    assert!(pcurve_endpoints(&[record], &[topology], &mut Vec::new()).is_empty());
}

fn canonical_and_positional_two_chart_input() -> (Vec<u8>, BTreeSet<u32>) {
    let samples = [
        0x0f, 0xe4, 0x0d, 0x18, // point 0
        0xe4, 0x0f, 0x18, 0x0d, // point 1
        0x0d, 0x18, 0xe4, 0x0f, // point 2
    ];
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, 3]);
    payload.extend_from_slice(&samples);
    payload.extend_from_slice(&[10, 11, 8, 9, 0, 0, 0xe3, 0xe1, 0xe3]);
    payload.extend_from_slice(&[8, 0, 4, 0xf6, 1]);
    payload.extend_from_slice(&samples);
    payload.extend_from_slice(&[10, 11, 9, 7, 0, 0, 0xe3, 0xe1, 0xe3]);

    (payload, BTreeSet::from([10, 11]))
}

#[test]
fn decodes_canonical_and_positional_two_chart_sample_rows() {
    let (payload, face_ids) = canonical_and_positional_two_chart_input();
    let decoded = two_chart_pcurve_samples(&payload, Some(&face_ids));
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].curve_id, 7);
    assert_eq!(decoded[0].faces, [10, 11]);
    assert_eq!(decoded[0].samples.len(), 3);
    assert_eq!(decoded[0].samples[0], [[1.0, 1.0], [-1.0, 0.0]]);
    assert_eq!(decoded[0].samples[2], [[-1.0, 0.0], [0.0, 1.0]]);
    assert_eq!(decoded[1].curve_id, 8);
    assert_eq!(decoded[1].samples, decoded[0].samples);
}

#[test]
fn two_chart_sample_rows_require_exact_counted_consumption() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        7, 0, 4, 1, 0xf6, 0xfc, 2, 0x0f, 0xe4, 0x0d, 0x18, 0xe4, 0x0f, 0x18, 0x0d,
        0xff, // unclaimed body byte
        10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3,
    ]);

    let face_ids = BTreeSet::from([10, 11]);
    assert!(two_chart_pcurve_samples(&payload, Some(&face_ids)).is_empty());
}

#[test]
fn fc08_body_is_an_eight_sample_two_chart_count() {
    let points = [
        [0x0f, 0xe4, 0x0d, 0x18],
        [0xe4, 0x0f, 0x18, 0x0d],
        [0x0d, 0x18, 0xe4, 0x0f],
    ];
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, 8]);
    for point in points.iter().cycle().take(8) {
        payload.extend_from_slice(point);
    }
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);

    let decoded = two_chart_pcurve_samples(&payload, Some(&BTreeSet::from([10, 11])));
    let [record] = decoded.as_slice() else {
        panic!("one counted fc 08 body");
    };
    assert_eq!(record.samples.len(), 8);
    assert_eq!(record.samples[0], [[1.0, 1.0], [-1.0, 0.0]]);
    assert_eq!(record.samples[7], [[0.0, 1.0], [0.0, -1.0]]);
}

fn two_chart_body_payload(count: u8, first_row: &[u8]) -> Vec<u8> {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, count]);
    payload.extend_from_slice(first_row);
    for _ in 1..count {
        payload.extend_from_slice(&[0x18; 4]);
    }
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    payload
}

#[test]
fn counted_two_chart_bodies_read_2d_positive_and_46_negative() {
    let mut first_row = vec![0x2d, 0x08, 0, 0, 0, 0, 0, 0];
    first_row.extend_from_slice(&[0x46, 0x08, 0, 0, 0, 0, 0, 0]);
    first_row.extend_from_slice(&[0x46, 0x14, 0, 0, 0, 0, 0, 0]);
    first_row.extend_from_slice(&[0x2d, 0x14, 0, 0, 0, 0, 0, 0]);
    let face_ids = BTreeSet::from([10, 11]);

    let counted = two_chart_pcurve_samples(&two_chart_body_payload(3, &first_row), Some(&face_ids));
    let [record] = counted.as_slice() else {
        panic!("one counted fc 03 body");
    };
    assert_eq!(record.samples[0], [[3.0, -3.0], [-5.0, 5.0]]);

    let short_forms = [
        0x2f, 0x08, 0x00, 0x48, 0x08, 0x00, 0x48, 0x14, 0x00, 0x2f, 0x14, 0x00,
    ];
    let counted =
        two_chart_pcurve_samples(&two_chart_body_payload(3, &short_forms), Some(&face_ids));
    let [record] = counted.as_slice() else {
        panic!("one counted fc 03 body with short forms");
    };
    assert_eq!(record.samples[0], [[3.0, -3.0], [-5.0, 5.0]]);

    let two_sample =
        two_chart_pcurve_samples(&two_chart_body_payload(2, &first_row), Some(&face_ids));
    let [record] = two_sample.as_slice() else {
        panic!("one counted fc 02 body");
    };
    assert_eq!(record.samples[0], [[3.0, -3.0], [-5.0, 5.0]]);
}

#[test]
fn second_coordinates_read_their_axial_forms_at_every_sample_count() {
    let tail = [0x47, 0xae, 0x14, 0x7a, 0xe1, 0x48];
    let face_ids = BTreeSet::from([10, 11]);
    for (prefix, high) in [(0x4f, 0xc1), (0x50, 0xc2), (0x57, 0xca)] {
        let mut first_row = vec![0x18, prefix];
        first_row.extend_from_slice(&tail);
        first_row.extend_from_slice(&[0x18, 0x18]);
        let expected = f64::from_be_bytes([
            0x3f, high, tail[0], tail[1], tail[2], tail[3], tail[4], tail[5],
        ]);

        let two_sample =
            two_chart_pcurve_samples(&two_chart_body_payload(2, &first_row), Some(&face_ids));
        let [record] = two_sample.as_slice() else {
            panic!("one counted fc 02 body");
        };
        assert_eq!(record.samples[0], [[0.0, expected], [0.0, 0.0]]);

        let three_sample =
            two_chart_pcurve_samples(&two_chart_body_payload(3, &first_row), Some(&face_ids));
        let [record] = three_sample.as_slice() else {
            panic!("one counted fc 03 body");
        };
        assert_eq!(record.samples[0], [[0.0, expected], [0.0, 0.0]]);
    }
}

#[test]
fn counted_two_chart_first_coordinate_reads_positive_dict_prefixes() {
    let mut first_row = vec![0x4b, 0x20, 0, 0, 0, 0, 0];
    first_row.extend_from_slice(&[0x18, 0x18, 0x18]);
    let face_ids = BTreeSet::from([10, 11]);

    let counted = two_chart_pcurve_samples(&two_chart_body_payload(3, &first_row), Some(&face_ids));
    let [record] = counted.as_slice() else {
        panic!("one counted fc 03 body");
    };
    assert_eq!(
        record.samples[0][0][0],
        f64::from_be_bytes([0x3f, 0xb0, 0x20, 0, 0, 0, 0, 0])
    );
}

#[test]
fn counted_two_chart_first_chart_reads_low_dict_53() {
    let row = [0x53, 0, 0, 0, 0, 0, 0, 0x18, 0x18, 0x18];
    let faces = BTreeSet::from([10, 11]);
    let samples = two_chart_pcurve_samples(&two_chart_body_payload(3, &row), Some(&faces));
    let [record] = samples.as_slice() else {
        panic!("one counted two-chart body");
    };
    assert!((record.samples[0][0][0] - 21.0 / 128.0).abs() < 1.0e-12);
}

#[test]
fn two_chart_sample_rows_do_not_claim_fc05_circle_bodies() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, 5, 0x46]);
    payload.extend(std::iter::repeat_n(0x18, 19));
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);

    let face_ids = BTreeSet::from([10, 11]);
    assert!(two_chart_pcurve_samples(&payload, Some(&face_ids)).is_empty());
}

#[test]
fn counted_two_chart_claims_fc05_bodies_with_a_scalar_start() {
    let row = [0x18; 20];
    let face_ids = BTreeSet::from([10, 11]);
    let samples = two_chart_pcurve_samples(&two_chart_body_payload(5, &row[..4]), Some(&face_ids));
    let [record] = samples.as_slice() else {
        panic!("one counted fc 05 two-chart body");
    };
    assert_eq!(record.samples.len(), 5);
    assert_eq!(record.samples[0], [[0.0, 0.0], [0.0, 0.0]]);
}

#[test]
fn counted_two_chart_reads_a4_and_constant_replacements() {
    let faces = BTreeSet::from([10, 11]);
    let tail = [0x7c, 0x10, 0xda, 0xb5, 0x27, 0x64];
    let mut row = vec![0xa4];
    row.extend_from_slice(&tail);
    row.extend_from_slice(&[0x18, 0x18, 0x18]);
    let decoded = two_chart_pcurve_samples(&two_chart_body_payload(2, &row), Some(&faces));
    let [record] = decoded.as_slice() else {
        panic!("one counted fc 02 body with a4");
    };
    assert_eq!(
        record.samples[0][0][0].to_bits(),
        f64::from_be_bytes([0xbf, 0xc0, 0x7c, 0x10, 0xda, 0xb5, 0x27, 0x64]).to_bits()
    );

    // `02 <selector> <3 bytes>` replaces the low three bytes of pi.
    let row = [0x02, 0x11, 0xbd, 0xe6, 0x08, 0x18, 0x18, 0x18];
    let decoded = two_chart_pcurve_samples(&two_chart_body_payload(2, &row), Some(&faces));
    let [record] = decoded.as_slice() else {
        panic!("one counted fc 02 body with a constant replacement");
    };
    assert_eq!(
        record.samples[0][0][0].to_bits(),
        f64::from_be_bytes([0x40, 0x09, 0x21, 0xfb, 0x54, 0xbd, 0xe6, 0x08]).to_bits()
    );

    // Head `00` also reads the expanded angular selector and replaces one byte.
    let row = [0x00, 0x15, 0x19, 0x18, 0x18, 0x18];
    let decoded = two_chart_pcurve_samples(&two_chart_body_payload(2, &row), Some(&faces));
    let [record] = decoded.as_slice() else {
        panic!("one counted fc 02 body with a head-00 constant replacement");
    };
    assert_eq!(
        record.samples[0][0][0].to_bits(),
        f64::from_be_bytes([0xc0, 0x09, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x19]).to_bits()
    );
}

#[test]
fn named_angular_samples_prefer_angular_mode_with_an_angle_literal() {
    let body = [0x11, 0x00, 0x14, 0x00, 0xe7, 0x0a];
    let mut payload = b"crv_array\0\xe0\x01crv_id\0\x09\xe0\x02crv_pnt_arr\0\xf9\x03\x04".to_vec();
    payload.extend_from_slice(&body);
    payload.extend_from_slice(b"\xe0\x01crv_hdr_geom_ptr[0]\0\x0a\xe0\x01crv_hdr_geom_ptr[1]\0\x0b\xe0\x01next_crv_hdr_ptr[0]\0\x09\xe0\x01next_crv_hdr_ptr[1]\0\x09topol_ref_data\0");
    let (records, angular_ids) = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples_with_modes(
            ctx,
            &payload,
            Some(&BTreeSet::from([10, 11])),
            &mut Vec::new(),
        )
    })
    .expect("angular named samples");
    assert_eq!(angular_ids, BTreeSet::from([9]));
    let [record] = records.as_slice() else {
        panic!("one named angular sample record");
    };
    let expected = f64::from_bits((3.0 * std::f64::consts::FRAC_PI_2).to_bits() & !0xff);
    assert_eq!(record.samples.len(), 3);
    assert_eq!(record.samples[0][0][0], std::f64::consts::PI);
    assert!(record
        .samples
        .iter()
        .flatten()
        .flatten()
        .skip(1)
        .all(|value| *value == expected));
}

#[test]
fn counted_two_chart_ignores_the_enclosing_row_trailer() {
    let faces = BTreeSet::from([10, 11]);
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, 2]);
    payload.extend_from_slice(&[0x18; 8]);
    payload.extend_from_slice(&[0xc0, 0x45, 0x59, 0xc0, 0x45, 0x57, 0xc0]);
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    let decoded = two_chart_pcurve_samples(&payload, Some(&faces));
    let [record] = decoded.as_slice() else {
        panic!("one counted fc 02 body with the seven-byte row trailer");
    };
    assert_eq!(record.samples.len(), 2);
    assert_eq!(record.samples[0], [[0.0; 2]; 2]);
}

#[test]
fn two_chart_replay_consumes_curve_local_scalar_forms() {
    let first = [0x32, 0, 0, 0, 0, 0, 0, 0];
    let second = [0x56, 0, 0, 0, 0, 0, 0];
    let mut samples = Vec::new();
    for _ in 0..2 {
        samples.extend_from_slice(&first);
        samples.extend_from_slice(&second);
        samples.extend_from_slice(&first);
        samples.extend_from_slice(&second);
    }
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, 2]);
    payload.extend(samples);
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);

    let decoded = two_chart_pcurve_samples(&payload, Some(&BTreeSet::from([10, 11])));
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].samples.len(), 2);
    let expected_first = f64::from_be_bytes([0xbc, 0, 0, 0, 0, 0, 0, 0]);
    let expected_second = f64::from_be_bytes([0x3f, 0xc9, 0, 0, 0, 0, 0, 0]);
    for sample in &decoded[0].samples {
        for chart in sample {
            assert!((chart[0] - expected_first).abs() <= f64::EPSILON);
            assert!((chart[1] - expected_second).abs() <= f64::EPSILON);
        }
    }
}

fn fc02_short_input() -> (CurveParameterRecord, CurveTopologyRow) {
    let token_specs = [
        (-14.5, vec![0x48, 0x45, 0x00]),
        (0.75, vec![0x2a, 0xe8, 0x00]),
        (0.0, vec![0x18]),
        (1.0, vec![0xe4]),
        (-12.5, vec![0x48, 0x41, 0x00]),
        (0.75, vec![0x2a, 0xe8, 0x00]),
        (2.0, vec![0x29, 0xff, 0xff]),
    ];
    let mut body = vec![0xfc, 0x02];
    let mut scalar_tokens = Vec::new();
    for (value, raw) in token_specs {
        let offset = body.len();
        body.extend_from_slice(&raw);
        scalar_tokens.push(CurveParameterScalar { value, raw, offset });
    }
    body.extend_from_slice(&[0x34, 0xb0, 0x00]);
    let record = CurveParameterRecord {
        curve_id: 846,
        type_byte: 0,
        opaque_spans: vec![
            CurveParameterOpaqueSpan {
                raw: vec![0xfc, 0x02],
                offset: 0,
            },
            CurveParameterOpaqueSpan {
                raw: vec![0x34, 0xb0, 0x00],
                offset: body.len() - 3,
            },
        ],
        body,
        scalar_tokens,
        ..parameter_record(846)
    };
    let topology = CurveTopologyRow {
        id: 846,
        type_byte: 0,
        feature_id: 57,
        directions: [0x01, 0xf6],
        faces: [
            std::num::NonZeroU32::new(43),
            std::num::NonZeroU32::new(163),
        ],
        next_edges: [841, 164],
        offset: 100,
    };
    (record, topology)
}

#[test]
fn decodes_only_complete_fc02_short_pcurve_endpoints() {
    let (record, topology) = fc02_short_input();

    assert_eq!(
        fc02_short_pcurve_endpoints(
            std::slice::from_ref(&record),
            std::slice::from_ref(&topology),
        ),
        vec![Fc02ShortPcurveEndpoints {
            curve_id: 846,
            faces: [43, 163],
            face_0_endpoints: [[-14.5, 0.75], [-12.5, 0.75]],
            offset: 846,
        }]
    );

    let mut malformed = record.clone();
    malformed.scalar_tokens[3].value = 2.0;
    assert!(fc02_short_pcurve_endpoints(&[malformed], std::slice::from_ref(&topology)).is_empty());

    let mut malformed = record;
    malformed.scalar_tokens[6].raw[2] = 0xfe;
    assert!(fc02_short_pcurve_endpoints(&[malformed], &[topology]).is_empty());
}

#[test]
fn finds_labeled_prototypes_in_concatenated_namespaces() {
    let payload = b"crv_array\0crv_id\0\x07type\0\x08feat_id\0\x04\
                   crv_array\0crv_id\0\x80\x80type\0\x01";
    assert_eq!(
        prototypes(payload),
        vec![
            CurvePrototype {
                id: 7,
                type_byte: 8,
                feature_id: Some(4),
                directions: None,
                offset: 0,
            },
            CurvePrototype {
                id: 128,
                type_byte: 1,
                feature_id: None,
                directions: None,
                offset: 33,
            },
        ]
    );
}

#[test]
fn ignores_incomplete_labeled_rows() {
    assert!(prototypes(b"crv_array\0crv_id\0\x07").is_empty());
}

#[test]
fn promotes_only_referenced_unique_prototype_topology() {
    let prototypes = [CurvePrototype {
        id: 44,
        type_byte: 0,
        feature_id: Some(40),
        directions: Some([0x01, 0xf6]),
        offset: 100,
    }];
    let prototype_topology = [CurvePrototypeTopology {
        curve_id: 44,
        faces: [
            std::num::NonZeroU32::new(43),
            std::num::NonZeroU32::new(141),
        ],
        next_edges: [271, 142],
        offset: 100,
    }];
    let positional_rows = [CurveTopologyRow {
        id: 605,
        type_byte: 0,
        feature_id: 547,
        directions: [0x01, 0xf6],
        faces: [
            std::num::NonZeroU32::new(43),
            std::num::NonZeroU32::new(235),
        ],
        next_edges: [44, 597],
        offset: 200,
    }];
    assert_eq!(
        prototype_topology_rows(
            &prototypes,
            &prototype_topology,
            &positional_rows,
            &BTreeSet::from([43, 141, 235]),
        ),
        vec![CurveTopologyRow {
            id: 44,
            type_byte: 0,
            feature_id: 40,
            directions: [0x01, 0xf6],
            faces: [
                std::num::NonZeroU32::new(43),
                std::num::NonZeroU32::new(141)
            ],
            next_edges: [271, 142],
            offset: 100,
        }]
    );

    assert!(prototype_topology_rows(
        &prototypes,
        &prototype_topology,
        &positional_rows,
        &BTreeSet::from([43, 235]),
    )
    .is_empty());
}

#[test]
fn decodes_only_complete_explicit_curve_expression_frames() {
    let complete = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe5\x0f\x0f\x0f\xe4\x0f\x0f\x0f\x0f\x0f\
        \xe0\x0aexpression\0\xf8\x01r=5\0";
    assert_eq!(
        expression_records(complete)[0]
            .local_system
            .as_ref()
            .and_then(|frame| frame.explicit_slots)
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    );

    let inherited = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe4\x0f\xe4\x18\xe5\x0f\x18\xe6\
        \xe0\x0aexpression\0\xf8\x01r=5\0";
    assert_eq!(
        expression_records(inherited)[0]
            .local_system
            .as_ref()
            .and_then(|frame| frame.explicit_slots)
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    );
}

#[test]
fn decodes_compact_curve_expression_frame_extents() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x02local_sys\0\xf9\x80\x88\x03\x0f\
        \xe0\x0aexpression\0\xf8\x01r=5\0";
    let records = expression_records(payload);
    let frame = records[0].local_system.as_ref().expect("local system");
    assert_eq!(frame.dimensions, 136);
    assert_eq!(frame.count, 3);
    assert_eq!(frame.body, [0x0f]);
    assert_eq!(frame.explicit_slots, None);
}

#[test]
fn recognizes_only_affine_cylindrical_helix_programs() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x05unused=external\0r=5\0theta=90+t*720\0z=-2+20*t\0note=external+1\0";
    let records = expression_records(payload);
    assert_eq!(
        expression_helix(&records[0]),
        Some(CurveExpressionHelix {
            radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
            height: cadmpeg_ir::scalar::FiniteReal::new(20.0).expect("finite helix coordinate"),
            z_start: cadmpeg_ir::scalar::FiniteReal::new(-2.0).expect("finite helix coordinate"),
            revolutions: cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap(),
            start_angle: cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            clockwise: false,
        })
    );

    let constant_functions = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x0aexpression\0\xf8\x03r=sqrt(25)\0theta=atan(1)+t*360\0z=t*pow(2,3)\0";
    assert_eq!(
        expression_helix(&expression_records(constant_functions)[0]),
        Some(CurveExpressionHelix {
            radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
            height: cadmpeg_ir::scalar::FiniteReal::new(8.0).expect("finite helix coordinate"),
            z_start: cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite helix coordinate"),
            revolutions: cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
            start_angle: cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
            clockwise: false,
        })
    );

    let identity_powers = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x0aexpression\0\xf8\x03r=5^1\0theta=t^1*360\0z=8*t^1\0";
    assert_eq!(
        expression_helix(&expression_records(identity_powers)[0]),
        Some(CurveExpressionHelix {
            radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
            height: cadmpeg_ir::scalar::FiniteReal::new(8.0).expect("finite helix coordinate"),
            z_start: cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite helix coordinate"),
            revolutions: cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
            start_angle: cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            clockwise: false,
        })
    );

    let nonlinear = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x08\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=t*t*360\0z=20*t\0";
    assert!(expression_helix(&expression_records(nonlinear)[0]).is_none());

    let sample_alias = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x09\
        \xe0\x0aexpression\0\xf8\x03r=5\0theta=360*t+t*(t-0.5)*(t-1)\0z=20*t\0";
    assert!(expression_helix(&expression_records(sample_alias)[0]).is_none());
}

#[test]
fn decodes_a_uniquely_delimited_topology_suffix() {
    let payload = [
        b't', b'o', b'p', b'o', b'l', b'_', b'r', b'e', b'f', b'_', b'd', b'a', b't', b'a', 0, 7,
        8, 4, 1, 0xf6, 0x29, 0x43, 0, // opaque row body
        10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3,
    ];
    assert_eq!(
        topology_rows(&payload),
        vec![CurveTopologyRow {
            id: 7,
            type_byte: 8,
            feature_id: 4,
            directions: [1, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 15,
        }]
    );
}

#[test]
fn row_terminator_with_f2_marker_splits_consecutive_rows() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        7, 8, 4, 1, 0xf6, 0xff, 10, 11, 7, 7, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5, 0x05, 0xf6, 0xf2,
        0xe3,
    ]);
    payload.extend_from_slice(&[
        8, 8, 4, 1, 0xf6, 0xff, 11, 12, 8, 8, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);

    let rows = topology_rows(&payload);

    assert_eq!(rows.len(), 2);
    assert_eq!([rows[0].id, rows[1].id], [7, 8]);
    assert_eq!(rows[0].next_edges, [7, 7]);
    assert_eq!(rows[1].next_edges, [8, 8]);
}

#[test]
fn terminator_bytes_inside_a_parameter_body_do_not_split_a_row() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        7, 8, 4, 1, 0xf6, 0xff, 0xe1, 0xe3, 0xff, 10, 11, 7, 7, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5,
        0x05, 0xf6, 0xe3,
    ]);
    payload.extend_from_slice(&[
        8, 8, 4, 1, 0xf6, 0xff, 11, 12, 8, 8, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);

    let rows = topology_rows(&payload);

    assert_eq!(rows.len(), 2);
    assert_eq!([rows[0].id, rows[1].id], [7, 8]);
    assert_eq!(rows[0].faces, [10, 11].map(NonZeroU32::new));
    assert_eq!(rows[0].next_edges, [7, 7]);
    assert_eq!(rows[1].next_edges, [8, 8]);
}

#[test]
fn preamble_before_a_row_survives_an_f2_terminator_in_its_body() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(b"PREAMBLE");
    payload.extend_from_slice(&[
        7, 8, 4, 1, 0xf6, 0xff, 0xe1, 0xf2, 0xe3, 0xff, 10, 11, 7, 7, 0, 0, 0xe3, 0x81, 0x0d, 0xe1,
        0xf5, 0x05, 0xf6, 0xe3,
    ]);
    payload.extend_from_slice(&[
        8, 8, 4, 1, 0xf6, 0xff, 11, 12, 8, 8, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);

    let rows = topology_rows(&payload);

    assert_eq!(rows.len(), 2);
    assert_eq!([rows[0].id, rows[1].id], [7, 8]);
    assert_eq!(rows[0].faces, [10, 11].map(NonZeroU32::new));
}

#[test]
fn recovery_stops_before_a_following_row_prefix() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        7, 8, 4, 1, 0xf6, 0xff, 10, 11, 7, 7, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);
    payload.extend_from_slice(&[9, 8, 4, 1, 0xf6, 0xff, 0xe1, 0xf2, 0xe3]);
    payload.extend_from_slice(&[0xab, 0xcd, 0xef, 0xe1, 0xe3]);
    payload.extend_from_slice(&[
        8, 8, 4, 1, 0xf6, 0xff, 11, 12, 8, 8, 0, 0, 0xe3, 0x81, 0x0d, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);

    let rows = topology_rows(&payload);

    assert_eq!(rows.len(), 2);
    assert_eq!([rows[0].id, rows[1].id], [7, 8]);
    assert_eq!(rows[1].faces, [11, 12].map(NonZeroU32::new));
    assert_eq!(rows[1].next_edges, [8, 8]);
}

#[test]
fn retains_nonzero_reference_geometry_after_topology_references() {
    let payload = [
        b't', b'o', b'p', b'o', b'l', b'_', b'r', b'e', b'f', b'_', b'd', b'a', b't', b'a', 0, 7,
        8, 4, 1, 0xf6, 0xff, // opaque parameter body
        10, 11, 7, 7, // face and next-edge references
        0, 68, // ref_geom[0] and ref_geom[1]
        0xe3, 0x81, 0x0d, // row close and array-item linkage
        0xe1, 0xe3,
    ];
    let face_ids = BTreeSet::from([10, 11]);

    assert_eq!(
        topology_rows_with_face_ids(&payload, Some(&face_ids))[0].faces,
        [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)]
    );
    let parameters = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &payload, Some(&face_ids))
    })
    .expect("curve parameter records");
    assert_eq!(parameters.len(), 1);
    assert_eq!(parameters[0].body, [0xff]);
    assert_eq!(parameters[0].reference_geometry, [0, 68]);
}

#[test]
fn reference_geometry_uses_the_generic_compact_lane() {
    let row = [10, 11, 7, 7, 0x81, 0x0d, 68, 0xe3];
    assert_eq!(
        topology_suffix_candidates(&row)
            .map(|candidates| candidates.into_iter().flatten().collect::<Vec<_>>()),
        Some(vec![TopologySuffixCandidate {
            start: 0,
            faces: [10, 11].map(NonZeroU32::new),
            next_edges: [7, 7],
            reference_geometry: [269, 68],
        }])
    );
}

#[test]
fn face_namespace_resolves_ambiguous_reference_boundaries() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        0x80, 0x90, // curve 144
        0x00, 0x28, 0x01, 0xf6, // type, feature, direction flags
        0xff, // opaque parameter byte
        0x80, 0x8f, 0x80, 0x8d, 0x81, 0x11, 0x2c, 0x00, 0x00, 0xe3, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);

    assert!(topology_rows(&payload).is_empty());
    assert!(parameter_records(&payload).is_empty());

    let face_ids = std::collections::BTreeSet::from([141, 143]);
    let rows = topology_rows_with_face_ids(&payload, Some(&face_ids));
    assert_eq!(
        rows,
        vec![CurveTopologyRow {
            id: 144,
            type_byte: 0,
            feature_id: 40,
            directions: [1, 0xf6],
            faces: [
                std::num::NonZeroU32::new(143),
                std::num::NonZeroU32::new(141)
            ],
            next_edges: [273, 44],
            offset: 15,
        }]
    );

    let parameters = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &payload, Some(&face_ids))
    })
    .expect("curve parameter records");
    assert_eq!(parameters.len(), 1);
    assert_eq!(parameters[0].curve_id, 144);
    assert_eq!(parameters[0].body, [0xff]);
}

#[test]
fn topology_evidence_resolves_an_ambiguous_suffix_with_an_unmaterialized_face() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[
        7, 8, 4, 1, 0xf6, 10, 0x80, 0x8d, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3,
    ]);
    payload.extend_from_slice(&[
        0x80, 0x90, 0x00, 0x28, 0x01, 0xf6, 0xff, 0x80, 0x8f, 0x80, 0x8d, 0x81, 0x11, 0x2c, 0x00,
        0x00, 0xe3, 0xe1, 0xf5, 0x05, 0xf6, 0xe3,
    ]);

    let face_ids = std::collections::BTreeSet::from([143]);
    let rows = topology_rows_with_face_ids(&payload, Some(&face_ids));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].id, 144);
    assert_eq!(
        rows[1].faces,
        [
            std::num::NonZeroU32::new(143),
            std::num::NonZeroU32::new(141)
        ]
    );
    assert_eq!(rows[1].next_edges, [273, 44]);
}

#[test]
fn reciprocal_face_cycles_disambiguate_a_bounded_row_suffix() {
    fn row(payload: &mut Vec<u8>, id: u8, faces: &[u8], next: [u8; 2]) {
        payload.extend_from_slice(&[id, 0, 4, 1, 0xf6, 0xff]);
        payload.extend_from_slice(faces);
        payload.extend_from_slice(&next);
        payload.extend_from_slice(&[0, 0, 0xe3, 0xe1, 0xe3]);
    }
    let fixture = |include_predecessor| {
        let mut payload = b"topol_ref_data\0".to_vec();
        row(&mut payload, 20, &[1, 0x81, 0x2c], [20, 22]);
        row(&mut payload, 21, &[1, 0x81, 0x2d], [21, 23]);
        row(&mut payload, 22, &[1, 0x81, 0x2c], [22, 10]);
        if include_predecessor {
            row(&mut payload, 23, &[1, 0x81, 0x2d], [23, 10]);
        }
        row(&mut payload, 10, &[0x81, 0x2c, 0x81, 0x2d], [20, 21]);
        payload
    };
    let face_ids = BTreeSet::from([1, 44, 300, 301]);
    let rows = topology_rows_with_face_ids(&fixture(true), Some(&face_ids));
    let recovered = rows
        .iter()
        .find(|row| row.id == 10)
        .expect("closed face cycles");
    assert_eq!(recovered.faces, [300, 301].map(NonZeroU32::new));
    assert_eq!(recovered.next_edges, [20, 21]);

    let incomplete = topology_rows_with_face_ids(&fixture(false), Some(&face_ids));
    assert!(incomplete.iter().all(|row| row.id != 10));
}

#[test]
fn materialized_face_evidence_precedes_namespace_face_evidence() {
    let row = [0x81, 0x73, 0x81, 0x71, 0x81, 0x4b, 0x81, 0x29, 0, 0, 0xe3];
    let materialized_face_ids = std::collections::BTreeSet::from([369, 371]);
    let namespace_face_ids = std::collections::BTreeSet::from([115, 369, 371]);

    assert_eq!(
        topology_suffix_with_face_ids(
            &row,
            Some(&materialized_face_ids),
            Some(&namespace_face_ids),
        ),
        Some((
            TopologySuffixCandidate {
                start: 0,
                faces: [371, 369].map(NonZeroU32::new),
                next_edges: [331, 297],
                reference_geometry: [0, 0],
            },
            false
        ))
    );
}

#[test]
fn parameter_records_withhold_rows_with_ambiguous_terminal_suffixes() {
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 8, 4, 1, 0xf6]);
    payload.extend_from_slice(&[1, 2, 3, 4, 5]);
    payload.extend_from_slice(&[0, 0, 0, 0, 0, 0xe3, 0xe1, 0xe3]);

    assert!(topology_rows(&payload).is_empty());
    assert!(parameter_records(&payload).is_empty());
}

#[test]
fn row_boundary_outweighs_prefix_like_bytes_inside_a_dense_body() {
    let payload = [
        b't', b'o', b'p', b'o', b'l', b'_', b'r', b'e', b'f', b'_', b'd', b'a', b't', b'a', 0,
        0xff, 0xe1, 0xe3, // named prototype segment
        7, 8, 4, 1, 0xf6, // row prefix
        0xfc, 5, 9, 8, 4, 1, 0xf6, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, // dense body with a false prefix
        10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3,
    ];

    assert_eq!(topology_rows(&payload).len(), 1);
    assert_eq!(
        parameter_records(&payload)[0].body[0..7],
        [0xfc, 5, 9, 8, 4, 1, 0xf6]
    );
}

#[test]
fn final_curve_row_uses_the_next_array_boundary() {
    let payload = b"topol_ref_data\0\x07\x08\x04\x01\xf6\xff\x0a\x0b\x07\x07\0\0\xe3\x80\xe0\xe1\xf5\x05\xf6\xe0\0lo_array\0";
    assert_eq!(
        topology_rows(payload),
        vec![CurveTopologyRow {
            id: 7,
            type_byte: 8,
            feature_id: 4,
            directions: [1, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 15,
        }]
    );
}

#[test]
fn depdb_four_field_cross_section_array_withholds_rows() {
    let payload = b"crv_array\0\xf2\xf8\x02crv_id\0\x06type\0\x08feat_id\0\x04topol_ref_data\0\x07\x08\x04\x01\xf6\xe4\xff\0\x09\x0a\0\xe1\xe0next_record\0";
    let rows = crate::decode::with_service_context(|ctx| depdb_cross_section_rows(ctx, payload))
        .expect("DEPDB cross-section rows");
    assert!(rows.is_empty());
}

#[test]
fn decodes_complete_depdb_one_sided_curve_array() {
    let payload = b"crv_array\0\xf2\xf8\x02crv_id\0\x06type\0\x08feat_id\0\x04topol_ref_data\0\x07\x08\x04\x01\xf6\xe4\xff\0\x08\0\x09\x0a\0\xe1\xe0next_record\0";

    let rows = crate::decode::with_service_context(|ctx| depdb_cross_section_rows(ctx, payload))
        .expect("DEPDB cross-section rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 7);
    assert_eq!(rows[0].type_byte, 8);
    assert_eq!(rows[0].feature_id, 4);
    assert_eq!(rows[0].directions, [1, 0xf6]);
    assert_eq!(
        rows[0].suffix,
        DepdbCurveSuffix {
            section_plane: 8,
            next_curve: 9,
            reference_surface: 10
        }
    );
    assert_eq!(rows[0].body, [0xe4, 0xff]);
    assert!(rows[0].scalar_tokens.is_empty());
    assert!(rows[0].references.is_empty());
    assert_eq!(rows[0].opaque_spans.len(), 1);
    assert_eq!(rows[0].opaque_spans[0].offset, 0);
    assert_eq!(rows[0].opaque_spans[0].raw, [0xe4, 0xff]);
}

#[test]
fn row_terminator_selects_the_first_short_or_long_marker() {
    let short_then_long = [0xe1, 0xe3, 0, 0xe1, 0xf5, 0x05, 0xf6, 0xe3];
    assert_eq!(
        row_terminator(&short_then_long, 0, short_then_long.len()),
        Some((0, 2))
    );
    let long_then_short = [0xe1, 0xf5, 0x05, 0xf6, 0xe3, 0, 0xe1, 0xe3];
    assert_eq!(
        row_terminator(&long_then_short, 0, long_then_short.len()),
        Some((0, 5))
    );
}

#[test]
fn binds_agreeing_fc05_caps_to_one_typed_cylinder() {
    let circle = |curve_id, ordinate, offset| Fc05Circle {
        curve_id,
        center_row_frame: [3.0, 4.0],
        radius_mm: 2.0,
        sample_direction_row_frame: cadmpeg_ir::units::HypotDirection2::normalized_with_length([
            1.0, 0.0,
        ])
        .expect("unit sample direction")
        .0,
        angle_parameter: crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [1.0, 0.0],
        },
        cap_ordinate_row_frame: Some(ordinate),
        point_count: 8,
        max_residual: 0.0,
        offset,
    };
    let topology = |curve_id, plane_id, offset| CurveTopologyRow {
        id: curve_id,
        type_byte: 5,
        feature_id: 4,
        directions: [1, 0xf6],
        faces: [
            std::num::NonZeroU32::new(10),
            std::num::NonZeroU32::new(plane_id),
        ],
        next_edges: [curve_id, curve_id],
        offset,
    };
    let surface = |id, kind: crate::surface::SurfaceKind| crate::surface::SurfaceRow {
        id,
        kind,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture id fits usize"),
    };
    let pairs = fc05_cylinder_cap_pairs(
        &[circle(20, -5.0, 100), circle(21, 7.0, 200)],
        &[topology(20, 11, 100), topology(21, 12, 200)],
        &[
            surface(10, crate::surface::SurfaceKind::Cylinder),
            surface(11, crate::surface::SurfaceKind::Plane),
            surface(12, crate::surface::SurfaceKind::Plane),
        ],
    );

    assert_eq!(
        pairs,
        vec![Fc05CylinderCapPair {
            surface_id: 10,
            cap_edges: vec![
                crate::curve::Fc05CapEdge {
                    curve_id: 20,
                    cap_plane_id: 11,
                    cap_ordinate_row_frame: -5.0
                },
                crate::curve::Fc05CapEdge {
                    curve_id: 21,
                    cap_plane_id: 12,
                    cap_ordinate_row_frame: 7.0
                }
            ],
            center_row_frame: [3.0, 4.0],
            radius_mm: 2.0,
            reference_direction_row_frame: [1.0, 0.0],
            parameter_sense: crate::curve::ParameterSense::Increasing,
            cap_ordinates_row_frame: vec![-5.0, 7.0],
            offset: 100,
        }]
    );
}

#[test]
fn fc05_cap_pairs_require_unique_topology_and_surface_identities() {
    let circle = |curve_id, ordinate, offset| Fc05Circle {
        curve_id,
        center_row_frame: [3.0, 4.0],
        radius_mm: 2.0,
        sample_direction_row_frame: cadmpeg_ir::units::HypotDirection2::normalized_with_length([
            1.0, 0.0,
        ])
        .expect("unit sample direction")
        .0,
        angle_parameter: crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [1.0, 0.0],
        },
        cap_ordinate_row_frame: Some(ordinate),
        point_count: 8,
        max_residual: 0.0,
        offset,
    };
    let topology = |curve_id, plane_id, offset| CurveTopologyRow {
        id: curve_id,
        type_byte: 5,
        feature_id: 4,
        directions: [1, 0xf6],
        faces: [
            std::num::NonZeroU32::new(10),
            std::num::NonZeroU32::new(plane_id),
        ],
        next_edges: [curve_id, curve_id],
        offset,
    };
    let surface = |id, kind: crate::surface::SurfaceKind, offset| crate::surface::SurfaceRow {
        id,
        kind,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset,
    };
    let circles = [circle(20, -5.0, 100), circle(21, 7.0, 200)];
    let topology_rows = [topology(20, 11, 100), topology(21, 12, 200)];
    let surfaces = [
        surface(10, crate::surface::SurfaceKind::Cylinder, 10),
        surface(11, crate::surface::SurfaceKind::Plane, 11),
        surface(12, crate::surface::SurfaceKind::Plane, 12),
    ];

    let mut duplicate_topology = topology_rows.to_vec();
    duplicate_topology.push(topology(20, 11, 300));
    assert!(fc05_cylinder_cap_pairs(&circles, &duplicate_topology, &surfaces).is_empty());

    let mut duplicate_surfaces = surfaces.to_vec();
    duplicate_surfaces.push(surface(10, crate::surface::SurfaceKind::Cylinder, 20));
    assert!(fc05_cylinder_cap_pairs(&circles, &topology_rows, &duplicate_surfaces).is_empty());

    let duplicate_circles = [
        circle(20, -5.0, 100),
        circle(20, 7.0, 150),
        circle(21, 7.0, 200),
    ];
    assert!(fc05_cylinder_cap_pairs(&duplicate_circles, &topology_rows, &surfaces).is_empty());
}

#[test]
fn decodes_fc05_two_near_lane() {
    let bytes = [0x8b, 0x13, 0x11, 0x71, 0x7e, 0xcd, 0xf4];
    assert_eq!(
        fc05_scalar(&bytes, 0),
        Some((
            f64::from_be_bytes([0x40, 0x00, 0x13, 0x11, 0x71, 0x7e, 0xcd, 0xf4]),
            7
        ))
    );
    let lower = [0x71, 0x68, 0xf7, 0x91, 0x89, 0x97, 0x45, 0x2d];
    assert_eq!(
        fc05_scalar(&lower, 0),
        Some((
            f64::from_be_bytes([0x3f, 0xe6, 0x68, 0xf7, 0x91, 0x89, 0x97, 0x45]),
            7
        ))
    );
    let upper = [0xa3, 0x36, 0x6d, 0x17, 0x70, 0xe4, 0xb3];
    assert_eq!(
        fc05_scalar(&upper, 0),
        Some((
            f64::from_be_bytes([0x40, 0x18, 0x36, 0x6d, 0x17, 0x70, 0xe4, 0xb3]),
            7
        ))
    );
}

#[test]
fn withholds_fc05_caps_without_distinct_ordinates() {
    let circles = [Fc05Circle {
        curve_id: 20,
        center_row_frame: [3.0, 4.0],
        radius_mm: 2.0,
        sample_direction_row_frame: cadmpeg_ir::units::HypotDirection2::normalized_with_length([
            1.0, 0.0,
        ])
        .expect("unit sample direction")
        .0,
        angle_parameter: crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [1.0, 0.0],
        },
        cap_ordinate_row_frame: Some(5.0),
        point_count: 8,
        max_residual: 0.0,
        offset: 100,
    }];
    assert!(fc05_cylinder_cap_pairs(&circles, &[], &[]).is_empty());
}

#[test]
fn numerical_ranges_fc05_cap_agreement_separates_lengths_and_directions() {
    let circle = |curve_id, ordinate, offset| Fc05Circle {
        curve_id,
        center_row_frame: [0.0, 0.0],
        radius_mm: 2.0,
        sample_direction_row_frame: cadmpeg_ir::units::HypotDirection2::normalized_with_length([
            1.0, 0.0,
        ])
        .expect("unit sample direction")
        .0,
        angle_parameter: crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [1.0, 0.0],
        },
        cap_ordinate_row_frame: Some(ordinate),
        point_count: 8,
        max_residual: 0.0,
        offset,
    };
    let topology = |curve_id, plane_id, offset| CurveTopologyRow {
        id: curve_id,
        type_byte: 5,
        feature_id: 4,
        directions: [1, 0xf6],
        faces: [
            std::num::NonZeroU32::new(10),
            std::num::NonZeroU32::new(plane_id),
        ],
        next_edges: [curve_id, curve_id],
        offset,
    };
    let surface = |id, kind: crate::surface::SurfaceKind| crate::surface::SurfaceRow {
        id,
        kind,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture id fits usize"),
    };

    let topology = [topology(20, 11, 100), topology(21, 12, 200)];
    let surfaces = [
        surface(10, crate::surface::SurfaceKind::Cylinder),
        surface(11, crate::surface::SurfaceKind::Plane),
        surface(12, crate::surface::SurfaceKind::Plane),
    ];
    for radius in [1e-6, 1.0, 1e12] {
        let mut caps = [
            circle(20, -radius * 10., 100),
            circle(21, radius * 10., 200),
        ];
        for cap in &mut caps {
            cap.radius_mm = radius;
        }
        assert_eq!(
            fc05_cylinder_cap_pairs(&caps, &topology, &surfaces).len(),
            1
        );
        let mut wrong_radius = caps.clone();
        wrong_radius[1].radius_mm *= 1.0005;
        assert!(fc05_cylinder_cap_pairs(&wrong_radius, &topology, &surfaces).is_empty());
        let mut wrong_center = caps.clone();
        wrong_center[1].center_row_frame[0] = radius * 0.0005;
        assert!(fc05_cylinder_cap_pairs(&wrong_center, &topology, &surfaces).is_empty());
        caps[1].angle_parameter = crate::curve::Fc05AngleParameterRelation::Consistent {
            sense: crate::curve::ParameterSense::Increasing,
            reference_direction_row_frame: [0., 1.],
        };
        assert!(fc05_cylinder_cap_pairs(&caps, &topology, &surfaces).is_empty());
    }
}

#[test]
fn exact_helix_constructor_rejects_nonfinite_axial_coordinates() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(CurveExpressionHelix::new(1.0, value, 0.0, 1.0, 0.0, false).is_none());
        assert!(CurveExpressionHelix::new(1.0, 0.0, value, 1.0, 0.0, false).is_none());
    }
    let helix = CurveExpressionHelix::new(1.0, -2.0, 3.0, 1.0, 0.0, false)
        .expect("finite signed coordinates");
    assert_eq!(helix.height.get(), -2.0);
    assert_eq!(helix.z_start.get(), 3.0);
}

#[test]
fn cross_section_suffix_keeps_pointer_roles_out_of_parameters() {
    let tail = [0, 0x85, 0x00, 0, 0x86, 0x00, 0x87, 0x00, 0];
    let mut segment = vec![21, 0, 4, 1, 0xf6, 0xe4];
    segment.extend(tail);
    let row = crate::decode::with_service_context(|ctx| {
        super::super::parse_depdb_curve_segment(ctx, &segment, 100)
    })
    .expect("cross-section row")
    .expect("complete stored pointers");
    assert_eq!(row.body, [0xe4]);
    assert!(row.scalar_tokens.is_empty());
    assert!(row.references.is_empty());
    assert_eq!(row.opaque_spans.len(), 1);
    assert_eq!(row.opaque_spans[0].raw, [0xe4]);
    assert_eq!(
        json::to_value(row.suffix).expect("stored pointer tuple"),
        cadmpeg_core::json!([0, 1280, 0, 1536, 1792, 0]),
    );
}

#[test]
fn cross_section_suffix_requires_six_complete_typed_references() {
    for tail in [
        vec![0, 9, 10, 0],
        vec![0, 8, 0, 9, 0xe4, 0],
        vec![0, 8, 0, 9, 0x80, 1, 0],
        vec![0, 8, 0, 9, 10, 0x81],
        vec![1, 8, 0, 9, 10, 0],
        vec![0, 8, 1, 9, 10, 0],
        vec![0, 8, 0, 9, 10, 1],
    ] {
        let mut segment = vec![21, 0, 4, 1, 0xf6, 0xff];
        segment.extend(tail);
        assert!(crate::decode::with_service_context(|ctx| {
            super::super::parse_depdb_curve_segment(ctx, &segment, 0)
        })
        .expect("typed pointer validation")
        .is_none());
    }
}

#[test]
fn cross_section_suffix_canonical_reference_widths() {
    for (tail, expected) in [
        (vec![0, 0, 0, 127, 127, 0], [0, 0, 0, 127, 127, 0]),
        (
            vec![0, 0x80, 0x80, 0, 0x80, 0x80, 0x80, 0x80, 0],
            [0, 128, 0, 128, 128, 0],
        ),
        (
            vec![0, 0xbf, 0xff, 0, 0xbf, 0xff, 0xbf, 0xff, 0],
            [0, 16383, 0, 16383, 16383, 0],
        ),
    ] {
        assert_eq!(
            super::super::cross_section_suffix_fields(&tail, 0),
            Some(expected)
        );
        for length in 0..tail.len() {
            assert!(super::super::cross_section_suffix_fields(&tail[..length], 0).is_none());
        }
    }
}

#[test]
fn cross_section_body_retains_terminal_byte_without_numeric_roles() {
    let segment = [21, 0, 4, 1, 0xf6, 0x18, 0, 8, 0, 9, 10, 0];
    let row = crate::decode::with_service_context(|ctx| {
        super::super::parse_depdb_curve_segment(ctx, &segment, 0)
    })
    .expect("cross-section scalar lane")
    .expect("complete six-reference tail");
    assert_eq!(row.body, [0x18]);
    assert!(row.scalar_tokens.is_empty());
    assert!(row.references.is_empty());
    assert_eq!(row.opaque_spans.len(), 1);
    assert_eq!(row.opaque_spans[0].raw, [0x18]);
}

#[test]
fn complete_count_body_precedes_materialized_face_suffix_preference() {
    for count in [3_u8, 6, 11] {
        let mut row = vec![7, 0, 3, 1, 0xf6, 0xfc, count];
        for _ in 0..count {
            row.extend_from_slice(&[0x18; 4]);
        }
        let suffix_start = row.len();
        row.extend_from_slice(&[0x81, 0x2c, 0, 0x81, 0x2d, 0x81, 0x2e, 0, 7, 0xe3]);
        let materialized = BTreeSet::from([44]);
        let (suffix, counted_body) =
            topology_suffix_with_face_ids(&row, Some(&materialized), Some(&materialized))
                .expect("unique complete count body owns its exact end");
        assert!(counted_body);
        assert_eq!(suffix.start, suffix_start);
        assert_eq!(suffix.faces, [300, 0].map(NonZeroU32::new));
        assert_eq!(suffix.next_edges, [301, 302]);
        assert_eq!(suffix.reference_geometry, [0, 7]);
        assert!(!materialized.contains(&300));
    }
}

fn declared_bare_curve_rows(named: bool, replay_owner: u8, replay_type: u8) -> Vec<u8> {
    let mut payload = b"crv_array\0".to_vec();
    if named {
        payload.extend_from_slice(b"\xe0\x01crv_id\0\x07\xe0\x01type\0\x08\xe0\x01feat_id\0\x03\xe0\x02crv_pnt_arr\0\xf9\x04\x04");
        payload.extend_from_slice(&[0x18; 16]);
        payload.extend_from_slice(b"\xe0\x01crv_hdr_geom_ptr[0]\0\x01");
    }
    payload.extend_from_slice(b"topol_ref_data\0\xe3\xf7\x16\x6b\xe1\xf2\xe3");
    if !named {
        payload.extend_from_slice(&[7, 8, 3, 1, 0xf6, 0xfc, 4]);
        payload.extend_from_slice(&[0x18; 16]);
        payload.extend_from_slice(&[1, 2, 7, 8, 0, 0, 0xe3, 0x6b, 0xe1, 0xe3]);
    }
    payload.extend_from_slice(&[9, replay_type, replay_owner, 1, 0xf6]);
    payload.extend_from_slice(&[0x18; 16]);
    payload.extend_from_slice(&[
        0x81, 0x2c, 0, 0x81, 0x2d, 0x81, 0x2e, 0, 7, 0xe3, 0x6b, 0xe1, 0xe3,
    ]);
    payload
}

#[test]
fn declared_bare_rows_use_complete_parameter_boundary() {
    for named in [false, true] {
        let payload = declared_bare_curve_rows(named, 3, 8);
        let faces = BTreeSet::from([44, 300]);
        let rows = topology_rows_with_face_ids(&payload, Some(&faces));
        let replay = rows
            .iter()
            .find(|row| row.id == 9)
            .expect("complete declared replay");
        assert_eq!(replay.faces, [300, 0].map(NonZeroU32::new));
        assert_eq!(replay.next_edges, [301, 302]);
        let parameters = crate::decode::with_service_context(|ctx| {
            parameter_records_with_face_ids(ctx, &payload, Some(&faces))
        })
        .expect("raw replay parameter retention");
        let replay = parameters
            .iter()
            .find(|row| row.curve_id == 9)
            .expect("replay raw body");
        assert_eq!(replay.body, [0x18; 16]);
        assert!(replay.scalar_tokens.is_empty());
        assert!(replay.references.is_empty());
        assert_eq!(replay.opaque_spans.len(), 1);
        assert_eq!(replay.opaque_spans[0].raw, [0x18; 16]);
        assert!(two_chart_pcurve_samples(&payload, Some(&faces))
            .iter()
            .all(|sample| sample.curve_id != 9));
    }
}

#[test]
fn declared_bare_rows_require_preceding_same_owner_and_type() {
    let faces = BTreeSet::from([44, 300]);
    for named in [false, true] {
        for (owner, kind) in [(4, 8), (3, 6)] {
            let payload = declared_bare_curve_rows(named, owner, kind);
            assert!(topology_rows_with_face_ids(&payload, Some(&faces))
                .iter()
                .all(|row| row.id != 9));
        }
    }
}

#[test]
fn declared_bare_rows_do_not_borrow_another_array_schema() {
    let payload = declared_bare_curve_rows(false, 3, 8);
    let declaration_end = payload
        .iter()
        .rposition(|&byte| byte == 9)
        .expect("replay id");
    let mut isolated = payload[..declaration_end].to_vec();
    isolated.extend_from_slice(b"crv_array\0topol_ref_data\0\xe3\xe1\xe3");
    isolated.extend_from_slice(&payload[declaration_end..]);
    let faces = BTreeSet::from([44, 300]);
    assert!(topology_rows_with_face_ids(&isolated, Some(&faces))
        .iter()
        .all(|row| row.id != 9));
}

#[test]
fn declared_bare_rows_keep_parameter_classes_separate() {
    let mut payload = declared_bare_curve_rows(false, 3, 8);
    let class_at = payload.len() - 3;
    assert_eq!(payload[class_at], 0x6b);
    payload.splice(class_at..=class_at, [0x82, 0x25]);
    let faces = BTreeSet::from([44, 300]);
    assert!(topology_rows_with_face_ids(&payload, Some(&faces))
        .iter()
        .all(|row| row.id != 9));
}

#[test]
fn declared_bare_rows_discard_incomplete_redeclarations() {
    let payload = declared_bare_curve_rows(false, 3, 8);
    let replay_at = payload
        .iter()
        .rposition(|&byte| byte == 9)
        .expect("replay id");
    let mut invalidated = payload[..replay_at].to_vec();
    invalidated.extend_from_slice(&[8, 8, 3, 1, 0xf6, 0xfc, 4]);
    invalidated.extend_from_slice(&[0x18; 15]);
    invalidated.extend_from_slice(&[1, 2, 7, 8, 0, 0, 0xe3, 0x6b, 0xe1, 0xe3]);
    invalidated.extend_from_slice(&payload[replay_at..]);
    let faces = BTreeSet::from([44, 300]);
    assert!(topology_rows_with_face_ids(&invalidated, Some(&faces))
        .iter()
        .all(|row| row.id != 9));
}

#[test]
fn declared_bare_rows_correct_materialized_low_byte_boundaries() {
    let payload = declared_bare_curve_rows(false, 3, 8);
    let faces = BTreeSet::from([44]);
    let rows = topology_rows_with_face_ids(&payload, Some(&faces));
    let replay = rows
        .iter()
        .find(|row| row.id == 9)
        .expect("complete declared frame");
    assert_eq!(replay.faces, [300, 0].map(NonZeroU32::new));
}

#[test]
fn declared_bare_rows_use_latest_complete_shape() {
    let payload = declared_bare_curve_rows(false, 3, 8);
    let replay_at = payload
        .iter()
        .rposition(|&byte| byte == 9)
        .expect("replay id");
    let mut redeclared = payload[..replay_at].to_vec();
    redeclared.extend_from_slice(&[8, 8, 3, 1, 0xf6, 0xfc, 2]);
    redeclared.extend_from_slice(&[0x18; 8]);
    redeclared.extend_from_slice(&[1, 2, 7, 8, 0, 0, 0xe3, 0x6b, 0xe1, 0xe3]);
    redeclared.extend_from_slice(&payload[replay_at..]);
    let faces = BTreeSet::from([44, 300]);
    assert!(topology_rows_with_face_ids(&redeclared, Some(&faces))
        .iter()
        .all(|row| row.id != 9));
}

#[test]
fn declared_bare_rows_replay_extended_named_entry_footer() {
    let payload = declared_bare_curve_rows(true, 3, 8);
    let old = b"\xe1\xf2\xe3";
    let at = payload
        .windows(old.len())
        .position(|bytes| bytes == old)
        .expect("named entry footer");
    let mut extended = payload;
    extended.splice(at..at + old.len(), [0xe1, 0xf5, 0x05, 0xf6, 0xf2, 0xe3]);
    let faces = BTreeSet::from([44, 300]);
    let rows = topology_rows_with_face_ids(&extended, Some(&faces));
    let replay = rows
        .iter()
        .find(|row| row.id == 9)
        .expect("complete named replay");
    assert_eq!(replay.faces, [300, 0].map(NonZeroU32::new));
    assert_eq!(replay.next_edges, [301, 302]);
}

#[test]
fn named_pcurve_uses_the_complete_stateful_scalar_frame() {
    let mut payload = b"crv_array\0crv_id\0\x07crv_pnt_arr\0\xf9\x02\x04".to_vec();
    payload.extend_from_slice(&[0x2f, 0, 0, 0xe6, 0x18, 0x0f, 0x18, 0x0f]);
    payload.extend_from_slice(b"\xe0\x01next_field\0\x01");
    let records = prototype_pcurve_endpoints(&payload, &mut Vec::new());
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].face_0_endpoints, [[2.0, 2.0], [0.0, 1.0]]);
    assert_eq!(records[0].face_1_endpoints, [[2.0, 2.0], [0.0, 1.0]]);

    let mut invalid = one_prototype_pcurve_input();
    let array_start = invalid.len() - 8;
    invalid[array_start] = 0xe4;
    let mut losses = Vec::new();
    assert!(prototype_pcurve_endpoints(&invalid, &mut losses).is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::PcurveScalarFrameUnresolved.kind()));
}

#[test]
fn counted_two_chart_stream_keeps_quarter_turns_and_bounded_repeats() {
    let make_payload = |body: &[u8]| {
        let mut payload = b"topol_ref_data\0".to_vec();
        payload.extend_from_slice(&[7, 0, 4, 1, 0xf6, 0xfc, 2]);
        payload.extend_from_slice(body);
        payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
        payload
    };
    let payload = make_payload(&[0x12, 0x18, 0xe5, 0x0f, 0xe6]);
    let records = two_chart_pcurve_samples(&payload, Some(&BTreeSet::from([10, 11])));
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].samples,
        [
            [[std::f64::consts::FRAC_PI_2, 0.0], [0.0, 0.0]],
            [[1.0, 1.0], [1.0, 1.0]],
        ]
    );

    let invalid = make_payload(&[0x18, 0xe7, 8]);
    let mut losses = Vec::new();
    let refused = crate::decode::with_service_context(|ctx| {
        decode_two_chart_pcurve_samples(ctx, &invalid, Some(&BTreeSet::from([10, 11])), &mut losses)
    })
    .expect("bounded invalid sampled pcurve");
    assert!(refused.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved.kind()));
}

#[test]
fn positional_pcurve_variable_repeat_has_an_owned_positive_count() {
    let mut record = parameter_record(7);
    record.body = vec![0x18, 0xe7, 4, 0x2f, 0x10, 0, 0x18, 0x2f, 0x10, 0];
    let (_, topology) = pcurve_quarter_turn_lane_input();
    let endpoints = pcurve_endpoints(
        std::slice::from_ref(&record),
        std::slice::from_ref(&topology),
        &mut Vec::new(),
    );
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].face_0_endpoints, [[0.0, 0.0], [0.0, 4.0]]);
    assert_eq!(endpoints[0].face_1_endpoints, [[0.0, 0.0], [0.0, 4.0]]);
    for count in [0, 8] {
        record.body[2] = count;
        assert!(pcurve_endpoints(
            std::slice::from_ref(&record),
            std::slice::from_ref(&topology),
            &mut Vec::new()
        )
        .is_empty());
    }
}

#[test]
fn sweep_named_samples_keep_signed_angles_and_tiny_coordinates() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let mut body = vec![0x11, 0x19, 0xa7, 0, 0, 0, 0, 0, 0, 0x15, 0x1b, 0xa6, 0x00];
    body.extend_from_slice(&[0x14, 0x00, 0x04, 0xd3, 0x16, 0x1a, 0xa4, 0x55]);
    body.extend_from_slice(&[0x13, 0x00, 0x12, 0x1a, 0x11, 0x32, 0xa8, 0, 0, 0, 0, 0, 0]);
    let make_payload = |body: &[u8]| {
        let mut payload =
            b"crv_array\0\xe0\x01crv_id\0\x09\xe0\x02crv_pnt_arr\0\xf9\x03\x04".to_vec();
        payload.extend_from_slice(body);
        payload.extend_from_slice(b"\xe0\x01crv_hdr_geom_ptr[0]\0\x0a\xe0\x01crv_hdr_geom_ptr[1]\0\x0b\xe0\x01next_crv_hdr_ptr[0]\0\x09\xe0\x01next_crv_hdr_ptr[1]\0\x09topol_ref_data\0");
        payload
    };
    let records = two_chart_pcurve_samples(&make_payload(&body), Some(&BTreeSet::from([10, 11])));
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].samples,
        [
            [
                [PI, f64::from_bits(0x3ca7_0000_0000_0000)],
                [-PI, f64::from_bits(0x3ca6_0000_0000_0000)]
            ],
            [
                [3. * FRAC_PI_2, f64::from_bits(0x3fef_ffff_ffff_ffd3)],
                [-FRAC_PI_2, f64::from_bits(0x3ca4_5555_5555_5555)]
            ],
            [
                [TAU, f64::from_bits((FRAC_PI_2.to_bits() & !0xff) | 0x1a)],
                [PI, f64::from_bits(0xbca8_0000_0000_0000)]
            ],
        ]
    );
    let (_, angular_ids) = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples_with_modes(
            ctx,
            &make_payload(&body),
            Some(&BTreeSet::from([10, 11])),
            &mut Vec::new(),
        )
    })
    .expect("angular production tag");
    assert_eq!(angular_ids, BTreeSet::from([9]));
    let mut sample_losses = Vec::new();
    let complete_samples = crate::decode::with_service_context(|ctx| {
        decode_two_chart_pcurve_samples(
            ctx,
            &make_payload(&body),
            Some(&BTreeSet::from([10, 11])),
            &mut sample_losses,
        )
    })
    .expect("complete named sample frame");
    assert_eq!(complete_samples.len(), 1);
    assert!(sample_losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::PcurveSampleCoordinatesDropped.kind()
        && loss.message.contains("Curve 9")
        && loss.message.contains("3 paired boundary samples")));
    body.push(0x18);
    let mut losses = Vec::new();
    let refused = crate::decode::with_service_context(|ctx| {
        decode_two_chart_pcurve_samples(
            ctx,
            &make_payload(&body),
            Some(&BTreeSet::from([10, 11])),
            &mut losses,
        )
    })
    .expect("bounded refusal");
    assert!(refused.is_empty());
    assert!(losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved.kind()
        && loss.message.contains("Curve 9")));
}

#[test]
fn angular_endpoint_frame_keeps_its_complete_boundary() {
    let body = [
        0x1a, 0x70, 0x22, 0x18, 0x0f, 0x18, 0x00, 0x04, 0xb3, 0x0f, 0x0f, 0x0f,
    ];
    let mut payload = b"topol_ref_data\0".to_vec();
    payload.extend_from_slice(&[7, 6, 4, 1, 0xf6]);
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    let faces = BTreeSet::from([10, 11]);
    let parameters = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &payload, Some(&faces))
    })
    .expect("complete parameter frame");
    assert_eq!(parameters.len(), 1);
    assert!(parameters[0].opaque_spans.is_empty());
    let topology = topology_rows_with_face_ids(&payload, Some(&faces));
    let endpoints = crate::curve::pcurve_endpoints(&parameters, &topology, &mut Vec::new());
    assert_eq!(endpoints.len(), 1);
    assert_eq!(
        endpoints[0].face_0_endpoints,
        [
            [f64::from_bits(0x3c70_2222_2222_2222), 0.0],
            [f64::from_bits(0x3fef_ffff_ffff_ffb3), 1.0],
        ]
    );
    assert_eq!(endpoints[0].face_1_endpoints, [[1.0, 0.0], [1.0, 1.0]]);
    let cache = crate::scalar::ScalarCache::default();
    assert!(crate::scalar::sheet_frames::pcurve(&body[..body.len() - 1], &cache).is_none());
    let mut trailing = body.to_vec();
    trailing.push(0x18);
    assert!(crate::scalar::sheet_frames::pcurve(&trailing, &cache).is_none());
    let mut full_width = vec![0x41];
    full_width.extend_from_slice(&0.25_f64.to_be_bytes()[1..]);
    full_width.extend_from_slice(&body[3..]);
    assert!(crate::scalar::sheet_frames::pcurve(&full_width, &cache)
        .expect("complete bounded endpoint body")
        .is_err());
    let mut refused = b"topol_ref_data\0".to_vec();
    refused.extend_from_slice(&[7, 6, 4, 1, 0xf6]);
    refused.extend_from_slice(&full_width);
    refused.extend_from_slice(&[10, 11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    let records = crate::decode::with_service_context(|ctx| {
        parameter_records_with_face_ids(ctx, &refused, Some(&faces))
    })
    .expect("retain unresolved literal body");
    let rows = topology_rows_with_face_ids(&refused, Some(&faces));
    let mut losses = Vec::new();
    assert!(crate::curve::pcurve_endpoints(&records, &rows, &mut losses).is_empty());
    assert!(losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::AngularEndpointLiteralUnresolved.kind()
        && loss.message.contains("Curve 7")));
}

#[test]
fn two_chart_productions_read_their_chart_coordinate_forms() {
    let body = [0x41, 0xfd, 0xa0, 0x19, 0x1e, 0xf4, 0x0b, 0x5f];
    let cache = crate::scalar::ScalarCache::default();
    for mode in [
        crate::curve::TwoChartScalarMode::Legacy,
        crate::curve::TwoChartScalarMode::Angular,
    ] {
        let (value, repeat, end) =
            crate::curve::two_chart_scalar_run(&body, 0, 1, None, &cache, mode)
                .expect("chart coordinate");
        assert_eq!(
            (value.to_bits(), repeat, end),
            (0xbffd_a019_1ef4_0b5f, 1, 8)
        );
    }
}

#[test]
fn fc05_reads_the_banded_positive_dict_heads() {
    for (prefix, value) in [(0x54, 0.18), (0x58, 0.22)] {
        let bytes = f64::to_be_bytes(value);
        let mut token = vec![prefix];
        token.extend_from_slice(&bytes[2..]);
        assert_eq!(fc05_scalar(&token, 0), Some((value, 7)));
    }
}

#[test]
fn complete_curve_row_linkage_accepts_extended_compact_links() {
    use super::super::complete_curve_row_linkage;
    // Saved Creo rows close with linkage links in the packed c0..df tier or
    // the extended ea (3 bytes) and eb (4 bytes) forms after the row close.
    assert!(complete_curve_row_linkage(&[
        0x91, 0xc1, 0xeb, 0x6a, 0x8d, 0x69, 0x74
    ]));
    assert!(complete_curve_row_linkage(&[0xcb, 0xed, 0x2a]));
    assert!(complete_curve_row_linkage(&[0xea, 0x83, 0x8e, 0xce]));
    assert!(complete_curve_row_linkage(&[
        0xf7, 0x15, 0xeb, 0x6a, 0x8d, 0x69, 0x8c
    ]));
    // Truncated extended links and control bytes are still rejected.
    assert!(!complete_curve_row_linkage(&[0xeb, 0x6a, 0x8d, 0x69]));
    assert!(!complete_curve_row_linkage(&[0xea, 0x83, 0x8e]));
    assert!(!complete_curve_row_linkage(&[0xff]));
    // The counted list keeps a standard compact count and takes extended links.
    assert!(complete_curve_row_linkage(&[
        0xf8, 0x02, 0xeb, 0x6a, 0x8d, 0x69, 0x74, 0xea, 0x83, 0x8e, 0xce
    ]));
    // An extended count is not a standard compact integer.
    assert!(!complete_curve_row_linkage(&[
        0xf8, 0xea, 0x01, 0x00, 0x00, 0x15
    ]));
}

#[test]
fn counted_two_chart_prefers_complete_angular_production_when_both_complete() {
    let tail = [0x47, 0xae, 0x14, 0x7a, 0xe1, 0x48];
    let mut first_row = vec![0x11, 0x4f];
    first_row.extend_from_slice(&tail);
    first_row.extend_from_slice(&[0x18, 0x18]);
    let payload = two_chart_body_payload(2, &first_row);
    let faces = BTreeSet::from([10, 11]);
    let mut losses = Vec::new();
    let (records, angular_ids) = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples_with_modes(ctx, &payload, Some(&faces), &mut losses)
    })
    .expect("counted frame");
    let [record] = records.as_slice() else {
        panic!("one counted fc 02 frame");
    };
    assert_eq!(angular_ids, BTreeSet::from([record.curve_id]));
    let expected = f64::from_be_bytes([
        0x3f, 0xc1, tail[0], tail[1], tail[2], tail[3], tail[4], tail[5],
    ]);
    assert_eq!(record.samples.len(), 2);
    assert_eq!(record.samples[0][0], [std::f64::consts::PI, expected]);
    assert_eq!(record.samples[0][1], [0.0, 0.0]);
    assert_eq!(record.samples[1], [[0.0; 2]; 2]);
}

#[test]
fn counted_two_chart_tags_angular_frame_with_identical_legacy_slots() {
    let faces = BTreeSet::from([10, 11]);
    for (first_row, expected) in [
        (
            &[0x11, 0x18, 0x18, 0x18][..],
            [[std::f64::consts::PI, 0.0], [0.0, 0.0]],
        ),
        (
            &[0x11, 0x00, 0x0f, 0x00, 0x18, 0x18][..],
            [[std::f64::consts::PI, 1.0], [0.0, 0.0]],
        ),
        (
            &[0x11, 0xe7, 0x03][..],
            [
                [std::f64::consts::PI, std::f64::consts::PI],
                [std::f64::consts::PI, std::f64::consts::PI],
            ],
        ),
    ] {
        let payload = two_chart_body_payload(2, first_row);
        let mut losses = Vec::new();
        let (records, angular_ids) = crate::decode::with_service_context(|ctx| {
            crate::curve::two_chart_pcurve_samples_with_modes(
                ctx,
                &payload,
                Some(&faces),
                &mut losses,
            )
        })
        .expect("counted frame");
        let [record] = records.as_slice() else {
            panic!("one counted fc 02 frame");
        };
        assert_eq!(angular_ids, BTreeSet::from([record.curve_id]));
        assert_eq!(record.samples[0], expected);
        assert_eq!(record.samples[1], [[0.0; 2]; 2]);
    }
}

#[test]
fn angular_legacy_compatibility_requires_identical_slots() {
    let faces = BTreeSet::from([10, 11]);
    let decode = |first_row: &[u8]| {
        let payload = two_chart_body_payload(2, first_row);
        let mut losses = Vec::new();
        let (records, angular_ids, legacy_compatible_ids) =
            crate::decode::with_service_context(|ctx| {
                crate::curve::two_chart_pcurve_samples_with_modes_and_legacy(
                    ctx,
                    &payload,
                    Some(&faces),
                    &mut losses,
                )
            })
            .expect("counted frame");
        let [record] = records.as_slice() else {
            panic!("one counted fc 02 frame");
        };
        assert_eq!(angular_ids, BTreeSet::from([record.curve_id]));
        legacy_compatible_ids
    };
    assert_eq!(decode(&[0x11, 0x18, 0x18, 0x18]).len(), 1);
    assert!(decode(&[0x14, 0x18, 0x18, 0x18]).is_empty());
}
