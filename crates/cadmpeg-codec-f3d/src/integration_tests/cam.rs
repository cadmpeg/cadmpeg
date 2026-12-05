// SPDX-License-Identifier: Apache-2.0
//! CAM documents remain accessible without interpreting tool units.

use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_configuration;

#[test]
fn cam_tool_document_preserves_xml_bytes() {
    let xml = br#"<?xml version="1.0"?><tool-table><tool number="7" type="end mill"><parameter name="diameter" value="6"/></tool></tool-table>"#;
    let decoded = super::decode(f3d_with_configuration(
        &synthetic_geometry_smbh(),
        "Toolpath[Active]/Iron.Document/theIronDoc.irondoc",
        xml,
    ));
    let namespace = decoded.ir().native.namespace("f3d").unwrap();
    let records: Vec<serde_json::Value> = namespace.arena_as("cam_tool_documents").unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0]["bytes"],
        cadmpeg_core::serde_erase::json::to_value(cadmpeg_ir::native::bytes::NativeBytes::new(
            xml.as_slice()
        ),)
        .unwrap()
    );
    assert_eq!(
        records[0]["stream"],
        "Toolpath[Active]/Iron.Document/theIronDoc.irondoc"
    );
    assert_eq!(
        records[0]["id"],
        crate::ids::native_scoped_id(
            "Toolpath[Active]/Iron.Document/theIronDoc.irondoc",
            "cam-tool-document",
            0
        )
    );
    super::assert_valid(&decoded);
}

#[test]
fn cam_tool_document_absent_adds_no_arena() {
    let decoded = super::decode(crate::test_support::zip_fixture::f3d_with_smbh(
        &synthetic_geometry_smbh(),
    ));
    assert!(!decoded
        .ir()
        .native
        .namespace("f3d")
        .unwrap()
        .arenas()
        .keys()
        .any(|name| name.as_str() == "cam_tool_documents"));
}
