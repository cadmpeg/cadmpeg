// SPDX-License-Identifier: Apache-2.0
//! curve and guide records tests.

#![allow(clippy::doc_markdown)]

use cadmpeg_ir::codec::Codec;

use super::{
    a5_freeform_curve_stream, a5_guide_curve_stream, a8_freeform_curve_stream, a8_freeform_curves,
    inner_no_directory_a8_catpart, le_f64, CatiaCodec, Cursor, DecodeOptions,
    SolvedSurfaceGeometry, SurfaceGeometry, Variant,
};

#[test]
fn rolling_ball_parsers_reject_scale_relative_radius_disagreement() {
    let tiny = 1e-200;
    let mut bytes = a5_freeform_curve_stream();
    bytes[28..36].copy_from_slice(&le_f64(tiny));
    bytes[60..68].copy_from_slice(&le_f64(2.0 * tiny));
    bytes[100..108].copy_from_slice(&le_f64(std::f64::consts::PI));
    assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
}

/// A small radius widens the relative slack of the radii and not the slack of
/// the angle.
#[test]
fn a_station_checks_its_angle_apart_from_its_radii() {
    let station = |angle: f64| {
        let values = [1e-3, 0.0, 0.0, 0.0, 1.000_005e-3, 0.0, 0.0, 0.0, 0.0, angle]
            .map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite"));
        crate::families::a5a8::records::rolling_ball_site(values, [1e-5, 1e-8])
    };
    assert!(station(std::f64::consts::FRAC_PI_2).is_some());
    assert!(station(std::f64::consts::FRAC_PI_2 + 1e-6).is_none());
}

#[test]
fn guide_curve_parser_refuses_nonunit_site_direction() {
    let mut bytes = a5_guide_curve_stream();
    bytes[52..60].copy_from_slice(&le_f64(2.0));
    assert!(crate::families::a5a8::records::a5_guide_curves(&bytes).is_empty());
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
fn a8_station_with_a_short_chord_and_no_angle_takes_the_angle_of_the_chord() {
    let read = |angle: f64| {
        let mut bytes = a8_freeform_curve_stream();
        for (at, value) in [(60, angle.cos()), (68, angle.sin()), (108, 0.0)] {
            bytes[at..at + 8].copy_from_slice(&le_f64(value));
        }
        a8_freeform_curves(&bytes)
    };
    let curves = read(0.005);
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].chord_angles, 1);
    assert!((curves[0].sites[0].site.theta.get() - 0.005).abs() <= 1e-12);
    assert!(read(0.02).is_empty());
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
