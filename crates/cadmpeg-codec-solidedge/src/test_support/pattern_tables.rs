// SPDX-License-Identifier: Apache-2.0
//! Synthetic occurrence tables and copies from §8.1–§8.3.

use super::patterns::{pattern_class_names, pattern_profile_objects};
use super::{
    cluster_and_map, cluster_table, document, navigator_body, part_body_with_profile, type_table,
    Object, PatternSpec,
};

pub(crate) fn object(id: u32, form: u16, body: Vec<u8>) -> Object {
    Object {
        id,
        form,
        flags: 0,
        body,
    }
}

pub(crate) fn counted(bytes: &mut Vec<u8>, name: &[u8]) {
    bytes.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(name);
}

pub(crate) fn chained(function: &str, previous: u32) -> Vec<u8> {
    part_body_with_profile(function, 40, previous)
}

pub(crate) fn seed_list(bytes: &mut Vec<u8>, end: usize, seeds: &[u32]) {
    bytes.resize(end + 128 + seeds.len() * 20, 0);
    for (at, word) in [
        (116, 0x8000_0010),
        (120, u32::try_from(seeds.len()).unwrap()),
        (124, 0x8000_0000),
    ] {
        bytes[end + at..end + at + 4].copy_from_slice(&word.to_le_bytes());
    }
    for (index, id) in seeds.iter().enumerate() {
        let at = end + 128 + index * 20;
        bytes[at..at + 4].copy_from_slice(&id.to_le_bytes());
    }
}

pub(crate) fn carrier(seeds: &[u32], previous: u32) -> Vec<u8> {
    let mut body = part_body_with_profile("JMFastPatternFunction", 68, 101);
    let end = body.len() - 72;
    body[end + 40..end + 44].copy_from_slice(&previous.to_le_bytes());
    seed_list(&mut body, end, seeds);
    body
}

pub(crate) fn table_objects(spec: &PatternSpec<'_>, entries: Option<&[[u32; 4]]>) -> Vec<Object> {
    let mut objects = pattern_profile_objects(spec);
    if let Some(entries) = entries {
        let parameters = objects.iter_mut().find(|object| object.id == 200).unwrap();
        let base = parameters.body.len() - 50;
        parameters.body.resize(base + 74, 0);
        parameters
            .body
            .extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        for &[first, second, state, repeat] in entries {
            parameters
                .body
                .extend_from_slice(&u16::try_from(first).unwrap().to_le_bytes());
            parameters
                .body
                .extend_from_slice(&u16::try_from(second).unwrap().to_le_bytes());
            parameters.body.extend_from_slice(&state.to_le_bytes());
            parameters.body.extend_from_slice(&repeat.to_le_bytes());
        }
    }
    objects.extend((1..=3).map(|id| object(id, 0, vec![0; 8])));
    objects.push(object(10, 1, chained("JMProtrusionFunction", 0)));
    objects.push(object(13, 1, chained("JMProtrusionFunction", 10)));
    let mut group = vec![0; 341 - 8];
    group[106 - 8..110 - 8].copy_from_slice(&12_u32.to_le_bytes());
    group[337 - 8..341 - 8].copy_from_slice(&13_u32.to_le_bytes());
    objects.push(object(11, 2, group));
    objects.push(object(12, 1, carrier(&[10, 13], 13)));
    objects
}

pub(crate) fn smart_body(
    counts: [u32; 2],
    made: &[u32],
    seeds: &[u32],
    results: &[(u32, u32)],
) -> Vec<u8> {
    let mut bytes = vec![0; 40 - 8];
    for count in counts {
        bytes.extend_from_slice(&count.to_le_bytes());
    }
    for (position, state) in made.iter().enumerate() {
        bytes.extend_from_slice(&state.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        counted(
            &mut bytes,
            format!(
                "OccR{}C{}\0",
                position / usize::try_from(counts[1]).unwrap().max(1),
                position % usize::try_from(counts[1]).unwrap().max(1)
            )
            .as_bytes(),
        );
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
    for seed in seeds {
        bytes.extend_from_slice(&seed.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.push(3);
    bytes.extend_from_slice(&u32::try_from(results.len()).unwrap().to_le_bytes());
    bytes.resize(bytes.len() + results.len().div_ceil(8), 0);
    for &(id, position) in results {
        bytes.extend_from_slice(&id.to_le_bytes());
        let name = format!("OccR{position}C0\0");
        bytes.push(u8::try_from(4 * name.len()).unwrap());
        bytes.extend_from_slice(name.as_bytes());
    }
    bytes.extend_from_slice(&[0; 24]);
    counted(&mut bytes, b"JMSmartPatternFunction\0");
    let end = bytes.len();
    bytes.resize(end + 72, 0);
    bytes[end + 68..end + 72].copy_from_slice(&101_u32.to_le_bytes());
    seed_list(&mut bytes, end, seeds);
    bytes
}

pub(crate) fn smart_results(parts: &[u32]) -> Vec<u8> {
    super::mirror_copy_list_body(
        &parts
            .iter()
            .enumerate()
            .map(|(index, &part)| (u32::try_from(index).unwrap(), part))
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn mirror_body(seeds: &[u32], list: u32) -> Vec<u8> {
    let shift = seeds.len() * 4;
    let mut body = vec![0; 329 + shift - 8];
    body[92 - 8..96 - 8].copy_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
    for (index, seed) in seeds.iter().enumerate() {
        body[96 + index * 4 - 8..100 + index * 4 - 8].copy_from_slice(&seed.to_le_bytes());
    }
    body[106 + shift - 8..110 + shift - 8].copy_from_slice(&list.to_le_bytes());
    let name = b"JMMirrorCopyFunction\0";
    body[232 + shift - 8..236 + shift - 8]
        .copy_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    body[236 + shift - 8..236 + shift - 8 + name.len()].copy_from_slice(name);
    body[325 + shift - 8..329 + shift - 8].copy_from_slice(&20_u32.to_le_bytes());
    body
}

pub(crate) fn mirror_objects(
    seeds: &[u32],
    starts: &[u32],
    plane: ([f64; 3], [f64; 3]),
) -> Vec<Object> {
    let entries: Vec<_> = seeds.iter().copied().zip(60..).collect();
    let mut objects = vec![
        object(14, 2, mirror_body(seeds, 50)),
        object(50, 2, super::mirror_copy_list_body(&entries)),
    ];
    let mut previous = seeds.last().copied().unwrap_or(0);
    for (seed, copy) in entries {
        let body = if seed == 12 {
            carrier(starts, previous)
        } else {
            chained("JMProtrusionFunction", previous)
        };
        objects.push(object(copy, 1, body));
        previous = copy;
    }
    let mut body = vec![0; 61 - 8];
    for (at, vector) in [(13, plane.0), (37, plane.1)] {
        for (index, real) in vector.iter().enumerate() {
            body[at + index * 8 - 8..at + index * 8].copy_from_slice(&real.to_le_bytes());
        }
    }
    objects.push(object(20, 0, body));
    objects
}

pub(crate) fn table_document(mut objects: Vec<Object>, listed: &[u32]) -> Vec<u8> {
    objects.push(object(5000, 4, navigator_body([1, 2, 3], listed)));
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&pattern_class_names(), &[])),
    ])
}
