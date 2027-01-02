// SPDX-License-Identifier: Apache-2.0
//! Hand-built object-model sections, segment tables, and external references.

use crate::layout::{
    legacy_ugii_segment_table, om_section_prefix, om_section_words, om_section_words_before_10,
    segment_table_end, segment_table_header, segment_table_row,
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
        self.with_header(10, om_section_words::LEN, om_section_words::ROW_TABLE_PLACE)
    }

    /// The section in a frame of the version 8.
    pub(crate) fn bytes_before_10(&self) -> Vec<u8> {
        use om_section_words_before_10 as words;
        self.with_header(8, words::LEN, words::ROW_TABLE_PLACE)
    }

    fn with_header(&self, version: u8, words_len: usize, row_table: usize) -> Vec<u8> {
        const MARKER: usize = om_section_prefix::MARKER;
        let mut section = om_section_prefix::SIGNATURE_VALUE.to_vec();
        section.extend([0; 4]);
        section.extend(om_section_prefix::MARKER_VALUE);
        section.extend([0, 0, 0, version, 0, 0, 0, 37, 0, 0, 0, 1, 2, 3, 4]);
        for text in ["platform", "file"] {
            section.extend(word(text.len()));
            section.extend(text.bytes());
        }
        let words = section.len();
        section.extend(vec![0; words_len]);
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
        set.push((words + row_table, word(rows)));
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

/// The payload of a legacy part, whose sections have no signature. The place of
/// the segment table and the width of its rows follow the legacy form.
pub(crate) fn legacy_payload(segments: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    const ROW: usize = 16;
    let mut payload = crate::om::payload_sections::LEGACY_UGII_PREFIX.to_vec();
    payload.resize(legacy_ugii_segment_table::VERSION, 0);
    payload.extend(legacy_ugii_segment_table::VERSION_VALUE.to_le_bytes());
    payload.extend(word(segments.len()));
    payload.extend([0; 4]);
    let mut offset = payload.len() + segments.len() * ROW + segment_table_end::LEN;
    let bodies = segments
        .iter()
        .map(|(_, _, bytes)| &bytes[om_section_prefix::SIGNATURE_VALUE.len()..])
        .collect::<Vec<_>>();
    for ((id, kind, _), body) in segments.iter().zip(&bodies) {
        payload.extend(id.to_le_bytes());
        payload.extend(kind.to_le_bytes());
        payload.extend(word(offset));
        payload.extend([0; 4]);
        offset += body.len();
    }
    payload.extend(segment_table_end::MAGIC_VALUE);
    payload.extend(bodies.concat());
    payload
}

/// An external reference stream with one record, whose entries name strings by
/// their places.
pub(crate) fn external_references(record_id: u32, entries: &[u32], strings: &[&str]) -> Vec<u8> {
    let entries = entries.iter().map(|name| (*name, 0)).collect::<Vec<_>>();
    external_reference_records(&[(record_id, &entries)], strings)
}

/// An external reference stream of records with an ID each. An entry names a
/// file and its directory by the places of the strings.
pub(crate) fn external_reference_records(
    records: &[(u32, &[(u32, u32)])],
    strings: &[&str],
) -> Vec<u8> {
    let bodies = records.iter().map(|(_, entries)| {
        let mut body = vec![1, 0, 0, 0];
        body.extend(u16::try_from(entries.len() + 1).unwrap().to_be_bytes());
        for (name, directory) in *entries {
            body.push(1);
            for slot in [*name, 0, *directory, 0] {
                body.extend(slot.to_le_bytes());
            }
            body.extend([1, 2, 0xe0, 0, 0, 0, 9, 2]);
        }
        body.push(1);
        body
    });
    let bodies = bodies.collect::<Vec<_>>();
    let mut stream = b"EXTREFSTREAM".to_vec();
    stream.extend([3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut offset = stream.len() + 8 * records.len() + 4;
    for ((id, _), body) in records.iter().zip(&bodies) {
        stream.extend(id.to_le_bytes());
        stream.extend(word(offset));
        offset += body.len();
    }
    stream.extend([0; 4]);
    stream.extend(bodies.concat());
    stream.push(1);
    stream.extend(word(strings.len()));
    for string in strings {
        stream.extend(u16::try_from(string.len()).unwrap().to_le_bytes());
        stream.extend(string.bytes());
    }
    stream
}
