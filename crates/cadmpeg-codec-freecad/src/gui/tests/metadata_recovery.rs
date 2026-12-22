// SPDX-License-Identifier: Apache-2.0
//! GUI metadata recovery keeps geometry and a native GUI document carrier.

use super::*;
use crate::native::GuiDocumentRecord;
use crate::test_support::test_archive::{assert_valid_document, rewrite_entry, GEOMETRY};

#[test]
fn malformed_gui_metadata_keeps_geometry_and_valid_native_state() {
    let expected = FcstdCodec
        .decode(&mut Cursor::new(GEOMETRY), &DecodeOptions::default())
        .unwrap();
    for (gui, given_up) in [
        (b"<Document SchemaVersion=\"1\"><ViewProviderData Count=\"0\"/></Document>".as_slice(), false),
        (b"<Document SchemaVersion=\"1\"><Camera settings=\"\"/><Camera settings=\"\"/></Document>".as_slice(), false),
        (b"<Document SchemaVersion=\"99\"><ViewProviderData Count=\"2\"/></Document>".as_slice(), true),
        (b"<Document SchemaVersion=\"1\"><Camera/></Document>".as_slice(), false),
        (b"<Document".as_slice(), true),
        (b"\xff".as_slice(), true),
    ] {
        let source = rewrite_entry(GEOMETRY, "GuiDocument.xml", |_| gui.to_vec());
        let recovered = FcstdCodec
            .decode(&mut Cursor::new(&source), &DecodeOptions::default())
            .unwrap();
        // Presentation is owned by GUI metadata; geometric entities are independent.
        assert_eq!(recovered.ir().geometry.faces, expected.ir().geometry.faces);
        let without_style = |bodies: &[cadmpeg_ir::topology::Body]| {
            let mut bodies = bodies.to_vec();
            for body in &mut bodies {
                body.visible = None;
                body.color = None;
            }
            bodies
        };
        assert_eq!(
            without_style(&recovered.ir().geometry.bodies),
            without_style(&expected.ir().geometry.bodies)
        );
        assert_eq!(
            recovered.ir().geometry.surfaces,
            expected.ir().geometry.surfaces
        );
        assert_valid_document(recovered.ir());
        assert!(crate::test_support::validate_native(recovered.ir()).is_empty());
        let documents = recovered
            .ir()
            .native
            .namespace_any("fcstd")
            .unwrap()
            .arena_as::<GuiDocumentRecord>("gui_documents")
            .unwrap();
        assert_eq!(documents.len(), 1);
        assert_eq!(gui_document_given_up(&recovered).is_some(), given_up, "{gui:?}");
    }
}
