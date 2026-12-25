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
