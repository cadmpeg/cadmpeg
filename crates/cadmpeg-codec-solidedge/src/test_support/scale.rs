// SPDX-License-Identifier: Apache-2.0
//! Synthetic Scale Body objects.
use super::{cluster_and_map, part_body, put_reals, put_words, type_table, Object};

pub(crate) fn cluster(
    factors: [f64; 3],
    center: [f64; 3],
    key: u32,
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut body = scale_body([22, 23, 24]);
    let end = part_body("JMScaleBodyFunction").len() + 8;
    put_words(&mut body, end + crate::layout::scale_body::BODY, &[20]);
    put_words(&mut body, end + crate::layout::scale_body::ORIGIN, &[21]);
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

/// A Scale Body record with factor references relative to the function-name end.
pub(crate) fn scale_body(ids: [u32; 3]) -> Vec<u8> {
    use crate::layout::scale_body;

    let mut body = part_body("JMScaleBodyFunction");
    let end = body.len() + 8;
    body.resize(body.len() + scale_body::LEN, 0);
    for (offset, id) in [scale_body::SX, scale_body::SY, scale_body::SZ]
        .into_iter()
        .zip(ids)
    {
        put_words(&mut body, end + offset, &[id]);
    }
    body
}

/// A navigator-listed scale with absent body and origin references.
pub(crate) fn document(factors: [Option<f64>; 3]) -> Vec<u8> {
    let mut ids = [0_u32; 3];
    let mut extra = Vec::new();
    for (index, factor) in factors.into_iter().enumerate() {
        if let Some(value) = factor {
            let id = 600 + u32::try_from(index).unwrap();
            ids[index] = id;
            extra.push(Object {
                id,
                form: 14,
                flags: 0,
                body: value.to_le_bytes().to_vec(),
            });
        }
    }
    super::feature_with_groups(scale_body(ids), extra, &super::DRESSUP_CLASSES)
}
