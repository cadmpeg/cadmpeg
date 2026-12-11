// SPDX-License-Identifier: Apache-2.0
//! Synthetic Scale Body objects.
use super::{cluster_and_map, part_body, put_reals, put_words, type_table, Object};

pub(crate) fn cluster(
    factors: [f64; 3],
    center: [f64; 3],
    key: u32,
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut body = part_body("JMScaleBodyFunction");
    let end = body.len() + 8;
    body.resize(body.len() + 260, 0);
    for (offset, id) in [(72, 20), (100, 21), (160, 22), (180, 23), (200, 24)] {
        put_words(&mut body, end + offset, &[id]);
    }
    let mut proxy = vec![0; 25 - 8];
    put_words(&mut proxy, 21, &[key]);
    let mut vertex = vec![0; 160 - 8];
    put_reals(&mut vertex, 136, &center);
    let mut objects = vec![
        Object {
            id: 10,
            form: 0,
            flags: 0,
            body,
        },
        Object {
            id: 20,
            form: 1,
            flags: 0,
            body: proxy,
        },
        Object {
            id: 21,
            form: 1,
            flags: 0,
            body: vertex,
        },
    ];
    for (index, factor) in factors.into_iter().enumerate() {
        objects.push(Object {
            id: 22 + u32::try_from(index).unwrap(),
            form: 2,
            flags: 0,
            body: factor.to_le_bytes().to_vec(),
        });
    }
    let (bytes, map) = cluster_and_map(&objects);
    (
        bytes,
        map,
        type_table(
            &[
                "CLSID_JMPart",
                "CLSID_JMTopologyProxy",
                "Double Value Object",
            ],
            &[],
        ),
    )
}
