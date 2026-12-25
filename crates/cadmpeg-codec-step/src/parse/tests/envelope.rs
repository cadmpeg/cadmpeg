// SPDX-License-Identifier: Apache-2.0
//! Part 21 header, implementation-level, and envelope tests.

#![allow(clippy::default_trait_access)]

use std::io::Cursor;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};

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

/// Fail unless the parse refuses `source` with an error that states `message`.
#[track_caller]
fn assert_refused(source: &str, message: &str) {
    let error =
        crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
            .expect_err(source);
    assert!(
        error.to_string().contains(message),
        "expected {message:?}, got {error}"
    );
}

#[test]
fn parser_enforces_the_part21_header_contract() {
    let cases = [
        (
            "ISO-10303-21;HEADER;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "HEADER has no FILE_SCHEMA",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242','ap242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "FILE_SCHEMA has invalid or duplicate schema identifiers",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242','AP24\\X\\32'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "FILE_SCHEMA has invalid or duplicate schema identifiers",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(());ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "FILE_SCHEMA has invalid or duplicate schema identifiers",
        ),
    ];

    for (source, message) in cases {
        if source.contains("'AP242','ap242'") || source.contains("'AP242','AP24\\X\\32'") {
            let (parsed, diagnostics) = crate::test_support::with_service_context(
                source.as_bytes(),
                crate::parse::parse_inner,
            )
            .expect("duplicate identifiers preserve one usable schema");
            assert_eq!(parsed.schema_identifiers().count(), 1);
            assert!(diagnostics
                .iter()
                .any(|item| item.message.contains("duplicate excluded")));
            continue;
        }
        assert_refused(source, message);
    }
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
        assert!(crate::test_support::with_service_context(
            source.as_bytes(),
            crate::parse::parse_inner
        )
        .is_err());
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
    assert!(crate::test_support::with_service_context(
        long_schema_source.as_bytes(),
        crate::parse::parse_inner
    )
    .is_err());

    let malformed_data_schema = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('name','2026-02-28T23:59:59',('author'),('organization'),'preprocessor','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('main',('AP242 { 1 invalid }'));#1=ITEM();ENDSEC;END-ISO-10303-21;";
    assert!(crate::test_support::with_service_context(
        malformed_data_schema.as_bytes(),
        crate::parse::parse_inner
    )
    .is_err());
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
                error
                    .to_string()
                    .contains("FILE_SCHEMA has no usable schema identifiers"),
                "{description}: unexpected error: {error}"
            ),
        }
    }
    assert_eq!(admitted, ["trimmed duplicate"]);
}

#[test]
fn parser_recovers_every_out_of_range_schema_object_identifier_component() {
    // A component outside the range that its position permits is recoverable,
    // and the diagnostic names the first such component in source order. The
    // root component states a root number as `0`, `1`, or `2`, or as a
    // registered ASN.1 identifier for one of those numbers; every other root
    // component is out of range. Under root `0` or `1` the second number is in
    // `0..=39`. Every other position permits every non-negative number. A root
    // component that states no root number constrains no second component.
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
        let expected = component.map_or_else(Vec::new, |component| {
            vec![format!(
                "FILE_SCHEMA identifier AP242 has an out-of-range object identifier component {component}; the object identifier is not admitted"
            )]
        });
        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.clone())
                .collect::<Vec<_>>(),
            expected,
            "{identifier}"
        );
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
    // Each identifier holds one out-of-range component: a negative number
    // after the root, a root number that is not `0`, `1`, or `2`, and a root
    // ASN.1 identifier that is not a registered root. All three take the one
    // disposition: the header keeps the schema name, charges one diagnostic,
    // and admits the identifier neither as a DATA section schema name nor as a
    // `FILE_POPULATION` governing schema.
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
            error
                .to_string()
                .contains("DATA section schema is not listed in FILE_SCHEMA"),
            "{identifier}: unexpected error: {error}"
        );

        let population_by_identifier = format!(
            "{header}FILE_POPULATION('{identifier}','INCLUDE_ALL_COMPATIBLE',('main'));ENDSEC;DATA('main',('AUTOMOTIVE_DESIGN_CC2'));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (_, diagnostics) = crate::test_support::with_service_context(
            population_by_identifier.as_bytes(),
            crate::parse::parse_inner,
        )
        .expect("recover population metadata");
        assert!(diagnostics.iter().any(|diagnostic| diagnostic
            .message
            .contains("FILE_POPULATION has invalid parameters")));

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
    crate::test_support::with_service_context(source, crate::parse::parse_inner)
        .expect("edition three permits no DATA section");
}

#[test]
fn parser_enforces_legacy_implementation_level_restrictions() {
    let cases = [
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;END-ISO-10303-21;",
            "historical implementation levels require one DATA section",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('section');#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "2;1 forbids DATA section parameters",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;ANCHOR;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "2;1 forbids ANCHOR and REFERENCE sections",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;SIGNATURE;YWJjZA==ENDSEC;",
            "2;1 forbids SIGNATURE sections",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'3;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;ANCHOR;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "3;1 forbids ANCHOR and REFERENCE sections",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'3;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;END-ISO-10303-21;",
            "historical implementation levels require one DATA section",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'3;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;SIGNATURE;YWJjZA==ENDSEC;",
            "3;1 forbids SIGNATURE sections",
        ),
    ];

    for (source, message) in cases {
        if message.contains("forbids ANCHOR and REFERENCE") {
            let (_, diagnostics) = crate::test_support::with_service_context(
                source.as_bytes(),
                crate::parse::parse_inner,
            )
            .expect("readable sections use the reported recovery grammar");
            assert!(diagnostics
                .iter()
                .any(|item| item.message.contains(message)));
            continue;
        }
        assert_refused(source, message);
    }
}

#[test]
fn unknown_implementation_level_uses_the_retained_substitution_for_later_sections() {
    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'1;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;ANCHOR;<item>=#1;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("the substituted 4;3 grammar admits ANCHOR");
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
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'{level}');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
            .expect("historical implementation level");
    }
}

#[test]
fn parser_enforces_edition_three_conformance_classes() {
    let cases = [
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;ANCHOR;<item>=#1;ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "4;1 forbids ANCHOR and REFERENCE sections",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;SIGNATURE;YWJjZA==ENDSEC;",
            "4;1 forbids SIGNATURE sections",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;REFERENCE;@10=<part.step#value>;ENDSEC;DATA;#1=ITEM(@10);ENDSEC;END-ISO-10303-21;",
            "this implementation level forbids value instances and EXPRESS constants",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM(#PI);ENDSEC;END-ISO-10303-21;",
            "this implementation level forbids value instances and EXPRESS constants",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'3;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM(<external>);ENDSEC;END-ISO-10303-21;",
            "resource values are only valid in edition-3 anchor items",
        ),
    ];

    for (source, message) in cases {
        if message.contains("forbids ANCHOR and REFERENCE") {
            let (_, diagnostics) = crate::test_support::with_service_context(
                source.as_bytes(),
                crate::parse::parse_inner,
            )
            .expect("readable sections use the reported recovery grammar");
            assert!(diagnostics
                .iter()
                .any(|item| item.message.contains(message)));
            continue;
        }
        assert_refused(source, message);
    }

    let class_three = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;3');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;REFERENCE;@10=<part.step#value>;ENDSEC;DATA;#1=ITEM(@10,#PI);ENDSEC;END-ISO-10303-21;";
    crate::test_support::with_service_context(class_three, crate::parse::parse_inner)
        .expect("class three value occurrences");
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
        (
            "SCHEMA_POPULATION((('part.step',$)));",
            "SCHEMA_POPULATION has invalid parameters",
        ),
        (
            "FILE_POPULATION('AP214','INCLUDE_ALL_COMPATIBLE',('main'));",
            "FILE_POPULATION has invalid parameters",
        ),
        (
            "SECTION_LANGUAGE('missing','eng');",
            "header section reference names an unknown DATA section",
        ),
        (
            "SECTION_LANGUAGE('main','english');",
            "SECTION_LANGUAGE has invalid parameters",
        ),
        (
            "!VENDOR(('metadata'));SECTION_CONTEXT('main',('design'));",
            "built-in HEADER entities must precede user-defined entities",
        ),
    ];
    for (extra, message) in invalid {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));{extra}ENDSEC;DATA('main',('AP242'));#1=ITEM();ENDSEC;END-ISO-10303-21;"
        );
        let (_, diagnostics) =
            crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
                .expect("recover header metadata");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains(message)),
            "expected {message:?}, got {diagnostics:?}"
        );
    }

    let legacy = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));SCHEMA_POPULATION((('part.step',$,$)));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
    crate::test_support::with_service_context(legacy, crate::parse::parse_inner)
        .expect("2;1 permits SCHEMA_POPULATION");
}

#[test]
fn parser_enforces_data_section_parameter_shape_and_multiplicity() {
    let cases = [
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;DATA;#2=ITEM();ENDSEC;END-ISO-10303-21;",
            "multiple DATA sections require section parameters",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;DATA('section',('AP242'));#2=ITEM();ENDSEC;END-ISO-10303-21;",
            "multiple DATA sections require section parameters",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('section',('AP242'));#1=ITEM();ENDSEC;DATA('section',('AP242'));#2=ITEM();ENDSEC;END-ISO-10303-21;",
            "DATA section names must be unique",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('section');#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "DATA section parameters must contain a name and one schema",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('section',('AP214'));#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "DATA section schema is not listed in FILE_SCHEMA",
        ),
        (
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242','AP214'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;",
            "an unnamed DATA section requires one FILE_SCHEMA identifier",
        ),
    ];

    for (source, message) in cases {
        assert_refused(source, message);
    }

    let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242','AP214'));ENDSEC;DATA('section-1',('AP242'));#1=ITEM();ENDSEC;DATA('section-2',('AP214'));#2=ITEM();ENDSEC;END-ISO-10303-21;";
    let (exchange, _) =
        crate::test_support::with_service_context(source, crate::parse::parse_inner)
            .expect("valid named DATA sections");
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
        (
            include_bytes!("data/bm01_ap242_bo_model_ed2.stpx").as_slice(),
            "step:ap242-bo-model-xml",
            "AP242 BO-Model XML sidecar",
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
        let error = codec
            .decode(&mut Cursor::new(xml), &DecodeOptions::default())
            .expect_err("BO-Model refusal");
        assert_unsupported_dialect(
            error,
            "step:ap242-bo-model-xml",
            "AP242 BO-Model XML sidecar",
        );
    }
}
