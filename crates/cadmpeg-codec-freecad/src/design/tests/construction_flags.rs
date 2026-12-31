// SPDX-License-Identifier: Apache-2.0
//! Tests of where a sketch states construction geometry.

use crate::test_support::test_archive::archive;
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn construction_geometry_is_read_from_the_element_or_the_mode_flags() {
    let line = |flags: &str, element: &str| {
        format!(
            r#"<Geometry type="Part::GeomLineSegment"><GeoExtensions count="1"><GeoExtension type="Sketcher::SketchGeometryExtension" internalGeometryType="0" geometryModeFlags="{flags}" geometryLayer="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" StartZ="0" EndX="1" EndY="0" EndZ="0"/>{element}</Geometry>"#
        )
    };
    let ordinary = "00000000000000000000000000000000";
    let construction = "00000000000000000000000000000010";
    let blocked = "00000000000000000000000000000001";
    let geometry = [
        line(ordinary, ""),
        line(construction, ""),
        line(blocked, ""),
        line(construction, r#"<Construction value="0"/>"#),
        line(ordinary, r#"<Construction value="1"/>"#),
        line(ordinary, r#"<Construction value="false"/>"#),
    ]
    .concat();
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects><ObjectData Count="1"><Object name="Sketch"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">{geometry}</GeometryList></Property></Properties></Object></ObjectData></Document>"#
    );
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("sketch decodes");
    let stated: Vec<Option<bool>> = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.construction)
        .collect();
    assert_eq!(stated, [false, true, false, false, true, false].map(Some));
}
