// SPDX-License-Identifier: Apache-2.0
//! A color or material list counts the placed subelements of the shape.

use super::*;

const COUNT_MISMATCH: &str = "appearance.topology-color-count-mismatch";

/// The bytes of the CC0 recipe `name`.
pub(super) fn recipe(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/recipes")
            .join(format!("{name}.FCStd")),
    )
    .expect("CC0 recipe")
}

/// The pad's shell uses one of its five face records at two locations, and
/// the pad's list holds six records.
#[test]
fn a_list_has_one_record_for_each_placed_face() {
    for name in ["0.21.2-F11b", "1.1.4-F11b"] {
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(recipe(name)), &DecodeOptions::default())
            .unwrap();
        assert_valid_document(decoded.ir());
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .all(|loss| loss.code.local_code() != COUNT_MISMATCH),
            "{name}: {:?}",
            decoded.report().losses
        );
    }
}

#[test]
fn a_list_on_a_shape_without_faces_names_both_counts() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="Part::Feature" name="Model"/></Objects><ObjectData Count="1"><Object name="Model"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData></Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let list = |count: u8, record: usize| {
        let mut bytes = u32::from(count).to_le_bytes().to_vec();
        bytes.resize(4 + record * usize::from(count), 0);
        bytes
    };
    let colors = |count| list(count, 4);
    let materials = |count| list(count, 24);
    for (property, list, message) in [
        (
            r#"<Property name="ShapeAppearance" type="App::PropertyMaterialList"><MaterialList file="List" version="2"/></Property>"#,
            materials(2),
            Some("material count 2 does not match 0 mapped Face"),
        ),
        (
            r#"<Property name="DiffuseColor" type="App::PropertyColorList"><ColorList file="List"/></Property>"#,
            colors(3),
            Some("color count 3 does not match 0 mapped"),
        ),
        (
            r#"<Property name="DiffuseColor" type="App::PropertyColorList"><ColorList file="List"/></Property>"#,
            colors(1),
            None,
        ),
        (
            r#"<Property name="ShapeAppearance" type="App::PropertyMaterialList"><MaterialList file="List" version="2"/></Property>"#,
            materials(0),
            None,
        ),
    ] {
        let gui = model_gui(property);
        let decoded = decode_entries(&[
            ("Document.xml", document),
            ("GuiDocument.xml", gui.as_bytes()),
            ("List", &list),
            ("Shape.brp", brep),
        ])
        .expect("a shape of one vertex");
        let messages = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == COUNT_MISMATCH)
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>();
        match message {
            Some(expected) => {
                assert_eq!(messages.len(), 1);
                assert!(messages[0].contains(expected), "{}", messages[0]);
            }
            None => assert!(messages.is_empty(), "{messages:?}"),
        }
    }
}
