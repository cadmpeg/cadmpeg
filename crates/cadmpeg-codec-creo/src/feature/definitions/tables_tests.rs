// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::decode_variable_scalar;

use crate::feature::definitions::positional_variable_table;
use crate::feature::definitions::trim_vertex_corner;

use crate::feature::definitions::FeatureVariableRow;
use crate::feature::definitions::FeatureVariableTable;
use crate::feature::definitions::ScalarLane;
use crate::test_support::variable_row;

use crate::scalar;

fn unguessed_row(variable_type: u32, key: u32, value: f64, offset: usize) -> FeatureVariableRow {
    FeatureVariableRow {
        guess: ScalarLane::Undefined,
        known: None,
        homogeneity: None,
        offset,
        ..variable_row(variable_type, key, Some(value))
    }
}

#[test]
fn positional_variable_table_rejects_duplicate_table_headers() {
    let payload = b"\xf8\x02\xf7\x77\xfb\xe2\xf7\x78
            \x01\x07\x18\x18\x01\x00\x09\xf1\xf7\x77\xe2
            \x02\x07\x18\x18\x01\x00\x0a
            \xf8\x02\xf7\x77\xfb\xe2\xf7\x78
            \x01\x08\x18\x18\x01\x00\x0b\xf1\xf7\x77\xe2
            \x02\x08\x18\x18\x01\x00\x0c";
    let cache = scalar::ScalarCache::from_section(payload);

    assert!(positional_variable_table(payload, 0, payload.len(), 119, &cache).is_none());
}

#[test]
fn variable_table_withholds_duplicate_coordinate_identities() {
    let row = |variable_type, value, offset| unguessed_row(variable_type, 7, value, offset);
    let table = FeatureVariableTable {
        rows_end: 0,
        declared_count: 3,
        entity_ref: Some(119),
        rows: vec![row(1, 2.0, 10), row(1, 2.0, 20), row(2, 3.0, 30)],
        offset: 5,
    };

    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.points().len(), 1);
    assert_eq!(table.points()[0].point_id, 7);
    assert_eq!(table.points()[0].u, None);
    assert_eq!(table.points()[0].v, Some(3.0));
}

mod trim_tables;

#[test]
fn relation_terminal_wrapper_requires_its_complete_owned_point_pair_profile() {
    use crate::feature::definitions::owned_relation_operand_vectors;
    let body = b"\x06\x07\x06\x07\x00\xe4\x01\xe4\x0f\x10\xe4\x0f\xf5";
    let expected = Some([
        [Some(6), Some(7), Some(6), Some(7)],
        [Some(0), Some(1), Some(1), Some(1)],
        [Some(15), Some(16), Some(1), Some(15)],
    ]);
    for kind in [9, 21] {
        assert_eq!(owned_relation_operand_vectors(body, kind), expected);
        assert_eq!(
            owned_relation_operand_vectors(&body[..body.len() - 1], kind),
            expected
        );
        assert!(owned_relation_operand_vectors(&body[..body.len() - 2], kind).is_none());
    }
    for kind in [0, 1, 10, 12, 13, 14, 22, 25, 26, 38] {
        assert!(owned_relation_operand_vectors(body, kind).is_none());
    }
    let mut duplicate_wrapper = body.to_vec();
    duplicate_wrapper.push(0xf5);
    assert!(owned_relation_operand_vectors(&duplicate_wrapper, 9).is_none());
    let mut other_shape = body.to_vec();
    other_shape[2] = 8;
    assert!(owned_relation_operand_vectors(&other_shape, 9).is_none());
}

#[test]
fn variable_dict_scalar_stays_inside_its_end() {
    let token = [0x54, 0x0a, 0x3d, 0x70, 0xa3, 0xd7, 0x0a];
    let cache = scalar::ScalarCache::default();
    let (lane, next) = decode_variable_scalar(&token, 0, 4, &cache);
    assert!(next <= 4 || !matches!(lane, ScalarLane::Value(_)));
}

#[test]
fn positional_dimension_decodes_0x12_as_half_pi_for_radians_only() {
    let cache = scalar::ScalarCache::default();
    let angle = [0x0a, 0x12, 0x00, 0x18, 0x02];
    let row = super::positional_dimension(&angle, 0, angle.len(), &cache).expect("angle row");
    assert_eq!(row.dimension_type, 0x0a);
    assert_eq!(row.value.resolved(), Some(std::f64::consts::FRAC_PI_2));

    let linear = [0x02, 0x12, 0x00, 0x18, 0x02];
    let linear_row =
        super::positional_dimension(&linear, 0, linear.len(), &cache).expect("linear row");
    assert_eq!(linear_row.dimension_type, 0x02);
    assert_eq!(linear_row.value.resolved(), None);
}
