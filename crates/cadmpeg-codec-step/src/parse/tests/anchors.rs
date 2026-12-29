// SPDX-License-Identifier: Apache-2.0
//! Part 21 anchor, local-reference, and value-instance tests.

#![allow(clippy::default_trait_access)]

use super::{assert_recovered_diagnostic, parse_exchange, parse_p21};
use crate::parse::{Exchange, GiveUpCause, ParseDiagnosticKind, Value};
use crate::test_support::p21_exchange;

/// Fail unless `sections` before a DATA section cost only `entry`.
#[track_caller]
fn assert_entry_given_up(sections: &str, kind: &str, entry: &str, expected: &str) {
    let source = p21_exchange("4;3", &format!("{sections}DATA;#1=ITEM(3);ENDSEC;"));
    let (exchange, _) = parse_p21(source.as_bytes());
    let given_up = exchange
        .given_up()
        .iter()
        .find(|statement| &source[statement.span.clone()] == entry)
        .unwrap_or_else(|| panic!("no part for {entry}: {:?}", exchange.given_up()));
    assert_eq!(given_up.kind, kind);
    assert!(
        matches!(
            &given_up.cause,
            GiveUpCause::Syntax(message) | GiveUpCause::Content(_, message)
                if message.contains(expected)
        ),
        "expected {expected:?} in {:?}",
        given_up.cause
    );
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        [Value::Integer(3)]
    );
}

fn dropped<'a>(exchange: &'a Exchange, source: &str, entry: &str) -> Vec<&'a str> {
    exchange
        .given_up()
        .iter()
        .find(|statement| &source[statement.span.clone()] == entry)
        .expect("given-up entry")
        .dropped
        .iter()
        .map(|record| record.name.as_str())
        .collect()
}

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

    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(diagnostics
        .iter()
        .all(|diagnostic| { diagnostic.kind == ParseDiagnosticKind::ReferenceUnresolved }));
    assert!(diagnostics.iter().any(|d| d.message.contains("@11")));
    assert!(diagnostics.iter().any(|d| d.message.contains("#12")));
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
    assert_recovered_diagnostic(
        &p21_exchange(
            "4;2",
            "ANCHOR;<length>=3.;ENDSEC;REFERENCE;@10=<#length>;ENDSEC;DATA;#1=ITEM(@10);ENDSEC;",
        ),
        "this implementation level forbids value instances",
    );
}

#[test]
fn parser_resolves_cyclic_local_references_to_null_values() {
    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<cycle>=#10;ENDSEC;REFERENCE;#10=<#cycle>;ENDSEC;DATA;#1=ITEM(#10);ENDSEC;",
    );

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].kind,
        ParseDiagnosticKind::ReferenceUnresolved
    );
    assert!(diagnostics[0].message.contains("#10"), "{diagnostics:?}");
    assert_eq!(exchange.anchors()[0].value, Value::Omitted);
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        vec![Value::Omitted]
    );
}

#[test]
fn a_circular_anchor_that_nothing_names_is_null_and_reports_a_diagnostic() {
    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<cycle>=<#cycle>;<good>=7;ENDSEC;DATA;#1=ITEM(<#good>);ENDSEC;",
    );
    assert_eq!(
        exchange
            .anchors()
            .iter()
            .map(|anchor| anchor.value.clone())
            .collect::<Vec<_>>(),
        [Value::Omitted, Value::Integer(7)]
    );
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        [Value::Integer(7)]
    );
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].kind,
        ParseDiagnosticKind::ReferenceUnresolved
    );
    assert!(
        diagnostics[0].message.contains("<cycle>"),
        "{diagnostics:?}"
    );
}

#[test]
fn each_circular_reference_between_anchors_is_null_in_every_order() {
    let a = "<a>=(<#b>,1);";
    let b = "<b>=(<#a>,2);";
    let outside = "<c>=(<#a>,<#b>);";
    let null_and = |value| Value::List(vec![Value::Omitted, Value::Integer(value)].into());
    let expected = [null_and(1), null_and(2)];
    for source in [[a, b, outside], [b, a, outside], [outside, b, a]] {
        let (exchange, diagnostics) = parse_exchange(
            "4;2",
            &format!(
                "ANCHOR;{}ENDSEC;DATA;#1=ITEM(<#a>,<#b>,<#c>);ENDSEC;",
                source.concat()
            ),
        );
        assert_eq!(diagnostics.len(), 1, "{source:?}: {diagnostics:?}");
        assert_eq!(
            diagnostics[0].kind,
            ParseDiagnosticKind::ReferenceUnresolved
        );
        assert!(
            diagnostics[0].message.contains("<a>") && diagnostics[0].message.contains("<b>"),
            "{source:?}: {diagnostics:?}"
        );
        assert_eq!(
            exchange.records()[&1].partials[0].parameters.to_vec(),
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
    assert_entry_given_up(
        "REFERENCE;<external>=<authored-resource.p21#root>;ENDSEC;",
        "reference_record",
        "<external>=<authored-resource.p21#root>;",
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
        assert_entry_given_up(
            &format!("ANCHOR;{entry}ENDSEC;"),
            "anchor_record",
            entry,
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
            if message.contains("@100")
    )));

    for (name, records) in [("@100", vec![2, 100]), ("#100", vec![1, 2, 100])] {
        let entry = format!("{name}=<part.step#value>;");
        let source = p21_exchange(
            "4;3",
            &format!("REFERENCE;{entry}ENDSEC;DATA;#1=ITEM({name});#2=ITEM();#100=ITEM();ENDSEC;"),
        );
        let (exchange, _) = parse_p21(source.as_bytes());
        assert!(exchange.references().is_empty());
        assert_eq!(
            exchange.records().keys().copied().collect::<Vec<_>>(),
            records
        );
        let [statement] = exchange.given_up() else {
            panic!("the reference alone is given up for {name}");
        };
        assert_eq!(statement.kind, "reference_record");
        assert_eq!(source[statement.span.clone()], entry);
    }
}

#[test]
fn parser_rejects_edition_three_occurrences_in_historical_data() {
    assert_recovered_diagnostic(
        &p21_exchange("2;1", "DATA;#1=ITEM(#PI);ENDSEC;"),
        "historical implementation levels forbid edition-3 occurrence names",
    );
}

#[test]
fn parser_resolves_anchor_and_reference_chain_before_name_recovery() {
    let (exchange, diagnostics) = parse_exchange(
        "4;3",
        "ANCHOR;<named>='anchored line';<number>=2.;ENDSEC;REFERENCE;@10=<#named>;@11=<#number>;@12=<#missing>;ENDSEC;DATA;#1=LINE('literal',#6,#7);#2=LINE(<#named>,#6,#7);#3=LINE(@10,#6,#7);#4=LINE(@11,#6,#7);#5=LINE(@12,#6,#7);#6=KNOWN();#7=KNOWN();ENDSEC;",
    );

    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.kind == crate::parse::ParseDiagnosticKind::EntityNameUnreadable
            && diagnostic.offset == exchange.records()[&4].span.start
    }));
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.kind == ParseDiagnosticKind::ReferenceUnresolved
            && diagnostic.message.contains("@12")
    }));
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

#[test]
fn a_bad_entry_of_an_edition_three_section_is_given_up_alone() {
    let source = p21_exchange(
        "4;3",
        "ANCHOR;<part>=;<a>=TYPE(1);<b>=<#a>;<c>=#1;<d>=#9;ENDSEC;REFERENCE;#10=part;#11=<#a>;#12=<part.step#c>;ENDSEC;DATA;#1=ITEM(3);#2=ITEM(<#b>);#3=ITEM(#10);#4=ITEM(#11);#5=ITEM(#12);#6=ITEM(<#none>);#7=ITEM(#6);ENDSEC;",
    );
    let (exchange, _) = parse_p21(source.as_bytes());

    let anchors = exchange.anchors();
    assert_eq!(
        anchors
            .iter()
            .map(|anchor| &anchor.name)
            .collect::<Vec<_>>(),
        ["c"]
    );
    assert_eq!(exchange.references().len(), 2);
    assert_eq!(
        exchange.records().keys().copied().collect::<Vec<_>>(),
        [1, 5]
    );
    for (entry, lost) in [
        ("<part>=;", vec![]),
        ("<a>=TYPE(1);", vec!["<b>", "#2", "#4"]),
        ("<d>=#9;", vec![]),
        ("#10=part;", vec!["#3"]),
        ("#6=ITEM(<#none>);", vec!["#7"]),
    ] {
        assert_eq!(dropped(&exchange, &source, entry), lost, "{entry}");
    }
    assert_eq!(exchange.given_up().len(), 5);
}

#[test]
fn an_anchor_of_a_given_up_instance_drops_with_it() {
    let source = p21_exchange(
        "4;2",
        "ANCHOR;<a>=#2;ENDSEC;DATA;#1=ITEM();#2=ITEM(%);ENDSEC;",
    );
    let (exchange, _) = parse_p21(source.as_bytes());
    assert_eq!(dropped(&exchange, &source, "#2=ITEM(%);"), ["<a>"]);
    assert!(exchange.anchors().is_empty());
    assert!(exchange.records().contains_key(1));
}

#[test]
fn the_first_entry_of_a_repeated_name_stands() {
    for (sections, kind, copy) in [
        ("ANCHOR;<a>=1;<a>=2;ENDSEC;", "anchor_record", "<a>=2;"),
        (
            "REFERENCE;#10=<p.step#a>;#10=<p.step#b>;ENDSEC;",
            "reference_record",
            "#10=<p.step#b>;",
        ),
        (
            "REFERENCE;#10=<p.step#a>;@10=<p.step#a>;ENDSEC;",
            "reference_record",
            "@10=<p.step#a>;",
        ),
    ] {
        assert_entry_given_up(sections, kind, copy, "the first statement stands");
    }

    let (exchange, diagnostics) = parse_exchange(
        "4;2",
        "ANCHOR;<a>=1;<a>=1;ENDSEC;DATA;#1=ITEM(<#a>);ENDSEC;",
    );
    assert!(exchange.given_up().is_empty());
    assert_eq!(exchange.omitted_spans().len(), 1);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].kind,
        ParseDiagnosticKind::SectionEntryOmitted
    );
    assert_eq!(
        exchange.records()[&1].partials[0].parameters.as_slice(),
        [Value::Integer(1)]
    );
}
