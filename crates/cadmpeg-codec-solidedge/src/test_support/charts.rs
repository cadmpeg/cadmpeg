// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::bytes::{put_u16, put_u32};

use super::{integer, node, pointer, real, sphere_partition, Object};

pub(crate) fn chart_partition(scale: f64) -> Vec<u8> {
    let sphere = sphere_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&sphere)
        .unwrap()
        .unwrap();
    let start = records.nodes().next().unwrap().range().start;
    let mut bytes = sphere[..start].to_vec();
    node(&mut bytes, 38, 2);
    integer(&mut bytes, 0);
    for _ in 0..5 {
        pointer(&mut bytes, 1);
    }
    bytes.push(b'+');
    for reference in [3, 4, 5, 6, 7] {
        pointer(&mut bytes, reference);
    }
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    bytes.extend_from_slice(&40u16.to_be_bytes());
    integer(&mut bytes, u32::try_from(points.len()).unwrap());
    pointer(&mut bytes, 5);
    real(&mut bytes, 0.0);
    real(&mut bytes, scale);
    integer(&mut bytes, u32::try_from(points.len()).unwrap());
    real(&mut bytes, 1.0e-6);
    real(&mut bytes, 0.0);
    real(&mut bytes, -3.14158e13);
    real(&mut bytes, -3.14158e13);
    for value in points.into_iter().flatten() {
        real(&mut bytes, value);
    }
    for index in [6, 7] {
        bytes.extend_from_slice(&41u16.to_be_bytes());
        integer(&mut bytes, 1);
        pointer(&mut bytes, index);
        bytes.push(b'H');
        for _ in 0..3 {
            real(&mut bytes, 0.0);
        }
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// The chart partition plus trimmed curves: node 8 restricts the
/// intersection, node 9 restricts node 8, node 10 restricts itself and node 11
/// restricts a node that is absent.
pub(crate) fn trimmed_chart_partition() -> Vec<u8> {
    let mut bytes = chart_partition(1.0);
    bytes.truncate(bytes.len() - 4);
    for (index, basis) in [(8, 2), (9, 8), (10, 10), (11, 99)] {
        node(&mut bytes, 133, index);
        integer(&mut bytes, 0);
        for _ in 0..5 {
            pointer(&mut bytes, 1);
        }
        bytes.push(b'+');
        pointer(&mut bytes, basis);
        for _ in 0..6 {
            real(&mut bytes, 0.0);
        }
        real(&mut bytes, 0.0);
        real(&mut bytes, 1.0);
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

pub(crate) fn drawing_sheet(id: u32, dimension_form: u32, name_form: u8, text: &str) -> Object {
    let d = 12 + if dimension_form == 0 { 20 } else { 110 };
    let n = d + if name_form == 0 { 57 } else { 75 };
    let units: Vec<_> = text.encode_utf16().collect();
    let mut bytes = vec![0; n + 4 + units.len() * 2];
    put_u32(&mut bytes, 8, u32::MAX);
    put_u32(&mut bytes, 16, dimension_form);
    bytes[d..d + 8].copy_from_slice(&0.297_f64.to_le_bytes());
    bytes[d + 8..d + 16].copy_from_slice(&0.420_f64.to_le_bytes());
    bytes[d + 48] = name_form;
    put_u32(&mut bytes, n, u32::try_from(units.len()).unwrap());
    for (i, unit) in units.iter().enumerate() {
        put_u16(&mut bytes, n + 4 + i * 2, *unit);
    }
    Object {
        id,
        form: 1,
        flags: 0,
        body: bytes[8..].to_vec(),
    }
}

pub(crate) fn drawing_group(targets: &[u32]) -> Object {
    let mut body = Vec::new();
    body.extend_from_slice(&u32::try_from(targets.len()).unwrap().to_le_bytes());
    for target in targets {
        body.extend_from_slice(&target.to_le_bytes());
    }
    Object {
        id: 3,
        form: 2,
        flags: 0,
        body,
    }
}
