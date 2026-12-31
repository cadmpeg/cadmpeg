// SPDX-License-Identifier: Apache-2.0
//! The native records that a decode without the native namespaces stores.

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::test_support::{decode_without_native, stored_properties};

#[test]
fn an_external_geometry_setting_names_a_stored_property() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Source.Edge1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge1" Flags="0"/></GeoExtensions><GeomPoint X="5" Y="6" Z="0"/></Geometry>
</GeometryList></Property>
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

#[test]
fn feature_label_matching_property_id_does_not_retain_unrelated_property() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box"/>
 <Object type="App::FeaturePython" name="Other"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="4">
  <Property name="Label" type="App::PropertyString"><String value="fcstd:native:property#Other:Foo"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Other"><Properties Count="1">
  <Property name="Foo" type="App::PropertyString"><String value="secret"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = decode_without_native(&archive(document));
    let ir = decoded.ir();
    assert!(
        !stored_properties(ir).contains("fcstd:native:property#Other:Foo"),
        "feature Label must not retain an unrelated property: {:?}",
        stored_properties(ir)
    );
}
