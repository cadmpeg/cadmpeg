// SPDX-License-Identifier: Apache-2.0
//! A shape whose declared counts pass a million records decodes.

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::brep_text::polygon_payload;
use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

#[test]
fn shape_above_a_million_records_decodes() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let payload = polygon_payload(1_000_001);
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Shape.brp", &payload),
    ]);
    FcstdCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("a shape within the session ceilings decodes");
}
