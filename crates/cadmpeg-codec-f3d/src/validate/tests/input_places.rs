// SPDX-License-Identifier: Apache-2.0
//! The places of the inputs that select bodies of another component.

use crate::test_support::work_plane::scope_named;
use crate::validate::parameter_scopes::input_places_hold;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const PLACEMENT: u32 = 110;
const INPUTS: [u32; 2] = [120, 130];

fn place(keys: &[&str]) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

fn located(input: u32, group_record_index: u32, source: &[&str]) -> DesignInputPlaces {
    DesignInputPlaces {
        input,
        context_id: "11111111-1111-1111-1111-111111111111"
            .to_owned()
            .try_into()
            .unwrap(),
        selects_elsewhere: false,
        places: DesignProfilePlaces {
            group_record_index,
            own: place(&[]),
            source: place(source),
        },
    }
}

#[test]
fn the_places_of_a_plane_belong_to_one_input_and_its_placement_and_differ() {
    let hold = |places: &[(u32, u32, &[&str])]| {
        let id = "f3d:Design/BulkStream.dat:design-parameter-scope#40";
        let mut scope = scope_named(id, 40, vec![PLACEMENT, INPUTS[0], INPUTS[1]]);
        scope.input_places = places
            .iter()
            .map(|(input, group, source)| located(*input, *group, source))
            .collect();
        input_places_hold(&scope)
    };
    let of = |input: u32| (input, PLACEMENT, &["1"][..]);
    assert!(hold(&[]));
    assert!(hold(&[of(INPUTS[0]), of(INPUTS[1])]));
    assert!(!hold(&[of(INPUTS[0]), of(INPUTS[0])]));
    assert!(!hold(&[of(PLACEMENT)]));
    assert!(!hold(&[of(140)]));
    assert!(!hold(&[(INPUTS[0], 140, &["1"])]));
    assert!(!hold(&[(INPUTS[0], PLACEMENT, &[])]));
}

#[test]
fn the_places_of_a_pattern_belong_to_a_direction_record_and_its_selection() {
    use cadmpeg_f3d_native::records::feature::patterns::{
        DesignRectangularPatternConstruction, DesignRectangularPatternConstructionWire,
        DesignRectangularPatternDirection,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};

    let hold = |places: &[(u32, u32, &[&str])]| {
        let construction = DesignRectangularPatternConstruction::try_from(
            DesignRectangularPatternConstructionWire {
                u_count: 2,
                v_count: 1,
                u_extent: 1.5,
                v_extent: 0.0,
                owner_record_indices: [11, 12, 13, 14],
                value_offsets: [100, 108, 116, 124],
                instances: None,
                instance_search_cap: None,
                directions: vec![DesignRectangularPatternDirection {
                    record_index: 20,
                    selection_record_index: 23,
                    selection_kind: 8,
                    entity_kind: 8,
                    origin: crate::test_support::reals([0.0; 3]),
                    origin_offset: 25,
                    displacement: crate::test_support::reals([1.0, 0.0, 0.0]),
                    displacement_offset: 49,
                    selection_entity: None,
                }],
                secondary_direction: None,
                distribution: None,
            },
        )
        .unwrap();
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#40",
            DesignScopePayload::RPattern(Some(construction)),
            40,
        )
        .unwrap();
        scope.input_places = places
            .iter()
            .map(|(input, group, source)| located(*input, *group, source))
            .collect();
        input_places_hold(&scope)
    };
    assert!(hold(&[(23, 20, &["1"])]));
    assert!(!hold(&[(23, 20, &["1"]), (23, 20, &["2"])]));
    assert!(!hold(&[(23, 21, &["1"])]));
    assert!(!hold(&[(24, 20, &["1"])]));
    assert!(!hold(&[(23, 20, &[])]));
}

#[test]
fn the_places_of_a_paste_belong_to_a_source_body_and_to_one_body_group() {
    use cadmpeg_f3d_native::records::feature::base_feature::{
        DesignBaseFeatureConstruction, DesignPasteSource,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};

    let hold = |places: &[(u32, u32, &[&str])]| {
        let stored = DesignBaseFeatureConstruction::TimelineOwnedBodies {
            parameter_bodies: Vec::new(),
            bodies: Vec::new(),
            owner_record: 39,
            owner_reference_offset: 0,
            copy_sources: vec![DesignPasteSource {
                entity_suffix: 7201,
                node_guid_offset: 0,
            }],
            owner_timeline_name: None,
            moved_bodies: Vec::new(),
        };
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#40",
            DesignScopePayload::BaseFeature(Some(stored)),
            40,
        )
        .unwrap();
        scope.input_places = places
            .iter()
            .map(|(input, group, source)| located(*input, *group, source))
            .collect();
        input_places_hold(&scope)
    };
    assert!(hold(&[(7201, 60, &["1"]), (7201, 61, &["2"])]));
    assert!(!hold(&[(7201, 60, &["1"]), (7201, 60, &["2"])]));
    assert!(!hold(&[(7202, 60, &["1"])]));
    assert!(!hold(&[(7201, 60, &[])]));
}
