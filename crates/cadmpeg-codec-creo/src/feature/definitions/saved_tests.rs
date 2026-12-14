// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::placement_instruction_rows;
use crate::feature::definitions::positional_saved_section;
use crate::feature::definitions::saved_arc_scalar;
use crate::feature::definitions::saved_circular_entities;
use crate::feature::definitions::saved_conic_entities;
use crate::feature::definitions::saved_line_entities;
use crate::feature::definitions::saved_positional_generated_entities;
use crate::feature::definitions::saved_section as parse_saved_section;
use crate::feature::definitions::saved_section_scalar;
use crate::feature::definitions::saved_spline_entities as parse_saved_spline_entities;
use crate::feature::definitions::saved_spline_parameter;
use crate::feature::definitions::variable_table;
use crate::feature::definitions::FeatureOrderRow;
use crate::feature::definitions::FeatureOrderTable;
use crate::feature::definitions::FeatureSavedEntity;
use crate::feature::definitions::FeatureSegment;
use crate::feature::definitions::FeatureSegmentKind;
use crate::feature::definitions::FeatureSegmentTable;

use crate::feature::operations::reference_names;
use crate::feature::operations::FeatureRecipe;
use crate::feature::operations::FeatureReferenceName;
use crate::feature::rows::FeatureFieldValue;
use crate::psb;
use crate::scalar;

fn saved_section(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    order_table: Option<&FeatureOrderTable>,
    segments: Option<&FeatureSegmentTable>,
) -> Option<crate::feature::definitions::FeatureSavedSection> {
    { parse_saved_section(payload, start, end, cache, order_table, segments) }
        .expect("saved section admitted")
}

fn saved_spline_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Vec<FeatureSavedEntity> {
    { parse_saved_spline_entities(payload, start, end, cache) }
        .expect("saved spline entities admitted")
}

fn generated_row(
    kind: FeatureSegmentKind,
    vertical_horizontal: Option<u32>,
    scalar_count: usize,
) -> Vec<FeatureSavedEntity> {
    let mut payload = vec![0xe3, 7, 0xe2];
    payload.extend(vec![0x0f; scalar_count]);
    payload.push(0xe3);
    let order = FeatureOrderTable {
        declared_count: 1,
        has_prototype: false,
        entity_ref: None,
        rows: vec![FeatureOrderRow {
            external_id: 42,
            internal_id: 7,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 1,
        has_elided_prototype: false,
        entity_ref: None,
        rows: vec![FeatureSegment {
            kind,
            directions: [None; 3],
            center_id: Some(3),
            arc_orientation: Some(0),
            vertical_horizontal,
            radius_ref: None,
            radius2_ref: None,
            external_id: 42,
            body: Vec::new(),
            offset: 0,
        }]
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
        offset: 0,
    };
    saved_positional_generated_entities(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    )
}

#[test]
fn saved_generated_line_keeps_body() {
    let entities = generated_row(FeatureSegmentKind::Line([1, 2]), Some(0), 6);
    let [FeatureSavedEntity::Line(line)] = entities.as_slice() else {
        panic!("generated line");
    };
    assert_eq!(line.body.len(), 8);
}

const SAVED_CONIC_INPUT: &[u8] = b"\xe0\x00entity(conic)\0\xe0\x01id\0\x02\xe0\x01type\0\x3a";

#[test]
fn saved_conic_entity_decodes() {
    assert_eq!(
        saved_conic_entities(
            SAVED_CONIC_INPUT,
            0,
            SAVED_CONIC_INPUT.len(),
            &scalar::ScalarCache::default(),
        )
        .len(),
        1
    );
}

const SAVED_LINE_INPUT: &[u8] =
    b"\xe0\x00entity(line)\0\xf7\x2a\xeb\x01\x02\x03\x04\x05\x07\xe2\x0f\x0f\x0f\xe3";

#[test]
fn saved_line_keeps_references_and_attributes() {
    let entities = saved_line_entities(
        SAVED_LINE_INPUT,
        0,
        SAVED_LINE_INPUT.len(),
        &scalar::ScalarCache::default(),
    );
    let [FeatureSavedEntity::Line(line)] = entities.as_slice() else {
        panic!("saved line");
    };
    assert_eq!(line.references, [42]);
    assert_eq!(line.attributes, [[1, 2, 3, 4, 5]]);
}

const SAVED_SPLINE_INPUT: &[u8] = b"\xe0\x00save_entity_ptr(spline)\0\xe3\
    \xe0\x01id\0\x07\
    \xe0\x02i_pnts\0\xf9\x02\x03\
    \xe4\x0f\x0d\x0f\xe4\x0f\
    \xe0\x02end_tangts\0\xf9\x02\x03\
    \xe4\x0f\x0f\xe4\x0f\x0f\
    \xe0\x02params\0\xf8\x02\x0f\xe4\
    \xe0\x01tan_cond\0\x00";

#[test]
fn saved_section_collects_spline_entity() {
    let mut payload = b"\xe0\x00p_saved_result\0".to_vec();
    payload.extend_from_slice(SAVED_SPLINE_INPUT);
    assert_eq!(
        parse_saved_section(
            &payload,
            0,
            payload.len(),
            &scalar::ScalarCache::default(),
            None,
            None,
        )
        .expect("section decodes")
        .expect("section present")
        .entities
        .len(),
        1
    );
}
use crate::feature::operations::operation_states;
use crate::feature::operations::operations;
use crate::feature::rows::field_value;

#[test]
fn saved_line_accepts_bare_entity_reference_before_coordinates() {
    let payload = b"\xe0\0entity(line)\0\x05\xe2\xf7\x2a\
            \x2f\x20\0\x2f\x20\0\x2f\x20\0\
            \x2f\x20\0\x2f\x20\0\x2f\x20\0\xf1\xf7\x2b\xe3";
    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());

    assert_eq!(entities.len(), 1);
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(line.entity_id, 5);
    assert_eq!(line.references, [42, 43]);
    assert_eq!(line.endpoints, [[Some(8.0); 3]; 2]);
    let body_start = b"\xe0\0entity(line)\0".len();
    assert_eq!(line.body, payload[body_start..payload.len() - 1]);
}

#[test]
fn saved_line_repeats_the_preceding_slot() {
    let payload = b"\xe0\0entity(line)\0\x05\xe2\x48\x2e\0\xe4\x18\x2f\x2e\0\xe4\x18\xe3";
    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(
        line.endpoints,
        [
            [Some(-15.0), Some(-15.0), Some(0.0)],
            [Some(15.0), Some(15.0), Some(0.0)]
        ]
    );
}

#[test]
fn saved_line_skips_the_gen_info_value_before_its_coordinates() {
    let payload = b"\xe0\0entity(line)\0\x80\x02\xe2\x08\x18\xe5\x2f\x59\0\x18\xe4\xe3";
    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(line.entity_id, 2);
    assert_eq!(
        line.endpoints,
        [[Some(0.0); 3], [Some(100.0), Some(0.0), Some(0.0)]]
    );
}

#[test]
fn saved_line_expands_zero_runs() {
    let payload = b"\xe0\0entity(line)\0\x05\xe2\x18\xe5\x2f\x20\0\x18\xe4\xe3";
    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(
        line.endpoints,
        [
            [Some(0.0), Some(0.0), Some(0.0)],
            [Some(8.0), Some(0.0), Some(0.0)]
        ]
    );
    let body_start = b"\xe0\0entity(line)\0".len();
    assert_eq!(line.body, payload[body_start..payload.len() - 1]);
}

#[test]
fn saved_line_reads_46_as_the_negative_world_coordinate_form() {
    let payload = b"\xe0\0entity(line)\0\x05\xe2\
            \x2d\x2c\x80\0\0\0\0\0\x46\x2c\x80\0\0\0\0\0\x18\
            \x46\x2c\x80\0\0\0\0\0\x2d\x2c\x80\0\0\0\0\0\x18\xe3";
    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(
        line.endpoints,
        [
            [Some(14.25), Some(-14.25), Some(0.0)],
            [Some(-14.25), Some(14.25), Some(0.0)]
        ]
    );
}

#[test]
fn saved_line_replay_continues_after_point_prototype() {
    let scalar_triple = b"\x2f\x20\0\x2f\x20\0\x2f\x20\0";
    let mut payload = b"\xe0\0entity(line)\0\x05\xe2".to_vec();
    payload.extend_from_slice(scalar_triple);
    payload.extend_from_slice(scalar_triple);
    payload.push(0xe3);
    payload.extend_from_slice(b"\xe0\0entity(point)\0\xe0\x01id\0\x04\xf1\xf7\x2a\xe3\x06\xe2");
    payload.extend_from_slice(scalar_triple);
    payload.extend_from_slice(scalar_triple);
    payload.extend_from_slice(b"\xe0\0entity(arc)\0");

    let entities = saved_line_entities(&payload, 0, payload.len(), &scalar::ScalarCache::default());

    assert_eq!(entities.len(), 2);
    assert_eq!(
        entities
            .iter()
            .filter_map(|entity| match entity {
                FeatureSavedEntity::Line(line) => Some(line.entity_id),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [5, 6]
    );
}

#[test]
fn saved_line_accepts_named_record_boundary() {
    let payload = b"\xe0\0entity(line)\0\x03\xe2\xf1\xf7\x80\xc4\
            \x48\x20\0\x46\x15\xff\xff\xff\xff\xff\x8f\x18\
            \x48\x1e\0\x46\x15\xff\xff\xff\xff\xff\x8f\x18\x8a\x01\x02\x03\x04\x05\x0f\
            \xe0\0entity(point)\0\xf1\xf7\x2a\xe3\xe0\0entity(arc)\0";
    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());

    assert_eq!(entities.len(), 1);
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(line.entity_id, 3);
    assert_eq!(line.references, [196]);
    let body_start = b"\xe0\0entity(line)\0".len();
    let body_end = payload[body_start..]
        .windows(b"\xe0\0entity(point)\0".len())
        .position(|window| window == b"\xe0\0entity(point)\0")
        .map(|relative| body_start + relative)
        .expect("point boundary");
    assert_eq!(line.body, payload[body_start..body_end]);
}

#[test]
fn saved_line_retains_its_identity_and_coordinate_prefix() {
    let payload = b"\xe0\0entity(line)\0\x07\xe2\x0f\x0f\x0f\
            \xe0\0entity(arc)\0";

    let entities = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());

    let [FeatureSavedEntity::Line(line)] = entities.as_slice() else {
        panic!("saved line");
    };
    assert_eq!(line.entity_id, 7);
    assert_eq!(
        line.endpoints,
        [[Some(0.0), Some(0.0), Some(0.0)], [None; 3]]
    );
}

#[test]
fn saved_section_retains_an_empty_named_table() {
    let payload = b"\xe0\0p_saved_result\0\xe0\x02local_sys\0";

    let section = saved_section(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    )
    .expect("saved section header");

    assert_eq!(section.offset, 0);
    assert!(section.entities.is_empty());
}

#[test]
fn saved_section_41_form_occupies_eight_bytes() {
    let bytes = [0x41, 0xfd, 0x6b, 0xf1, 0xa1, 0xc2, 0x1f, 0xf0];
    let (value, next) =
        saved_section_scalar(&bytes, 0, bytes.len(), &scalar::ScalarCache::default());
    assert_eq!(next, bytes.len());
    assert_eq!(
        value,
        Some(f64::from_be_bytes([
            0x3f, 0xfd, 0x6b, 0xf1, 0xa1, 0xc2, 0x1f, 0xf0
        ]))
    );
}

#[test]
fn saved_section_zero_does_not_consume_named_record_opener() {
    let mut section = Vec::new();
    for index in 0_u16..=224 {
        section.extend_from_slice(&[
            0x46,
            0x08,
            u8::try_from(index >> 8).expect("fixture value fits u8"),
            u8::try_from(index).expect("fixture value fits u8"),
            0,
            0,
            0,
            0,
        ]);
    }
    let cache = scalar::ScalarCache::from_section(&section);

    assert_eq!(
        saved_section_scalar(&[0x18, 0xe0], 0, 2, &cache),
        (Some(0.0), 1)
    );
}

#[test]
fn saved_section_consecutive_zero_slots_remain_distinct() {
    let cache = scalar::ScalarCache::default();
    let bytes = [0x18, 0x18, 0x81, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        saved_section_scalar(&bytes, 0, bytes.len(), &cache),
        (Some(0.0), 1)
    );
    assert_eq!(
        saved_section_scalar(&bytes, 1, bytes.len(), &cache),
        (Some(0.0), 2)
    );
}

#[test]
fn saved_section_dd_form_supplies_ieee_high_bytes() {
    let bytes = [0xdd, 0xe6, 0x8a, 0x84, 0x79, 0xd0, 0x62];
    assert_eq!(
        saved_section_scalar(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()),
        (
            Some(f64::from_be_bytes([
                0x40, 0x0c, 0xe6, 0x8a, 0x84, 0x79, 0xd0, 0x62,
            ])),
            7,
        )
    );
}

#[test]
fn saved_section_negative_dict_forms_supply_ieee_high_bytes() {
    for (bytes, head) in [
        ([0xb3, 1, 2, 3, 4, 5, 6], [0xbf, 0xe0]),
        ([0xcb, 1, 2, 3, 4, 5, 6], [0xbf, 0xf8]),
        ([0xd6, 1, 2, 3, 4, 5, 6], [0xc0, 0x04]),
    ] {
        assert_eq!(
            saved_section_scalar(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()),
            (
                Some(f64::from_be_bytes([
                    head[0], head[1], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6],
                ])),
                7,
            )
        );
    }
}

#[test]
fn saved_arc_negative_dict_forms_supply_ieee_high_bytes() {
    for (bytes, head) in [
        ([0x9b, 1, 2, 3, 4, 5, 6], [0x40, 0x10]),
        ([0x9c, 1, 2, 3, 4, 5, 6], [0x40, 0x11]),
        ([0x9d, 1, 2, 3, 4, 5, 6], [0x40, 0x12]),
        ([0x9e, 1, 2, 3, 4, 5, 6], [0x40, 0x13]),
        ([0x9f, 1, 2, 3, 4, 5, 6], [0x40, 0x14]),
        ([0xa0, 1, 2, 3, 4, 5, 6], [0x40, 0x15]),
        ([0x5e, 1, 2, 3, 4, 5, 6], [0x3f, 0xd3]),
        ([0x60, 1, 2, 3, 4, 5, 6], [0x3f, 0xd5]),
        ([0x64, 1, 2, 3, 4, 5, 6], [0x3f, 0xd9]),
        ([0xad, 1, 2, 3, 4, 5, 6], [0x3f, 0xd9]),
        ([0xcc, 1, 2, 3, 4, 5, 6], [0xbf, 0xf9]),
        ([0xd0, 1, 2, 3, 4, 5, 6], [0xbf, 0xfe]),
        ([0xd2, 1, 2, 3, 4, 5, 6], [0xc0, 0x00]),
        ([0xd5, 1, 2, 3, 4, 5, 6], [0xc0, 0x03]),
        ([0xde, 1, 2, 3, 4, 5, 6], [0xc0, 0x10]),
        ([0xdf, 1, 2, 3, 4, 5, 6], [0xc0, 0x11]),
    ] {
        let expected = f64::from_be_bytes([
            head[0], head[1], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6],
        ]);
        assert_eq!(
            saved_arc_scalar(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()),
            (Some(expected), 7)
        );
    }
    let d5 = [0xd5, 1, 2, 3, 4, 5, 6];
    assert_eq!(
        saved_section_scalar(&d5, 0, d5.len(), &scalar::ScalarCache::default()),
        (Some(f64::from_be_bytes([0xbf, 1, 2, 3, 4, 5, 6, 0])), 7)
    );
}

#[test]
fn saved_arc_28_form_supplies_ieee_high_byte() {
    let bytes = [0x28, 1, 2, 3, 4, 5, 6, 7];
    assert_eq!(
        saved_arc_scalar(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()),
        (Some(f64::from_be_bytes([0x3f, 1, 2, 3, 4, 5, 6, 7])), 8)
    );
}

#[test]
fn saved_arc_zero_does_not_consume_arc_scalar_opener() {
    let bytes = [0x18, 0x5e, 1, 2, 3, 4, 5, 6];
    let cache = scalar::ScalarCache::default();
    assert_eq!(
        saved_arc_scalar(&bytes, 0, bytes.len(), &cache),
        (Some(0.0), 1)
    );
    assert_eq!(
        saved_arc_scalar(&bytes, 1, bytes.len(), &cache),
        (Some(f64::from_be_bytes([0x3f, 0xd3, 1, 2, 3, 4, 5, 6])), 8)
    );
}

#[test]
fn saved_circular_entities_retain_ids_and_independent_fields() {
    let payload = b"\xe0\x00entity(arc)\0\
            \xe0\x01id\0\x07\xe0\x02center\0\x0f\x0f\x0f\
            \xe0\x00entity(circle)\0\
            \xe0\x01id\0\x08\xe0\x02radius\0\x0f";

    let entities = saved_circular_entities(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    );

    let [FeatureSavedEntity::Arc(arc), FeatureSavedEntity::Circle(circle)] = entities.as_slice()
    else {
        panic!("saved circular entities");
    };
    assert_eq!(arc.entity_id, 7);
    assert_eq!(arc.center, [Some(0.0); 3]);
    assert_eq!(arc.radius, None);
    assert_eq!(arc.endpoints, [[None; 3]; 2]);
    assert_eq!(arc.parameters, [None; 2]);
    let arc_body_start = b"\xe0\x00entity(arc)\0".len();
    let circle_label = b"\xe0\x00entity(circle)\0";
    let circle_offset = payload
        .windows(circle_label.len())
        .position(|window| window == circle_label)
        .expect("circle boundary");
    assert_eq!(arc.body, payload[arc_body_start..circle_offset]);
    assert_eq!(circle.entity_id, 8);
    assert_eq!(circle.center, [None; 3]);
    assert_eq!(circle.radius, Some(0.0));
    assert_eq!(circle.body, payload[circle_offset + circle_label.len()..]);
}

#[test]
fn saved_circle_center_expands_zero_runs() {
    let payload = b"\xe0\x00entity(circle)\0\
            \xe0\x01id\0\x09\xe0\x02center\0\xf1\xf8\x03\x2f\x20\0\x18\xe4\
            \xe0\x02radius\0\x2f\x20\0\
            \xe0\x00entity(circle)\0\
            \xe0\x01id\0\x0a\xe0\x02center\0\xf1\xf8\x03\x18\xe5\
            \xe0\x02radius\0\x2f\x20\0";

    let entities = saved_circular_entities(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    );

    let [FeatureSavedEntity::Circle(first), FeatureSavedEntity::Circle(second)] =
        entities.as_slice()
    else {
        panic!("two saved circles");
    };
    assert_eq!(first.center, [Some(8.0), Some(0.0), Some(0.0)]);
    assert_eq!(first.radius, Some(8.0));
    assert_eq!(second.center, [Some(0.0); 3]);
    assert_eq!(second.radius, Some(8.0));
}

#[test]
fn saved_conic_retains_coefficients_parameters_and_planar_frame() {
    let payload = b"\xe0\x00entity(conic)\0\
            \xe0\x01id\0\x02\xe0\x01type\0\x3a\
            \xe0\x02end1\0\xf8\x03\x18\xe5\
            \xe0\x02end2\0\xf8\x03\x18\xe5\
            \xe0\x02t0\0\x0f\xe0\x02t1\0\xf6\
            \xe0\x02c1\0\xe4\xe0\x02c2\0\xe4\
            \xe0\x02local_sys\0\xf9\x04\x03\
            \xe4\x0f\x0f\x0f\xe4\x18\xe5\x0f\x0f\x0f\x0f\
            \xe0\x01trailing_field\0\x07";

    let entities = saved_conic_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let [FeatureSavedEntity::Conic(conic)] = entities.as_slice() else {
        panic!("one saved conic");
    };

    assert_eq!(conic.entity_id, 2);
    assert_eq!(conic.endpoints, [[Some(0.0); 3]; 2]);
    assert_eq!(conic.parameters, [Some(0.0), None]);
    assert_eq!(conic.coefficients, [Some(1.0); 2]);
    assert_eq!(
        conic.local_system.map(cadmpeg_ir::units::FiniteVector::get),
        Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
    );
    assert_eq!(conic.body, payload[b"\xe0\x00entity(conic)\0".len()..]);
}

#[test]
fn saved_arc_replay_uses_order_table_row_boundaries() {
    let mut payload = vec![0xe3, 7, 0xe2];
    payload.extend([0x0f; 12]);
    payload.push(0xe3);
    let order = FeatureOrderTable {
        declared_count: 1,
        has_prototype: false,
        entity_ref: None,
        rows: vec![FeatureOrderRow {
            external_id: 42,
            internal_id: 7,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 1,
        has_elided_prototype: false,
        entity_ref: None,
        rows: (vec![FeatureSegment {
            kind: FeatureSegmentKind::Arc([1, 2]),
            directions: [None; 3],
            center_id: Some(3),
            arc_orientation: Some(0),
            vertical_horizontal: None,
            radius_ref: None,
            radius2_ref: None,
            external_id: 42,
            body: Vec::new(),
            offset: 0,
        }])
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
        offset: 0,
    };

    let entities = saved_positional_generated_entities(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );

    assert_eq!(entities.len(), 1);
    let FeatureSavedEntity::Arc(arc) = &entities[0] else {
        panic!("expected saved arc");
    };
    assert_eq!(arc.entity_id, 7);
    assert_eq!(arc.center, [Some(0.0); 3]);
    assert_eq!(arc.radius, Some(0.0));
    assert_eq!(arc.body, payload[1..payload.len() - 1]);
    let mut incomplete_segments = segments.clone();
    incomplete_segments.declared_count += 1;
    let incomplete_entities = saved_positional_generated_entities(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&incomplete_segments),
    );
    assert_eq!(incomplete_entities, entities);
    let section = positional_saved_section(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    )
    .expect("positional saved section");
    assert_eq!(section.entities.len(), 1);
    assert_eq!(section.offset, 1);

    let named_prefix = b"\xe0\x00entity(arc)\0\xe0\x01id\0\x09";
    let mut named_payload = named_prefix.to_vec();
    named_payload.extend_from_slice(&payload);
    let named_entities = saved_circular_entities(
        &named_payload,
        0,
        named_payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );
    let [FeatureSavedEntity::Arc(named), FeatureSavedEntity::Arc(replay)] =
        named_entities.as_slice()
    else {
        panic!("named arc and replay");
    };
    assert_eq!(
        named.body, b"\xe0\x01id\0\x09",
        "named body must stop before the replay separator"
    );
    assert_eq!(replay.body, payload[1..payload.len() - 1]);
}

#[test]
fn saved_arc_replay_retains_a_structurally_terminated_scalar_prefix() {
    let mut payload = vec![0xe3, 7, 0xe2];
    payload.extend([0x0f; 6]);
    payload.push(0xe3);
    let order = FeatureOrderTable {
        declared_count: 1,
        has_prototype: false,
        entity_ref: None,
        rows: vec![FeatureOrderRow {
            external_id: 42,
            internal_id: 7,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 1,
        has_elided_prototype: false,
        entity_ref: None,
        rows: (vec![FeatureSegment {
            kind: FeatureSegmentKind::Arc([1, 2]),
            directions: [None; 3],
            center_id: Some(3),
            arc_orientation: Some(0),
            vertical_horizontal: None,
            radius_ref: None,
            radius2_ref: None,
            external_id: 42,
            body: Vec::new(),
            offset: 0,
        }])
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
        offset: 0,
    };

    let entities = saved_positional_generated_entities(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );

    let [FeatureSavedEntity::Arc(arc)] = entities.as_slice() else {
        panic!("expected saved arc");
    };
    assert_eq!(arc.entity_id, 7);
    assert_eq!(arc.center, [Some(0.0); 3]);
    assert_eq!(arc.radius, Some(0.0));
    assert_eq!(arc.endpoints[0], [Some(0.0), Some(0.0), None]);
    assert_eq!(arc.endpoints[1], [None; 3]);
    assert_eq!(arc.parameters, [None; 2]);
}

#[test]
fn saved_generated_line_requires_its_orientation_invariant() {
    // `2a f0 00` is the lattice image of 1.0.
    let payload = [
        0xe3, 8, 0xe2, 0x0f, 0x0f, 0x0f, 0x2a, 0xf0, 0x00, 0x0f, 0x0f, 0xe3,
    ];
    let order = FeatureOrderTable {
        declared_count: 1,
        has_prototype: false,
        entity_ref: None,
        rows: vec![FeatureOrderRow {
            external_id: 43,
            internal_id: 8,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 1,
        has_elided_prototype: false,
        entity_ref: None,
        rows: (vec![FeatureSegment {
            kind: FeatureSegmentKind::Line([1, 2]),
            directions: [None; 3],
            center_id: None,
            arc_orientation: Some(0),
            vertical_horizontal: Some(1),
            radius_ref: None,
            radius2_ref: None,
            external_id: 43,
            body: Vec::new(),
            offset: 0,
        }])
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
        offset: 0,
    };

    let entities = saved_positional_generated_entities(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );

    assert_eq!(entities.len(), 1);
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(line.entity_id, 8);
    assert_eq!(line.endpoints[0], [Some(0.0); 3]);
    assert_eq!(line.endpoints[1], [Some(1.0), Some(0.0), Some(0.0)]);
    assert_eq!(line.body, payload[1..payload.len() - 1]);
}

#[test]
fn decodes_mdlstatus_recipe_discriminators_within_their_records() {
    let payload = b"\xe3icon\0protextrude\0Protrusion id 40\0\xe2\xe3\
            icon\0protrevolve\0Revolve id 41\0\xe2\xe3\
            icon\0cutextrude\0Cut id 42\0\xe2\xe3\
            icon\0cutrevolve\0Cut id 43\0\xe2\xe3Datum Plane id 44\0\xe3K\xc3\xb6rper ID 45\0";
    let operations = operations(payload);
    assert_eq!(operations.len(), 6);
    assert_eq!(
        operations[0].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert_eq!(
        operations[1].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeRevolve)
    );
    assert_eq!(
        operations[2].recipe.resolved(),
        Some(FeatureRecipe::CutExtrude)
    );
    assert_eq!(
        operations[3].recipe.resolved(),
        Some(FeatureRecipe::CutRevolve)
    );
    assert_eq!(
        operations[4].recipe,
        crate::feature::operations::RecipeResolution::None
    );
    assert_eq!(operations[5].kind.as_str(), "Körper");
    assert_eq!(operations[5].feature_id, 45);
}

#[test]
fn conflicting_inline_recipes_across_display_states_remain_conflicting() {
    let payload = b"\xe3protextrude\0Extrude id 7\0\xe3cutextrude\0Extrude id 7\0";

    let states = operation_states(payload);
    assert_eq!(states.len(), 2);
    assert_eq!(
        states[0].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert_eq!(states[1].recipe.resolved(), Some(FeatureRecipe::CutExtrude));

    assert!(operations(payload).is_empty());
}

#[test]
fn binds_depdb_recipe_records_to_compact_feature_ids() {
    let payload = b"\xe3K\xc3\xb6rper ID 247\0\xe3\
            \xf7\x3b\x80\xf7\x83\x95\xf6\x20Drehen 1\0\xf6\0protrevolve\0\
            \xe3Body ID 8053\0\xe3\
            \xf7\x50\x9f\x75\x83\x95\xf6\x9f\x73Profile 1\0\xf6\0protextrude\0";

    let operations = operations(payload);
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[0].feature_id, 247);
    assert_eq!(
        operations[0].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeRevolve)
    );
    assert_eq!(
        operations[0]
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        Some(917)
    );
    assert_eq!(operations[0].parent_feature_id(), Some(32));
    assert_eq!(operations[1].feature_id, 8053);
    assert_eq!(
        operations[1].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert_eq!(
        operations[1]
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        Some(917)
    );
    assert_eq!(operations[1].parent_feature_id(), Some(8051));
}

#[test]
fn preserves_competing_depdb_recipe_bindings() {
    let payload = b"\xf7\x50\x9f\x75\x83\x95\xf6\x9f\x73Profile 1\0\xf6\0protextrude\0\
            \xf7\x50\x9f\x75\x83\x94\xf6\x9f\x73Profile 2\0\xf6\0cutextrude\0";

    let states = operation_states(payload);
    assert_eq!(states.len(), 2);
    assert_eq!(states[0].feature_id, 8053);
    assert_eq!(
        states[0].recipe.candidate(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert!(states[0].recipe.is_conflicting());
    assert_eq!(
        states[0]
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        Some(917)
    );
    assert_eq!(states[1].feature_id, 8053);
    assert_eq!(
        states[1].recipe.candidate(),
        Some(FeatureRecipe::CutExtrude)
    );
    assert!(states[1].recipe.is_conflicting());
    assert_eq!(
        states[1]
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        Some(916)
    );

    let current = operations(payload);
    assert!(current.is_empty());

    let repeated = b"\xf7\x50\x9f\x75\x83\x95\xf6\x9f\x73Profile 1\0\xf6\0protextrude\0\
            \xf7\x50\x9f\x75\x83\x95\xf6\x9f\x73Profile 2\0\xf6\0protextrude\0";
    let repeated_states = operation_states(repeated);
    assert_eq!(repeated_states.len(), 2);
    assert_eq!(repeated_states[0].recipe, repeated_states[1].recipe);
    assert_eq!(
        repeated_states[0].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert_ne!(repeated_states[0].offset, repeated_states[1].offset);
    let repeated_current = operations(repeated);
    assert_eq!(repeated_current.len(), 1);
    assert_eq!(repeated_current[0].kind.as_str(), "Extrude");
    assert_eq!(
        repeated_current[0].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert_eq!(
        repeated_current[0]
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        Some(917)
    );
    assert_eq!(repeated_current[0].parent_feature_id(), Some(8051));
}

#[test]
fn conflicting_bindings_do_not_use_an_inline_recipe_fallback() {
    let payload = b"\xf7\x50\x9f\x75\x83\x95\xf6\x9f\x73Profile 1\0\xf6\0protextrude\0\
            \xf7\x50\x9f\x75\x83\x94\xf6\x9f\x73Profile 2\0\xf6\0cutextrude\0\
            \xe3icon\0protextrude\0Extrude id 8053\0";

    let states = operation_states(payload);
    let display = states
        .iter()
        .find(|state| state.display_name_stored())
        .expect("stored display state");
    assert_eq!(display.kind.as_str(), "Extrude");
    assert_eq!(display.recipe.candidate(), None);
    assert!(display.recipe.is_conflicting());
    assert_eq!(
        display
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        None
    );
    assert_eq!(display.parent_feature_id(), None);

    assert!(operations(payload).is_empty());
}

#[test]
fn leaves_inline_recipe_conflicts_unresolved() {
    let payload = b"\xe3icon\0protextrude\0cutextrude\0Extrude id 9\0";

    let states = operation_states(payload);
    let [state] = states.as_slice() else {
        panic!("one operation state");
    };
    assert_eq!(state.feature_id, 9);
    assert_eq!(state.kind.as_str(), "Extrude");
    assert_eq!(state.recipe.candidate(), None);
    assert!(state.recipe.is_conflicting());
    assert_eq!(
        state
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        None
    );
    assert_eq!(state.parent_feature_id(), None);
}

#[test]
fn promotes_depdb_recipe_without_operation_display_name() {
    let payload = b"\xe3\
            \xf7\x50\x9f\x75\x83\x95\xf6\x9f\x73Profile 1\0\xf6\0protextrude\0";

    let operations = operations(payload);
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0].feature_id, 8053);
    assert_eq!(operations[0].kind.as_str(), "Extrude");
    assert_eq!(
        operations[0].recipe.resolved(),
        Some(FeatureRecipe::ProtrudeExtrude)
    );
    assert_eq!(
        operations[0]
            .root_schema_class()
            .map(crate::feature::schema::SchemaClass::code),
        Some(917)
    );
    assert_eq!(operations[0].parent_feature_id(), Some(8051));
    assert_eq!(operations[0].offset, 1);
}

#[test]
fn decodes_count_bounded_saved_spline_interpolation_points() {
    let payload = b"\xe0\x00save_entity_ptr(spline)\0\xe3\
            \xe0\x01id\0\x07\
            \xe0\x02i_pnts\0\xf9\x02\x03\
            \xe4\x0f\x0d\x0f\xe4\x0f\
            \xe0\x02end_tangts\0\xf9\x02\x03\
            \xe4\x0f\x0f\xe4\x0f\x0f\
            \xe0\x02params\0\xf8\x02\x0f\xe4\
            \xe0\x01tan_cond\0\x00";

    let entities =
        saved_spline_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let [FeatureSavedEntity::Spline(spline)] = entities.as_slice() else {
        panic!("saved spline");
    };
    assert_eq!(spline.entity_id, Some(7));
    assert_eq!(spline.declared_point_count, Some(2));
    assert_eq!(
        spline.interpolation_points,
        [[1.0, 0.0, -1.0], [0.0, 1.0, 0.0]]
    );
    assert_eq!(
        spline.interpolation_points_body,
        b"\xf9\x02\x03\xe4\x0f\x0d\x0f\xe4\x0f"
    );
    assert_eq!(
        spline.endpoint_tangents.as_ref().map(|field| field.value),
        Some([[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]])
    );
    assert_eq!(
        spline
            .endpoint_tangents
            .as_ref()
            .map(|field| field.body.as_slice()),
        Some(b"\xf9\x02\x03\xe4\x0f\x0f\xe4\x0f\x0f".as_slice())
    );
    assert_eq!(
        spline.parameters.as_ref().map(|field| field.value.clone()),
        Some(vec![0.0, 1.0])
    );
    assert_eq!(
        spline
            .parameters
            .as_ref()
            .map(|field| field.body.as_slice()),
        Some(b"\xf8\x02\x0f\xe4".as_slice())
    );
}

#[test]
fn decodes_compact_saved_spline_point_count() {
    let mut payload = b"\xe0\x00save_entity_ptr(spline)\0\xe3\
            \xe0\x01id\0\x07\
            \xe0\x02i_pnts\0\xf9\x80\x88\x03"
        .to_vec();
    payload.extend(std::iter::repeat_n(0x0f, 136 * 3));

    let entities =
        saved_spline_entities(&payload, 0, payload.len(), &scalar::ScalarCache::default());
    let [FeatureSavedEntity::Spline(spline)] = entities.as_slice() else {
        panic!("saved spline");
    };
    assert_eq!(spline.declared_point_count, Some(136));
    assert_eq!(spline.interpolation_points.len(), 136);
    assert_eq!(
        spline.interpolation_points_body,
        payload[b"\xe0\x00save_entity_ptr(spline)\0\xe3\xe0\x01id\0\x07\xe0\x02i_pnts\0".len()..]
    );
    assert!(spline
        .interpolation_points
        .iter()
        .all(|point| *point == [0.0; 3]));
}

#[test]
fn saved_spline_retains_its_declared_count_and_complete_point_prefix() {
    let payload = b"\xe0\x00save_entity_ptr(spline)\0\xe3\
            \xe0\x01id\0\x07\
            \xe0\x02i_pnts\0\xf9\x02\x03\
            \x0f\x0f\x0f\xe0\x01tan_cond\0\x00";

    let entities =
        saved_spline_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let [FeatureSavedEntity::Spline(spline)] = entities.as_slice() else {
        panic!("saved spline");
    };

    assert_eq!(spline.entity_id, Some(7));
    assert_eq!(spline.declared_point_count, Some(2));
    assert_eq!(spline.interpolation_points, [[0.0; 3]]);
    assert_eq!(
        spline.interpolation_points_body,
        b"\xf9\x02\x03\x0f\x0f\x0f"
    );
    assert_eq!(spline.endpoint_tangents, None);
    assert_eq!(spline.parameters, None);
}

#[test]
fn saved_spline_retains_its_identity_without_a_point_table() {
    let payload = b"\xe0\x00save_entity_ptr(spline)\0\xe3\xe0\x01id\0\x07";

    let entities =
        saved_spline_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let [FeatureSavedEntity::Spline(spline)] = entities.as_slice() else {
        panic!("saved spline");
    };

    assert_eq!(spline.entity_id, Some(7));
    assert_eq!(spline.declared_point_count, None);
    assert!(spline.interpolation_points.is_empty());
    assert!(spline.interpolation_points_body.is_empty());
}

#[test]
fn saved_spline_retains_a_valid_point_wrapper_when_allocation_is_rejected() {
    let payload = b"\xe0\x00save_entity_ptr(spline)\0\xe3\xe0\x02i_pnts\0\xf9\xbf\xff\x03";

    let entities =
        saved_spline_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let [FeatureSavedEntity::Spline(spline)] = entities.as_slice() else {
        panic!("saved spline");
    };

    assert_eq!(spline.declared_point_count, Some(16_383));
    assert!(spline.interpolation_points.is_empty());
    assert_eq!(spline.interpolation_points_body, b"\xf9\xbf\xff\x03");
}

#[test]
fn decodes_compact_feature_scalar_array_extents() {
    let mut payload = vec![psb::token::SCALAR_BODY, 0x80, 0x88, 0x03];
    payload.extend(std::iter::repeat_n(0x0f, 136 * 3));

    let FeatureFieldValue::ScalarArray {
        dimensions,
        count,
        body,
        decoded_values,
    } = field_value(&payload)
    else {
        panic!("scalar array");
    };
    assert_eq!(dimensions, 136);
    assert_eq!(count, 3);
    assert_eq!(body.len(), 408);
    assert_eq!(decoded_values, Some(vec![0.0; 408]));
}

#[test]
fn decodes_saved_spline_chord_parameter_lane() {
    let body = [
        0x18, 0x6d, 0x31, 0xd2, 0x2a, 0x7f, 0x68, 0x39, 0x85, 0x06, 0x5f, 0x25, 0x83, 0xf4, 0x6c,
        0x93, 0xd8, 0xd4, 0xfb, 0x45, 0xbc, 0x38, 0x9e, 0x51, 0xef, 0x1e, 0x96, 0xe2, 0x6c, 0x2d,
        0x1a, 0xfc, 0x59, 0x51, 0xbd, 0x0a, 0x38,
    ];
    let cache = scalar::ScalarCache::default();
    let expected = [
        0.0,
        0.568_581_660_273_827_7,
        1.626_555_582_565_994_3,
        3.105_874_980_035_448_4,
        4.830_013_730_963_952,
        6.746_434_476_054_269,
    ];
    let mut cursor = 0;
    for expected in expected {
        let (value, next) = saved_spline_parameter(&body, cursor, &cache).expect("parameter");
        assert_eq!(value, expected);
        cursor = next;
    }
    assert_eq!(cursor, body.len());
}

#[test]
fn decodes_zero_offset_positional_placement_instruction() {
    let payload = b"place_instruction_ptrs\0\xf8\x03\xf7\x0b\xfb\xe3\
            \xf1\xf7\x0b\xe3\xc0\x4e\x9f\x18\xf6\xf6\x02\xf6\x00\x00\x00\xe6";
    let rows = placement_instruction_rows(payload, 1000).collect::<Vec<_>>();
    let [row] = rows.as_slice() else {
        panic!("placement row");
    };
    assert_eq!(row.kind, 20_127);
    assert!(row.zero_offset);
    assert_eq!(row.dimension_id, None);
    assert_eq!(row.reference_id, None);
    assert_eq!(row.geometry1_id, Some(2));
    assert_eq!(row.geometry2_id, None);
    assert_eq!([row.member1, row.member2], [0, 0]);
    assert_eq!(row.offset, 1029);
}

#[test]
fn model_reference_entry_joins_feature_name_to_feature_id() {
    let payload = b"\0\xf7\x71\x2a\x05\x29Datum Plane id 41\0\x2a\x2a\x10\0\
            \xf7\x71\x30\x05\x2fBroken\0\x30\x31";

    let names = reference_names(payload);
    assert_eq!(
        names,
        [FeatureReferenceName {
            feature_id: 41,
            name_bytes: b"Datum Plane id 41".to_vec(),
            own_reference_id: 42,
            reference_type: 5,
            offset: 1,
        }]
    );
    assert_eq!(names[0].name(), "Datum Plane id 41");
}

mod variable_coordinates;

fn generated_header_row(
    kind: FeatureSegmentKind,
    vertical_horizontal: Option<u32>,
    header: &[u8],
) -> Vec<FeatureSavedEntity> {
    let mut payload = vec![0xe3, 7];
    payload.extend(header);
    payload.extend([0x0f; 12]);
    payload.push(0xe3);
    let order = FeatureOrderTable {
        declared_count: 1,
        has_prototype: false,
        entity_ref: None,
        rows: vec![FeatureOrderRow {
            external_id: 42,
            internal_id: 7,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    };
    let segments = FeatureSegmentTable {
        declared_count: 1,
        has_elided_prototype: false,
        entity_ref: None,
        rows: vec![FeatureSegment {
            kind,
            directions: [None; 3],
            center_id: Some(3),
            arc_orientation: Some(0),
            vertical_horizontal,
            radius_ref: None,
            radius2_ref: None,
            external_id: 42,
            body: Vec::new(),
            offset: 0,
        }]
        .into_iter()
        .map(crate::feature::segment_rows::SegmentRow::Ordinary)
        .collect(),
        offset: 0,
    };
    saved_positional_generated_entities(
        &payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    )
}

#[test]
fn saved_generated_header_refuses_nearby_terminator_and_unproved_counted_forms() {
    for header in [
        vec![0, 0xe2],
        vec![0xf7, 0x80, 0x96, 0, 0xe2],
        vec![0xf8, 1, 0xf7, 7, 0xfb, 0xe2],
    ] {
        assert!(generated_header_row(FeatureSegmentKind::Arc([1, 2]), None, &header).is_empty());
    }
}

#[test]
fn saved_generated_header_keeps_immediate_and_single_reference_controls() {
    for header in [
        vec![0xe2],
        vec![0xf7, 0x80, 0x96, 0xe2],
        vec![0xf7, 0x80, 0xe3, 0xe2],
    ] {
        let rows = generated_header_row(FeatureSegmentKind::Arc([1, 2]), None, &header);
        let [FeatureSavedEntity::Arc(arc)] = rows.as_slice() else {
            panic!("exact supported saved header");
        };
        assert_eq!(arc.center, [Some(0.0); 3]);
        assert_eq!(arc.radius, Some(0.0));
    }
}

#[test]
fn saved_circular_radii_use_the_positive_dict_head_rule() {
    let payload = b"\xe0\x00entity(arc)\0\
            \xe0\x01id\0\x07\xe0\x02radius\0\x8e\x01\x02\x03\x04\x05\x06\
            \xe0\x00entity(circle)\0\
            \xe0\x01id\0\x08\xe0\x02radius\0\x8a\x7e\x35\x9f\xa9\xe2\x50";

    let entities = saved_circular_entities(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    );

    let [FeatureSavedEntity::Arc(arc), FeatureSavedEntity::Circle(circle)] = entities.as_slice()
    else {
        panic!("saved circular entities");
    };
    assert_eq!(
        arc.radius,
        Some(f64::from_be_bytes([0x40, 0x03, 1, 2, 3, 4, 5, 6]))
    );
    assert_eq!(
        circle.radius,
        Some(f64::from_be_bytes([
            0x3f, 0xff, 0x7e, 0x35, 0x9f, 0xa9, 0xe2, 0x50
        ]))
    );
}

#[test]
fn named_saved_line_resumes_positional_rows_after_reference_close() {
    // `2a f0 00` is the lattice image of 1.0.
    let payload = b"\xe0\x00entity(line)\0\xf1\xe3\xe0\x01id\0\x01\xe0\x00gen_info\0\xe2\xe0\x02end1\0\xf1\xf8\x03\x18\xe5\xe0\x02end2\0\xf8\x03\x2a\xf0\x00\x18\xe4\xf1\xf7\x05\xe3\x02\xe2\x18\xe5\x2a\xf0\x00\x18\xe4\xe3";
    let rows = saved_line_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    assert_eq!(rows.len(), 2);
    for (row, id) in rows.iter().zip([1, 2]) {
        let FeatureSavedEntity::Line(line) = row else {
            panic!("line expected");
        };
        assert_eq!(line.entity_id, id);
        assert_eq!(
            line.endpoints,
            [[Some(0.0); 3], [Some(1.0), Some(0.0), Some(0.0)]]
        );
    }
}

#[test]
fn named_saved_line_fields_stop_at_the_next_entity_label() {
    let mut payload = b"\xe0\0entity(line)\0\x05\xe2\xf7\x2a\
            \x2f\x20\0\x2f\x20\0\x2f\x20\0\
            \x2f\x20\0\x2f\x20\0\x2f\x20\0\xf1\xf7\x2b\xe3"
        .to_vec();
    payload.extend_from_slice(
        b"\xe0\0entity(conic)\0\xe0\x01id\0\x07\xe0\x02end1\0\xf8\x03\x18\xe5\
            \xe0\x02end2\0\xf8\x03\x2a\xf0\x00\x18\xe4\xf1\xf7\x2c\xe3",
    );
    let entities =
        saved_line_entities(&payload, 0, payload.len(), &scalar::ScalarCache::default());

    assert_eq!(entities.len(), 1);
    let FeatureSavedEntity::Line(line) = &entities[0] else {
        panic!("expected saved line");
    };
    assert_eq!(line.entity_id, 5);
    assert_eq!(line.references, [42, 43]);
    assert_eq!(line.endpoints, [[Some(8.0); 3]; 2]);
}
