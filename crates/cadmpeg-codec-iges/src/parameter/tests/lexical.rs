// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode;

use super::super::{tokenize, ParameterDefect, Token, TokenValue, TokenizeFailure};
use crate::card::write::FreeFormat;
use crate::global::{GlobalTable, NumericLimits};
use crate::loss::IgesLossCode;
use crate::test_support::test_cards::laid_out;
use crate::test_support::test_curves_and_surfaces::point_file_with_global;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_raw_parameters, OwnedTestEntity,
};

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
    let (tokens, _) = tokenize(b"116,0H,2,3,0;", &[64], b',', b';', GlobalTable::V5Later)
        .unwrap_or_else(|_| panic!("delimited zero-length Hollerith keeps later fields framed"));
    assert_eq!(
        tokens[1].value,
        TokenValue::Unreadable(ParameterDefect::HollerithCountZero)
    );
    assert_eq!(tokens[2].value, TokenValue::Integer(2));

    assert!(matches!(
        tokenize(b"116,0Hx,2,3,0;", &[64], b',', b';', GlobalTable::V5Later),
        Err(TokenizeFailure::Defect(
            ParameterDefect::HollerithCountZero,
            4
        ))
    ));

    let error = laid_out(FreeFormat::Parameter, b"116,0H;", (b',', b';')).unwrap_err();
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

        let result = decode(bytes);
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
    assert!(matches!(tokens[2].value, TokenValue::String(ref value) if ***value == b"abcd"));

    let mut header_crosses = b"116,".to_vec();
    header_crosses.extend(std::iter::repeat_n(b'0', 57));
    header_crosses.push(b'1');
    header_crosses.extend_from_slice(b",4Habcd,;");
    let (tokens, _) = tokenize(&header_crosses, &[64], b',', b';', GlobalTable::V5Later)
        .unwrap_or_else(|_| panic!("a split Hollerith header leaves later boundaries known"));
    assert!(matches!(
        tokens[2].value,
        TokenValue::Unreadable(ParameterDefect::HollerithHeaderCrossesCard)
    ));
}

#[test]
fn hollerith_string_bytes_follow_the_declared_dialect() {
    let bytes = b"116,3Ha\0c,2,3,0;";
    let (tokens, _) = tokenize(bytes, &[64], b',', b';', GlobalTable::V4_0)
        .unwrap_or_else(|_| panic!("IGES 4.0 permits ASCII control bytes in strings"));
    assert!(matches!(
        tokens[1].value,
        TokenValue::String(ref value) if ***value == b"a\0c"
    ));

    let (tokens, _) = tokenize(bytes, &[64], b',', b';', GlobalTable::V5Later)
        .unwrap_or_else(|_| panic!("a forbidden byte leaves later boundaries known"));
    assert!(matches!(
        tokens[1].value,
        TokenValue::Unreadable(ParameterDefect::HollerithForbiddenByte)
    ));
    assert!(matches!(tokens[2].value, TokenValue::Integer(2)));
}

#[test]
fn generated_parameter_layout_keeps_headers_and_numeric_delimiters_legal() {
    let mut payload = b"116,70H".to_vec();
    payload.extend(std::iter::repeat_n(b'x', 70));
    payload.extend_from_slice(b",1,;");
    let cards = laid_out(FreeFormat::Parameter, &payload, (b',', b';')).unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(&cards[0][4..7], b"70H");

    let mut numeric = b"116,".to_vec();
    numeric.extend(std::iter::repeat_n(b'0', 58));
    numeric.extend_from_slice(b",2,;");
    let cards = laid_out(FreeFormat::Parameter, &numeric, (b',', b';')).unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(&cards[1][..2], b"2,");
}

#[test]
fn a_split_numeric_parameter_is_quarantined_in_the_decode() {
    let mut x = String::with_capacity(60);
    x.extend(std::iter::repeat_n('0', 59));
    x.push('1');
    let result = decode(owned_test_file_with_raw_parameters(&[
        OwnedTestEntity::new(116, 0, "SPLIT", "00010000", format!("116,{x},2,3,0;")),
    ]));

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
fn parallel_back_pointer_and_trailing_analysis_match_serial() {
    let mut entities = Vec::with_capacity(4300);
    entities.push(OwnedTestEntity::new(
        406,
        15,
        "NAME",
        "00010000",
        "406,1,4HTEST;",
    ));
    for i in 1..4300 {
        entities.push(OwnedTestEntity::new(
            116,
            0,
            format!("P{i}"),
            "00010000",
            "116,1,2,3,0,0,1,1;",
        ));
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

#[test]
fn parameter_real_with_trailing_dot_after_exponent_recovers_with_loss() {
    let result = decode(owned_test_file(&[OwnedTestEntity::new(
        110,
        0,
        "LINE",
        "00000000",
        "110,1.E5.,0.0,0.0,0.0,1.0,0.0;",
    )]));
    assert_eq!(
        result.ir().geometry.curves.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    let line = result.ir().geometry.curves[0]
        .geometry
        .solved()
        .expect("solved line");
    let cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line) = line else {
        panic!("expected line curve");
    };
    assert!((line.origin().x - 100_000.0).abs() < 1e-6);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("1.E5.")),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn parameter_hollerith_header_crossing_card_keeps_other_fields() {
    let mut padding = String::new();
    padding.extend(std::iter::repeat_n('0', 55));
    let raw = format!("212,2,5,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,{padding}12HHELLO WORLD!;");
    let result = decode(owned_test_file_with_raw_parameters(&[
        OwnedTestEntity::new(212, 0, "NOTE", "00000100", raw),
    ]));
    assert_eq!(
        crate::test_support::code_count(result.report(), IgesLossCode::ParameterDataQuarantined),
        0,
        "{:#?}",
        result.report().losses
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::ParameterLiteralUnusable.kind()),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn parameter_hollerith_forbidden_byte_keeps_entity_and_other_fields() {
    let mut bytes = owned_test_file(&[OwnedTestEntity::new(
        406,
        15,
        "NAME",
        "00010000",
        "406,2,5HCafX!,5HWorld;",
    )]);
    let pos = bytes
        .windows(b"CafX!".len())
        .position(|w| w == b"CafX!")
        .expect("payload marker");
    bytes[pos + 3] = 0xE9;
    let result = decode(bytes);
    assert_eq!(
        crate::test_support::code_count(result.report(), IgesLossCode::ParameterDataQuarantined),
        0,
        "{:#?}",
        result.report().losses
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::ParameterLiteralUnusable.kind()),
        "{:#?}",
        result.report().losses
    );
}
