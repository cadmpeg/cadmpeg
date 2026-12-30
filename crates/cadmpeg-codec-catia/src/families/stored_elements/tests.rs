// SPDX-License-Identifier: Apache-2.0
//! Tagged groups over synthetic record streams (`docs/formats/catia.md` §7.7,
//! Tagged groups).

use cadmpeg_ir::math::Vector3;

use super::{Store, StoredElement};
use crate::test_support::test_b5::{b5_plane_payload, coordinates};
use crate::test_support::test_e5::append_e5_record;

const fn back(distance: u8) -> u8 {
    4 * distance + 1
}

const fn ahead(distance: u8) -> u8 {
    4 * (distance - 1) + 3
}

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn plane(origin: [f64; 3], u: [f64; 3], v: [f64; 3]) -> Vec<u8> {
    [scalars(&origin), vec![0xc0], scalars(&u), scalars(&v)].concat()
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn line(origin: [f64; 3], direction: [f64; 3]) -> Vec<u8> {
    [
        scalars(&origin),
        scalars(&direction),
        scalars(&[1.0, 0.0, 10.0]),
    ]
    .concat()
}

fn stream(frames: &[u8]) -> Vec<u8> {
    let long = |value: usize| u32::try_from(value).expect("a u32 value").to_le_bytes();
    let mut body = vec![0; 8];
    body.extend([0xa8, 0x06, 0x7a, 1, 0, 0, 0]);
    body.extend(long(frames.len()));
    body.extend(frames);
    [&[1][..], &long(body.len()), &body].concat()
}

fn addressed(records: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut frames = Vec::new();
    for (class, payload) in records {
        let flag = if *class == 0x5b { 0x13 } else { 0x03 };
        let length = u8::try_from(payload.len()).expect("a short payload");
        frames.extend([0xb2, flag, *class, length, back(1)]);
        frames.extend(payload);
    }
    stream(&frames)
}

fn element(stream: &[u8], tag: u32) -> Option<StoredElement> {
    Store::journal(stream)
        .expect("a stated journal")
        .element(tag)
}

fn near(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < 1.0e-12, "{actual} {expected}");
    }
}

fn axis_system(on: [u8; 3]) -> Vec<(u8, Vec<u8>)> {
    let at = [1.0, 2.0, 3.0];
    let mut records = vec![
        (0x27, plane(at, X, Y)),
        (0x27, plane(at, Y, Z)),
        (0x27, plane(at, Z, X)),
        (0x0e, line(at, X)),
        (0x0e, line(at, Y)),
        (0x0e, line(at, Z)),
        (0x5b, vec![0x81, ahead(1)]),
        (0x61, vec![0x83, ahead(1), ahead(2), ahead(3)]),
    ];
    for (address, plane) in (9..).zip(on) {
        records.push((0x5f, vec![0x81, back(address - plane), 0x05]));
    }
    records
}

#[test]
fn a_tagged_axis_system_has_a_face_on_each_plane_before_its_group() {
    let Some(StoredElement::AxisSystem { origin, axes }) =
        element(&addressed(&axis_system([3, 1, 2])), 7)
    else {
        panic!("an axis system");
    };
    near(coordinates(origin), [1.0, 2.0, 3.0]);
    let axes = axes.map(|axis| *axis.as_raw());
    assert_eq!(axes, [X, Y, Z].map(|[x, y, z]| Vector3::new(x, y, z)));
    assert_eq!(element(&addressed(&axis_system([1, 1, 2])), 7), None);
}

#[test]
fn a_repeated_identity_names_no_record() {
    let mut records = Vec::new();
    for origin in [1.0, 2.0] {
        append_e5_record(
            &mut records,
            0xc8,
            10,
            &b5_plane_payload([origin, 0.0, 0.0]),
        );
    }
    append_e5_record(&mut records, 0xf4, 20, &[0x81, 0x80 + 21]);
    append_e5_record(&mut records, 0x08, 21, &[0x81, 0x80 + 22]);
    append_e5_record(&mut records, 0x00, 22, &[0x81, 0x80 + 10]);
    assert_eq!(Store::e5(&records).element(20), None);
}

#[test]
fn a_curve_incidence_whose_stations_disagree_yields_no_vertex() {
    let mut incidence = vec![0x82, ahead(1), ahead(2), 0x82];
    for ordinal in [1_u32, 2] {
        incidence.extend(0.0_f64.to_le_bytes());
        incidence.extend(ordinal.to_le_bytes());
    }
    let records = vec![
        (0x5d, vec![0x81, ahead(1)]),
        (0x06, incidence),
        (0x0e, line([0.0, 0.0, 0.0], X)),
        (0x0e, line([10.0, 0.0, 0.0], X)),
    ];
    assert_eq!(element(&addressed(&records), 1), None);
}
