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
            "decode_evaluates_formula_precedence_and_parentheses",
            &[("#1_", "LENGTH", "Width", 12.0)],
            "LENGTH",
            30.0,
            "(#1_+3mm)*2",
        ),
        (
            "decode_converts_degree_literals_to_radians",
            &[("#1_", "Integer", "Count", 4.0)],
            "ANGLE",
            90.0,
            "360.0*1 deg/#1_",
        ),
        (
            "decode_evaluates_the_dimensionless_pi_constant_in_an_angle_expression",
            &[("#1_", "ANGLE", "Angle", 45.0)],
            "ANGLE",
            180.0 - 45.0,
            "PI*1rad-#1_",
        ),
        (
            "decode_evaluates_dimensionless_trigonometric_arguments_as_radians",
            &[],
            "Real",
            0.0,
            "sin(0)",
        ),
        (
            "decode_evaluates_dimension_checked_trigonometric_calls",
            &[("#1_", "ANGLE", "Sweep", 90.0)],
            "Real",
            1.0,
            "sin(#1_)",
        ),
        (
            "decode_evaluates_nested_logarithm_and_extrema_calls",
            &[
                ("#1_", "Real", "Gain", 2.0),
                ("#2_", "Real", "Reference", 10.0),
            ],
            "Real",
            -(4.0_f64.log10()) / 100.0_f64.log10() / 2.0,
            "-log(min(100,max(20*#1_,#2_)/#2_))/log(100)/2",
        ),
        (
            "decode_distinguishes_common_and_natural_logarithms",
            &[],
            "Real",
            3.0,
            "log(100)+ln(E)",
        ),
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
            "decode_converts_metric_length_literals_to_millimetres",
            &[],
            "LENGTH",
            1_023.0,
            "1m+2cm+3mm",
        ),
        (
            "decode_evaluates_exponential_and_hyperbolic_functions",
            &[],
            "Real",
            2.0,
            "exp(0)+sinh(0)+cosh(0)+tanh(0)+asinh(0)+acosh(1)+atanh(0)",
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
        (
            "decode_evaluates_integer_part_as_an_integer_result",
            &[],
            "Integer",
            -1.0,
            "int(-1.8)",
        ),
        (
            "decode_evaluates_variadic_extrema_and_integer_part_remainder",
            &[],
            "Real",
            9.0,
            "min(8,5,7,3)+max(1,4,2)+mod(7.8,3)+max(1)",
        ),
        (
            "decode_evaluates_remainder_of_a_negative_real_dividend_integer_part",
            &[],
            "Real",
            -1.0,
            "mod(-7.5,3)",
        ),
        (
            "decode_evaluates_a_square_root_of_a_dimensioned_product",
            &[
                ("#1_", "LENGTH", "Width", 3.0),
                ("#2_", "LENGTH", "Height", 4.0),
            ],
            "LENGTH",
            5.0,
            "sqrt(#1_*#1_+#2_*#2_)",
        ),
        (
            "decode_evaluates_right_associative_exponentiation_above_unary_signs",
            &[],
            "Real",
            -512.0,
            "-2**3**2",
        ),
        (
            "decode_evaluates_an_integral_power_of_a_dimensioned_value",
            &[("#1_", "LENGTH", "Width", 3.0)],
            "LENGTH",
            3.0,
            "sqrt((#1_)**2)",
        ),
        (
            "decode_evaluates_inverse_trigonometric_calls_as_angles",
            &[],
            "ANGLE",
            30.0 + 60.0 + 45.0,
            "asin(0.5)+acos(0.5)+atan(1)",
        ),
        (
            "decode_evaluates_dimension_safe_absolute_and_tangent_calls",
            &[
                ("#1_", "LENGTH", "Offset", -2.0),
                ("#2_", "ANGLE", "Slope", 0.0),
            ],
            "LENGTH",
            2.0,
            "abs(#1_)*(1+tan(#2_))",
        ),
        (
            "decode_transfers_linear_interpolation_formula",
            &[
                ("#1_", "Real", "Start", 2.0),
                ("#2_", "Real", "End", 10.0),
                ("#3_", "Real", "Fraction", 0.25),
            ],
            "Real",
            4.0,
            "LinearInterpolation(#1_,#2_,#3_)",
        ),
        (
            "decode_transfers_cubic_interpolation_formula",
            &[
                ("#1_", "Real", "Start", 2.0),
                ("#2_", "Real", "End", 10.0),
                ("#3_", "Real", "Fraction", 0.25),
            ],
            "Real",
            3.25,
            "CubicInterpolation(#1_,#2_,#3_)",
        ),
        (
            "decode_transfers_dimensioned_linear_interpolation_formula",
            &[
                ("#1_", "LENGTH", "Start", 2.0),
                ("#2_", "LENGTH", "End", 10.0),
                ("#3_", "Real", "Fraction", 0.25),
            ],
            "LENGTH",
            4.0,
            "LinearInterpolation(#1_,#2_,#3_)",
        ),
        (
            "one_and_zero_literals_are_the_values_that_their_formulas_use",
            &[
                ("#1_", "LENGTH", "Width", 1.0),
                ("#2_", "LENGTH", "Offset", 0.0),
            ],
            "LENGTH",
            2.0,
            "#1_+#2_+1mm",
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
            "decode_rejects_a_square_root_with_an_odd_dimension_exponent",
            &[("#1_", "LENGTH", "AreaLike", 4.0)],
            "LENGTH",
            2.0,
            "sqrt(#1_)",
        ),
        (
            "decode_rejects_a_fractional_power_of_a_dimensioned_value",
            &[("#1_", "LENGTH", "Width", 4.0)],
            "LENGTH",
            2.0,
            "(#1_)**0.5",
        ),
        (
            "decode_rejects_dimension_exponent_overflow",
            &[("#1_", "LENGTH", "Width", 1.0)],
            "LENGTH",
            1.0,
            "((#1_)**2147483647)**2",
        ),
        (
            "decode_rejects_inverse_trigonometry_outside_its_scalar_domain",
            &[("#1_", "LENGTH", "Width", 1.0)],
            "ANGLE",
            45.0,
            "atan(#1_)",
        ),
        (
            "decode_rejects_inverse_trigonometry_outside_its_numeric_domain",
            &[],
            "ANGLE",
            0.0,
            "asin(2)",
        ),
        (
            "decode_rejects_scalar_functions_with_dimensioned_arguments",
            &[("#1_", "LENGTH", "Width", 1.0)],
            "Real",
            1.0,
            "exp(#1_)",
        ),
        (
            "decode_rejects_invalid_inverse_hyperbolic_domains",
            &[],
            "Real",
            0.0,
            "acosh(0.5)",
        ),
        (
            "decode_rejects_invalid_inverse_hyperbolic_domains",
            &[],
            "Real",
            0.0,
            "atanh(1)",
        ),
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
        (
            "decode_rejects_a_logarithm_outside_its_dimensionless_positive_domain",
            &[("#1_", "Real", "Ratio", 0.0)],
            "Real",
            0.0,
            "log(#1_)",
        ),
        (
            "decode_rejects_a_dimensioned_cubic_interpolation_fraction",
            &[
                ("#1_", "Real", "Start", 2.0),
                ("#2_", "Real", "End", 10.0),
                ("#3_", "LENGTH", "Fraction", 0.25),
            ],
            "Real",
            3.25,
            "CubicInterpolation(#1_,#2_,#3_)",
        ),
        (
            "decode_rejects_mixed_dimension_linear_interpolation_endpoints",
            &[
                ("#1_", "LENGTH", "Start", 2.0),
                ("#2_", "Real", "End", 10.0),
                ("#3_", "Real", "Fraction", 0.25),
            ],
            "Real",
            4.0,
            "LinearInterpolation(#1_,#2_,#3_)",
        ),
        (
            "decode_rejects_extrema_between_different_dimensions",
            &[
                ("#1_", "LENGTH", "Length", 2.0),
                ("#2_", "ANGLE", "Angle", 1.0),
            ],
            "LENGTH",
            2.0,
            "max(#1_,#2_)",
        ),
        (
            "decode_rejects_trigonometric_calls_with_length_arguments",
            &[("#1_", "LENGTH", "Offset", 0.0)],
            "Real",
            0.0,
            "sin(#1_)",
        ),
        (
            "decode_rejects_dimensionally_invalid_formula_output",
            &[("#1_", "LENGTH", "Width", 12.0)],
            "LENGTH",
            12.0,
            "#1_+1rad",
        ),
        (
            "decode_rejects_a_conditional_with_different_branch_dimensions",
            &[],
            "LENGTH",
            5.0,
            "true ? 5mm ; 1rad",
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
