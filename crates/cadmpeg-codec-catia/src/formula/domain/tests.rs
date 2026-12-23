// SPDX-License-Identifier: Apache-2.0
//! Permitted values of synthetic property tables.

use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::scalar::FiniteReal;

use super::super::value::ValueType;
use super::super::{native_flag, native_option, native_text, text_value};
use super::{number, options, tolerance, ToleranceReading, TOLERANCE_OPTION};
use crate::native::properties::Properties;
use crate::native::CatiaCatalog;
use crate::test_support::test_object_graph::catalog_stream;

const LIST: u8 = 0x37;
const RANGE: u8 = 0x38;
const CLASS: u8 = 0x39;
const WORD: u8 = 0x3a;
const TOLERANCE: u8 = 0x3b;

fn catalog() -> CatiaCatalog {
    let bytes = catalog_stream(&[
        "catalogManager",
        "catalogLinks",
        "",
        "ListOfValues",
        "Range",
        "value",
        "word",
        "Tolerance",
    ]);
    let parsed = crate::catalog::parse(&bytes).catalogs;
    CatiaCatalog::from_source(parsed.into_iter().next().expect("one catalog"))
}

fn read(payload: &[u8], value_type: ValueType) -> NativeOptions {
    let catalog = catalog();
    options(&Properties::of(payload, &catalog), value_type)
}

fn read_tolerance(payload: &[u8], value_type: ValueType) -> ToleranceReading {
    let catalog = catalog();
    tolerance(&Properties::of(payload, &catalog), value_type)
}

fn reals(name: u8, reals: &[f64]) -> Vec<u8> {
    let count = 0x81 + u8::try_from(reals.len()).unwrap();
    let mut bytes = vec![name, 0x81, 0xe8, 0xe0, 0x07, CLASS, count, 0x81];
    for real in reals {
        bytes.push(0xe6);
        bytes.extend(real.to_le_bytes());
    }
    bytes.push(0xfe);
    bytes
}

fn length(value: f64) -> NativeOption {
    let option = number(ValueType::Length, value).expect("a length");
    assert!(matches!(option, NativeOption::Length(_)));
    option
}

#[test]
fn a_list_of_numbers_has_the_quantity_of_its_parameter() {
    assert_eq!(
        read(&reals(LIST, &[6.0, 8.0]), ValueType::Length),
        native_option(
            "permitted_values",
            NativeOption::List(vec![length(6.0), length(8.0)])
        )
        .into_iter()
        .collect()
    );
}

#[test]
fn a_list_of_texts_keeps_its_empty_text() {
    let list = [
        LIST, 0x81, 0xe8, 0xe0, 0x12, CLASS, 0x83, 0x81, WORD, 0xfe, 0xfe,
    ];
    let texts = ["word", ""].map(|text| text_value(text).expect("a text"));
    assert_eq!(
        read(&list, ValueType::Text),
        native_option("permitted_values", NativeOption::List(texts.into()))
            .into_iter()
            .collect()
    );
}

#[test]
fn a_mark_states_whether_a_bound_exists_and_whether_the_value_can_equal_it() {
    let options = |marks: [f64; 2]| {
        read(
            &reals(RANGE, &[1.0, marks[0], 9.0, marks[1]]),
            ValueType::Length,
        )
    };
    let minimum = || native_option("minimum", length(1.0));
    let maximum = || native_option("maximum", length(9.0));
    assert_eq!(options([0.0, 0.0]), NativeOptions::new());
    assert_eq!(options([1.0, 0.0]), minimum().into_iter().collect());
    assert_eq!(
        options([1.0, 2.0]),
        [minimum(), maximum(), native_flag("maximum_excluded")]
            .into_iter()
            .flatten()
            .collect()
    );
}

#[test]
fn non_four_real_range_is_kept_as_a_native_option() {
    assert_eq!(
        read(&reals(RANGE, &[1.0, 2.0]), ValueType::Length),
        native_option("range", NativeOption::List(vec![length(1.0), length(2.0)]))
            .into_iter()
            .collect()
    );
}

#[test]
fn tolerance_reads_deviations_in_canonical_units_and_keeps_other_values_native() {
    let tol = |values: &[f64], kind| read_tolerance(&reals(TOLERANCE, values), kind);
    let real = |v: f64| FiniteReal::new(v).expect("finite");

    // Empty list, unset, and [0.0, 0.0] state no tolerance.
    let empty = [TOLERANCE, 0x81, 0xe8, 0xe0, 0x07, CLASS, 0x81, 0xfe];
    assert_eq!(
        read_tolerance(&empty, ValueType::Length),
        ToleranceReading::default()
    );
    assert_eq!(
        read_tolerance(&[], ValueType::Length),
        ToleranceReading::default()
    );
    assert_eq!(
        tol(&[0.0, 0.0], ValueType::Length),
        ToleranceReading::default()
    );

    // Valid LENGTH (mm) and ANGLE (degrees -> radians).
    assert_eq!(
        tol(&[-0.05, 0.05], ValueType::Length),
        ToleranceReading {
            tolerance: Some(Tolerance::Deviations(Deviations {
                lower: real(-0.05),
                upper: real(0.05),
            })),
            option: None,
        }
    );
    let angle = tol(&[-1.0, 2.0], ValueType::Angle);
    assert_eq!(angle.option, None);
    let Some(Tolerance::Deviations(dev)) = angle.tolerance else {
        panic!("expected angle deviations: {angle:?}");
    };
    assert!((dev.lower.get() - (-1.0_f64).to_radians()).abs() < 1e-12);
    assert!((dev.upper.get() - 2.0_f64.to_radians()).abs() < 1e-12);

    // Reversed, equal nonzero, single-element, and non-quantity pairs stay native.
    assert_eq!(
        tol(&[0.1, -0.1], ValueType::Length),
        ToleranceReading {
            tolerance: None,
            option: native_option(
                TOLERANCE_OPTION,
                NativeOption::List(vec![length(0.1), length(-0.1)]),
            ),
        }
    );
    assert_eq!(
        tol(&[0.1, 0.1], ValueType::Length).option,
        native_option(
            TOLERANCE_OPTION,
            NativeOption::List(vec![length(0.1), length(0.1)]),
        )
    );
    assert_eq!(
        tol(&[0.25], ValueType::Length).option,
        native_option(TOLERANCE_OPTION, NativeOption::List(vec![length(0.25)]))
    );
    assert_eq!(
        tol(&[-1.0, 1.0], ValueType::Integer).option,
        native_option(
            TOLERANCE_OPTION,
            NativeOption::List(vec![
                number(ValueType::Integer, -1.0).unwrap(),
                number(ValueType::Integer, 1.0).unwrap(),
            ]),
        )
    );
    assert_eq!(
        tol(&[f64::NAN, 1.0], ValueType::Length).option,
        native_text(TOLERANCE_OPTION, "unread")
    );
    let unread = [
        TOLERANCE, 0x81, 0xe8, 0xe0, 0x12, CLASS, 0x82, 0x81, WORD, 0xfe,
    ];
    assert_eq!(
        read_tolerance(&unread, ValueType::Length).option,
        native_text(TOLERANCE_OPTION, "unread")
    );
}
