// SPDX-License-Identifier: Apache-2.0

use super::{binary_header, read, BareStream};
use crate::records::transcode::{TransmitStop, TransmitStopReason};
use crate::records::{PrimaryRead, PrimaryRecords};
use crate::test_support::with_decode_context;

#[derive(Clone, Copy)]
enum Cell {
    Bytes(&'static [u8]),
    U16(u16),
    I16(i16),
    U32(u32),
    Real(f64),
}

fn encode(cells: &[Cell], big_endian: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    for cell in cells {
        match (*cell, big_endian) {
            (Cell::Bytes(value), _) => bytes.extend_from_slice(value),
            (Cell::U16(value), true) => bytes.extend_from_slice(&value.to_be_bytes()),
            (Cell::U16(value), false) => bytes.extend_from_slice(&value.to_le_bytes()),
            (Cell::I16(value), true) => bytes.extend_from_slice(&value.to_be_bytes()),
            (Cell::I16(value), false) => bytes.extend_from_slice(&value.to_le_bytes()),
            (Cell::U32(value), true) => bytes.extend_from_slice(&value.to_be_bytes()),
            (Cell::U32(value), false) => bytes.extend_from_slice(&value.to_le_bytes()),
            (Cell::Real(value), true) => bytes.extend_from_slice(&value.to_be_bytes()),
            (Cell::Real(value), false) => bytes.extend_from_slice(&value.to_le_bytes()),
        }
    }
    bytes
}

const DESCRIPTION: &[u8] = b": TRANSMIT FILE created by modeller version 1";

fn header(token: &'static str, maximum: Option<u16>) -> Vec<Cell> {
    let mut cells = vec![
        Cell::U32(u32::try_from(DESCRIPTION.len()).unwrap()),
        Cell::Bytes(DESCRIPTION),
        Cell::U32(u32::try_from(token.len()).unwrap()),
        Cell::Bytes(token.as_bytes()),
    ];
    cells.extend(maximum.map(Cell::U16));
    cells.push(Cell::U32(0));
    cells
}

fn point_fields(node_id: u32) -> Vec<Cell> {
    vec![
        Cell::U32(node_id),
        Cell::I16(1),
        Cell::I16(1),
        Cell::I16(1),
        Cell::I16(-7234),
        Cell::I16(1),
        Cell::Real(0.25),
        Cell::Real(-1.5),
        Cell::Real(1.0e-3),
    ]
}

const TERMINATOR: [Cell; 2] = [Cell::U16(1), Cell::I16(1)];

fn streams(cells: &[Cell]) -> (Vec<u8>, Vec<u8>) {
    let mut bare = b"B".to_vec();
    bare.extend(encode(cells, false));
    let mut neutral = b"PS".to_vec();
    neutral.extend(encode(cells, true));
    (bare, neutral)
}

#[test]
fn a_direct_bare_stream_is_the_neutral_stream_in_little_endian_order() {
    with_decode_context(|_ctx| {
        let mut cells = header("SCH_1_13006", None);
        cells.extend([Cell::U16(29), Cell::I16(3)]);
        cells.extend(point_fields(7));
        cells.extend(TERMINATOR);
        cells.push(Cell::Bytes(&[0x5a, 0xa5]));
        let (bare, neutral) = streams(&cells);
        assert_eq!(
            read(&bare).unwrap(),
            BareStream {
                binary: neutral.clone(),
                stop: None,
                user_field_words: 0,
                nonzero_user_fields: false,
            }
        );
        let PrimaryRead::Framed(records) = PrimaryRecords::read_source(&neutral).unwrap() else {
            panic!("the neutral stream frames");
        };
        assert!(records.is_complete());
        assert_eq!(records.records().len(), 1);
    });
}

#[test]
fn an_embedded_bare_declaration_is_rewritten_with_its_node() {
    with_decode_context(|_ctx| {
        let mut cells = header("SCH_1_1_13006", Some(250));
        cells.extend([
            Cell::U16(29),
            Cell::Bytes(&[7]),
            Cell::Bytes(b"CCCCCCA"),
            Cell::Bytes(&[5]),
            Cell::Bytes(b"extra"),
            Cell::U16(0),
            Cell::I16(1),
            Cell::Bytes(&[1, b'd']),
            Cell::Bytes(b"Z"),
            Cell::I16(3),
        ]);
        cells.extend(point_fields(7));
        cells.push(Cell::U32(0x0102_0304));
        cells.extend([Cell::U16(29), Cell::I16(4)]);
        cells.extend(point_fields(8));
        cells.push(Cell::U32(0x0506_0708));
        cells.extend(TERMINATOR);
        let (bare, neutral) = streams(&cells);
        assert_eq!(
            read(&bare).unwrap(),
            BareStream {
                binary: neutral.clone(),
                stop: None,
                user_field_words: 0,
                nonzero_user_fields: false,
            }
        );
        let PrimaryRead::Framed(records) = PrimaryRecords::read_source(&neutral).unwrap() else {
            panic!("the neutral stream frames");
        };
        assert!(records.is_complete());
        assert_eq!(records.records().len(), 2);
    });
}

#[test]
fn a_bare_stream_without_its_terminator_keeps_the_nodes_before_the_cut_node() {
    with_decode_context(|_ctx| {
        let mut cells = header("SCH_1_13006", None);
        cells.extend([Cell::U16(29), Cell::I16(3)]);
        cells.extend(point_fields(7));
        let (complete, neutral) = streams(&cells);
        cells.extend([Cell::U16(29), Cell::I16(4), Cell::U32(8)]);
        let (bare, _) = streams(&cells);
        assert_eq!(
            read(&bare).unwrap(),
            BareStream {
                binary: neutral,
                stop: Some(TransmitStop {
                    offset: complete.len(),
                    reason: TransmitStopReason::Truncated,
                }),
                user_field_words: 0,
                nonzero_user_fields: false,
            }
        );
    });
}

#[test]
fn a_bare_stream_with_an_unestablished_base_stops_at_its_body() {
    with_decode_context(|_ctx| {
        let mut cells = header("SCH_1_99999", None);
        let (body, header) = streams(&cells);
        cells.extend(TERMINATOR);
        let (bare, _) = streams(&cells);
        assert_eq!(
            read(&bare).unwrap(),
            BareStream {
                binary: header.clone(),
                stop: Some(TransmitStop {
                    offset: body.len(),
                    reason: TransmitStopReason::UnestablishedBase { base: 99999 },
                }),
                user_field_words: 0,
                nonzero_user_fields: false,
            }
        );
        assert_eq!(binary_header(&bare), Some(header));
    });
}

#[test]
fn a_neutral_stream_is_not_bare() {
    with_decode_context(|_ctx| {
        let mut cells = header("SCH_1_13006", None);
        cells.extend(TERMINATOR);
        let (_, neutral) = streams(&cells);
        assert_eq!(binary_header(&neutral), None);
    });
}

#[test]
fn a_bare_stream_with_zero_user_fields_strips_them_and_flags_nonzero_words() {
    let mut plain_cells = header("SCH_1_13006", None);
    plain_cells.extend([Cell::U16(29), Cell::I16(3)]);
    plain_cells.extend(point_fields(7));
    plain_cells.extend(TERMINATOR);
    let (_, expected_neutral) = streams(&plain_cells);

    let mut zero_cells = header("SCH_1_13006", None);
    zero_cells.pop();
    zero_cells.push(Cell::U32(2));
    zero_cells.extend([Cell::U16(29), Cell::I16(3)]);
    zero_cells.extend(point_fields(7));
    zero_cells.extend([Cell::U32(0), Cell::U32(0)]);
    zero_cells.extend(TERMINATOR);
    let (zero_bare, _) = streams(&zero_cells);
    assert_eq!(
        read(&zero_bare).unwrap(),
        BareStream {
            binary: expected_neutral.clone(),
            stop: None,
            user_field_words: 2,
            nonzero_user_fields: false,
        }
    );

    let mut nz_cells = header("SCH_1_13006", None);
    nz_cells.pop();
    nz_cells.push(Cell::U32(2));
    nz_cells.extend([Cell::U16(29), Cell::I16(3)]);
    nz_cells.extend(point_fields(7));
    nz_cells.extend([Cell::U32(0), Cell::U32(42)]);
    nz_cells.extend(TERMINATOR);
    let (nz_bare, _) = streams(&nz_cells);
    assert_eq!(
        read(&nz_bare).unwrap(),
        BareStream {
            binary: expected_neutral,
            stop: None,
            user_field_words: 2,
            nonzero_user_fields: true,
        }
    );
}

#[test]
fn a_bare_stream_with_non_utf8_description_tail_reads_its_nodes() {
    with_decode_context(|_ctx| {
        const LATIN_DESC: &[u8] = b": TRANSMIT FILE created by test \xe9";
        let token = "SCH_1_13006";
        let mut cells = vec![
            Cell::U32(u32::try_from(LATIN_DESC.len()).unwrap()),
            Cell::Bytes(LATIN_DESC),
            Cell::U32(u32::try_from(token.len()).unwrap()),
            Cell::Bytes(token.as_bytes()),
            Cell::U32(0),
            Cell::U16(29),
            Cell::I16(3),
        ];
        cells.extend(point_fields(7));
        cells.extend(TERMINATOR);
        let (bare, _) = streams(&cells);
        let decoded = read(&bare).unwrap();
        assert_eq!(decoded.stop, None);
        let records = PrimaryRecords::read(&decoded.binary).unwrap().unwrap();
        assert_eq!(records.nodes().count(), 1);
    });
}

#[test]
fn a_bare_tag_list_is_rewritten_with_the_width_of_each_reference() {
    with_decode_context(|_ctx| {
        let mut cells = header("SCH_1_13006", None);
        cells.extend([
            Cell::U16(88),
            Cell::U32(2),
            Cell::I16(4),
            Cell::I16(7),
            Cell::I16(-7234),
            Cell::I16(1),
            Cell::U16(29),
            Cell::I16(3),
        ]);
        cells.extend(point_fields(7));
        cells.extend(TERMINATOR);
        let (bare, neutral) = streams(&cells);
        assert_eq!(
            read(&bare).unwrap(),
            BareStream {
                binary: neutral.clone(),
                stop: None,
                user_field_words: 0,
                nonzero_user_fields: false,
            }
        );
        let records = PrimaryRecords::read(&neutral).unwrap().unwrap();
        assert!(records.is_complete());
        assert_eq!(records.records().len(), 2);
    });
}
