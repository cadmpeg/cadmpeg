// SPDX-License-Identifier: Apache-2.0
//! The places that the locators beside the inputs of a `WorkPlane` name.

use super::super::input_places::{located_members, Inputs};
use super::{header, locator_at, reader, reference, ASSET, COMPONENT, KEYS, ROOT, SCOPE};
use crate::test_support::lp_utf16;
use crate::test_support::work_plane::{placements, scope_named};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignInputPlaces;

const INPUTS: [u32; 2] = [120, 130];

/// A recipe selection of type version 3 in the component of `context`.
fn selection(bytes: &mut Vec<u8>, index: u32, context: &str) {
    header(bytes, "261", index);
    bytes.extend([0; 12]);
    reference(bytes, 416);
    bytes.extend(1_u32.to_le_bytes());
    lp_utf16(bytes, ASSET);
    lp_utf16(bytes, context);
}

/// The base level of a placement with the records [`INPUTS`] and two locators.
fn base_level(locators: [Option<u32>; 2]) -> Vec<u8> {
    let mut bytes = 2_u32.to_le_bytes().to_vec();
    for input in INPUTS {
        reference(&mut bytes, input);
    }
    for locator in locators {
        match locator {
            Some(locator) => reference(&mut bytes, locator),
            None => bytes.push(0),
        }
    }
    bytes
}

fn plane_inputs(locators: [Option<u32>; 2]) -> Option<Inputs> {
    let mut placement = placements().remove(0);
    placement.base_level.value = base_level(locators).into();
    let group = u32::try_from(placement.record_index).unwrap();
    let id = "f3d:Design/BulkStream.dat:design-parameter-scope#40";
    let scope = scope_named(id, SCOPE, vec![group, 120, 130]);
    let inputs = Inputs::of_plane(&scope, std::slice::from_ref(&placement));
    if let Some(inputs) = &inputs {
        assert_eq!((inputs.holder, inputs.group), (SCOPE, group));
    }
    inputs
}

/// The places of a plane whose inputs select in the components `contexts`. The
/// first locator names the root component, and the second the one at `keys`.
fn read(contexts: [&str; 2], keys: &[&str]) -> Vec<DesignInputPlaces> {
    let mut bytes = locator_at(100, 3, None, &[]);
    bytes.extend(locator_at(110, 3, Some(0.7), keys));
    for (index, context) in INPUTS.into_iter().zip(contexts) {
        selection(&mut bytes, index, context);
    }
    let inputs = plane_inputs([Some(100), Some(110)]).unwrap();
    reader(&bytes).input_places(&inputs)
}

#[test]
fn the_base_level_of_a_placement_names_its_inputs_and_two_locators() {
    let inputs = plane_inputs([Some(100), Some(110)]).unwrap();
    assert_eq!(inputs.selections, INPUTS);
    assert_eq!(inputs.locators, [100, 110]);
    for locators in [[None, None], [Some(100), None], [None, Some(110)]] {
        assert_eq!(plane_inputs(locators), None, "{locators:?}");
    }
    let whole = base_level([Some(100), Some(110)]);
    assert!(located_members(&whole, 0).is_some());
    assert_eq!(located_members(&whole[..whole.len() - 1], 0), None);
}

#[test]
fn each_input_in_another_component_takes_the_places_of_the_two_locators() {
    let [first, second] = <[_; 2]>::try_from(read([COMPONENT; 2], &KEYS)).unwrap();
    assert_eq!([first.input, second.input], INPUTS);
    assert_eq!(first.places, second.places);
    assert_eq!(first.context_id.as_str(), COMPONENT);
    assert!(!first.selects_elsewhere);
    assert!(first.places.own.keys.is_empty());
    assert_eq!(first.places.source.keys.len(), KEYS.len());
    let height = first.places.source.placement.rows()[2][3];
    assert_eq!(height.to_bits(), 0.7_f64.to_bits());
}

#[test]
fn an_input_in_the_component_of_the_plane_or_in_a_third_one_is_told_apart() {
    const THIRD: &str = "99999999-9999-9999-9999-999999999999";

    let [only] = <[_; 1]>::try_from(read([ROOT, COMPONENT], &KEYS)).unwrap();
    assert_eq!(only.input, INPUTS[1]);
    let [_, third] = <[_; 2]>::try_from(read([COMPONENT, THIRD], &KEYS)).unwrap();
    assert!(third.selects_elsewhere);
    assert_eq!(third.context_id.as_str(), COMPONENT);
    assert!(read([COMPONENT; 2], &[]).is_empty(), "one component");
}
