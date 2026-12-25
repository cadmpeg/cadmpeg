// SPDX-License-Identifier: Apache-2.0
use crate::curve::tests::evaluate_source;
use crate::curve::{ExpressionValue, RelationEvaluationContext};
use std::collections::BTreeMap;

#[test]
fn relation_unit_symbols_match_ascii_case_insensitively() {
    for (expression, expected) in [
        ("2[cM]", Some(20.0)),
        ("1[mSeC]", Some(0.001)),
        ("2[km]", Some(2_000_000.0)),
        ("1[yd]", Some(914.4)),
        ("2[h]", Some(7_200.0)),
        ("0[c]", Some(273.15)),
        ("1[MpA]", Some(1_000.0)),
        ("1[Kelvin]", None),
        ("1[\u{212a}]", None),
    ] {
        assert_eq!(
            crate::decode::with_service_context(
                |ctx| crate::curve::parse_relation_expression::<f64>(
                    ctx,
                    expression,
                    &BTreeMap::new(),
                    RelationEvaluationContext::default(),
                )
            )
            .expect("parse the relation expression"),
            expected,
            "{expression}"
        );
    }
}

fn text_lengths(evaluation: &crate::curve::CurveExpressionEvaluation) -> Vec<Option<usize>> {
    evaluation
        .assignments
        .iter()
        .map(|assignment| {
            assignment
                .value
                .as_ref()
                .and_then(ExpressionValue::text_len)
        })
        .collect()
}

#[test]
fn doubling_relation_string_stops_at_the_expression_text_cap() {
    let mut source = vec!["s=\"aaaaaaaa\""];
    source.extend((0..10).map(|_| "s=s+s"));
    let evaluation = evaluate_source(&source);
    // `s=s+s` reads `s` twice and builds the sum, so it materializes four
    // times the length of `s`: 1024 bytes fit the 4096-byte cap, 2048 do not.
    let mut expected = (0..9)
        .map(|doublings| Some(8 << doublings))
        .collect::<Vec<_>>();
    expected.extend([None, None]);
    assert_eq!(text_lengths(&evaluation), expected);
    assert_eq!(
        evaluation.text_work_caps,
        BTreeMap::from([("MAX_RELATION_EXPRESSION_TEXT_BYTES", 1)])
    );
}

#[test]
fn relation_program_drops_string_values_past_the_program_text_cap() {
    let text = "a".repeat(4000);
    let source = (0..17)
        .map(|index| format!("t{index}=\"{text}\""))
        .collect::<Vec<_>>();
    let source = source.iter().map(String::as_str).collect::<Vec<_>>();
    let evaluation = evaluate_source(&source);
    let mut expected = vec![Some(4000); 16];
    expected.push(None);
    assert_eq!(text_lengths(&evaluation), expected);
    assert_eq!(
        evaluation.text_work_caps,
        BTreeMap::from([("MAX_RELATION_PROGRAM_TEXT_BYTES", 1)])
    );
}
