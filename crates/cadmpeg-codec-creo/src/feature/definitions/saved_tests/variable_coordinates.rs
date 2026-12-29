// SPDX-License-Identifier: Apache-2.0

use super::variable_table;
use crate::feature::definitions::ScalarLane;
use crate::scalar;

#[test]
fn nonfinite_full_width_coordinate_is_opaque_and_cannot_use_duplicate_value() {
    use crate::feature::definitions::{
        decode_typed_variable_field, FeatureVariableRow, FeatureVariableTable, VariableType,
    };
    let mut image = vec![0xed];
    image.extend_from_slice(&f64::INFINITY.to_be_bytes());
    let (lane, end) = decode_typed_variable_field(
        &image,
        0,
        image.len(),
        &scalar::ScalarCache::default(),
        VariableType::U,
    );
    assert_eq!((lane, end), (ScalarLane::OpaqueFullWidth, 9));
    let row = FeatureVariableRow {
        variable_type: VariableType::U,
        key: 9,
        value: lane,
        value_body: image,
        guess: ScalarLane::Undefined,
        guess_body: Vec::new(),
        known: None,
        homogeneity: None,
        uvar_id: None,
        offset: 0,
    };
    let mut duplicate = row.clone();
    duplicate.value = ScalarLane::Value(3.5);
    let table = FeatureVariableTable {
        rows_end: 0,
        declared_count: 2,
        entity_ref: None,
        rows: vec![row, duplicate],
        offset: 0,
    };
    assert!(table.reconciled_points().ambiguous.contains(&9));
    assert!(!table.reconciled_points().points.contains_key(&9));
}

#[test]
fn reconciled_points_marks_undefined_coordinate_beside_value_ambiguous() {
    use crate::feature::definitions::{FeatureVariableRow, FeatureVariableTable, VariableType};
    let row = |value| FeatureVariableRow {
        variable_type: VariableType::U,
        key: 1,
        value,
        value_body: Vec::new(),
        guess: ScalarLane::Undefined,
        guess_body: Vec::new(),
        known: None,
        homogeneity: None,
        uvar_id: None,
        offset: 0,
    };
    let table = FeatureVariableTable {
        rows_end: 0,
        declared_count: 2,
        entity_ref: None,
        rows: vec![row(ScalarLane::Value(10.0)), row(ScalarLane::Undefined)],
        offset: 0,
    };
    let reconciled = table.reconciled_points();
    assert!(reconciled.ambiguous.contains(&1));
    assert!(!reconciled.points.contains_key(&1));
}

#[test]
fn variable_rows_require_complete_full_width_value_and_guess_images() {
    use crate::feature::definitions::{positional_variable_table, VariableType};
    let cache = scalar::ScalarCache::default();
    let image = [0xed, 0x3f, 0, 1, 1, 0xe2, 0xf7, 0xe3, 0x0f];
    let table = |row: &[u8], positional: bool| {
        let mut bytes = if positional {
            b"\xf8\x01\xf7\x71\xfb\xe2\xf7\x72".to_vec()
        } else {
            b"var_arr\0\xf8\x01\xf7\x71\xfb\xe2\xf1\xf7\x71\xe2".to_vec()
        };
        bytes.extend_from_slice(row);
        if positional {
            positional_variable_table(&bytes, 0, bytes.len(), 0x71, &cache)
        } else {
            variable_table(&bytes, 0, bytes.len(), &cache)
        }
        .expect("owned variable array")
    };
    for positional in [false, true] {
        for kind in [1_u8, 6] {
            let mut row = vec![kind, 9];
            row.extend_from_slice(&image);
            row.extend_from_slice(&image);
            row.extend_from_slice(&[0, 1, 1, 0xe2]);
            let complete = table(&row, positional);
            assert!(complete.is_complete());
            assert_eq!(
                complete.rows[0].variable_type,
                VariableType::from(u32::from(kind))
            );
            assert_eq!(complete.rows[0].value_body, image);
            assert_eq!(complete.rows[0].guess_body, image);
            assert_eq!(complete.rows[0].known, Some(0));
            assert_eq!(complete.rows[0].homogeneity, Some(1));
            assert_eq!(complete.rows[0].uvar_id, Some(1));
            if kind == 6 {
                assert_eq!(complete.rows[0].value, ScalarLane::OpaqueFullWidth);
                assert_eq!(complete.rows[0].guess, ScalarLane::OpaqueFullWidth);
            }
            for cut in 1..image.len() {
                for truncated_guess in [false, true] {
                    let mut row = vec![kind, 9];
                    if truncated_guess {
                        row.extend_from_slice(&image);
                    }
                    row.extend_from_slice(&image[..cut]);
                    let incomplete = table(&row, positional);
                    assert!(
                        !incomplete.is_complete(),
                        "positional={positional} kind={kind} cut={cut} guess={truncated_guess}"
                    );
                    assert!(incomplete.rows.is_empty());
                }
            }
        }
    }
}
