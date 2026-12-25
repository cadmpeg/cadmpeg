// SPDX-License-Identifier: Apache-2.0
use crate::curve::tests::evaluate_source;
use crate::curve::tests::number;
use crate::curve::{CurveExpressionValue, ExpressionValue, RelationEvaluationContext};
use std::collections::BTreeMap;

#[test]
fn relation_regex_preserves_service_match_and_invalid_pattern() {
    let values = BTreeMap::new();
    let matched = crate::decode::with_service_context(|ctx| {
        crate::curve::parse_relation_expression::<CurveExpressionValue>(
            ctx,
            "string_pattern('abc','a.c')",
            &values,
            RelationEvaluationContext::default(),
        )
    })
    .expect("parse the relation expression");
    assert_eq!(matched, Some(number(1.0)));
    let invalid = crate::decode::with_service_context(|ctx| {
        crate::curve::parse_relation_expression::<CurveExpressionValue>(
            ctx,
            "string_pattern('abc','[')",
            &values,
            RelationEvaluationContext::default(),
        )
    })
    .expect("parse the relation expression");
    assert_eq!(invalid, None);
}

#[test]
fn relation_power_rejects_text_without_copying_the_invalid_operand() {
    use crate::curve::CreoMathFunction;
    let arguments = [CurveExpressionValue::String("abc".to_owned()), number(2.0)];
    assert_eq!(
        CurveExpressionValue::function_checked(
            CreoMathFunction::Pow,
            None,
            &arguments,
            RelationEvaluationContext::default()
        )
        .expect("invalid text needs no retained copy"),
        None
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| crate::curve::parse_relation_expression::<
            CurveExpressionValue,
        >(
            ctx,
            "pow('abc',2)",
            &BTreeMap::new(),
            RelationEvaluationContext::default(),
        ))
        .expect("parse the relation expression"),
        None
    );
    assert_eq!(
        CurveExpressionValue::function_checked(
            CreoMathFunction::Pow,
            None,
            &[number(2.0), number(3.0)],
            RelationEvaluationContext::default()
        )
        .expect("numeric power needs no retained copy"),
        Some(number(8.0))
    );
}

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

#[test]
fn relation_itos_formats_a_negative_integer() {
    assert_eq!(
        crate::decode::with_service_context(|ctx| {
            crate::curve::parse_relation_expression::<CurveExpressionValue>(
                ctx,
                "itos(-1)",
                &BTreeMap::new(),
                RelationEvaluationContext::default(),
            )
        })
        .expect("argument and result storage")
        .expect("text value"),
        CurveExpressionValue::String("-1".to_owned())
    );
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
