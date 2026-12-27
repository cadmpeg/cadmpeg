// SPDX-License-Identifier: Apache-2.0
//! Attachment-frame transfer unit tests.

use crate::test_support::test_archive::{
    archive, assert_malformed_document, assert_valid_document,
};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn retains_support_attachment_and_distinct_offset_frame() {
    let list = r#"type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Support" sub="Face1"/></LinkSubList>"#;
    let one = r#"type="App::PropertyLinkSub"><LinkSub value="Support" count="1"><Sub value="Face1"/></LinkSub>"#;
    let [current, former] = super::SUPPORT_NAMES;
    for (name, value) in [(current, list), (former, list), (former, one)] {
        assert_support_attachment_and_offset_frame(&format!(
            "<Property name=\"{name}\" {value}</Property>"
        ));
    }
}

#[track_caller]
fn assert_support_attachment_and_offset_frame(support: &str) {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Feature" name="Support" id="1"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Support"><Properties Count="0"/></Object>
 <Object name="Sketch"><Properties Count="5">
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  {support}
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="2" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        .replace("{support}", support);
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("attachment");
    let namespace = result.ir().native.namespace_any("fcstd").expect("native");
    let attachments = namespace
        .arena_as::<crate::native::AttachmentRecord>("attachments")
        .expect("attachments");
    assert_eq!(attachments.len(), 1);
    assert_eq!(
        attachments[0].map_mode.map(|mode| mode.to_string()),
        Some("5".to_owned())
    );
    assert_eq!(
        attachments[0].supports[0]
            .as_ref()
            .expect("support")
            .object(),
        Some("fcstd:native:object#Support")
    );
    assert_eq!(
        attachments[0].supports[0]
            .as_ref()
            .expect("support")
            .subelements(),
        ["Face1"]
    );
    assert_eq!(
        attachments[0].placement().expect("placement").rows()[0][3],
        10.0
    );
    assert_eq!(attachments[0].offset().expect("offset").rows()[0][3], 2.0);
    assert_eq!(attachments[0].effective_frame()[0][3], 12.0);
    let sketch = result.ir().design.sketches.first().expect("sketch");
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch")
    };
    assert_eq!(
        plane
            .resolved
            .as_ref()
            .expect("resolved sketch placement")
            .origin
            .get()
            .x,
        10.0
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn rejects_ambiguous_attachment_carriers() {
    for property in [
        r#"<Property name="MapMode" type="App::PropertyString"><String value="FlatFace"/><String value="Deformed"/></Property>"#,
        r#"<Property name="AttachmentSupport" type="App::PropertyLinkSub"><LinkSub value="Support" count="1"><Sub value="Face1"/></LinkSub></Property>"#,
        r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="55"/></Property>"#,
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">{property}</Properties></Object></ObjectData>
</Document>"#
        );
        assert_malformed_document(&document);
    }
}

#[test]
fn rejects_noncanonical_map_mode_value_grammar() {
    for property in [
        r#"<Property name="MapMode" type="App::PropertyEnumeration"><String value="FlatFace"/></Property>"#,
        r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/><CustomEnumList count="1"><Enum value="FlatFace"/></CustomEnumList></Property>"#,
        r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer/></Property>"#,
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">{property}</Properties></Object></ObjectData>
</Document>"#
        );
        assert_malformed_document(&document);
    }
}

#[test]
fn effective_frame_cancels_large_translations_without_overflow() {
    let frame = |rows| crate::native::frame::FiniteFrame::try_from(rows).expect("rigid frame");
    let record = crate::native::AttachmentRecord::try_new(
        "attachment".to_owned(),
        "object".to_owned(),
        Vec::new(),
        None,
        Some(frame([
            [0.6, 0.8, 0.0, -1.79e308],
            [-0.8, 0.6, 0.0, 0.258e308],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])),
        Some(frame([
            [1.0, 0.0, 0.0, 1.29e308],
            [0.0, 1.0, 0.0, 1.29e308],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])),
    )
    .expect("the product is finite");
    let [[_, _, _, x], ..] = record.effective_frame();
    assert!((x / 1.6e306 - 1.0).abs() < 1.0e-10, "got {x}");
}
