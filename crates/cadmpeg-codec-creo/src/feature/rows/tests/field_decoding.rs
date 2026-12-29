// SPDX-License-Identifier: Apache-2.0

use super::super::FeatureRow;
use crate::feature::dimensions::{ModelDimension, ANGULAR_DIMENSION_TYPE};
use crate::test_support::{feature_row, table_entry};

#[test]
fn overlapping_replay_arrays_are_not_a_pair() {
    let body = b"\xf8\x05\x01\x02\xf8\x01\x03\xf8\x01\x04".to_vec();
    let len = body.len();
    let row = FeatureRow {
        body: body.try_into().expect("two-byte row body"),
        ..feature_row(7, None)
    };
    assert!(super::super::explicit_replay_pair_before_suffix(&row, len).is_none());
}

#[test]
fn positional_datum_parents_require_the_owned_named_prototype() {
    use crate::feature::entity::FeatureEntityTable;
    use crate::feature::schema::SchemaClass;
    let row = |feature_id, class, stream_offset, body: Vec<u8>, body_offset| FeatureRow {
        feature_id,
        root_schema_class: Some(class),
        stream_offset,
        body: body.try_into().expect("two-byte row body"),
        body_offset,
        offset: body_offset,
    };
    let table = |feature_id, datum, surface| {
        FeatureEntityTable::new(
            feature_id,
            64,
            vec![table_entry(datum, 0, None)],
            &if surface {
                [datum].into_iter().collect()
            } else {
                std::collections::BTreeSet::new()
            },
            0,
        )
    };
    let mut prototype = b"ABCDEFGH".to_vec();
    prototype.extend_from_slice(b"\xe3\x14\xe0\x01parent_table\0\xf8\x02\x04\x06");
    let mut replay = b"ABCDEFGH".to_vec();
    replay.extend_from_slice(&[0xe3, 30, 0xf8, 2, 4, 6, 0xe1]);
    let rows = vec![
        row(7, SchemaClass::Section, 42, prototype, 100),
        row(8, SchemaClass::DatumPlane, 42, replay.clone(), 1000),
    ];
    let tables = vec![table(7, 20, true), table(8, 30, false)];
    let records = super::super::affected_ids(&rows, &tables);
    assert!(records
        .iter()
        .any(|record| record.feature_id == 8 && record.ids == [4, 6]));

    let mut other_stream = rows.clone();
    other_stream[1].stream_offset = 43;
    assert!(!super::super::affected_ids(&other_stream, &tables)
        .iter()
        .any(|record| record.feature_id == 8));
    let mut duplicate = rows.clone();
    let mut body = replay.clone();
    body.extend_from_slice(&replay);
    duplicate[1].body = body.try_into().expect("valid body");
    assert!(!super::super::affected_ids(&duplicate, &tables)
        .iter()
        .any(|record| record.feature_id == 8));
    let mut wrong_datum = tables.clone();
    wrong_datum[1] = table(8, 31, false);
    assert!(!super::super::affected_ids(&rows, &wrong_datum)
        .iter()
        .any(|record| record.feature_id == 8));
    let mut surface_datum = tables.clone();
    surface_datum[1] = table(8, 30, true);
    assert!(!super::super::affected_ids(&rows, &surface_datum)
        .iter()
        .any(|record| record.feature_id == 8));
    let mut truncated = rows;
    replay.pop();
    truncated[1].body = replay.try_into().expect("valid body");
    assert!(!super::super::affected_ids(&truncated, &tables)
        .iter()
        .any(|record| record.feature_id == 8));
}

fn revolution_row(choices: &[u8]) -> FeatureRow {
    let mut body = b"\xe3\xf6\x83\x95\xe1\x02\x83\xdf\xf6\xe3".to_vec();
    body.extend_from_slice(choices);
    FeatureRow {
        feature_id: 17,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 0,
        body: body.try_into().expect("two-byte revolution row"),
        body_offset: 100,
        offset: 99,
    }
}

fn angular_dimension(feature_id: u32, value: Option<f64>, offset: usize) -> ModelDimension {
    ModelDimension {
        dim_type: ANGULAR_DIMENSION_TYPE,
        feature_id: Some(feature_id),
        value,
        offset,
    }
}

const TO_ANGLE_CHOICES: &[u8] = b"\x00\x00\xea\x44\x00\x00\xf6\xf6\xf6\x00\x00\x00\x00";

#[test]
fn to_angle_mode_with_one_360_degree_dimension_is_a_full_turn() {
    let row = revolution_row(TO_ANGLE_CHOICES);
    let extents = super::super::revolution_extents(
        std::slice::from_ref(&row),
        &[
            angular_dimension(17, Some(360.0), 500),
            ModelDimension {
                dim_type: 2,
                feature_id: Some(17),
                value: Some(67.0),
                offset: 520,
            },
        ],
    );
    assert_eq!(extents.len(), 1);
    assert_eq!(extents[0].feature_id, 17);
    assert_eq!(extents[0].offset, 112);
}

#[test]
fn to_angle_mode_without_one_360_degree_dimension_has_no_extent() {
    let row = revolution_row(TO_ANGLE_CHOICES);
    for dimensions in [
        Vec::new(),
        vec![angular_dimension(18, Some(360.0), 500)],
        vec![angular_dimension(17, Some(183.0), 500)],
        vec![angular_dimension(17, None, 500)],
        vec![
            angular_dimension(17, Some(360.0), 500),
            angular_dimension(17, Some(360.0), 540),
        ],
    ] {
        assert!(
            super::super::revolution_extents(std::slice::from_ref(&row), &dimensions).is_empty()
        );
    }
}

const SYMMETRIC_ANGLE_CHOICES: &[u8] = b"\x00\x00\xeb\x20\x04\x00\x00\xf6\xf6\xf6\x00\x00\x00\x00";

#[test]
fn symmetric_angle_mode_reads_its_angular_dimension() {
    let row = revolution_row(SYMMETRIC_ANGLE_CHOICES);
    let angle = super::super::partial_revolution_angle(
        std::slice::from_ref(&row),
        &[angular_dimension(17, Some(90.0), 500)],
        17,
    );
    assert_eq!(angle, Some(super::super::RevolutionAngle::Symmetric(90.0)));
}

#[test]
fn conflicting_revolution_extent_row_suppresses_full_turn() {
    let one_sided = revolution_row(TO_ANGLE_CHOICES);
    let mut conflicting =
        revolution_row(b"\x00\x00\xeb\x01\x00\x00\x00\xf6\xf6\xf6\x00\x00\x00\x00");
    conflicting.body_offset = 200;
    conflicting.offset = 199;
    let extents = super::super::revolution_extents(
        &[one_sided, conflicting],
        &[angular_dimension(17, Some(360.0), 500)],
    );
    assert!(
        extents.is_empty(),
        "expected conflicting row to suppress full-turn extent, got {extents:?}"
    );
}

#[test]
fn symmetric_full_turn_row_agrees_with_to_angle_full_turn() {
    let one_sided = revolution_row(TO_ANGLE_CHOICES);
    let mut symmetric = revolution_row(SYMMETRIC_ANGLE_CHOICES);
    symmetric.body_offset = 200;
    symmetric.offset = 199;
    let extents = super::super::revolution_extents(
        &[one_sided, symmetric],
        &[angular_dimension(17, Some(360.0), 500)],
    );
    assert_eq!(extents.len(), 1);
    assert_eq!(extents[0].feature_id, 17);
    assert_eq!(extents[0].offset, 112);
}
