// SPDX-License-Identifier: Apache-2.0

use crate::feature::rows::rows;
use crate::feature::rows::FeatureLoopHistoryBoundary;
use crate::feature::rows::FeatureRow;
use crate::feature::rows::ReplayExtentSource;
use std::collections::BTreeSet;

mod field_decoding;

fn geometry_tables(rows: &[FeatureRow]) -> Vec<super::FeatureGeometryTable> {
    super::geometry_tables(rows).expect("geometry tables are admitted")
}

fn loop_history_entries(
    rows: &[FeatureRow],
    tables: &[super::FeatureGeometryTable],
) -> Vec<super::FeatureLoopHistoryEntry> {
    super::loop_history_entries(rows, tables).expect("loop history entries are admitted")
}

fn loop_history_roster(
    body: &[u8],
    cursor: usize,
    count: usize,
) -> Option<Vec<super::ParsedLoopHistoryEntry>> {
    { super::loop_history_roster(body, cursor, count).transpose() }
        .expect("loop history roster is admitted")
}

#[test]
fn a_row_ends_at_the_row_head_of_an_unlisted_feature() {
    let after_first = |next: &[u8]| {
        let mut payload = vec![7, 0x90, 0x01, 0xe3, 0xf6, 0x83, 0x95, 0xe1, 0xaa, 0xe3];
        payload.extend_from_slice(next);
        payload
    };
    let listed = BTreeSet::from([7, 9]);

    // Sketch feature 8 is not listed. Cut 9 is.
    let payload = after_first(&[
        8, 0x88, 0x01, 0x00, 0xe6, 0xe3, 0xf6, 0x83, 0xb5, 0xe1, 0xbb, 0xe3, 9, 0x90, 0x01, 0xe3,
        0xf6, 0x83, 0x94, 0xe1, 0xcc,
    ]);
    let decoded = rows(&payload, &listed, 0);
    let ids: Vec<_> = decoded.iter().map(|row| row.feature_id).collect();
    assert_eq!(ids, [7, 9]);
    assert_eq!(*decoded[0].body, payload[1..10]);
    assert_eq!(*decoded[1].body, payload[23..]);
    let unlisted = super::unlisted_rows(&payload, &listed, 0);
    let [sketch] = unlisted.as_slice() else {
        panic!("one unlisted row: {unlisted:?}");
    };
    assert_eq!((sketch.feature_id, sketch.offset), (8, 10));
    assert_eq!(*sketch.body, payload[11..22]);

    // Feature 17000 has an identifier of three bytes.
    let payload = after_first(&[
        0xc0, 0x42, 0x68, 0x90, 0x01, 0xe3, 0xf6, 0x83, 0x94, 0xe1, 0xcc,
    ]);
    assert_eq!(*rows(&payload, &listed, 0)[0].body, payload[1..10]);
    let unlisted = super::unlisted_rows(&payload, &listed, 0);
    assert_eq!(unlisted.len(), 1);
    assert_eq!(unlisted[0].feature_id, 17_000);
    assert_eq!(*unlisted[0].body, payload[13..]);

    // Fifteen attribute bytes are the most that a head can have.
    let long_head = |attributes: usize| {
        let mut next = vec![8, 0x90, 0x01];
        next.resize(1 + attributes, 0x00);
        next.extend_from_slice(&[0xe3, 0xf6, 0x83, 0x95, 0xe1, 0xcc]);
        after_first(&next)
    };
    let unlisted = super::unlisted_rows(&long_head(15), &listed, 0);
    assert_eq!(unlisted.len(), 1);
    assert_eq!(
        unlisted[0].root_schema_class,
        Some(crate::feature::schema::SchemaClass::Protrusion)
    );
    assert!(super::unlisted_rows(&long_head(16), &listed, 0).is_empty());

    for no_head in [
        // Feature 0, a class that no row uses, another close before the schema
        // marker, one attribute byte, and no end of the class.
        &[0, 0x90, 0x01, 0xe3, 0xf6, 0x83, 0x94, 0xe1, 0xcc][..],
        &[8, 0x90, 0x01, 0xe3, 0xf6, 0x83, 0x8e, 0xe1, 0xcc],
        &[
            8, 0x90, 0x01, 0xe3, 0x05, 0xe3, 0xf6, 0x83, 0x94, 0xe1, 0xcc,
        ],
        &[8, 0x01, 0xe3, 0xf6, 0x83, 0x94, 0xe1, 0xcc],
        &[8, 0x90, 0x01, 0xe3, 0xf6, 0x83, 0x94, 0xcc],
    ] {
        let payload = after_first(no_head);
        let decoded = rows(&payload, &listed, 0);
        assert_eq!(decoded.len(), 1);
        assert_eq!(*decoded[0].body, payload[1..], "{no_head:02x?}");
    }
}

#[test]
fn the_class_of_a_listed_row_can_end_after_the_attribute_window() {
    let head = [
        0xe3, 7, 0x90, 0x01, 0x80, 0x80, 0x98, 0x00, 0xeb, 0x10, 0x00, 0x00, 0x00, 0x00, 0xe3,
        0xf6, 0x83, 0x95, 0xe1, 0x01,
    ];
    let listed = BTreeSet::from([7]);
    let decoded = rows(&head, &listed, 0);
    let [row] = decoded.as_slice() else {
        panic!("one row: {decoded:?}");
    };
    assert_eq!(row.feature_id, 7);
    assert_eq!(
        row.root_schema_class,
        Some(crate::feature::schema::SchemaClass::Protrusion)
    );

    // Another compound close stands before the schema marker.
    let mut closed = head;
    closed[7] = 0xe3;
    assert!(rows(&closed, &listed, 0).is_empty());
}

#[test]
fn rows_retain_distinct_root_schema_classes_for_one_feature_id() {
    let payload = [
        7, 0xeb, 0x04, 0, 0, 0xe3, 0xf6, 0x83, 0x95, 0xe1, 0xaa, 0xe3, 7, 0x90, 0x01, 0xe3, 0xf6,
        0x83, 0x91, 0xe1, 0xbb,
    ];
    let feature_ids = BTreeSet::from([7]);

    let decoded = rows(&payload, &feature_ids, 0);

    assert_eq!(decoded.len(), 2);
    assert_eq!(
        decoded
            .iter()
            .map(|row| (
                [row.body[0], row.body[1]],
                row.root_schema_class
                    .map(crate::feature::schema::SchemaClass::code)
            ))
            .collect::<Vec<_>>(),
        [([0xeb, 0x04], Some(917)), ([0x90, 0x01], Some(913))]
    );
}

#[test]
fn rows_suppress_repeated_same_class_candidates() {
    let payload = [
        7, 0xeb, 0x04, 0, 0, 0xe3, 0xf6, 0x83, 0x95, 0xe1, 0xaa, 0xe3, 7, 0x90, 0x01, 0xe3, 0xf6,
        0x83, 0x95, 0xe1, 0xbb,
    ];
    let feature_ids = BTreeSet::from([7]);

    let decoded = rows(&payload, &feature_ids, 0);

    assert_eq!(decoded.len(), 1);
    assert_eq!(
        decoded[0]
            .root_schema_class
            .map(crate::feature::schema::SchemaClass::code),
        Some(917)
    );
}

#[test]
fn subtype_759_first_operand_names_one_earlier_type_700_loop() {
    let row = |ordinal: u32, loop_id: u32, fields: [Option<u32>; 5]| {
        let mut entry = crate::feature::rows::dummy_loop_history_entry();
        entry.ordinal = ordinal;
        entry.loop_id = loop_id;
        entry.offset = 100 + 10 * usize::try_from(ordinal).unwrap();
        entry.logical_fields = fields;
        entry
    };
    let source = row(0, 80, [Some(752), None, Some(0), Some(0), Some(700)]);
    let derived = row(1, 81, [Some(759), Some(80), Some(1), None, Some(701)]);
    let entries = [source.clone(), derived.clone()];

    assert_eq!(
        crate::feature::rows::loop_history_prior_loop(&derived, &entries),
        Some(80)
    );
    assert_eq!(
        crate::feature::rows::loop_history_prior_loop(&source, &entries),
        None
    );
    let mut wrong_type = source.clone();
    wrong_type.logical_fields[4] = Some(701);
    assert_eq!(
        crate::feature::rows::loop_history_prior_loop(&derived, &[wrong_type, derived.clone()]),
        None
    );
    let mut other_feature = source.clone();
    other_feature.feature_id = 8;
    assert_eq!(
        crate::feature::rows::loop_history_prior_loop(&derived, &[other_feature, derived.clone()]),
        None
    );
    let later = row(2, 80, [Some(752), None, Some(0), Some(0), Some(700)]);
    assert_eq!(
        crate::feature::rows::loop_history_prior_loop(&derived, &[derived.clone(), later]),
        None
    );
    assert_eq!(
        crate::feature::rows::loop_history_prior_loop(
            &derived,
            &[source.clone(), source, derived.clone()]
        ),
        None
    );
}

const FINAL_RECORD_LEN: usize = 10;
const TABLE_SEPARATOR_LEN: usize = 3;
const NEXT_TABLE_TAIL: &[u8] = b"\xf8\x01\xf7\x3b\xfb\xe2\xf7\x3c\x2a\xf6\xe3";
const ROSTER_CLASS: u8 = 0x55;
const SEPARATOR_CLASS: u8 = 0x3b;

fn roster_reference(value: u16) -> [u8; 2] {
    [
        0x80 | u8::try_from(value >> 8).expect("two-byte id"),
        u8::try_from(value & 0xff).expect("low byte"),
    ]
}

fn table_separated_roster() -> (Vec<u8>, usize) {
    let mut body = b"\xe0\x00lo_id_tab_ptr\0\xf2\xf8\x06\xf7".to_vec();
    body.extend([ROSTER_CLASS, 0xfb, 0xe3]);
    body.extend_from_slice(b"\xe0\x01lo_hist\0\xf8\x06");
    for (index, (loop_id, face, edge)) in [
        (410, 833, 610),
        (411, 832, 610),
        (412, 836, 610),
        (413, 839, 611),
        (414, 838, 611),
    ]
    .into_iter()
    .enumerate()
    {
        body.extend(roster_reference(loop_id));
        body.extend(roster_reference(face));
        body.extend([0xf6, 0xe5]);
        body.extend(roster_reference(edge));
        if index == 0 {
            body.extend([0xf1, 0xf7, ROSTER_CLASS]);
        }
        body.push(0xe3);
    }
    let final_record = body.len();
    body.extend(roster_reference(415));
    body.extend(roster_reference(841));
    body.extend(roster_reference(412));
    body.extend([0xe4, 0xf6]);
    body.extend(roster_reference(611));
    assert_eq!(body.len() - final_record, FINAL_RECORD_LEN);
    body.extend([0xf2, 0xf7, SEPARATOR_CLASS]);
    body.extend_from_slice(NEXT_TABLE_TAIL);
    (body, final_record)
}

fn table_separated_rows(body: &[u8]) -> [FeatureRow; 1] {
    [FeatureRow {
        feature_id: 7,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 10,
        body: body.to_vec().try_into().expect("row body"),
        body_offset: 1_000,
        offset: 998,
    }]
}

#[test]
fn final_loop_history_record_ends_at_a_table_separator() {
    let (body, final_record) = table_separated_roster();
    let rows = table_separated_rows(&body);
    let entries = loop_history_entries(&rows, &geometry_tables(&rows));

    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.loop_id, entry.logical_fields))
            .collect::<Vec<_>>(),
        vec![
            (410, [Some(833), None, Some(0), Some(0), Some(610)]),
            (411, [Some(832), None, Some(0), Some(0), Some(610)]),
            (412, [Some(836), None, Some(0), Some(0), Some(610)]),
            (413, [Some(839), None, Some(0), Some(0), Some(611)]),
            (414, [Some(838), None, Some(0), Some(0), Some(611)]),
            (415, [Some(841), Some(412), Some(1), None, Some(611)]),
        ]
    );
    let next_table = final_record + FINAL_RECORD_LEN + TABLE_SEPARATOR_LEN;
    assert_eq!(entries[5].end_offset, 1_000 + next_table);
    assert_eq!(
        entries[5].boundary,
        FeatureLoopHistoryBoundary::TableSeparator(SEPARATOR_CLASS.into())
    );
}

#[test]
fn table_separator_bounds_only_a_final_record_before_an_array_header() {
    let (body, final_record) = table_separated_roster();
    let final_record = &body[final_record..];
    let array_header = FINAL_RECORD_LEN + TABLE_SEPARATOR_LEN;
    let parse = |body: &[u8], count| loop_history_roster(body, 0, count);

    assert!(parse(final_record, 1).is_some());
    let mut continue_marker = final_record.to_vec();
    continue_marker[FINAL_RECORD_LEN] = 0xf1;
    assert!(parse(&continue_marker, 1).is_none());
    let mut no_array = final_record.to_vec();
    no_array[array_header] = 0x00;
    assert!(parse(&no_array, 1).is_none());
    let mut nonfinal = final_record[..array_header].to_vec();
    nonfinal.extend_from_slice(b"\xf8\x01\xf7\x3b\xfb\x2a\x02\xf6\xe5\x03\xe3");
    assert!(parse(&nonfinal, 2).is_none());
}

fn replay_row(feature_id: u32, operands: &[u8]) -> FeatureRow {
    let mut body = vec![0xf1, 0xf7, 0x42, 0xd8, 0x80, 0x01, 0xe3];
    body.extend_from_slice(operands);
    body.extend_from_slice(&[0xf5, 0x96, 0x92]);
    FeatureRow {
        feature_id,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Round),
        stream_offset: 100,
        body: body.try_into().expect("row body"),
        body_offset: 200,
        offset: 190,
    }
}

#[test]
fn positional_round_replay_inherits_each_array_extent() {
    let mut rows = [
        replay_row(1, &[0xf8, 2, 10, 11, 0xf7, 42, 0xf8, 3, 20, 21, 22]),
        replay_row(2, &[12, 13, 23, 24, 25]),
        replay_row(3, &[0xf8, 1, 14, 26, 27, 28]),
    ];
    let mut body = rows[0].body.to_vec();
    body[3] = 0xc8;
    rows[0].body = body.try_into().expect("row body");

    let decoded = super::replay_affected_ids(&rows);

    assert_eq!(decoded.len(), 3);
    assert_eq!(decoded[0].geometry_ids, vec![10, 11]);
    assert_eq!(decoded[0].edge_ids, vec![20, 21, 22]);
    assert_eq!(decoded[1].geometry_ids, vec![12, 13]);
    assert_eq!(decoded[1].edge_ids, vec![23, 24, 25]);
    assert_eq!(decoded[1].geometry_extent, ReplayExtentSource::Inherited);
    assert_eq!(decoded[1].edge_extent, ReplayExtentSource::Inherited);
    assert_eq!(decoded[2].geometry_ids, vec![14]);
    assert_eq!(decoded[2].edge_ids, vec![26, 27, 28]);
    assert_eq!(decoded[2].geometry_extent, ReplayExtentSource::Explicit);
    assert_eq!(decoded[2].edge_extent, ReplayExtentSource::Inherited);
}

#[test]
fn loop_history_zero_runs_are_owned_by_operand_slots() {
    for invalid in [
        vec![71, 0xe5, 31, 0xf6, 11, 0xe3],
        vec![71, 9, 31, 1, 0xe5, 11, 0xe3],
        vec![71, 9, 31, 1, 0xf6, 0xe5, 0xe3],
        vec![71, 9, 31, 0xe6, 0xf6, 11, 0xe3],
        vec![71, 9, 0x80, 1, 0xe4, 0xf6, 11, 0xe3],
        vec![71, 9, 31, 1, 0xf6, 0x80],
    ] {
        assert!(loop_history_roster(&invalid, 0, 1).is_none());
    }
    let body = [71, 9, 0xf6, 0xe5, 11, 0xe3];
    let rows = loop_history_roster(&body, 0, 1).expect("owned zero run");
    assert_eq!(
        rows[0].logical_fields,
        [Some(9), None, Some(0), Some(0), Some(11)]
    );
    assert_eq!(rows[0].field_bytes.concat(), body[1..5]);
}

fn extended_schema_prefix_row() -> [u8; 20] {
    [
        0xa6, 0x95, 0xc2, 0x10, 0x01, 0x80, 0x80, 0x98, 0x00, 0xeb, 0x10, 0x00, 0x00, 0x00, 0x00,
        0xe3, 0xf6, 0x83, 0x8f, 0xe1,
    ]
}

#[test]
fn schema_prefix_requires_complete_class_and_close() {
    let payload = extended_schema_prefix_row();
    for end in 0..payload.len() {
        assert!(rows(&payload[..end], &BTreeSet::from([9877]), 0).is_empty());
    }
}

#[test]
fn section_owner_rows_retain_unlisted_datum_prototypes_and_refuse_truncated_heads() {
    let bytes = b"#ND:0:AllFeatur:0\n\x28\x00\x00\xe3\xf6\x83\x95\xe1\x01\xe0\x00dtm_id_tab\0\xf8\x01\xf7\x4f\xfb\xe2\xe0\x01dtm_id\0\x29\xe3\x32\x00\x00\xe3\xf6\x83\x95\xe1\x01\xf8\x01\xf7\x4f\xfb\xe2\xf7\x50\x33\xf6";
    let rows = super::section_owner_rows(bytes, 0);
    let tables = super::geometry_tables(&rows).expect("datum tables");
    assert_eq!(
        tables
            .iter()
            .filter_map(|table| table.kind.datum_ids().map(|ids| (table.feature_id, ids)))
            .collect::<Vec<_>>(),
        [(40, &[41][..]), (50, &[51][..])]
    );
    let truncated = super::section_owner_rows(b"\x28\x00\x00\xe3\xf6\x83", 0);
    assert!(truncated.is_empty());
}

fn datum_ids_of(body: &[u8]) -> Vec<Option<Vec<u32>>> {
    let row = FeatureRow {
        feature_id: 40,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 0,
        body: body.to_vec().try_into().expect("row body"),
        body_offset: 1,
        offset: 0,
    };
    geometry_tables(&[row])
        .iter()
        .map(|table| table.kind.datum_ids().map(<[u32]>::to_vec))
        .collect()
}

#[test]
fn a_named_datum_table_holds_later_entries_without_names() {
    let head = b"dtm_id_tab\0\xf8\x03\xf7\x4f\xfb\xe2\xe0\x01dtm_id\0\x29\xe0\x01dim_id\0\xf6";
    let table = |rest: &[u8]| [&head[..], rest].concat();
    assert_eq!(
        datum_ids_of(&table(
            b"\xf1\xf7\x4f\xe2\x2a\x05\xe0\x01dtm_id\0\xc0\x46\x30\xe3"
        )),
        [Some(vec![41, 42, 0x4630])]
    );
    // Another class in the second entry, and a table that ends too early.
    for rest in [
        &b"\xf1\xf7\x4e\xe2\x2a\x05\xf1\xf7\x4f\xe2\x2b\x05"[..],
        b"\xf1\xf7\x4f\xe2\x2a\x05\xe3",
    ] {
        assert_eq!(datum_ids_of(&table(rest)), [None]);
    }
}

#[test]
fn a_positional_datum_table_reads_packed_datum_identifiers() {
    let body = b"dtm_id_tab\0\xf8\x01\xf7\x4f\xfb\xe2\xe0\x01dtm_id\0\x29\xe3\xf8\x02\xf7\x4f\xfb\xe2\xf7\x50\xc0\x46\x30\xf6\xf1\xf7\x4f\xe2\x33\x05";
    assert_eq!(datum_ids_of(body), [Some(vec![41]), Some(vec![0x4630, 51])]);
}

#[test]
fn row_spans_stops_retained_row_at_dropped_duplicate_row() {
    let mut payload = Vec::new();
    let row = |id: u8, class: u8| {
        [
            id, 0xeb, 0x04, 0, 0, 0xe3, 0xf6, 0x83, class, 0xe1, 0xaa, 0xe3,
        ]
    };
    let first = payload.len();
    payload.extend_from_slice(&row(10, 0x95));
    let second = payload.len();
    payload.extend_from_slice(&row(20, 0x91));
    let duplicate = payload.len();
    payload.extend_from_slice(&row(10, 0x95));
    let third = payload.len();
    payload.extend_from_slice(&row(30, 0x92));
    let feature_ids = BTreeSet::from([10, 20, 30]);

    let spans = super::row_spans(&payload, &feature_ids);
    assert_eq!(
        spans,
        vec![
            (first, second, 10),
            (second, duplicate, 20),
            (third, payload.len(), 30),
        ]
    );
}

#[test]
fn listed_row_with_a_packed_identifier_starts_and_ends_rows() {
    let row = |id: &[u8]| {
        let mut bytes = id.to_vec();
        bytes.extend_from_slice(&[0xeb, 0x04, 0, 0, 0xe3, 0xf6, 0x83, 0x95, 0xe1, 0xaa, 0xe3]);
        bytes
    };
    let mut payload = row(&[10]);
    let packed = payload.len();
    payload.extend_from_slice(&row(&[0xc0, 0x46, 0x2f]));
    let last = payload.len();
    payload.extend_from_slice(&row(&[20]));

    let spans = super::row_spans(&payload, &BTreeSet::from([10, 20, 0x462f]));
    assert_eq!(
        spans,
        vec![
            (0, packed, 10),
            (packed, last, 0x462f),
            (last, payload.len(), 20),
        ]
    );
}

#[test]
fn surface_merge_replay_resets_inherited_extents_after_skipped_row() {
    let merge_row = |feature_id: u32, payload: &[u8]| FeatureRow {
        feature_id,
        root_schema_class: Some(crate::feature::schema::SchemaClass::SurfaceMerge),
        stream_offset: 100,
        body: payload.to_vec().try_into().expect("row body"),
        body_offset: 200,
        offset: 190,
    };
    let explicit = [
        0xf7, 0x80, 0x96, 0xf8, 0x01, 0x05, 0x01, 0xe3, 0xf8, 0x02, 0x0a, 0x0b, 0xf8, 0x01, 0x14,
        0xf0, 0xf7, 0x80, 0x99, 0xf8, 0x01, 0x1e, 0xe1, 0xe1, 0x07, 0xe3, 0xe3, 0x01, 0x07, 0x00,
        0xe1, 0x00, 0xe3,
    ];
    let broken = [0xf7, 0x80, 0x96, 0xf8, 0x01, 0x05, 0x00, 0xe3];
    let inherited = [
        0xf7, 0x80, 0x96, 0xf8, 0x01, 0x05, 0x01, 0xe3, 0x0c, 0x0d, 0x15, 0xf0, 0xf7, 0x80, 0x99,
        0x1f, 0xe1, 0xe1, 0x08, 0xe3, 0xe3, 0x01, 0x08, 0x00, 0xe1, 0x00, 0xe3,
    ];
    let rows = [
        merge_row(1, &explicit),
        merge_row(2, &broken),
        merge_row(3, &inherited),
    ];
    let decoded = super::surface_merge_replay_affected_ids(&rows, &[]);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].feature_id, 1);
}

#[test]
fn a_round_replay_steps_over_a_high_cache_index() {
    let body = [0x18, 0xe5, 0x18, 0x80, 0x07, 0x0f];
    assert_eq!(super::round_replay_token_end(&body, 0, body.len()), Some(2));
    assert_eq!(super::round_replay_token_end(&body, 2, body.len()), Some(5));
}

#[test]
fn straight_hole_depth_choice_requires_its_schema_form_and_complete_choice() {
    let row = |form, choice: &[u8]| {
        let mut body = vec![
            0x90, 0x01, 0xe3, 0xf6, 0x83, 0x8f, 0xe1, form, 0x00, 0xc1, 0x00, 0x00, 0x00, 0xe4,
            0x04, 0x00, 0xe5, 0x10, 0x00, 0x00, 0x83, 0xdf, 0xf6, 0xe3,
        ];
        body.extend_from_slice(choice);
        let mut payload = b"#AllFeatur\n".to_vec();
        payload.push(7);
        payload.extend(body);
        rows(&payload, &BTreeSet::from([7]), 0)
            .into_iter()
            .next()
            .expect("owned hole row")
    };
    assert!(row(1, &[0, 0xd0, 0x10, 0, 0]).hole_through_all());
    assert!(!row(
        1,
        &[0, 0xd0, 0x10, 0, 0, 0x83, 0xdf, 0xf6, 0xe3, 0, 0xc4, 0x10, 0, 0]
    )
    .hole_through_all());
    for (form, choice) in [
        (2, &[0, 0xd0, 0x10, 0, 0][..]),
        (1, &[0, 0xc4, 0x10, 0, 0]),
        (1, &[0, 0xd0, 0x10, 0]),
    ] {
        assert!(!row(form, choice).hole_through_all());
    }
    let mut other = row(1, &[0, 0xd0, 0x10, 0, 0]);
    other.root_schema_class = Some(crate::feature::schema::SchemaClass::Cut);
    assert!(!other.hole_through_all());
}
