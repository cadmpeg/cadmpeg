// SPDX-License-Identifier: Apache-2.0
//! The places that the locators beside the inputs of a `WorkPlane`, beside the
//! source bodies of a paste and behind the selection of a pattern direction name.

use super::super::input_places::{located_members, Inputs, Paste};
use super::super::{Reader, BODY_SELECTION_TYPE};
use super::{header, locator_at, reader, reference, ASSET, COMPONENT, KEYS, ROOT, SCOPE, TYPES};
use crate::design::decode::body_consumers::OPERAND_GROUP_TYPE_GUID;
use crate::design::decode::scopes::base_feature::PASTE_BODIES_TYPE_GUID;
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::lp_utf16;
use crate::test_support::work_plane::{placements, scope_named};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignInputPlaces;
use cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternDirection;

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
    assert_eq!(inputs.selections, INPUTS.map(|input| (input, input)));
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

const GROUPS: [u32; 2] = [140, 150];
const SOURCES: [u32; 2] = [7201, 7202];

/// The paste object [`SCOPE`] with a body group for each of `contexts`. The
/// selection of a group stores the context and two locators where there is one.
fn paste(contexts: [Option<&str>; 2], sources: &[u32]) -> Option<Vec<DesignInputPlaces>> {
    let mut bytes = locator_at(100, 3, None, &[]);
    bytes.extend(locator_at(110, 3, Some(0.7), &KEYS));
    header(&mut bytes, "263", SCOPE);
    bytes.extend([0; 9]);
    bytes.push(1);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    for group in GROUPS {
        reference(&mut bytes, group);
    }
    for ((group, selection), context) in GROUPS.into_iter().zip(INPUTS).zip(contexts) {
        header(&mut bytes, "264", group);
        bytes.extend([0; 10]);
        bytes.extend(1_u32.to_le_bytes());
        reference(&mut bytes, selection);
        if context.is_some() {
            reference(&mut bytes, 100);
            reference(&mut bytes, 110);
        } else {
            bytes.extend([0; 2]);
        }
        header(&mut bytes, "265", selection);
        bytes.extend([0; 10]);
        bytes.extend(0_u32.to_le_bytes());
        reference(&mut bytes, 416);
        bytes.extend(1_u32.to_le_bytes());
        lp_utf16(&mut bytes, ASSET);
        lp_utf16(&mut bytes, context.unwrap_or(ROOT));
    }
    let further = [
        (PASTE_BODIES_TYPE_GUID, 2),
        (OPERAND_GROUP_TYPE_GUID, 1),
        (BODY_SELECTION_TYPE, 1),
    ];
    let reader = Reader {
        bytes: &bytes,
        offsets: IndexedRecordOffsets::build(&bytes),
        types: TYPES
            .iter()
            .chain(&further)
            .map(|(guid, version)| ((*guid).to_owned(), *version))
            .collect(),
    };
    let paste = Paste {
        object: SCOPE,
        sources: sources.to_vec(),
    };
    let inputs = reader.pasted(&paste)?;
    let places = inputs.iter().flat_map(|inputs| reader.input_places(inputs));
    Some(places.collect())
}

#[test]
fn each_source_body_of_a_paste_takes_the_places_of_its_body_group() {
    let [first, second] =
        <[_; 2]>::try_from(paste([Some(COMPONENT); 2], &SOURCES).unwrap()).unwrap();
    assert_eq!([first.input, second.input], SOURCES);
    assert_eq!(
        [&first, &second].map(|held| held.places.group_record_index),
        GROUPS
    );
    for held in [first, second] {
        assert_eq!(held.context_id.as_str(), COMPONENT);
        assert!(!held.selects_elsewhere);
        assert!(held.places.own.keys.is_empty());
        let height = held.places.source.placement.rows()[2][3];
        assert_eq!(height.to_bits(), 0.7_f64.to_bits());
    }
}

#[test]
fn a_source_body_without_locators_or_in_the_component_of_the_paste_has_no_places() {
    for context in [None, Some(ROOT)] {
        let [only] =
            <[_; 1]>::try_from(paste([context, Some(COMPONENT)], &SOURCES).unwrap()).unwrap();
        assert_eq!(only.input, SOURCES[1]);
    }
    assert_eq!(paste([Some(COMPONENT); 2], &SOURCES[..1]), None);
}

const DIRECTION: u32 = 160;

/// The places of the edge [`INPUTS`]`[0]` of the component `context`, which the
/// direction record [`DIRECTION`] selects. `flagged` is whether the record stores
/// a flag byte and three numbers before the selection.
fn direction(
    flagged: bool,
    context: &str,
    locators: [Option<u32>; 2],
) -> Option<Vec<DesignInputPlaces>> {
    let [edge, _] = INPUTS;
    let mut bytes = locator_at(100, 3, None, &[]);
    bytes.extend(locator_at(110, 3, Some(0.7), &KEYS));
    let start = bytes.len();
    header(&mut bytes, "266", DIRECTION);
    bytes.extend([0; 10]);
    bytes.extend(8_u32.to_le_bytes());
    for value in [0.0_f64, 0.0, 0.1, 16.0, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 16]);
    bytes.extend(8_u32.to_le_bytes());
    if flagged {
        bytes.push(0);
        for _ in 0..3 {
            bytes.extend((-1.0_f64).to_le_bytes());
        }
    }
    bytes.extend(1_u32.to_le_bytes());
    reference(&mut bytes, edge);
    for locator in locators {
        match locator {
            Some(locator) => reference(&mut bytes, locator),
            None => bytes.push(0),
        }
    }
    selection(&mut bytes, edge, context);
    let record = DesignRectangularPatternDirection {
        record_index: DIRECTION,
        selection_record_index: edge,
        selection_kind: 8,
        entity_kind: 8,
        origin: crate::test_support::reals([0.0, 0.0, 0.1]),
        origin_offset: u64::try_from(start + 25).unwrap(),
        displacement: crate::test_support::reals([16.0, 0.0, 0.0]),
        displacement_offset: u64::try_from(start + 49).unwrap(),
        selection_entity: None,
    };
    let reader = reader(&bytes);
    let inputs = reader.direction(SCOPE, &record)?;
    Some(reader.input_places(&inputs))
}

#[test]
fn an_edge_of_another_component_takes_the_places_of_its_direction_record() {
    for flagged in [false, true] {
        let places = direction(flagged, COMPONENT, [Some(100), Some(110)]).unwrap();
        let [only] = <[_; 1]>::try_from(places).unwrap();
        assert_eq!(only.input, INPUTS[0], "{flagged}");
        assert_eq!(only.places.group_record_index, DIRECTION, "{flagged}");
        assert_eq!(only.context_id.as_str(), COMPONENT, "{flagged}");
        assert!(!only.selects_elsewhere, "{flagged}");
        assert!(only.places.own.keys.is_empty(), "{flagged}");
        let own = direction(flagged, ROOT, [Some(100), Some(110)]);
        assert_eq!(own, Some(Vec::new()), "{flagged}");
        assert_eq!(direction(flagged, COMPONENT, [None; 2]), None, "{flagged}");
    }
}
