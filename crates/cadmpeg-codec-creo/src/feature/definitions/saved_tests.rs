// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::saved_spline_entities as parse_saved_spline_entities;
use crate::feature::definitions::saved_spline_parameter;
use crate::feature::definitions::variable_table;
use crate::feature::definitions::FeatureSavedEntity;
use crate::feature::definitions::FeatureSavedSpline;

use crate::feature::operations::FeatureRecipe;
use crate::scalar;

#[test]
fn saved_arc_parameters_read_bounded_angular_literals_and_replaced_bytes() {
    use super::section_scalar;
    let cache = scalar::ScalarCache::default();
    assert_eq!(section_scalar(&[0x18, 0x12], 0, 2, &cache), (Some(0.0), 1));
    for (token, expected) in [
        (0x11, std::f64::consts::PI),
        (0x12, std::f64::consts::FRAC_PI_2),
        (0x13, std::f64::consts::TAU),
        (0x14, 3.0 * std::f64::consts::FRAC_PI_2),
        (0x15, -std::f64::consts::PI),
        (0x16, -std::f64::consts::FRAC_PI_2),
        (0x17, -std::f64::consts::TAU),
    ] {
        assert_eq!(section_scalar(&[token], 0, 1, &cache), (Some(expected), 1));
        for count in 0_u8..=2 {
            let mut bytes = vec![count, token];
            bytes.extend(std::iter::repeat_n(0, usize::from(count) + 1));
            let mask = u64::MAX << (8 * (u32::from(count) + 1));
            let value = f64::from_bits(expected.to_bits() & mask);
            assert_eq!(
                section_scalar(&bytes, 0, bytes.len(), &cache),
                (Some(value), bytes.len())
            );
            let (value, next) = section_scalar(&bytes, 0, bytes.len() - 1, &cache);
            assert_eq!(value, None);
            assert!(next < bytes.len());
        }
    }
    assert_eq!(section_scalar(&[0xe1], 0, 1, &cache), (None, 1));
}

#[test]
fn positional_saved_arc_parameters_follow_the_zero_z_coordinate() {
    use super::{FeatureOrderRow, FeatureSavedEntity, FeatureSegmentKind};
    let mut segment = crate::test_support::feature_segment(FeatureSegmentKind::Arc([1, 2]), 9, 0);
    segment.arc_orientation = Some(0);
    let segments = crate::test_support::segment_table(vec![segment]);
    let order = crate::test_support::order_table(vec![FeatureOrderRow {
        external_id: 9,
        internal_id: 4,
        bitmask: 0,
        offset: 0,
    }]);
    let payload = b"\xe0\x00entity(arc)\0\xe3\xe0\x01id\0\x03\
        \xe0\x02center\0\xf8\x03\x18\xe5\xe0\x02radius\0\x2a\xf0\x00\
        \xe3\x04\xe2\x18\xe5\x2a\xf0\x00\x2a\xf0\x00\x18\xe4\
        \x18\x2a\xf0\x00\x18\x18\x12\xe3";
    let entities = super::saved_circular_entities(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );
    let arc = entities
        .iter()
        .find_map(|entity| match entity {
            FeatureSavedEntity::Arc(arc) if arc.entity_id == 4 => Some(arc),
            _ => None,
        })
        .expect("positional arc");
    assert_eq!(
        arc.endpoints,
        [
            [Some(1.0), Some(0.0), Some(0.0)],
            [Some(0.0), Some(1.0), Some(0.0)]
        ]
    );
    assert_eq!(
        arc.parameters,
        [Some(0.0), Some(std::f64::consts::FRAC_PI_2)]
    );
    let truncated = &payload[..payload.len() - 2];
    let entities = super::saved_circular_entities(
        truncated,
        0,
        truncated.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );
    assert!(entities.iter().all(|entity| !matches!(entity,
        FeatureSavedEntity::Arc(arc) if arc.entity_id == 4 && arc.parameters[1].is_some())));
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

#[track_caller]
fn only_saved_spline(payload: &[u8]) -> FeatureSavedSpline {
    let mut entities =
        saved_spline_entities(payload, 0, payload.len(), &scalar::ScalarCache::default());
    let entity = entities.pop().filter(|_| entities.is_empty());
    let Some(FeatureSavedEntity::Spline(spline)) = entity else {
        panic!("saved spline");
    };
    spline
}

use crate::feature::operations::operation_states;
use crate::feature::operations::operations;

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
fn saved_spline_retains_a_valid_point_wrapper_when_allocation_is_rejected() {
    let payload = b"\xe0\x00save_entity_ptr(spline)\0\xe3\xe0\x02i_pnts\0\xf9\xbf\xff\x03";

    let spline = only_saved_spline(payload);

    assert_eq!(spline.declared_point_count, Some(16_383));
    assert!(spline.interpolation_points.is_empty());
    assert_eq!(spline.interpolation_points_body, b"\xf9\xbf\xff\x03");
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
fn saved_section_does_not_end_at_conic_local_sys() {
    let payload = b"\xe0\x00p_saved_result\0\
        \xe0\x00entity(conic)\0\xe3\xe0\x01id\0\x01\xe0\x01type\0\x3a\
        \xe0\x02local_sys\0\x18\xe4\
        \xe0\x00entity(circle)\0\xe3\xe0\x01id\0\x09\
        \xe0\x02center\0\xf8\x03\x18\xe5\xe0\x02radius\0\x2a\xf0\x00\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe5";
    let section = super::saved_section(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    )
    .expect("saved section parse")
    .expect("saved section");
    assert!(section
        .entities
        .iter()
        .any(|entity| matches!(entity, FeatureSavedEntity::Conic(c) if c.entity_id == 1)));
    assert!(section
        .entities
        .iter()
        .any(|entity| matches!(entity, FeatureSavedEntity::Circle(c) if c.entity_id == 9)));
}

#[test]
fn saved_entities_keep_positional_rows_when_named_prototype_fails() {
    use super::{FeatureOrderRow, FeatureSegmentKind};
    let mut segment = crate::test_support::feature_segment(FeatureSegmentKind::Arc([1, 2]), 9, 0);
    segment.arc_orientation = Some(0);
    let segments = crate::test_support::segment_table(vec![segment]);
    let order = crate::test_support::order_table(vec![FeatureOrderRow {
        external_id: 9,
        internal_id: 4,
        bitmask: 0,
        offset: 0,
    }]);
    let arc_payload = b"\xe0\x00entity(arc)\0\xe3\xe0\x01id\0\xf6\
        \xe0\x02center\0\xf8\x03\x18\xe5\xe0\x02radius\0\x2a\xf0\x00\
        \xe3\x04\xe2\x18\xe5\x2a\xf0\x00\x2a\xf0\x00\x18\xe4\
        \x18\x2a\xf0\x00\x18\x18\x12\xe3";
    let arcs = super::saved_circular_entities(
        arc_payload,
        0,
        arc_payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );
    assert!(arcs
        .iter()
        .any(|entity| matches!(entity, FeatureSavedEntity::Arc(arc) if arc.entity_id == 4)));

    let line_payload = b"\xe0\x00entity(line)\0\xe3\xe0\x01id\0\xf6\
        \xe0\x02end1\0\xf8\x03\x18\xe5\xf1\xf7\x42\xe3\
        \x05\xe2\x18\xe5\x2a\xf0\x00\x18\xe4\xe3";
    let lines = super::saved_line_entities(
        line_payload,
        0,
        line_payload.len(),
        &scalar::ScalarCache::default(),
    );
    assert!(lines
        .iter()
        .any(|entity| matches!(entity, FeatureSavedEntity::Line(line) if line.entity_id == 5)));
}

#[test]
fn positional_saved_line_ending_in_entity_close_is_not_skipped() {
    // Positional line row (no named `end1`/`end2` prototype) ending in `f1 f7 <ref> e3`.
    let line_payload = b"\xe0\x00entity(line)\0\xf7\x80\xb2\x05\xe2\
        \x18\xe5\x2a\xf0\x00\x18\xe4\xf1\xf7\x80\xd0\xe3";
    let lines = super::saved_line_entities(
        line_payload,
        0,
        line_payload.len(),
        &scalar::ScalarCache::default(),
    );
    assert!(
        lines
            .iter()
            .any(|entity| matches!(entity, FeatureSavedEntity::Line(line) if line.entity_id == 5)),
        "positional saved line row must not be skipped as a failed named prototype: {lines:?}"
    );
}

#[test]
fn definitions_keep_local_sys_with_e0_in_scalar_tail() {
    let mut payload = b"\x00\x00\x00\x00\x00\x00\xe0\x02local_sys\0\xf9\x04\x03".to_vec();
    // 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, origin.x (0x46 with 0xe0 in tail), 0.0, 0.0
    payload.extend_from_slice(&[0xe4, 0x0f, 0x0f, 0x0f, 0xe4, 0x0f, 0x0f, 0x0f, 0xe4]);
    payload.extend_from_slice(&[0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe0]);
    payload.extend_from_slice(&[0x0f, 0x0f]);
    payload.extend_from_slice(b"\xe0\x00rigid_data\0");
    let def = super::definitions_in_ranges(
        &payload,
        &[super::DefinitionStart {
            offset: 0,
            id: std::num::NonZeroU32::new(1),
            owner_override: None,
            positional: false,
        }],
    )
    .expect("definitions parse");
    let frame = def
        .iter()
        .flat_map(|d| &d.parameter_frames)
        .find(|f| f.kind == super::FeatureParameterFrameKind::LocalSystem)
        .expect("local_sys frame");
    assert_eq!(
        frame.owner,
        super::FeatureParameterFrameOwner::SectionLocation
    );
    assert!(frame.decoded_values.is_some());
}

#[test]
fn saved_section_with_two_conics_skips_only_second_conic_local_sys() {
    let payload = b"\xe0\x00p_saved_result\0\
        \xe0\x00entity(conic)\0\xe3\xe0\x01id\0\x01\xe0\x01type\0\x3a\
        \xe0\x00entity(conic)\0\xe3\xe0\x01id\0\x02\xe0\x01type\0\x3a\
        \xe0\x02local_sys\0\x18\xe4\
        \xe0\x00entity(circle)\0\xe3\xe0\x01id\0\x09\
        \xe0\x02center\0\xf8\x03\x18\xe5\xe0\x02radius\0\x2a\xf0\x00\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe5";
    let section = super::saved_section(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    )
    .expect("saved section parse")
    .expect("saved section");
    assert!(section
        .entities
        .iter()
        .any(|entity| matches!(entity, FeatureSavedEntity::Circle(c) if c.entity_id == 9)));
}

#[test]
fn saved_section_stops_at_section_local_sys_immediately_after_conic_local_sys() {
    let payload = b"\xe0\x00p_saved_result\0\
        \xe0\x00entity(conic)\0\xe3\xe0\x01id\0\x01\xe0\x01type\0\x3a\
        \xe0\x02local_sys\0\x18\xe4\
        \xe0\x02local_sys\0\xf9\x04\x03\x18\xe5\
        \xe0\x00entity(circle)\0\xe3\xe0\x01id\0\x09\
        \xe0\x02center\0\xf8\x03\x18\xe5\xe0\x02radius\0\x2a\xf0\x00";
    let section = super::saved_section(
        payload,
        0,
        payload.len(),
        &scalar::ScalarCache::default(),
        None,
        None,
    )
    .expect("saved section parse")
    .expect("saved section");
    assert!(!section
        .entities
        .iter()
        .any(|entity| matches!(entity, FeatureSavedEntity::Circle(c) if c.entity_id == 9)));
}

#[test]
fn failed_named_arc_skips_bytes_before_close_before_positional_replay() {
    use super::{FeatureOrderRow, FeatureSegmentKind};
    let mut segment = crate::test_support::feature_segment(FeatureSegmentKind::Arc([1, 2]), 9, 0);
    segment.arc_orientation = Some(0);
    let segments = crate::test_support::segment_table(vec![segment]);
    let order = crate::test_support::order_table(vec![FeatureOrderRow {
        external_id: 9,
        internal_id: 4,
        bitmask: 0,
        offset: 0,
    }]);
    let mut arc_payload = b"\xe0\x00entity(arc)\0\xe3\xe0\x01id\0\xf6\
        \xe0\x02center\0\xf8\x03\x18\xe5\xe0\x02radius\0\x2a\xf0\x00"
        .to_vec();
    // Positional-looking arc row for internal_id 4 before the named close must be skipped.
    arc_payload.extend_from_slice(
        b"\x04\xe2\x18\xe5\x2a\xf0\x00\x2a\xf0\x00\x18\xe4\
          \x18\x2a\xf0\x00\x18\x18\x12\xf1\xf7\x42\xe3",
    );
    let arcs = super::saved_circular_entities(
        &arc_payload,
        0,
        arc_payload.len(),
        &scalar::ScalarCache::default(),
        Some(&order),
        Some(&segments),
    );
    assert!(
        arcs.is_empty(),
        "bytes before failed named arc close must not replay as positional arcs: {arcs:?}"
    );
}

mod variable_coordinates;
