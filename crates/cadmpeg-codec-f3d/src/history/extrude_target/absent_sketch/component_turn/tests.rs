// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;
use std::num::NonZeroU32;

use super::*;
use crate::design::decode::components::ComponentDefinition;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use cadmpeg_f3d_native::records::references::DesignClassTag;

const GUID: &str = "2ad641b3-9ea3-4e5f-a4da-926c3faeccae";
const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
/// A quarter turn about the x axis, and one about the z axis.
const TIPPED: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];
const SPUN: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The occurrence of `component` in the component with the root entity `owner`.
fn occurrence(component: u32, owner: u64, rows: [[f64; 4]; 4]) -> DesignComponentOccurrence {
    DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{component}"),
        class_tag: DesignClassTag::try_from("339".to_owned()).unwrap(),
        record_index: component,
        byte_offset: u64::from(component),
        component_record_index: u64::from(component),
        component_guid: GUID.to_owned().try_into().unwrap(),
        occurrence_guid: GUID.to_owned().try_into().unwrap(),
        placement: DesignComponentOccurrencePlacement::Explicit {
            ordinal: NonZeroU32::MIN,
            transform: rows.try_into().unwrap(),
        },
        owner_entity: owner,
    })
    .unwrap()
}

/// The root component 1 and the components 2 and 3, each with the root entity
/// ten times its record.
fn components() -> StreamComponents {
    let definition = |record: u64| {
        let definition = ComponentDefinition {
            root_entity: record * 10,
            context_uuid: GUID.to_owned().try_into().unwrap(),
            name: None,
        };
        (record, definition)
    };
    StreamComponents {
        roots: BTreeMap::from([1, 2, 3].map(definition)),
        root_component: Some(1),
        ..StreamComponents::default()
    }
}

fn kept(component: u64, occurrences: &[DesignComponentOccurrence]) -> bool {
    let occurrences = occurrences.iter().collect::<Vec<_>>();
    keeps(UP, component, &components(), &occurrences)
}

#[test]
fn a_component_that_no_occurrence_tips_keeps_the_normal() {
    let placed = [occurrence(2, 10, SPUN), occurrence(3, 10, TIPPED)];
    assert!(kept(1, &placed));
    assert!(kept(2, &placed));
    assert!(!kept(3, &placed));
}

#[test]
fn the_component_that_holds_an_occurrence_tips_it() {
    assert!(!kept(
        3,
        &[occurrence(2, 10, TIPPED), occurrence(3, 20, SPUN)]
    ));
    assert!(kept(3, &[occurrence(2, 10, SPUN), occurrence(3, 20, SPUN)]));
}

#[test]
fn a_component_without_a_known_place_does_not_keep_the_normal() {
    assert!(!kept(3, &[occurrence(2, 10, SPUN)]));
    assert!(!kept(3, &[occurrence(3, 70, SPUN)]));
}

#[test]
fn the_normal_goes_through_each_occurrence_into_the_component() {
    let inside = |component: u64, occurrences: &[DesignComponentOccurrence]| {
        let occurrences = occurrences.iter().collect::<Vec<_>>();
        in_component(UP, component, &components(), &occurrences)
    };
    let nested = [occurrence(2, 10, TIPPED), occurrence(3, 20, SPUN)];
    let near = |found: Option<Vector3>, [x, y, z]: [f64; 3]| {
        1.0 - found.unwrap().dot(Vector3::new(x, y, z)) < 1.0e-12
    };
    assert!(near(inside(1, &nested), [0.0, 0.0, 1.0]));
    assert!(near(inside(2, &nested), [0.0, 1.0, 0.0]));
    assert!(near(inside(3, &nested), [1.0, 0.0, 0.0]));
    for occurrences in [
        vec![occurrence(2, 10, SPUN)],
        vec![occurrence(3, 70, SPUN)],
        vec![occurrence(3, 10, TIPPED), occurrence(3, 10, SPUN)],
        vec![occurrence(2, 20, SPUN), occurrence(3, 20, SPUN)],
    ] {
        assert_eq!(inside(3, &occurrences), None);
    }
}

/// What stays of one selection whose component an occurrence tips. The Extrude
/// can store the untipped place of its component at the pick.
fn remaining(cached_faces: Option<usize>, has_place: bool) -> Vec<SketchlessProfile> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use crate::test_support::extrusion::new_body;
    use crate::test_support::streams_fixture::design_metastream;
    use crate::test_support::zip_fixture::{design_stream_archive, with_scan};
    use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::Extrude,
        10,
    )
    .unwrap();
    let place = || DesignOccurrencePlace {
        keys: Vec::new(),
        placement: SPUN.try_into().unwrap(),
    };
    let profile = ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone()));
    let mut extrusion = new_body(&scope, profile);
    extrusion.profile_places = has_place.then(|| DesignProfilePlaces {
        group_record_index: 5,
        own: place(),
        source: place(),
    });
    let mut selections = vec![SketchlessProfile {
        scope_id: scope.id.clone(),
        asset_guid: GUID.to_owned(),
        is_foreign: false,
        owner_text: "77".to_owned(),
        normal: UP,
        groups: Vec::new(),
        cached_faces,
        is_turned: false,
    }];
    let archive = design_stream_archive(
        "FusionAssetName[Active]/Design1/BulkStream.dat",
        &[],
        &design_metastream(&[]),
    );
    with_scan(&archive, |scan| {
        drop_turned(
            scan,
            &mut selections,
            &Sources {
                extrusions: std::slice::from_ref(&extrusion),
                scopes: std::slice::from_ref(&scope),
                types: &[],
                naming_spaces: &[],
                occurrences: &[occurrence(2, 10, TIPPED)],
            },
        )
        .unwrap();
    });
    selections
}

#[test]
fn a_selection_with_a_place_at_the_pick_does_not_follow_later_turns() {
    assert_eq!(remaining(None, true).len(), 1);
}

#[test]
fn a_turn_marks_a_selection_of_lost_faces_and_drops_another_one() {
    let marks = |cached_faces, has_place| {
        remaining(cached_faces, has_place)
            .iter()
            .map(|selection| selection.is_turned)
            .collect::<Vec<_>>()
    };
    assert!(marks(None, false).is_empty());
    assert_eq!(marks(Some(1), false), [true]);
    assert_eq!(marks(Some(1), true), [false]);
}

#[test]
fn a_place_at_the_pick_that_tips_the_component_turns_the_normal() {
    use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;

    let place = |rows: [[f64; 4]; 4]| DesignOccurrencePlace {
        keys: Vec::new(),
        placement: rows.try_into().unwrap(),
    };
    for (own, turned) in [(TIPPED, true), (SPUN, false)] {
        let places = DesignProfilePlaces {
            group_record_index: 5,
            own: place(own),
            source: place(TIPPED),
        };
        assert_eq!(is_turned(&places, UP), turned);
    }
}
