// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::saved_spline_entities as parse_saved_spline_entities;
use crate::feature::definitions::saved_spline_parameter;
use crate::feature::definitions::variable_table;
use crate::feature::definitions::FeatureSavedEntity;
use crate::feature::definitions::FeatureSavedSpline;

use crate::feature::operations::FeatureRecipe;
use crate::scalar;

fn saved_spline_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Vec<FeatureSavedEntity> {
    { parse_saved_spline_entities(payload, start, end, cache) }
        .expect("saved spline entities admitted")
}

/// The one saved entity of `payload`, which is a spline.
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

mod variable_coordinates;
