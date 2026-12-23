// SPDX-License-Identifier: Apache-2.0

use super::super::{FeatureChoice, FeatureFieldValue, FeatureRow};
use crate::feature::dimensions::{ModelDimension, ANGULAR_DIMENSION_TYPE};

fn row() -> FeatureRow {
    let body = b"\xe0\x01blend_choice\0\x00".to_vec();
    FeatureRow {
        feature_id: 7,
        root_schema_class: None,
        stream_offset: 0,
        body: body.try_into().expect("two-byte row body"),
        body_offset: 0,
        offset: 0,
    }
}

fn field_choice(payload: Vec<u8>) -> FeatureChoice {
    FeatureChoice {
        feature_id: 7,
        label: "blend_choice".to_string(),
        type_byte: Some(1),
        payload,
        payload_offset: 0,
        offset: 0,
    }
}

#[test]
fn choices_decode_one_recognized_label() {
    let row = row();
    assert_eq!(
        super::super::choices(std::slice::from_ref(&row))
            .expect("one choice decodes")
            .len(),
        1
    );
}

#[test]
fn scalar_feature_field_decodes_zero_value() {
    let payload = [0xf9, 0x01, 0x01, 0x0f];
    let value = super::super::field_value(&payload);
    assert!(
        matches!(value, FeatureFieldValue::ScalarArray { decoded_values: Some(values), .. } if values == [0.0])
    );
}

#[test]
fn choice_fields_decode_one_field() {
    let choice = field_choice(b"\xe0\x01foo\0\xf8\x01\x07".to_vec());
    assert_eq!(
        super::super::choice_fields(std::slice::from_ref(&choice))
            .expect("one choice field decodes")
            .len(),
        1
    );
}

fn named_datum_row() -> FeatureRow {
    FeatureRow {
        feature_id: 7,
        root_schema_class: None,
        stream_offset: 10,
        body: b"\xe0\x00dtm_id_tab\0\xf2\xf8\x01\xf7\x57\xfb\xe2\
            \xe0\x01dtm_id\0\x2a\xe0\x01dim_id\0\xf6"
            .to_vec()
            .try_into()
            .expect("two-byte datum row"),
        body_offset: 100,
        offset: 98,
    }
}

#[test]
fn named_datum_row_decodes_one_geometry_table() {
    let row = named_datum_row();
    assert_eq!(
        super::super::geometry_tables(std::slice::from_ref(&row))
            .expect("named datum table decodes")
            .len(),
        1
    );
}

#[test]
fn overlapping_replay_arrays_are_not_a_pair() {
    // Array ends can pass the next opener because an id byte may itself be an
    // opener: here the first array's five ids run from offset 2 to 7 and swallow
    // the opener at 4. Ranges between opener-sorted arrays are then inverted.
    let body = b"\xf8\x05\x01\x02\xf8\x01\x03\xf8\x01\x04".to_vec();
    let len = body.len();
    let row = FeatureRow {
        feature_id: 7,
        root_schema_class: None,
        stream_offset: 0,
        body: body.try_into().expect("two-byte row body"),
        body_offset: 0,
        offset: 0,
    };
    assert!(super::super::explicit_replay_pair_before_suffix(&row, len).is_none());
}

fn affected_row() -> FeatureRow {
    FeatureRow {
        feature_id: 7,
        root_schema_class: None,
        stream_offset: 0,
        body: b"\xe0\x01geoms_affected\0\xf8\x01\x2a"
            .to_vec()
            .try_into()
            .expect("two-byte affected row"),
        body_offset: 100,
        offset: 98,
    }
}

#[test]
fn positional_datum_parents_require_the_owned_named_prototype() {
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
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
            vec![FeatureEntityTableEntry {
                entity_id: datum,
                payload: entry_payload(0, None, None, None),
                prefixed: false,
                offset: 0,
                end_offset: 0,
            }],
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

#[test]
fn affected_ids_decode_one_record() {
    let row = affected_row();
    assert_eq!(
        super::super::affected_ids(std::slice::from_ref(&row), &[]).len(),
        1
    );
}

#[test]
fn round_replay_scalars_decode_one_scalar() {
    let body = b"\xf2\xf7\x80\xa0\x01\xf6\x29\xc9\x99\xf3\xf7\x80\x97\xe2";
    let row = FeatureRow {
        feature_id: 17,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Round),
        stream_offset: 0,
        body: body.to_vec().try_into().expect("two-byte round row"),
        body_offset: 0,
        offset: 0,
    };
    assert_eq!(
        super::super::round_replay_scalars(std::slice::from_ref(&row)).len(),
        1
    );
}

#[test]
fn loop_restore_directions_decode_one_direction() {
    let body = b"lo_restore\0\xe0\x01direction\0\x01";
    let row = FeatureRow {
        feature_id: 17,
        root_schema_class: None,
        stream_offset: 0,
        body: body.to_vec().try_into().expect("two-byte restore row"),
        body_offset: 0,
        offset: 0,
    };
    assert_eq!(
        super::super::loop_restore_directions(std::slice::from_ref(&row)).len(),
        1
    );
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

#[test]
fn symmetric_mode_with_a_360_degree_dimension_has_no_extent() {
    let row = revolution_row(b"\x00\x00\xeb\x20\x04\x00\x00\x83\xcf\xf6\xf6\x00\x00\x00\x00");
    assert!(super::super::revolution_extents(
        std::slice::from_ref(&row),
        &[angular_dimension(17, Some(360.0), 500)],
    )
    .is_empty());
}

#[test]
fn replay_ids_decode_two_ids() {
    let bytes = [10, 11];
    assert!(matches!(
        super::super::replay_ids(&bytes, 2, 0),
        Some(Ok(_))
    ));
}

#[test]
fn explicit_replay_pair_decodes_before_suffix() {
    let row = super::unanchored_replay_row(1, 40, None, &[0xf8, 1, 10, 0xf8, 1, 20]);
    let suffix = row
        .body
        .windows(2)
        .position(|bytes| bytes == [0xe1, 0xe1])
        .expect("replay suffix");
    assert!(matches!(
        super::super::explicit_replay_pair_before_suffix(&row, suffix),
        Some(Ok(_))
    ));
}

#[test]
fn unanchored_replay_row_decodes_one_candidate() {
    let row = super::unanchored_replay_row(1, 40, None, &[0xf8, 1, 10, 0xf8, 1, 20]);
    assert!(matches!(
        super::super::unique_unanchored_replay_pair(&row, [None; 2]),
        Some(Ok(_))
    ));
}

#[test]
fn replay_affected_ids_decode_one_record() {
    let row = super::replay_row(1, &[0xf8, 1, 10, 0xf8, 1, 20]);
    assert_eq!(
        super::super::replay_affected_ids(std::slice::from_ref(&row))
            .expect("one replay record decodes")
            .len(),
        1
    );
}

fn surface_merge_row() -> FeatureRow {
    super::surface_merge_row(
        1,
        40,
        &[
            0xf8, 1, 10, 0xf8, 1, 20, 0xf0, 0xf7, 0x80, 0x99, 0xf8, 1, 30,
        ],
    )
}

#[test]
fn positional_surface_merge_decodes_nested_arrays() {
    let row = surface_merge_row();
    assert!(matches!(
        super::super::positional_surface_merge_affected_ids(&row, [None; 3]),
        Some(Ok(_))
    ));
}

#[test]
fn surface_merge_replay_affected_ids_decode_one_record() {
    let row = surface_merge_row();
    assert_eq!(
        super::super::surface_merge_replay_affected_ids(std::slice::from_ref(&row), &[])
            .expect("one surface merge record decodes")
            .len(),
        1
    );
}

#[test]
fn loop_history_roster_decodes_one_row() {
    let body = [42, 1, 2, 3, 4, 5, 0xe3];
    assert!(matches!(
        super::super::loop_history_roster(&body, 0, 1),
        Some(Ok(_))
    ));
}

#[test]
fn loop_history_entries_decode_one_result() {
    let body = b"\xe0\x00lo_id_tab_ptr\0\xf8\x01\xf7\x60\xfb\xe3\
                 \xe0\x01lo_hist\0\xf8\x06\x2a\x01\x02\x03\x04\x05\xe3";
    let row = FeatureRow {
        feature_id: 7,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 10,
        body: body.to_vec().try_into().expect("loop history row"),
        body_offset: 1000,
        offset: 998,
    };
    let table = super::super::FeatureGeometryTable {
        feature_id: 7,
        kind: super::super::FeatureGeometryTableKind::LoopIds,
        count: 1,
        entity_class: 96,
        offset: 1000,
    };
    assert_eq!(
        super::super::loop_history_entries(
            std::slice::from_ref(&row),
            std::slice::from_ref(&table),
        )
        .expect("one loop history result decodes")
        .len(),
        1
    );
}

#[test]
fn to_angle_mode_with_one_270_degree_dimension_is_a_partial_angle() {
    let row = revolution_row(TO_ANGLE_CHOICES);
    let rows = std::slice::from_ref(&row);
    let dimensions = [angular_dimension(17, Some(270.0), 500)];
    assert_eq!(
        super::super::partial_revolution_degrees(rows, &dimensions, 17),
        Some(270.0)
    );
    assert!(super::super::revolution_extents(rows, &dimensions).is_empty());
}

#[test]
fn full_turn_two_dimensions_or_no_value_state_no_partial_angle() {
    let row = revolution_row(TO_ANGLE_CHOICES);
    let rows = std::slice::from_ref(&row);
    for dimensions in [
        vec![angular_dimension(17, Some(360.0), 500)],
        vec![angular_dimension(17, Some(0.0), 500)],
        vec![angular_dimension(17, None, 500)],
        vec![
            angular_dimension(17, Some(270.0), 500),
            angular_dimension(17, Some(90.0), 520),
        ],
    ] {
        assert_eq!(
            super::super::partial_revolution_degrees(rows, &dimensions, 17),
            None
        );
    }
}
