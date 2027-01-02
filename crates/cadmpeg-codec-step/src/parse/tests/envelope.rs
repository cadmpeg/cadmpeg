// SPDX-License-Identifier: Apache-2.0
//! Part 21 header, implementation-level, and envelope tests.

#![allow(clippy::default_trait_access)]

use std::io::Cursor;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};

use super::{
    assert_exchange_refused, assert_recovered_diagnostic, assert_refused, parse_exchange, parse_p21,
};
use crate::test_support::{p21_exchange, DETACHED_CMS};
use crate::StepCodec;

fn assert_unsupported_dialect(
    error: impl Into<cadmpeg_ir::DecodeFailure>,
    expected_id: &str,
    expected_message: &str,
) {
    let error = error.into();
    let cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::UnsupportedDialect {
        dialects,
        message,
        ..
    }) = error
    else {
        panic!("expected a typed STEP dialect refusal, found {error:?}");
    };
    assert_eq!(dialects.primary().dialect().as_str(), expected_id);
    assert_eq!(
        dialects.primary().admission(),
        &cadmpeg_core::dialect::Admission::Refused
    );
    assert_eq!(message, expected_message);
}

#[test]
fn parser_enforces_the_part21_header_contract() {
    for (source, message) in [
        (
            "ISO-10303-21;HEADER;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "FILE_SCHEMA",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(());ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "FILE_SCHEMA",
        ),
    ] {
        assert_refused(source, message);
    }

    for schemas in ["'AP242','ap242'", "'AP242','AP24\\X\\32'"] {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(({schemas}));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (parsed, diagnostics) = parse_p21(source.as_bytes());
        assert_eq!(parsed.schema_identifiers().count(), 1);
        assert!(diagnostics.iter().any(|item| {
            item.kind == crate::parse::ParseDiagnosticKind::HeaderMetadataNoncanonical
                && item.message.contains("FILE_SCHEMA")
        }));
    }
}

fn header_with_timestamp(timestamp: &str) -> String {
    format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('name','{timestamp}',('author'),('organization'),'preprocessor','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;"
    )
}

fn timestamp_diagnostic(timestamp: &str) -> bool {
    let (_, diagnostics) = crate::test_support::with_service_context(
        header_with_timestamp(timestamp).as_bytes(),
        crate::parse::parse_inner,
    )
    .expect("header parses");
    diagnostics.iter().any(|diagnostic| {
        diagnostic.kind == crate::parse::ParseDiagnosticKind::HeaderMetadataNoncanonical
            && diagnostic.message.contains("timestamp")
    })
}

#[test]
fn hour_24_is_only_midnight_and_second_60_is_not_a_second() {
    assert!(!timestamp_diagnostic("2026-02-28T24:00:00"));
    assert!(!timestamp_diagnostic("2026-02-28T24:00:00.000"));
    assert!(!timestamp_diagnostic("2026-02-28T23:59:59.5"));
    assert!(timestamp_diagnostic("2026-02-28T24:00:00.5"));
    assert!(timestamp_diagnostic("2026-02-28T24:00:00.0001"));
    assert!(timestamp_diagnostic("2026-02-28T12:00:60"));
    assert!(timestamp_diagnostic("2026-02-28T23:59:60"));
}

#[test]
fn parser_validates_header_string_bounds_timestamps_and_schema_identifiers() {
    fn source(file_name: &str, schema: &str, extra: &str) -> String {
        format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME({file_name});FILE_SCHEMA(({schema}));{extra}ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;"
        )
    }

    let valid = source(
        "'name','2026-02-28T23:59:59.123+02:30',('author'),('organization'),'preprocessor','',''",
        "'AP242 { 1 0 10303 442 3 1 4 }'",
        "SCHEMA_POPULATION((('part.step','2026-02-28T00:00:00Z','YWJjZA==')));",
    );
    crate::test_support::with_service_context(valid.as_bytes(), crate::parse::parse_inner)
        .expect("valid header metadata");

    let schema_oid = source(
        "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
        "' AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 1 1 5 4 } '",
        "",
    );
    crate::test_support::with_service_context(schema_oid.as_bytes(), crate::parse::parse_inner)
        .expect("schema object identifier");

    let named_schema_oid = source(
        "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
        "' AUTOMOTIVE_DESIGN_CC2 { iso standard 10303 part(214) version(1) } '",
        "",
    );
    crate::test_support::with_service_context(
        named_schema_oid.as_bytes(),
        crate::parse::parse_inner,
    )
    .expect("named schema object identifier");

    let invalid = [
        source(
            "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP242 { 1 invalid_ }'",
            "",
        ),
        source(
            "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP242 { }'",
            "",
        ),
        source(
            "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP242 { 1 }'",
            "",
        ),
        source(
            "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP242 { 01 0 }'",
            "",
        ),
        source(
            "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP-242'",
            "",
        ),
    ];
    for source in invalid {
        assert_refused(&source, "FILE_SCHEMA");
    }

    for source in [
        source(
            "'name','2026-02-30T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP242'",
            "",
        ),
        source(
            "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
            "'AP242'",
            "SCHEMA_POPULATION((('part.step','2026-02-28T00:00:00Z','not*base64')));",
        ),
    ] {
        let (_, diagnostics) =
            crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
                .expect("recover header metadata");
        assert!(!diagnostics.is_empty());
    }

    let long_description = "x".repeat(257);
    let long_description_source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('{long_description}'),'4;2');FILE_NAME('name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;"
    );
    let (_, diagnostics) = crate::test_support::with_service_context(
        long_description_source.as_bytes(),
        crate::parse::parse_inner,
    )
    .expect("recover long description");
    assert!(!diagnostics.is_empty());

    let long_schema = "A".repeat(1025);
    let long_schema_source = source(
        "'name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','',''",
        &format!("'{long_schema}'"),
        "",
    );
    assert_refused(&long_schema_source, "FILE_SCHEMA");

    let malformed_data_schema = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('main',('AP242 { 1 invalid }'));#1=ITEM();ENDSEC;END-ISO-10303-21;";
    assert_refused(malformed_data_schema, "DATA section schema");
}

#[test]
fn parser_selects_usable_schema_identifiers() {
    let cases = [
        ("' AP242 ','AP242'", "'AP242'", "trimmed duplicate"),
        ("'9AP242'", "'9AP242'", "leading digit"),
        ("'_AP242'", "'_AP242'", "leading underscore"),
        (
            "'AP242 { 1 0 10303 442 invalid_ 1 4 }'",
            "'AP242'",
            "unparseable OID component",
        ),
        (
            "'AP242 { 1 0 10303 442 -01 1 4 }'",
            "'AP242'",
            "negative OID component with a leading zero",
        ),
    ];
    let mut admitted = Vec::new();
    for (schema, data_schema, description) in cases {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(({schema}));ENDSEC;DATA('main',({data_schema}));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        match crate::test_support::with_service_context(
            source.as_bytes(),
            crate::parse::parse_inner,
        ) {
            Ok(_) => admitted.push(description),
            Err(error) => assert!(
                matches!(
                    error,
                    crate::parse::ParseError::Syntax { ref message, .. }
                        if message.contains("FILE_SCHEMA")
                ),
                "{description}: unexpected error: {error:?}"
            ),
        }
    }
    assert_eq!(admitted, ["trimmed duplicate"]);
}

#[test]
fn parser_recovers_every_out_of_range_schema_object_identifier_component() {
    let cases = [
        ("AP242 { -1 40 }", Some("-1")),
        ("AP242 { 1 40 }", Some("40")),
        ("AP242 { 3 1 }", Some("3")),
        ("AP242 { 0 40 }", Some("40")),
        ("AP242 { iso 40 }", Some("40")),
        ("AP242 { 1 part(214) }", Some("part(214)")),
        ("AP242 { foo 40 }", Some("foo")),
        ("AP242 { iSo 40 }", Some("iSo")),
        ("AP242 { 1 39 }", None),
        ("AP242 { 2 40 }", None),
        ("AP242 { iso 39 }", None),
        ("AP242 { iso standard 10303 part(214) version(1) }", None),
        ("AP242 { 1 0 10303 442 3 1 4 }", None),
        ("AP242", None),
    ];
    for (identifier, component) in cases {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('{identifier}'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (_, diagnostics) =
            crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
                .unwrap_or_else(|error| panic!("{identifier} is admissible: {error}"));
        match component {
            None => assert!(diagnostics.is_empty(), "{identifier}: {diagnostics:?}"),
            Some(component) => {
                assert_eq!(diagnostics.len(), 1, "{identifier}: {diagnostics:?}");
                assert_eq!(
                    diagnostics[0].kind,
                    crate::parse::ParseDiagnosticKind::SchemaObjectIdentifierOutOfRange,
                    "{identifier}"
                );
                assert!(
                    diagnostics[0].message.contains("AP242")
                        && diagnostics[0].message.contains(component),
                    "{identifier}: {}",
                    diagnostics[0].message
                );
            }
        }
    }
}

#[test]
fn parser_admits_the_ap214_committee_draft_identifier() {
    let identifier = "AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 -1 1 5 4 }";
    let source = format!("ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('{identifier}'));ENDSEC;DATA('main',('{identifier}'));#1=ITEM();ENDSEC;END-ISO-10303-21;");
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
            .expect("the committee draft names a schema");
    assert!(diagnostics.is_empty());
    assert_eq!(
        exchange.schema_identifiers().collect::<Vec<_>>(),
        [identifier]
    );
}

#[test]
fn parser_does_not_admit_a_recovered_object_identifier_as_an_identifier() {
    for identifier in [
        "AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 -2 1 5 4 }",
        "AUTOMOTIVE_DESIGN_CC2 { 3 40 }",
        "AUTOMOTIVE_DESIGN_CC2 { foo 40 }",
    ] {
        let header = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('{identifier}'));"
        );

        let data_by_identifier = format!(
            "{header}ENDSEC;DATA('main',('{identifier}'));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let error = crate::test_support::with_service_context(
            data_by_identifier.as_bytes(),
            crate::parse::parse_inner,
        )
        .expect_err("the object identifier is not an admitted DATA section schema");
        assert!(
            matches!(
                error,
                crate::parse::ParseError::Syntax { ref message, .. }
                    if message.contains("DATA") && message.contains("FILE_SCHEMA")
            ),
            "{identifier}: unexpected error: {error:?}"
        );

        let population_by_identifier = format!(
            "{header}FILE_POPULATION('{identifier}','INCLUDE_ALL_COMPATIBLE',('main'));ENDSEC;DATA('main',('AUTOMOTIVE_DESIGN_CC2'));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (_, diagnostics) = crate::test_support::with_service_context(
            population_by_identifier.as_bytes(),
            crate::parse::parse_inner,
        )
        .expect("recover population metadata");
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.kind == crate::parse::ParseDiagnosticKind::HeaderMetadataNoncanonical
                && diagnostic.message.contains("FILE_POPULATION")
        }));

        let by_name = format!(
            "{header}FILE_POPULATION('AUTOMOTIVE_DESIGN_CC2','INCLUDE_ALL_COMPATIBLE',('main'));ENDSEC;DATA('main',('AUTOMOTIVE_DESIGN_CC2'));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (_, diagnostics) = crate::test_support::with_service_context(
            by_name.as_bytes(),
            crate::parse::parse_inner,
        )
        .unwrap_or_else(|error| panic!("{identifier} keeps its schema name: {error}"));
        assert_eq!(diagnostics.len(), 1, "{identifier}");
        assert_eq!(
            diagnostics[0].kind,
            crate::parse::ParseDiagnosticKind::SchemaObjectIdentifierOutOfRange,
            "{identifier}"
        );
    }
}

#[test]
fn parser_retains_unset_file_name_tail_metadata() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'',$,$);FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let (exchange, _) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("unset producer metadata");
    assert!(matches!(
        exchange.header()[1].parameters[6],
        crate::parse::Value::Omitted
    ));
}

#[test]
fn parser_allows_an_empty_data_population_in_edition_three() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;END-ISO-10303-21;";
    let (_, diagnostics) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("edition three permits no DATA section");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn parser_enforces_legacy_implementation_level_restrictions() {
    for (level, body, message) in [
        (
            "2;1",
            "",
            "historical implementation levels require one DATA section",
        ),
        (
            "2;1",
            "DATA('section');#1=ITEM();ENDSEC;",
            "2;1 forbids DATA section parameters",
        ),
        (
            "3;2",
            "",
            "historical implementation levels require one DATA section",
        ),
    ] {
        assert_exchange_refused(level, body, message);
    }
    for (level, message) in [
        ("2;1", "2;1 forbids SIGNATURE sections"),
        ("3;1", "3;1 forbids SIGNATURE sections"),
        ("4;1", "4;1 forbids SIGNATURE sections"),
    ] {
        let source = format!(
            "{}SIGNATURE;{DETACHED_CMS} ENDSEC;",
            p21_exchange(level, "DATA;#1=ITEM();ENDSEC;")
        );
        assert_recovered_diagnostic(&source, message);
    }
    for (level, message) in [
        ("2;1", "2;1 forbids ANCHOR and REFERENCE sections"),
        ("3;1", "3;1 forbids ANCHOR and REFERENCE sections"),
    ] {
        assert_recovered_diagnostic(
            &p21_exchange(level, "ANCHOR;ENDSEC;DATA;#1=ITEM();ENDSEC;"),
            message,
        );
    }
}

#[test]
fn unknown_implementation_level_uses_the_retained_substitution_for_later_sections() {
    let (exchange, diagnostics) =
        parse_exchange("1;1", "ANCHOR;<item>=#1;ENDSEC;DATA;#1=ITEM();ENDSEC;");
    assert_eq!(exchange.implementation_level(), "1;1");
    assert_eq!(exchange.anchors().len(), 1);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].kind,
        crate::parse::ParseDiagnosticKind::ImplementationLevelUnverified
    );
}

#[test]
fn parser_accepts_historical_implementation_level_spellings() {
    for level in ["1", "2", "2;1", "2;2", "3;1", "3;2"] {
        let (_, diagnostics) = parse_exchange(level, "DATA;#1=ITEM();ENDSEC;");
        assert!(diagnostics.is_empty(), "{level}: {diagnostics:?}");
    }
}

#[test]
fn parser_enforces_edition_three_conformance_classes() {
    assert_recovered_diagnostic(
        &p21_exchange("4;1", "ANCHOR;<item>=#1;ENDSEC;DATA;#1=ITEM();ENDSEC;"),
        "4;1 forbids ANCHOR and REFERENCE sections",
    );
    for (level, body, message) in [
        (
            "4;2",
            "REFERENCE;@10=<part.step#value>;ENDSEC;DATA;#1=ITEM(@10);ENDSEC;",
            "this implementation level forbids value instances and EXPRESS constants",
        ),
        (
            "4;2",
            "DATA;#1=ITEM(#PI);ENDSEC;",
            "this implementation level forbids value instances and EXPRESS constants",
        ),
    ] {
        assert_recovered_diagnostic(&p21_exchange(level, body), message);
    }

    parse_exchange(
        "4;3",
        "REFERENCE;@10=<part.step#value>;ENDSEC;DATA;#1=ITEM(@10,#PI);ENDSEC;",
    );
}

#[test]
fn parser_allows_multiple_schema_identifiers_at_legacy_level() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('CONFIG_CONTROL_DESIGN','GEOMETRIC_VALIDATION_PROPERTIES_MIM'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    crate::test_support::with_service_context(source, crate::parse::parse_inner)
        .expect("2;1 permits multiple schema identifiers");
}

#[test]
fn parser_validates_optional_header_entities_and_data_section_targets() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));SCHEMA_POPULATION((('part.step',$,$)));FILE_POPULATION('AP242','INCLUDE_ALL_COMPATIBLE',('main'));SECTION_LANGUAGE('main','eng');SECTION_CONTEXT('main',('design'));!VENDOR(('metadata'));ENDSEC;DATA('main',('AP242'));#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let (exchange, _) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("valid optional header entities");
    assert_eq!(
        exchange
            .records()
            .iter()
            .filter(|(_, record)| exchange.data()[0].span.contains(&record.span.start))
            .map(|(&id, _)| id)
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(exchange.header()[7].name, "!VENDOR");

    let invalid = [
        ("SCHEMA_POPULATION((('part.step',$)));", "SCHEMA_POPULATION"),
        (
            "FILE_POPULATION('AP214','INCLUDE_ALL_COMPATIBLE',('main'));",
            "FILE_POPULATION",
        ),
        ("SECTION_LANGUAGE('missing','eng');", "DATA"),
        ("SECTION_LANGUAGE('main','english');", "SECTION_LANGUAGE"),
        (
            "!VENDOR(('metadata'));SECTION_CONTEXT('main',('design'));",
            "HEADER",
        ),
    ];
    for (extra, keyword) in invalid {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));{extra}ENDSEC;DATA('main',('AP242'));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (_, diagnostics) =
            crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
                .expect("recover header metadata");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.kind == crate::parse::ParseDiagnosticKind::HeaderMetadataNoncanonical
                    && diagnostic.message.contains(keyword)
            }),
            "expected HeaderMetadataNoncanonical containing {keyword:?}, got {diagnostics:?}"
        );
    }

    let legacy = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));SCHEMA_POPULATION((('part.step',$,$)));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    crate::test_support::with_service_context(legacy, crate::parse::parse_inner)
        .expect("2;1 permits SCHEMA_POPULATION");
}

#[test]
fn parser_enforces_data_section_parameter_shape_and_multiplicity() {
    for (body, keyword) in [
        ("DATA;#1=ITEM();ENDSEC;DATA;#2=ITEM();ENDSEC;", "DATA"),
        (
            "DATA;#1=ITEM();ENDSEC;DATA('section',('AP242'));#2=ITEM();ENDSEC;",
            "DATA",
        ),
        (
            "DATA('section',('AP242'));#1=ITEM();ENDSEC;DATA('section',('AP242'));#2=ITEM();ENDSEC;",
            "DATA",
        ),
        ("DATA('section');#1=ITEM();ENDSEC;", "DATA"),
        ("DATA('section',('AP214'));#1=ITEM();ENDSEC;", "FILE_SCHEMA"),
    ] {
        assert_exchange_refused("4;1", body, keyword);
    }
    assert_refused(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242','AP214'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
        "FILE_SCHEMA",
    );

    let (exchange, _) = parse_p21(
        b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242','AP214'));ENDSEC;DATA('section-1',('AP242'));#1=ITEM();ENDSEC;DATA('section-2',('AP214'));#2=ITEM();ENDSEC;END-ISO-10303-21;",
    );
    assert_eq!(exchange.data().len(), 2);
}

#[test]
fn codec_uses_the_first_schema_identifier_for_dialect_selection() {
    let cases = [
        (
            "'AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }','AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }'",
            "dialect step:ap242-e1",
        ),
        (
            "'AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 14 1 4 }'",
            "dialect step:unknown",
        ),
        (
            "'AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { iso standard 10303 part(442) version(3) }'",
            "dialect step:unknown",
        ),
        (
            "'OTHER_SCHEMA { 1 0 10303 442 4 1 4 }'",
            "dialect step:unknown",
        ),
        (
            "'ap242_managed_model_based_3d_engineering_mim_lf { 1 0 10303 442 4 1 4 }'",
            "dialect step:ap242-e3",
        ),
    ];

    for (identifiers, expected_dialect) in cases {
        let first_identifier = identifiers.split(',').next().expect("first schema");
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(({identifiers}));ENDSEC;DATA('section',({first_identifier}));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let summary = StepCodec::default()
            .inspect(
                &mut Cursor::new(source.as_bytes()),
                &InspectOptions::default(),
            )
            .expect("inspect schema identifiers");
        assert!(
            summary
                .notes
                .iter()
                .any(|note| note.ends_with(expected_dialect)),
            "expected {expected_dialect} in {:?}",
            summary.notes
        );
    }
}

#[test]
fn codec_refuses_out_of_envelope_encodings_by_name() {
    let codec = StepCodec::default();
    let cases: &[(&[u8], &str, &str)] = &[
        (
            b"\x89HDF\r\n\x1a\ncontent",
            "step:part26-hdf5",
            "STEP Part 26 binary/HDF5 encoding",
        ),
        (
            b"<?xml version='1.0'?><iso_10303_28/>",
            "step:part28-xml",
            "STEP Part 28 XML encoding",
        ),
        (
            include_bytes!("data/ce03_part28_ap242.xml").as_slice(),
            "step:part28-xml",
            "STEP Part 28 XML encoding",
        ),
        (
            include_bytes!("data/ce03_part28_ap238_step_tools.xml").as_slice(),
            "step:part28-xml",
            "STEP Part 28 XML encoding",
        ),
        (
            include_bytes!("data/ce03_part28_configured_uos.xml").as_slice(),
            "step:part28-xml",
            "STEP Part 28 XML encoding",
        ),
    ];
    for &(bytes, dialect, reason) in cases {
        let error = codec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap_err();
        assert_unsupported_dialect(error, dialect, reason);
    }
    assert_eq!(
        cadmpeg_test_support::detection::confidence(
            &codec,
            b"<?xml version='1.0'?><iso_10303_28/>"
        ),
        Confidence::Medium
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, b"\x89HDF\r\n\x1a\ncontent"),
        Confidence::Medium
    );
    let mut hdf5_user_block = vec![0u8; 512];
    hdf5_user_block.extend_from_slice(b"\x89HDF\r\n\x1a\nGeometry_encoding");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, &hdf5_user_block),
        Confidence::Medium
    );
    let error = codec
        .decode(&mut Cursor::new(hdf5_user_block), &DecodeOptions::default())
        .expect_err("Part 26 refusal");
    assert_unsupported_dialect(
        error,
        "step:part26-hdf5",
        "STEP Part 26 binary/HDF5 encoding",
    );
    let mut invalid_hdf5_offset = vec![0u8; 256];
    invalid_hdf5_offset.extend_from_slice(b"\x89HDF\r\n\x1a\nGeometry_encoding");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, &invalid_hdf5_offset),
        Confidence::No
    );
    assert!(matches!(
        codec.decode(
            &mut Cursor::new(invalid_hdf5_offset),
            &DecodeOptions::default()
        ),
        Err(cadmpeg_ir::DecodeFailure::Codec(
            cadmpeg_core::CodecError::WrongFormat(message)
        ))
            if message == "missing ISO-10303-21 magic"
    ));
    assert_eq!(
        cadmpeg_test_support::detection::confidence(
            &codec,
            include_bytes!("data/ce03_part28_ap242.xml")
        ),
        Confidence::Medium
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(
            &codec,
            include_bytes!("data/ce03_part28_ap238_step_tools.xml")
        ),
        Confidence::Medium
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(
            &codec,
            include_bytes!("data/ce03_part28_configured_uos.xml")
        ),
        Confidence::Medium
    );
    let canonical = include_bytes!("data/bm01_ap242_bo_model_ed2.stpx");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, canonical),
        Confidence::Medium
    );
    let decoded = codec
        .decode(&mut Cursor::new(canonical), &DecodeOptions::default())
        .expect("BO-Model XML decodes");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source meta")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:ap242-bo-model-xml"
    );

    let lookalike = include_bytes!("data/bm01_ap242_bo_model_wrong_namespace.stpx");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, lookalike),
        Confidence::No
    );
    assert!(matches!(
        codec.decode(&mut Cursor::new(lookalike), &DecodeOptions::default()),
        Err(cadmpeg_ir::DecodeFailure::Codec(
            cadmpeg_core::CodecError::WrongFormat(_)
        ))
    ));
}

#[test]
fn bo_model_detection_requires_root_namespace_binding() {
    let codec = StepCodec::default();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(
            &codec,
            include_bytes!("data/bm01_ap242_bo_model_ed2.stpx")
        ),
        Confidence::Medium
    );

    let false_positives: &[&[u8]] = &[
        b"<?xml version='1.0'?><note>business_object_model</note>",
        b"<?xml version='1.0'?><!-- ap242_bo_model --><note/>",
        b"<?xml version='1.0'?><note marker='http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model'/>",
        b"<?xml version='1.0'?><note><child xmlns:n0='http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model'/></note>",
    ];
    for xml in false_positives {
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&codec, xml),
            Confidence::No
        );
        assert!(matches!(
            codec.decode(&mut Cursor::new(xml), &DecodeOptions::default()),
            Err(cadmpeg_ir::DecodeFailure::Codec(
                cadmpeg_core::CodecError::WrongFormat(_)
            ))
        ));
    }
}

#[test]
fn a_domain_model_document_of_each_published_edition_decodes_and_classifies() {
    let codec = StepCodec::default();
    for namespace in [
        "http://standards.iso.org/iso/ts/10303/-4442/-ed-1/tech/xml-schema/domain_model",
        "http://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model",
        "https://standards.iso.org/iso/ts/10303/-4442/ed-4/tech/xml-schema/domain_model",
        "https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model",
    ] {
        for document in [
            format!("<?xml version='1.0' encoding='UTF-8'?>\n<n0:Uos xmlns:n0=\"{namespace}\"></n0:Uos>"),
            format!("<Uos xmlns='{namespace}'/>"),
        ] {
            assert_eq!(
                cadmpeg_test_support::detection::confidence(&codec, document.as_bytes()),
                Confidence::Medium
            );
            let decoded = codec
                .decode(&mut Cursor::new(document), &DecodeOptions::default())
                .expect("Domain Model XML decodes");
            let source = decoded.ir().source.as_ref().expect("source meta");
            assert_eq!(
                source.dialects().expect("dialects").primary().dialect().as_str(),
                "step:ap242-domain-model-xml"
            );
            assert_eq!(
                source.attributes.get("xml_root_namespace").map(String::as_str),
                Some(namespace)
            );
        }
        for lookalike in [
            format!("<note xmlns='{namespace}'/>"),
            format!("<Uos schema='{namespace}'/>"),
            format!("<note><Uos xmlns='{namespace}'/></note>"),
            format!("<Uos xmlns='{namespace}/other'/>"),
        ] {
            assert_eq!(
                cadmpeg_test_support::detection::confidence(&codec, lookalike.as_bytes()),
                Confidence::No,
                "{lookalike}"
            );
        }
    }
}

#[test]
fn codec_refuses_schema_marked_part26_hdf5_population() {
    let encoded = include_bytes!("data/ce05_part26_population.h5.b64")
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    let bytes = STANDARD.decode(encoded).expect("Part 26 HDF5 witness");
    assert!(bytes.starts_with(b"\x89HDF\r\n\x1a\n"));
    for marker in [
        "Geometry_encoding",
        "Geometry_population",
        "iso_10303_26_schema",
        "iso_10303-26_data",
        "iso_10303_26_data_set_names",
        "set_unset_bitmap",
        "Entity-Instance-Identifier",
        "_HDF_INSTANCE_REFERENCE_HANDLE_",
        "_HDF5_dataset_index_",
        "_HDF5_instance_index_",
        "select_bitmap",
        "Aggr-properties-1",
    ] {
        assert!(
            bytes
                .windows(marker.len())
                .any(|window| window == marker.as_bytes()),
            "Part 26 witness is missing {marker}"
        );
    }

    let codec = StepCodec::default();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, &bytes),
        Confidence::Medium
    );
    let error = codec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect_err("Part 26 refusal");
    assert_unsupported_dialect(
        error,
        "step:part26-hdf5",
        "STEP Part 26 binary/HDF5 encoding",
    );
}

#[test]
fn bo_model_does_not_compose_with_explicit_part21_file_reference() {
    let codec = StepCodec::default();
    let part21 = include_bytes!("data/bm02_part21_base.p21");

    let result = codec
        .decode(&mut Cursor::new(part21), &DecodeOptions::default())
        .expect("decode the Part 21 side of the pair");
    assert_eq!(result.ir().model.product_definitions.len(), 1);
    assert_eq!(
        result.ir().model.product_definitions[0]
            .source_name
            .as_deref(),
        Some("P21 value")
    );
    assert_eq!(
        result.ir().model.product_definitions[0].label.as_deref(),
        Some("P21 value")
    );
    assert_eq!(
        result.ir().model.product_definitions[0]
            .part_number
            .as_deref(),
        Some("P21_PRODUCT")
    );
    assert!(!result
        .report()
        .notes
        .iter()
        .any(|note| note.contains("bm02-model")));

    for (xml, value) in [
        (
            include_bytes!("data/bm02_bo_model_resource.stpx").as_slice(),
            "XML value",
        ),
        (
            include_bytes!("data/bm02_bo_model_conflicting_value.stpx").as_slice(),
            "XML override",
        ),
    ] {
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&codec, xml),
            Confidence::Medium
        );
        assert!(xml
            .windows(b"ExternalItem".len())
            .any(|window| { window == b"ExternalItem" }));
        assert!(xml
            .windows(b"bm02-model.p21".len())
            .any(|window| { window == b"bm02-model.p21" }));
        assert!(xml
            .windows(b"P21_PRODUCT".len())
            .any(|window| { window == b"P21_PRODUCT" }));
        assert!(xml
            .windows(value.len())
            .any(|window| window == value.as_bytes()));
        let decoded = codec
            .decode(&mut Cursor::new(xml), &DecodeOptions::default())
            .expect("BO-Model XML decodes independently");
        assert_eq!(
            decoded
                .ir()
                .source
                .as_ref()
                .expect("source meta")
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            "step:ap242-bo-model-xml"
        );
        assert_eq!(
            decoded.ir().model.product_definitions.len(),
            1,
            "BO-Model XML with no PartView keeps its Part metadata"
        );
        assert_eq!(
            decoded.ir().model.product_definitions[0]
                .part_number
                .as_deref(),
            Some("P21_PRODUCT")
        );
        assert_eq!(
            decoded.ir().model.product_definitions[0]
                .source_name
                .as_deref(),
            Some(value)
        );
    }
}

#[test]
fn detects_step_xml_after_doctype_with_declarations() {
    let codec = StepCodec::default();
    let part28 = b"<?xml version='1.0'?>\n\
        <!DOCTYPE iso_10303_28 [\n\
          <!ENTITY m \"1\">\n\
          <!ENTITY q \"] >\">\n\
          <!-- ]> -->\n\
          <?pi ]> ?>\n\
        ]>\n\
        <iso_10303_28/>\n";
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, part28),
        Confidence::Medium
    );
    let error = codec
        .decode(
            &mut Cursor::new(part28.as_slice()),
            &DecodeOptions::default(),
        )
        .expect_err("Part 28 XML with DOCTYPE declarations is refused by dialect");
    assert_unsupported_dialect(error, "step:part28-xml", "STEP Part 28 XML encoding");

    let ap242_bo_model = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <!DOCTYPE Uos [\n\
          <!ENTITY m \"1\">\n\
          <!-- ]> -->\n\
        ]>\n\
        <Uos xmlns=\"http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model\"/>\n";
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, ap242_bo_model),
        Confidence::Medium
    );
    assert!(crate::encodings::is_ap242_bo_model_xml(ap242_bo_model));

    let ap242_domain_model = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <!DOCTYPE Uos [ <!ENTITY m ']>'> ]>\n\
        <Uos xmlns=\"https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model\"/>\n";
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, ap242_domain_model),
        Confidence::Medium
    );
    assert!(crate::encodings::is_ap242_domain_model_xml(
        ap242_domain_model
    ));
}
