// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use crate::layout::{part_copy, reference_plane};
use crate::test_support::{
    cluster_and_map, cluster_table, document, navigator_body_last, part_body_state,
    part_owner_bodies, role_partition_with_identifier, type_table, Object,
};

pub(crate) struct CopySpec<'a> {
    pub(crate) functions: &'a [(&'a str, bool)],
    pub(crate) records: &'a [Vec<u8>],
    pub(crate) scales: [f64; 3],
    pub(crate) mirror: u32,
    pub(crate) plane: Option<([f64; 3], [f64; 3])>,
    pub(crate) last: Option<u32>,
    pub(crate) saved: bool,
}

impl Default for CopySpec<'_> {
    fn default() -> Self {
        Self {
            functions: &[("JMPartCopyFunction", false)],
            records: &[],
            scales: [1.0; 3],
            mirror: 0,
            plane: None,
            last: None,
            saved: true,
        }
    }
}

pub(crate) fn copy_document(spec: &CopySpec<'_>) -> Vec<u8> {
    let mut objects: Vec<_> = (1..=3)
        .map(|id| Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        })
        .collect();
    let mut listed = Vec::new();
    for (index, (function, suppressed)) in spec.functions.iter().enumerate() {
        let id = 10 + u32::try_from(index).unwrap();
        listed.push(id);
        let mut body = part_body_state(function, u32::from(*suppressed) * 0x10);
        if *function == "JMPartCopyFunction" {
            let end = body.len();
            body.resize(end + part_copy::SECOND_SOURCE + 4, 0);
            for (offset, value) in [
                (part_copy::SOURCE, 1100),
                (part_copy::SECOND_SOURCE, 1100),
                (part_copy::DOUBLE_1, 1101),
                (part_copy::DOUBLE_2, 1102),
                (part_copy::DOUBLE_3, 1103),
                (part_copy::DOUBLE_4, 1104),
                (part_copy::OPTIONAL_PLANE, spec.mirror),
            ] {
                body[end + offset..end + offset + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        objects.push(Object {
            id,
            form: 1,
            flags: 0,
            body,
        });
    }
    objects.push(Object {
        id: 7,
        form: 2,
        flags: 0,
        body: part_owner_bodies(1, spec.records)[8..].to_vec(),
    });
    objects.push(Object {
        id: 5000,
        form: 3,
        flags: 0,
        body: navigator_body_last(
            [1, 2, 3],
            &listed,
            spec.last.unwrap_or(*listed.last().unwrap()),
        ),
    });
    objects.push(Object {
        id: 1100,
        form: 4,
        flags: 0,
        body: vec![0; 24],
    });
    for (index, value) in spec.scales.into_iter().chain([1.0]).enumerate() {
        objects.push(Object {
            id: 1101 + u32::try_from(index).unwrap(),
            form: 5,
            flags: 0,
            body: value.to_le_bytes().to_vec(),
        });
    }
    if let Some((point, normal)) = spec.plane {
        let mut body = vec![0; reference_plane::LEN - 8];
        for (offset, values) in [
            (reference_plane::POINT, point),
            (reference_plane::NORMAL, normal),
        ] {
            for (index, value) in values.into_iter().enumerate() {
                let at = offset - 8 + index * 8;
                body[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
        objects.push(Object {
            id: 1200,
            form: 0,
            flags: 0,
            body,
        });
    }
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let mut streams = vec![
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        (
            "PSMtypetable",
            type_table(
                &[
                    "ReferencePlaneObject",
                    "CLSID_JMPart",
                    "CLSID_JMPartOwner",
                    "FeatureNavigatorObject",
                    "CLSID_JMPartReference",
                    "Double Value Object",
                ],
                &[],
            ),
        ),
    ];
    if spec.saved {
        streams.push((
            "PARASOLID/STREAM0.P_B",
            role_partition_with_identifier(
                "MONIKER/BODY_ID_ATTRIB",
                "SE 7.0.0.1 Type86",
                Some(1.0),
            ),
        ));
    }
    document(&streams)
}
