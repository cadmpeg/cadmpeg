// SPDX-License-Identifier: Apache-2.0
//! The native records that a decode without the native namespaces stores.

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::test_support::{decode_without_native, stored_properties};

#[test]
fn an_external_geometry_setting_names_a_stored_property() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = decode_without_native(&archive(document));
    let ir = decoded.ir();
    assert_valid_document(ir);
    let [entity] = ir.design.sketch_entities.as_slice() else {
        panic!("one linked geometry")
    };
    let settings = cadmpeg_core::serde_erase::json::to_value(&entity.source_settings).unwrap();
    let property = settings["fcstd:external_link_property"]["value"]["value"]
        .as_str()
        .expect("the setting names its property");
    assert_eq!(property, "fcstd:native:property#Sketch:ExternalGeometry");
    assert!(stored_properties(ir).contains(property));
}
