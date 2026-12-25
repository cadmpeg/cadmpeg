// SPDX-License-Identifier: Apache-2.0
use super::{LimitPlace, LimitPlaces};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const COMPONENT: &str = "33333333-3333-3333-3333-333333333333";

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

mod profile_group;
