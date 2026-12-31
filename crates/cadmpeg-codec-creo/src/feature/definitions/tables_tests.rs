// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::decode_variable_scalar;

use crate::feature::definitions::positional_variable_table;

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

mod order_tables;
mod segment_tables;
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
fn named_dimension_decodes_unresolved_tokens_and_half() {
    let cache = scalar::ScalarCache::default();
    let unresolved = b"type\0\x02value\0\x00\x11\x22direct\0\x00aux_value\0\x18ext_id\0\x05";
    let row = super::labeled_dimension(unresolved, 0, unresolved.len(), &cache)
        .expect("named unresolved dimension");
    assert_eq!(
        row.value.unresolved_token(),
        Some([0x00, 0x11, 0x22].as_slice())
    );

    let half = b"type\0\x02value\0\x0edirect\0\x00aux_value\0\x18ext_id\0\x05";
    let row = super::labeled_dimension(half, 0, half.len(), &cache).expect("named 0.5 dimension");
    assert_eq!(row.value.resolved(), Some(0.5));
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
    // Row 3: OpaqueFullWidth (0xed + 8 bytes) with all 6 valid trailing fields stays unread.
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8, 0xf6, 0xf6,
        0x05, 0xf6, 0x00, 0x00,
    ]);
    let rows: Vec<_> = super::placement_instruction_rows(&payload, 0).collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].offset_value,
        super::PlacementInstructionOffset::Zero
    );
    assert_eq!(
        rows[1].offset_value,
        super::PlacementInstructionOffset::Value(5.0)
    );
    assert_eq!(
        rows[2].offset_value,
        super::PlacementInstructionOffset::Unread
    );
    assert_eq!(rows[2].geometry1_id, Some(5));
}

#[test]
fn placement_instruction_unread_offset_ignores_stray_patterns_outside_rows() {
    // Stray undefined-scalar pattern before place_instruction_ptrs must produce no row.
    let mut stray = vec![0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff];
    stray.extend_from_slice(b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2");
    // OpaqueFullWidth (0xed + 8 bytes) with missing trailing fields must produce no row.
    stray.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8,
    ]);
    assert!(super::placement_instruction_rows(&stray, 0)
        .next()
        .is_none());

    // OpaqueFullWidth with all 6 valid trailing fields produces one unread row.
    let mut opaque = b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2".to_vec();
    opaque.extend_from_slice(&[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8, 0xf6, 0xf6,
        0x05, 0xf6, 0x00, 0x00,
    ]);
    let rows: Vec<_> = super::placement_instruction_rows(&opaque, 0).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].offset_value,
        super::PlacementInstructionOffset::Unread
    );
    assert_eq!(rows[0].geometry1_id, Some(5));
}

#[test]
fn placement_instruction_of_unknown_offset_width_needs_a_row_directly_before_it() {
    let row: &[u8] = &[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x18, 0xf6, 0xf6, 0x05, 0xf6, 0x00, 0x00,
    ];
    let undefined: &[u8] = &[0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff];
    let mut adjacent = b"place_instruction_ptrs\0\xf8\x02\xf7\x42\xfb\xe2".to_vec();
    adjacent.extend_from_slice(row);
    let mut apart = adjacent.clone();
    adjacent.extend_from_slice(undefined);
    apart.push(0xe3);
    apart.extend_from_slice(undefined);

    let offsets = |payload: &[u8]| {
        super::placement_instruction_rows(payload, 0)
            .map(|row| row.offset_value)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        offsets(&adjacent),
        [
            super::PlacementInstructionOffset::Zero,
            super::PlacementInstructionOffset::Unread
        ]
    );
    assert_eq!(offsets(&apart), [super::PlacementInstructionOffset::Zero]);
}

#[test]
fn placement_instruction_decodes_unit_offset_tokens() {
    let mut payload = b"place_instruction_ptrs\0\xf8\x02\xf7\x22\xfb\xe3".to_vec();
    // Row with 0x0f (+1.0) in the offset column.
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xfe, 0x0f, 0xf6, 0xf6, 0x02, 0x80, 0x29, 0x00, 0x00,
    ]);
    // Row with 0x10 (-1.0) in the offset column.
    payload.extend_from_slice(&[
        0xf1, 0xf7, 0x22, 0xe3, 0x81, 0xff, 0x10, 0xf6, 0xf6, 0x04, 0x8b, 0x53, 0x00, 0x00,
    ]);

    let rows: Vec<_> = super::placement_instruction_rows(&payload, 0).collect();
    assert_eq!(rows.len(), 2);

    assert_eq!(rows[0].kind, 510);
    assert_eq!(
        rows[0].offset_value,
        super::PlacementInstructionOffset::Value(1.0)
    );
    assert!(!rows[0].offset_value.is_zero());
    assert_eq!(rows[0].geometry1_id, Some(2));
    assert_eq!(rows[0].geometry2_id, Some(0x0029));

    assert_eq!(rows[1].kind, 511);
    assert_eq!(
        rows[1].offset_value,
        super::PlacementInstructionOffset::Value(-1.0)
    );
    assert!(!rows[1].offset_value.is_zero());
    assert_eq!(rows[1].dimension_id, None);
    assert_eq!(rows[1].reference_id, None);
    assert_eq!(rows[1].geometry1_id, Some(4));
    assert_eq!(rows[1].geometry2_id, Some(0x0b53));
    assert_eq!(rows[1].member1, 0);
    assert_eq!(rows[1].member2, 0);
}

#[test]
fn placement_instruction_unit_table_handles_quarter_half_and_repeat_tokens() {
    let mut payload = b"place_instruction_ptrs\0\xf8\x05\xf7\x42\xfb\xe2".to_vec();
    for tok in [0x0d, 0x0e, 0xe4, 0xe5, 0xe6] {
        payload.extend_from_slice(&[
            0xf1, 0xf7, 0x42, 0xe3, 0x81, 0xfe, tok, 0xf6, 0xf6, 0x02, 0x05, 0x00, 0x00,
        ]);
    }
    let rows: Vec<_> = super::placement_instruction_rows(&payload, 0).collect();
    assert_eq!(rows.len(), 5);
    assert_eq!(
        rows[0].offset_value,
        super::PlacementInstructionOffset::Value(0.25)
    );
    assert_eq!(
        rows[1].offset_value,
        super::PlacementInstructionOffset::Value(0.5)
    );
    for row in &rows[2..5] {
        assert_eq!(row.offset_value, super::PlacementInstructionOffset::Unread);
    }
}

#[test]
fn positional_variable_table_handles_extra_bytes_before_row_separator() {
    let payload = b"\xf8\x03\xf7\x77\xfb\xe2\xf7\x78\
        \x01\x07\x18\x18\x01\x00\x09\xf1\xf7\x77\xe2\
        \x02\x07\x18\x18\x01\x00\x0a\x00\xe2\
        \x01\x08\x18\x18\x01\x00\x0b";
    let cache = scalar::ScalarCache::from_section(payload);
    let table = positional_variable_table(payload, 0, payload.len(), 119, &cache)
        .expect("positional variable table");
    assert_eq!(table.rows.len(), 3);
}

#[test]
fn positional_table_region_rejects_duplicate_next_table_header() {
    let payload = b"\xf8\x01\xf7\x42\xfb\xe2\xf7\x43\
        \xf8\x01\xf7\x44\xfb\xe2\xf7\x45\
        \xf8\x01\xf7\x44\xfb\xe2\xf7\x45";
    assert!(super::positional_table_region(payload, 0, payload.len(), 0x42, Some(0x44)).is_none());
}

#[test]
fn feature_relation_triples_accepts_skamp_wrapper_tokens() {
    for wrapper in [
        b"\xf1".as_slice(),
        b"\xf3".as_slice(),
        b"\xf4\x05".as_slice(),
    ] {
        let mut payload = b"triples_ptr\0".to_vec();
        payload.extend_from_slice(wrapper);
        payload.extend_from_slice(
            b"\xf8\x01\xf7\x42\xfb\xe2\
              rel_id\0\x01eqn_id\0\x02skamp_id\0\x03\xf1\xf7\x42\xe2",
        );
        let (rows, _) = super::feature_relation_triples(&payload, 0, payload.len());
        assert_eq!(rows.len(), 1, "wrapper {wrapper:02x?}");
        assert_eq!(rows[0].relation_id, Some(1));
    }
}

#[test]
fn feature_relation_triples_stops_when_last_declared_row_meets_control_byte() {
    let payload = b"triples_ptr\0\xf8\x02\xf7\x42\xfb\xe2\
        rel_id\0\x01eqn_id\0\x02skamp_id\0\x03\xf1\xf7\x42\xe2\
        \xe0\xe0\xe0\xe0";
    let (rows, _) = super::feature_relation_triples(payload, 0, payload.len());
    assert_eq!(rows.len(), 1);
}

#[test]
fn positional_relation_rows_keep_two_byte_e2_id_and_operand() {
    // 3 rows: row 2 has relation_id = 226 (80 e2) and operand = 400 (81 90).
    let payload = [
        0x01, 0x01, 0x00, 0xf6, 0xf6, 0x02, 0xe2, // row 1
        0x80, 0xe2, 0x01, 0x81, 0x90, 0xf6, 0xf6, 0x02, 0xe2, // row 2
        0x03, 0x01, 0x00, 0xf6, 0xf6, 0x02, 0xe2, // row 3
    ];
    let (rows, _) = super::positional_relation_rows(
        &payload,
        0,
        payload.len(),
        super::RelationBodyRows::Count(3),
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].relation_id, 226);
    assert_eq!(rows[1].operands, [0x81, 0x90]);
}

#[test]
fn feature_skamps_and_triples_decode_packed_named_ids() {
    let skamp = b"skamp_ptr\0\xf8\x01\xf7\x42\xfb\xe2\
        id\0\xc0\x40\x00type\0\x01flags\0\x00status\0\x01\
        items\0\xf8\x01\xf7\x43\xfb\xe2ent_id\0\x05sense\0\x01\
        \xf1\xf7\x43\xe2\xf3\xf7\x42\xe2";
    let (skamps, _) = super::feature_skamps(skamp, 0, skamp.len());
    assert_eq!(skamps.len(), 1);
    assert_eq!(skamps[0].id, 16_384);

    let triple = b"triples_ptr\0\xf8\x01\xf7\x42\xfb\xe2\
        rel_id\0\xc0\x40\x00eqn_id\0\x02skamp_id\0\x03\xf1\xf7\x42\xe2";
    let (triples, _) = super::feature_relation_triples(triple, 0, triple.len());
    assert_eq!(triples.len(), 1);
    assert_eq!(triples[0].relation_id, Some(16_384));
}

#[test]
fn trim_vertex_corner_checks_common_point_for_three_segments() {
    use super::FeatureSegmentKind;
    let segments = [
        crate::test_support::feature_segment(FeatureSegmentKind::Line([1, 2]), 10, 0),
        crate::test_support::feature_segment(FeatureSegmentKind::Line([1, 3]), 11, 0),
        crate::test_support::feature_segment(FeatureSegmentKind::Line([1, 99]), 12, 0),
    ];
    assert_eq!(super::unique_common_point(segments.iter()), Some(1));
}

#[test]
fn feature_skamps_reads_three_byte_and_ea_ints_in_prototype_items() {
    // Named prototype with 2 items:
    // - item 0 (named): ent_id = 16384 (c0 40 00), sense = 16385 (c0 40 01)
    // - item 1 (extra): entity_id = 16386 (ea 02 40 00), sense = 1
    let payload = b"skamp_ptr\0\xf8\x01\xf7\x42\xfb\xe2\
        \xe0\x01id\0\x01\xe0\x01type\0\x02\xe0\x01flags\0\x00\xe0\x01status\0\x00\
        \xe0\x01items\0\xf8\x02\xf7\x43\
        \xe0\x01ent_id\0\xc0\x40\x00\xe0\x01sense\0\xc0\x40\x01\xf1\xf7\x43\xe2\
        \xea\x02\x40\x00\x01\
        \xf3\xf7\x42\xe2";
    let (rows, _) = super::feature_skamps(payload, 0, payload.len());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].items.len(), 2);
    assert_eq!(rows[0].items[0].entity_id, 16_384);
    assert_eq!(rows[0].items[0].sense, 16_385);
    assert_eq!(rows[0].items[1].entity_id, 16_386);
    assert_eq!(rows[0].items[1].sense, 1);
}

#[test]
fn positional_variable_table_handles_extra_bytes_on_row_zero_and_missing_uvar_id_and_stops_at_damage(
) {
    let payload = b"\xf8\x03\xf7\x77\xfb\xe2\xf7\x78\
        \x01\x07\x18\x18\x01\x00\x09\x00\xf1\xf7\x77\xe2\
        \x02\x07\x18\x18\x01\x00\xf6\x00\xe2\
        \x01\x08\x18\x18\x01\x00\x0b";
    let cache = scalar::ScalarCache::from_section(payload);
    let table = positional_variable_table(payload, 0, payload.len(), 119, &cache)
        .expect("positional variable table");
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[1].uvar_id, None);

    // A damaged row missing 0xe2 before 0xe0 must stop before swallowing the next record.
    let damaged = b"\xf8\x03\xf7\x77\xfb\xe2\xf7\x78\
        \x01\x07\x18\x18\x01\x00\x09\xf1\xf7\x77\xe2\
        \x02\x07\x18\x18\x01\x00\x0a\xe0\x00next\0\xe2\
        \x01\x08\x18\x18\x01\x00\x0b";
    let cache = scalar::ScalarCache::from_section(damaged);
    let table = positional_variable_table(damaged, 0, damaged.len(), 119, &cache)
        .expect("damaged variable table keeps earlier row");
    assert_eq!(table.rows.len(), 1);
}

#[test]
fn unresolved_variable_guess_end_keeps_two_byte_e2_trailing_int() {
    // 0xee (unresolved guess), then three compact ints: 0x01, 0x00, 0x80 0xe2 (226), then 0xe2.
    let payload = [0xee, 0x01, 0x00, 0x80, 0xe2, 0xe2];
    assert_eq!(
        super::unresolved_variable_guess_end(&payload, 0, payload.len()),
        Some(1)
    );
}

#[test]
fn feature_skamps_keeps_positional_rows_when_prototype_field_is_null() {
    let payload = b"skamp_ptr\0\xf8\x02\xf7\x42\xfb\xe2\
        \xe0\x01id\0\xf6\xe0\x01type\0\x02\xe0\x01flags\0\x00\xe0\x01status\0\x00\
        \xe0\x01items\0\xf8\x01\xf7\x43\
        \xe0\x01ent_id\0\x05\xe0\x01sense\0\x01\xf1\xf7\x43\xe2\
        \xf3\xf7\x42\xe2\
        \x0a\x02\x00\x00\xf8\x01\xf7\x43\xfb\xe2\x0b\x01\xf3\xf7\x42\xe2";
    let (rows, _) = super::feature_skamps(payload, 0, payload.len());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 10);
    assert_eq!(rows[0].items.len(), 1);
    assert_eq!(rows[0].items[0].entity_id, 11);
}

#[test]
fn feature_relation_triples_skips_empty_prototype_and_zero_declared_count() {
    let empty_proto = b"triples_ptr\0\xf8\x01\xf7\x42\xfb\xe2\
        rel_id\0\xf6eqn_id\0\xf6skamp_id\0\xf6\xf1\xf7\x42\xe2";
    assert!(
        super::feature_relation_triples(empty_proto, 0, empty_proto.len())
            .0
            .is_empty()
    );

    let zero_count = b"triples_ptr\0\xf8\x00\xf7\x42\xfb\xe2\
        rel_id\0\x01eqn_id\0\x02skamp_id\0\x03\xf1\xf7\x42\xe2";
    assert!(
        super::feature_relation_triples(zero_count, 0, zero_count.len())
            .0
            .is_empty()
    );
}

#[test]
fn unresolved_variable_guess_end_keeps_c5_byte_in_guess_body() {
    // 0xee (unresolved guess), opaque 0xc5 byte in body, three compact ints 0x01 0x02 0x03, then 0xe2.
    let payload = [0xee, 0xc5, 0x01, 0x02, 0x03, 0xe2];
    assert_eq!(
        super::unresolved_variable_guess_end(&payload, 0, payload.len()),
        Some(2)
    );
}

#[test]
fn dimension_tables_skip_repeated_wrapper_tokens() {
    let dim_ref = b"dim_ref\0\xf1\xf2\xf8\x00\xf7\x42\xfb\xe2";
    let parsed_ref = super::dimension_reference_table(dim_ref, 0, dim_ref.len())
        .expect("dim_ref skips two wrapper tokens");
    assert_eq!(parsed_ref.declared_count, 0);
    assert_eq!(parsed_ref.entity_ref, Some(0x42));

    let dimtab = b"dimtab_ptr\0\xf1\xf2\xf8\x00\xf7\x42\xfb\xe2";
    let cache = scalar::ScalarCache::from_section(dimtab);
    let parsed_dim = super::dimension_table(dimtab, 0, dimtab.len(), &cache)
        .expect("dimtab_ptr skips two wrapper tokens");
    assert_eq!(parsed_dim.declared_count, 0);
    assert_eq!(parsed_dim.entity_ref, Some(0x42));
}

#[test]
fn named_variable_row_separator_skips_f1_to_f3_and_e0_before_e2() {
    let payload = b"\x00\xf1\x01\xe2";
    assert_eq!(
        super::variable_row_separator_end(payload, 0, payload.len(), None, false),
        Some(4)
    );
    let with_e0 = b"\x00\xe0\x01\xe2";
    assert_eq!(
        super::variable_row_separator_end(with_e0, 0, with_e0.len(), None, false),
        Some(4)
    );
}
