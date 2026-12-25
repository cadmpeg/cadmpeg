// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_boundary;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::boundary_entries;
use super::by_sequence;
use super::dir_entries;
use super::generic_starts;
use super::parse_tokens;
use super::parsed_record;
use super::token_parameter_record;
use super::valid_generic_starts;
use crate::test_support::directory_target;

#[test]
fn type212_and_213_note_boundaries_and_recovery() {
    // type212_table_boundary_precedes_valid_generic_alternative
    let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (7, 212, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(7, "212, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 2, 1, 3, 1, 5");
    assert_eq!(valid_generic_starts(&record, &directory), [13, 14]);
    assert_case_sole_groups(
        "type212_table_boundary_precedes_valid_generic_alternative",
        &record,
        &directory,
        14,
        &[3],
        &[5],
    );

    // type212_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover
    let entries = boundary_entries(3, 5, directory_target(7, 212));
    let directory = by_sequence(&entries);
    assert_case_wrong_and_truncated(
        "type212_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover",
        7,
        &directory,
        14,
        &[
            "212, 1, 1, 1, 1, 'bad', 0, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5",
            "212, 1, 1, 1, 1, 1, 0, 0, 9, 0, 0, 0, 0, 'A', 1, 3, 1, 5",
        ],
        &[
            "212, 1.5, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5",
            "212, , 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5",
            "212, i64::MAX, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5",
            "212, 1, 1, 1",
            "212, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1",
        ],
    );

    // type213_form0_follows_string_count
    let entries = boundary_entries(3, 5, directory_target(7, 213));
    let directory = by_sequence(&entries);
    let p213 = "213, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0";
    let blk_a = "1, 1, 1, 1, 0, 1, 0, '', 1, 1, 1, 1, FRAC_PI_2, 0, 0, 0, 0, 0, 0, 'A'";
    let blk_bc = "1, 1, 1, 1, 0, 1, 0, '', 2, 1, 1, 1, FRAC_PI_2, 0, 0, 0, 0, 0, 0, 'BC'";
    for (spec, expected_start) in [
        (format!("{p213}, 1, {blk_a}, 1, 3, 1, 5"), 33_usize),
        (format!("{p213}, 2, {blk_a}, {blk_bc}, 1, 3, 1, 5"), 53),
    ] {
        assert_case_sole_groups(
            "type213_form0_follows_string_count",
            &parsed_record(7, &spec),
            &directory,
            expected_start,
            &[3],
            &[5],
        );
    }

    // type213_table_boundary_precedes_valid_generic_alternative
    let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (7, 213, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(
        7,
        &format!("{p213}, 1, 1, 1, 1, 1, 0, 1, 0, '', 1, 1, 1, 1, FRAC_PI_2, 0, 0, 0, 0, 0, 0, 2, 1, 3, 1, 5"),
    );
    assert_eq!(valid_generic_starts(&record, &directory), [32, 33]);
    assert_case_sole_groups(
        "type213_table_boundary_precedes_valid_generic_alternative",
        &record,
        &directory,
        33,
        &[3],
        &[5],
    );

    // type213_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover
    let entries = boundary_entries(3, 5, directory_target(7, 213));
    let directory = by_sequence(&entries);
    let blk = parse_tokens(blk_a);
    for spec in [
        format!("{p213}, 1, 9, 1, 1, 1, 0, 1, 0, '', 1, 1, 1, 1, FRAC_PI_2, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5"),
        format!("{p213}, 1, 1, 1, 1, 1, 0, 'bad', 0, '', 1, 1, 1, 1, FRAC_PI_2, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5"),
    ] {
        assert_case_sole_boundary(
            "type213_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover",
            &parsed_record(7, &spec),
            &directory,
            33,
        );
    }
    let mut malformed = vec![
        parse_tokens(&format!("{p213}, 1.5, 1, 3, 1, 5")),
        parse_tokens(&format!("{p213}, , 1, 3, 1, 5")),
        parse_tokens(&format!("{p213}, 0, 1, 3, 1, 5")),
        parse_tokens(&format!("{p213}, -1, 1, 3, 1, 5")),
        parse_tokens(&format!("{p213}, i64::MAX, 1, 3, 1, 5")),
        parse_tokens("213, 1, 1, 0"),
    ];
    let mut trunc_blk = parse_tokens(&format!("{p213}, 1"));
    trunc_blk.extend(blk.iter().take(19).cloned());
    malformed.push(trunc_blk);
    let mut partial_blk = parse_tokens(&format!("{p213}, 2"));
    partial_blk.extend(blk.iter().cloned());
    partial_blk.extend(blk.iter().take(9).cloned());
    malformed.push(partial_blk);
    malformed.push(parse_tokens(&format!("{p213}, 1, {blk_a}, 1")));
    for values in malformed {
        assert_case_no_groups(
            "type213_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover",
            &token_parameter_record(7, values),
            &directory,
        );
    }
}

#[test]
fn entity_table_forms_boundaries_follow_declared_fields() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a [u32],
        &'a [u32],
        &'a [(&'a str, usize)],
    );
    let cases: &[Row<'_>] = &[
        ("type228_form0_entity_table_boundary_follows_geometry_and_leader_lists", 17,
            &[(1, 212, 0), (5, 406, 0), (17, 228, 0)], &[1], &[5], &[
                ("228, 9, 1, 7, 0, 1, 1, 1, 5", 5),
                ("228, 9, 2, 7, 13, 1, 11, 1, 1, 1, 5", 7),
                ("228, 9, 1, 7, 2, 11, 15, 1, 1, 1, 5", 7),
            ]),
        ("type410_entity_table_boundaries_follow_view_fields (form 0)", 9,
            &[(3, 212, 0), (9, 410, 0)], &[3], &[], &[
                ("410, 1, 1, 0, 0, 0, 0, 0, 0, 1, 3, 0", 9),
            ]),
        ("type410_entity_table_boundaries_follow_view_fields (form 1)", 9,
            &[(3, 212, 0), (9, 410, 1)], &[3], &[], &[
                ("410, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 10, 0, 1, 0, 5, -2, 2, -1, 1, 3, -5, 5, 1, 3, 0", 23),
            ]),
        ("type416_entity_table_boundaries_follow_external_reference_fields (0)", 9,
            &[(3, 212, 0), (9, 416, 0)], &[3], &[], &[("416, 'FILE01', 'ONE', 1, 3, 0", 3)]),
        ("type416_entity_table_boundaries_follow_external_reference_fields (1)", 9,
            &[(3, 212, 0), (9, 416, 1)], &[3], &[], &[("416, 'FILE01', 1, 3, 0", 2)]),
        ("type416_entity_table_boundaries_follow_external_reference_fields (2)", 9,
            &[(3, 212, 0), (9, 416, 2)], &[3], &[], &[("416, 'FILE01', 'LOG', 1, 3, 0", 3)]),
        ("type416_entity_table_boundaries_follow_external_reference_fields (3)", 9,
            &[(3, 212, 0), (9, 416, 3)], &[3], &[], &[("416, 'NAT', 1, 3, 0", 2)]),
        ("type416_entity_table_boundaries_follow_external_reference_fields (4)", 9,
            &[(3, 212, 0), (9, 416, 4)], &[3], &[], &[("416, 'LIBRARY', 'NAT', 1, 3, 0", 3)]),
        ("type420_entity_table_boundary_follows_connect_point_count", 9,
            &[(1, 212, 0), (9, 420, 0)], &[1], &[], &[
                ("420, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0", 12),
                ("420, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 0", 13),
                ("420, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 1, 0", 14),
            ]),
    ];

    for &(name, seq, dir, assocs, props, records) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &(spec, start) in records {
            assert_case_sole_groups(
                name,
                &parsed_record(seq, spec),
                &directory,
                start,
                assocs,
                props,
            );
        }
    }
}

#[test]
fn entity_table_forms_boundaries_precede_valid_generic_alternatives() {
    // type228_table_boundary_precedes_valid_generic_alternative
    let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (17, 228, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(17, "228, 9, 1, 7, 2, 11, 2, 1, 3, 1, 5");
    assert_eq!(valid_generic_starts(&record, &directory), [6, 7]);
    assert_case_sole_groups(
        "type228_table_boundary_precedes_valid_generic_alternative",
        &record,
        &directory,
        7,
        &[3],
        &[5],
    );

    // type410_entity_table_boundary_precedes_valid_generic_alternative
    for (form, spec, start) in [
        (0_i64, "410, 1, 1, 0, 0, 0, 0, 0, 2, 1, 3, 2, 5, 7", 9_usize),
        (1, "410, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 10, 0, 1, 0, 5, -2, 2, -1, 1, 3, -5, 2, 1, 3, 2, 5, 7", 23),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (7, 406, 0), (9, 410, form)]);
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            "type410_entity_table_boundary_precedes_valid_generic_alternative",
            &parsed_record(9, spec),
            &directory,
            start,
            &[3],
            &[5, 7],
        );
    }

    // type416_entity_table_boundary_precedes_valid_generic_alternative
    for (form, spec, start) in [
        (0_i64, "416, 'FILE01', 2, 1, 3, 2, 5, 7", 3_usize),
        (1, "416, 2, 1, 3, 2, 5, 7", 2),
        (2, "416, 'FILE01', 2, 1, 3, 2, 5, 7", 3),
        (3, "416, 2, 1, 3, 2, 5, 7", 2),
        (4, "416, 'LIBRARY', 2, 1, 3, 2, 5, 7", 3),
    ] {
        let entries = dir_entries(&[
            (1, 212, 0),
            (3, 212, 0),
            (5, 406, 0),
            (7, 406, 0),
            (9, 416, form),
        ]);
        let directory = by_sequence(&entries);
        let record = parsed_record(9, spec);
        assert!(
            generic_starts(&record).iter().any(|s| *s != start),
            "type416_entity_table_boundary_precedes_valid_generic_alternative (form {form})"
        );
        assert_case_sole_groups(
            "type416_entity_table_boundary_precedes_valid_generic_alternative",
            &record,
            &directory,
            start,
            &[3],
            &[5, 7],
        );
    }

    // type420_entity_table_boundary_precedes_valid_generic_alternative
    let entries = dir_entries(&[
        (1, 212, 0),
        (3, 212, 0),
        (5, 406, 0),
        (7, 406, 0),
        (9, 420, 0),
    ]);
    let directory = by_sequence(&entries);
    let record = parsed_record(
        9,
        "420, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 2, 0, 2, 1, 3, 2, 5, 7",
    );
    assert!(generic_starts(&record).contains(&13));
    assert_case_sole_groups(
        "type420_entity_table_boundary_precedes_valid_generic_alternative",
        &record,
        &directory,
        14,
        &[3],
        &[5, 7],
    );
}

#[test]
fn entity_table_forms_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        usize,
        &'a str,
        &'a [&'a str],
    );

    // type228_malformed_counts_or_spans_do_not_enable_generic_recovery
    let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (17, 228, 0)]);
    let directory = by_sequence(&entries);
    for spec in [
        "228, 9, 0, 1, 11, 1, 1, 1, 5",
        "228, 9, -1, 1, 11, 1, 1, 1, 5",
        "228, 9, 1.5, 7, 0, 1, 1, 1, 5",
        "228, 9, i64::MAX, 1, 11, 1, 1, 1, 5",
        "228, 9, 2, 7",
        "228, 9, 1, 7, 1.5, 11, 1, 1, 5",
        "228, 9, 1, 7, -1, 11, 1, 1, 5",
        "228, 9, 1, 7, 2, 11",
        "228, 9, 1, 7, 0, 1, 1, 1",
    ] {
        assert_case_no_groups(
            "type228_malformed_counts_or_spans_do_not_enable_generic_recovery",
            &parsed_record(17, spec),
            &directory,
        );
    }

    let cases: &[Row<'_>] = &[
        ("type410_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (0)", 9,
            &[(3, 212, 0), (9, 410, 0)], 9,
            "410, 'bad', 1, 0, 0, 0, 0, 0, 0, 1, 3, 0",
            &["410, 1, 1, 0, 0, 0, 0, 0", "410, 1, 1, 0, 0, 0, 0, 0, 0, 1, 3"]),
        ("type410_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (1)", 9,
            &[(3, 212, 0), (9, 410, 1)], 23,
            "410, 'bad', 1.5, 0, 0, 1, 0, 0, 0, 0, 0, 10, 0, 1, 0, 5, -2.0, 2.0, -1.0, 1.0, 3, -5.0, 5.0, 1, 3, 0",
            &[
                "410, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 10, 0, 1, 0, 5, -2, 2, -1, 1, 3, -5",
                "410, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 10, 0, 1, 0, 5, -2, 2, -1, 1, 3, -5, 5, 1, 3",
            ]),
        ("type416_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (0)", 9,
            &[(3, 212, 0), (9, 416, 0)], 3,
            "416, 'BAD', 'NAME', 1, 3, 0",
            &["416, 'FILE01'", "416, 'FILE01', 'NAME', 1, 3"]),
        ("type416_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (1)", 9,
            &[(3, 212, 0), (9, 416, 1)], 2,
            "416, 'BAD', 1, 3, 0",
            &["416", "416, 'FILE01', 1, 3"]),
        ("type416_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (2)", 9,
            &[(3, 212, 0), (9, 416, 2)], 3,
            "416, 'BAD', 'LOG', 1, 3, 0",
            &["416, 'FILE01'", "416, 'FILE01', 'LOG', 1, 3"]),
        ("type416_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (3)", 9,
            &[(3, 212, 0), (9, 416, 3)], 2,
            "416, 'BAD', 1, 3, 0",
            &["416", "416, 'FILE01', 1, 3"]),
        ("type416_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (4)", 9,
            &[(3, 212, 0), (9, 416, 4)], 3,
            "416, 'LIB', 'BAD', 1, 3, 0",
            &["416, 'LIBRARY'", "416, 'LIBRARY', 'NAT', 1, 3"]),
        ("type420_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover", 9,
            &[(1, 212, 0), (5, 406, 0), (7, 406, 0), (9, 420, 0)], 12,
            "420, 1, 0, 0, 0, 'BAD', 0, 0, 0, 'R', 0, 0, 1, 1, 2, 5, 7",
            &[
                "420, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, -1, 1, 1, 2, 5, 7",
                "420, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 'BAD', 1, 1, 2, 5, 7",
                "420, 1, 0, 0, 0, 1, , , , 'R', 0",
                "420, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 1",
                "420, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 2, 5",
            ]),
    ];

    for &(name, seq, dir, start, wrong, truncated) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        assert_case_wrong_and_truncated(name, seq, &directory, start, &[wrong], truncated);
    }
}
