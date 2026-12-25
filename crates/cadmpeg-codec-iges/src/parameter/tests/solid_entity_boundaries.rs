// SPDX-License-Identifier: Apache-2.0

use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::boundary_entries;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::parsed_record;
use super::valid_generic_starts;

#[test]
fn solid_entity_boundaries_follow_primary_fields_and_defaults() {
    type Row<'a> = (
        &'a str,
        u32,
        i64,
        &'a [i64],
        u32,
        u32,
        usize,
        &'a str,
        &'a str,
    );
    let cases: &[Row<'_>] = &[
        (
            "type150_form0_boundary_follows_twelve_primary_fields_and_defaults",
            7,
            150,
            &[0],
            1,
            3,
            13,
            "150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3",
            "150, 2, 3, 4, , , , , , , , , , 1, 1, 1, 3",
        ),
        (
            "type152_form0_boundary_follows_thirteen_primary_fields_and_defaults",
            7,
            152,
            &[0],
            1,
            3,
            14,
            "152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3",
            "152, 4, 3, 2, 1, , , , , , , , , , 1, 1, 1, 3",
        ),
        (
            "type154_form0_boundary_follows_eight_primary_fields_and_defaults",
            7,
            154,
            &[0],
            1,
            3,
            9,
            "154, 5, 2, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3",
            "154, 5, 2, , , , , , , 1, 1, 1, 3",
        ),
        (
            "type156_form0_boundary_follows_nine_primary_fields_and_defaults",
            7,
            156,
            &[0],
            1,
            3,
            10,
            "156, 5, 3, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3",
            "156, 5, 3, , , , , , , , 1, 1, 1, 3",
        ),
        (
            "type158_form0_boundary_follows_four_primary_fields_and_defaults",
            7,
            158,
            &[0],
            1,
            3,
            5,
            "158, 2, 1, 2, 3, 1, 1, 1, 3",
            "158, 2, , , , 1, 1, 1, 3",
        ),
        (
            "type160_form0_boundary_follows_eight_primary_fields_and_defaults",
            7,
            160,
            &[0],
            1,
            3,
            9,
            "160, 4, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3",
            "160, 4, 1, , , , , , , 1, 1, 1, 3",
        ),
        (
            "type168_form0_boundary_follows_twelve_primary_fields_and_defaults",
            7,
            168,
            &[0],
            1,
            3,
            13,
            "168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3",
            "168, 4, 3, 2, , , , , , , , , , 1, 1, 1, 3",
        ),
        (
            "type162_forms_follow_eight_primary_fields_and_defaults",
            9,
            162,
            &[0, 1],
            3,
            7,
            9,
            "162, 5, 1, 1, 2, 3, 0, 0, 1, 1, 3, 1, 7",
            "162, 5, , , , , , , , 1, 3, 1, 7",
        ),
        (
            "type164_form0_boundary_follows_five_primary_fields_and_defaults",
            9,
            164,
            &[0],
            3,
            7,
            6,
            "164, 5, 5, 0, 0, 1, 1, 3, 1, 7",
            "164, 5, 5, , , , 1, 3, 1, 7",
        ),
    ];

    for &(name, seq, entity_type, forms, assoc, prop, start, explicit, omitted) in cases {
        for &form in forms {
            let entries = boundary_entries(
                assoc,
                prop,
                directory_target_with_form(seq, entity_type, form),
            );
            let directory = by_sequence(&entries);
            for spec in [explicit, omitted] {
                assert_case_sole_groups(
                    name,
                    &parsed_record(seq, spec),
                    &directory,
                    start,
                    &[assoc],
                    &[prop],
                );
            }
        }
    }
}

#[test]
fn solid_entity_table_boundaries_precede_valid_generic_alternatives() {
    type Row<'a> = (
        &'a str,
        u32,
        i64,
        &'a [i64],
        bool,
        u32,
        u32,
        usize,
        &'a [usize],
        &'a str,
    );
    let cases: &[Row<'_>] = &[
        (
            "type150_table_boundary_precedes_valid_generic_alternative",
            7,
            150,
            &[0],
            false,
            1,
            3,
            13,
            &[12, 13],
            "150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0, 2, 1, 1, 1, 3",
        ),
        (
            "type152_table_boundary_precedes_valid_generic_alternative",
            7,
            152,
            &[0],
            false,
            1,
            3,
            14,
            &[13, 14],
            "152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0, 2, 1, 1, 1, 3",
        ),
        (
            "type154_table_boundary_precedes_valid_generic_alternative",
            7,
            154,
            &[0],
            false,
            1,
            3,
            9,
            &[8, 9],
            "154, 5, 2, 1, 2, 3, 0, 0, 2, 1, 1, 1, 3",
        ),
        (
            "type156_table_boundary_precedes_valid_generic_alternative",
            7,
            156,
            &[0],
            false,
            1,
            3,
            10,
            &[9, 10],
            "156, 5, 3, 1, 1, 2, 3, 0, 0, 2, 1, 1, 1, 3",
        ),
        (
            "type158_table_boundary_precedes_valid_generic_alternative",
            7,
            158,
            &[0],
            false,
            1,
            3,
            5,
            &[4, 5],
            "158, 2, 1, 2, 2, 1, 1, 1, 3",
        ),
        (
            "type160_table_boundary_precedes_valid_generic_alternative",
            7,
            160,
            &[0],
            false,
            1,
            3,
            9,
            &[8, 9],
            "160, 4, 1, 1, 2, 3, 0, 0, 2, 1, 1, 1, 3",
        ),
        (
            "type168_table_boundary_precedes_valid_generic_alternative",
            7,
            168,
            &[0],
            false,
            1,
            3,
            13,
            &[12, 13],
            "168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0, 2, 1, 1, 1, 3",
        ),
        (
            "type162_table_boundary_precedes_valid_generic_alternatives",
            9,
            162,
            &[0, 1],
            true,
            3,
            7,
            9,
            &[8, 9],
            "162, 5, 1, 1, 2, 3, 0, 0, 2, 1, 3, 1, 7",
        ),
        (
            "type164_table_boundary_precedes_valid_generic_alternative",
            9,
            164,
            &[0],
            true,
            3,
            7,
            6,
            &[5, 6],
            "164, 5, 5, 0, 0, 2, 1, 3, 1, 7",
        ),
    ];

    for &(
        name,
        seq,
        entity_type,
        forms,
        extra_assoc_1,
        assoc,
        prop,
        start,
        expected_generic,
        spec,
    ) in cases
    {
        for &form in forms {
            let entries = if extra_assoc_1 {
                dir_entries(&[
                    (1, 212, 0),
                    (assoc, 212, 0),
                    (prop, 406, 0),
                    (seq, entity_type, form),
                ])
            } else {
                boundary_entries(
                    assoc,
                    prop,
                    directory_target_with_form(seq, entity_type, form),
                )
                .to_vec()
            };
            let directory = by_sequence(&entries);
            let record = parsed_record(seq, spec);
            assert_eq!(
                valid_generic_starts(&record, &directory),
                expected_generic,
                "{name}"
            );
            assert_case_sole_groups(name, &record, &directory, start, &[assoc], &[prop]);
        }
    }
}

#[test]
fn solid_entity_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    type Row<'a> = (
        &'a str,
        u32,
        i64,
        &'a [i64],
        u32,
        u32,
        usize,
        &'a str,
        &'a [&'a str],
    );
    let cases: &[Row<'_>] = &[
        (
            "type150_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            150,
            &[0],
            1,
            3,
            13,
            "150, 2, 3, 4, 'bad', 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3",
            &[
                "150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0",
                "150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1",
            ],
        ),
        (
            "type152_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            152,
            &[0],
            1,
            3,
            14,
            "152, 4, 3, 2, 'bad', 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3",
            &[
                "152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0",
                "152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1",
            ],
        ),
        (
            "type154_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            154,
            &[0],
            1,
            3,
            9,
            "154, 5, 'bad', 1, 2, 3, 0, 0, 1, 1, 1, 1, 3",
            &[
                "154, 5, 2, 1, 2, 3, 0, 0",
                "154, 5, 2, 1, 2, 3, 0, 0, 1, 1, 1, 1",
            ],
        ),
        (
            "type156_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            156,
            &[0],
            1,
            3,
            10,
            "156, 5, 'bad', 1, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3",
            &[
                "156, 5, 3, 1, 1, 2, 3, 0, 0",
                "156, 5, 3, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1",
            ],
        ),
        (
            "type158_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            158,
            &[0],
            1,
            3,
            5,
            "158, 'bad', 1, 2, 3, 1, 1, 1, 3",
            &["158, 2, 1, 2", "158, 2, 1, 2, 3, 1, 1, 1"],
        ),
        (
            "type160_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            160,
            &[0],
            1,
            3,
            9,
            "160, 4, 'bad', 1, 1, 2, 3, 0, 1, 1, 1, 1, 3",
            &[
                "160, 4, 1, 1, 2, 3, 0, 0",
                "160, 4, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1",
            ],
        ),
        (
            "type168_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            7,
            168,
            &[0],
            1,
            3,
            13,
            "168, 4, 'bad', 2, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3",
            &[
                "168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0",
                "168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1",
            ],
        ),
        (
            "type162_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            9,
            162,
            &[0, 1],
            3,
            7,
            9,
            "162, 5, 'bad', 1, 2, 3, 0, 0, 1, 1, 3, 1, 7",
            &[
                "162, 5, 1, 1, 2, 3, 0, 0",
                "162, 5, 1, 1, 2, 3, 0, 0, 1, 1, 3, 1",
            ],
        ),
        (
            "type164_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            9,
            164,
            &[0],
            3,
            7,
            6,
            "164, 5, 'bad', 0, 0, 1, 1, 3, 1, 7",
            &["164, 5, 5, 0, 0", "164, 5, 5, 0, 0, 1, 1, 3, 1"],
        ),
    ];

    for &(name, seq, entity_type, forms, assoc, prop, start, wrong, truncated) in cases {
        for &form in forms {
            let entries = boundary_entries(
                assoc,
                prop,
                directory_target_with_form(seq, entity_type, form),
            );
            let directory = by_sequence(&entries);
            assert_case_wrong_and_truncated(name, seq, &directory, start, &[wrong], truncated);
        }
    }
}
