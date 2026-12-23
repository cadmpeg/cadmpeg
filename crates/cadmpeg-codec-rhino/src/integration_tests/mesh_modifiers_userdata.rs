// SPDX-License-Identifier: Apache-2.0
//! Mesh-modifier XML userdata admission and retention contracts.

use super::{assert_point_and_retention, assert_valid, decode_object};
use crate::chunks::ArchiveVersion;
use crate::mesh_modifiers;
use crate::test_support::test_archive as support;
use crate::wire::Uuid;

const MODIFIER_XML: [(&str, &str); 5] = [
    ("displacement", "<xml><new-displacement-object-data/></xml>"),
    ("edge_softening", "<xml><edge-softening-object-data/></xml>"),
    ("thickening", "<xml><thickening-object-data/></xml>"),
    ("curve_piping", "<xml><curve-piping-object-data/></xml>"),
    ("shut_lining", "<xml><shut-lining-object-data/></xml>"),
];

fn modifier_ids(label: &str) -> (Uuid, Uuid) {
    match label {
        "displacement" => (
            mesh_modifiers::DISPLACEMENT_CLASS,
            mesh_modifiers::DISPLACEMENT_ITEM,
        ),
        "edge_softening" => (
            mesh_modifiers::EDGE_SOFTENING_CLASS,
            mesh_modifiers::EDGE_SOFTENING_ITEM,
        ),
        "thickening" => (
            mesh_modifiers::THICKENING_CLASS,
            mesh_modifiers::THICKENING_ITEM,
        ),
        "curve_piping" => (
            mesh_modifiers::CURVE_PIPING_CLASS,
            mesh_modifiers::CURVE_PIPING_ITEM,
        ),
        "shut_lining" => (
            mesh_modifiers::SHUT_LINING_CLASS,
            mesh_modifiers::SHUT_LINING_ITEM,
        ),
        _ => panic!("unknown mesh modifier {label}"),
    }
}

fn warning_label(label: &str) -> &str {
    match label {
        "edge_softening" => "edge-softening",
        "curve_piping" => "curve-piping",
        "shut_lining" => "shut-lining",
        other => other,
    }
}

fn object_record(archive: ArchiveVersion, userdata: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::object_record_with_attribute_userdata(
        archive,
        1,
        crate::test_support::test_dump::POINT_CLASS,
        &support::point_payload([1.25, -2.5, 3.75]),
        &crate::test_support::test_dump::tagged_attributes(&[], 0),
        userdata,
    )
}

fn xml_payload(version: i32, xml: &str) -> Vec<u8> {
    let mut payload = version.to_le_bytes().to_vec();
    if version == 2 {
        payload.extend((i32::try_from(xml.len()).expect("fixture value fits i32")).to_le_bytes());
        payload.extend(xml.as_bytes());
    }
    payload.extend([0xde, 0xad]);
    payload
}

fn modifier_userdata(archive: ArchiveVersion, label: &str, version: i32, xml: &str) -> Vec<u8> {
    let (class, item) = modifier_ids(label);
    crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
        archive,
        class.to_wire(),
        item.to_wire(),
        mesh_modifiers::MESH_MODIFIER_PLUGIN.to_wire(),
        50,
        202_608_010,
        &xml_payload(version, xml),
    )
}

#[test]
fn current_mesh_modifier_xml_reaches_each_native_field() {
    let archive = ArchiveVersion::V5;
    for (label, xml) in MODIFIER_XML {
        let userdata = modifier_userdata(archive, label, 2, xml);
        let record = object_record(archive, &userdata);
        let result = decode_object(202_608_010, &record);

        assert_point_and_retention(&result, &record);
        let modifiers = result.ir().native.namespace_any("rhino").unwrap().arenas()
            ["object_presentation"][0]
            .field("mesh_modifiers")
            .expect("current mesh modifier");
        assert!(modifiers.get(label).is_some(), "missing {label} modifier");
        assert_valid(&result);
    }
}

#[test]
fn future_mesh_modifier_xml_keeps_object_and_drops_only_modifier() {
    let archive = ArchiveVersion::V5;
    for (label, xml) in MODIFIER_XML {
        let userdata = modifier_userdata(archive, label, 3, xml);
        let record = object_record(archive, &userdata);
        let result = decode_object(202_608_010, &record);

        assert_point_and_retention(&result, &record);
        assert!(
            result.ir().native.namespace_any("rhino").unwrap().arenas()["object_presentation"][0]
                .field("mesh_modifiers")
                .is_none()
        );
        assert!(result.report().losses.iter().any(|loss| {
            loss.message.contains(warning_label(label))
                && loss.message.contains("userdata")
                && loss.message.contains("unsupported")
        }));
        assert_valid(&result);
    }
}

#[test]
fn malformed_mesh_modifier_xml_keeps_object_and_drops_only_modifier() {
    let archive = ArchiveVersion::V5;
    for (label, _) in MODIFIER_XML {
        let userdata = modifier_userdata(archive, label, 2, "<xml><broken>");
        let record = object_record(archive, &userdata);
        let result = decode_object(202_608_010, &record);

        assert_point_and_retention(&result, &record);
        assert!(
            result.ir().native.namespace_any("rhino").unwrap().arenas()["object_presentation"][0]
                .field("mesh_modifiers")
                .is_none()
        );
        assert!(result.report().losses.iter().any(|loss| {
            loss.message.contains(warning_label(label))
                && loss.message.contains("userdata")
                && loss.message.contains("dropped")
        }));
        assert_valid(&result);
    }
}
