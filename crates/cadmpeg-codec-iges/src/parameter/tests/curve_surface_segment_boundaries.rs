// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::association_links;
use super::boundary_entries;
use super::by_sequence;
use super::dir_entries;
use super::integer_parameter_record;
use super::parsed_record;
use super::reports_ambiguous_boundary;
use super::valid_generic_starts;
use crate::parameter::ParameterRecord;
use crate::test_support::decode;
use crate::test_support::directory_target;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

/// A type 114 record of `u_segments` by `v_segments` that ends in one
/// association pointer: the count at token 201, the pointer at 202.
fn type114_record(u_segments: i64, v_segments: i64) -> ParameterRecord {
    let mut values = vec![1_i64; 204];
    values[0] = 114;
    values[1] = 3;
    values[2] = 1;
    values[3] = u_segments;
    values[4] = v_segments;
    values[5] = 0;
    values[6] = 1;
    values[7] = 0;
    values[8] = 1;
    values[9] = 193;
    values[203] = 0;
    integer_parameter_record(3, &values)
}

#[test]
fn type114_and_128_segment_boundaries_follow_declared_dimensions() {
    let entries_114 = dir_entries(&[(1, 212, 0), (3, 114, 0)]);
    let dir_114 = by_sequence(&entries_114);
    for ((u_segments, v_segments), expected_start) in [((1_i64, 1_i64), 201_usize), ((2, 1), 298)] {
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 114;
        values[1] = 3;
        values[2] = 1;
        values[3] = u_segments;
        values[4] = v_segments;
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        assert_case_sole_groups(
            "type114_entity_table_boundary_uses_segment_dimensions",
            &integer_parameter_record(3, &values),
            &dir_114,
            expected_start,
            &[1],
            &[],
        );
    }
    assert_case_sole_groups(
        "type114_entity_table_boundary_precedes_valid_generic_alternative",
        &type114_record(1, 1),
        &dir_114,
        201,
        &[1],
        &[],
    );
    for (u_segments, v_segments) in [(0_i64, 1_i64), (-1, 1), (1, 0)] {
        assert_case_no_groups(
            "type114_malformed_segment_dimensions_do_not_enable_generic_recovery",
            &type114_record(u_segments, v_segments),
            &dir_114,
        );
    }

    let entries_128 = dir_entries(&[(1, 212, 0), (3, 128, 9)]);
    let dir_128 = by_sequence(&entries_128);
    for ((k1, k2, m1, m2), expected_start) in
        [((1_i64, 1_i64, 1_i64, 1_i64), 38_usize), ((2, 1, 1, 0), 46)]
    {
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 128;
        values[1] = k1;
        values[2] = k2;
        values[3] = m1;
        values[4] = m2;
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        assert_case_sole_groups(
            "type128_entity_table_boundary_uses_surface_indices",
            &integer_parameter_record(3, &values),
            &dir_128,
            expected_start,
            &[1],
            &[],
        );
    }

    let entries_128_gen = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 128, 0)]);
    let dir_128_gen = by_sequence(&entries_128_gen);
    let base_128 = [
        128, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 3, 4, 0, 1, 3, 4, 21, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
        1, 1, 1, 1, 1, 1, 3, 1, 3, 1, 1, 0,
    ];
    assert_case_sole_groups(
        "type128_entity_table_boundary_precedes_valid_generic_alternative",
        &integer_parameter_record(5, &base_128),
        &dir_128_gen,
        38,
        &[1],
        &[],
    );
    for (k1, k2, m1, m2) in [(0_i64, 1_i64, 1_i64, 1_i64), (-1, 1, 0, 0), (1, 0, 2, 0)] {
        let mut values = base_128;
        values[1] = k1;
        values[2] = k2;
        values[3] = m1;
        values[4] = m2;
        let record = integer_parameter_record(5, &values);
        assert_eq!(valid_generic_starts(&record, &dir_128_gen), [18, 38]);
        assert_case_no_groups(
            "type128_malformed_indices_do_not_enable_generic_recovery",
            &record,
            &dir_128_gen,
        );
    }
}

#[test]
fn surface_and_subfigure_segment_boundaries_follow_declared_counts() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a [u32],
        &'a [u32],
        &'a [(&'a str, usize)],
    );
    let cases: &[Row<'_>] = &[
        (
            "type144_entity_table_boundary_uses_inner_boundary_count",
            3,
            &[(1, 212, 0), (3, 144, 0)],
            &[1],
            &[],
            &[
                ("144, 1, 0, 0, 0, 1, 1, 0", 5),
                ("144, 1, 1, 1, 0, 0, 1, 1, 0", 6),
            ],
        ),
        (
            "type144_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 144, 0)],
            &[3],
            &[],
            &[("144, 1, 1, 1, 3, 2, 1, 3, 0", 6)],
        ),
        (
            "type143_entity_table_boundary_uses_boundary_count",
            3,
            &[(1, 212, 0), (3, 143, 0)],
            &[1],
            &[],
            &[
                ("143, 1, 1, 0, 1, 1, 0", 4),
                ("143, 1, 1, 1, 0, 1, 1, 0", 5),
                ("143, 1, 1, 2, 0, 0, 1, 1, 0", 6),
            ],
        ),
        (
            "type143_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 143, 0)],
            &[3],
            &[],
            &[("143, 1, 1, 1, 2, 1, 3, 0", 5)],
        ),
        (
            "type140_form0_follows_five_primary_fields",
            9,
            &[(1, 212, 0), (5, 406, 0), (9, 140, 0)],
            &[1],
            &[5],
            &[("140, 0, 0, 1, 2, 3, 1, 1, 1, 5", 6)],
        ),
        (
            "type308_form0_entity_table_boundary_follows_member_count",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 308, 0)],
            &[1],
            &[5],
            &[
                ("308, 0, 'FIG', 0, 1, 1, 1, 5", 4),
                ("308, 0, 'FIG', 1, 7, 1, 1, 1, 5", 5),
                ("308, 0, 'FIG', 2, 7, 9, 1, 1, 1, 5", 6),
            ],
        ),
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

    // type140_table_boundary_precedes_valid_generic_alternative & type308_table_boundary_precedes_valid_generic_alternative
    for (name, seq, dir, spec, expected_generic, start) in [
        (
            "type140_table_boundary_precedes_valid_generic_alternative",
            9_u32,
            &[(1, 212, 0), (3, 212, 0), (5, 406, 0), (9, 140, 0)][..],
            "140, 0, 0, 1, 2, 2, 1, 3, 1, 5",
            &[5_usize, 6][..],
            6_usize,
        ),
        (
            "type308_table_boundary_precedes_valid_generic_alternative",
            11,
            &[(1, 212, 0), (3, 212, 0), (5, 406, 0), (11, 308, 0)][..],
            "308, 0, 'FIG', 2, 7, 2, 1, 3, 1, 5",
            &[5, 6][..],
            6,
        ),
    ] {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        let record = parsed_record(seq, spec);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            expected_generic,
            "{name}"
        );
        assert_case_sole_groups(name, &record, &directory, start, &[3], &[5]);
    }

    // malformed counts for 144 & 143, wrong fields & truncation for 140
    for (name, seq, dir, records) in [
        (
            "type144_malformed_inner_counts_do_not_enable_generic_recovery",
            3_u32,
            &[(1, 212, 0), (3, 144, 0)][..],
            &[
                "144, 1, 0, -1, 0, 1, 1, 0",
                "144, 1, 0, 100, 0, 1, 1, 0",
                "144, 1, 0",
            ][..],
        ),
        (
            "type143_malformed_boundary_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 143, 0)][..],
            &[
                "143, 1, 1, -1, 0, 1, 1, 0",
                "143, 1, 1, 100, 0, 1, 1, 0",
                "143, 1, 1",
            ][..],
        ),
    ] {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &spec in records {
            assert_case_no_groups(name, &parsed_record(seq, spec), &directory);
        }
    }

    let entries_140 = boundary_entries(1, 5, directory_target(9, 140));
    let dir_140 = by_sequence(&entries_140);
    assert_case_wrong_and_truncated(
        "type140_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
        9,
        &dir_140,
        6,
        &["140, 'bad-nx', 0, 1, 2, 3, 1, 1, 1, 5"],
        &["140, 0, 0, 1, 2", "140, 0, 0, 1, 2, 3, 1, 1, 1"],
    );
}

#[test]
fn decode_uses_type114_entity_boundary_for_form7_association() {
    let mut values = vec!["114", "3", "1", "1", "1", "0", "1", "0", "1", "193"]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    values.extend((0..191).map(|_| "1".to_owned()));
    values.extend(["1", "1", "0"].map(str::to_owned));
    let parameters = format!("{};", values.join(","));

    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(
            212,
            0,
            "TARGET",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
        OwnedTestEntity::new(114, 0, "SPLSURF", "00000000", parameters),
    ]));

    assert!(!reports_ambiguous_boundary(&result));
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_eq!(
        association_links(&result, "iges:entity:directory#3"),
        cadmpeg_core::json!(["iges:entity:directory#1"])
    );
}

#[test]
fn decode_uses_type128_entity_boundary_for_form7_association() {
    let values = [
        "128", "1", "1", "1", "1", "1", "1", "0", "0", "0", "0", "1", "3", "4", "0", "1", "3", "4",
        "21", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "1", "3",
        "1", "3", "1", "1", "0",
    ]
    .join(",");
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(
            212,
            0,
            "TARGET1",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
        OwnedTestEntity::new(
            212,
            0,
            "TARGET3",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
        OwnedTestEntity::new(128, 0, "NURBS", "00000000", format!("{values};")),
    ]));

    assert!(!reports_ambiguous_boundary(&result));
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_eq!(
        association_links(&result, "iges:entity:directory#5"),
        cadmpeg_core::json!(["iges:entity:directory#1"])
    );
}

#[test]
fn decode_uses_type144_entity_boundary_for_form0_association() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "OUTMODEL",
            "00010000",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "OUTPCURV",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(142, 0, "OUTBOUND", "00010000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(
            106,
            63,
            "INMODEL",
            "00010000",
            "106,1,5,0,0.25,0.25,0.75,0.25,0.75,0.75,0.25,0.75,0.25,0.25;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "INPCURV",
            "00010500",
            "106,1,5,0,0.25,0.25,0.75,0.25,0.75,0.75,0.25,0.75,0.25,0.25;",
        ),
        OwnedTestEntity::new(142, 0, "INBOUND", "00010000", "142,0,1,11,9,3;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,1,7,13,1,17,0;"),
        OwnedTestEntity::new(
            212,
            0,
            "TARGET1",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
    ]));

    assert!(!reports_ambiguous_boundary(&result));
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        association_links(&result, "iges:entity:directory#15"),
        cadmpeg_core::json!(["iges:entity:directory#17"])
    );
}
