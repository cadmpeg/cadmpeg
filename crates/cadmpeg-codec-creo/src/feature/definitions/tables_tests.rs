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

#[test]
fn positional_relation_rows_decode_packed_solver_ids() {
    // relation_id = 16384 (c0 40 00), used = 1, operand = 0, sign = f6, dimension_id = f6, type = 2
    let payload = [0xc0, 0x40, 0x00, 0x01, 0x00, 0xf6, 0xf6, 0x02, 0xe2];
    let (rows, _) = super::positional_relation_rows(
        &payload,
        0,
        payload.len(),
        super::RelationBodyRows::Count(1),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].relation_id, 16_384);
    assert_eq!(rows[0].dimension_id, None);
    assert_eq!(rows[0].relation_type, 2);
}

#[test]
fn named_dimension_decodes_unresolved_tokens_and_negative_half() {
    let cache = scalar::ScalarCache::default();
    let unresolved = b"type\0\x02value\0\x00\x11\x22direct\0\x00aux_value\0\x18ext_id\0\x05";
    let row = super::labeled_dimension(unresolved, 0, unresolved.len(), &cache)
        .expect("named unresolved dimension");
    assert_eq!(
        row.value.unresolved_token(),
        Some([0x00, 0x11, 0x22].as_slice())
    );

    let negative_half = b"type\0\x02value\0\x0edirect\0\x00aux_value\0\x18ext_id\0\x05";
    let row = super::labeled_dimension(negative_half, 0, negative_half.len(), &cache)
        .expect("named -0.5 dimension");
    assert_eq!(row.value.resolved(), Some(-0.5));
}

#[test]
fn equation_table_keeps_prior_rows_when_f8_count_is_truncated() {
    // One complete row (id=1, fn=2, explicit 1 arg [3], aux f6, close e2) followed by truncated f8.
    let mut payload = b"eqtn_arr\0\xf8\x02\xf7\x42\xfb\xe2\xf1\xf7\x42\xe2".to_vec();
    payload.extend_from_slice(&[0x01, 0x02, 0xf8, 0x01, 0x03, 0xf6, 0xe2]);
    payload.extend_from_slice(&[0x02, 0x03, 0xf8]);
    let table = super::equation_table(&payload, 0, payload.len()).expect("equation table");
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].equation_id, 1);
}

#[test]
fn depdb_definitions_sorts_gsec2d_starts_before_claiming_s2d_markers() {
    let mut payload = b"gsec2d_ptr\0\xe0\x00name\0S2D5\0\xe3".to_vec();
    let feat_defs = payload.len();
    payload.extend_from_slice(
        b"feat_defs_9\0\xe0\x01feat_id\0\x09\xe0\x00ref_model_info\0\xe3S2D5\0\xe3",
    );
    let second_marker = payload
        .iter()
        .rposition(|&b| b == b'S')
        .expect("second S2D5 marker");
    assert!(second_marker > feat_defs);
    let definitions = super::depdb_definitions(&payload).expect("depdb definitions");
    assert!(
        definitions
            .iter()
            .all(|definition| definition.offset != second_marker
                && definition.offset != second_marker - 1),
        "S2D marker inside feat_defs_9 (offset {second_marker}) must not start a separate definition: {:?}",
        definitions.iter().map(|d| d.offset).collect::<Vec<_>>()
    );
}

#[test]
fn section_3d_stops_dim_id_tab_at_next_gsec3d_ptr() {
    let mut payload = b"\xe0\x00gsec3d_ptr\0\xe0\x01plane_id\0\x01\xe3".to_vec();
    payload.extend_from_slice(b"\xe0\x00gsec3d_ptr\0\xe0\x01plane_id\0\x02\xe0\x00dim_id_tab\0\xf1\xf8\x01\xf7\x42\xfb\xe2\x07\xe3");
    let section = super::section_3d(&payload, 0, payload.len()).expect("first section_3d");
    assert!(
        section.dimension_ids.is_empty(),
        "first gsec3d_ptr must not read dim_id_tab from second gsec3d_ptr"
    );
}

#[test]
fn placement_instructions_keeps_nonzero_scalar_offset_row() {
    let mut payload = b"place_instruction_ptrs\0\xf8\x03\xf7\x42\xfb\xe2".to_vec();
    // Row 1: kind 20127 (ea 9f 4e 00), offset 0x18 (0.0), dim f6, ref f6, g1 0x05, g2 f6, m1 0, m2 0
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x18, 0xf6, 0xf6, 0x05, 0xf6, 0x00, 0x00,
    ]);
    // Row 2: same except offset 0x2f 0x14 0x00 (5.0)
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x2f, 0x14, 0x00, 0xf6, 0xf6, 0x05, 0xf6,
        0x00, 0x00,
    ]);
    // Row 3: undecodable scalar offset 0xff inside declared table count stays unread without shifting.
    payload.extend_from_slice(&[0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff]);
    // Same byte pattern past declared count 3 must be ignored.
    payload.extend_from_slice(&[0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff]);
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x18, 0xf6, 0xf6, 0x05, 0xf6, 0x00, 0x00,
    ]);
    let scan = super::placement_instruction_rows(&payload, 0);
    assert_eq!(scan.missing_rows, 0);
    assert_eq!(scan.instructions.len(), 3);
    assert_eq!(
        scan.instructions[0].offset_value,
        super::PlacementInstructionOffset::Zero
    );
    assert_eq!(
        scan.instructions[1].offset_value,
        super::PlacementInstructionOffset::Value(5.0)
    );
    assert_eq!(
        scan.instructions[2].offset_value,
        super::PlacementInstructionOffset::Unread
    );
    assert_eq!(scan.instructions[2].dimension_id, None);
    assert_eq!(scan.instructions[2].geometry1_id, None);
}

#[test]
fn placement_instruction_unread_offset_ignores_stray_patterns_outside_rows() {
    // Stray undefined-scalar pattern before place_instruction_ptrs must produce no row.
    let mut stray = vec![0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff];
    stray.extend_from_slice(b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2");
    // OpaqueFullWidth (0xed + 8 bytes) with missing trailing fields must produce no row and report 1 missing.
    stray.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8,
    ]);
    let stray_scan = super::placement_instruction_rows(&stray, 0);
    assert!(stray_scan.instructions.is_empty());
    assert_eq!(stray_scan.missing_rows, 1);

    // OpaqueFullWidth with all 6 valid trailing fields produces one unread row and 0 missing.
    let mut opaque = b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2".to_vec();
    opaque.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8, 0xf6, 0xf6,
        0x05, 0xf6, 0x00, 0x00,
    ]);
    let opaque_scan = super::placement_instruction_rows(&opaque, 0);
    assert_eq!(opaque_scan.missing_rows, 0);
    assert_eq!(opaque_scan.instructions.len(), 1);
    assert_eq!(
        opaque_scan.instructions[0].offset_value,
        super::PlacementInstructionOffset::Unread
    );
    assert_eq!(opaque_scan.instructions[0].geometry1_id, Some(5));
}

#[test]
fn placement_instruction_decodes_unit_offset_tokens_and_bounds_e3_blocks() {
    // Stray row before the first `f8 <count> f7 22 fb e3` header must be ignored.
    let mut payload = vec![
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x18, 0xf6, 0xf6, 0x09, 0x09, 0x00, 0x00,
    ];
    // Prototype-only block (count 1) yields 0 rows and 0 missing.
    payload.extend_from_slice(b"place_instruction_ptrs\0\xf0\xf8\x01\xf7\x22\xfb\xe3");
    // Block with count 2 carrying 0x0f (+1.0) in the offset column (follows `f6 01`).
    payload.extend_from_slice(&[0xf6, 0x01, 0xf8, 0x02, 0xf7, 0x22, 0xfb, 0xe3]);
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xfe, 0x0f, 0xf6, 0xf6, 0x02, 0x80, 0x29, 0x00, 0x00,
    ]);
    // Back-to-back block with count 2 carrying 0x10 (-1.0) in the offset column.
    payload.extend_from_slice(&[0xf8, 0x02, 0xf7, 0x22, 0xfb, 0xe3]);
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x10, 0xf6, 0xf6, 0x04, 0x8b, 0x53, 0x00, 0x00,
    ]);
    // Extra row after the count-2 block ends is ignored.
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x18, 0xf6, 0xf6, 0x07, 0x07, 0x00, 0x00,
    ]);
    // Empty count-2 block after `f6 01` reports 1 missing row.
    payload.extend_from_slice(&[
        0xf6, 0x01, 0xf8, 0x02, 0xf7, 0x22, 0xfb, 0xe3, 0xf2, 0xf7, 0x22,
    ]);

    let scan = super::placement_instruction_rows(&payload, 0);
    assert_eq!(scan.missing_rows, 1);
    assert_eq!(scan.instructions.len(), 2);

    assert_eq!(scan.instructions[0].kind, 510);
    assert_eq!(
        scan.instructions[0].offset_value,
        super::PlacementInstructionOffset::Value(1.0)
    );
    assert!(!scan.instructions[0].offset_value.is_zero());
    assert_eq!(scan.instructions[0].geometry1_id, Some(2));
    assert_eq!(scan.instructions[0].geometry2_id, Some(0x0029));

    assert_eq!(scan.instructions[1].kind, 511);
    assert_eq!(
        scan.instructions[1].offset_value,
        super::PlacementInstructionOffset::Value(-1.0)
    );
    assert!(!scan.instructions[1].offset_value.is_zero());
    assert_eq!(scan.instructions[1].dimension_id, None);
    assert_eq!(scan.instructions[1].reference_id, None);
    assert_eq!(scan.instructions[1].geometry1_id, Some(4));
    assert_eq!(scan.instructions[1].geometry2_id, Some(0x0b53));
    assert_eq!(scan.instructions[1].member1, 0);
    assert_eq!(scan.instructions[1].member2, 0);
}

#[test]
fn placement_instruction_walks_two_real_shaped_fb_e3_blocks_and_ignores_unrelated() {
    // One `attr + plin_info_arr (1 ui_step item) + attr + uv` tail.
    let tail: &[u8] = &[
        0x00, 0xe6, 0xf8, 0x01, 0xf7, 0x15, 0xfb, 0xe3, 0xf7, 0x16, 0x06, 0xf7, 0x17, 0xe3, 0xf5,
        0x64, 0x00, 0x18, 0xe4,
    ];
    // First block: count 4 (3 rows), using real-shaped row 0 (`f7 23 ...`) and tails.
    let mut payload = b"place_instruction_ptrs\0\xf0\xf8\x04\xf7\x22\xfb\xe3".to_vec();
    // Row 0 (positional prototype row).
    payload.extend_from_slice(&[
        0xf7, 0x23, 0x81, 0xfd, 0x18, 0xf6, 0xf6, 0x02, 0x04, 0x00, 0x00,
    ]);
    payload.extend_from_slice(tail);
    // Row 1: offset 0x18 (Zero).
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xfe, 0x18, 0xf6, 0xf6, 0x02, 0x05, 0x00, 0x00,
    ]);
    payload.extend_from_slice(tail);
    // Row 2: bare e3, offset 0x0f (+1.0), non-zero scalar UV pair (`0x2f 0x14 0x00` = 5.0, `0x0f` = 1.0).
    payload.extend_from_slice(&[0xe3, 0x81, 0xfe, 0x0f, 0xf6, 0xf6, 0x02, 0x06, 0x00, 0x00]);
    payload.extend_from_slice(&[
        0x00, 0xe6, 0xf8, 0x01, 0xf7, 0x15, 0xfb, 0xe3, 0xf7, 0x16, 0x06, 0xf7, 0x17, 0xe3, 0xf5,
        0x64, 0x00, 0x2f, 0x14, 0x00, 0x0f,
    ]);
    // Row 3: bare e3, offset 0x10 (-1.0), closes with `f2 f7 22`.
    payload.extend_from_slice(&[0xe3, 0x81, 0xff, 0x10, 0xf6, 0xf6, 0x04, 0x07, 0x00, 0x00]);
    payload.extend_from_slice(tail);
    payload.extend_from_slice(&[0xf2, 0xf7, 0x22]);

    // Second block back-to-back: count 2 (1 row).
    payload.extend_from_slice(&[0xf8, 0x02, 0xf7, 0x22, 0xfb, 0xe3]);
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xfe, 0x0d, 0xf6, 0xf6, 0x02, 0x08, 0x00, 0x00,
    ]);
    payload.extend_from_slice(tail);
    payload.extend_from_slice(&[0xf2, 0xf7, 0x22]);

    // Unrelated later `fb e3` block of the same class (not contiguous, not after `f6 00`/`f6 01`).
    payload.extend_from_slice(&[0x00, 0x02, 0xf8, 0x02, 0xf7, 0x22, 0xfb, 0xe3]);
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x18, 0xf6, 0xf6, 0x09, 0x09, 0x00, 0x00,
    ]);

    let scan = super::placement_instruction_rows(&payload, 0);
    assert_eq!(scan.missing_rows, 0);
    assert_eq!(scan.instructions.len(), 4);
    assert_eq!(
        scan.instructions[0].offset_value,
        super::PlacementInstructionOffset::Zero
    );
    assert_eq!(
        scan.instructions[1].offset_value,
        super::PlacementInstructionOffset::Value(1.0)
    );
    assert_eq!(
        scan.instructions[2].offset_value,
        super::PlacementInstructionOffset::Value(-1.0)
    );
    assert_eq!(
        scan.instructions[3].offset_value,
        super::PlacementInstructionOffset::Value(0.25)
    );
    assert_eq!(scan.instructions[3].geometry2_id, Some(8));
}

#[test]
fn placement_instruction_f2_f7_stops_before_row_1_in_fb_e3_block() {
    let mut payload = b"place_instruction_ptrs\0\xf0\xf8\x02\xf7\x22\xfb\xe3".to_vec();
    payload.extend_from_slice(&[0xf2, 0xf7, 0x22]);
    // Stray row after block close must not be read.
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x18, 0xf6, 0xf6, 0x09, 0x0a, 0x00, 0x00,
    ]);
    let scan = super::placement_instruction_rows(&payload, 0);
    assert!(scan.instructions.is_empty());
    assert_eq!(scan.missing_rows, 1);
}

#[test]
fn placement_instruction_damaged_middle_continuation_row_counts_missing() {
    let tail: &[u8] = &[
        0x00, 0xe6, 0xf8, 0x01, 0xf7, 0x15, 0xfb, 0xe3, 0xf7, 0x16, 0x06, 0xf7, 0x17, 0xe3, 0xf5,
        0x64, 0x00, 0x18, 0xe4,
    ];
    // Count 4 declares 3 rows; row 2 is truncated after its offset so the walk
    // stops cleanly with row 1 kept and missing_rows == 3 - 1 == 2.
    let mut payload = b"place_instruction_ptrs\0\xf0\xf8\x04\xf7\x22\xfb\xe3".to_vec();
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xfe, 0x18, 0xf6, 0xf6, 0x02, 0x05, 0x00, 0x00,
    ]);
    payload.extend_from_slice(tail);
    // Damaged row 2 (missing trailing fields).
    payload.extend_from_slice(&[0xe3, 0x81, 0xfe, 0x0f]);
    // Valid row 3 after damaged row 2 (must not be reached by skipping).
    payload.extend_from_slice(&[0xe3, 0x81, 0xff, 0x10, 0xf6, 0xf6, 0x04, 0x07, 0x00, 0x00]);
    let scan = super::placement_instruction_rows(&payload, 0);
    assert_eq!(scan.instructions.len(), 1);
    assert_eq!(scan.missing_rows, 2);
}

#[test]
fn placement_instruction_e3_block_stops_at_later_fb_e2_table() {
    let tail: &[u8] = &[
        0x00, 0xe6, 0xf8, 0x01, 0xf7, 0x15, 0xfb, 0xe3, 0xf7, 0x16, 0x06, 0xf7, 0x17, 0xe3, 0xf5,
        0x64, 0x00, 0x18, 0xe4,
    ];
    // An `fb e3` block declaring 2 rows (count 3) contains only 1 row, followed
    // by a later `fb e2` table of the same class; the walk stops at `f2 f7 22`
    // and reports 1 missing row instead of absorbing the `fb e2` table.
    let mut payload = b"place_instruction_ptrs\0\xf0\xf8\x03\xf7\x22\xfb\xe3".to_vec();
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xfe, 0x18, 0xf6, 0xf6, 0x02, 0x05, 0x00, 0x00,
    ]);
    payload.extend_from_slice(tail);
    payload.extend_from_slice(&[0xf2, 0xf7, 0x22]);
    // Later `fb e2` table of the same class 0x22.
    payload.extend_from_slice(&[0xf8, 0x01, 0xf7, 0x22, 0xfb, 0xe2]);
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x18, 0xf6, 0xf6, 0x09, 0x0a, 0x00, 0x00,
    ]);
    let scan = super::placement_instruction_rows(&payload, 0);
    assert_eq!(scan.instructions.len(), 1);
    assert_eq!(scan.missing_rows, 1);
    assert_eq!(scan.instructions[0].geometry2_id, Some(5));
}

#[test]
fn placement_instruction_unit_table_handles_quarter_half_and_repeat_tokens() {
    let mut payload = b"place_instruction_ptrs\0\xf8\x05\xf7\x42\xfb\xe2".to_vec();
    for tok in [0x0d, 0x0e, 0xe4, 0xe5, 0xe6] {
        payload.extend_from_slice(&[
            0xf1, 0xf7, 0x42, 0xe3, 0x81, 0xfe, tok, 0xf6, 0xf6, 0x02, 0x05, 0x00, 0x00,
        ]);
    }
    let scan = super::placement_instruction_rows(&payload, 0);
    assert_eq!(scan.missing_rows, 0);
    assert_eq!(scan.instructions.len(), 5);
    assert_eq!(
        scan.instructions[0].offset_value,
        super::PlacementInstructionOffset::Value(0.25)
    );
    assert_eq!(
        scan.instructions[1].offset_value,
        super::PlacementInstructionOffset::Value(0.5)
    );
    for row in &scan.instructions[2..5] {
        assert_eq!(row.offset_value, super::PlacementInstructionOffset::Unread);
    }
}
