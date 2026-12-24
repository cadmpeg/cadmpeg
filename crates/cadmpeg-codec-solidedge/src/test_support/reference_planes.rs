// SPDX-License-Identifier: Apache-2.0

use super::{cluster_and_map, document, navigator_body, put_reals, put_words, type_table, Object};

pub(crate) fn reference_plane_document(normal: [f64; 3], length: usize) -> Vec<u8> {
    let mut bytes = vec![0; 526 - 8];
    put_reals(&mut bytes, 13, &[0.025, 0.0, 0.0]);
    put_reals(&mut bytes, 37, &normal);
    put_words(&mut bytes, 430, &[0x10, 0x8000_0000, 0]);
    put_words(&mut bytes, 466, &[1]);
    put_words(&mut bytes, 494, &[2]);
    put_words(&mut bytes, 522, &[3]);
    let mut objects: Vec<_> = (1..=3)
        .map(|id| Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        })
        .collect();
    objects.push(Object {
        id: 20,
        form: 0,
        flags: 0,
        body: bytes[..length - 8].to_vec(),
    });
    objects.push(Object {
        id: 5000,
        form: 1,
        flags: 0,
        body: navigator_body([1, 2, 3], &[20]),
    });
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", super::cluster_table(&[0])),
        (
            "PSMtypetable",
            type_table(&["ReferencePlaneObject", "CLSID_JMFeatureNavigator"], &[]),
        ),
    ])
}
