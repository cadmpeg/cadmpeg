// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{
    body_record, cluster_and_map, cluster_table, document, navigator_body, part_body,
    part_owner_bodies, profile_group, slot_object, square, topology_proxy, type_table, Object,
    ProfileFrame, Slot, EXTENT_CLASSES,
};

pub(crate) fn body_proxy(bodies: &[u32]) -> Vec<u8> {
    if let [body] = bodies {
        return topology_proxy(15, *body, 0, &[]);
    }
    let mut bytes = vec![0_u8; 25];
    bytes[16] = 0xc8;
    bytes[17] = 8;
    bytes.extend(u32::try_from(bodies.len()).unwrap().to_le_bytes());
    for body in bodies {
        bytes.extend([15, 0, 0, 0]);
        bytes.extend(body.to_le_bytes());
        bytes.extend([0; 9]);
    }
    bytes
}

pub(crate) struct CutoutBodies<'a> {
    pub(crate) features: [&'a [u32]; 2],
    pub(crate) target: Option<&'a [u8]>,
    pub(crate) target_class: u16,
    pub(crate) profiles: usize,
    pub(crate) order: &'a [u32],
    pub(crate) owner: bool,
    pub(crate) target_slot: bool,
    pub(crate) later: Option<&'a str>,
    pub(crate) second_creator_read: bool,
}

pub(crate) fn cutout_bodies(form: &CutoutBodies<'_>) -> Vec<u8> {
    let frame = ProfileFrame {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let mut objects = Vec::new();
    for id in 1..=3 {
        objects.push(Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        });
    }
    for (index, id) in [10, 20, 30].into_iter().enumerate() {
        let cut = id == 30;
        let count = if cut { form.profiles } else { 1 };
        let shift = 20 * (count - 1);
        let mut body = part_body(if cut {
            "JMCutoutFunction"
        } else {
            "JMProtrusionFunction"
        });
        let end = body.len();
        body.resize(
            end + shift + if cut && form.target_slot { 472 } else { 216 },
            0,
        );
        for profile in 0..count {
            let set = 1000 + u32::try_from(index * 10000 + profile * 1000).unwrap();
            let at = end + 72 + profile * 20;
            body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
            objects.extend(profile_group(set, &frame, 1, set + 100, &square()));
        }
        for (slot, (after, value)) in [(100, 13.0_f64), (128, 2.0), (184, 0.01)]
            .into_iter()
            .enumerate()
        {
            let key = 500 + u32::try_from(index * 10 + slot).unwrap();
            let at = end + shift + after;
            body[at..at + 4].copy_from_slice(&key.to_le_bytes());
            objects.extend(slot_object(key, Slot::Double(value)));
        }
        if cut && form.target_slot && form.target.is_some() {
            let at = end + shift + 468;
            body[at..at + 4].copy_from_slice(&600_u32.to_le_bytes());
        }
        objects.push(Object {
            id,
            form: 1,
            flags: 0,
            body,
        });
    }
    if let Some(function) = form.later {
        objects.push(Object {
            id: 40,
            form: 1,
            flags: 0,
            body: part_body(function),
        });
    }
    if let Some(target) = form.target {
        objects.push(Object {
            id: 600,
            form: form.target_class,
            flags: 0,
            body: target[8..].to_vec(),
        });
    }
    let mut records = Vec::new();
    if form.owner {
        for (index, (creator, features)) in [10, 20].into_iter().zip(form.features).enumerate() {
            let mut record = body_record(
                1,
                if index == 0 { 0x0c } else { 0x0d },
                creator,
                features,
                "",
            );
            record[8..12].copy_from_slice(&(if index == 0 { 1_u32 } else { 101 }).to_le_bytes());
            if index == 1 && !form.second_creator_read {
                record[8 + crate::layout::part_owner_body_tail::ONE] = 7;
            }
            records.push(record);
        }
    }
    objects.push(Object {
        id: 7,
        form: 3,
        flags: 0,
        body: if form.owner {
            part_owner_bodies(2, &records)[8..].to_vec()
        } else {
            vec![0; 8]
        },
    });
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body([1, 2, 3], form.order),
    });
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&EXTENT_CLASSES, &[])),
    ])
}
