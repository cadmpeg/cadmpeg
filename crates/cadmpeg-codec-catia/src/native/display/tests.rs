// SPDX-License-Identifier: Apache-2.0
//! Display names and display values of synthetic records.

use super::{
    alias, attribute_color, component_color, display_name, plain_global, states_nothing,
    BlockDisplay, ComponentColor, Subject,
};
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{
    compact, display_value, displayed_part, stream_with_catalog_values, stream_with_value_block,
    ValuedEntity, DISPLAY_CATALOG, VP_GLOBAL, VP_LINE, VP_MESH,
};

#[test]
fn a_name_is_the_alias_or_a_second_field_that_differs_from_the_class() {
    let native = CatiaNative::decode(&displayed_part(None, &[]));
    let catalog = &native.catalogs[0];
    let names = native
        .entity_records
        .iter()
        .map(|entity| {
            (
                entity.entity_id,
                alias(entity, catalog),
                display_name(entity, catalog),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            (2, None, Some("Part1")),
            (3, Some("Rotor"), Some("Rotor")),
            (5, None, Some("Import1")),
            (6, None, Some("Import1")),
            (7, None, Some("Wall")),
            (8, None, None),
            (9, None, None),
            (11, None, Some("Material")),
        ]
    );
}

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
fn an_attribute_set_holds_its_color_and_opacity_first() {
    for (attributes, color, unread) in [
        (&[0x01, 1, 2, 3][..], Some([1, 2, 3, 0xff]), false),
        (&[0x03, 1, 2, 3, 0x80], Some([1, 2, 3, 0x80]), false),
        (&[0x11, 1, 2, 3, 7], Some([1, 2, 3, 0xff]), true),
        (&[0x07, 1, 2, 3, 0x80, 4], Some([1, 2, 3, 0x80]), true),
        (&[0x10, 7], None, true),
        (&[0x01, 1, 2], None, true),
        (&[], None, true),
    ] {
        assert_eq!(
            attribute_color(attributes),
            (color, unread),
            "{attributes:02x?}"
        );
    }
}

/// The last byte of each set with bit `20` names the attributes that pass.
#[test]
fn a_component_set_names_the_attributes_that_pass_to_its_content() {
    let color = |rgba, passes| Some(ComponentColor { rgba, passes });
    let own = [1, 2, 3, 0x80];
    let opaque = [1, 2, 3, 0xff];
    for (attributes, component, unread) in [
        (&[0x21, 1, 2, 3, 1][..], color(opaque, true), false),
        (&[0x23, 1, 2, 3, 0x80, 3], color(own, true), false),
        (&[0x23, 1, 2, 3, 0x80, 1], color(opaque, true), true),
        (&[0x23, 1, 2, 3, 0xff, 1], color(opaque, true), false),
        (&[0x23, 1, 2, 3, 0x80, 0], color(own, false), false),
        (&[0x23, 1, 2, 3, 0x80, 2], color(own, false), true),
        (&[0x03, 1, 2, 3, 0x80], color(own, false), false),
        (&[0x31, 1, 2, 3, 7, 1], color(opaque, true), true),
        (&[0x21, 1, 2, 3, 2], color(opaque, false), true),
        (&[0x21, 1, 2, 3, 1, 0], color(opaque, false), true),
        (&[0x22, 0x80, 2], None, true),
        (&[], None, true),
    ] {
        assert_eq!(
            component_color(attributes),
            (component, unread),
            "{attributes:02x?}"
        );
    }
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

/// The line type and the thickness follow the marks of a sketch element
/// (`catia.md` §7.4).
#[test]
fn the_look_that_a_user_did_not_change_is_no_unread_attribute() {
    let element = |marks| Subject {
        class: "2DLine",
        marks,
    };
    let of = |class| Subject { class, marks: 0 };
    for (subject, attributes, plain) in [
        (element(0), &[0x19, 1, 2, 3, 1, 2][..], true),
        (element(0), &[0x19, 1, 2, 3, 3, 1], false),
        (element(2), &[0x19, 1, 2, 3, 3, 1], true),
        (element(2), &[0x3d, 1, 2, 3, 8, 3, 1, 0], true),
        (element(2), &[0x3d, 1, 2, 3, 8, 3, 1, 4], false),
        (element(1), &[0x18, 4, 1], true),
        (element(0), &[0x18, 1, 4], false),
        (of("2DPoint"), &[0x05, 1, 2, 3, 8], true),
        (of("2DPoint"), &[0x05, 1, 2, 3, 6], false),
        (of("2DCstPoint"), &[0x05, 1, 2, 3, 6], true),
        (of("GSMAxisExplicit"), &[0x19, 0, 0xff, 0, 4, 2], true),
        (of("HybridBody"), &[0x18, 1, 2], true),
        (of("GSMLine"), &[0x18, 1, 2], false),
        (of("Pad"), &[0x02, 0xff], true),
        (of("Pad"), &[0x02, 0x80], false),
        (of("Pad"), &[0x41, 1, 2, 3], false),
        (element(0), &[0x19, 1, 2, 3, 1], false),
        (element(0), &[0x18, 1, 2, 3], false),
        (of("Pad"), &[], false),
    ] {
        assert_eq!(
            subject.plain(attributes),
            plain,
            "{} {attributes:02x?}",
            subject.class
        );
    }
}

/// The construction mark is `02` and the axis mark is `01` (`catia.md` §7.4).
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
    assert!(line(0).plain(&[0x19, 0, 0, 0, 1, 1]));
    assert!(line(0).plain(&[0x19, 0, 0, 0, 1, 2]));
    assert!(!line(0).plain(&[0x19, 0xff, 0xff, 0xff, 1, 1]));
    assert!(!line(2).plain(&[0x19, 0, 0, 0, 1, 1]));
    assert!(Subject {
        class: "2DPoint",
        marks: 0x4a
    }
    .plain(&[0x3d, 0xff, 0xff, 0, 8, 3, 1, 0]));
    assert!(Subject {
        class: "2DPoint",
        marks: 0x4a
    }
    .plain(&[0x05, 0xff, 0xff, 0, 8]));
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

/// A `2DLine` with the value payload `value` and the display values `group`.
fn element(value: Vec<u8>, group: &[Vec<u8>]) -> CatiaNative {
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
    CatiaNative::decode(&stream_with_value_block(&[line], &values, &ELEMENT_CATALOG))
}

/// The property `MngFlgs` with the octets `octets`.
fn marks(octets: &[u8]) -> Vec<u8> {
    let count = 0x81 + u8::try_from(octets.len()).expect("a small count");
    let head = [0x39, 0x81, 0xe8, 0x20, 0x0a, 0x37, count, 0x81];
    [&head, octets, &[0xfe]].concat()
}

#[test]
fn a_color_that_goes_with_the_other_mark_is_a_change() {
    let white = [0x01, 0xff, 0xff, 0xff];
    let gray = [0x01, 0x8c, 0x8c, 0x8c];
    for (mark, attributes, unchanged) in [
        (0, white, true),
        (0, gray, false),
        (2, white, false),
        (2, gray, true),
    ] {
        let native = element(marks(&[mark, 0, 0, 0]), &[display_value(0x3a, &attributes)]);
        let displays = BlockDisplay::all(&native);
        let colors = &displays[0].record(2).expect("a group").colors;
        assert_eq!(colors.len(), 1);
        assert_eq!(colors[0].unchanged, unchanged, "{mark} {attributes:02x?}");
    }
    let translucent = element(
        marks(&[0; 4]),
        &[display_value(0x3a, &[0x03, 0xff, 0xff, 0xff, 0x80])],
    );
    let displays = BlockDisplay::all(&translucent);
    assert!(!displays[0].record(2).expect("a group").colors[0].unchanged);
}

/// Each display value of a record uses the marks of the record. A reading of
/// the value payload for each of them does not end in useful time.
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

#[test]
fn a_mark_a_null_value_and_a_text_in_its_place_state_no_look() {
    for (key, value, nothing) in [
        ("IsRoot", &[0x83, 0x82][..], true),
        ("IsRoot", &[0x83, 0x81], false),
        ("Identifier", &[0x81], true),
        ("Identifier", &[0x83, 0x82], false),
        ("center_offset", &[0x87, 0xe8], true),
        ("center_offset", &[0x87, 0xe7], false),
    ] {
        assert_eq!(states_nothing(key, value), nothing, "{key} {value:02x?}");
    }
    for (value, plain) in [
        (&[0x09][..], true),
        (&[0x2b, 0x00], true),
        (&[0xcd, 0xff, 0x00], true),
        (&[0xe6, 0xff, 0x00], true),
        (&[0x04, 0x55], false),
        (&[0xe7, 0xff, 0x01], false),
        (&[], false),
    ] {
        assert_eq!(plain_global(value), plain, "{value:02x?}");
    }
}
