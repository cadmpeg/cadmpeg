// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::bytes::{put_u16, put_u32};

use super::{
    disc_partition, integer, node, pointer, pointers, real, sphere_partition, vector, Object,
};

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

/// The ring face of `disc_partition` whose edge names an `INTERSECTION` of a
/// plane (node 21) and a NURBS surface (`B_SURFACE` 11, `NURBS_SURF` 13): degree
/// 1 by 2, clamped, with poles `(0, 2v, 2v(1 - v))` mm on the `u = 0` row and
/// `(2, 2v, 4v(1 - v))` mm on the `u = 1` row, so that the isoline `u = 1/2`
/// has poles `(1, 0, 0)`, `(1, 1, 1.5)`, `(1, 2, 0)` mm. The plane is `x = 1`
/// mm when `isoline_in_plane` is set and `x = 1.5` mm otherwise. The chart
/// (node 12) holds the isoline points at `v = 0` and `v = 1/2` and a point
/// count that differs from its stated count, so the chart is unusable. The
/// edge's one vertex (node 19) is at `(5, 0, 0)` mm and no isoline reaches it.
pub(crate) fn nurbs_isoline_intersection_partition(isoline_in_plane: bool) -> Vec<u8> {
    let mut bytes = disc_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&bytes)
        .unwrap()
        .unwrap();
    let circle = records
        .nodes()
        .find(|node| node.kind() == 31)
        .unwrap()
        .range();
    let fin_vertex = records
        .nodes()
        .find(|node| node.kind() == 17)
        .unwrap()
        .field_range("vertex")
        .unwrap();
    bytes[fin_vertex].copy_from_slice(&19u16.to_be_bytes());
    let mut curve = Vec::new();
    node(&mut curve, 38, 9);
    integer(&mut curve, 0);
    pointers(&mut curve, &[1, 2, 1, 1, 1]);
    curve.push(b'+');
    pointers(&mut curve, &[21, 11, 12, 1, 1]);
    bytes.splice(circle, curve);
    bytes.truncate(bytes.len() - 4);

    node(&mut bytes, 124, 11);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    pointers(&mut bytes, &[13, 1]);

    let witnesses = [[0.001, 0.0, 0.0], [0.001, 0.001, 0.00075]];
    bytes.extend_from_slice(&40u16.to_be_bytes());
    integer(&mut bytes, 2);
    pointer(&mut bytes, 12);
    real(&mut bytes, 0.0);
    real(&mut bytes, 1.0);
    integer(&mut bytes, 0);
    real(&mut bytes, 1.0e-6);
    real(&mut bytes, 0.0);
    real(&mut bytes, -3.14158e13);
    real(&mut bytes, -3.14158e13);
    for witness in witnesses {
        vector(&mut bytes, witness);
    }

    bytes.extend_from_slice(&126u16.to_be_bytes());
    pointer(&mut bytes, 13);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&2u16.to_be_bytes());
    integer(&mut bytes, 2);
    integer(&mut bytes, 3);
    bytes.extend_from_slice(&[0, 0]);
    integer(&mut bytes, 2);
    integer(&mut bytes, 2);
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes.extend_from_slice(&3u16.to_be_bytes());
    pointers(&mut bytes, &[14, 15, 16, 17, 18]);

    let poles = [
        [0.0, 0.0, 0.0],
        [0.0, 0.001, 0.001],
        [0.0, 0.002, 0.0],
        [0.002, 0.0, 0.0],
        [0.002, 0.001, 0.002],
        [0.002, 0.002, 0.0],
    ];
    bytes.extend_from_slice(&45u16.to_be_bytes());
    integer(&mut bytes, 18);
    pointer(&mut bytes, 14);
    for pole in poles {
        vector(&mut bytes, pole);
    }
    for (index, multiplicities) in [(15, [2u16, 2]), (16, [3, 3])] {
        bytes.extend_from_slice(&127u16.to_be_bytes());
        integer(&mut bytes, 2);
        pointer(&mut bytes, index);
        for multiplicity in multiplicities {
            bytes.extend_from_slice(&multiplicity.to_be_bytes());
        }
    }
    for index in [17, 18] {
        bytes.extend_from_slice(&128u16.to_be_bytes());
        integer(&mut bytes, 2);
        pointer(&mut bytes, index);
        real(&mut bytes, 0.0);
        real(&mut bytes, 1.0);
    }

    node(&mut bytes, 18, 19);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 1, 1, 1, 20]);
    real(&mut bytes, 0.0);
    pointer(&mut bytes, 2);
    node(&mut bytes, 29, 20);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1]);
    vector(&mut bytes, [0.005, 0.0, 0.0]);

    node(&mut bytes, 50, 21);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    vector(
        &mut bytes,
        [if isoline_in_plane { 0.001 } else { 0.0015 }, 0.0, 0.0],
    );
    vector(&mut bytes, [1.0, 0.0, 0.0]);
    vector(&mut bytes, [0.0, 1.0, 0.0]);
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
