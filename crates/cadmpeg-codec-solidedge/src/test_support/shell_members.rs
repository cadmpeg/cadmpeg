// SPDX-License-Identifier: Apache-2.0

use super::{integer, node, pointer, pointers, real, sphere_partition, vector};

/// A wire shell with a line edge and a free vertex, in metres.
pub(crate) fn wire_members_partition(broken_chain: bool) -> Vec<u8> {
    let sphere = sphere_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&sphere)
        .unwrap()
        .unwrap();
    let mut bytes = sphere[..records.nodes().next().unwrap().range().start].to_vec();
    node(&mut bytes, 12, 2);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1; 6]);
    real(&mut bytes, 1.0e-8);
    real(&mut bytes, 1.0e-8);
    pointers(&mut bytes, &[1; 3]);
    bytes.push(0);
    pointer(&mut bytes, 1);
    bytes.extend_from_slice(&[2, 0]);
    pointer(&mut bytes, 3);
    pointers(&mut bytes, &[1; 6]);
    node(&mut bytes, 13, 3);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 4, 10, 1, 1]);
    node(&mut bytes, 16, 4);
    integer(&mut bytes, 0);
    pointer(&mut bytes, 1);
    real(&mut bytes, 0.0);
    pointers(
        &mut bytes,
        &[5, 1, if broken_chain { 99 } else { 1 }, 7, 1, 1, 2],
    );
    for (fin, vertex, other, sense) in [(5, 9, 6, b'+'), (6, 8, 5, b'-')] {
        node(&mut bytes, 17, fin);
        pointers(&mut bytes, &[1, 1, 1, 1, vertex, other, 4, 1, 1]);
        bytes.push(sense);
    }
    node(&mut bytes, 30, 7);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    vector(&mut bytes, [0.0, 0.0, 0.0]);
    vector(&mut bytes, [1.0, 0.0, 0.0]);
    for (vertex, point, position) in [
        (8, 11, [0.0, 0.0, 0.0]),
        (9, 12, [0.002, 0.0, 0.0]),
        (10, 13, [0.0, 0.003, 0.0]),
    ] {
        node(&mut bytes, 18, vertex);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 1, 1, 1, point]);
        real(&mut bytes, 0.0);
        pointer(&mut bytes, 2);
        node(&mut bytes, 29, point);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1]);
        vector(&mut bytes, position);
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}
