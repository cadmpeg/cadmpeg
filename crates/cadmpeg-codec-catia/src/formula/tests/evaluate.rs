// SPDX-License-Identifier: Apache-2.0
//! Formula expression evaluation tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use super::{assert_stored, coverage, decode_formula, withheld_formulas, Input};
use crate::test_support::test_parameters::{inputs, name, stored};

/// The case name, its inputs, the result type, the stored result, and the
/// formula.
type Case = (
    &'static str,
    &'static [Input<'static>],
    &'static str,
    f64,
    &'static str,
);

#[test]
fn an_evaluated_formula_states_its_inputs_and_stored_result() {
    let cases: &[Case] = &[
        (
            "decode_normalizes_every_admitted_formula_length_unit_to_millimetres",
            &[],
            "LENGTH",
            0.001 + 1_609_344.0 + 914.4 + 1.0 + 10.0 + 1_000_000.0 + 304.8 + 25.4 + 1_000.0,
            "1micron+1mile+1yard+1mm+1cm+1km+1ft+1in+1m",
        ),
        (
            "decode_normalizes_every_admitted_formula_angle_unit_to_radians",
            &[],
            "ANGLE",
            1.0_f64.to_degrees() + 0.9 + 1.0,
            "1rad+1grad+1deg",
        ),
        (
            "decode_evaluates_scalar_rounding_functions",
            &[],
            "Real",
            8.0,
            "ceil(1.2)+floor(1.8)+int(-1.8)+round(2.5)+round(3.5)",
        ),
        (
            "decode_evaluates_dimensioned_rounding_in_the_selected_unit",
            &[],
            "LENGTH",
            1_230.0,
            "round(1234mm,\"cm\",0)",
        ),
    ];
    for &(case, given, result, output, expression) in cases {
        let case = format!("{case}: {expression}");
        let decoded = decode_formula(given, result, Some(output), expression);
        let (formula, read) = decoded
            .ir()
            .design
            .parameters
            .split_last()
            .expect("the output parameter");
        assert_eq!(read.len(), given.len(), "{case}");
        for (parameter, &(_, value_type, _, stated)) in read.iter().zip(given) {
            assert_stored(parameter, value_type, stated, &case);
        }
        let ids = read
            .iter()
            .map(|input| input.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(inputs(formula), ids, "{case}");
        assert_stored(formula, result, output, &case);
        assert_eq!(withheld_formulas(&decoded), None, "{case}");
    }
}

/// The formula does not transfer: its output has its stored value and no
/// formula.
#[test]
fn a_formula_that_does_not_evaluate_is_withheld() {
    let cases: &[Case] = &[
        (
            "decode_rejects_nonfinite_exponential_results",
            &[],
            "Real",
            0.0,
            "exp(1000)",
        ),
        (
            "decode_rejects_invalid_remainder_divisors",
            &[],
            "Real",
            0.0,
            "mod(7,0)",
        ),
        (
            "decode_rejects_invalid_remainder_divisors",
            &[],
            "Real",
            0.0,
            "mod(7,2.5)",
        ),
        (
            "decode_rejects_invalid_remainder_divisors",
            &[],
            "Real",
            0.0,
            "mod(7,1mm)",
        ),
    ];
    for &(case, given, result, output, expression) in cases {
        let case = format!("{case}: {expression}");
        let decoded = decode_formula(given, result, Some(output), expression);
        let (formula, read) = decoded
            .ir()
            .design
            .parameters
            .split_last()
            .expect("the output parameter");
        assert_eq!(read.len(), given.len(), "{case}");
        for (parameter, &(_, _, stated, _)) in read.iter().zip(given) {
            assert_eq!(name(parameter), stated, "{case}");
            assert!(inputs(parameter).is_empty(), "{case}");
        }
        assert_eq!(name(formula), "Result", "{case}");
        assert!(stored(formula).is_some(), "{case}");
        assert!(inputs(formula).is_empty(), "{case}");
        assert!(withheld_formulas(&decoded).is_some(), "{case}");
    }
}

#[test]
fn decode_rejects_a_constant_formula_that_disagrees_with_its_stored_result() {
    let decoded = decode_formula(&[], "LENGTH", Some(13.0), "10mm+2mm");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("the output")
    };
    assert_eq!(name(output), "Result");
    assert!(stored(output).is_some());
    assert!(inputs(output).is_empty());
    assert!(withheld_formulas(&decoded).is_some());
    assert_eq!(
        coverage(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT
        ),
        1
    );
}
