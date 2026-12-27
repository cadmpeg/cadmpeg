// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use crate::layout::{hole_prop_data, hole_slots, part_copy, reference_plane};
use crate::test_support::{
    cluster_and_map, cluster_table, document, navigator_body_last, part_body_state,
    part_owner_bodies, profile_group, role_partition_with_identifier, type_table, Member2d, Object,
    ProfileFrame, DRESSUP_CLASSES,
};

pub(crate) struct CopySpec<'a> {
    pub(crate) functions: &'a [(&'a str, bool)],
    pub(crate) records: &'a [Vec<u8>],
    pub(crate) scales: [f64; 3],
    pub(crate) mirror: u32,
    pub(crate) plane: Option<([f64; 3], [f64; 3])>,
    pub(crate) last: Option<u32>,
    pub(crate) saved: bool,
    pub(crate) body_ids: &'a [u32],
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
            body_ids: &[1],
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
        } else if *function == "JMHoleFunction" {
            add_hole(&mut body, &mut objects, 2000 + id * 10);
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
        form: 3,
        flags: 0,
        body: part_owner_bodies(1, spec.records)[8..].to_vec(),
    });
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body_last(
            [1, 2, 3],
            &listed,
            spec.last.unwrap_or(*listed.last().unwrap()),
        ),
    });
    objects.push(Object {
        id: 1100,
        form: 20,
        flags: 0,
        body: {
            let mut bytes = vec![0; 24];
            let at = crate::layout::part_reference::SITE - 8;
            bytes[at..at + 4].copy_from_slice(&4000_u32.to_le_bytes());
            bytes
        },
    });
    objects.push(Object {
        id: 4000,
        form: 21,
        flags: 0,
        body: vec![0; 4],
    });
    for (index, value) in spec.scales.into_iter().chain([1.0]).enumerate() {
        objects.push(Object {
            id: 1101 + u32::try_from(index).unwrap(),
            form: 14,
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
                    DRESSUP_CLASSES.as_slice(),
                    &["CLSID_JMPartReference", "CLSID_JSite"],
                ]
                .concat(),
                &[],
            ),
        ),
    ];
    streams.push((
        "JSite4000/\u{1}Ole",
        crate::test_support::link_stream(["source.par", "source.par"], [None, None]),
    ));
    let saved: Vec<_> = spec
        .body_ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            (
                format!("PARASOLID/STREAM{index}.P_B"),
                role_partition_with_identifier(
                    "MONIKER/BODY_ID_ATTRIB",
                    "SE 7.0.0.1 Type86",
                    Some(f64::from(*id)),
                ),
            )
        })
        .collect();
    if spec.saved {
        streams.extend(
            saved
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.clone())),
        );
    }
    document(&streams)
}

fn add_hole(body: &mut Vec<u8>, objects: &mut Vec<Object>, set: u32) {
    let end = body.len();
    body.resize(end + hole_slots::HEAD_DIAMETER + 4, 0);
    for (offset, value) in [
        (hole_slots::PROFILE, set + 1),
        (hole_slots::PROPERTIES, set + 4),
        (hole_slots::KIND, set + 5),
        (hole_slots::SIDE, set + 6),
    ] {
        body[end + offset..end + offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    objects.extend(profile_group(
        set,
        &ProfileFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
        },
        1,
        set + 3,
        &[Member2d::Hole([0.0; 2])],
    ));
    let mut properties = vec![0; 80 - 8];
    for (offset, value) in [
        (hole_prop_data::DIAMETER, 0.005_f64),
        (hole_prop_data::DEPTH, 0.01),
    ] {
        properties[offset - 8..offset].copy_from_slice(&value.to_le_bytes());
    }
    objects.push(Object {
        id: set + 4,
        form: 18,
        flags: 0,
        body: properties,
    });
    for (index, value) in [13.0_f64, 1.0].into_iter().enumerate() {
        objects.push(Object {
            id: set + 5 + u32::try_from(index).unwrap(),
            form: 14,
            flags: 0,
            body: value.to_le_bytes().to_vec(),
        });
    }
}

pub(crate) fn part_copy_body_record(body: u32, creator: &str, features: &[u32]) -> Vec<u8> {
    let mut bytes = vec![1, 0, 1, 0x9c];
    bytes.extend(0x0c_u32.to_le_bytes());
    bytes.extend(body.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.push(2);
    bytes.extend(u32::try_from(creator.len()).unwrap().to_le_bytes());
    bytes.extend(creator.as_bytes());
    bytes.extend(u32::try_from(features.len()).unwrap().to_le_bytes());
    bytes.extend(features.iter().flat_map(|feature| feature.to_le_bytes()));
    bytes.extend(6_u32.to_le_bytes());
    bytes.extend(b"Source");
    bytes.extend(1_u32.to_le_bytes());
    bytes
}
