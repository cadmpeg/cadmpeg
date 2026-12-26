// SPDX-License-Identifier: Apache-2.0
use super::{bind_extrude_profiles, LimitPlace, LimitPlaces};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::test_support::extrusion::{new_body, profile_group};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const COMPONENT: &str = "33333333-3333-3333-3333-333333333333";

#[test]
fn an_extrude_takes_the_places_of_its_sole_profile_group() {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#40",
        DesignScopePayload::Extrude(None),
        40,
    )
    .unwrap();
    let own = |keys: &[&str]| DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: SketchPlacementMatrix::IDENTITY,
    };
    let places = DesignProfilePlaces {
        group_record_index: 120,
        own: own(&[]),
        source: own(&["aaaaaaaa-1111-1111-1111-111111111111"]),
    };
    let groups = [
        profile_group(40, 120),
        profile_group(41, 130),
        profile_group(40, 140),
    ];
    let stored = [(groups[0].id.clone(), places.clone())];
    let bound = |groups: &[_]| {
        let native = PlanarProfileRef::Native(scope.id.clone());
        let mut extrusion = new_body(&scope, ProfileRef::Planar(native));
        bind_extrude_profiles(std::slice::from_mut(&mut extrusion), groups, &stored);
        extrusion.profile_places
    };
    assert_eq!(bound(&groups[..2]), Some(places));
    assert_eq!(bound(&groups[1..]), None);
    assert_eq!(bound(&groups), None);
}

#[test]
fn the_letter_case_of_a_key_makes_no_other_occurrence() {
    let place = |key: &str| LimitPlace {
        context: COMPONENT.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: vec![key.to_owned().try_into().unwrap()],
            placement: SketchPlacementMatrix::IDENTITY,
        },
    };
    let places = LimitPlaces {
        own: place("aaaaaaaa-1111-1111-1111-111111111111"),
        target: place("AAAAAAAA-1111-1111-1111-111111111111"),
    };
    assert_ne!(places.own.place.keys, places.target.place.keys);
    assert!(!places.apart());
}
