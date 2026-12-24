// SPDX-License-Identifier: Apache-2.0
//! curve and guide records tests.

#![allow(clippy::doc_markdown)]

use cadmpeg_ir::codec::Codec;

use super::{
    a5_freeform_curve_stream, a5_guide_curve_stream, a5_guide_curve_stream_with_count,
    a6_freeform_curve_stream, a8_catpart, a8_freeform_curve_stream,
    a8_freeform_curve_stream_with_count, inner_no_directory_a8_catpart, le_f64, CatiaCodec, Cursor,
    DecodeOptions, SolvedSurfaceGeometry, SurfaceGeometry, Variant,
};

#[test]
fn rolling_ball_parsers_accept_finite_nonzero_radii() {
    for radius in [1e-200, 1e200, 1e308] {
        let mut a5 = a5_freeform_curve_stream();
        a5[28..36].copy_from_slice(&le_f64(radius));
        a5[60..68].copy_from_slice(&le_f64(radius));
        let [curve] = crate::families::a5a8::records::a5_freeform_curves(&a5)
            .try_into()
            .expect("one consolidated rolling-ball jet");
        assert_eq!(curve.sites[0].site.radius(), radius);

        let mut a8 = a8_freeform_curve_stream();
        a8[36..44].copy_from_slice(&le_f64(radius));
        a8[68..76].copy_from_slice(&le_f64(radius));
        let [curve] = crate::families::a5a8::records::a8_freeform_curves(&a8)
            .try_into()
            .expect("one common-form rolling-ball jet");
        assert_eq!(curve.sites[0].site.radius(), radius);
    }
}

#[test]
fn rolling_ball_parsers_reject_scale_relative_radius_disagreement() {
    let tiny = 1e-200;
    let mut bytes = a5_freeform_curve_stream();
    bytes[28..36].copy_from_slice(&le_f64(tiny));
    bytes[60..68].copy_from_slice(&le_f64(2.0 * tiny));
    bytes[100..108].copy_from_slice(&le_f64(std::f64::consts::PI));
    assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
}

#[test]
fn consolidated_curve_parser_reads_width2_frame() {
    let curves = crate::families::a5a8::records::a5_freeform_curves(&a6_freeform_curve_stream());
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].knots().len(), 2);
    assert_eq!(curves[0].sites[1].site.radius(), 2.0);
}

#[test]
fn guide_curve_parser_reads_position_and_unit_direction_jet() {
    let curves = crate::families::a5a8::records::a5_guide_curves(&a5_guide_curve_stream());
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].degree, 5);
    assert_eq!(curves[0].sites[0].point.get(), [0.0, 0.0, 0.0]);
    assert_eq!(curves[0].sites.len(), 2);
    let points = curves[0]
        .sites
        .iter()
        .map(|site| site.point.get())
        .collect::<Vec<_>>();
    let derivatives = vec![[0.0; 3]; 2];
    let (knots, controls) = crate::nurbs::quintic_jet_bspline(
        curves[0].degree,
        &curves[0].knots(),
        &points,
        &derivatives,
        &derivatives,
    )
    .expect("exact 3D quintic jet");
    assert_eq!(knots, [vec![0.0; 6], vec![1.0; 6]].concat());
    assert_eq!(
        controls.first().map(|point| point.get()),
        Some([0.0, 0.0, 0.0])
    );
    assert_eq!(
        controls.last().map(|point| point.get()),
        Some([2.0, 3.0, 4.0])
    );
}

#[test]
fn guide_curve_parser_refuses_nonunit_site_direction() {
    let mut bytes = a5_guide_curve_stream();
    bytes[52..60].copy_from_slice(&le_f64(2.0));
    assert!(crate::families::a5a8::records::a5_guide_curves(&bytes).is_empty());
}

#[test]
fn guide_curve_parser_accepts_frame_bounded_site_count() {
    let curves =
        crate::families::a5a8::records::a5_guide_curves(&a5_guide_curve_stream_with_count(4097));
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].knots().len(), 4097);
    assert_eq!(curves[0].sites.len(), 4097);
}

#[test]
fn u32_guide_curve_accepts_the_same_site_count_as_the_compact_reader() {
    let curves = crate::families::a5a8::records::a5_guide_curves(&u32_guide_curve_stream(4097));
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].degree, 5);
    assert_eq!(curves[0].sites.len(), 4097);
    assert_eq!(curves[0].sites[0].point.get(), [0.0, 0.0, 0.0]);
    assert_eq!(curves[0].sites[4096].knot.get(), 4096.0);
}

fn u32_guide_curve_stream(count: u32) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&count.to_le_bytes());
    payload.extend_from_slice(&5u32.to_le_bytes());
    payload.extend_from_slice(&count.to_le_bytes());
    payload.push(0x04);
    for site in 0..count {
        payload.extend_from_slice(&le_f64(f64::from(site)));
    }
    payload.push(0x01);
    for block in 0..3 {
        for _site in 0..count {
            let values = if block == 0 {
                [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]
            } else {
                [0.0; 6]
            };
            for value in values {
                payload.extend_from_slice(&le_f64(value));
            }
        }
    }
    let mut tail = [0u8; 48];
    tail[16..24].copy_from_slice(&le_f64(0.0));
    tail[24..32].copy_from_slice(&le_f64(1.0));
    tail[40..48].copy_from_slice(&le_f64(1.0));
    payload.extend_from_slice(&tail);
    let mut record = vec![0xa5, 0x03, 0x39];
    record.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("payload length")
            .to_le_bytes(),
    );
    record.push(0x05);
    record.extend_from_slice(&payload);
    record
}

#[test]
fn spanning_class_39_guide_reads_the_reassembled_payload() {
    let mut bytes = vec![0xb2, 0x03, 0x20, 0x01, 0x05, 0xaa];
    bytes.extend_from_slice(&u32_guide_curve_stream(2));
    let split = 18;
    let sources = [vec![
        crate::wire::records::SourceExtent::within(&bytes, 0, split).expect("first extent"),
        crate::wire::records::SourceExtent::within(&bytes, split, bytes.len())
            .expect("second extent"),
    ]];
    let records = crate::wire::records::consolidated_records_in_sources(&bytes, &sources)
        .expect("scan spanning guide");
    let guide = records
        .iter()
        .find(|record| record.class() == 0x39)
        .expect("class-39 frame");
    assert!(guide.payload().is_none());
    let curves =
        crate::families::a5a8::records::a5_guide_curves_from_records(&bytes, &sources, &records);
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].sites.len(), 2);
    let (curve, limits) =
        crate::families::a5a8::records::a39_guide_and_limits(&bytes, &sources, guide)
            .expect("reassembled ruled guide");
    assert_eq!(curve.sites.len(), 2);
    assert_eq!([limits.v, limits.guides], [[0.0, 1.0]; 2]);
}

#[test]
fn guide_curve_parser_rejects_nonfinite_jet_channels() {
    for offset in [12, 124, 220] {
        let mut bytes = a5_guide_curve_stream();
        bytes[offset..offset + 8].copy_from_slice(&le_f64(f64::NAN));
        assert!(
            crate::families::a5a8::records::a5_guide_curves(&bytes).is_empty(),
            "offset {offset}"
        );
    }

    let mut repeated_knot = a5_guide_curve_stream();
    repeated_knot[20..28].copy_from_slice(&le_f64(0.0));
    assert!(crate::families::a5a8::records::a5_guide_curves(&repeated_knot).is_empty());
}

#[test]
fn a8_curve_parser_reads_common_form_rolling_ball_jet() {
    let curves = crate::families::a5a8::records::a8_freeform_curves(&a8_freeform_curve_stream());
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].object_id, 0x1234_5678);
    assert_eq!(curves[0].multiplicities(), vec![6, 6]);
    assert_eq!(curves[0].sites[1].site.radius(), 2.0);

    let mut repeated_knot = a8_freeform_curve_stream();
    repeated_knot[26..34].copy_from_slice(&le_f64(0.0));
    assert!(crate::families::a5a8::records::a8_freeform_curves(&repeated_knot).is_empty());

    let mut invalid_endpoint_multiplicity = a8_freeform_curve_stream();
    invalid_endpoint_multiplicity[34] = 21;
    assert!(
        crate::families::a5a8::records::a8_freeform_curves(&invalid_endpoint_multiplicity)
            .is_empty()
    );
}

#[test]
fn a8_freeform_curve_yields_a_rolling_ball_jet_definition() {
    let jet =
        crate::families::a5a8::records::a8_freeform_curves(&a8_freeform_curve_stream()).remove(0);
    assert!(crate::families::a5a8::records::rolling_ball_jet_definition(&jet).is_some());
}

#[test]
fn a8_curve_parser_accepts_frame_bounded_site_count() {
    let curves = crate::families::a5a8::records::a8_freeform_curves(
        &a8_freeform_curve_stream_with_count(8193),
    );
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].sites.len(), 8193);
}

#[test]
fn a8_curve_parser_reads_the_u32_form() {
    let compact = a8_freeform_curve_stream();
    let mut payload = vec![0x80];
    for value in [2_u32, 5, 0, 0, 2, 0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&compact[18..34]);
    for multiplicity in [6_u32; 2] {
        payload.extend_from_slice(&multiplicity.to_le_bytes());
    }
    payload.extend_from_slice(&compact[36..36 + 480]);
    payload.extend_from_slice(&[0; 63]);
    let stream = |payload: &[u8]| {
        let mut bytes = compact[..3].to_vec();
        let length = u32::try_from(payload.len()).expect("payload length");
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&compact[7..11]);
        bytes.extend_from_slice(payload);
        bytes
    };
    let read = |bytes: &[u8]| crate::families::a5a8::records::a8_freeform_curves(bytes);
    let mut wide = read(&stream(&payload));
    let mut expected = read(&compact);
    assert_eq!(wide.len(), 1);
    assert!(wide[0].wide && !expected[0].wide);
    expected[0].wide = true;
    assert_eq!(wide.remove(0), expected.remove(0));
    payload.pop();
    assert!(read(&stream(&payload)).is_empty());
}

#[test]
fn a8_station_with_a_short_chord_and_no_angle_takes_the_angle_of_the_chord() {
    let read = |angle: f64| {
        let mut bytes = a8_freeform_curve_stream();
        for (at, value) in [(60, angle.cos()), (68, angle.sin()), (108, 0.0)] {
            bytes[at..at + 8].copy_from_slice(&le_f64(value));
        }
        crate::families::a5a8::records::a8_freeform_curves(&bytes)
    };
    let curves = read(0.005);
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].chord_angles, 1);
    assert!((curves[0].sites[0].site.theta.get() - 0.005).abs() <= 1e-12);
    assert!(read(0.02).is_empty());
}

#[test]
fn a8_curve_parser_accepts_each_object_frame_flag() {
    for flag in [0x03, 0x13, 0x83, 0x93] {
        let mut bytes = a8_freeform_curve_stream();
        bytes[1] = flag;
        assert_eq!(
            crate::families::a5a8::records::a8_freeform_curves(&bytes).len(),
            1,
            "flag {flag:#04x}"
        );
    }

    let mut malformed = a8_freeform_curve_stream();
    malformed[1] = 0x23;
    assert!(crate::families::a5a8::records::a8_freeform_curves(&malformed).is_empty());
}

#[test]
fn indexed_a5_record_decoders_match_one_shot_wrappers() {
    let freeform = a5_freeform_curve_stream();
    let records = crate::wire::records::consolidated_records(&freeform);
    let one_shot = crate::families::a5a8::records::a5_freeform_curves(&freeform);
    let indexed =
        { crate::families::a5a8::records::a5_freeform_curves_from_records(&freeform, &records) };
    assert_eq!(one_shot.len(), indexed.len());
    for (one_shot, indexed) in one_shot.iter().zip(&indexed) {
        assert_eq!(one_shot.pos, indexed.pos);
        assert_eq!(one_shot.header_token, indexed.header_token);
        assert_eq!(one_shot.sites, indexed.sites);
    }

    let guide = a5_guide_curve_stream();
    let records = crate::wire::records::consolidated_records(&guide);
    let one_shot = crate::families::a5a8::records::a5_guide_curves(&guide);
    let indexed =
        { crate::families::a5a8::records::a5_guide_curves_from_records(&guide, &[], &records) };
    assert_eq!(one_shot.len(), indexed.len());
    for (one_shot, indexed) in one_shot.iter().zip(&indexed) {
        assert_eq!(one_shot.pos, indexed.pos);
        assert_eq!(one_shot.header_token, indexed.header_token);
        assert_eq!(one_shot.degree, indexed.degree);
        assert_eq!(one_shot.sites, indexed.sites);
    }

    let nurbs = a5_nurbs_curve_stream();
    let records = crate::wire::records::consolidated_records(&nurbs);
    assert_eq!(
        parsed_a5_nurbs_curves(&nurbs),
        crate::families::a5a8::records::a5_nurbs_curves_from_records(
            &nurbs,
            &records,
            &mut crate::nurbs::LaneRefusals::new()
        )
    );
}

fn parsed_a5_nurbs_curves(data: &[u8]) -> Vec<crate::families::a5a8::records::A5NurbsCurve> {
    crate::families::a5a8::records::a5_nurbs_curves(data)
}

pub(super) fn a5_nurbs_curve_stream() -> Vec<u8> {
    let knots = [-2.220_264_955_47_f64, 0.0, 2.220_264_955_47];
    let points = [
        [25.024_609_677_8, 20.779_735_044_5, 13.0],
        [24.316_927_644_1, 21.223_788_035_6, 13.0],
        [23.708_153_935, 21.667_841_026_7, 13.0],
        [23.236_619_670_7, 22.111_894_017_8, 13.0],
        [22.763_380_329_3, 23.0, 13.0],
        [23.236_619_670_7, 23.888_105_982_2, 13.0],
        [23.708_153_935, 24.332_158_973_3, 13.0],
        [24.316_927_644_1, 24.776_211_964_4, 13.0],
        [25.024_609_677_8, 25.220_264_955_5, 13.0],
    ];
    let mut payload = vec![0x15, 0x0d, 0x0c];
    for knot in knots {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x01);
    for point in points {
        for coordinate in point {
            payload.extend_from_slice(&f64::to_le_bytes(coordinate));
        }
    }
    payload.extend_from_slice(&[0x05, 0x09]);
    for value in [0.0, knots[2], 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    assert_eq!(payload.len(), 280);
    let mut record = vec![0xa5, 0x13, 0x16];
    record.extend_from_slice(
        &(u32::try_from(payload.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    record.push(0x0d);
    record.extend(payload);
    record
}

fn a5_nurbs_curve_stream_with_knot_count(knot_count: usize) -> Vec<u8> {
    assert_eq!(knot_count, 8193);
    let mut payload = vec![0x15, 0x08, 0x01, 0x20, 0x0c];
    for knot in 0..knot_count {
        payload.extend_from_slice(&f64::from(u32::try_from(knot).unwrap()).to_le_bytes());
    }
    payload.push(0x01);
    for _ in 0..(3 * knot_count) {
        for _ in 0..3 {
            payload.extend_from_slice(&0.0f64.to_le_bytes());
        }
    }
    payload.extend_from_slice(&[0x05, 0x09]);
    for value in [
        0.0,
        f64::from(u32::try_from(knot_count - 1).unwrap()),
        1.0,
        0.0,
    ] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    let mut record = vec![0xa5, 0x13, 0x16];
    record.extend_from_slice(
        &(u32::try_from(payload.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    record.push(0x0d);
    record.extend(payload);
    record
}

#[test]
fn a5_nurbs_curve_parser_expands_the_degree_five_knot_multiplicities() {
    let curves = parsed_a5_nurbs_curves(&a5_nurbs_curve_stream());
    let [curve] = curves.as_slice() else {
        panic!("one degree-five curve");
    };
    assert_eq!(curve.geometry.degree(), 5);
    assert_eq!(curve.geometry.control_points().len(), 9);
    assert_eq!(curve.geometry.knots().len(), 15);
    assert_eq!(curve.geometry.knots()[..6], [-2.220_264_955_47; 6]);
    assert_eq!(curve.geometry.knots()[6..9], [0.0; 3]);
    assert_eq!(curve.geometry.knots()[9..], [2.220_264_955_47; 6]);
    assert!(curve.geometry.weights().is_none());
}

#[test]
fn a5_nurbs_curve_parser_accepts_frame_bounded_knot_count() {
    let curves = parsed_a5_nurbs_curves(&a5_nurbs_curve_stream_with_knot_count(8193));
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].geometry.control_points().len(), 24_579);
    assert_eq!(curves[0].geometry.knots().len(), 24_585);
}

#[test]
fn a5_nurbs_curve_parser_rejects_nonfinite_knots_and_control_points() {
    let mut nonfinite_knot = a5_nurbs_curve_stream();
    nonfinite_knot[11..19].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(parsed_a5_nurbs_curves(&nonfinite_knot).is_empty());

    let mut nonfinite_control_point = a5_nurbs_curve_stream();
    nonfinite_control_point[36..44].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(parsed_a5_nurbs_curves(&nonfinite_control_point).is_empty());
}

#[test]
fn a5_nurbs_curve_parser_rejects_broken_frame_invariants() {
    let valid = a5_nurbs_curve_stream();
    for offset in [8, 9, 10, 27, 35, 252, 253, 254, 262, 270, 278, 286, 287] {
        let mut broken = valid.clone();
        broken[offset] ^= 1;
        assert!(
            parsed_a5_nurbs_curves(&broken).is_empty(),
            "offset {offset}"
        );
    }
}

#[test]
fn decode_float_packed_stream_transfers_a8_nurbs() {
    assert_eq!(
        crate::test_support::with_service_context(|ctx| crate::container::scan_bytes(
            ctx,
            a8_catpart()
        ))
        .expect("scan the container")
        .variant,
        Variant::FloatPackedInnerNoFbb
    );
    let mut cur = Cursor::new(a8_catpart());
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert_eq!(
        result.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .map(|source| (source.format.as_str(), source.object_id.as_str())),
        Some(("catia", "cgm-surface:decafbad"))
    );
}

#[test]
fn a_stream_with_a_freeform_curve_at_any_position_can_hold_one() {
    let can_hold = crate::families::a5a8::records::can_hold_freeform_curves;
    let curve = a5_freeform_curve_stream();
    for lead in [0, 1, 7] {
        let mut bytes = vec![0x32; lead];
        assert!(!can_hold(&bytes));
        bytes.extend_from_slice(&curve);
        assert!(can_hold(&bytes));
        assert!(!can_hold(&bytes[..bytes.len() - 1]));
    }
    assert!(can_hold(&a6_freeform_curve_stream()));
}

#[test]
fn decode_inner_no_directory_transfers_a8_nurbs() {
    assert_eq!(
        crate::test_support::with_service_context(|ctx| crate::container::scan_bytes(
            ctx,
            inner_no_directory_a8_catpart()
        ))
        .expect("scan the container")
        .variant,
        Variant::InnerNoDirectory
    );
    let mut cur = Cursor::new(inner_no_directory_a8_catpart());
    let result = CatiaCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert_eq!(
        result.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .map(|source| (source.format.as_str(), source.object_id.as_str())),
        Some(("catia", "cgm-surface:decafbad"))
    );
}
