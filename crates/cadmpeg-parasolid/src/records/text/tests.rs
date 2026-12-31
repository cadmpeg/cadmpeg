// SPDX-License-Identifier: Apache-2.0
//! Token readings of the text transmit form (`parasolid.md` §3.2).

use super::{read, TextAssumptions, Tokens};
use crate::records::fields::NULL_REAL_BYTES as NULL_REAL;
use crate::records::transcode::{Encoding, TransmitStop, TransmitStopReason};
use crate::records::{DataType, PrimaryRecords};
use crate::stream::{read as read_header, TransmitForm};
use crate::test_support::transmit::{
    finish_transmit_stream, transferable_wire_stream, wrap_text_lines, TRANSFERABLE_WIRE_TEXT,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

const EMBEDDED_HEADER: &str = "T27 : TRANSMIT FILE (partition)17 SCH_999_999_13006250 0 ";

fn value(
    text: &str,
    data_type: DataType,
) -> Result<(Vec<u8>, TextAssumptions), TransmitStopReason> {
    let mut tokens = Tokens::new(View::over_retained(text.as_bytes()));
    let mut out = Vec::new();
    tokens.elements(data_type, 1, &mut out)?;
    assert!(tokens.view.is_empty(), "{text:?} leaves unread bytes");
    Ok((
        out,
        TextAssumptions {
            null_composites: tokens.null_composites,
            comma_decimals: tokens.comma_decimals,
            ..TextAssumptions::default()
        },
    ))
}

fn bytes(text: &str, data_type: DataType) -> Vec<u8> {
    value(text, data_type).unwrap().0
}

fn reals(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn read_stream(text: &[u8]) -> (Vec<u8>, Option<TransmitStop>, TextAssumptions) {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(text, &arena, &DecodePolicy::default()).unwrap();
    let stream = read(&ctx, root).unwrap();
    (stream.binary.window().to_vec(), stream.stop, stream.assumed)
}

#[test]
fn a_pointer_is_the_logical_index_and_zero_is_null() {
    assert_eq!(bytes("0 ", DataType::Pointer), [0, 1]);
    assert_eq!(bytes("7 ", DataType::Pointer), [0, 8]);
    let mut extended = Vec::new();
    crate::pointer::write(&mut extended, 40_001).unwrap();
    assert_eq!(extended.len(), 4);
    assert_eq!(bytes("40000 ", DataType::Pointer), extended);
}

#[test]
fn a_tag_is_a_logical_index_like_a_pointer() {
    for text in ["0 ", "7 ", "40000 "] {
        assert_eq!(bytes(text, DataType::Tag), bytes(text, DataType::Pointer));
    }
}

#[test]
fn a_text_tag_list_keeps_the_node_after_it() {
    let text = format!("{EMBEDDED_HEADER}88 255 3 5 7 40000 0 13 255 2 3 0 1 0 0 5 0 0 0 1 0");
    let (binary, stop, assumed) = read_stream(text.as_bytes());
    assert_eq!(stop, None);
    assert_eq!(assumed, TextAssumptions::default());
    let records = PrimaryRecords::read(&binary).unwrap().unwrap();
    assert!(records.is_complete());
    let kinds: Vec<_> = records.nodes().map(|node| node.kind()).collect();
    assert_eq!(kinds, [88, 13]);
    let tags = records.nodes().next().unwrap();
    let range = tags.variable_range("values", DataType::Tag).unwrap();
    let mut expected = vec![0, 8];
    crate::pointer::write(&mut expected, 40_001).unwrap();
    expected.extend([0, 1]);
    assert_eq!(&binary[range], expected);
}

#[test]
fn integer_fields_are_decimals_with_twos_complement_negatives() {
    assert_eq!(bytes("4 ", DataType::Byte), [4]);
    assert_eq!(bytes("300 ", DataType::Word), [1, 0x2c]);
    assert_eq!(bytes("-2 ", DataType::Short), [0xff, 0xfe]);
    assert_eq!(bytes("65535 ", DataType::Short), [0xff, 0xff]);
    assert_eq!(bytes("-1 ", DataType::Integer), [0xff; 4]);
    assert_eq!(bytes("4294967295 ", DataType::Integer), [0xff; 4]);
    assert_eq!(bytes("70000 ", DataType::Integer), 70_000_u32.to_be_bytes());
    assert_eq!(
        value("256 ", DataType::Byte),
        Err(TransmitStopReason::InvalidToken)
    );
    assert_eq!(
        value("4294967296 ", DataType::Integer),
        Err(TransmitStopReason::InvalidToken)
    );
}

#[test]
fn characters_and_logicals_are_single_bytes_without_a_separator() {
    assert_eq!(bytes("+", DataType::Char), *b"+");
    assert_eq!(bytes("?", DataType::Char), *b"?");
    assert_eq!(bytes("T", DataType::Logical), [1]);
    assert_eq!(bytes("F", DataType::Logical), [0]);
    assert_eq!(
        value("1", DataType::Logical),
        Err(TransmitStopReason::InvalidToken)
    );
}

#[test]
fn reals_read_as_the_nearest_binary64_and_the_null_token_is_the_null_real() {
    assert_eq!(bytes(".0275 ", DataType::Real), reals(&[0.0275]));
    assert_eq!(bytes("1e3 ", DataType::Real), reals(&[1000.0]));
    assert_eq!(bytes("1e-8 ", DataType::Real), reals(&[1.0e-8]));
    assert_eq!(
        bytes("-242506364282893e-30 ", DataType::Real),
        reals(&[-2.425_063_642_828_93e-16])
    );
    assert_eq!(bytes("-.5 ", DataType::Real), reals(&[-0.5]));
    assert_eq!(bytes("?", DataType::Real), NULL_REAL);
    assert_eq!(
        value("1x ", DataType::Real),
        Err(TransmitStopReason::InvalidToken)
    );
    assert_eq!(
        value("1e999 ", DataType::Real),
        Err(TransmitStopReason::InvalidToken)
    );
}

#[test]
fn composite_values_are_their_component_reals() {
    assert_eq!(bytes("1 2 ", DataType::Interval), reals(&[1.0, 2.0]));
    assert_eq!(
        bytes(".5 0 -1e-3 ", DataType::Vector),
        reals(&[0.5, 0.0, -1.0e-3])
    );
    assert_eq!(bytes("1 2 3 ", DataType::Hvec), reals(&[1.0, 2.0, 3.0]));
    assert_eq!(
        bytes("0 0 0 1 1 1 ", DataType::Box),
        reals(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
    );
}

#[test]
fn a_null_token_for_a_vector_states_three_null_reals() {
    let (out, assumed) = value("?", DataType::Vector).unwrap();
    assert_eq!(out, NULL_REAL.repeat(3));
    assert_eq!(assumed, TextAssumptions::default());
}

#[test]
fn a_null_token_for_an_interval_hvec_or_box_is_an_assumed_reading() {
    for (data_type, count) in [
        (DataType::Interval, 2),
        (DataType::Hvec, 3),
        (DataType::Box, 6),
    ] {
        let (out, assumed) = value("?", data_type).unwrap();
        assert_eq!(out, NULL_REAL.repeat(count));
        assert_eq!(assumed.null_composites, 1);
    }
}

#[test]
fn an_unestablished_field_type_stops_the_read() {
    assert_eq!(
        value("1 ", DataType::Unestablished(b'q')),
        Err(TransmitStopReason::UnsupportedField)
    );
}

#[test]
fn a_line_break_inside_a_token_is_deleted() {
    assert_eq!(bytes("12\n34 ", DataType::Integer), 1234_u32.to_be_bytes());
    assert_eq!(bytes("1\r\n2 ", DataType::Short), 12_u16.to_be_bytes());
    assert_eq!(bytes(".02\n75 ", DataType::Real), reals(&[0.0275]));
    assert_eq!(bytes("\n+", DataType::Char), *b"+");
}

#[test]
fn a_header_states_the_binary_header_values() {
    let text = "T24 : TRANSMIT FILE (deltas)17 SCH_999_999_13006250 0 1 0";
    let (binary, stop, _) = read_stream(text.as_bytes());
    assert_eq!(
        stop,
        Some(TransmitStop {
            offset: text.find("1 0").unwrap(),
            reason: TransmitStopReason::NotPrimary,
        })
    );
    let mut expected = b"PS".to_vec();
    expected.extend_from_slice(&24_u32.to_be_bytes());
    expected.extend_from_slice(b": TRANSMIT FILE (deltas)");
    expected.extend_from_slice(&17_u32.to_be_bytes());
    expected.extend_from_slice(b"SCH_999_999_13006");
    expected.extend_from_slice(&250_u16.to_be_bytes());
    expected.extend_from_slice(&0_u32.to_be_bytes());
    assert_eq!(binary, expected);
}

#[test]
fn a_direct_schema_header_states_no_maximum() {
    let (binary, stop, _) = read_stream(b"T27 : TRANSMIT FILE (partition)13 SCH_999_130060 1 0");
    assert_eq!(stop, None);
    let header = read_header(&binary, TransmitForm::Transmit).unwrap();
    assert!(!header.embedded);
    assert_eq!(header.user_fields, Some(0));
    assert_eq!(&binary[header.body_offset()..], [0, 1, 0, 1]);
}

#[test]
fn an_edit_program_declares_the_effective_fields() {
    let text = format!(
        "{EMBEDDED_HEADER}70 11 CI9 list_type0 0 1 uI10 notransmit0 0 1 lCCCDCCDI12 \
         finger_index0 0 1 dI12 finger_block1012 0 CZ5 0 4 T2 0 0 2 20 1 9 9 1 0"
    );
    let (binary, stop, assumed) = read_stream(text.as_bytes());
    assert_eq!(stop, None);
    assert_eq!(assumed, TextAssumptions::default());
    let records = PrimaryRecords::read(&binary).unwrap().unwrap();
    assert!(records.is_complete());
    let node = records.nodes().next().unwrap();
    assert_eq!(node.kind(), 70);
    assert_eq!(node.index(), 6);
    assert_eq!(node.integer("node_id"), Some(0));
    assert_eq!(node.byte("list_type"), Some(4));
    assert_eq!(node.logical("notransmit"), Some(true));
    assert_eq!(node.pointer("owner"), Some(3));
    assert_eq!(node.pointer("next"), Some(1));
    assert_eq!(node.integer("list_length"), Some(2));
    assert_eq!(node.integer("block_length"), Some(20));
    assert_eq!(node.integer("finger_index"), Some(1));
    assert_eq!(node.pointer("finger_block"), Some(10));
    assert_eq!(node.pointer("list_block"), Some(10));
    assert_eq!(node.field_range("size_of_entry"), None);
}

#[test]
fn a_variable_field_declaration_reads_its_transmit_flag_as_a_logical() {
    let text = format!(
        "{EMBEDDED_HEADER}70 13 CCCCCCCCCCCCA7 entries0 1 1 dTZ2 5 0 2 0 0 4 2 20 4 9 9 1 \
         T7 8 1 0"
    );
    let (binary, stop, assumed) = read_stream(text.as_bytes());
    assert_eq!(stop, None);
    assert_eq!(assumed, TextAssumptions::default());
    let records = PrimaryRecords::read(&binary).unwrap().unwrap();
    let node = records.nodes().next().unwrap();
    assert_eq!(node.integer("size_of_entry"), Some(4));
    assert_eq!(node.logical("notransmit"), Some(true));
    assert_eq!(node.integers("entries"), Some(vec![7, 8]));

    let untransmitted = format!(
        "{EMBEDDED_HEADER}70 13 CCCCCCCCCCCCA7 entries0 1 1 dFZ2 5 0 2 0 0 4 2 20 4 9 9 1 T1 0"
    );
    let (binary, stop, assumed) = read_stream(untransmitted.as_bytes());
    assert_eq!(stop, None);
    assert_eq!(assumed, TextAssumptions::default());
    let records = PrimaryRecords::read(&binary).unwrap().unwrap();
    let node = records.nodes().next().unwrap();
    assert_eq!(node.integers("entries"), None);

    let bad_flag = format!(
        "{EMBEDDED_HEADER}70 13 CCCCCCCCCCCCA7 entries0 1 1 d1 Z2 5 0 2 0 0 4 2 20 4 9 9 1 \
         T7 8 1 0"
    );
    let (_, stop, _) = read_stream(bad_flag.as_bytes());
    assert_eq!(stop.unwrap().reason, TransmitStopReason::InvalidToken);
}

#[test]
fn text_user_fields_strip_zero_words_and_flag_nonzero_words() {
    let header = "T27 : TRANSMIT FILE (partition)17 SCH_999_999_13006250 1 ";
    let text = format!("{header}13 255 2 3 0 1 0 0 5 0 0 0 0 1 0");
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(text.as_bytes(), &arena, &DecodePolicy::service()).unwrap();
    let zero = read(&ctx, view).unwrap();
    assert_eq!(zero.stop, None);
    assert_eq!(zero.assumed, TextAssumptions::default());
    assert_eq!(zero.user_field_words, 1);
    assert!(!zero.nonzero_user_fields);
    let records = PrimaryRecords::read(zero.binary.window()).unwrap().unwrap();
    assert!(records.is_complete());
    assert_eq!(records.nodes().count(), 1);

    let nonzero = format!("{header}13 255 2 3 0 1 0 0 5 0 0 0 42 1 0");
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(nonzero.as_bytes(), &arena, &DecodePolicy::service())
            .unwrap();
    let nz = read(&ctx, view).unwrap();
    assert_eq!(nz.stop, None);
    assert_eq!(nz.user_field_words, 1);
    assert!(nz.nonzero_user_fields);
    let records = PrimaryRecords::read(nz.binary.window()).unwrap().unwrap();
    assert!(records.is_complete());
    assert_eq!(records.nodes().count(), 1);
}

#[test]
fn a_wrapped_whole_body_stream_states_its_binary_encoding() {
    for newline in ["\n", "\r\n"] {
        let text = wrap_text_lines(TRANSFERABLE_WIRE_TEXT, 80, newline);
        let (binary, stop, assumed) = read_stream(&text);
        assert_eq!(stop, None);
        assert_eq!(assumed, TextAssumptions::default());
        assert_eq!(binary, finish_transmit_stream(transferable_wire_stream()));
    }
}

#[test]
fn a_malformed_token_stops_after_the_last_complete_node() {
    let body = "13 255 2 3 0 1 0 0 5 0 0 0 16 255 5 x0 ";
    let (binary, stop, _) = read_stream(format!("{EMBEDDED_HEADER}{body}").as_bytes());
    assert_eq!(
        stop,
        Some(TransmitStop {
            offset: EMBEDDED_HEADER.len() + body.find("16").unwrap(),
            reason: TransmitStopReason::InvalidToken,
        })
    );
    let records = PrimaryRecords::read(&binary).unwrap().unwrap();
    assert_eq!(records.records().len(), 1);
    assert!(!records.is_complete());
}

#[test]
fn a_stream_without_its_terminator_is_truncated() {
    let text = format!("{EMBEDDED_HEADER}13 255 2 3 0 1");
    let (_, stop, _) = read_stream(text.as_bytes());
    assert_eq!(stop.unwrap().reason, TransmitStopReason::Truncated);
}

#[test]
fn an_unestablished_base_stops_after_the_header() {
    let (binary, stop, _) =
        read_stream(b"T27 : TRANSMIT FILE (partition)17 SCH_999_999_19008250 0 12 1 0");
    assert_eq!(
        stop.unwrap().reason,
        TransmitStopReason::UnestablishedBase { base: 19008 }
    );
    assert!(read_header(&binary, TransmitForm::Transmit).is_some());
}

#[test]
fn a_stream_that_opens_with_another_byte_has_no_header() {
    let (binary, stop, _) = read_stream(b"PS");
    assert!(binary.is_empty());
    assert_eq!(stop.unwrap().reason, TransmitStopReason::Header);
}

#[test]
fn real_tokens_accept_locale_comma_decimals_and_integers_reject_them() {
    for (token, expected) in [
        ("0,25 ", 0.25_f64),
        ("-0,0238\n100 ", -0.02381_f64),
        ("+1,5e-3 ", 1.5e-3_f64),
        (",0015 ", 0.0015_f64),
    ] {
        let (bytes, assumed) = value(token, DataType::Real).unwrap();
        assert_eq!(f64::from_be_bytes(bytes.try_into().unwrap()), expected);
        assert_eq!(assumed.comma_decimals, 1);
    }
    for invalid in ["0,5.2 ", "0.5,2 ", "1,2,3 "] {
        assert_eq!(
            value(invalid, DataType::Real),
            Err(TransmitStopReason::InvalidToken)
        );
    }
    assert_eq!(
        value("1,5 ", DataType::Integer),
        Err(TransmitStopReason::InvalidToken)
    );
}
