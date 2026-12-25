// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_sole_boundary;
use super::by_sequence;
use super::dir_entries;
use super::generic_starts;
use super::parsed_record;
use super::property_table_entries;
use super::valid_generic_starts;
use crate::directory::DirectoryEntry;
use crate::parameter::entity_primary_end;

const D1: &[(u32, i64, i64)] = &[(1, 406, 1), (3, 212, 0), (5, 406, 0), (7, 406, 0)];
const D11: &[(u32, i64, i64)] = &[(1, 212, 0), (3, 316, 0), (5, 406, 11)];
const D12: &[(u32, i64, i64)] = &[(1, 212, 0), (3, 316, 0), (5, 406, 12)];
const D16: &[(u32, i64, i64)] = &[(1, 406, 16), (3, 212, 0), (5, 406, 0), (7, 406, 0)];
const D17: &[(u32, i64, i64)] = &[(1, 406, 17), (3, 212, 0), (5, 406, 0), (7, 406, 0)];
const D27: &[(u32, i64, i64)] = &[(1, 212, 0), (3, 316, 0), (5, 406, 27)];
const D30: &[(u32, i64, i64)] = &[(1, 212, 0), (3, 406, 30), (5, 316, 0)];
const D34: &[(u32, i64, i64)] = &[(1, 212, 0), (3, 406, 34)];
const D35: &[(u32, i64, i64)] = &[(1, 212, 0), (3, 406, 35)];
const D36: &[(u32, i64, i64)] = &[(1, 406, 36), (3, 212, 0), (5, 316, 0)];
const D5557: &[(u32, i64, i64)] = &[(1, 406, 5557), (3, 212, 0), (5, 406, 0)];
const D6007: &[(u32, i64, i64)] = &[(1, 406, 6007), (3, 212, 0), (5, 406, 0)];
const D9999: &[(u32, i64, i64)] = &[(1, 406, 9999), (3, 212, 0), (5, 406, 0)];

fn prop_dir(form: i64, custom: &[(u32, i64, i64)]) -> Vec<DirectoryEntry> {
    if custom.is_empty() {
        property_table_entries(form).to_vec()
    } else {
        dir_entries(custom)
    }
}

#[test]
fn type406_entity_table_boundaries_follow_declared_fields() {
    // (case_name, form, seq, custom_dir, assocs, props, [(tokens, expected_start)])
    type Row<'a> = (
        &'a str,
        i64,
        u32,
        &'a [(u32, i64, i64)],
        &'a [u32],
        &'a [u32],
        &'a [(&'a str, usize)],
    );
    let cases: &[Row<'_>] = &[
        ("type406_form1_entity_table_boundary_follows_level_list", 1, 1, &[], &[3], &[], &[
            ("406, 1, 5, 1, 3, 0", 3),
            ("406, 1, '5', 1, 3, 0", 3),
        ]),
        ("type406_form2_entity_table_boundary_follows_fixed_values", 2, 1, &[], &[3], &[], &[
            ("406, 3, 0, 1, 2, 1, 3, 0", 5),
        ]),
        ("type406_form3_entity_table_boundary_follows_fixed_values", 3, 1, &[], &[3], &[], &[
            ("406, 2, 17, 'POWER', 1, 3, 0", 4),
        ]),
        ("type406_form4_table_boundary_precedes_generic_candidate", 4, 1, &[], &[3], &[], &[
            ("406, 2, 1, 0, 1, 3, 0", 4),
        ]),
        ("type406_forms5_and7_entity_table_boundaries_follow_fixed_values (form 5)", 5, 1, &[], &[3; 3], &[], &[
            ("406, 5, 1.5, 0, 2, 1, 0.25, 3, 3, 3, 3, 0", 7),
            ("406, 4, 1, 0, 2, 1, 0, 3, 3, 3, 3, 0", 7),
            ("406, , 1.5, 0, 2, 1, 0.25, 3, 3, 3, 3, 0", 7),
            ("406, 5, , 0, 2, 1, 0.25, 3, 3, 3, 3, 0", 7),
        ]),
        ("type406_forms5_and7_entity_table_boundaries_follow_fixed_values (form 7)", 7, 1, &[], &[3; 3], &[], &[
            ("406, 1, 'REF', 3, 3, 3, 3, 0", 3),
            ("406, 2, 'REF', 3, 3, 3, 3, 0", 3),
            ("406, , 'REF', 3, 3, 3, 3, 0", 3),
            ("406, 1, 4, 3, 3, 3, 3, 0", 3),
        ]),
        ("type406_form6_entity_table_boundary_follows_fixed_values", 6, 1, &[], &[3], &[], &[
            ("406, 5, 1.0, 2.0, 1, 2, 8, 1, 3, 0", 7),
            ("406, 4, 1, 2.0, 2, 2, 8, 1, 3, 0", 7),
            ("406, , 1.0, 2.0, 1, 2, 8, 1, 3, 0", 7),
            ("406, 5, 1.0, 2.0, 2, 2, 8, 1, 3, 0", 7),
        ]),
        ("type406_form8_entity_table_boundary_follows_fixed_values", 8, 1, &[], &[3], &[], &[
            ("406, 1, 'PA7', 1, 3, 0", 3),
            ("406, 1, 17, 1, 3, 0", 3),
        ]),
        ("type406_form9_entity_table_boundary_follows_fixed_values", 9, 1, &[], &[3], &[], &[
            ("406, 4, 'GENERIC', 'MIL123', 'VEND42', 'INT99', 1, 3, 0", 6),
            ("406, 4, 1, 'MIL123', 'VEND42', 'INT99', 1, 3, 0", 6),
        ]),
        ("type406_form10_entity_table_boundary_follows_fixed_values", 10, 1, &[], &[3], &[], &[
            ("406, 6, 1, 0, 1, 0, 1, 0, 1, 3, 0", 8),
            ("406, 6, 2, 0, 1, 0, 1, 0, 1, 3, 0", 8),
            ("406, 6, '1', 0, 1, 0, 1, 0, 1, 3, 0", 8),
        ]),
        ("type406_form11_entity_table_boundary_follows_nested_value_counts", 11, 5, D11, &[1], &[3], &[
            ("406, 5, 5, 2, 0, 33, 46, 1, 1, 1, 3", 7),
            ("406, 18, 5, 1, 2, 1, 2, 2, 3, 10, 20, 100, 200, 300, 2, 1, 2, 3, 4, 2, 1, 1, 1, 3", 20),
        ]),
        ("type406_form12_entity_table_boundary_follows_name_count", 12, 5, D12, &[1], &[3], &[
            ("406, 1, 'BASE.IGS', 1, 1, 1, 3", 3),
            ("406, 2, 'BASE.IGS', 'DETAIL.IGS', 1, 1, 1, 3", 4),
        ]),
        ("type406_form13_entity_table_boundary_follows_conditional_values", 13, 1, &[], &[3], &[], &[
            ("406, 2, 2.5, 'AWG', 1, 3, 0", 4),
            ("406, 3, 2.5, 'AWG', 'ANSI123', 1, 3, 0", 5),
            ("406, 2, '2HNO', 'AWG', 1, 3, 0", 4),
        ]),
        ("type406_form14_entity_table_boundary_follows_string_list", 14, 1, &[], &[3], &[], &[
            ("406, 1, 'FLOW', 1, 3, 0", 3),
            ("406, 2, 'FLOW', 'MOD', 1, 3, 0", 4),
            ("406, 2, 'FLOW', , 1, 3, 0", 4),
            ("406, 1, 7, 1, 3, 0", 3),
        ]),
        ("type406_form15_entity_table_boundary_follows_fixed_values", 15, 1, &[], &[3], &[], &[
            ("406, 1, 'USERNM', 1, 3, 0", 3),
            ("406, 1, 1, 1, 3, 0", 3),
        ]),
        ("type406_drawing_properties_share_fixed_primary_boundary (form 16)", 16, 1, &[], &[3], &[], &[
            ("406, 2, 10, 20, 1, 3, 0", 4),
            ("406, 2, 'X', 20, 1, 3, 0", 4),
        ]),
        ("type406_drawing_properties_share_fixed_primary_boundary (form 17)", 17, 1, &[], &[3], &[], &[
            ("406, 2, 2, 'MM', 1, 3, 0", 4),
            ("406, 2, 2, 1, 1, 3, 0", 4),
        ]),
        ("type406_fixed_property_forms_follow_table_boundaries (form 18)", 18, 1, &[], &[3], &[], &[
            ("406, 1, 25.0, 1, 3, 0", 3),
            ("406, 2, 25.0, 1, 3, 0", 3),
            ("406, , 25.0, 1, 3, 0", 3),
            ("406, 1, , 1, 3, 0", 3),
        ]),
        ("type406_form19_entity_table_boundary_follows_fixed_values", 19, 1, &[], &[3], &[], &[
            ("406, 1, 12, 1, 3, 0", 3),
            ("406, 1, 0, 1, 3, 0", 3),
            ("406, 1, 12.0, 1, 3, 0", 3),
            ("406, 2, 12, 1, 3, 0", 3),
            ("406, , 12, 1, 3, 0", 3),
        ]),
        ("type406_fixed_property_forms_follow_table_boundaries (form 20)", 20, 1, &[], &[3], &[], &[
            ("406, 1, 1, 1, 3, 0", 3),
            ("406, 2, 1, 1, 3, 0", 3),
            ("406, , 1, 1, 3, 0", 3),
            ("406, 1, , 1, 3, 0", 3),
        ]),
        ("type406_fixed_property_forms_follow_table_boundaries (form 21)", 21, 1, &[], &[3], &[], &[
            ("406, 1, 0, 1, 3, 0", 3),
            ("406, 2, 0, 1, 3, 0", 3),
            ("406, , 0, 1, 3, 0", 3),
            ("406, 1, , 1, 3, 0", 3),
        ]),
        ("type406_fixed_property_forms_follow_table_boundaries (form 22)", 22, 1, &[], &[3], &[], &[
            ("406, 9, 1, 1, 1, 10.0, 20.0, 1.5, 2.5, 3, 4, 1, 3, 0", 11),
            ("406, 8, 1, 1, 1, 10.0, 20.0, 1.5, 2.5, 3, 4, 1, 3, 0", 11),
            ("406, , 1, 1, 1, 10.0, 20.0, 1.5, 2.5, 3, 4, 1, 3, 0", 11),
            ("406, 9, 1, , 1, 10.0, 20.0, 1.5, 2.5, 3, 4, 1, 3, 0", 11),
        ]),
        ("type406_fixed_property_forms_follow_table_boundaries (form 23)", 23, 1, &[], &[3], &[], &[
            ("406, 2, 3, 'DIPS', 1, 3, 0", 4),
            ("406, 1, 3, 'DIPS', 1, 3, 0", 4),
            ("406, , 3, 'DIPS', 1, 3, 0", 4),
            ("406, 2, 3, , 1, 3, 0", 4),
        ]),
        ("type406_form24_entity_table_boundary_follows_definition_lists", 24, 1, &[], &[3], &[], &[
            ("406, 5, 1, 1, 'TOP1', 1, 'SIGNAL_T', 1, 3, 0", 7),
            ("406, 9, 2, 10, 'TOP1', 1, 'SIGNAL_T', 20, 'CORE', 0, 'UNDEFINED', 1, 3, 0", 11),
            ("406, 5, 1, 1, 'TOP1', 1, 1, 1, 3, 0", 7),
        ]),
        ("type406_form25_entity_table_boundary_follows_level_lists", 25, 1, &[], &[3], &[], &[
            ("406, 3, 'BOARD', 1, 10, 1, 3, 0", 5),
            ("406, 5, 'BOARD', 3, 10, 20, 30, 1, 3, 0", 7),
            ("406, 3, 'BOARD', 1, '1HX', 1, 3, 0", 5),
        ]),
        ("type406_form26_entity_table_boundary_follows_fixed_values", 26, 1, &[], &[3], &[], &[
            ("406, 3, 0.8, 0.7, 5, 1, 3, 0", 5),
            ("406, 3, 'BAD', 0.7, 6, 1, 3, 0", 5),
        ]),
        ("type406_form27_entity_table_boundary_follows_np_and_value_pair_count", 27, 5, D27, &[1], &[3], &[
            ("406, 4, 'PROPTEST', 1, 1, 17, 1, 1, 1, 3", 6),
            ("406, 6, 'PROPTEST', 2, 1, 17, 3, 'HELLO', 1, 1, 1, 3", 8),
        ]),
        ("type406_form28_entity_table_boundary_follows_fixed_values", 28, 1, &[], &[3], &[], &[
            ("406, 6, 0, 2, 1, 'MM', 0, 3, 1, 3, 0", 8),
            ("406, 6, 0, 2, , 'MM', 0, 3, 1, 3, 0", 8),
            ("406, 6, 9, 2, 1, 'MM', 2, 3, 1, 3, 0", 8),
        ]),
        ("type406_form29_entity_table_boundary_follows_fixed_values", 29, 1, &[], &[3], &[], &[
            ("406, 8, 0, 2, 2, 0.1, -0.1, 0, 0, 3, 1, 3, 0", 10),
            ("406, 8, 0, 2, , 0.1, -0.1, 0, 0, 3, 1, 3, 0", 10),
            ("406, 8, 0, '2', 2, 0.1, -0.1, 0, 0, 3, 1, 3, 0", 10),
        ]),
        ("type406_form30_entity_table_boundary_follows_fixed_np_and_note_count (no notes)", 30, 3, D30, &[], &[5], &[
            ("406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, 0, 0, 1, 5", 14),
        ]),
        ("type406_form30_entity_table_boundary_follows_fixed_np_and_note_count (one note)", 30, 3, D30, &[1], &[5], &[
            ("406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, 1, 1, 1, 1, 1, 1, 1, 5", 17),
        ]),
        ("type406_form31_entity_table_boundary_follows_fixed_corners", 31, 1, &[], &[3], &[], &[
            ("406, 8, 0, 0, 2, 0, 2, 1, 0, 1, 1, 3, 0", 10),
            ("406, 8, 0, 0, '2', 0, 2, 1, 0, 1, 1, 3, 0", 10),
        ]),
        ("type406_form32_entity_table_boundary_follows_fixed_values", 32, 1, &[], &[3], &[], &[
            ("406, 3, 'JANE', 'ENG', '20260714.123456', 1, 3, 0", 5),
            ("406, 3, 1, 'ENG', '20260714.123456', 1, 3, 0", 5),
            ("406, 3, 'JANE', 1, '20260714.123456', 1, 3, 0", 5),
            ("406, 3, 'JANE', 'ENG', 4, 1, 3, 0", 5),
        ]),
        ("type406_form33_entity_table_boundary_follows_fixed_values", 33, 1, &[], &[3], &[], &[
            ("406, 2, 2, 'C', 1, 3, 0", 4),
            ("406, 2, 'NO', 'C', 1, 3, 0", 4),
            ("406, 2, 2, 1, 1, 3, 0", 4),
            ("406, 2, 2, , 1, 3, 0", 4),
        ]),
        ("type406_form34_and_form35_entity_table_boundary_follows_text_score_ranges (34)", 34, 3, D34, &[1], &[], &[
            ("406, 4, 1, 1, 2, 4, 1, 1, 0", 6),
            ("406, 7, 2, 1, 2, 4, 2, 1, 3, 1, 1, 0", 9),
            ("406, 4, 1, 1, 1, 2, 1, 1, 0", 6),
        ]),
        ("type406_form34_and_form35_entity_table_boundary_follows_text_score_ranges (35)", 35, 3, D35, &[1], &[], &[
            ("406, 4, 1, 1, 2, 4, 1, 1, 0", 6),
            ("406, 7, 2, 1, 2, 4, 2, 1, 3, 1, 1, 0", 9),
            ("406, 4, 1, 1, '1', 2, 1, 1, 0", 6),
        ]),
        ("type406_form36_entity_table_boundary_follows_np_arity", 36, 1, D36, &[3], &[5], &[
            ("406, 1, 1, 1, 3, 1, 5", 3),
            ("406, 2, 2, 1, 1, 3, 1, 5", 4),
            ("406, 2, 2, '1', 1, 3, 1, 5", 4),
        ]),
        ("type406_implementor_defined_forms_use_common_count_boundary (5557)", 5557, 1, D5557, &[3], &[5], &[
            ("406, 1, 42, 1, 3, 1, 5", 3),
        ]),
        ("type406_implementor_defined_forms_use_common_count_boundary (6007)", 6007, 1, D6007, &[3], &[5], &[
            ("406, 2, 10, 20, 1, 3, 1, 5", 4),
        ]),
        ("type406_implementor_defined_forms_use_common_count_boundary (9999)", 9999, 1, D9999, &[3], &[], &[
            ("406, 2, 10, 20, 1, 3, 0", 4),
        ]),
    ];

    for &(name, form, seq, custom_dir, assocs, props, records) in cases {
        let entries = prop_dir(form, custom_dir);
        let directory = by_sequence(&entries);
        for &(spec, expected_start) in records {
            let record = parsed_record(seq, spec);
            if form >= 5000 {
                assert_eq!(
                    entity_primary_end(&record, &directory),
                    Some(expected_start),
                    "{name}"
                );
            }
            if form == 11 && expected_start == 20 {
                assert_eq!(valid_generic_starts(&record, &directory).len(), 2, "{name}");
            }
            assert_case_sole_groups(name, &record, &directory, expected_start, assocs, props);
        }
    }

    for (name, seq, dir, spec, expected_start) in [
        (
            "type406_form11_complete_nested_span_keeps_boundary_with_invalid_value",
            5_u32,
            D11,
            "406, 4, 5, 1, 0, 'bad', 1, 1, 1, 3",
            6_usize,
        ),
        (
            "type406_form27_complete_counted_span_keeps_boundary_with_invalid_value_type",
            5,
            D27,
            "406, 4, 'PROPTEST', 1, 7, 17, 1, 1, 1, 3",
            6,
        ),
        (
            "type406_form30_complete_counted_span_keeps_boundary_with_wrong_note_type",
            3,
            D30,
            "406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, 1, 'bad', 1, 1, 1, 1, 1, 5",
            17,
        ),
    ] {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        let record = parsed_record(seq, spec);
        let groups = assert_sole_boundary(&record, &directory, expected_start);
        assert_eq!(groups.token_start, expected_start, "{name}");
    }
}

#[test]
fn type406_table_boundaries_precede_generic_candidates() {
    enum Expect<'a> {
        NoGroups,
        SoleGroups(usize, &'a [u32], &'a [u32]),
    }

    // (case_name, form, seq, custom_dir, spec, generic_starts, expect)
    type Row<'a> = (
        &'a str,
        i64,
        u32,
        &'a [(u32, i64, i64)],
        &'a str,
        &'a [usize],
        Expect<'a>,
    );
    let cases: &[Row<'_>] = &[
        (
            "type406_form1_table_boundary_precedes_generic_candidate",
            1,
            1,
            D1,
            "406, 1, 1, 1, 3, 2, 5, 7",
            &[2],
            Expect::SoleGroups(3, &[3], &[5, 7]),
        ),
        (
            "type406_form2_table_boundary_precedes_generic_candidate",
            2,
            1,
            &[],
            "406, 3, 0, 1, 1, 3, 0",
            &[4],
            Expect::NoGroups,
        ),
        (
            "type406_form3_table_boundary_precedes_generic_candidate",
            3,
            1,
            &[],
            "406, 2, 1, 3, 0",
            &[2],
            Expect::NoGroups,
        ),
        (
            "type406_forms5_and7_table_boundaries_precede_generic_candidates (form 5)",
            5,
            1,
            &[],
            "406, 5, 1, 0, 2, 1, 4, 3, 3, 3, 3, 0",
            &[7, 6],
            Expect::SoleGroups(7, &[3; 3], &[]),
        ),
        (
            "type406_forms5_and7_table_boundaries_precede_generic_candidates (form 7)",
            7,
            1,
            &[],
            "406, 1, 4, 3, 3, 3, 3, 0",
            &[3, 2],
            Expect::SoleGroups(3, &[3; 3], &[]),
        ),
        (
            "type406_form6_table_boundary_precedes_generic_candidate",
            6,
            1,
            &[],
            "406, 5, 1, 2, 1, 2, 8, 6, 3, 3, 3, 3, 3, 3, 0",
            &[7, 10],
            Expect::SoleGroups(7, &[3; 6], &[]),
        ),
        (
            "type406_form8_table_boundary_precedes_generic_candidate",
            8,
            1,
            &[],
            "406, 1, 1, 3, 0",
            &[2],
            Expect::NoGroups,
        ),
        (
            "type406_form9_table_boundary_precedes_generic_candidate",
            9,
            1,
            &[],
            "406, 4, 'GENERIC', 'MIL123', 'VEND42', 1, 3, 0",
            &[5],
            Expect::NoGroups,
        ),
        (
            "type406_form10_table_boundary_precedes_generic_candidate",
            10,
            1,
            &[],
            "406, 6, 1, 0, 1, 0, 1, 1, 3, 0",
            &[7],
            Expect::NoGroups,
        ),
        (
            "type406_form12_table_boundary_beats_generic_alternatives",
            12,
            5,
            D12,
            "406, 2, 'BASE.IGS', 2, 1, 1, 0",
            &[],
            Expect::SoleGroups(4, &[1], &[]),
        ),
        (
            "type406_form13_table_boundary_precedes_generic_candidate (np 2)",
            13,
            1,
            &[],
            "406, 2, 2.5, 1, 3, 0",
            &[3],
            Expect::NoGroups,
        ),
        (
            "type406_form13_table_boundary_precedes_generic_candidate (np 3)",
            13,
            1,
            &[],
            "406, 3, 2.5, 'AWG', 1, 3, 0",
            &[4],
            Expect::NoGroups,
        ),
        (
            "type406_form14_table_boundary_precedes_generic_candidate",
            14,
            1,
            &[],
            "406, 2, 'FLOW', 'MOD', 5, 3, 3, 3, 3, 3, 0",
            &[4, 6],
            Expect::SoleGroups(4, &[3; 5], &[]),
        ),
        (
            "type406_form15_table_boundary_precedes_generic_candidate",
            15,
            1,
            &[],
            "406, 1, 1, 3, 0",
            &[2],
            Expect::NoGroups,
        ),
        (
            "type406_drawing_property_boundary_precedes_generic_candidate (form 16)",
            16,
            1,
            D16,
            "406, 2, 10, 1, 3, 2, 5, 7",
            &[3],
            Expect::NoGroups,
        ),
        (
            "type406_drawing_property_boundary_precedes_generic_candidate (form 17)",
            17,
            1,
            D17,
            "406, 2, 2, 1, 3, 2, 5, 7",
            &[3],
            Expect::NoGroups,
        ),
        (
            "type406_fixed_property_table_precedes_generic_candidates (form 18)",
            18,
            1,
            &[],
            "406, 1, 25, 6, 3, 3, 3, 3, 3, 3, 0",
            &[3, 6],
            Expect::SoleGroups(3, &[3; 6], &[]),
        ),
        (
            "type406_form19_table_boundary_precedes_generic_candidate",
            19,
            1,
            &[],
            "406, 1, 12, 6, 3, 3, 3, 3, 3, 3, 0",
            &[3, 6],
            Expect::SoleGroups(3, &[3; 6], &[]),
        ),
        (
            "type406_fixed_property_table_precedes_generic_candidates (form 20)",
            20,
            1,
            &[],
            "406, 1, 1, 6, 3, 3, 3, 3, 3, 3, 0",
            &[3, 6],
            Expect::SoleGroups(3, &[3; 6], &[]),
        ),
        (
            "type406_fixed_property_table_precedes_generic_candidates (form 21)",
            21,
            1,
            &[],
            "406, 1, 0, 6, 3, 3, 3, 3, 3, 3, 0",
            &[3, 6],
            Expect::SoleGroups(3, &[3; 6], &[]),
        ),
        (
            "type406_fixed_property_table_precedes_generic_candidates (form 22)",
            22,
            1,
            &[],
            "406, 9, 1, 1, 1, 10, 20, 1, 2, 3, 4, 6, 3, 3, 3, 3, 3, 3, 0",
            &[11, 14],
            Expect::SoleGroups(11, &[3; 6], &[]),
        ),
        (
            "type406_fixed_property_table_precedes_generic_candidates (form 23)",
            23,
            1,
            &[],
            "406, 2, 3, 4, 6, 3, 3, 3, 3, 3, 3, 0",
            &[4, 7],
            Expect::SoleGroups(4, &[3; 6], &[]),
        ),
        (
            "type406_form24_table_boundary_precedes_generic_candidate",
            24,
            1,
            &[],
            "406, 5, 1, 1, 'TOP1', 1, 1, 3, 0",
            &[6],
            Expect::NoGroups,
        ),
        (
            "type406_form25_table_boundary_precedes_generic_candidate",
            25,
            1,
            &[],
            "406, 3, 'BOARD', 1, 1, 3, 0",
            &[4],
            Expect::NoGroups,
        ),
        (
            "type406_form26_table_boundary_precedes_generic_candidate",
            26,
            1,
            &[],
            "406, 3, 0.8, 0.7, 1, 3, 0",
            &[4],
            Expect::NoGroups,
        ),
        (
            "type406_form28_table_boundary_precedes_generic_candidate",
            28,
            1,
            &[],
            "406, 6, 0, 2, 1, 'MM', 0, 1, 3, 0",
            &[7],
            Expect::NoGroups,
        ),
        (
            "type406_form29_table_boundary_precedes_generic_candidate",
            29,
            1,
            &[],
            "406, 8, 0, 2, 2, 0.1, -0.1, 0, 0, 3, 1, 3, 0",
            &[8],
            Expect::SoleGroups(10, &[3], &[]),
        ),
        (
            "type406_form31_table_boundary_precedes_generic_candidate",
            31,
            1,
            &[],
            "406, 8, 0, 0, 2, 0, 2, 1, 0, 3, 1, 3, 0",
            &[8],
            Expect::SoleGroups(10, &[3], &[]),
        ),
        (
            "type406_form32_table_boundary_precedes_generic_candidate",
            32,
            1,
            &[],
            "406, 3, 'JANE', 'ENG', 4, 3, 3, 3, 3, 0",
            &[4, 5],
            Expect::SoleGroups(5, &[3, 3, 3], &[]),
        ),
        (
            "type406_form33_table_boundary_precedes_generic_candidate",
            33,
            1,
            &[],
            "406, 2, 2, 'C', 5, 3, 3, 3, 3, 3, 0",
            &[4, 6],
            Expect::SoleGroups(4, &[3; 5], &[]),
        ),
        (
            "type406_form36_table_boundary_precedes_generic_candidate",
            36,
            1,
            D36,
            "406, 1, 1, 2, 3, 3, 1, 5",
            &[2],
            Expect::SoleGroups(3, &[3, 3], &[5]),
        ),
    ];

    for (name, form, seq, custom_dir, spec, expected_generic, expect) in cases {
        let entries = prop_dir(*form, custom_dir);
        let directory = by_sequence(&entries);
        let record = parsed_record(*seq, spec);
        let generic = generic_starts(&record);
        if *form == 2 {
            assert_eq!(generic, *expected_generic, "{name}");
        } else {
            for &start in *expected_generic {
                assert!(generic.contains(&start), "{name}: {generic:?}");
            }
        }
        if *form == 12 {
            assert_eq!(valid_generic_starts(&record, &directory).len(), 2, "{name}");
        }
        match expect {
            Expect::NoGroups => assert_case_no_groups(name, &record, &directory),
            Expect::SoleGroups(start, assocs, props) => {
                assert_case_sole_groups(name, &record, &directory, *start, assocs, props);
            }
        }
    }
}

#[test]
fn type406_malformed_np_or_span_does_not_enable_generic_recovery() {
    type Row<'a> = (&'a str, i64, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let cases: &[Row<'_>] = &[
        (
            "type406_form1_malformed_np_or_span_does_not_enable_generic_recovery",
            1,
            1,
            &[],
            &[
                "406, 1.0, 5, 1, 3, 0",
                "406, , 5, 1, 3, 0",
                "406, 0, 5, 1, 3, 0",
                "406, 5, 5, 1, 3, 0",
                "406, 4, 5, 6",
            ],
        ),
        (
            "type406_form2_malformed_np_or_span_does_not_enable_generic_recovery",
            2,
            1,
            &[],
            &[
                "406, 2, 0, 1, 1, 3, 0",
                "406, 4, 0, 1, 2, 3, 0",
                "406, 3, 0, 1",
                "406, 3.0, 0, 1, 2, 1, 3, 0",
            ],
        ),
        (
            "type406_form3_malformed_np_or_span_does_not_enable_generic_recovery",
            3,
            1,
            &[],
            &[
                "406, 1, 17, 'POWER', 1, 3, 0",
                "406, 2, 17",
                "406, 2, 17, 1, 3, 0",
            ],
        ),
        (
            "type406_forms5_and7_truncated_primary_or_group_does_not_enable_generic_recovery (5)",
            5,
            1,
            &[],
            &["406, 5, 1, 0, 2, 1", "406, 5, 1, 0, 2, 1, 0, 3, 3"],
        ),
        (
            "type406_forms5_and7_truncated_primary_or_group_does_not_enable_generic_recovery (7)",
            7,
            1,
            &[],
            &["406, 1, 1", "406, 1, 1, 3, 3"],
        ),
        (
            "type406_form6_truncated_primary_or_group_does_not_enable_generic_recovery",
            6,
            1,
            &[],
            &["406, 5, 1, 2, 1, 2", "406, 5, 1, 2, 1, 2, 8, 1, 3"],
        ),
        (
            "type406_form8_malformed_np_or_span_does_not_enable_generic_recovery",
            8,
            1,
            &[],
            &["406, 2, 'PA7', 1, 3, 0", "406, 1"],
        ),
        (
            "type406_form9_malformed_np_or_span_does_not_enable_generic_recovery",
            9,
            1,
            &[],
            &[
                "406, 3, 'GENERIC', 'MIL123', 'VEND42', 1, 3, 0",
                "406, 4, 'GENERIC', 'MIL123', 'VEND42'",
            ],
        ),
        (
            "type406_form10_malformed_np_or_span_does_not_enable_generic_recovery",
            10,
            1,
            &[],
            &["406, 5, 1, 0, 1, 0, 1, 1, 3, 0", "406, 6, 1, 0, 1, 0, 1"],
        ),
        (
            "type406_form11_malformed_nested_counts_do_not_enable_generic_recovery",
            11,
            5,
            D11,
            &[
                "406, 6, 5, 2, 0, 33, 46, 1, 1, 1, 3",
                "406, 3, 5, 0, 0, 1, 1, 1, 3",
                "406, 3, 5, -1, 0, 1, 1, 1, 3",
                "406, 7, 5, 1, '1', 1, 33, 46, 1, 1, 1, 3",
                "406, 5, 5, 1, 1, 1, 0, 1, 1, 1, 3",
                "406, 5, 5, 1, 1, 1, -1, 1, 1, 1, 3",
                "406, 5, 5, 1, 1, 1, '2', 1, 1, 1, 3",
                "406, 9, 5, 1, 1, 1, 2, 10, 1",
                "406, 5, 5, 2, 0, 33",
                "406, 5, 5, 1, 1, 1, i64::MAX",
            ],
        ),
        (
            "type406_form12_malformed_count_or_name_list_do_not_enable_generic_recovery",
            12,
            5,
            D12,
            &[
                "406",
                "406, 0, 1, 1, 0",
                "406, -1, 1, 1, 0",
                "406, '1', 1, 1, 0",
                "406, 2, 'BASE.IGS'",
                "406, 1, 'BASE.IGS', 'EXTRA.IGS', 1, 1, 0",
                "406, i64::MAX, 1, 1, 0",
            ],
        ),
        (
            "type406_form13_malformed_np_or_span_does_not_enable_generic_recovery",
            13,
            1,
            &[],
            &["406, 4, 2.5, 'AWG', 1, 3, 0", "406, 3, 2.5, 'AWG'"],
        ),
        (
            "type406_form14_malformed_count_or_span_does_not_enable_generic_recovery",
            14,
            1,
            &[],
            &[
                "406, 1.0, 'FLOW', 1, 3, 0",
                "406, , 'FLOW', 1, 3, 0",
                "406, 0, 'FLOW', 1, 3, 0",
                "406, -1, 'FLOW', 1, 3, 0",
                "406, 3, 'FLOW', 'MOD', 1, 3, 0",
                "406, 2, 'FLOW'",
                "406, 1, 'FLOW', 1, 3",
            ],
        ),
        (
            "type406_form15_malformed_np_or_span_does_not_enable_generic_recovery",
            15,
            1,
            &[],
            &["406, 2, 'USERNM', 1, 3, 0", "406, 1, 'USERNM'", "406, 1"],
        ),
        (
            "type406_drawing_property_malformed_np_or_span_does_not_enable_generic_recovery (16)",
            16,
            1,
            &[],
            &[
                "406, 2.0, 10, 20, 1, 3, 0",
                "406, , 10, 20, 1, 3, 0",
                "406, 0, 10, 20, 1, 3, 0",
                "406, 2, 10",
            ],
        ),
        (
            "type406_drawing_property_malformed_np_or_span_does_not_enable_generic_recovery (17)",
            17,
            1,
            &[],
            &[
                "406, 2.0, 2, 'MM', 1, 3, 0",
                "406, , 2, 'MM', 1, 3, 0",
                "406, 0, 2, 'MM', 1, 3, 0",
                "406, 2, 2",
            ],
        ),
        (
            "type406_fixed_property_truncation_suppresses_generic_recovery (form 18)",
            18,
            1,
            &[],
            &["406, 1, 25.0", "406, 1, 25.0, 1, 3"],
        ),
        (
            "type406_form19_malformed_np_or_span_does_not_enable_generic_recovery",
            19,
            1,
            &[],
            &["406, 1, 12", "406, 1, 12, 1, 3"],
        ),
        (
            "type406_fixed_property_truncation_suppresses_generic_recovery (form 20)",
            20,
            1,
            &[],
            &["406, 1, 1", "406, 1, 1, 1, 3"],
        ),
        (
            "type406_fixed_property_truncation_suppresses_generic_recovery (form 21)",
            21,
            1,
            &[],
            &["406, 1, 0", "406, 1, 0, 1, 3"],
        ),
        (
            "type406_fixed_property_truncation_suppresses_generic_recovery (form 22)",
            22,
            1,
            &[],
            &[
                "406, 9, 1, 1, 1, 10.0, 20.0, 1.5, 2.5, 3",
                "406, 9, 1, 1, 1, 10.0, 20.0, 1.5, 2.5, 3, 4, 1, 3",
            ],
        ),
        (
            "type406_fixed_property_truncation_suppresses_generic_recovery (form 23)",
            23,
            1,
            &[],
            &["406, 2, 3", "406, 2, 3, 'DIPS', 1, 3"],
        ),
        (
            "type406_form24_malformed_np_or_span_does_not_enable_generic_recovery",
            24,
            1,
            &[],
            &[
                "406, 6, 1, 1, 'TOP1', 1, 'SIGNAL_T', 1, 3, 0",
                "406, 5, 0, 1, 3, 0",
                "406, 5, 1, 1, 'TOP1', 1",
            ],
        ),
        (
            "type406_form25_malformed_np_or_span_does_not_enable_generic_recovery",
            25,
            1,
            &[],
            &[
                "406, 4, 'BOARD', 1, 10, 1, 3, 0",
                "406, 2, 'BOARD', 0, 1, 3, 0",
                "406, 3, 'BOARD', 1",
                "406, 3, 'BOARD', 1, 10",
            ],
        ),
        (
            "type406_form26_malformed_np_or_span_does_not_enable_generic_recovery",
            26,
            1,
            &[],
            &[
                "406, 4, 0.8, 0.7, 5, 1, 3, 0",
                "406, , 0.8, 0.7, 5, 1, 3, 0",
                "406, 3, 0.8, 0.7",
            ],
        ),
        (
            "type406_form27_malformed_np_or_value_count_does_not_enable_generic_recovery",
            27,
            5,
            D27,
            &[
                "406, 5, 'PROPTEST', 1, 1, 17, 1, 1, 1, 3",
                "406, 2, 'PROPTEST', 0, 1, 1, 1, 3",
                "406, 2, 'PROPTEST', -1, 1, 1, 1, 3",
                "406, 2, 'PROPTEST', '1', 1, 17, 1, 1, 1, 3",
                "406, 4, 'PROPTEST', 1, 1",
            ],
        ),
        (
            "type406_form28_malformed_np_or_span_does_not_enable_generic_recovery",
            28,
            1,
            &[],
            &[
                "406, 7, 0, 2, 1, 'MM', 0, 3, 1, 3, 0",
                "406, , 0, 2, 1, 'MM', 0, 3, 1, 3, 0",
                "406, 6, 0, 2, 1, 'MM', 0",
            ],
        ),
        (
            "type406_form29_malformed_np_or_span_does_not_enable_generic_recovery",
            29,
            1,
            &[],
            &[
                "406, 7, 0, 2, 2, 0.1, -0.1, 0, 0, 3, 1, 3, 0",
                "406, , 0, 2, 2, 0.1, -0.1, 0, 0, 3, 1, 3, 0",
                "406, 8, 0, 2, 2, 0.1, -0.1, 0",
                "406, 8, 0, 2, 2, 0.1, -0.1, 0, 0",
            ],
        ),
        (
            "type406_form30_malformed_np_or_note_count_does_not_enable_generic_recovery",
            30,
            3,
            D30,
            &[
                "406, 15, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, 0, 0, 1, 5",
                "406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, -1, 0, 1, 5",
                "406, 15, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, 1, 1, 1, 1, 1, 3, 1, 5",
                "406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, '1', 0, 1, 5",
                "406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12, 1, 1, 1",
                "406, 14, 0, 1, 1, 3, 0, 0, 1, 0, 0, 0, 12",
            ],
        ),
        (
            "type406_form31_malformed_np_or_span_does_not_enable_generic_recovery",
            31,
            1,
            &[],
            &[
                "406, 7, 0, 0, 2, 0, 2, 1, 0, 1, 1, 3, 0",
                "406, , 0, 0, 2, 0, 2, 1, 0, 1, 1, 3, 0",
                "406, 8, 0, 0, 2, 0, 2, 1",
                "406, 8, 0, 0, 2, 0, 2, 1, 0",
            ],
        ),
        (
            "type406_form32_malformed_np_or_span_does_not_enable_generic_recovery",
            32,
            1,
            &[],
            &[
                "406, 3.0, 'JANE', 'ENG', '20260714.123456', 1, 3, 0",
                "406, , 'JANE', 'ENG', '20260714.123456', 1, 3, 0",
                "406, 0, 'JANE', 'ENG', '20260714.123456', 1, 3, 0",
                "406, 2, 'JANE', 'ENG', '20260714.123456', 1, 3, 0",
                "406, 3, 'JANE', 'ENG'",
            ],
        ),
        (
            "type406_form33_malformed_np_or_span_does_not_enable_generic_recovery",
            33,
            1,
            &[],
            &[
                "406, 2.0, 2, 'C', 1, 3, 0",
                "406, , 2, 'C', 1, 3, 0",
                "406, 0, 2, 'C', 1, 3, 0",
                "406, -1, 2, 'C', 1, 3, 0",
                "406, 3, 2, 'C', 1, 3, 0",
                "406, 2, 2",
                "406, 2, 2, 'C', 1, 3",
            ],
        ),
        (
            "type406_form34_and_form35_malformed_counts_do_not_enable_generic_recovery",
            34,
            3,
            D34,
            &[
                "406, 1, 0, 1, 1, 0",
                "406, 1, -1, 1, 1, 0",
                "406, 5, 1, 1, 1, 1, 1, 0",
                "406, 4, 1, 1, 1",
                "406",
                "406, 4, '1', 1, 1, 0",
            ],
        ),
        (
            "type406_form36_malformed_np_or_span_does_not_enable_generic_recovery",
            36,
            1,
            D36,
            &[
                "406, 0, 1, 1, 3, 1, 5",
                "406, 3, 1, 1, 3, 1, 5",
                "406, , 1, 1, 3, 1, 5",
                "406, 1, 1",
                "406, 2, 1",
            ],
        ),
    ];

    for &(name, form, seq, custom_dir, records) in cases {
        let entries = prop_dir(form, custom_dir);
        let directory = by_sequence(&entries);
        for &spec in records {
            assert_case_no_groups(name, &parsed_record(seq, spec), &directory);
        }
    }

    let impl_entries = property_table_entries(6007);
    let impl_dir = by_sequence(&impl_entries);
    let impl_name =
        "type406_implementor_defined_malformed_count_or_span_suppresses_generic_recovery";
    for (spec, expected_end) in [
        ("406, 2.0, 10, 20, 1, 3, 0", 7),
        ("406, 0, 10, 20, 1, 3, 0", 7),
        ("406, 2, 10, 20, 2, 3", 4),
    ] {
        let record = parsed_record(1, spec);
        assert_eq!(
            entity_primary_end(&record, &impl_dir),
            Some(expected_end),
            "{impl_name}"
        );
        assert_case_no_groups(impl_name, &record, &impl_dir);
    }
}
