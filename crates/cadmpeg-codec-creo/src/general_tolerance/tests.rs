// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::parameter::Deviations;
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral, LinearGeneralClass};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use std::collections::BTreeMap;

use super::{from_binary, from_text, Record, CLASSES, RANGES};

const LINEAR: &str = "$0,3FB999999999999A,3F847AE147AE147B,3F50624DD2F1A9FC,3*0";
const ANGULAR: &str = "$0,6*3FE";

/// The text of a double that the type-2 array grammar reads.
fn hex(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    format!("{:016X}", value.to_bits())
}

/// The record's rows in scope order, with the `standard` value and the rows
/// that follow it.
fn text(linear: &str, angular: &str, standard: &str, tables: &str) -> Vec<u8> {
    format!(
        "@Sld_BasicData 1 0\n0 1 ->\n@tol_default_ptr 2 0\n1 2 ->\n@type 3 1\n2 3 10\n\
         @value 4 2\n2 4 [7]\n{linear}\n@ang_value 5 2\n2 5 [7]\n{angular}\n\
         @standard 6 1\n2 6 {standard}\n@iso_tol_tbls_ptr 7 0\n{tables}"
    )
    .into_bytes()
}

fn read(text: &[u8]) -> Option<Result<Record, &'static str>> {
    let persistence =
        crate::legacy::scan(text, std::iter::once(0..text.len())).expect("text scans");
    from_text(&persistence)
}

/// The ISO tables with class `class` in force and the cell `cell` of the
/// medium class replaced.
fn tables(class: i32, cell: Option<f64>) -> String {
    let mut rows = format!(
        "2 7 ->\n@class 8 1\n3 8 {class}\n@p_general 9 0\n3 9 ->\n@unit 10 1\n4 10 11\n\
         @range_unit 11 1\n4 11 11\n@class 12 0\n4 12 [5]\n@class_array 13 0\n@tbl_entr 14 2\n"
    );
    let mut table = vec![RANGES];
    table.extend(CLASSES.map(|(_, values)| values.map(|value| [value, -value])));
    if let Some(cell) = cell {
        table[2][0] = [cell, -cell];
    }
    for row in table {
        rows.push_str("5 12 \n6 13 [8]\n");
        for [first, second] in row {
            rows.push_str("7 13 \n8 14 [2]\n$");
            rows.push_str(&hex(first));
            rows.push(',');
            rows.push_str(&hex(second));
            rows.push('\n');
        }
    }
    rows
}

fn deviations(value: f64) -> Deviations {
    Deviations {
        lower: FiniteReal::new(-value).expect("finite"),
        upper: FiniteReal::new(value).expect("finite"),
    }
}

fn half_degree() -> AngularGeneral {
    AngularGeneral::ByDecimals(
        (1..=6)
            .map(|decimals| (decimals, deviations(0.5_f64.to_radians())))
            .collect(),
    )
}

fn by_decimals(entries: &[(u8, f64)]) -> LinearGeneral {
    LinearGeneral::ByDecimals(
        entries
            .iter()
            .map(|(decimals, value)| (*decimals, deviations(*value)))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// What `record` states in a model with the length scale `scale`.
fn state(
    record: Option<Result<Record, &'static str>>,
    scale: f64,
) -> (Option<GeneralTolerance>, Vec<&'static str>) {
    record
        .expect("record present")
        .expect("record reads")
        .state(PositiveReal::new(scale))
}

#[test]
fn text_arrays_state_the_rule_by_decimals_in_canonical_units() {
    let record = read(&text(LINEAR, ANGULAR, "0", "2 7 NULL\n"));
    for (scale, entries) in [
        (1.0, [(1, 0.1), (2, 0.01), (3, 0.001)]),
        (25.4, [(1, 0.1 * 25.4), (2, 0.01 * 25.4), (3, 0.001 * 25.4)]),
    ] {
        assert_eq!(
            state(record, scale),
            (
                Some(GeneralTolerance {
                    linear: Some(by_decimals(&entries)),
                    angular: Some(half_degree()),
                }),
                vec![]
            )
        );
    }
}

#[test]
fn unread_length_unit_omits_only_the_linear_rule() {
    let record = read(&text(LINEAR, ANGULAR, "0", "2 7 NULL\n"))
        .expect("present")
        .expect("reads");
    assert_eq!(
        record.state(None),
        (
            Some(GeneralTolerance {
                linear: None,
                angular: Some(half_degree()),
            }),
            vec!["the model's length unit is unread"]
        )
    );
}

#[test]
fn iso_class_is_stated_where_its_table_is_the_standards() {
    for (index, (class, _)) in (0..).zip(CLASSES) {
        let record = read(&text(LINEAR, ANGULAR, "1", &tables(index, None)));
        assert_eq!(
            state(record, 25.4),
            (
                Some(GeneralTolerance {
                    linear: Some(LinearGeneral::Iso2768(class)),
                    angular: Some(half_degree()),
                }),
                vec![]
            )
        );
    }
}

/// A stored cell can be the neighbor of the double nearest the decimal value.
#[test]
fn iso_cells_match_to_the_rounding_of_a_binary_fraction() {
    let cell = f64::from_bits(0.1_f64.to_bits() - 1);
    let record = read(&text(LINEAR, ANGULAR, "1", &tables(1, Some(cell))));
    assert_eq!(
        state(record, 1.0).0.expect("rule").linear,
        Some(LinearGeneral::Iso2768(LinearGeneralClass::Medium))
    );
}

#[test]
fn unread_record_states_nothing_and_is_reported() {
    let (stated, notes) = super::state(Some(&Err("its fields do not read")), None);
    assert_eq!(stated, None);
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code.to_string(),
        "creo/product.general-tolerance-unresolved"
    );
    assert_eq!(super::state(None, None), (None, vec![]));
}

#[test]
fn edited_iso_table_states_no_linear_rule() {
    for class in [1, 4, -2] {
        let record = read(&text(LINEAR, ANGULAR, "1", &tables(class, Some(0.07))));
        let (stated, unstated) = state(record, 1.0);
        assert_eq!(stated.expect("angular rule").linear, None);
        assert_eq!(
            unstated,
            ["the stored class table is not ISO 2768-1 table 1"]
        );
    }
    let other_class = read(&text(LINEAR, ANGULAR, "1", &tables(0, Some(0.07))));
    assert_eq!(
        state(other_class, 1.0).0.expect("rule").linear,
        Some(LinearGeneral::Iso2768(LinearGeneralClass::Fine))
    );
}

#[test]
fn iso_model_with_no_class_follows_its_array() {
    let tables = "2 7 ->\n@class 8 1\n3 8 -1\n@p_general 9 0\n3 9 NULL\n";
    let (stated, unstated) = state(read(&text(LINEAR, ANGULAR, "1", tables)), 1.0);
    assert_eq!(
        stated.expect("rule").linear,
        Some(by_decimals(&[(1, 0.1), (2, 0.01), (3, 0.001)]))
    );
    assert!(unstated.is_empty());
}

#[test]
fn negative_entry_omits_its_rule() {
    let angular = "$0,BFE,5*3FE";
    let (stated, unstated) = state(read(&text(LINEAR, angular, "0", "2 7 NULL\n")), 1.0);
    assert_eq!(stated.expect("linear rule").angular, None);
    assert_eq!(unstated, ["an angular deviation is negative"]);
}

#[test]
fn all_zero_arrays_state_nothing() {
    let (stated, unstated) = state(read(&text("$7*0", "$7*0", "0", "2 7 NULL\n")), 1.0);
    assert_eq!(stated, None);
    assert!(unstated.is_empty());
}

#[test]
fn malformed_absent_and_null_text_records() {
    assert_eq!(
        read(&text("$0", ANGULAR, "0", "2 7 NULL\n")),
        Some(Err("its fields do not read"))
    );
    assert_eq!(read(b"@Sld_BasicData 1 0\n0 1 ->\n"), None);
    assert_eq!(
        read(b"@Sld_BasicData 1 0\n0 1 ->\n@tol_default_ptr 2 0\n1 2 NULL\n"),
        None
    );
}

/// The record as a binary model stores it, with linear array `linear` and
/// standard `standard`.
fn binary(linear: &[u8], standard: u8) -> Vec<u8> {
    let mut bytes = b"\xe0\x00tol_default_ptr\0\xe3\xe0\x01type\0\x0a\xe0\x02value\0".to_vec();
    bytes.extend_from_slice(linear);
    bytes.extend_from_slice(b"\xe0\x02ang_value\0\xf8\x07\x18\x0e\xe7\x05");
    bytes.extend_from_slice(b"\xe0\x01lin_digits\0\xf8\x07\xf6\xe7\x06");
    bytes.extend_from_slice(b"\xe0\x01ang_digits\0\xf8\x07\x00\xe7\x06");
    bytes.extend_from_slice(b"\xe0\x01standard\0");
    bytes.push(standard);
    bytes.extend_from_slice(b"\xe0\x00iso_tol_tbls_ptr\0\xe1");
    bytes
}

/// 0, 0.1, 0.01, 0.001, then three zeros.
const BINARY_LINEAR: &[u8] = b"\xf8\x07\x18\x00\x0c\x9a\x0a\x07\x18\xe5";

#[test]
fn binary_record_states_the_rule_that_the_text_record_states() {
    let bytes = binary(BINARY_LINEAR, 0);
    assert_eq!(
        from_binary([bytes.as_slice()]),
        read(&text(LINEAR, ANGULAR, "0", "2 7 NULL\n"))
    );
}

#[test]
fn binary_record_of_another_standard_states_its_angles() {
    let bytes = binary(BINARY_LINEAR, 1);
    let (stated, unstated) = state(from_binary([bytes.as_slice()]), 1.0);
    assert_eq!(
        stated,
        Some(GeneralTolerance {
            linear: None,
            angular: Some(half_degree()),
        })
    );
    assert_eq!(unstated, ["its standard has no reading"]);
}

#[test]
fn malformed_absent_and_repeated_binary_records() {
    for linear in [
        &b"\xf8\x06\x18\xe7\x05"[..],
        b"\xf8\x07\xe7\x07",
        b"\xf8\x07\x18\xe7\x07",
        b"\xf8\x07\x18\xe7\x00\x18\xe7\x05",
        b"\xf8\x07\x03\xe7\x06",
    ] {
        let bytes = binary(linear, 0);
        assert_eq!(
            from_binary([bytes.as_slice()]),
            Some(Err("its fields do not read")),
            "{linear:02x?}"
        );
    }
    let bytes = binary(BINARY_LINEAR, 0);
    assert_eq!(
        from_binary([bytes.as_slice(), bytes.as_slice()]),
        Some(Err("the model stores more than one record"))
    );
    for length in 18..bytes.len() - 20 {
        assert!(matches!(
            from_binary([&bytes[..length]]),
            Some(Ok(_) | Err(_))
        ));
    }
    assert_eq!(from_binary([&b""[..]]), None);
    assert_eq!(from_binary([&b"\xe0\x00tol_default_ptr\0\xe1"[..]]), None);
}
