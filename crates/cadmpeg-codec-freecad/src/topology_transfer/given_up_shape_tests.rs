// SPDX-License-Identifier: Apache-2.0
//! A shape that does not read or transfer costs only that shape.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

#[test]
fn gives_up_a_shape_whose_placed_vertex_position_overflows_to_non_finite() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    // The location and both vertex points are finite; their sum is not.
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 1
1 1 0 0 1.7e308 0 1 0 0 0 0 1 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 1 -2 1 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the shape is given up, not the document");

    let given_up = given_up_shapes(&decoded);
    assert!(
        matches!(
            given_up.as_slice(),
            [message] if message.contains("position contains a non-finite coordinate")
        ),
        "the loss names the placed vertex position: {given_up:?}"
    );
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().geometry.curves.is_empty());
}

/// The messages of the losses that give up one shape record.
fn given_up_shapes(result: &cadmpeg_ir::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            matches!(
                loss.code.to_string().as_str(),
                "decode/record.unreadable" | "decode/record.undecoded"
            )
        })
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn an_untransferable_shape_costs_only_itself() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="Part::Feature" name="Overflow" id="1"/><Object type="Part::Feature" name="Good" id="2"/><Object type="Part::Feature" name="Garbled" id="3"/><Object type="Part::Feature" name="Twice" id="4"/></Objects>
<ObjectData Count="4"><Object name="Overflow"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Overflow.brp"/></Property></Properties></Object><Object name="Good"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Good.brp"/></Property></Properties></Object><Object name="Garbled"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Garbled.brp"/></Property></Properties></Object><Object name="Twice"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Twice.brp"/><Part file="Twice.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    // The location and both vertex points are finite; their sum is not.
    let overflow = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 1
1 1 0 0 1.7e308 0 1 0 0 0 0 1 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 1 -2 1 *
+1 0 *";
    let good = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 0 -2 0 *
+1 0 *";
    let garbled = b"CASCADE Topology V1, (c) Matra-Datavision
Locations many";
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Overflow.brp", overflow),
        ("Good.brp", good),
        ("Garbled.brp", garbled),
        ("Twice.brp", good),
    ]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("one bad shape does not refuse the document");

    // The element-map read also states its own loss for the two carriers.
    let mut given_up = given_up_shapes(&decoded);
    given_up.retain(|message| message.contains("states no shape"));
    assert_eq!(given_up.len(), 3, "{given_up:?}");
    for owner in ["Overflow", "Garbled", "Twice"] {
        let property = format!("property fcstd:native:property#{owner}:Shape states no shape");
        assert!(
            given_up.iter().any(|message| message.contains(&property)),
            "{owner}: {given_up:?}"
        );
    }
    let geometry = &decoded.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.edges.len(), 1);
    assert_eq!(geometry.vertices.len(), 2);
    assert_eq!(geometry.curves.len(), 1);
    let findings = crate::test_support::validate_native(decoded.ir());
    assert!(findings.is_empty(), "{findings:?}");
}
