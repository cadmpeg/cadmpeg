// SPDX-License-Identifier: Apache-2.0
use crate::curve::tests::length;
use crate::curve::tests::single_unknown_block;
use crate::curve::{DimensionProbeKind, DimensionProbeValue, RelationEvaluationContext};
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;

#[test]
fn dimension_arithmetic_preserves_service_values() {
    let values = BTreeMap::new();
    let result = crate::decode::with_service_context(|ctx| {
        crate::curve::parse_relation_expression::<DimensionProbeValue>(
            ctx,
            "2+3*4",
            &values,
            RelationEvaluationContext::default(),
        )
    })
    .expect("parse the relation expression")
    .expect("numeric result");
    assert!(matches!(
        result.kind,
        DimensionProbeKind::Numeric(Some(14.0))
    ));
    assert_eq!(result.constraints.len(), 1);
}

fn dimension_conversion_result(
    name: &str,
) -> Result<Option<Vec<crate::curve::RelationDimension>>, CodecError> {
    let mut expression = name.to_owned();
    for _ in 0..8 {
        expression = format!("({expression}^127)");
    }
    let block = single_unknown_block(&expression, "1", name);
    let values = BTreeMap::from([("length".to_owned(), length(1.0))]);
    crate::decode::with_service_context(|ctx| {
        crate::curve::infer_solve_variable_dimensions(
            ctx,
            &block,
            &values,
            &[None],
            RelationEvaluationContext::default(),
            &mut std::collections::BTreeSet::new(),
        )
    })
}

#[test]
fn dimension_inference_refuses_inexact_integer_coefficient() {
    let error =
        dimension_conversion_result("x").expect_err("127 to the eighth power is not exact in f64");
    assert!(matches!(error, CodecError::Malformed(_)));
}

#[test]
fn dimension_inference_refuses_inexact_integer_constant() {
    let error = dimension_conversion_result("length")
        .expect_err("127 to the eighth power is not exact in f64");
    assert!(matches!(error, CodecError::Malformed(_)));
}
