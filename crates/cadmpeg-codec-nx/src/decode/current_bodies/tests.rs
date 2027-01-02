// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the body records of the model section.

use super::{
    exported_streams, material_streams, stated_colors, states_no_body, RecordSelection,
    StatedColors,
};
use crate::layout::segment_table_end as table_end;
use crate::layout::segment_table_header as table_header;
use crate::layout::segment_table_row as table_row;
use crate::test_support::test_om::{color_table, ColorNames};
use cadmpeg_ir::topology::Color;
use std::collections::{BTreeMap, BTreeSet};

const SOLID: u8 = 2;
const SHEET: u8 = 3;
const FACELESS: u8 = 4;
const EXPORTED: &[u8] = &[0x02];
const NOT_EXPORTED: &[u8] = &[0x81, 0x0f];

/// The token of color 210.
const COLOR_210: &[u8] = &[0x80, 0xd2];
const COLOR_OF_THE_BODY: &[u8] = &[0xc0, 0x7f, 0xff];

fn record(blank: u8, disposition: &[u8], name: &[u8], kind: u8) -> Vec<u8> {
    colored_record(COLOR_210, blank, disposition, name, kind)
}

fn colored_record(color: &[u8], blank: u8, disposition: &[u8], name: &[u8], kind: u8) -> Vec<u8> {
    let mut bytes = vec![0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04, blank];
    bytes.extend_from_slice(color);
    bytes.extend_from_slice(disposition);
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(&[0x01, 0x93, 0x8e, kind, 0x0d]);
    bytes
}

/// A wrapper that owns a stream.
fn owner() -> Vec<u8> {
    let mut bytes = 0xc000_0000_u32.to_le_bytes().to_vec();
    bytes.resize(33, 0);
    bytes
}

/// A wrapper whose body lies in the stream of segment `owner`.
fn guest(kind: u32, owner: u32) -> Vec<u8> {
    let mut bytes = 0x4000_0000_u32.to_le_bytes().to_vec();
    bytes.resize(37, 0);
    bytes[24..28].copy_from_slice(&kind.to_le_bytes());
    bytes[29..33].copy_from_slice(&owner.to_le_bytes());
    bytes
}

/// A payload with one model section and the given `(id, type, wrapper)` body
/// segments. Returns it with one stream for each wrapper that owns one.
fn part(records: &[Vec<u8>], images: &[(u32, u32, Vec<u8>)]) -> (Vec<u8>, Vec<(usize, usize)>) {
    let count = images.len() + 1;
    let mut offset = table_header::LEN + count * table_row::LEN + table_end::LEN;
    let mut index = Vec::new();
    for value in [2, u32::try_from(count).unwrap(), 9999] {
        index.extend_from_slice(&u32::to_le_bytes(value));
    }
    let mut blocks = Vec::new();
    let mut streams = Vec::new();
    let model = (1, 1, records.concat());
    for (id, kind, bytes) in std::iter::once(&model).chain(images) {
        index.extend_from_slice(&u32::to_le_bytes(*id));
        index.extend_from_slice(&u32::to_le_bytes(*kind));
        index.extend_from_slice(&u64::try_from(offset).unwrap().to_le_bytes());
        index.extend_from_slice(&[0; 4]);
        if bytes.starts_with(&0xc000_0000_u32.to_le_bytes()) {
            streams.push((streams.len(), offset + bytes.len()));
        }
        blocks.extend_from_slice(bytes);
        blocks.extend_from_slice(b"stream");
        offset += bytes.len() + 6;
    }
    index.extend_from_slice(&table_end::MAGIC_VALUE);
    index.extend(blocks);
    (index, streams)
}

fn selection(records: &[Vec<u8>], images: &[(u32, u32, Vec<u8>)]) -> Option<RecordSelection> {
    let (payload, streams) = part(records, images);
    exported_streams(&payload, &streams)
}

fn select(records: &[Vec<u8>], images: &[(u32, u32, Vec<u8>)]) -> Option<Vec<usize>> {
    selection(records, images).map(|selection| selection.streams.into_iter().collect())
}

fn three_images() -> [(u32, u32, Vec<u8>); 3] {
    [(11, 16, owner()), (13, 14, owner()), (300, 10, owner())]
}

#[test]
fn a_body_is_current_when_a_record_names_its_segment() {
    // The name is the segment identity plus one.
    let records = [
        record(0, EXPORTED, &[12], SOLID),
        record(0, EXPORTED, &[0x81, 0x2c], SHEET),
    ];
    assert_eq!(select(&records, &three_images()), Some(vec![0, 2]));
}

#[test]
fn a_part_has_no_body_when_neither_a_segment_nor_a_record_states_one() {
    let body = record(0, EXPORTED, &[12], SOLID);
    let other_state = [&[0x47, 0x01, 0x07][..], &body[3..]].concat();
    for (records, images, empty) in [
        (vec![], vec![], true),
        // A record with another state byte is no body record.
        (vec![other_state], vec![(2, 5, Vec::new())], true),
        (vec![], vec![(11, 16, owner())], false),
        (vec![body], vec![], false),
    ] {
        let (payload, _) = part(&records, &images);
        assert_eq!(states_no_body(&payload), empty);
    }
    assert!(!states_no_body(b"no segment index"));
}

#[test]
fn a_name_is_read_on_both_sides_of_the_longest_compact_token() {
    let images = [
        (4095, 16, owner()),
        (4096, 16, owner()),
        (4097, 16, owner()),
        (4098, 16, owner()),
    ];
    let records = [
        record(0, EXPORTED, &[0x8f, 0xff], SOLID),
        record(0, EXPORTED, &[0xa0, 0x10, 0x00], SOLID),
        record(0, EXPORTED, &[0xa0, 0x10, 0x02], SOLID),
    ];
    assert_eq!(select(&records, &images), Some(vec![0, 1, 3]));
}

#[test]
fn a_named_body_that_the_part_does_not_export_is_left_out() {
    for left_out in [
        record(0, NOT_EXPORTED, &[14], SHEET),
        record(4, EXPORTED, &[14], SHEET),
        record(0, EXPORTED, &[14], FACELESS),
    ] {
        let records = [record(0, EXPORTED, &[12], SOLID), left_out];
        assert_eq!(select(&records, &three_images()), Some(vec![0]));
    }
}

#[test]
fn a_selection_counts_the_states_that_it_assumes() {
    let images = [(11, 16, owner()), (13, 14, owner())];
    let solid = record(0, EXPORTED, &[12], SOLID);
    for (second, streams, assumed_records) in [
        (record(0, NOT_EXPORTED, &[14], SHEET), vec![0], 0),
        (record(0, EXPORTED, &[14], SHEET), vec![0, 1], 0),
        (record(4, EXPORTED, &[14], SHEET), vec![0], 1),
        (record(0, EXPORTED, &[14], FACELESS), vec![0], 1),
        (record(0, &[0x03], &[14], SHEET), vec![0, 1], 1),
    ] {
        assert_eq!(
            selection(&[solid.clone(), second], &images),
            Some(RecordSelection {
                streams: streams.into_iter().collect(),
                assumed_records,
                unnamed_images: 0,
            })
        );
    }
    assert_eq!(
        selection(&[solid], &images),
        Some(RecordSelection {
            streams: BTreeSet::from([0]),
            assumed_records: 0,
            unnamed_images: 1,
        })
    );
}

#[test]
fn a_disposition_has_a_reading_only_in_its_own_token_form() {
    let good = record(0, EXPORTED, &[12], SOLID);
    for disposition in [
        // The value of the direct token `02`.
        &[0x80, 0x01][..],
        &[0x90, 0x00, 0x01],
        &[0xa0, 0x00, 0x01],
        // The value of the compact token `81 0f`.
        &[0x90, 0x01, 0x0f],
        &[0xa0, 0x01, 0x0f],
    ] {
        let wide = record(0, disposition, &[14], SHEET);
        assert_eq!(select(&[good.clone(), wide], &three_images()), None);
    }
}

#[test]
fn a_record_outside_the_known_states_selects_nothing() {
    let good = record(0, EXPORTED, &[12], SOLID);
    for bad in [
        record(1, EXPORTED, &[14], SOLID),
        record(0, &[0x81, 0x10], &[14], SOLID),
        record(0, EXPORTED, &[14], 0x12),
        // A field that is not a registry token with a value.
        record(0, &[0xb0, 0x10], &[14], SOLID),
        record(0, EXPORTED, &[0xff], SOLID),
        // No such segment, the model section itself, and a repeated name.
        record(0, EXPORTED, &[99], SOLID),
        record(0, EXPORTED, &[2], SOLID),
        good.clone(),
    ] {
        assert_eq!(select(&[good.clone(), bad], &three_images()), None);
    }
    assert_eq!(select(&[], &three_images()), None);
    let hidden = record(4, EXPORTED, &[12], SOLID);
    assert_eq!(select(&[hidden], &three_images()), None);
}

#[test]
fn a_record_of_another_class_with_the_same_prefix_is_passed_over() {
    let mut other = record(0, EXPORTED, &[14], SOLID);
    let class = other.len() - 3;
    other[class] = 0x8f;
    let records = [other, record(0, EXPORTED, &[12], SOLID)];
    assert_eq!(select(&records, &three_images()), Some(vec![0]));
}

#[test]
fn an_index_that_does_not_validate_selects_nothing() {
    let records = [record(0, EXPORTED, &[12], SOLID)];
    let (payload, streams) = part(&records, &three_images());
    assert!(exported_streams(&payload, &streams).is_some());
    let mut version = payload.clone();
    version[0] = 3;
    assert_eq!(exported_streams(&version, &streams), None);
    let mut count = payload.clone();
    count[4] += 1;
    assert_eq!(exported_streams(&count, &streams), None);
    // An exported body without a stream is not a complete selection.
    assert_eq!(exported_streams(&payload, &streams[1..]), None);
    // A cut payload states nothing or the same streams, and never fails.
    for len in 0..payload.len() {
        let cut = exported_streams(&payload[..len], &streams);
        assert!(cut.is_none_or(|cut| cut.streams == BTreeSet::from([0])));
    }
}

#[test]
fn a_shared_stream_is_exported_whole_or_states_no_selection() {
    let images = [
        (21, 10, guest(1, 22)),
        (22, 10, owner()),
        (30, 16, owner()),
        (31, 13, guest(2, 30)),
    ];
    let plain_guest = record(0, EXPORTED, &[22], SOLID);
    let plain_owner = record(0, EXPORTED, &[23], SOLID);
    let partition = record(0, EXPORTED, &[31], SOLID);
    let copy = record(0, NOT_EXPORTED, &[32], SHEET);
    assert_eq!(
        select(&[plain_guest.clone(), plain_owner.clone()], &images),
        Some(vec![0])
    );
    assert_eq!(select(std::slice::from_ref(&plain_guest), &images), None);
    assert_eq!(select(&[partition, copy], &images), None);
    // A wrapper that shares a stream in an unknown way.
    let unknown = [(21, 10, guest(3, 22)), (22, 10, owner())];
    assert_eq!(select(&[plain_guest, plain_owner], &unknown), None);
}

fn face_record(color: &[u8], body_name: &[u8], face_name: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x47, 0x03, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00];
    bytes.extend_from_slice(color);
    bytes.extend_from_slice(EXPORTED);
    bytes.extend_from_slice(body_name);
    bytes.extend_from_slice(face_name);
    bytes.extend_from_slice(&[0x93, 0x8c, 0x16]);
    bytes
}

/// The stated colors of a part whose model section also holds a palette.
fn colors(records: &[Vec<u8>], images: &[(u32, u32, Vec<u8>)]) -> StatedColors {
    let mut section = records.to_vec();
    section.push(color_table(&[0x80, 0xc8], ColorNames::Entries));
    let (payload, streams) = part(&section, images);
    stated_colors(&payload, &streams)
}

fn color(rgb: [f64; 3]) -> Color {
    Color::new(rgb[0], rgb[1], rgb[2], 1.0).expect("a color")
}

/// The color of index 2 in the test palette, and of each other index.
fn palette_colors() -> [Color; 2] {
    [[0.5, 0.25, 0.0], [1.0; 3]].map(color)
}

#[test]
fn a_record_holds_the_color_index_plus_one() {
    let [second, other] = palette_colors();
    let records = [
        colored_record(&[0x03], 0, EXPORTED, &[12], SOLID),
        colored_record(&[0x80, 0x81], 0, EXPORTED, &[14], SHEET),
        face_record(COLOR_OF_THE_BODY, &[12], &[0x07]),
        face_record(&[0x02], &[12], &[0x08]),
        face_record(&[0x80, 0x02], &[14], &[0xa0, 0x1a, 0xd5]),
        // No segment has this identity.
        face_record(COLOR_210, &[99], &[0x07]),
    ];
    assert_eq!(
        colors(&records, &three_images()),
        StatedColors {
            bodies: BTreeMap::from([(0, second), (1, other)]),
            faces: BTreeMap::from([
                ((0, 6), None),
                ((0, 7), Some(other)),
                ((1, 0x1ad5), Some(second)),
            ]),
            unresolved: 0,
        }
    );
}

#[test]
fn a_color_that_is_not_decoded_is_counted() {
    let [second, other] = palette_colors();
    let body = colored_record(&[0x03], 0, EXPORTED, &[12], SOLID);
    let face = face_record(&[0x02], &[12], &[0x07]);
    // The background, an index beyond the palette, a token of another form,
    // and a second record of the face with another color.
    for unresolved in [
        face_record(&[0x01], &[12], &[0x08]),
        face_record(&[0x80, 0xd9], &[12], &[0x08]),
        face_record(&[0xc0, 0x00, 0x00], &[12], &[0x08]),
        face_record(&[0x03], &[12], &[0x07]),
    ] {
        assert_eq!(
            colors(&[body.clone(), face.clone(), unresolved], &three_images()),
            StatedColors {
                bodies: BTreeMap::from([(0, second)]),
                faces: BTreeMap::from([((0, 6), Some(other))]),
                unresolved: 1,
            }
        );
    }
}

#[test]
fn a_shared_stream_states_one_body_color_or_the_color_of_each_face() {
    let [second, other] = palette_colors();
    let images = [
        (11, 16, owner()),
        (13, 16, guest(2, 11)),
        (15, 16, guest(2, 11)),
    ];
    for (guest_color, bodies, first, last) in [
        (COLOR_210, BTreeMap::from([(0, other)]), None, None),
        (&[0x03], BTreeMap::new(), Some(other), Some(second)),
    ] {
        let records = [
            record(0, EXPORTED, &[12], SOLID),
            colored_record(guest_color, 0, EXPORTED, &[14], SOLID),
            // A body that the part does not export has no part in it.
            colored_record(&[0x03], 4, EXPORTED, &[16], SOLID),
            face_record(&[0x03], &[14], &[0x07]),
            face_record(COLOR_OF_THE_BODY, &[12], &[0x08]),
            face_record(COLOR_OF_THE_BODY, &[14], &[0x09]),
            face_record(&[0x03], &[16], &[0x0a]),
        ];
        assert_eq!(
            colors(&records, &images),
            StatedColors {
                bodies,
                faces: BTreeMap::from([((0, 6), Some(second)), ((0, 7), first), ((0, 8), last)]),
                unresolved: 0,
            }
        );
    }
}

#[test]
fn records_without_one_palette_or_one_body_set_are_counted() {
    let palette = || color_table(&[0x80, 0xc8], ColorNames::Entries);
    let body = || record(0, EXPORTED, &[12], SOLID);
    let faces = [
        face_record(&[0x03], &[12], &[0x07]),
        face_record(COLOR_OF_THE_BODY, &[12], &[0x08]),
    ];
    for (head, unresolved) in [
        (vec![body()], 3),
        (vec![body(), palette(), palette()], 3),
        // Two records name one segment.
        (vec![body(), body(), palette()], 4),
    ] {
        let (payload, streams) = part(&[head, faces.to_vec()].concat(), &three_images());
        assert_eq!(
            stated_colors(&payload, &streams),
            StatedColors {
                unresolved,
                ..StatedColors::default()
            }
        );
    }
}

#[test]
fn records_outside_one_model_section_are_counted() {
    let records = [
        record(0, EXPORTED, &[12], SOLID),
        face_record(COLOR_210, &[12], &[0x07]),
    ];
    let counted = StatedColors {
        unresolved: 2,
        ..StatedColors::default()
    };
    // A second model section.
    let mut images = three_images().to_vec();
    images.push((400, 1, vec![0; 8]));
    assert_eq!(colors(&records, &images), counted);
    // A segment index of another version.
    let (mut payload, streams) = part(&records, &three_images());
    payload[table_header::VERSION] = 1;
    assert_eq!(stated_colors(&payload, &streams), counted);
}

#[test]
fn a_reversed_name_roster_colors_bodies_and_faces() {
    let [second, other] = palette_colors();
    let records = [
        colored_record(&[0x03], 0, EXPORTED, &[12], SOLID),
        face_record(&[0x02], &[12], &[0x07]),
        face_record(COLOR_OF_THE_BODY, &[12], &[0x08]),
    ];
    let mut section = records.to_vec();
    section.push(color_table(&[0x80, 0xc8], ColorNames::ReversedRoster));
    let (payload, streams) = part(&section, &three_images());
    assert_eq!(
        stated_colors(&payload, &streams),
        StatedColors {
            bodies: BTreeMap::from([(0, second)]),
            faces: BTreeMap::from([((0, 6), Some(other)), ((0, 7), None)]),
            unresolved: 0,
        }
    );
}

#[test]
fn a_stream_has_the_material_of_all_its_bodies() {
    let name = |id: u8| record(0, EXPORTED, &[id + 1], SOLID);
    let hidden = record(0, NOT_EXPORTED, &[31], SOLID);
    let records = [name(11), name(13), name(20), name(21), hidden.clone()];
    let images = [
        (11, 16, owner()),
        (13, 14, owner()),
        // Two bodies share the stream of the first of them.
        (20, 16, owner()),
        (21, 16, guest(2, 20)),
        (30, 16, owner()),
    ];
    let (payload, streams) = part(&records, &images);
    let read = |materials: &[&[&[u8]]]| {
        let objects = materials.concat();
        let mut places = 0..objects.len();
        let materials = materials
            .iter()
            .map(|bodies| places.by_ref().take(bodies.len()).collect())
            .collect::<Vec<_>>();
        let object = |place: usize| objects.get(place).copied();
        let found = material_streams(&payload, &streams, &materials, object);
        (
            found
                .by_stream
                .into_iter()
                .map(|(stream, found)| (stream, found.material, found.bodies))
                .collect::<Vec<_>>(),
            found.unresolved,
        )
    };
    let [first, second, owner, guest] = [0, 1, 2, 3].map(|at| records[at].as_slice());
    assert_eq!(
        read(&[&[first], &[second]]),
        (vec![(0, 0, 1), (1, 1, 1)], 0)
    );
    assert_eq!(read(&[&[owner, guest]]), (vec![(2, 0, 2)], 0));
    // One body of a shared stream, bodies of two materials, and one body with
    // two materials.
    assert_eq!(read(&[&[owner]]), (vec![], 1));
    assert_eq!(read(&[&[owner], &[guest]]), (vec![], 2));
    assert_eq!(read(&[&[first], &[first]]), (vec![], 1));
    // An object without a body record, and a record that names no image.
    assert_eq!(read(&[&[b"object"]]), (vec![], 1));
    assert_eq!(read(&[&[&name(40)]]), (vec![], 1));
    // A body that the part does not export.
    assert_eq!(read(&[&[&hidden, first]]), (vec![(0, 0, 1)], 1));
    // A body that the part does not have now.
    let absent = [&[0x47, 0x01, 0x07][..], &first[3..]].concat();
    assert_eq!(read(&[&[&absent, second]]), (vec![(1, 0, 1)], 0));
    assert_eq!(read(&[]), (vec![], 0));
}
