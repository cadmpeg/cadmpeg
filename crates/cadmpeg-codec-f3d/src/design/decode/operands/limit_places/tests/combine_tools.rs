// SPDX-License-Identifier: Apache-2.0
//! The entity and the places that a `Combine` tool without a recipe stores.

use super::super::combine_tools::{DIRECT_SELECTION_TYPE_GUID, IDENTITY_TYPE_GUID};
use super::super::Reader;
use super::{header, locator_at, reference, ASSET, COMPONENT, KEYS, ROOT, SCOPE};
use crate::design::decode::body_consumers::OPERAND_GROUP_TYPE_GUID;
use crate::design::decode::occurrence_path::PATH_WRAPPER_TYPE_GUID;
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::lp_utf16;
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::combine::DesignCombineToolEntity;
use cadmpeg_f3d_native::records::feature::geometric_relationship::LOCATOR_TYPE;

const ENTITY: u64 = 7301;
const OPERATION: u32 = 150;
const TOOL: u32 = 160;
/// The types of the class tags `256` and up, with their versions.
const TYPES: [(&str, u32); 7] = [
    (LOCATOR_TYPE, 3),
    (LOCATOR_TYPE, 5),
    (PATH_WRAPPER_TYPE_GUID, 1),
    (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4),
    (OPERAND_GROUP_TYPE_GUID, 1),
    (DIRECT_SELECTION_TYPE_GUID, 1),
    (IDENTITY_TYPE_GUID, 0),
];

struct Stored {
    context: &'static str,
    form: [u32; 3],
    /// Bytes after the entity of the identity record.
    tail: usize,
    member: u32,
    locators: [Option<u32>; 2],
}

const STORED: Stored = Stored {
    context: COMPONENT,
    form: [2, 0, 1],
    tail: 0,
    member: TOOL,
    locators: [Some(100), Some(110)],
};

fn read(stored: &Stored) -> Option<DesignCombineToolEntity> {
    with_reader(stored, |reader| reader.combine_tool(SCOPE, OPERATION, TOOL))
}

fn with_reader<T>(stored: &Stored, read: impl FnOnce(&Reader<'_>) -> T) -> T {
    let mut bytes = locator_at(100, 3, None, &[]);
    bytes.extend(locator_at(110, 3, Some(0.7), &KEYS));
    header(&mut bytes, "260", OPERATION);
    bytes.extend([0; 10]);
    bytes.extend(1_u32.to_le_bytes());
    reference(&mut bytes, stored.member);
    for locator in stored.locators {
        match locator {
            Some(locator) => reference(&mut bytes, locator),
            None => bytes.push(0),
        }
    }
    header(&mut bytes, "261", TOOL);
    bytes.extend([0; 10]);
    reference(&mut bytes, 163);
    bytes.extend(1_u32.to_le_bytes());
    lp_utf16(&mut bytes, ASSET);
    lp_utf16(&mut bytes, stored.context);
    for word in stored.form {
        bytes.extend(word.to_le_bytes());
    }
    reference(&mut bytes, 900);
    header(&mut bytes, "262", 163);
    bytes.extend([0; 10]);
    bytes.extend(ENTITY.to_le_bytes());
    bytes.extend(std::iter::repeat_n(0, stored.tail));
    let reader = Reader {
        bytes: &bytes,
        offsets: IndexedRecordOffsets::build(&bytes),
        types: TYPES
            .iter()
            .map(|(guid, version)| ((*guid).to_owned(), *version))
            .collect(),
    };
    read(&reader)
}

/// The operation record gives the places of both components, whatever form the
/// selection of the tool has.
#[test]
fn the_operation_record_of_a_tool_gives_its_places_without_its_entity() {
    let other = Stored { tail: 16, ..STORED };
    let entity = read(&STORED).unwrap();
    let places = with_reader(&other, |reader| reader.tool_places(SCOPE, OPERATION, TOOL));
    assert_eq!(places, entity.located);
    assert!(places.is_some());
}

#[test]
fn a_tool_without_a_recipe_stores_the_entity_of_its_body_and_the_places_of_both_components() {
    let tool = read(&STORED).unwrap();
    assert_eq!(
        (tool.record_index, u64::from(tool.body_entity_suffix)),
        (TOOL, ENTITY)
    );
    assert_eq!(tool.context_id.as_str(), COMPONENT);
    assert!(!tool.is_located_elsewhere());
    let places = tool.located.unwrap().places;
    assert_eq!(places.group_record_index, OPERATION);
    assert!(places.own.keys.is_empty());
    assert_eq!(places.source.keys.len(), KEYS.len());
    let height = places.source.placement.rows()[2][3];
    assert_eq!(height.to_bits(), 0.7_f64.to_bits());
}

#[test]
fn a_locator_of_another_component_is_read_beside_the_entity() {
    let tool = read(&Stored {
        context: ROOT,
        ..STORED
    })
    .unwrap();
    assert_eq!(tool.context_id.as_str(), ROOT);
    assert!(tool.is_located_elsewhere());
}

#[test]
fn a_tool_keeps_its_entity_where_its_locators_do_not_read() {
    for stored in [
        Stored {
            locators: [Some(100), None],
            ..STORED
        },
        Stored {
            member: TOOL + 1,
            ..STORED
        },
    ] {
        let tool = read(&stored).unwrap();
        assert_eq!(u64::from(tool.body_entity_suffix), ENTITY);
        assert_eq!(tool.located, None);
    }
}

#[test]
fn a_selection_of_another_form_stores_no_entity() {
    for stored in [
        Stored { tail: 16, ..STORED },
        Stored {
            form: [2, 1, 1],
            ..STORED
        },
    ] {
        assert_eq!(read(&stored), None);
    }
}
