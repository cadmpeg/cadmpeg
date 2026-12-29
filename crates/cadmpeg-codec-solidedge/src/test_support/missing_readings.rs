// SPDX-License-Identifier: Apache-2.0

use super::{
    cluster_and_map, cluster_table, document, feature_with_groups, navigator_body, part_body,
    part_body_with_profile, profile_group, slot_object, square, type_table, Object, ProfileFrame,
    Slot, EXTENT_CLASSES, EXTENT_SET,
};

pub(crate) const FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0; 3],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};
pub(crate) const TEXTS: [&str; 3] = ["source-document", "source-document:1", "receiving-part:1"];

pub(crate) fn external_record(point: [f64; 3], vertex_class: bool) -> Vec<u8> {
    let mut body = vec![0; 16];
    body.extend(if vertex_class {
        [0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a]
    } else {
        [0; 6]
    });
    body.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0, 0x36, 0x9b, 0x41, 2]);
    for value in point {
        body.extend(value.to_le_bytes());
    }
    body.extend([0; 8]);
    body
}

pub(crate) fn text_entries(texts: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for text in texts {
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(
            u32::try_from(text.encode_utf16().count())
                .unwrap()
                .to_le_bytes(),
        );
        for unit in text.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
    }
    bytes
}

pub(crate) fn external_extent_objects(
    body: Vec<u8>,
    class: &str,
    side: f64,
) -> (Vec<u8>, Vec<Object>, Vec<&str>) {
    let mut feature = part_body_with_profile("JMProtrusionFunction", 72, EXTENT_SET + 1);
    let end = feature.len() - 76;
    feature.resize(end + 220, 0);
    let mut objects = profile_group(EXTENT_SET, &FRAME, 1, 200, &square());
    for (after, id, slot) in [
        (100, 400_u32, Slot::Double(72.0)),
        (128, 401, Slot::Double(side)),
        (184, 402, Slot::ExternalKeyPoint(None)),
    ] {
        feature[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        objects.extend(slot_object(id, slot));
    }
    objects.push(Object {
        id: 1402,
        form: 19,
        flags: 0,
        body,
    });
    let mut classes = EXTENT_CLASSES.to_vec();
    classes[19] = class;
    (feature, objects, classes)
}

pub(crate) fn external_extent(body: Vec<u8>, class: &str, side: f64) -> Vec<u8> {
    let (feature, objects, classes) = external_extent_objects(body, class, side);
    feature_with_groups(feature, objects, &classes)
}

pub(crate) fn construction(state: u32, kept: Option<usize>) -> Vec<u8> {
    let mut body = vec![0; 4];
    body.extend(part_body("JMUnmappedConstruction"));
    body[4..8].copy_from_slice(&state.to_le_bytes());
    if let Some(kept) = kept {
        body.truncate(kept);
    }
    let mut objects: Vec<_> = (1..=3)
        .map(|id| Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        })
        .collect();
    objects.extend([
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body,
        },
        Object {
            id: 5000,
            form: 2,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10]),
        },
    ]);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        (
            "PSMtypetable",
            type_table(
                &[
                    "ReferencePlaneObject",
                    "CLSID_JMConstruction",
                    "FeatureNavigatorObject",
                ],
                &[],
            ),
        ),
    ])
}

pub(crate) fn construction_surface(state: u32) -> Vec<u8> {
    let mut body = vec![0; 4];
    body.extend(part_body_with_profile(
        "JMExtrudedSurfaceAssocFunc",
        72,
        EXTENT_SET + 1,
    ));
    body[4..8].copy_from_slice(&state.to_le_bytes());
    let end = body.len() - 76;
    body.resize(end + 160, 0);
    let mut objects = profile_group(EXTENT_SET, &FRAME, 1, 200, &square());
    for (after, id, value) in [(100, 400_u32, 13.0), (128, 401, 2.0), (156, 402, 0.03)] {
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        objects.extend(slot_object(id, Slot::Double(value)));
    }
    let mut classes = EXTENT_CLASSES.to_vec();
    classes[1] = "CLSID_JMConstruction";
    feature_with_groups(body, objects, &classes)
}
