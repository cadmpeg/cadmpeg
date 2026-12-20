// SPDX-License-Identifier: Apache-2.0
//! Polyline curve tests.

use crate::test_support::polyline::polyline_cube_stream;

/// The written length tolerance in millimetres.
const POSITION_TOLERANCE: f64 = 1.0e-9;

/// The byte range of field `name` in the first node of `kind`.
fn field_range(stream: &[u8], kind: u16, name: &str) -> std::ops::Range<usize> {
    let records = crate::records::PrimaryRecords::read(stream)
        .unwrap()
        .unwrap();
    let node = records.nodes().find(|node| node.kind() == kind).unwrap();
    node.field_range(name).unwrap()
}

#[test]
fn a_polyline_reads_its_positions_with_unit_parameter_steps_from_its_base() {
    let (stream, written) = polyline_cube_stream(2.5).expect("the polyline fixture");
    let records = super::PrimaryRecords::read(&stream).unwrap().unwrap();
    let parsed = super::parse(&records);
    assert!(parsed.refusals.is_empty());
    let [curve] = parsed.curves.as_slice() else {
        panic!("one polyline curve");
    };
    assert!(!curve.reversed);
    assert_eq!(curve.geometry.point_count(), written.len());
    for (index, written) in written.iter().enumerate() {
        let parameter = curve.geometry.parameter_at(index).unwrap().get();
        let point = curve.geometry.point_at(index).unwrap().get();
        assert_eq!(parameter.to_bits(), written.parameter.to_bits());
        assert!((point.x - written.point.x).abs() <= POSITION_TOLERANCE);
        assert!((point.y - written.point.y).abs() <= POSITION_TOLERANCE);
        assert!((point.z - written.point.z).abs() <= POSITION_TOLERANCE);
    }
}

#[test]
fn a_polyline_with_one_position_is_refused() {
    let (mut stream, _) = polyline_cube_stream(0.0).expect("the polyline fixture");
    let count = field_range(&stream, 185, "n_pvecs");
    stream[count].copy_from_slice(&1_u32.to_be_bytes());
    let records = super::PrimaryRecords::read(&stream).unwrap().unwrap();
    let parsed = super::parse(&records);
    assert!(parsed.curves.is_empty());
    let [refusal] = parsed.refusals.as_slice() else {
        panic!("one refused polyline");
    };
    assert_eq!(refusal.cause, "states fewer than two positions");
}

#[test]
fn a_negative_sense_marks_the_polyline_reversed() {
    let (mut stream, _) = polyline_cube_stream(0.0).expect("the polyline fixture");
    let sense = field_range(&stream, 200, "sense");
    stream[sense].copy_from_slice(b"-");
    let records = super::PrimaryRecords::read(&stream).unwrap().unwrap();
    let parsed = super::parse(&records);
    let [curve] = parsed.curves.as_slice() else {
        panic!("one polyline curve");
    };
    assert!(curve.reversed);
}
