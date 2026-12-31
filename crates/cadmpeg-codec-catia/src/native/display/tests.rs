// SPDX-License-Identifier: Apache-2.0
//! Display names and display values of synthetic records.

use super::{display_name, BlockDisplay, Subject};
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{
    compact, display_value, displayed_part, stream_with_catalog_values, stream_with_value_block,
    ValuedEntity, DISPLAY_CATALOG, VP_GLOBAL, VP_LINE, VP_MESH,
};

#[test]
fn the_subtype_of_an_open_body_is_not_its_name() {
    let mut catalog = DISPLAY_CATALOG.to_vec();
    catalog.push("Open_body");
    let mut prefix = compact(0x08, 0x43);
    prefix[3] = 0x52;
    let native = CatiaNative::decode(&stream_with_catalog_values(
        &[ValuedEntity {
            entity_id: 2,
            prefix,
            payload: vec![0xfe],
            value: vec![0xfe],
            suffix: Vec::new(),
        }],
        &catalog,
    ));
    assert_eq!(
        display_name(&native.entity_records[0], &native.catalogs[0]),
        None
    );
}

#[test]
fn a_group_states_the_display_values_of_the_entity_at_its_position() {
    let stream = displayed_part(
        None,
        &[
            (3, &[display_value(VP_GLOBAL, &[0x01])]),
            (5, &[display_value(VP_GLOBAL, &[0x09])]),
            (7, &[display_value(VP_GLOBAL, &[0x48])]),
            (
                8,
                &[
                    display_value(VP_LINE, &[0x01, 4, 5, 6]),
                    display_value(VP_MESH, &[0x01, 1, 2, 3]),
                ],
            ),
        ],
    );
    let native = CatiaNative::decode(&stream);
    let displays = BlockDisplay::all(&native);
    let [display] = displays.as_slice() else {
        panic!("one value block");
    };
    assert!(display.is_read() && display.names_entities());
    let read = |entity| {
        let record = display.record(entity).expect("a group");
        (record.shown, record.surface_color(), record.unread.clone())
    };
    assert_eq!(read(3), (Some(true), None, vec![]));
    assert_eq!(read(5), (Some(false), None, vec![]));
    assert_eq!(read(7), (None, None, vec!["VPGlobal"]));
    assert_eq!(read(8), (None, Some([1, 2, 3, 0xff]), vec![]));
    assert_eq!(read(9), (None, None, vec![]));
    assert!(display.record(4).is_none());
}

#[test]
fn a_block_with_another_number_of_groups_names_no_entity() {
    let mut native = CatiaNative::decode(&displayed_part(
        None,
        &[(3, &[display_value(VP_GLOBAL, &[0x09])])],
    ));
    native.value_blocks[0].payload.push(0x81);
    let displays = BlockDisplay::all(&native);
    assert!(displays[0].is_read() && !displays[0].names_entities());
    assert!(displays[0].record(3).is_none());
    assert!(displays[0].records().all(|(entity, _)| entity.is_none()));
    native.value_blocks[0].payload.push(0x90);
    let displays = BlockDisplay::all(&native);
    assert!(!displays[0].is_read());
    assert_eq!(displays[0].records().count(), 0);
}

#[test]
fn an_unchanged_color_follows_the_class_the_mark_and_the_attribute_set() {
    const WHITE: Option<[u8; 3]> = Some([0xff; 3]);
    const GRAY: Option<[u8; 3]> = Some([0x8c; 3]);
    const YELLOW: Option<[u8; 3]> = Some([0xff, 0xff, 0]);
    for (class, marks, set, color) in [
        ("PRTSketch", 0, "VPLine", WHITE),
        ("Sketch", 0, "VPLine", WHITE),
        ("2DLine", 0, "VPLine", WHITE),
        ("2DLine", 1, "VPLine", WHITE),
        ("2DLine", 2, "VPLine", GRAY),
        ("2DLine", 3, "VPLine", GRAY),
        ("Circle", 0, "VPLine", WHITE),
        ("Circle", 2, "VPLine", GRAY),
        ("2DPoint", 0, "VPPoint", GRAY),
        ("2DPoint", 2, "VPPoint", GRAY),
        ("2DPoint", 0x4a, "VPPoint", YELLOW),
        ("2DCstPoint", 0, "VPPoint", WHITE),
        ("R7Imported3DGeometry", 0, "VPLine", YELLOW),
        ("R7Imported3DGeometry", 2, "VPPoint", YELLOW),
        ("GSMAxisExplicit", 0, "VPLine", Some([0, 0xff, 0])),
        ("HybridBody", 0, "VPEdge", Some([0; 3])),
        ("HybridBody", 0, "VPMesh", None),
        ("GSMLine", 0, "VPLine", None),
    ] {
        assert_eq!(
            Subject { class, marks }.color(set),
            color,
            "{class} {marks} {set}"
        );
    }
    for (class, marks, set, rgb, expected) in [
        ("2DPoint", 0, "VPPoint", [0; 3], true),
        ("2DLine", 0, "VPLine", [0; 3], true),
        ("2DCircle", 0, "VPLine", [0; 3], true),
        ("2DPolyline", 0, "VPLine", [0; 3], true),
        ("2DLine", 2, "VPLine", [0; 3], false),
        ("2DLine", 1, "VPLine", [0; 3], false),
        ("2DPoint", 0x4a, "VPPoint", [0; 3], false),
        ("2DPoint", 0x4a, "VPPoint", [0xff, 0xff, 0], true),
        ("GSMLine", 0, "VPLine", [0; 3], false),
    ] {
        assert_eq!(
            Subject { class, marks }.unchanged_color(set, rgb),
            expected,
            "{class} {marks} {set} {rgb:?}"
        );
    }
    let line = |marks| Subject {
        class: "2DLine",
        marks,
    };
    assert!(line(0).plain("VPLine", &[0x19, 0, 0, 0, 1, 1]));
    assert!(line(0).plain("VPLine", &[0x19, 0, 0, 0, 1, 2]));
    // A curve stores the symbol of a new element beside its own attributes.
    assert!(line(0).plain("VPLine", &[0x1d, 0, 0, 0, 8, 1, 2]));
    assert!(!line(0).plain("VPLine", &[0x1d, 0, 0, 0, 6, 1, 2]));
    assert!(!line(0).plain("VPLine", &[0x19, 0xff, 0xff, 0xff, 1, 1]));
    assert!(!line(2).plain("VPLine", &[0x19, 0, 0, 0, 1, 1]));
    assert!(Subject {
        class: "2DPoint",
        marks: 0x4a
    }
    .plain("VPLine", &[0x3d, 0xff, 0xff, 0, 8, 3, 1, 0]));
    assert!(Subject {
        class: "2DPoint",
        marks: 0x4a
    }
    .plain("VPLine", &[0x05, 0xff, 0xff, 0, 8]));
}

const ELEMENT_CATALOG: [&str; 7] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "2DLine",
    "MngFlgs",
    "VPLine",
];

fn element(value: Vec<u8>, group: &[Vec<u8>]) -> CatiaNative {
    element_of("2DLine", value, group)
}

fn element_of(class: &str, value: Vec<u8>, group: &[Vec<u8>]) -> CatiaNative {
    let mut catalog = ELEMENT_CATALOG;
    catalog[4] = class;
    let mut values = vec![0x80];
    values.extend(u32::try_from(group.len()).expect("a group").to_le_bytes());
    values.extend(group.concat());
    let line = ValuedEntity {
        entity_id: 2,
        prefix: vec![0x00, 0x08, 0x38, 0x38],
        payload: vec![0xfe],
        value,
        suffix: Vec::new(),
    };
    CatiaNative::decode(&stream_with_value_block(&[line], &values, &catalog))
}

fn marks(octets: &[u8]) -> Vec<u8> {
    let count = 0x81 + u8::try_from(octets.len()).expect("a small count");
    let head = [0x39, 0x81, 0xe8, 0x20, 0x0a, 0x37, count, 0x81];
    [&head, octets, &[0xfe]].concat()
}

#[test]
fn the_body_line_look_is_unchanged_only_for_its_edges() {
    let native = element_of(
        "MechanicalTool",
        marks(&[0; 4]),
        &[display_value(0x3a, &[0x18, 1, 2])],
    );
    let displays = BlockDisplay::all(&native);
    let record = displays[0].record(2).expect("a group");
    assert_eq!(record.unread, ["VPLine"]);
}

#[test]
fn many_display_values_read_a_large_record_one_time() {
    let count = 1 << 16;
    let native = element(
        marks(&[0; 4]).repeat(count),
        &vec![display_value(0x3a, &[0x18, 1, 4]); count],
    );
    let displays = BlockDisplay::all(&native);
    let record = displays[0].record(2).expect("a group");
    assert_eq!(record.unread.len(), count);
}
