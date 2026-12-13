// SPDX-License-Identifier: Apache-2.0
use std::fmt::Write as _;

use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

use crate::parse::parallel::range_starts;
use crate::parse::{parse_inner, parse_inner_serial, ParseError};
use crate::test_support::{with_policy_context, with_service_context};

const HEADER: &str = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;\n";
const TRAILER: &str = "ENDSEC;END-ISO-10303-21;\n";

/// An exchange of several megabytes whose DATA records hold the text a
/// range cut looks for inside strings and comments, and complex records
/// out of order.
fn long_exchange(defect: impl Fn(u64) -> Option<String>) -> String {
    long_exchange_in(1..=120_000_u64, defect)
}

/// [`long_exchange`] with its records written in the order of `ids`.
fn long_exchange_in(
    ids: impl Iterator<Item = u64>,
    defect: impl Fn(u64) -> Option<String>,
) -> String {
    let mut text = HEADER.to_owned();
    for id in ids {
        if let Some(record) = defect(id) {
            text.push_str(&record);
            continue;
        }
        match id % 5 {
            _ if id <= 5 => writeln!(text, "#{id}=CARTESIAN_POINT('',(0.,0.,0.));"),
            0 if id % 1000 == 0 => {
                writeln!(
                    text,
                    "#{id}=CARTESIAN_POINT('p;\n#{id}=',(1.5,{id}.,-3.E-2));"
                )
            }
            0 => writeln!(text, "#{id}=CARTESIAN_POINT('p',(1.5,{id}.,-3.E-2));"),
            1 if id % 1000 == 1 => {
                writeln!(text, "#{id}=DIRECTION('',(0.,0.,1.)); /* ;\n#{id}=X(); */")
            }
            1 => writeln!(text, "#{id}=DIRECTION('',(0.,0.,1.));"),
            2 => writeln!(text, "#{id}=(B()A());"),
            3 => writeln!(text, "#{id}=VERTEX_POINT('',#{});", id - 3),
            _ => writeln!(
                text,
                "#{id}=ITEM('{}',(#{},#{}),.T.,$,*);",
                "x".repeat(8),
                id - 1,
                id - 2
            ),
        }
        .expect("writing to a String does not fail");
    }
    text.push_str(TRAILER);
    text
}

fn both(
    source: &str,
    policy: &DecodePolicy,
) -> [Result<(crate::parse::Exchange, Vec<crate::parse::ParseDiagnostic>), String>; 2] {
    let run =
        |parse: fn(&[u8], &cadmpeg_core::decode::DecodeContext<'_>) -> Result<_, ParseError>| {
            with_policy_context(source.as_bytes(), policy, |source, ctx| {
                parse(source, ctx).map_err(|error| error.to_string())
            })
        };
    [run(parse_inner), run(parse_inner_serial)]
}

#[test]
fn long_data_sections_parse_as_one_serial_pass_does() {
    let source = long_exchange(|_| None);
    assert!(range_starts(source.as_bytes(), HEADER.len(), 8).len() > 1);
    let [parallel, serial] = both(&source, &DecodePolicy::service());
    let (exchange, diagnostics) = serial.clone().expect("the exchange parses");
    assert_eq!(exchange.records().len(), 120_000);
    assert_eq!(diagnostics.len(), 23_999);
    assert_eq!(parallel, serial);
}

#[test]
fn ranges_with_given_up_or_repeated_records_parse_as_one_serial_pass_does() {
    let source = long_exchange(|id| match id {
        30_000 => Some("#30000=ITEM(;\n".to_owned()),
        70_001 => Some("#12=ITEM();\n".to_owned()),
        110_000 => Some("#110000=ITEM(#999999);\n".to_owned()),
        _ => None,
    });
    let [parallel, serial] = both(&source, &DecodePolicy::service());
    let (exchange, _) = serial.clone().expect("the exchange parses");
    assert!(!exchange.given_up().is_empty());
    assert_eq!(parallel, serial);
}

#[test]
fn ranges_in_descending_name_order_parse_as_one_serial_pass_does() {
    let source = long_exchange_in((1..=120_000_u64).rev(), |_| None);
    let [parallel, serial] = both(&source, &DecodePolicy::service());
    let (exchange, _) = serial.clone().expect("the exchange parses");
    assert_eq!(exchange.records().len(), 120_000);
    assert_eq!(parallel, serial);
}

#[test]
fn a_name_repeated_in_a_later_descending_range_parses_as_one_serial_pass_does() {
    let source = long_exchange_in((1..=120_000_u64).rev(), |id| {
        (id == 10_000).then(|| "#110002=(B()A());\n".to_owned())
    });
    let [parallel, serial] = both(&source, &DecodePolicy::service());
    let (_, diagnostics) = serial.clone().expect("the exchange parses");
    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("repeated instance name #110002")));
    assert_eq!(parallel, serial);
}

#[test]
fn a_session_limit_inside_a_later_range_refuses_as_a_serial_pass_does() {
    let source = long_exchange(|_| None);
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_entities = 100_000;
    let [parallel, serial] = both(&source, &policy);
    assert_eq!(parallel, serial);
    let refusal = with_policy_context(source.as_bytes(), &policy, |source, ctx| {
        crate::parse::parse(source, ctx)
    });
    assert!(
        matches!(refusal, Err(CodecError::ResourceLimit(limit)) if limit.dimension == ResourceDimension::Entities)
    );
}

#[test]
fn range_cuts_start_at_an_instance_name_after_a_semicolon() {
    let mut text = HEADER.to_owned();
    while text.len() < 9 << 20 {
        text.push_str("#1=A('#2=;x#3'); #4\n");
    }
    let starts = range_starts(text.as_bytes(), HEADER.len(), 4);
    assert_eq!(starts.len(), 4);
    assert_eq!(starts[0], HEADER.len());
    for &start in &starts[1..] {
        assert_eq!(&text.as_bytes()[start - 2..start + 3], b"; #4\n");
    }
    with_service_context(text.as_bytes(), |source, _| {
        assert!(range_starts(source, HEADER.len(), 1).is_empty());
    });
}
