// SPDX-License-Identifier: Apache-2.0
//! Part 21 anchor, local-reference, and value-instance tests.

#![allow(clippy::default_trait_access)]

use super::{assert_exchange_refused, parse_exchange, parse_p21};
use crate::parse::Value;

#[test]
fn parser_accepts_external_instance_references_in_edition_three() {
    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<external>=#100;ENDSEC;REFERENCE;#100=<authored-resource.p21#root>;ENDSEC;DATA;#1=ITEM(<#external>);ENDSEC;",
    );

    assert!(diagnostics.is_empty());
    assert_eq!(exchange.references()[0].name.to_string(), "#100");
    assert_eq!(exchange.references()[0].uri, "authored-resource.p21#root");
    assert_eq!(exchange.anchors()[0].value, Value::Reference(100));
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![Value::Reference(100)]
    );
}

#[test]
fn standalone_relative_reference_has_no_implicit_transport_base() {
    let (exchange, diagnostics) =
        parse_p21(include_bytes!("data/er01_standalone_relative_uri.p21"));

    assert!(diagnostics.is_empty());
    assert_eq!(exchange.references()[0].uri, "parts/child.p21#target");
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![Value::Reference(10), Value::Reference(2)]
    );
    assert_eq!(
        exchange.records()[&4].partials[0].parameters.as_slice(),
        vec![
            Value::Reference(3),
            Value::String(b"parts/document.p21#target".to_vec().into()),
        ]
    );
}

#[test]
fn parser_resolves_local_entity_reference_anchors_before_schema_decoding() {
    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<shape>=#2;ENDSEC;REFERENCE;#10=<#shape>;ENDSEC;DATA;#1=ITEM(#10);#2=TARGET();ENDSEC;",
    );

    assert!(diagnostics.is_empty());
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![Value::Reference(2)]
    );
}

#[test]
fn parser_resolves_local_value_reference_anchors_and_nulls_invalid_targets() {
    let (exchange, diagnostics) = parse_exchange(
        "4;3",
        "ANCHOR;<length>=3.;<shape>=#2;ENDSEC;REFERENCE;@10=<#length>;@11=<#shape>;#12=<#missing>;#13=<external.step>;ENDSEC;DATA;#1=ITEM(@10,@11,#12,#13);#2=TARGET();ENDSEC;",
    );

    assert!(diagnostics.is_empty());
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![
            Value::Real(cadmpeg_ir::scalar::FiniteReal::new(3.0).expect("finite fixture")),
            Value::Omitted,
            Value::Omitted,
            Value::Omitted,
        ]
    );
}

#[test]
fn parser_checks_edition_three_syntax_before_local_reference_substitution() {
    assert_exchange_refused(
        "4;2",
        "ANCHOR;<length>=3.;ENDSEC;REFERENCE;@10=<#length>;ENDSEC;DATA;#1=ITEM(@10);ENDSEC;",
        "this implementation level forbids value instances",
    );
}

#[test]
fn parser_resolves_cyclic_local_references_to_null_values() {
    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<cycle>=#10;ENDSEC;REFERENCE;#10=<#cycle>;ENDSEC;DATA;#1=ITEM(#10);ENDSEC;",
    );

    assert!(diagnostics.is_empty());
    assert_eq!(exchange.anchors()[0].value, Value::Omitted);
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![Value::Omitted]
    );
}

/// The anchor values and the parameters of instance `#1` of an exchange with
/// the given ANCHOR entries and instance parameters.
fn resolved_anchors(anchors: &str, parameters: &str) -> (Vec<Value>, Vec<Value>) {
    let (exchange, _) = parse_exchange(
        "4;2",
        &format!("ANCHOR;{anchors}ENDSEC;DATA;#1=ITEM({parameters});ENDSEC;"),
    );
    (
        exchange
            .anchors()
            .iter()
            .map(|anchor| anchor.value.clone())
            .collect(),
        exchange.records()[&1].partials[0].parameters.to_vec(),
    )
}

#[test]
fn a_circular_anchor_that_nothing_names_is_null_and_the_exchange_is_read() {
    let (anchors, parameters) = resolved_anchors("<cycle>=<#cycle>;<good>=7;", "<#good>");
    assert_eq!(anchors, [Value::Omitted, Value::Integer(7)]);
    assert_eq!(parameters, [Value::Integer(7)]);
}

#[test]
fn each_circular_reference_between_anchors_is_null_in_every_order() {
    let a = "<a>=(<#b>,1);";
    let b = "<b>=(<#a>,2);";
    let outside = "<c>=(<#a>,<#b>);";
    let null_and = |value| Value::List(vec![Value::Omitted, Value::Integer(value)].into());
    let expected = [null_and(1), null_and(2)];
    for source in [[a, b, outside], [b, a, outside], [outside, b, a]] {
        let (_, parameters) = resolved_anchors(&source.concat(), "<#a>,<#b>,<#c>");
        assert_eq!(
            parameters,
            [
                expected[0].clone(),
                expected[1].clone(),
                Value::List(expected.to_vec().into()),
            ],
            "{source:?}"
        );
    }
}

#[test]
fn parser_requires_numeric_reference_left_hand_sides() {
    assert_exchange_refused(
        "4;2",
        "REFERENCE;<external>=<authored-resource.p21#root>;ENDSEC;DATA;#1=ITEM();ENDSEC;",
        "expected reference name",
    );
}

#[test]
fn parser_accepts_value_instances_and_express_constants_in_edition_three() {
    let (exchange, diagnostics) = parse_exchange(
        "4;3",
        "ANCHOR;<constant_entity>=#PI; <constant_value>=@E; <external_value>=@100;ENDSEC;REFERENCE;#200=<part.step#entity>;@100=<part.step#value>;ENDSEC;DATA;#1=ITEM(#PI,@E,@100,#200);ENDSEC;",
    );

    assert!(diagnostics.is_empty());
    assert_eq!(
        exchange
            .references()
            .iter()
            .map(|entry| entry.name.to_string())
            .collect::<Vec<_>>(),
        ["#200", "@100"]
    );
    assert_eq!(
        exchange.anchors()[0].value,
        Value::ConstantEntity("PI".into())
    );
    assert_eq!(
        exchange.anchors()[1].value,
        Value::ExpressValueConstant("E".into())
    );
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![
            Value::ConstantEntity("PI".into()),
            Value::ExpressValueConstant("E".into()),
            Value::ExternalReference(100),
            Value::Reference(200),
        ]
    );
}

#[test]
fn parser_retains_anchor_tags_and_resolves_their_references() {
    let (exchange, diagnostics) = parse_exchange(
        "4;3",
        "ANCHOR;<shape>=#1 {source:<part.step#shape>} {width:@100};ENDSEC;REFERENCE;@100=<part.step#width>;ENDSEC;DATA;#1=ITEM();ENDSEC;",
    );

    assert!(diagnostics.is_empty());
    assert_eq!(exchange.anchors()[0].name, "shape");
    assert_eq!(exchange.anchors()[0].tags.len(), 2);
    assert_eq!(exchange.anchors()[0].tags[0].name, "source");
    assert_eq!(
        exchange.anchors()[0].tags[0].value,
        Value::Resource("part.step#shape".into())
    );
    assert_eq!(exchange.anchors()[0].tags[1].name, "width");
    assert_eq!(
        exchange.anchors()[0].tags[1].value,
        Value::ExternalReference(100)
    );
}

#[test]
fn parser_enforces_anchor_name_and_item_grammar() {
    for (entry, message) in [
        ("<123>=1;", "anchor name must contain a non-digit character"),
        ("<>=1;", "anchor name must contain a non-digit character"),
        ("<a>=*;", "invalid anchor item"),
        ("<a>=TYPE(1);", "invalid anchor item"),
        ("<a>=1 {tag:TYPE(1)};", "invalid anchor tag item"),
    ] {
        assert_exchange_refused(
            "4;2",
            &format!("ANCHOR;{entry}ENDSEC;DATA;#1=ITEM();ENDSEC;"),
            message,
        );
    }

    parse_exchange("4;2", "ANCHOR;<a>=(1,(2));ENDSEC;DATA;#1=ITEM();ENDSEC;");
}

#[test]
fn parser_omits_unresolved_values_and_rejects_identity_collisions() {
    let (parsed, _) = parse_exchange("4;3", "DATA;#1=ITEM(@100);ENDSEC;");
    assert!(parsed.records().is_empty());
    assert!(parsed.given_up().iter().any(|statement| matches!(
        &statement.cause,
        crate::parse::GiveUpCause::Content(cadmpeg_ir::unknown::part::Cause::Unreadable, message)
            if message.contains("unresolved instance reference @100")
    )));

    assert_exchange_refused(
        "4;3",
        "REFERENCE;@100=<part.step#value>;ENDSEC;DATA;#100=ITEM();ENDSEC;",
        "external value instance collides with a DATA instance",
    );
}

#[test]
fn parser_rejects_edition_three_occurrences_in_historical_data() {
    assert_exchange_refused(
        "2;1",
        "DATA;#1=ITEM(#PI);ENDSEC;",
        "historical implementation levels forbid edition-3 occurrence names",
    );
}

#[test]
fn parser_resolves_anchor_before_repairing_omitted_entity_names() {
    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<line_name>='anchored line';ENDSEC;DATA;#1=CARTESIAN_POINT('',(0.,0.,0.));#2=DIRECTION('',(1.,0.,0.));#3=VECTOR('',#2,1.);#4=LINE(<#line_name>,#1,#3);ENDSEC;",
    );

    assert!(diagnostics
        .iter()
        .all(|diagnostic| diagnostic.kind != crate::parse::ParseDiagnosticKind::OmittedEntityName));
    assert_eq!(
        exchange.records()[&4].partials[0].parameters.as_slice(),
        vec![
            Value::String(b"anchored line".to_vec().into()),
            Value::Reference(1),
            Value::Reference(3),
        ]
    );
}

#[test]
fn parser_resolves_anchor_and_reference_chain_before_name_recovery() {
    let (exchange, diagnostics) = parse_exchange(
        "4;3",
        "ANCHOR;<named>='anchored line';<number>=2.;ENDSEC;REFERENCE;@10=<#named>;@11=<#number>;@12=<#missing>;ENDSEC;DATA;#1=LINE('literal',#6,#7);#2=LINE(<#named>,#6,#7);#3=LINE(@10,#6,#7);#4=LINE(@11,#6,#7);#5=LINE(@12,#6,#7);#6=KNOWN();#7=KNOWN();ENDSEC;",
    );

    // The numeric anchor is not a name. The missing local anchor resolves to
    // an omitted value, which keeps its slot without a type diagnostic.
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].offset, exchange.records()[&4].span.start);
    assert!(diagnostics.iter().all(
        |diagnostic| diagnostic.kind == crate::parse::ParseDiagnosticKind::EntityNameUnreadable
    ));
    assert_eq!(
        exchange.records()[&1].partials[0].parameters[0],
        Value::String(b"literal".to_vec().into())
    );
    assert_eq!(
        exchange.records()[&2].partials[0].parameters[0],
        Value::String(b"anchored line".to_vec().into())
    );
    assert_eq!(
        exchange.records()[&3].partials[0].parameters[0],
        Value::String(b"anchored line".to_vec().into())
    );
    assert_eq!(
        exchange.records()[&4].partials[0].parameters[0],
        Value::Real(cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap())
    );
    assert_eq!(
        exchange.records()[&5].partials[0].parameters[0],
        Value::Omitted
    );
}

#[test]
fn local_fragment_resources_resolve_while_relative_resources_keep_their_identity() {
    let (exchange, diagnostics) = parse_exchange(
        "4;3",
        "ANCHOR;<first>=<#second>;<second>='local';<external>=<first>;ENDSEC;DATA;#1=ITEM(<#first>);ENDSEC;",
    );
    assert!(diagnostics.is_empty());
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        [Value::String(b"local".to_vec().into())]
    );
    assert_eq!(exchange.anchors()[2].value, Value::Resource("first".into()));
}
