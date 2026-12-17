// SPDX-License-Identifier: Apache-2.0
//! Feature lengths of the NIST inch specimens: each is the stored metres
//! value of its dimension, in millimetres.

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Spacing, Span};
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::CadIr;

use crate::test_support::nist::{ftc_06, ftc_08};

const MM_PER_INCH: f64 = 25.4;
const LENGTH_TOLERANCE_MM: f64 = 1.0e-9;

fn operation<'a>(ir: &'a CadIr, name: &str) -> &'a FeatureOperation {
    &ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing feature {name}"))
        .definition
        .operation
}

fn length(ir: &CadIr, value: &Dimension<Length>) -> f64 {
    let parameter = |id: &cadmpeg_ir::design::ids::ParameterId| {
        let value = ir
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .unwrap()
            .value
            .as_ref();
        let Some(ParameterValue::Number(value)) = value else {
            panic!("no cached length for {id}")
        };
        value.get()
    };
    match value {
        Dimension::Literal(value) => value.get(),
        Dimension::Parameter(id) => parameter(id),
        Dimension::Negated(id) => -parameter(id),
    }
}

fn blind_depths(ir: &CadIr, name: &str) -> Vec<f64> {
    let FeatureOperation::Extrude(extrude) = operation(ir, name) else {
        panic!("{name}: not an extrude")
    };
    match extrude.span.as_ref().expect("span") {
        Span::Between { start, end } => [start, end]
            .into_iter()
            .filter_map(|limit| match &**limit {
                Limit::Amount(value) => Some(length(ir, value)),
                _ => None,
            })
            .collect(),
        Span::Symmetric {
            amount: Some(value),
            measure,
            limit: None,
        } => {
            let amount = length(ir, value);
            let side = match measure {
                Some(SymmetricMeasure::Total) => amount / 2.0,
                Some(SymmetricMeasure::PerSide) => amount,
                None => panic!("{name}: symmetric measure is unread"),
            };
            vec![side, side]
        }
        other @ Span::Symmetric { .. } => panic!("{name}: {other:?}"),
    }
}

fn assert_inches(name: &str, actual: &[f64], inches: &[f64]) {
    assert_eq!(actual.len(), inches.len(), "{name}: {actual:?}");
    for (actual, inches) in actual.iter().zip(inches) {
        let expected = inches * MM_PER_INCH;
        assert!(
            (actual - expected).abs() <= LENGTH_TOLERANCE_MM,
            "{name}: {actual} mm, expected {expected} mm"
        );
    }
}

fn assert_depths(ir: &CadIr, expected: &[(&str, &[f64])]) {
    for (name, inches) in expected {
        assert_inches(name, &blind_depths(ir, name), inches);
    }
}

fn assert_field(ir: &CadIr, field: &[&str], expected: &[(&str, f64)]) {
    for (name, inches) in expected {
        let value = match (field, operation(ir, name)) {
            (["distance"], FeatureOperation::Datum(datum)) => {
                let DatumElement::Plane(plane) = &datum.element else {
                    panic!("{name}: not a plane")
                };
                plane
                    .inputs
                    .iter()
                    .find_map(|input| match &input.value {
                        Some(ScalarDimension::Length(value)) => Some(length(ir, value)),
                        _ => None,
                    })
                    .expect("offset")
            }
            (["pattern", "spacing"], FeatureOperation::Pattern(pattern)) => {
                let PatternLayout::Linear(layout) = &pattern.layout else {
                    panic!("{name}: not linear")
                };
                let Spacing::Pitch {
                    pitch: Some(value), ..
                } = &layout.first.run.spacing
                else {
                    panic!("{name}: no pitch")
                };
                length(ir, value)
            }
            (_, operation) => panic!("{name}: {operation:?}"),
        };
        assert_inches(name, &[value], &[*inches]);
    }
}

#[test]
fn ftc_06_extrude_depths_plane_offsets_and_pattern_spacings_are_stored_inches() {
    let ir = ftc_06().ir();
    assert_depths(
        ir,
        &[
            ("Cut-Extrude2", &[0.1]),
            ("Boss-Extrude1", &[6.0, 6.0]),
            ("Boss-Extrude2", &[1.5]),
        ],
    );
    assert_field(
        ir,
        &["distance"],
        &[
            ("Plane2", -9.75),
            ("Plane3", 1.85),
            ("Plane4", 3.0),
            ("Plane5", 4.5),
            ("Plane14", 2.6),
            ("Plane17", -3.25),
        ],
    );
    assert_field(
        ir,
        &["pattern", "spacing"],
        &[
            ("LPattern1", 9.0),
            ("LPattern2", 6.0),
            ("LPattern3", 2.85),
            ("LPattern4", 10.0),
            ("LPattern5", 6.5),
        ],
    );
}

#[test]
fn ftc_08_extrude_depths_and_pattern_spacings_are_stored_inches() {
    let ir = ftc_08().ir();
    assert_depths(
        ir,
        &[
            ("Cut-Extrude1", &[1.765]),
            ("Cut-Extrude3", &[1.765]),
            ("Cut-Extrude4", &[1.765]),
            ("Cut-Extrude5", &[0.05]),
            ("Boss-Extrude1", &[0.4]),
            ("Boss-Extrude2", &[1.5]),
            ("Cut-Extrude7", &[0.1]),
        ],
    );
    assert_field(
        ir,
        &["pattern", "spacing"],
        &[
            ("LPattern1", 11.25),
            ("LPattern2", 1.75),
            ("LPattern3", 5.38),
            ("LPattern4", 2.25),
            ("LPattern5", 3.65),
            ("LPattern6", 3.65),
        ],
    );
}
