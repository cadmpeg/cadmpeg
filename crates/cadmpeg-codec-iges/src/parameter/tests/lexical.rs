// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::super::{tokenize, ParameterDefect, Token, TokenValue, TokenizeFailure};
use crate::global::{GlobalTable, NumericLimits};
use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::point_file_with_global;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_raw_parameters, OwnedTestEntity,
};
use crate::IgesCodec;

#[test]
fn numeric_parameter_and_delimiter_must_share_a_card() {
    let mut bytes = b"116,".to_vec();
    bytes.extend(std::iter::repeat_n(b'0', 59));
    bytes.push(b'1');
    bytes.extend_from_slice(b",2,3,0;");

    assert!(matches!(
        tokenize(&bytes, &[64], b',', b';', GlobalTable::V5Later),
        Err(TokenizeFailure::Defect(
            ParameterDefect::NumericCrossesCard,
            4
        ))
    ));
}

#[test]
fn card_crossing_checks_search_the_card_boundaries_of_a_long_record() {
    let fields_per_card = 16;
    let cards = 1 << 14;
    let mut bytes = b"1.0,".repeat(fields_per_card * cards);
    let boundaries: Vec<_> = (1..=cards).map(|card| card * 64).collect();
    let last = bytes.len() - 1;
    bytes[last] = b';';

    let (tokens, consumed) = tokenize(&bytes, &boundaries, b',', b';', GlobalTable::V5Later)
        .unwrap_or_else(|_| panic!("no field crosses a card"));
    assert_eq!(consumed, bytes.len());
    assert_eq!(tokens.len(), fields_per_card * cards);
    let one = TokenValue::real(1.0);
    assert!(tokens.iter().all(|token| token.value == one));

    let crossing = last - 64;
    bytes[crossing] = b'0';
    assert!(matches!(
        tokenize(&bytes, &boundaries, b',', b';', GlobalTable::V5Later),
        Err(TokenizeFailure::Defect(ParameterDefect::NumericCrossesCard, start))
            if start == crossing - 3
    ));
}

#[test]
fn a_zero_hollerith_count_is_not_a_null_string() {
    assert!(matches!(
        tokenize(b"116,0H,2,3,0;", &[64], b',', b';', GlobalTable::V5Later),
        Err(TokenizeFailure::Defect(
            ParameterDefect::HollerithCountZero,
            4
        ))
    ));

    let error = super::super::layout_parameter_cards(b"116,0H;").unwrap_err();
    assert!(error.to_string().contains("count must be positive"));
}

#[test]
fn numeric_fields_may_have_leading_but_not_embedded_or_trailing_blanks() {
    let (tokens, _) = tokenize(b"116, 1,2,3,0;", &[64], b',', b';', GlobalTable::V5Later)
        .unwrap_or_else(|_| panic!("leading blanks are ignored"));
    assert_eq!(tokens[1].value, TokenValue::Integer(1));

    for field in [b"1  ".as_slice(), b"1 2".as_slice()] {
        let bytes = [b"116,".as_slice(), field, b",2,3,0;".as_slice()].concat();
        assert!(matches!(
            tokenize(&bytes, &[64], b',', b';', GlobalTable::V5Later)
                .unwrap_or_else(|_| panic!("framed field"))
                .0[1]
                .value,
            TokenValue::Unreadable(ParameterDefect::NumericContainsBlanks)
        ));
    }
}

fn declared_numeric_limits() -> NumericLimits {
    NumericLimits {
        integer_bits: Some(32),
        single_magnitude: Some(38),
        double_magnitude: Some(308),
    }
}

fn tokenize_with_declared_limits(value: &str) -> Result<Vec<Token>, TokenizeFailure> {
    super::super::tokenize_with_limits(
        format!("116,{value};").as_bytes(),
        &[],
        b',',
        b';',
        GlobalTable::V5_0,
        declared_numeric_limits(),
    )
    .map(|(tokens, _)| tokens)
}

#[test]
fn parameter_numeric_tokens_obey_global_integer_and_real_capabilities() {
    for value in ["2147483647", "-2147483647"] {
        assert!(tokenize_with_declared_limits(value).is_ok(), "{value}");
    }
    for value in ["2147483648", "-2147483648"] {
        assert!(
            matches!(
                tokenize_with_declared_limits(value).unwrap_or_else(|_| panic!("framed field"))[1]
                    .value,
                TokenValue::Unreadable(ParameterDefect::NumericOutOfRange),
            ),
            "{value}"
        );
    }

    for value in ["9.9E37", "1E38", "1.1E38", "1.23456", "1.230000"] {
        assert!(tokenize_with_declared_limits(value).is_ok(), "{value}");
    }
    assert!(matches!(
        tokenize_with_declared_limits("1E39").unwrap_or_else(|_| panic!("framed field"))[1].value,
        TokenValue::Unreadable(ParameterDefect::NumericOutOfRange),
    ));
    assert!(tokenize_with_declared_limits("1.234567D308").is_ok());
    assert!(matches!(
        tokenize_with_declared_limits("1D309").unwrap_or_else(|_| panic!("framed field"))[1].value,
        TokenValue::Unreadable(ParameterDefect::NumericOutOfRange),
    ));
}

#[test]
fn parameter_numeric_capability_checks_are_proven_for_v4_and_v5_0() {
    for (version, fields) in [
        (
            "6",
            "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,1,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;",
        ),
        (
            "8",
            "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,1,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;",
        ),
    ] {
        assert!(fields.contains(&format!(",{version},")));
        let mut bytes = point_file_with_global(fields.as_bytes());
        let old = b"116,1.0,2.0,3.0;";
        let new = b"116,1E2,2.0,3.0;";
        let offset = bytes
            .windows(old.len())
            .position(|window| window == old)
            .expect("point Parameter Data");
        bytes[offset..offset + old.len()].copy_from_slice(new);

        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert!(result.ir().geometry.points.is_empty(), "version {version}");
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::ParameterLiteralUnusable.kind()
        }), "version {version}: {:#?}", result.report().losses);
    }
}

#[test]
fn a_hollerith_payload_may_cross_a_card_but_its_header_may_not() {
    let mut payload_crosses = b"116,".to_vec();
    payload_crosses.extend(std::iter::repeat_n(b'0', 56));
    payload_crosses.push(b'1');
    payload_crosses.extend_from_slice(b",4Habcd,;");
    let (tokens, _) = tokenize(&payload_crosses, &[64], b',', b';', GlobalTable::V5Later)
        .unwrap_or_else(|_| panic!("a Hollerith payload may cross its card boundary"));
    assert!(matches!(tokens[2].value, TokenValue::String(ref value) if **value == b"abcd"));

    let mut header_crosses = b"116,".to_vec();
    header_crosses.extend(std::iter::repeat_n(b'0', 57));
    header_crosses.push(b'1');
    header_crosses.extend_from_slice(b",4Habcd,;");
    assert!(matches!(
        tokenize(&header_crosses, &[64], b',', b';', GlobalTable::V5Later),
        Err(TokenizeFailure::Defect(
            ParameterDefect::HollerithHeaderCrossesCard,
            63
        ))
    ));
}

#[test]
fn hollerith_string_bytes_follow_the_declared_dialect() {
    let bytes = b"116,3Ha\0c,2,3,0;";
    let (tokens, _) = tokenize(bytes, &[64], b',', b';', GlobalTable::V4_0)
        .unwrap_or_else(|_| panic!("IGES 4.0 permits ASCII control bytes in strings"));
    assert!(matches!(
        tokens[1].value,
        TokenValue::String(ref value) if **value == b"a\0c"
    ));

    assert!(matches!(
        tokenize(bytes, &[64], b',', b';', GlobalTable::V5Later),
        Err(TokenizeFailure::Defect(
            ParameterDefect::HollerithForbiddenByte,
            4
        ))
    ));
}

#[test]
fn generated_parameter_layout_keeps_headers_and_numeric_delimiters_legal() {
    let mut payload = b"116,70H".to_vec();
    payload.extend(std::iter::repeat_n(b'x', 70));
    payload.extend_from_slice(b",1,;");
    let cards = super::super::layout_parameter_cards(&payload).unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(&cards[0][4..7], b"70H");

    let mut numeric = b"116,".to_vec();
    numeric.extend(std::iter::repeat_n(b'0', 58));
    numeric.extend_from_slice(b",2,;");
    let cards = super::super::layout_parameter_cards(&numeric).unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(&cards[1][..2], b"2,");
}

#[test]
fn whitespace_prefixed_hollerith_header_uses_its_absolute_end() {
    let mut payload = b"116,".to_vec();
    payload.extend(std::iter::repeat_n(b' ', 40));
    payload.extend_from_slice(b"70H");
    payload.extend(std::iter::repeat_n(b'x', 70));
    payload.push(b';');
    let cards = super::super::layout_parameter_cards(&payload)
        .expect("the whitespace and Hollerith header fit on one card");
    assert_eq!(&cards[0][44..47], b"70H");
}

#[test]
fn a_split_numeric_parameter_is_quarantined_in_the_decode() {
    let mut x = String::with_capacity(60);
    x.extend(std::iter::repeat_n('0', 59));
    x.push('1');
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_raw_parameters(&[OwnedTestEntity {
                entity_type: 116,
                form: 0,
                label: "SPLIT".into(),
                status: "00010000",
                parameters: format!("116,{x},2,3,0;"),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.ir().geometry.points.is_empty());
    assert_eq!(result.report().losses.len(), 1, "{:#?}", result.report());
    assert!(crate::test_support::reports(
        &result.report().losses[0],
        IgesLossCode::ParameterDataQuarantined
    ));
    assert!(result.report().losses[0]
        .message
        .contains("numeric field or its delimiter crosses a card boundary"));
    crate::test_support::assert_given_up(&result.report().losses[0], ("parameter-data", 1));
}

#[test]
fn numeric_with_limits_zero_alloc_matches_legacy() {
    fn legacy_numeric(
        raw_bytes: &[u8],
        limits: NumericLimits,
    ) -> Result<TokenValue, super::super::TokenizeFailure> {
        let first = raw_bytes
            .iter()
            .position(|byte| *byte != b' ')
            .unwrap_or(raw_bytes.len());
        if first == raw_bytes.len() {
            return Ok(TokenValue::Omitted);
        }
        let text_bytes = &raw_bytes[first..];
        if text_bytes.contains(&b' ') {
            return Err(super::super::TokenizeFailure::Defect(
                ParameterDefect::NumericContainsBlanks,
                0,
            ));
        }
        let text = std::str::from_utf8(text_bytes).map_err(|_| {
            super::super::TokenizeFailure::Defect(ParameterDefect::TokenNotAscii, 0)
        })?;
        let not_a_number =
            || super::super::TokenizeFailure::Defect(ParameterDefect::TokenNotANumber, 0);
        let real = text
            .bytes()
            .any(|byte| matches!(byte, b'.' | b'E' | b'e' | b'D' | b'd'));
        if real {
            let shape = super::super::decimal_shape(text_bytes).ok_or_else(not_a_number)?;
            if !super::super::real_within_limits(shape, limits) {
                return Err(super::super::TokenizeFailure::Defect(
                    ParameterDefect::NumericOutOfRange,
                    0,
                ));
            }
            let normalized: String = text
                .bytes()
                .map(|byte| {
                    char::from(if matches!(byte, b'D' | b'd') {
                        b'E'
                    } else {
                        byte
                    })
                })
                .collect();
            Ok(TokenValue::Real(
                normalized
                    .parse::<f64>()
                    .ok()
                    .and_then(cadmpeg_ir::scalar::FiniteReal::new)
                    .ok_or_else(not_a_number)?,
            ))
        } else {
            let value = text.parse::<i64>().map_err(|_| not_a_number())?;
            if limits
                .integer_bits
                .is_some_and(|bits| !super::super::integer_within_bits(value, bits))
            {
                return Err(super::super::TokenizeFailure::Defect(
                    ParameterDefect::NumericOutOfRange,
                    0,
                ));
            }
            Ok(TokenValue::Integer(value))
        }
    }

    let long_valid = format!("1.{}D-2", "5".repeat(66));
    let long_invalid = format!("1.{}D999", "5".repeat(66));
    let cases: [&[u8]; 18] = [
        b"   ",
        b"0",
        b"  -42",
        b"1.25",
        b"  +3.5D2",
        b"-7.25d-3",
        b"9.125E4",
        b"9.125e-4",
        b"0.0D999",
        b"1.0D400",
        b"1.0E40",
        b"1.0D309",
        b"1 2",
        b"1.2.3",
        b"1.0Dabc",
        b"\xff1.0",
        long_valid.as_bytes(),
        long_invalid.as_bytes(),
    ];
    let as_comparable =
        |res: Result<TokenValue, TokenizeFailure>| -> Result<TokenValue, (ParameterDefect, usize)> {
            res.map_err(|err| match err {
                TokenizeFailure::Defect(defect, pos) => (defect, pos),
                TokenizeFailure::Error(other) => panic!("unexpected error: {other}"),
            })
        };
    for limits in [NumericLimits::default(), declared_numeric_limits()] {
        for raw in cases {
            let actual = as_comparable(
                super::super::numeric_with_limits(raw, 0..raw.len(), limits).map(|t| t.value),
            );
            let expected = as_comparable(legacy_numeric(raw, limits));
            assert_eq!(actual, expected, "raw={raw:?}");
        }
    }
}

#[test]
fn parallel_back_pointer_and_trailing_analysis_match_serial() {
    let mut entities = Vec::with_capacity(4300);
    entities.push(OwnedTestEntity {
        entity_type: 406,
        form: 15,
        label: "NAME".into(),
        status: "00010000",
        parameters: "406,1,4HTEST;".into(),
    });
    for i in 1..4300 {
        entities.push(OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: format!("P{i}"),
            status: "00010000",
            parameters: "116,1,2,3,0,0,1,1;".into(),
        });
    }
    let bytes = owned_test_file(&entities);
    let scan = crate::card::scan(&bytes).unwrap();
    let (global, _) = crate::global::parse(&scan).unwrap();
    let (directory, quarantined_directory) =
        crate::test_support::with_service_context(&bytes, |ctx| {
            crate::directory::parse(&scan, global.global_table(), ctx)
        })
        .unwrap();
    let assembly =
        super::super::assemble(&scan, &directory, &quarantined_directory, &global).unwrap();
    assert_eq!(assembly.records.len(), 4300);

    let dir_map: std::collections::BTreeMap<u32, &crate::directory::DirectoryEntry> =
        directory.iter().map(|e| (e.sequence, e)).collect();
    let rec_map: std::collections::BTreeMap<u32, &super::ParameterRecord> = assembly
        .records
        .iter()
        .map(|r| (r.directory_sequence, r))
        .collect();
    for record in &assembly.records {
        let expected = super::super::analyze_trailing_pointer_groups_with_records_for_global_table(
            record,
            &dir_map,
            &rec_map,
            global.global_table(),
        );
        assert_eq!(
            assembly.trailing.analysis.get(&record.directory_sequence),
            Some(&expected)
        );
    }
    assert_eq!(
        assembly.trailing.property_owners.get(&1).map(Vec::len),
        Some(4299)
    );
}
