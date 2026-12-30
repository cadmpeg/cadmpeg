// SPDX-License-Identifier: Apache-2.0
//! A `.brp` member that `Document.xml` names and the archive lacks is one
//! loss; the shapes that are present still decode.

use std::io::{Cursor, Read};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive_entries, CORE_DESIGN_PRODUCT};
use crate::FcstdCodec;

const BOX_FACES: usize = 6;

fn document(files: &[(&str, &str)]) -> String {
    let mut declarations = String::new();
    let mut data = String::new();
    for &(name, file) in files {
        for part in [r#"<Object type="Part::Feature" name=""#, name, r#""/>"#] {
            declarations.push_str(part);
        }
        for part in [
            r#"<Object name=""#,
            name,
            r#""><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file=""#,
            file,
            r#""/></Property></Properties></Object>"#,
        ] {
            data.push_str(part);
        }
    }
    let count = files.len();
    format!(
        r#"<?xml version="1.0"?>
<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="{count}">{declarations}</Objects>
<ObjectData Count="{count}">{data}</ObjectData></Document>"#
    )
}

fn box_shape() -> Vec<u8> {
    let mut source =
        zip::ZipArchive::new(Cursor::new(CORE_DESIGN_PRODUCT)).expect("read box fixture");
    let mut entry = source.by_name("Box.Shape.brp").expect("box shape entry");
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).expect("read box shape");
    bytes
}

fn decode(depth: DecodeDepth, with_present: bool) -> cadmpeg_ir::codec::DecodeResult {
    let document = document(&[("Present", "Present.brp"), ("Missing", "Missing.brp")]);
    let shape = box_shape();
    let mut entries = vec![("Document.xml", document.as_bytes())];
    if with_present {
        entries.push(("Present.brp", shape.as_slice()));
    }
    FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&entries)),
            &DecodeOptions {
                demand: depth.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("a missing shape member is not a refusal")
}

fn missing_losses(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    cadmpeg_test_support::losses::charged_local(
        &result.report().losses,
        "metadata.persistence-side-entry-unresolved",
    )
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[test]
fn the_present_shape_decodes_when_a_sibling_member_is_missing() {
    for depth in [DecodeDepth::Design, DecodeDepth::Geometry] {
        let decoded = decode(depth, true);
        let geometry = &decoded.ir().geometry;
        assert_eq!(geometry.bodies.len(), 1, "{depth:?}");
        assert_eq!(geometry.faces.len(), BOX_FACES, "{depth:?}");
        let losses = missing_losses(&decoded);
        let [loss] = losses.as_slice() else {
            panic!("{depth:?}: one missing-member loss: {losses:?}");
        };
        assert!(
            loss.starts_with("Missing.brp is not in the document"),
            "{depth:?}: {loss}"
        );
    }
}

#[test]
fn a_document_whose_shape_members_are_all_missing_decodes_without_bodies() {
    for depth in [DecodeDepth::Design, DecodeDepth::Geometry] {
        let decoded = decode(depth, false);
        assert!(decoded.ir().geometry.bodies.is_empty(), "{depth:?}");
        let mut names = missing_losses(&decoded)
            .iter()
            .map(|message| {
                message
                    .split(" is not in the document")
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, ["Missing.brp", "Present.brp"], "{depth:?}");
    }
}

#[test]
fn missing_mesh_kernel_costs_only_that_mesh_and_keeps_present_shape() {
    let document = r#"<?xml version="1.0"?>
<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="2">
  <Object type="Part::Feature" name="Present"/>
  <Object type="Mesh::Feature" name="MissingMesh"/>
</Objects>
<ObjectData Count="2">
  <Object name="Present"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Present.brp"/></Property></Properties></Object>
  <Object name="MissingMesh"><Properties Count="1"><Property name="Mesh" type="Mesh::PropertyMeshKernel"><Mesh file="Missing.bms"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let shape = box_shape();
    let entries = [
        ("Document.xml", document.as_bytes()),
        ("Present.brp", shape.as_slice()),
    ];
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&entries)),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("a missing mesh member must not refuse the whole document");
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), BOX_FACES);
    let losses = missing_losses(&decoded);
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("Missing.bms is not in the document")),
        "{losses:?}"
    );
}
