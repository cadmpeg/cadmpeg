// SPDX-License-Identifier: Apache-2.0
//! Formula expression evaluation tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_test_support::wire;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::test_support::test_formula::standard_catpart_with_typed_formula_inputs;
use crate::test_support::test_parameters::{inputs, name, stored, Value};
use crate::CatiaCodec;

/// The formula does not transfer: after `inputs` inputs, its output has its
/// stored value and no formula.
fn assert_formula_withheld(decoded: &DecodeResult, inputs: usize) {
    let (output, rest) = decoded
        .ir()
        .design
        .parameters
        .split_last()
        .expect("the output parameter");
    assert_eq!(rest.len(), inputs);
    assert_eq!(name(output), "Result");
    assert!(stored(output).is_some());
    assert!(self::inputs(output).is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::HistoryFormulasUntransferred.kind()
    }));
}

#[test]
fn decode_evaluates_formula_precedence_and_parentheses() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 12.0)],
                "LENGTH",
                Some(30.0),
                "(#1_+3mm)*2",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode parenthesized formula");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("validated formula parameters")
    };
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        stored(output),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(30.0).unwrap()
        ))
    );
}

#[test]
fn decode_rejects_a_constant_formula_that_disagrees_with_its_stored_result() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "LENGTH",
                Some(13.0),
                "10mm+2mm",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode mismatched constant formula");

    assert_formula_withheld(&decoded, 0);
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn decode_converts_degree_literals_to_radians() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "Integer", "Count", 4.0)],
                "ANGLE",
                Some(90.0),
                "360.0*1 deg/#1_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode degree formula");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("degree formula parameters")
    };
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        stored(output),
        Some(Value::Angle(
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_the_dimensionless_pi_constant_in_an_angle_expression() {
    let output_degrees = 180.0 - 45.0;
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "ANGLE", "Angle", 45.0)],
                "ANGLE",
                Some(output_degrees),
                "PI*1rad-#1_",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode formula with PI");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("PI formula parameters")
    };
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        stored(output),
        Some(Value::Angle(
            cadmpeg_ir::scalar::Angle::new(output_degrees.to_radians()).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_dimensionless_trigonometric_arguments_as_radians() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(0.0),
                "sin(0)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode scalar-radian trigonometric formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("scalar-radian trigonometric formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_dimension_checked_trigonometric_calls() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "ANGLE", "Sweep", 90.0)],
                "Real",
                Some(1.0),
                "sin(#1_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode trigonometric formula");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("trigonometric formula parameters")
    };
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_nested_logarithm_and_extrema_calls() {
    let output_value = -(4.0_f64.log10()) / 100.0_f64.log10() / 2.0;
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "Real", "Gain", 2.0),
                    ("#2_", "Real", "Reference", 10.0),
                ],
                "Real",
                Some(output_value),
                "-log(min(100,max(20*#1_,#2_)/#2_))/log(100)/2",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode logarithmic formula");

    let [first, second, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("logarithmic formula parameters")
    };
    assert_eq!(
        inputs(output).as_slice(),
        [first.id.clone(), second.id.clone()]
    );
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(output_value).unwrap()
        ))
    );
}

#[test]
fn decode_distinguishes_common_and_natural_logarithms() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(3.0),
                "log(100)+ln(E)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode logarithm formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("logarithm formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(3.0).unwrap()
        ))
    );
}

#[test]
fn decode_normalizes_every_admitted_formula_length_unit_to_millimetres() {
    let expected = 0.001 + 1_609_344.0 + 914.4 + 1.0 + 10.0 + 1_000_000.0 + 304.8 + 25.4 + 1_000.0;
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "LENGTH",
                Some(expected),
                "1micron+1mile+1yard+1mm+1cm+1km+1ft+1in+1m",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode complete length-unit formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("length-unit formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(expected).unwrap()
        ))
    );
}

#[test]
fn decode_normalizes_every_admitted_formula_angle_unit_to_radians() {
    let expected = 1.0_f64.to_degrees() + 0.9 + 1.0;
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "ANGLE",
                Some(expected),
                "1rad+1grad+1deg",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode complete angle-unit formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("angle-unit formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Angle(
            cadmpeg_ir::scalar::Angle::new(expected.to_radians()).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_exponential_and_hyperbolic_functions() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(2.0),
                "exp(0)+sinh(0)+cosh(0)+tanh(0)+asinh(0)+acosh(1)+atanh(0)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode exponential and hyperbolic formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("exponential and hyperbolic formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_scalar_rounding_functions() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(8.0),
                "ceil(1.2)+floor(1.8)+int(-1.8)+round(2.5)+round(3.5)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode scalar rounding formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("scalar rounding formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(8.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_dimensioned_rounding_in_the_selected_unit() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "LENGTH",
                Some(1_230.0),
                "round(1234mm,\"cm\",0)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensioned rounding formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("dimensioned rounding formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(1_230.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_integer_part_as_an_integer_result() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Integer",
                Some(-1.0),
                "int(-1.8)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode integer-part formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("integer-part formula output")
    };
    assert_eq!(stored(output), Some(Value::Integer(-1)));
}

#[test]
fn decode_evaluates_variadic_extrema_and_integer_part_remainder() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(9.0),
                "min(8,5,7,3)+max(1,4,2)+mod(7.8,3)+max(1)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode variadic extrema and remainder formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("variadic extrema and remainder formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(9.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_remainder_of_a_negative_real_dividend_integer_part() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(-1.0),
                "mod(-7.5,3)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode negative real remainder formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("negative real remainder formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(-1.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_a_square_root_of_a_dimensioned_product() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "LENGTH", "Width", 3.0),
                    ("#2_", "LENGTH", "Height", 4.0),
                ],
                "LENGTH",
                Some(5.0),
                "sqrt(#1_*#1_+#2_*#2_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensioned square root");

    let [first, second, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("square-root formula parameters")
    };
    assert_eq!(
        inputs(output).as_slice(),
        [first.id.clone(), second.id.clone()]
    );
    assert_eq!(
        stored(output),
        Some(Value::Length(cadmpeg_ir::scalar::Length::new(5.0).unwrap()))
    );
}

#[test]
fn decode_evaluates_right_associative_exponentiation_above_unary_signs() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(-512.0),
                "-2**3**2",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode exponent formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("exponent formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Real(
            cadmpeg_ir::scalar::FiniteReal::new(-512.0).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_an_integral_power_of_a_dimensioned_value() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 3.0)],
                "LENGTH",
                Some(3.0),
                "sqrt((#1_)**2)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensioned exponent formula");

    let [input, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("dimensioned exponent formula parameters")
    };
    assert_eq!(inputs(output).as_slice(), std::slice::from_ref(&input.id));
    assert_eq!(
        stored(output),
        Some(Value::Length(cadmpeg_ir::scalar::Length::new(3.0).unwrap()))
    );
}

#[test]
fn decode_evaluates_inverse_trigonometric_calls_as_angles() {
    let output_degrees = 30.0 + 60.0 + 45.0_f64;
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "ANGLE",
                Some(output_degrees),
                "asin(0.5)+acos(0.5)+atan(1)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode inverse trigonometric formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("inverse trigonometric formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Angle(
            cadmpeg_ir::scalar::Angle::new(output_degrees.to_radians()).unwrap()
        ))
    );
}

#[test]
fn decode_evaluates_dimension_safe_absolute_and_tangent_calls() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "LENGTH", "Offset", -2.0),
                    ("#2_", "ANGLE", "Slope", 0.0),
                ],
                "LENGTH",
                Some(2.0),
                "abs(#1_)*(1+tan(#2_))",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode absolute and tangent formula");

    let [first, second, output] = decoded.ir().design.parameters.as_slice() else {
        panic!("absolute and tangent formula parameters")
    };
    assert_eq!(
        inputs(output).as_slice(),
        [first.id.clone(), second.id.clone()]
    );
    assert_eq!(
        stored(output),
        Some(Value::Length(cadmpeg_ir::scalar::Length::new(2.0).unwrap()))
    );
}

#[test]
fn decode_rejects_a_square_root_with_an_odd_dimension_exponent() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "AreaLike", 4.0)],
                "LENGTH",
                Some(2.0),
                "sqrt(#1_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid square root");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "AreaLike");
}

#[test]
fn decode_rejects_a_fractional_power_of_a_dimensioned_value() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 4.0)],
                "LENGTH",
                Some(2.0),
                "(#1_)**0.5",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid exponent formula");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Width");
}

#[test]
fn decode_rejects_dimension_exponent_overflow() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 1.0)],
                "LENGTH",
                Some(1.0),
                "((#1_)**2147483647)**2",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode exponent-overflow formula");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Width");
}

#[test]
fn decode_rejects_inverse_trigonometry_outside_its_scalar_domain() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 1.0)],
                "ANGLE",
                Some(45.0),
                "atan(#1_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid inverse trigonometric formula");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Width");
}

#[test]
fn decode_rejects_inverse_trigonometry_outside_its_numeric_domain() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "ANGLE",
                Some(0.0),
                "asin(2)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode out-of-domain inverse trigonometric formula");

    assert_formula_withheld(&decoded, 0);
}

#[test]
fn decode_rejects_scalar_functions_with_dimensioned_arguments() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 1.0)],
                "Real",
                Some(1.0),
                "exp(#1_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid exponential formula");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Width");
}

#[test]
fn decode_rejects_invalid_inverse_hyperbolic_domains() {
    for expression in ["acosh(0.5)", "atanh(1)"] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                    3,
                    false,
                    &[],
                    "Real",
                    Some(0.0),
                    expression,
                )),
                &DecodeOptions::default(),
            )
            .expect("decode out-of-domain inverse hyperbolic formula");

        assert_formula_withheld(&decoded, 0);
    }
}

#[test]
fn decode_rejects_nonfinite_exponential_results() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "Real",
                Some(0.0),
                "exp(1000)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode overflowing exponential formula");

    assert_formula_withheld(&decoded, 0);
}

#[test]
fn decode_rejects_invalid_remainder_divisors() {
    for expression in ["mod(7,0)", "mod(7,2.5)", "mod(7,1mm)"] {
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                    3,
                    false,
                    &[],
                    "Real",
                    Some(0.0),
                    expression,
                )),
                &DecodeOptions::default(),
            )
            .expect("decode invalid remainder formula");

        assert_formula_withheld(&decoded, 0);
    }
}

#[test]
fn decode_rejects_a_logarithm_outside_its_dimensionless_positive_domain() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "Real", "Ratio", 0.0)],
                "Real",
                Some(0.0),
                "log(#1_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode out-of-domain logarithm");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Ratio");
}

#[test]
fn decode_rejects_a_dimensioned_cubic_interpolation_fraction() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                6,
                false,
                &[
                    ("#1_", "Real", "Start", 2.0),
                    ("#2_", "Real", "End", 10.0),
                    ("#3_", "LENGTH", "Fraction", 0.25),
                ],
                "Real",
                Some(3.25),
                "CubicInterpolation(#1_,#2_,#3_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid cubic interpolation");

    assert_formula_withheld(&decoded, 3);
}

#[test]
fn decode_converts_metric_length_literals_to_millimetres() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "LENGTH",
                Some(1_023.0),
                "1m+2cm+3mm",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode metric length formula");

    let [output] = decoded.ir().design.parameters.as_slice() else {
        panic!("metric length formula output")
    };
    assert_eq!(
        stored(output),
        Some(Value::Length(
            cadmpeg_ir::scalar::Length::new(1_023.0).unwrap()
        ))
    );
}

#[test]
fn decode_rejects_mixed_dimension_linear_interpolation_endpoints() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                6,
                false,
                &[
                    ("#1_", "LENGTH", "Start", 2.0),
                    ("#2_", "Real", "End", 10.0),
                    ("#3_", "Real", "Fraction", 0.25),
                ],
                "Real",
                Some(4.0),
                "LinearInterpolation(#1_,#2_,#3_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid linear interpolation");

    assert_formula_withheld(&decoded, 3);
}

#[test]
fn decode_rejects_extrema_between_different_dimensions() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                5,
                false,
                &[
                    ("#1_", "LENGTH", "Length", 2.0),
                    ("#2_", "ANGLE", "Angle", 1.0),
                ],
                "LENGTH",
                Some(2.0),
                "max(#1_,#2_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid maximum");

    assert_formula_withheld(&decoded, 2);
    let [first, second, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("two inputs and the output")
    };
    assert_eq!(name(first), "Length");
    assert_eq!(name(second), "Angle");
}

#[test]
fn decode_rejects_trigonometric_calls_with_length_arguments() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Offset", 0.0)],
                "Real",
                Some(0.0),
                "sin(#1_)",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid trigonometric formula");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Offset");
    assert!(inputs(input).is_empty());
}

#[test]
fn decode_rejects_dimensionally_invalid_formula_output() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                4,
                false,
                &[("#1_", "LENGTH", "Width", 12.0)],
                "LENGTH",
                Some(12.0),
                "#1_+1rad",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid formula");

    assert_formula_withheld(&decoded, 1);
    let [input, _] = decoded.ir().design.parameters.as_slice() else {
        panic!("an input and the output")
    };
    assert_eq!(name(input), "Width");
    assert!(inputs(input).is_empty());
}

#[test]
fn decode_rejects_a_conditional_with_different_branch_dimensions() {
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(standard_catpart_with_typed_formula_inputs(
                3,
                false,
                &[],
                "LENGTH",
                Some(5.0),
                "true ? 5mm ; 1rad",
            )),
            &DecodeOptions::default(),
        )
        .expect("decode dimensionally invalid conditional formula");

    assert_formula_withheld(&decoded, 0);
}
