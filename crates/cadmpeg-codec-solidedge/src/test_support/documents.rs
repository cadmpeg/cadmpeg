// SPDX-License-Identifier: Apache-2.0
//! Synthetic documents for damaged-record and seed checks.

use cadmpeg_core::decode::View;

use super::{cluster_and_map, document, Object, MINI_CUTOFF, MINI_SECTOR, SECTOR};
use crate::psm::{Cluster, SpaceMap};

pub(crate) const CLUSTER: &str = "PSMcluster0";
pub(crate) const MAP: &str = "PSMspacemap/0x00000000";

pub(crate) fn documents() -> Vec<(&'static str, Vec<u8>)> {
    use super::{Feature, ProfileFrame, Slot, Slots};
    let xy = ProfileFrame {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    vec![
        (
            "feature-order",
            super::feature_document(&[
                Feature::Part("JMProtrusionFunction"),
                Feature::Part("JMCutoutFunction"),
            ]),
        ),
        (
            "extrude",
            super::extent_document(
                "JMProtrusionFunction",
                &xy,
                &super::square(),
                Slots {
                    kind: Slot::Double(13.0),
                    side: Slot::Double(2.0),
                    third: Slot::Dim(0.007),
                    angle: Slot::Empty,
                },
            ),
        ),
        (
            "flange",
            super::flange_document(&[super::FlangeSpec::default()], &[]),
        ),
        (
            "scale",
            super::scale::document([Some(1.0), Some(2.0), Some(3.0)]),
        ),
        (
            "sweep",
            super::sweep::sweep_document(&[(&xy, &super::square())], &[(&xy, &super::square())]),
        ),
    ]
}

fn word(bytes: &[u8], at: usize) -> u32 {
    View::u32_le_at(bytes, at).unwrap()
}
fn size(bytes: &[u8], at: usize) -> usize {
    usize::try_from(word(bytes, at)).unwrap()
}

pub(crate) fn streams(file: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mini = if word(file, SECTOR + 120) == 0 {
        0
    } else {
        SECTOR + size(file, SECTOR + 116) * SECTOR
    };
    let mut found = Vec::new();
    let mut pending = vec![(word(file, SECTOR + 76), String::new())];
    while let Some((index, storage)) = pending.pop() {
        if index == u32::MAX {
            continue;
        }
        let entry = SECTOR + usize::try_from(index).unwrap() * 128;
        let units: Vec<u16> = file[entry..entry + 64]
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        let path = format!("{storage}{}", String::from_utf16(&units).unwrap());
        pending.push((word(file, entry + 72), storage));
        if file[entry + 66] == 1 {
            pending.push((word(file, entry + 76), format!("{path}/")));
            continue;
        }
        let len = size(file, entry + 120);
        let start = match len {
            0 => 0,
            _ if len < MINI_CUTOFF => mini + size(file, entry + 116) * MINI_SECTOR,
            _ => SECTOR + size(file, entry + 116) * SECTOR,
        };
        if len > 0 || !matches!(path.as_str(), "PSMroots" | "JSitesList") {
            found.push((path, file[start..start + len].to_vec()));
        }
    }
    found.sort();
    found
}

pub(crate) fn written(streams: &[(String, Vec<u8>)]) -> Vec<u8> {
    document(
        &streams
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.clone()))
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn stream<'a>(streams: &'a [(String, Vec<u8>)], path: &str) -> &'a [u8] {
    &streams.iter().find(|(name, _)| name == path).unwrap().1
}

pub(crate) fn objects(streams: &[(String, Vec<u8>)]) -> Vec<Object> {
    let maps = [(0, SpaceMap::parse(stream(streams, MAP)).unwrap())];
    let cluster = Cluster::parse_many(stream(streams, CLUSTER), &maps).unwrap();
    cluster
        .objects()
        .map(|object| Object {
            id: object.id,
            form: object.form,
            flags: object.flags,
            body: object.bytes[8..].to_vec(),
        })
        .collect()
}

pub(crate) fn with_objects(
    streams: &[(String, Vec<u8>)],
    objects: &[Object],
) -> Vec<(String, Vec<u8>)> {
    let (cluster, map) = cluster_and_map(objects);
    streams
        .iter()
        .map(|(path, bytes)| {
            (
                path.clone(),
                match path.as_str() {
                    CLUSTER => cluster.clone(),
                    MAP => map.clone(),
                    _ => bytes.clone(),
                },
            )
        })
        .collect()
}

pub(crate) fn predecessor_streams(previous: [u32; 2], reverse: bool) -> Vec<(String, Vec<u8>)> {
    let mut objects = [(1, "JMProtrusionFunction"), (2, "JMCutoutFunction")]
        .into_iter()
        .zip(previous)
        .map(|((id, name), previous)| {
            let mut body = super::part_body(name);
            let end = body.len() + crate::layout::object_frame::LEN;
            body.resize(body.len() + 44, 0);
            super::put_words(
                &mut body,
                end + crate::layout::feature_predecessor::PREVIOUS,
                &[previous],
            );
            Object {
                id,
                form: 0,
                flags: 0,
                body,
            }
        })
        .collect::<Vec<_>>();
    if reverse {
        objects.reverse();
    }
    let (cluster, map) = cluster_and_map(&objects);
    vec![
        (CLUSTER.to_owned(), cluster),
        (MAP.to_owned(), map),
        (
            "PSMtypetable".to_owned(),
            super::type_table(&["PartObject"], &[]),
        ),
    ]
}
