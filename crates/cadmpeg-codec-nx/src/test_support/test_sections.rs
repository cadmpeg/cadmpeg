// SPDX-License-Identifier: Apache-2.0
//! Hand-built object-model sections, segment tables, and external references.

use crate::layout::{
    om_section_prefix, segment_table_end, segment_table_header, segment_table_row,
};

fn word(value: usize) -> [u8; 4] {
    u32::try_from(value).unwrap().to_le_bytes()
}

/// A section. Its last objects can be without an object ID.
pub(crate) struct SectionFixture<'a> {
    pub(crate) classes: &'a [&'a str],
    pub(crate) objects: &'a [Vec<u8>],
    /// The section and the object ID of each link row.
    pub(crate) rows: &'a [(u8, u8)],
    /// Bytes that the second class holds, in front of the object at a place.
    pub(crate) class_data: Option<(usize, Vec<u8>)>,
    /// The number of objects without an object ID.
    pub(crate) without_id: usize,
}

impl SectionFixture<'_> {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        const MARKER: usize = om_section_prefix::MARKER;
        let mut section = om_section_prefix::SIGNATURE_VALUE.to_vec();
        section.extend([0; 4]);
        section.extend(om_section_prefix::MARKER_VALUE);
        section.extend([0, 0, 0, 10, 0, 0, 0, 37, 0, 0, 0, 1, 2, 3, 4]);
        for text in ["platform", "file"] {
            section.extend(word(text.len()));
            section.extend(text.bytes());
        }
        let words = section.len();
        section.extend([0; 36]);
        for class in self.classes {
            section.push(u8::try_from(class.len() + 1).unwrap());
            section.extend(class.bytes());
            section.push(0x10);
        }
        let places = section.len();
        let count = self.objects.len();
        section.extend(vec![0; 4 * (self.classes.len() + count)]);
        let ids = count - self.without_id;
        section.extend(word(ids));
        for id in 0..ids {
            section.extend(word(100 + id));
        }
        let place = |section: &[u8], slot: usize| (places + 4 * slot, word(section.len() - MARKER));
        let mut set = vec![place(&section, 0)];
        section.extend([0x01, 0x01]);
        for (index, object) in self.objects.iter().enumerate() {
            if let Some((_, data)) = self.class_data.as_ref().filter(|(at, _)| *at == index) {
                set.push(place(&section, 1));
                section.extend(data);
            }
            set.push(place(&section, self.classes.len() + index));
            section.extend(object);
        }
        let rows = section.len() - MARKER;
        for &(linked, object_id) in self.rows {
            section.extend([0x05, linked, object_id + 1, 0x01, 0x02, 0x4e]);
        }
        set.push((words, word(count)));
        set.push((words + 12, word(self.classes.len())));
        set.push((words + 16, word(self.rows.len())));
        set.push((words + 32, word(rows)));
        for (at, value) in set {
            section[at..at + 4].copy_from_slice(&value);
        }
        section.extend([0x11; 12]);
        let size = u32::try_from(section.len() - MARKER).unwrap();
        section[8..12].copy_from_slice(&size.to_be_bytes());
        section.extend(segment_table_end::MAGIC_VALUE);
        section
    }
}

/// A part payload of segments with an ID and a type each.
pub(crate) fn segmented_payload(segments: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let table = segment_table_header::LEN
        + segments.len() * segment_table_row::LEN
        + segment_table_end::LEN;
    let mut payload = segment_table_header::VERSION_VALUE.to_le_bytes().to_vec();
    payload.extend(word(segments.len()));
    payload.extend([0; 4]);
    let mut offset = table;
    for (id, kind, bytes) in segments {
        payload.extend(id.to_le_bytes());
        payload.extend(kind.to_le_bytes());
        payload.extend(u64::try_from(offset).unwrap().to_le_bytes());
        payload.extend([0; 4]);
        offset += bytes.len();
    }
    payload.extend(segment_table_end::MAGIC_VALUE);
    payload.extend(segments.iter().flat_map(|(_, _, bytes)| bytes));
    payload
}

/// An external reference stream with one record, whose entries name strings by
/// their places.
pub(crate) fn external_references(record_id: u32, entries: &[u32], strings: &[&str]) -> Vec<u8> {
    const RECORD: u32 = 37;
    let mut stream = b"EXTREFSTREAM".to_vec();
    stream.extend([3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for value in [record_id, RECORD, 0] {
        stream.extend(value.to_le_bytes());
    }
    stream.extend([1, 0, 0, 0]);
    stream.extend(u16::try_from(entries.len() + 1).unwrap().to_be_bytes());
    for name in entries {
        stream.push(1);
        for slot in [*name, 0, 0, 0] {
            stream.extend(slot.to_le_bytes());
        }
        stream.extend([1, 2, 0xe0, 0, 0, 0, 9, 2]);
    }
    stream.push(1);
    stream.push(1);
    stream.extend(word(strings.len()));
    for string in strings {
        stream.extend(u16::try_from(string.len()).unwrap().to_le_bytes());
        stream.extend(string.bytes());
    }
    stream
}
