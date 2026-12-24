// SPDX-License-Identifier: Apache-2.0
//! Tagged groups over synthetic record streams (`docs/formats/catia.md` §7.7,
//! Tagged groups).

use cadmpeg_ir::math::Vector3;

use super::{Station, Store, StoredElement};
use crate::test_support::test_b5::{append_b5_record, b5_plane_payload, coordinates};
use crate::test_support::test_e5::append_e5_record;

/// A reference to the record `distance` allocations before.
const fn back(distance: u8) -> u8 {
    4 * distance + 1
}

/// A reference to the record `distance` allocations after.
const fn ahead(distance: u8) -> u8 {
    4 * (distance - 1) + 3
}

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn joined(head: &[u8], values: &[f64]) -> Vec<u8> {
    [head, &scalars(values)].concat()
}

/// An addressed plane payload with every axis component.
fn plane(origin: [f64; 3], u: [f64; 3], v: [f64; 3]) -> Vec<u8> {
    [scalars(&origin), vec![0xc0], scalars(&u), scalars(&v)].concat()
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// A line payload in the interval from 0 to 10.
fn line(origin: [f64; 3], direction: [f64; 3]) -> Vec<u8> {
    [
        scalars(&origin),
        scalars(&direction),
        scalars(&[1.0, 0.0, 10.0]),
    ]
    .concat()
}

/// The stream that states a journal of `frames`.
fn stream(frames: &[u8]) -> Vec<u8> {
    let long = |value: usize| u32::try_from(value).expect("a u32 value").to_le_bytes();
    let mut body = vec![0; 8];
    body.extend([0xa8, 0x06, 0x7a, 1, 0, 0, 0]);
    body.extend(long(frames.len()));
    body.extend(frames);
    [&[1][..], &long(body.len()), &body].concat()
}

/// A stream of one-byte-token records. The address of a record is its ordinal
/// from one.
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

fn point(element: Option<StoredElement>) -> [f64; 3] {
    match element {
        Some(StoredElement::Point(at)) => coordinates(at),
        other => panic!("no point: {other:?}"),
    }
}

/// A point group at address 2 whose vertex has the incidence `class` with
/// `payload` at address 6. A plane is at address 1.
fn point_group(class: u8, payload: Vec<u8>) -> Vec<(u8, Vec<u8>)> {
    vec![
        (0x27, plane([1.0, 2.0, 3.0], Y, Z)),
        (0x5b, vec![0x81, ahead(1)]),
        (0x64, vec![ahead(1), 0x0d]),
        (0x5d, vec![ahead(1), 0x00]),
        (0x05, vec![0x81, ahead(1)]),
        (class, payload),
    ]
}

#[test]
fn a_tagged_point_lies_in_the_chart_of_its_surface() {
    let records = point_group(0x04, joined(&[back(5)], &[4.0, 5.0]));
    near(point(element(&addressed(&records), 2)), [1.0, 6.0, 8.0]);
    // A tag that names no group, and a name of no record.
    assert_eq!(element(&addressed(&records), 3), None);
    assert_eq!(element(&addressed(&records), 40), None);
}

#[test]
fn a_tagged_point_can_store_its_coordinates() {
    let records = point_group(0x02, scalars(&[7.0, 8.0, 9.0]));
    near(point(element(&addressed(&records), 2)), [7.0, 8.0, 9.0]);
}

#[test]
fn an_incidence_without_a_reading_leaves_the_next_one() {
    let mut records = point_group(0x77, Vec::new());
    records[4].1 = vec![0x82, ahead(1), ahead(2)];
    records.push((0x02, scalars(&[7.0, 8.0, 9.0])));
    near(point(element(&addressed(&records), 2)), [7.0, 8.0, 9.0]);
}

#[test]
fn a_group_with_two_members_states_no_element() {
    let mut records = point_group(0x02, scalars(&[7.0, 8.0, 9.0]));
    records[1].1 = vec![0x82, ahead(1), ahead(1)];
    assert_eq!(element(&addressed(&records), 2), None);
}

/// A line group at address 2 over the line at address 1. The curve map is at
/// address 4, and its two ends are at the parameters 2 and 6.
fn line_group(edge: Vec<u8>) -> Vec<(u8, Vec<u8>)> {
    let end = |distance, at| [&[0x81, back(distance), 0x81][..], &scalars(&[at]), &[5]].concat();
    vec![
        (0x0e, line([1.0, 2.0, 3.0], Y)),
        (0x5b, vec![0x81, ahead(1)]),
        (0x5c, vec![0x81, ahead(8), 0x00]),
        (0x24, vec![0x81, back(3), 0x0f]),
        (0x06, end(1, 2.0)),
        (0x06, end(2, 6.0)),
        (0x05, vec![0x81, back(2)]),
        (0x05, vec![0x81, back(2)]),
        (0x5d, vec![back(2), 0x00]),
        (0x5d, vec![back(2), 0x00]),
        (0x5e, edge),
    ]
}

#[test]
fn a_tagged_line_runs_between_the_vertices_of_its_edge() {
    let [start, end] = [back(2), back(1)];
    let parameters = [back(6), back(5)];
    let short = [start, end, parameters[0], parameters[1], 0x21];
    let long = [back(7), start, end, parameters[0], parameters[1], 0x21];
    for edge in [short.to_vec(), long.to_vec()] {
        let Some(StoredElement::Line(ends)) = element(&addressed(&line_group(edge)), 2) else {
            panic!("a line");
        };
        let [start, end] = ends.map(coordinates);
        near(start, [1.0, 4.0, 3.0]);
        near(end, [1.0, 8.0, 3.0]);
    }
    assert_eq!(element(&addressed(&line_group(vec![start, end])), 2), None);
}

#[test]
fn a_tagged_one_face_sheet_is_a_plane() {
    let records = [
        (0x27, plane([1.0, 2.0, 3.0], Y, Z)),
        (0x5b, vec![0x81, ahead(1)]),
        (0x61, vec![0x81, ahead(1)]),
        (0x5f, vec![0x82, back(3), ahead(1), 0x05]),
    ];
    let Some(StoredElement::Plane(plane)) = element(&addressed(&records), 2) else {
        panic!("a plane");
    };
    near(coordinates(plane.origin()), [1.0, 2.0, 3.0]);
    assert_eq!(*plane.frame().axis().as_raw(), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(
        *plane.frame().reference().as_raw(),
        Vector3::new(0.0, 1.0, 0.0)
    );
}

/// An axis system at (1, 2, 3) whose group is at address 7. `on` is the plane
/// under each face, by address.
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

/// The record kinds of the framed streams.
struct Classes {
    plane: u8,
    group: u8,
    set: u8,
    vertex: u8,
    roster: u8,
    incidence: u8,
}

/// A point group 20 over the plane 10, by record identity.
fn identified(classes: &Classes, append: impl Fn(&mut Vec<u8>, u8, u32, &[u8])) -> Vec<u8> {
    let mut bytes = Vec::new();
    append(
        &mut bytes,
        classes.plane,
        10,
        &b5_plane_payload([1.0, 2.0, 3.0]),
    );
    append(&mut bytes, classes.group, 20, &[0x81, 0x80 + 21]);
    append(&mut bytes, classes.set, 21, &[0x81, 0x80 + 22, 3, 0]);
    append(&mut bytes, classes.vertex, 22, &[0x81, 0x80 + 23, 0]);
    append(&mut bytes, classes.roster, 23, &[0x81, 0x80 + 24]);
    append(
        &mut bytes,
        classes.incidence,
        24,
        &joined(&[0x81, 0x80 + 10], &[0.0, 0.0]),
    );
    bytes
}

#[test]
fn a_tag_of_a_framed_stream_is_a_record_identity() {
    let objects = identified(
        &Classes {
            plane: 0x27,
            group: 0x5b,
            set: 0x64,
            vertex: 0x5d,
            roster: 0x05,
            incidence: 0x04,
        },
        append_b5_record,
    );
    near(point(element(&stream(&objects), 20)), [1.0, 2.0, 3.0]);
    let records = identified(
        &Classes {
            plane: 0xc8,
            group: 0xf4,
            set: 0x0c,
            vertex: 0xfe,
            roster: 0x0d,
            incidence: 0x0c,
        },
        append_e5_record,
    );
    near(point(Store::e5(&records).element(20)), [1.0, 2.0, 3.0]);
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
fn an_incidence_states_a_station_for_each_curve() {
    let at = |values: &[f64]| values.iter().copied().map(Station::At).collect::<Vec<_>>();
    assert_eq!(
        Station::read(2, &[0x84]),
        Some(vec![Station::Unstated, Station::End(1)])
    );
    assert_eq!(
        Station::read(2, &[0x88]),
        Some(vec![Station::Unstated, Station::End(0)])
    );
    assert_eq!(
        Station::read(2, &joined(&[0x80], &[3.0])),
        Some(vec![Station::Unstated, Station::At(3.0)])
    );
    let compact = [scalars(&[3.0]), vec![5], scalars(&[4.0]), vec![9]].concat();
    let wide = [
        scalars(&[3.0]),
        vec![1, 0, 0, 0],
        scalars(&[4.0]),
        vec![2, 0, 0, 0],
    ]
    .concat();
    for tail in [
        [&[0x82][..], &compact].concat(),
        [&[0x82][..], &wide].concat(),
        [&[0x82][..], &wide, &[1]].concat(),
        [&[2, 0, 0, 0][..], &wide].concat(),
        wide.clone(),
    ] {
        assert_eq!(Station::read(2, &tail), Some(at(&[3.0, 4.0])), "{tail:?}");
    }
    assert_eq!(Station::read(3, &wide), None);
    assert_eq!(Station::read(1, &[0x84]), None);
}

/// The face of a datum plane is a template record.
#[test]
fn a_template_face_lies_on_the_plane_of_its_group() {
    let mut records = Vec::new();
    append_e5_record(&mut records, 0xc8, 10, &b5_plane_payload([1.0, 2.0, 3.0]));
    append_e5_record(&mut records, 0xf4, 20, &[0x81, 0x80 + 21]);
    append_e5_record(&mut records, 0x08, 21, &[0x81, 0x80 + 22]);
    let face = records.len();
    append_e5_record(&mut records, 0x00, 22, &[0x81, 0x80 + 10]);
    for kind in [0x03, 0x83, 0xc3] {
        records[face + 2] = kind;
        let Some(StoredElement::Plane(plane)) = Store::e5(&records).element(20) else {
            panic!("a plane");
        };
        near(coordinates(plane.origin()), [1.0, 2.0, 3.0]);
    }
}
