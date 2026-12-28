// SPDX-License-Identifier: Apache-2.0
//! Native geometry statements from complete object property lists.

use cadmpeg_ir::design::feature::{FeatureOperation, NativeGeometry};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::native::{ObjectRecord, PropertyRecord};
use crate::test_support::brep_text::CYLINDER;
use crate::test_support::test_archive::{archive_entries, assert_valid_document, decode_entries};
use crate::test_support::{feature_of, native_arena};
use crate::FcstdCodec;

const PROXY: &str = r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="bnVsbA==" encoded="yes" module="Path.Base.PropertyBag" class="PropertyBag"/></Property>"#;
const SHAPE: &str = r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="Object.Shape.brp"/></Property>"#;

const LABEL: &str =
    r#"<Property name="Label" type="App::PropertyString"><String value="Attributes"/></Property>"#;
const UNKNOWN: &str = r#"<Property name="Custom" type="Custom::Unknown"><Value/></Property>"#;
const LINK: &str =
    r#"<Property name="Support" type="App::PropertyLink"><Link value=""/></Property>"#;
const GEOMETRY: &str = r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>"#;
const MESH: &str = r#"<Property name="Tool" type="Mesh::PropertyMeshKernel"><Mesh file="Object.Tool.bms"/></Property>"#;

fn geometry(ir: &CadIr, name: &str) -> Option<NativeGeometry> {
    let FeatureOperation::Native { geometry, .. } = &feature_of(ir, name).definition.operation
    else {
        panic!("native feature {name}");
    };
    *geometry
}

fn document(properties: &[&str]) -> String {
    let count = properties.len();
    let properties = properties.concat();
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="PartDesign::Body" name="Body"/><Object type="App::FeaturePython" name="Object"/></Objects>
<ObjectData Count="2">
<Object name="Body"><Properties Count="2">
<Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Object"/></LinkList></Property>
<Property name="Tip" type="App::PropertyLink"><Link value="Object"/></Property>
</Properties></Object>
<Object name="Object"><Properties Count="{count}">{properties}</Properties></Object>
</ObjectData>
</Document>"#
    )
}

fn synthetic(properties: &[&str], shape: Option<&[u8]>) -> CadIr {
    let document = document(properties);
    let mut entries = vec![("Document.xml", document.as_bytes())];
    if let Some(shape) = shape {
        entries.push(("Object.Shape.brp", shape));
    }
    let decoded = decode_entries(&entries).expect("synthetic object");
    assert_valid_document(decoded.ir());
    decoded.ir().clone()
}

#[test]
fn native_geometry_requires_the_complete_property_list() {
    for (properties, expected) in [
        (vec![PROXY], Some(NativeGeometry::None)),
        (vec![], None),
        (vec![LABEL], None),
        (vec![PROXY, UNKNOWN], None),
        (vec![PROXY, LINK], None),
        (vec![PROXY, GEOMETRY], None),
        (vec![PROXY, SHAPE], Some(NativeGeometry::Unread)),
        (vec![SHAPE], Some(NativeGeometry::Unread)),
    ] {
        let ir = synthetic(&properties, None);
        assert_eq!(geometry(&ir, "Object"), expected, "{properties:?}");
    }
}

#[test]
fn native_geometry_with_a_read_shape_stays_unknown() {
    for properties in [vec![SHAPE], vec![PROXY, SHAPE]] {
        let ir = synthetic(&properties, Some(CYLINDER.as_bytes()));
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(geometry(&ir, "Object"), None);
    }
}

#[test]
fn native_geometry_of_a_member_that_does_not_open_is_not_none() {
    for (properties, member, expected) in [
        (
            vec![PROXY, LABEL, SHAPE],
            "Object.Shape.brp",
            Some(NativeGeometry::Unread),
        ),
        (
            vec![LABEL, SHAPE],
            "Object.Shape.brp",
            Some(NativeGeometry::Unread),
        ),
        (vec![PROXY, LABEL, MESH], "Object.Tool.bms", None),
    ] {
        let document = document(&properties);
        let archive = archive_entries(&[
            ("Document.xml", document.as_bytes()),
            (member, CYLINDER.as_bytes()),
        ]);
        let damaged = super::unreadable_shapes::corrupt(&archive, &[member]);
        let decoded = FcstdCodec
            .decode(
                &mut std::io::Cursor::new(damaged),
                &DecodeOptions::default(),
            )
            .expect("the rest of the document decodes");
        assert_valid_document(decoded.ir());
        assert!(
            native_arena::<PropertyRecord>(decoded.ir(), "properties")
                .iter()
                .all(|property| !matches!(property.name.as_str(), "Shape" | "Tool")),
            "{member}: the property is dropped"
        );
        assert_eq!(geometry(decoded.ir(), "Object"), expected, "{properties:?}");
    }
}

#[test]
fn native_geometry_in_cam_attributes_has_no_shape() {
    for name in [
        "cam-1.0.2",
        "cam-1.1.4",
        "cam-loose-1.0.2",
        "cam-loose-1.1.4",
        "cam-stock-1.1.4",
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/cam")
            .join(format!("{name}.FCStd"));
        let bytes = std::fs::read(path).expect("committed CAM fixture");
        let decoded = crate::test_support::cached_full_decode(&bytes).expect("CAM decode");
        let ir = decoded.ir();
        let properties = native_arena::<PropertyRecord>(ir, "properties");
        let objects = native_arena::<ObjectRecord>(ir, "objects");
        let mut attributes = 0;
        let mut shapes = 0;
        for object in objects {
            let owned = properties
                .iter()
                .filter(|property| property.owner == object.id().as_str())
                .collect::<Vec<_>>();
            if owned
                .iter()
                .any(|property| property.name == "Label" && property.label() == Some("Attributes"))
            {
                attributes += 1;
                assert_eq!(
                    geometry(ir, object.name().as_str()),
                    Some(NativeGeometry::None),
                    "{name}"
                );
            }
            if owned
                .iter()
                .any(|property| property.type_name == "Part::PropertyPartShape")
            {
                shapes += 1;
                if let Some(feature) =
                    ir.design.features.iter().find(|feature| {
                        crate::test_support::of_object(feature, object.name().as_str())
                    })
                {
                    assert!(
                        !matches!(
                            feature.definition.operation,
                            FeatureOperation::Native {
                                geometry: Some(NativeGeometry::None),
                                ..
                            }
                        ),
                        "{name}"
                    );
                }
            }
        }
        assert!(attributes > 0, "{name}");
        assert!(shapes > 0, "{name}");
    }
}
