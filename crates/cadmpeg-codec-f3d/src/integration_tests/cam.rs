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

fn with_documents(archive: &[u8], paths: &[&str]) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut source = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        output
            .raw_copy_file(source.by_index_raw(index).unwrap())
            .unwrap();
    }
    for path in paths {
        output
            .start_file(
                *path,
                crate::zip_write::file_options(zip::CompressionMethod::Stored),
            )
            .unwrap();
        output.write_all(b"<tool-table/>").unwrap();
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn cam_documents_use_each_asset_folder() {
    let paths = [
        "Toolpath/Iron.Document/theIronDoc.irondoc",
        "Other[Active]/Iron.Document/theIronDoc.irondoc",
    ];
    let source = crate::test_support::zip_fixture::f3d_with_smbh(&synthetic_geometry_smbh());
    let decoded = super::decode(with_documents(&source, &paths));
    let records: Vec<crate::records::cam::CamToolDocument> = decoded
        .ir()
        .native
        .namespace("f3d")
        .unwrap()
        .arena_as("cam_tool_documents")
        .unwrap();
    assert_eq!(records.len(), 2);
    for path in paths {
        let record = records.iter().find(|record| record.stream == path).unwrap();
        assert_eq!(
            record.id,
            crate::ids::native_scoped_id(path, "cam-tool-document", 0)
        );
        assert_eq!(record.bytes.as_slice(), b"<tool-table/>");
    }
    assert_ne!(records[0].id, records[1].id);
    super::assert_valid(&decoded);
}

#[test]
fn cam_member_documents_keep_occurrence_identities() {
    use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive};
    let root = f3d_with_identity_xrefs(
        "assembly-design",
        "root.f3d",
        &[("first.f3d", "first-role"), ("second.f3d", "second-role")],
    );
    let path = "Toolpath[Active]/Iron.Document/theIronDoc.irondoc";
    let member = crate::test_support::zip_fixture::f3d_with_smbh(&synthetic_geometry_smbh());
    let member = with_documents(&member, &[path]);
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("first.f3d", &member),
            ("second.f3d", &member),
        ],
    );
    let decoded = crate::test_support::archive_session::decode(
        &mut std::io::Cursor::new(archive),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    let records: Vec<crate::records::cam::CamToolDocument> = decoded
        .ir()
        .native
        .namespace("f3d")
        .unwrap()
        .arena_as("cam_tool_documents")
        .unwrap();
    assert_eq!(records.len(), 2);
    assert_ne!(records[0].id, records[1].id);
    let local = crate::ids::native_scoped_id(path, "cam-tool-document", 0);
    for record in records {
        assert_ne!(record.id, local);
        assert!(record.id.ends_with(local.strip_prefix("f3d:").unwrap()));
        assert_eq!(record.stream, path);
        assert_eq!(record.bytes.as_slice(), b"<tool-table/>");
    }
    assert!(cadmpeg_ir::validate_neutral(decoded.ir()).unwrap().is_ok());
}

#[test]
fn cam_source_less_write_reports_document_omission() {
    let decoded = super::decode(f3d_with_configuration(
        &synthetic_geometry_smbh(),
        "Toolpath[Active]/Iron.Document/theIronDoc.irondoc",
        b"<tool-table/>",
    ));
    let json = decoded.ir().to_canonical_json().unwrap();
    let ir = cadmpeg_ir::CadIr::from_json(&json).unwrap();
    crate::test_support::assert_written_with_loss(
        &ir,
        None,
        "export/native.records-omitted",
        "CAM tool documents",
    );
}
