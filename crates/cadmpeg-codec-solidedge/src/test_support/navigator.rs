// SPDX-License-Identifier: Apache-2.0

/// The navigator GUID in stored byte order.
const NAVIGATOR_GUID: [u8; 16] = [
    0x50, 0x6D, 0xF6, 0x44, 0xD1, 0x4D, 0xCE, 0x11, 0xBF, 0x4E, 0x08, 0x00, 0x36, 0x01, 0xC7, 0x2A,
];

/// The bytes after the frame of a navigator object that lists the three base
/// planes `planes` and then `features`.
pub(crate) fn navigator_body(planes: [u32; 3], features: &[u32]) -> Vec<u8> {
    navigator_body_last(planes, features, features.last().copied().unwrap_or(0))
}

/// As [`navigator_body`], with the last-feature identifier `last`.
pub(crate) fn navigator_body_last(planes: [u32; 3], features: &[u32], last: u32) -> Vec<u8> {
    let mut body = 0_u32.to_le_bytes().to_vec();
    body.extend_from_slice(&NAVIGATOR_GUID);
    let word = |body: &mut Vec<u8>, value: u32| body.extend_from_slice(&value.to_le_bytes());
    word(&mut body, 2);
    word(&mut body, 100);
    word(&mut body, 101);
    word(&mut body, 1);
    word(&mut body, 102);
    body.extend_from_slice(&[0; 147]);
    word(&mut body, 31);
    body.extend_from_slice(b"JMFeatureNavigatorPartModified\0");
    body.extend_from_slice(&[0; 68]);
    for value in [0, 0, 1, 1] {
        word(&mut body, value);
    }
    word(&mut body, 7);
    word(&mut body, last);
    word(
        &mut body,
        u32::try_from(planes.len() + features.len()).unwrap(),
    );
    for id in planes.iter().chain(features) {
        word(&mut body, 0);
        word(&mut body, *id);
    }
    word(&mut body, 0);
    body
}

/// A counted navigator section: its kind word, its last feature and its pairs
/// of a link word and an object identifier.
#[derive(Clone, Copy)]
pub(crate) struct NavigatorSection<'a> {
    pub(crate) kind: u32,
    pub(crate) last: u32,
    pub(crate) entries: &'a [(u32, u32)],
}

/// The bytes after the frame of a navigator with a solver record and
/// `sections`. Each section names object 7 as its owner.
pub(crate) fn navigator_body_sections(sections: &[NavigatorSection<'_>]) -> Vec<u8> {
    let word = |body: &mut Vec<u8>, value: u32| body.extend_from_slice(&value.to_le_bytes());
    let count = |length: usize| u32::try_from(length).unwrap();
    let mut body = 0_u32.to_le_bytes().to_vec();
    body.extend_from_slice(&NAVIGATOR_GUID);
    for value in [1, 100, 0] {
        word(&mut body, value);
    }
    body.extend_from_slice(&[0; 147]);
    word(&mut body, 31);
    body.extend_from_slice(b"JMFeatureNavigatorPartModified\0");
    body.extend_from_slice(&[0; 115]);
    word(&mut body, 20);
    body.extend_from_slice(b"SEPartSolveFunction\0");
    body.extend_from_slice(&[0; 68]);
    for value in [0, 0, count(sections.len())] {
        word(&mut body, value);
    }
    for section in sections {
        for value in [section.kind, 7, section.last, count(section.entries.len())] {
            word(&mut body, value);
        }
        for (link, id) in section.entries {
            word(&mut body, *link);
            word(&mut body, *id);
        }
    }
    word(&mut body, 0);
    body
}

/// The bytes after the frame of a `CLSID_JMPart` object with function name
/// `function`.
pub(crate) fn part_body(function: &str) -> Vec<u8> {
    part_body_state(function, 0)
}

/// As [`part_body`], with the state word `state` at object offset 8.
pub(crate) fn part_body_state(function: &str, state: u32) -> Vec<u8> {
    // The frame is 8 bytes; the counted block starts at object offset 132.
    let mut body = vec![0_u8; 132 - 8];
    body[..4].copy_from_slice(&state.to_le_bytes());
    body.extend_from_slice(&6_u32.to_le_bytes());
    body.extend_from_slice(&[0xee; 6]);
    body.extend_from_slice(&u32::try_from(function.len() + 1).unwrap().to_le_bytes());
    body.extend_from_slice(function.as_bytes());
    body.push(0);
    body
}

/// The bytes after the frame of a `CLSID_JMFeatureGroup` object that lists
/// `members`, each pair led by `marker`.
pub(super) fn folder_body(members: &[u32], marker: u32) -> Vec<u8> {
    let mut body = u32::try_from(members.len()).unwrap().to_le_bytes().to_vec();
    for member in members {
        body.extend_from_slice(&marker.to_le_bytes());
        body.extend_from_slice(&member.to_le_bytes());
    }
    body
}

/// A `PartsLiteData` stream of `names`, each a name record of the object
/// identifier and its name (§4.3). The records follow a leading word and an
/// unrelated record, as the stream stores other data around them.
pub(crate) fn names_stream(names: &[(u32, &str)]) -> Vec<u8> {
    let mut bytes = vec![7, 0, 0, 0, 0xAA, 0xBB, 0xCC];
    for (id, name) in names {
        let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&[0x1A, 0, 0, 0, 0, 0, 0, 0]);
    }
    bytes
}
