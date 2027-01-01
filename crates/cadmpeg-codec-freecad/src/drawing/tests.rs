// SPDX-License-Identifier: Apache-2.0
//! `TechDraw` graph transfer unit tests.

#![allow(clippy::doc_markdown)]

use cadmpeg_core::serde_erase::json;

use crate::loss::FreecadLossCode;
use crate::test_support::native_arena;
use crate::test_support::test_archive::{
    archive, archive_entries, assert_valid_document, decode_document, decode_entries,
};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

fn drawing<'a>(
    result: &'a cadmpeg_ir::codec::DecodeResult,
    name: &str,
) -> &'a cadmpeg_ir::drawings::Drawing {
    result
        .ir()
        .model
        .drawings
        .iter()
        .find(|drawing| drawing.id.as_str().ends_with(&format!("#{name}:entity")))
        .unwrap_or_else(|| panic!("{name}"))
}

fn definition(result: &cadmpeg_ir::codec::DecodeResult, name: &str) -> serde_json::Value {
    json::to_value(&drawing(result, name).definition).expect("definition")
}

fn has_loss(result: &cadmpeg_ir::codec::DecodeResult, code: FreecadLossCode, text: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note(String::new()).code && loss.message.contains(text))
}

#[test]
pub(crate) fn recovers_techdraw_page_template_and_view_graph() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Feature" name="Model" id="1"/>
 <Object type="TechDraw::DrawPage" name="Page" id="2"/>
 <Object type="TechDraw::DrawSVGTemplate" name="Template" id="3"/>
 <Object type="TechDraw::DrawViewPart" name="View" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Model"><Properties Count="0"/></Object>
 <Object name="Page"><Properties Count="2">
  <Property name="Template" type="App::PropertyLink"><Link value="Template"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="View"/></LinkList></Property>
 </Properties></Object>
 <Object name="Template"><Properties Count="1"><Property name="Template" type="App::PropertyFileIncluded"><FileIncluded file="page.svg"/></Property></Properties></Object>
 <Object name="View"><Properties Count="5">
  <Property name="Source" type="App::PropertyLink"><Link value="Model"/></Property>
  <Property name="X" type="App::PropertyDistance"><Float value="25"/></Property>
  <Property name="Y" type="App::PropertyDistance"><Float value="40"/></Property>
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="2" min="0.1" max="10" step="0.1"/></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("page.svg", b"<svg/>"),
    ])
    .expect("TechDraw");
    let drawings = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("native")
        .arena_as::<crate::native::DrawingRecord>("drawings")
        .expect("drawings");
    assert_eq!(drawings.len(), 3);
    let page = drawings
        .iter()
        .find(|drawing| drawing.object.ends_with("#Page"))
        .expect("page");
    let template = drawings
        .iter()
        .find(|drawing| drawing.object.ends_with("#Template"))
        .expect("template");
    let view = drawings
        .iter()
        .find(|drawing| drawing.object.ends_with("#View"))
        .expect("view");
    let crate::native::TechDrawKind::Page {
        views,
        template: page_template,
        ..
    } = &page.kind
    else {
        panic!("page record is not TechDrawKind::Page");
    };
    assert_eq!(
        page_template.as_deref(),
        Some("fcstd:native:object#Template")
    );
    assert_eq!(views.as_slice(), ["fcstd:native:object#View"]);
    assert_eq!(template.side_entries, ["page.svg"]);
    assert_eq!(
        view.sources[0].as_ref().expect("source").object(),
        Some("fcstd:native:object#Model")
    );
    assert!(view.parameters.contains_key("Direction"));
    assert_eq!(
        view.parameters["Scale"],
        r#"<Float value="2" min="0.1" max="10" step="0.1"/>"#
    );
    assert_eq!(result.ir().model.drawings.len(), 3);
    assert_eq!(
        definition(&result, "Page"),
        cadmpeg_core::json!({
            "kind": "sheet",
            "template": drawing(&result, "Template").id.as_str(),
            "items": [{
                "drawing": drawing(&result, "View").id.as_str(),
                "position": [25.0, 40.0]
            }]
        })
    );
    let [file] = result.ir().model.assets.as_slice() else {
        panic!("the template's file");
    };
    assert_eq!(
        drawing(&result, "Template").assets,
        std::slice::from_ref(&file.id)
    );
    assert_eq!(
        file.media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/svg+xml")
    );
    assert_eq!(
        definition(&result, "View"),
        cadmpeg_core::json!({
            "kind": "view",
            "shows": [{"entity": {"kind": "feature", "feature": "fcstd:design:feature#Model"}}],
            "scale": 2.0,
            "direction": [0.0, 0.0, 1.0],
            "edge_classes": {},
            "curves": []
        })
    );
    for name in ["Page", "Template", "View"] {
        assert!(drawing(&result, name).native_options.is_empty(), "{name}");
        assert!(drawing(&result, name).source_settings.is_empty(), "{name}");
    }
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn a_page_names_the_links_it_cannot_state() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Feature" name="Model" id="1"/>
 <Object type="TechDraw::DrawPage" name="PageNull" id="2"/>
 <Object type="TechDraw::DrawPage" name="PageModel" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Model"><Properties Count="0"/></Object>
 <Object name="PageNull"><Properties Count="2">
  <Property name="Template" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Model"/></LinkList></Property>
 </Properties></Object>
 <Object name="PageModel"><Properties Count="2">
  <Property name="Template" type="App::PropertyLink"><Link value="Model"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Model"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("typed page links");
    for (name, expected_names) in [
        ("PageNull", &["Model"][..]),
        ("PageModel", &["Template", "Model"][..]),
    ] {
        let page = drawing(&result, name);
        assert_eq!(
            definition(&result, name),
            cadmpeg_core::json!({"kind": "sheet", "items": []})
        );
        assert_eq!(page.unstated, Some(cadmpeg_ir::topology::Unstated::Members));
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == FreecadLossCode::DrawingFactUnstated.note("").code
                    && loss.message.contains(page.id.as_str())
                    && expected_names
                        .iter()
                        .all(|item| loss.message.contains(item))
            }),
            "{name}: {:?}",
            result.report().losses
        );
    }
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn a_template_link_of_a_view_is_an_option() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="TechDraw::DrawPage" name="Page" id="1"/>
 <Object type="TechDraw::DrawSVGTemplate" name="Template" id="2"/>
 <Object type="TechDraw::DrawViewPart" name="View" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Page"><Properties Count="2">
  <Property name="Template" type="App::PropertyLink"><Link value="Template"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="View"/></LinkList></Property>
 </Properties></Object>
 <Object name="Template"><Properties Count="0"/></Object>
 <Object name="View"><Properties Count="1">
  <Property name="Template" type="App::PropertyLink"><Link value="Template"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("page and non-page template links");
    let native_drawings = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("native")
        .arena_as::<crate::native::DrawingRecord>("drawings")
        .expect("drawings");
    let native_view = native_drawings
        .iter()
        .find(|drawing| drawing.object.ends_with("#View"))
        .expect("native view");
    assert_eq!(
        native_view.relationships["Template"][0]
            .as_ref()
            .expect("relationship")
            .object(),
        Some("fcstd:native:object#Template")
    );

    assert_eq!(
        definition(&result, "Page"),
        cadmpeg_core::json!({
            "kind": "sheet",
            "template": drawing(&result, "Template").id.as_str(),
            "items": [{"drawing": drawing(&result, "View").id.as_str()}]
        })
    );
    assert_eq!(
        json::to_value(&drawing(&result, "View").source_settings).expect("settings"),
        cadmpeg_core::json!({
            "fcstd:Template": {"kind": "list", "value": [{"kind": "text", "value": {"kind": "literal", "value": "Template"}}]}
        })
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn every_lister_places_its_items_and_an_unlisted_position_is_an_option() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
<Object type="TechDraw::DrawPage" name="Page"/><Object type="TechDraw::DrawProjGroup" name="Group"/>
<Object type="TechDraw::DrawProjGroupItem" name="Item"/><Object type="TechDraw::DrawProjGroupItem" name="UnlinkedItem"/>
<Object type="TechDraw::DrawViewClip" name="Clip"/><Object type="TechDraw::DrawViewPart" name="Member"/>
<Object type="TechDraw::DrawViewPart" name="Direct"/><Object type="TechDraw::DrawViewBalloon" name="Balloon"/>
</Objects><ObjectData Count="8">
<Object name="Page"><Properties Count="1"><Property name="Views" type="App::PropertyLinkList"><LinkList count="4"><Link value="Group"/><Link value="Clip"/><Link value="Direct"/><Link value="Balloon"/></LinkList></Property></Properties></Object>
<Object name="Group"><Properties Count="3"><Property name="X" type="App::PropertyDistance"><Float value="10"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="20"/></Property><Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Item"/></LinkList></Property></Properties></Object>
<Object name="Item"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="1"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="2"/></Property></Properties></Object>
<Object name="UnlinkedItem"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="3"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="4"/></Property></Properties></Object>
<Object name="Clip"><Properties Count="3"><Property name="X" type="App::PropertyDistance"><Float value="30"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="40"/></Property><Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Member"/></LinkList></Property></Properties></Object>
<Object name="Member"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="5"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="6"/></Property></Properties></Object>
<Object name="Direct"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="50"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="60"/></Property></Properties></Object>
<Object name="Balloon"><Properties Count="2"><Property name="X" type="App::PropertyDistance"><Float value="7"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="8"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let placed = |name: &str, position: [f64; 2]| {
        cadmpeg_core::json!({
            "drawing": drawing(&result, name).id.as_str(),
            "position": position
        })
    };
    assert_eq!(
        definition(&result, "Page")["items"],
        cadmpeg_core::json!([
            placed("Group", [10.0, 20.0]),
            placed("Clip", [30.0, 40.0]),
            placed("Direct", [50.0, 60.0])
        ])
    );
    assert_eq!(
        definition(&result, "Group")["items"],
        cadmpeg_core::json!([placed("Item", [1.0, 2.0])])
    );
    assert_eq!(
        definition(&result, "Clip")["items"],
        cadmpeg_core::json!([placed("Member", [5.0, 6.0])])
    );
    assert_eq!(
        json::to_value(&drawing(&result, "UnlinkedItem").native_options).expect("options"),
        cadmpeg_core::json!({
            "fcstd:X": {"kind": "length", "value": {"kind": "literal", "value": 3.0}},
            "fcstd:Y": {"kind": "length", "value": {"kind": "literal", "value": 4.0}}
        })
    );
    assert_eq!(result.ir().model.drawings.len(), 7);
    assert_eq!(drawing(&result, "Page").unstated, None);
    let (balloon, shown) = crate::test_support::presentation(result.ir(), "Balloon");
    assert_eq!(
        json::to_value(&shown.placement).expect("placement"),
        cadmpeg_core::json!({"kind": "drawing", "value": {"on": drawing(&result, "Page").id.as_str()}})
    );
    assert_eq!(
        json::to_value(&balloon.native_options).expect("options"),
        cadmpeg_core::json!({
            "fcstd:X": {"kind": "length", "value": {"kind": "literal", "value": 7.0}},
            "fcstd:Y": {"kind": "length", "value": {"kind": "literal", "value": 8.0}}
        })
    );
    assert_valid_document(result.ir());
}

#[test]
fn the_eye_of_a_perspective_is_before_the_scale() {
    let view = |scale: &str| {
        let count = if scale.is_empty() { 2 } else { 3 };
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="TechDraw::DrawViewPart" name="View" id="1"/></Objects>
<ObjectData Count="1"><Object name="View"><Properties Count="{count}">
  <Property name="Perspective" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Focus" type="App::PropertyDistance"><Float value="100"/></Property>{scale}
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("a perspective view");
        assert_valid_document(result.ir());
        let view = drawing(&result, "View");
        let kept = json::to_value((&view.native_options, &view.source_settings)).expect("kept");
        (definition(&result, "View")["perspective"].clone(), kept)
    };
    let (stated, kept) = view(
        r#"<Property name="Scale" type="App::PropertyFloatConstraint"><Float value="2"/></Property>"#,
    );
    assert_eq!(stated, cadmpeg_core::json!(50.0));
    assert_eq!(kept, cadmpeg_core::json!([{}, {}]));
    let (stated, kept) = view("");
    assert_eq!(stated, serde_json::Value::Null);
    assert!(kept[0].get("fcstd:Perspective").is_some(), "{kept}");
    assert!(kept[1].get("fcstd:Focus").is_some(), "{kept}");
}

#[test]
fn a_geometry_decode_charges_the_design_only_for_a_feature_that_a_view_shows() {
    let charged = |kind: &str| {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="{kind}" name="Shown"/><Object type="TechDraw::DrawViewArch" name="View"/></Objects>
<ObjectData Count="2"><Object name="Shown"><Properties Count="0"/></Object><Object name="View"><Properties Count="1">
 <Property name="Source" type="App::PropertyLink"><Link value="Shown"/></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("a view of one object");
        assert_eq!(
            definition(&result, "View")["shows"][0]["entity"]["native"]["value"]["value"],
            "Shown"
        );
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "decode/depth.not-delivered")
    };
    assert!(charged("Part::Feature"));
    for kind in ["App::FeaturePython", "Mesh::Feature", "Image::ImagePlane"] {
        assert!(!charged(kind), "{kind}");
    }
}

#[test]
fn a_view_shows_the_occurrence_of_an_object_in_a_group() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="App::DocumentObjectGroup" name="Group" id="1"/>
 <Object type="Part::Feature" name="Grouped" id="2"/>
 <Object type="Part::Feature" name="Single" id="3"/>
 <Object type="TechDraw::DrawViewPart" name="View" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Group"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Grouped"/></LinkList></Property>
 </Properties></Object>
 <Object name="Grouped"><Properties Count="0"/></Object>
 <Object name="Single"><Properties Count="0"/></Object>
 <Object name="View"><Properties Count="1">
  <Property name="Source" type="App::PropertyLinkList"><LinkList count="3"><Link value="Grouped"/><Link value="Single"/><Link value="Gone"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("a view of grouped objects");
    let occurrence = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("fcstd:native:object#Grouped")
        })
        .expect("an occurrence");
    assert_eq!(
        definition(&result, "View")["shows"],
        cadmpeg_core::json!([
            {"entity": {"kind": "occurrence", "occurrence": occurrence.id.as_str()}},
            {"entity": {"kind": "feature", "feature": "fcstd:design:feature#Single"}},
            {"entity": {
                "kind": "unresolved",
                "native": {"codec": "fcstd", "value": {"kind": "text", "value": "Gone"}}
            }}
        ])
    );
    assert_valid_document(result.ir());
}

#[test]
fn a_view_shows_an_object_of_a_placed_container_by_its_path() {
    let decoded = |placement: &str, source: &[&str]| {
        let links = source
            .iter()
            .map(|name| format!(r#"<Link value="{name}"/>"#))
            .collect::<Vec<_>>()
            .concat();
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="App::Part" name="Outer" id="1"/>
 <Object type="App::Part" name="Inner" id="2"/>
 <Object type="Part::Feature" name="Shape" id="3"/>
 <Object type="App::Link" name="Link" id="4"/>
 <Object type="TechDraw::DrawViewPart" name="View" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="Outer"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Inner"/></LinkList></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="{placement}" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Inner"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Shape"/><Link value="Link"/></LinkList></Property>
 </Properties></Object>
 <Object name="Shape"><Properties Count="0"/></Object>
 <Object name="Link"><Properties Count="1">
  <Property name="LinkedObject" type="App::PropertyXLink"><XLink name="Shape"/></Property>
 </Properties></Object>
 <Object name="View"><Properties Count="1">
  <Property name="Source" type="App::PropertyLinkList"><LinkList count="{}">{links}</LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#,
            source.len()
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("a view of objects in containers");
        assert_valid_document(result.ir());
        result
    };
    let occurrence = |result: &cadmpeg_ir::codec::DecodeResult, name: &str| {
        let native = format!("fcstd:native:object#{name}");
        let mut named = result.ir().model.occurrences.iter();
        let named = named.find(|row| {
            row.native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(native.as_str())
        });
        named.expect("an occurrence").id.as_str().to_owned()
    };
    let shown = |result: &cadmpeg_ir::codec::DecodeResult, name: &str, path: &[&str]| {
        let mut entry = cadmpeg_core::json!({
            "entity": {"kind": "occurrence", "occurrence": occurrence(result, name)}
        });
        if !path.is_empty() {
            let steps = path.iter().map(|step| {
                cadmpeg_core::json!({
                    "occurrence": {"kind": "occurrence", "value": occurrence(result, step)}
                })
            });
            entry["path"] = steps.collect();
        }
        entry
    };
    let unplaced = |result: &cadmpeg_ir::codec::DecodeResult| {
        has_loss(
            result,
            FreecadLossCode::DrawingFactUnstated,
            "does not state where it shows Link",
        )
    };

    let result = decoded("10", &["Shape"]);
    assert_eq!(
        definition(&result, "View")["shows"],
        cadmpeg_core::json!([shown(&result, "Shape", &["Outer", "Inner"])])
    );
    let result = decoded("10", &["Link"]);
    assert_eq!(
        definition(&result, "View")["shows"],
        cadmpeg_core::json!([shown(&result, "Link", &[])])
    );
    assert!(!unplaced(&result));
    let result = decoded("10", &["Shape", "Link"]);
    assert_eq!(
        definition(&result, "View")["shows"],
        cadmpeg_core::json!([
            shown(&result, "Shape", &["Outer", "Inner"]),
            {"entity": {
                "kind": "unresolved",
                "native": {"codec": "fcstd", "value": {"kind": "text", "value": "Link"}}
            }}
        ])
    );
    assert!(unplaced(&result));
    let result = decoded("0", &["Shape", "Link"]);
    assert_eq!(
        definition(&result, "View")["shows"],
        cadmpeg_core::json!([
            shown(&result, "Shape", &["Outer", "Inner"]),
            shown(&result, "Link", &["Outer", "Inner"])
        ])
    );
    assert!(!unplaced(&result));
}

#[test]
fn a_view_states_its_scale_where_that_scale_is_in_force() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="TechDraw::DrawPage" name="Page" id="1"/>
 <Object type="TechDraw::DrawProjGroup" name="Group" id="2"/>
 <Object type="TechDraw::DrawProjGroupItem" name="Item" id="3"/>
 <Object type="TechDraw::DrawViewPart" name="OnPage" id="4"/>
 <Object type="TechDraw::DrawViewPart" name="Own" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="Page"><Properties Count="2">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="4"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="3"><Link value="Group"/><Link value="OnPage"/><Link value="Own"/></LinkList></Property>
 </Properties></Object>
 <Object name="Group"><Properties Count="3">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="2"/></Property>
  <Property name="ScaleType" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Item"/></LinkList></Property>
 </Properties></Object>
 <Object name="Item"><Properties Count="3">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
  <Property name="Perspective" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Focus" type="App::PropertyDistance"><Float value="100"/></Property>
 </Properties></Object>
 <Object name="OnPage"><Properties Count="4">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
  <Property name="ScaleType" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Perspective" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Focus" type="App::PropertyDistance"><Float value="100"/></Property>
 </Properties></Object>
 <Object name="Own"><Properties Count="3">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="XDirection" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="-2"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("scaled views");
    assert_valid_document(result.ir());
    let stated = |name: &str| {
        let view = definition(&result, name);
        let record = drawing(&result, name);
        let keeps = record
            .source_settings
            .keys()
            .any(|key| key.to_string() == "fcstd:Scale");
        (view["scale"].clone(), view["perspective"].clone(), keeps)
    };
    let none = serde_json::Value::Null;
    let number = |value: f64| cadmpeg_core::json!(value);
    assert_eq!(stated("Group"), (number(2.0), none.clone(), false));
    assert_eq!(stated("Item"), (none.clone(), number(50.0), true));
    assert_eq!(stated("OnPage"), (none.clone(), number(25.0), true));
    assert_eq!(stated("Own"), (number(3.0), none.clone(), false));
    assert_eq!(definition(&result, "Own")["x_direction"], none);
    assert!(has_loss(
        &result,
        FreecadLossCode::DrawingViewAxisNotTransferred,
        "XDirection is parallel to Direction"
    ));
}

#[test]
fn local_links_name_the_records_their_members_hold() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="10">
 <Object type="TechDraw::DrawPage" name="Page" id="1"/>
 <Object type="TechDraw::DrawPage" name="Other" id="2"/>
 <Object type="TechDraw::DrawProjGroup" name="Group" id="3"/>
 <Object type="TechDraw::DrawProjGroupItem" name="Item" id="4"/>
 <Object type="TechDraw::DrawViewClip" name="Clip" id="5"/>
 <Object type="TechDraw::DrawViewPart" name="Front" id="6"/>
 <Object type="TechDraw::DrawViewSection" name="Section" id="7"/>
 <Object type="TechDraw::DrawViewDetail" name="Detail" id="8"/>
 <Object type="TechDraw::DrawViewDimension" name="Dimension" id="9"/>
 <Object type="App::Annotation" name="Label" id="10"/>
</Objects>
<ObjectData Count="10">
 <Object name="Page"><Properties Count="2">
  <Property name="Template" type="App::PropertyLink"><Link value="Front"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="4"><Link value="Group"/><Link value="Clip"/><Link value="Other"/><Link value="Dimension"/></LinkList></Property>
 </Properties></Object>
 <Object name="Other"><Properties Count="0"/></Object>
 <Object name="Group"><Properties Count="1">
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Item"/></LinkList></Property>
 </Properties></Object>
 <Object name="Item"><Properties Count="0"/></Object>
 <Object name="Clip"><Properties Count="1">
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="2"><Link value="Front"/><Link value="Section"/></LinkList></Property>
 </Properties></Object>
 <Object name="Front"><Properties Count="1">
  <Property name="Source" type="App::PropertyLink"><Link value="Label"/></Property>
 </Properties></Object>
 <Object name="Section"><Properties Count="1">
  <Property name="BaseView" type="App::PropertyLink"><Link value="Front"/></Property>
 </Properties></Object>
 <Object name="Detail"><Properties Count="1">
  <Property name="BaseView" type="App::PropertyLink"><Link value="Dimension"/></Property>
 </Properties></Object>
 <Object name="Dimension"><Properties Count="1">
  <Property name="References2D" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Front" sub="Vertex1"/><Link obj="Front" sub="Edge2"/></LinkSubList></Property>
 </Properties></Object>
 <Object name="Label"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("drawing links");
    let id = |name: &str| drawing(&result, name).id.clone();
    let items = |names: &[&str]| {
        names
            .iter()
            .map(|name| cadmpeg_core::json!({"drawing": id(name).as_str()}))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        definition(&result, "Page"),
        cadmpeg_core::json!({"kind": "sheet", "items": items(&["Group", "Clip"])})
    );
    assert!(has_loss(
        &result,
        FreecadLossCode::DrawingFactUnstated,
        "does not state Template Front, the listed Other"
    ));
    assert_eq!(
        definition(&result, "Group"),
        cadmpeg_core::json!({"kind": "projection_group", "items": items(&["Item"]), "shows": []})
    );
    assert_eq!(
        definition(&result, "Clip"),
        cadmpeg_core::json!({"kind": "clip", "items": items(&["Front", "Section"])})
    );
    assert_eq!(
        definition(&result, "Item")["derivation"],
        cadmpeg_core::json!({"kind": "projected"})
    );
    assert_eq!(
        definition(&result, "Front")["shows"],
        cadmpeg_core::json!([{"entity": {
            "kind": "unresolved",
            "native": {"codec": "fcstd", "value": {"kind": "text", "value": "Label"}}
        }}])
    );
    assert_eq!(
        definition(&result, "Section")["derivation"],
        cadmpeg_core::json!({"kind": "section", "of": id("Front").as_str()})
    );
    assert_eq!(
        definition(&result, "Detail")["derivation"],
        cadmpeg_core::json!({"kind": "detail"})
    );
    assert!(has_loss(
        &result,
        FreecadLossCode::DrawingFactUnstated,
        "does not state BaseView Dimension"
    ));

    let (dimension, _) = crate::test_support::dimension(result.ir(), "Dimension");
    let element = |name: &str| {
        cadmpeg_core::json!({"entity": {
            "kind": "view_element",
            "view": id("Front").as_str(),
            "element": {
                "kind": "native",
                "value": {"codec": "fcstd", "value": {"kind": "text", "value": name}}
            }
        }})
    };
    assert_eq!(
        json::to_value(&dimension.targets).expect("targets"),
        cadmpeg_core::json!([element("Vertex1"), element("Edge2")])
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn a_view_states_each_stored_property_once() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1">
 <Object type="TechDraw::DrawViewPart" name="View" id="1"/>
</Objects>
<ObjectData Count="1">
 <Object name="View"><Properties Count="13">
  <Property name="X" type="App::PropertyDistance"><Float value="25"/></Property>
  <Property name="Y" type="App::PropertyDistance"><Float value="40"/></Property>
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="2"/></Property>
  <Property name="ScaleType" type="App::PropertyEnumeration"><Integer value="1" CustomEnum="true"/><CustomEnumList count="2"><Enum value="Page"/><Enum value="Custom"/></CustomEnumList></Property>
  <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
  <Property name="XDirection" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>
  <Property name="Rotation" type="App::PropertyAngle"><Float value="15"/></Property>
  <Property name="Caption" type="App::PropertyString"><String value="VIEW"/></Property>
  <Property name="LockPosition" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Perspective" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Normal"/></CustomEnumList></Property>
  <Property name="FormatSpecOverTolerance" type="App::PropertyString"><String value="+0.1"/></Property>
  <Property name="FormatSpecUnderTolerance" type="App::PropertyString"><String value="-0.1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("typed drawing carriers");

    assert_eq!(
        definition(&result, "View"),
        cadmpeg_core::json!({
            "kind": "view",
            "shows": [],
            "scale": 2.0,
            "scale_from": "own",
            "direction": [0.0, 0.0, 1.0],
            "x_direction": [1.0, 0.0, 0.0],
            "edge_classes": {},
            "caption": "VIEW",
            "curves": []
        })
    );
    let view = drawing(&result, "View");
    assert_eq!(
        json::to_value(&view.native_options).expect("options"),
        cadmpeg_core::json!({
            "fcstd:FormatSpecOverTolerance": {"kind": "text", "value": {"kind": "literal", "value": "+0.1"}},
            "fcstd:FormatSpecUnderTolerance": {"kind": "text", "value": {"kind": "literal", "value": "-0.1"}},
            "fcstd:Perspective": {"kind": "bool", "value": {"kind": "literal", "value": true}},
            "fcstd:Rotation": {"kind": "angle", "value": {"kind": "literal", "value": 15.0_f64.to_radians()}},
            "fcstd:Type": {"kind": "integer", "value": {"kind": "literal", "value": 0}},
            "fcstd:X": {"kind": "length", "value": {"kind": "literal", "value": 25.0}},
            "fcstd:Y": {"kind": "length", "value": {"kind": "literal", "value": 40.0}}
        })
    );
    assert_eq!(
        json::to_value(&view.source_settings).expect("settings"),
        cadmpeg_core::json!({"fcstd:LockPosition": {"kind": "bool", "value": {"kind": "literal", "value": false}}})
    );
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn retains_unknown_techdraw_runtime_types_only_in_native_records() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="TechDraw::VendorView" name="Unknown" id="1"/>
 <Object type="TechDraw::DrawViewArch" name="Arch" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Unknown"><Properties Count="0"/></Object>
 <Object name="Arch"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let result = decode_document(document).expect("drawing registry");
    let drawings = native_arena::<crate::native::DrawingRecord>(result.ir(), "drawings");
    assert_eq!(drawings.len(), 1);
    assert!(drawings[0].object.ends_with("#Arch"));
    assert_eq!(result.ir().model.drawings.len(), 1);
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
}

#[test]
fn decodes_python_page_kind_with_views_and_template() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
<Object type="TechDraw::DrawPagePython" name="Page"/>
<Object type="TechDraw::DrawView" name="View"/>
<Object type="TechDraw::DrawTemplate" name="Template"/>
</Objects>
<ObjectData Count="3">
<Object name="Page"><Properties Count="2">
<Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="View"/></LinkList></Property>
<Property name="Template" type="App::PropertyLink"><Link value="Template"/></Property>
</Properties></Object>
<Object name="View"><Properties Count="0"/></Object>
<Object name="Template"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let result = decode_document(document).expect("decode Python page archive");
    let drawings = native_arena::<crate::native::DrawingRecord>(result.ir(), "drawings");
    let page = drawings
        .iter()
        .find(|record| record.object == "fcstd:native:object#Page")
        .expect("Python page");
    assert_eq!(
        page.kind,
        crate::native::TechDrawKind::Page {
            runtime: crate::native::TechDrawPageKind::Python,
            views: vec!["fcstd:native:object#View".to_owned()],
            template: Some("fcstd:native:object#Template".to_owned()),
        }
    );
}

#[test]
fn techdraw_sheet_units_title_block_and_dimension_fields() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="TechDraw::DrawSVGTemplate" name="Template"/><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects><ObjectData Count="2"><Object name="Template"><Properties Count="2"><Property name="PageResult" type="App::PropertyFileIncluded"><FileIncluded file="sheet.svg"/></Property><Property name="EditableTexts" type="App::PropertyMap"><Map count="2"><Item key="Author" value="Test"/><Item key="Title" value="Part"/></Map></Property></Properties></Object><Object name="Dimension"><Properties Count="6"><Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="Arbitrary" type="App::PropertyBool"><Bool value="true"/></Property><Property name="FormatSpec" type="App::PropertyString"><String value="CHECK"/></Property><Property name="OverTolerance" type="App::PropertyQuantityConstraint"><Float value="0.2"/></Property><Property name="UnderTolerance" type="App::PropertyQuantityConstraint"><Float value="-0.1"/></Property><Property name="ArbitraryTolerances" type="App::PropertyBool"><Bool value="false"/></Property></Properties></Object></ObjectData></Document>"#;
    for (width, height, expected) in [
        ("21cm", "297mm", Some((210.0, 297.0))),
        ("2in", "72pt", Some((50.8, 25.4))),
        ("6pc", "96px", Some((25.4, 25.4))),
        ("210", "297mm", None),
        ("12qu", "297mm", None),
        ("0mm", "297mm", None),
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"/>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("sheet.svg", svg.as_bytes()),
                ])),
                &DecodeOptions::default(),
            )
            .unwrap();
        let template = definition(&result, "Template");
        assert_eq!(
            template.get("size"),
            expected
                .map(|(width, height)| cadmpeg_core::json!({"width": width, "height": height}))
                .as_ref()
        );
        assert_eq!(
            template["fields"],
            cadmpeg_core::json!([
                {"name": "Author", "value": "Test"},
                {"name": "Title", "value": "Part"}
            ])
        );
        assert_eq!(
            has_loss(&result, FreecadLossCode::DrawingSheetNotTransferred, ""),
            expected.is_none()
        );
        let (_, dimension) = crate::test_support::dimension(result.ir(), "Dimension");
        assert_eq!(
            json::to_value(dimension).expect("dimension"),
            cadmpeg_core::json!({
                "dimension": {"kind": "linear"},
                "tolerance": {"kind": "deviations", "value": {"lower": -0.1, "upper": 0.2}},
                "modifiers": []
            })
        );
        let (_, shown) = crate::test_support::presentation(result.ir(), "Dimension");
        assert_eq!(shown.text.as_deref(), Some("CHECK"));
    }
}

#[test]
fn techdraw_persisted_curves_and_native_losses() {
    let edge = r##"<CosmeticEdge type="TechDraw::CosmeticEdge"><Style value="1"/><Weight value="0.25"/><Color value="#000000"/><Visible value="0"/><GeometryType value="7"/><GeomType value="7"/><ExtractType value="0"/><EdgeClass value="5"/><HLRVisible value="0"/><Reversed value="0"/><Ref3D value="-1"/><Cosmetic value="1"/><Source value="1"/><SourceIndex value="-1"/><CosmeticTag value="test"/><Points PointsCount="2"><Point X="1" Y="2" Z="0"/><Point X="3" Y="4" Z="0"/></Points></CosmeticEdge>"##;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawViewPart" name="View"/></Objects><ObjectData Count="1"><Object name="View"><Properties Count="1"><Property name="CosmeticEdges" type="TechDraw::PropertyCosmeticEdgeList"><CosmeticEdgeList count="1">{edge}</CosmeticEdgeList></Property></Properties></Object></ObjectData></Document>"#
    );
    let result = decode_document(&document).unwrap();
    let curves = drawing(&result, "View").curves();
    assert_eq!(curves.len(), 1);
    assert_eq!(
        curves[0].source,
        Some(cadmpeg_ir::drawings::CurveSource::Cosmetic)
    );
    assert_eq!(
        curves[0].visibility,
        Some(cadmpeg_ir::drawings::CurveVisibility::Hidden)
    );
    assert_eq!(curves[0].displayed, Some(false));
    assert_eq!(
        curves[0].geometry,
        cadmpeg_ir::drawings::DrawingCurveGeometry::Line {
            start: cadmpeg_ir::scalar::FiniteVector::new([1.0, -2.0]).unwrap(),
            end: cadmpeg_ir::scalar::FiniteVector::new([3.0, -4.0]).unwrap(),
        }
    );
    let unsupported = document.replace("Z=\"0\"", "Z=\"1\"");
    let result = decode_document(&unsupported).unwrap();
    assert!(drawing(&result, "View").curves().is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "drawing.cosmetic-edge-not-transferred"));
}

#[test]
fn techdraw_unknown_dimension_and_saved_shape_stay_native() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects><ObjectData Count="1"><Object name="Dimension"><Properties Count="2"><Property name="Type" type="App::PropertyEnumeration"><Integer value="99"/></Property><Property name="SavedGeometry" type="Part::PropertyTopoShapeList"><ShapeList count="1"><TopoShape file="saved.brp"/></ShapeList></Property></Properties></Object></ObjectData></Document>"#;
    let empty = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    let result =
        decode_entries(&[("Document.xml", document.as_bytes()), ("saved.brp", empty)]).unwrap();
    let (_, dimension) = crate::test_support::dimension(result.ir(), "Dimension");
    assert_eq!(
        json::to_value(dimension).expect("dimension"),
        cadmpeg_core::json!({
            "dimension": {"kind": "native", "codec": "fcstd", "value": {"kind": "integers", "value": [99]}},
            "modifiers": []
        })
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "drawing.dimension-geometry-not-transferred"));
}

#[test]
fn techdraw_dimension_custom_categories() {
    use cadmpeg_ir::pmi::PmiDimensionKind as Kind;
    for (label, expected) in [
        ("DistanceX", Kind::Linear),
        ("DistanceY", Kind::Linear),
        ("Radius", Kind::Radius),
        ("Diameter", Kind::Diameter),
        ("Angle", Kind::Angular),
        ("Angle3Pt", Kind::Angular),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects><ObjectData Count="1"><Object name="Dimension"><Properties Count="1"><Property name="Type" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="{label}"/></CustomEnumList></Property></Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let (_, dimension) = crate::test_support::dimension(result.ir(), "Dimension");
        assert_eq!(dimension.dimension, expected, "{label}");
    }
}

#[test]
fn techdraw_circle_center_line_and_format_loss() {
    let circle = r##"<CosmeticEdge type="TechDraw::CosmeticEdge"><Style value="1"/><Weight value="0.25"/><Color value="#000000"/><Visible value="1"/><GeometryType value="1"/><GeomType value="1"/><ExtractType value="0"/><EdgeClass value="5"/><HLRVisible value="1"/><Reversed value="0"/><Ref3D value="-1"/><Cosmetic value="1"/><Source value="1"/><SourceIndex value="-1"/><CosmeticTag value="test"/><Center X="2" Y="3" Z="0"/><Radius value="4"/></CosmeticEdge>"##;
    let line = r##"<CenterLine type="TechDraw::CenterLine"><Start X="0" Y="1" Z="0"/><End X="0" Y="6" Z="0"/><Mode value="0"/><HShift value="0"/><VShift value="0"/><Rotate value="0"/><Extend value="0"/><Type value="1"/><Flip value="0"/><Faces FaceCount="0"/><Edges EdgeCount="0"/><CLPoints CLPointCount="0"/><Style value="1"/><Weight value="0.25"/><Color value="#000000"/><Visible value="1"/><GeometryType value="7"/><GeomType value="7"/><ExtractType value="0"/><EdgeClass value="5"/><HLRVisible value="1"/><Reversed value="0"/><Ref3D value="-1"/><Cosmetic value="1"/><Source value="2"/><SourceIndex value="-1"/><CosmeticTag value="test"/><Points PointsCount="2"><Point X="0" Y="-1" Z="0"/><Point X="0" Y="-6" Z="0"/></Points></CenterLine>"##;
    let document = format!(
        r##"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawViewPart" name="View"/></Objects><ObjectData Count="1"><Object name="View"><Properties Count="3"><Property name="CosmeticEdges" type="TechDraw::PropertyCosmeticEdgeList"><CosmeticEdgeList count="1">{circle}</CosmeticEdgeList></Property><Property name="CenterLines" type="TechDraw::PropertyCenterLineList"><CenterLineList count="1">{line}</CenterLineList></Property><Property name="GeomFormats" type="TechDraw::PropertyGeomFormatList"><GeomFormatList count="1"><GeomFormat type="TechDraw::GeomFormat"><GeomIndex value="1"/><Style value="1"/><Weight value="0.25"/><Color value="#000000"/><Visible value="1"/></GeomFormat></GeomFormatList></Property></Properties></Object></ObjectData></Document>"##
    );
    let result = decode_document(&document).unwrap();
    let curves = drawing(&result, "View").curves();
    assert_eq!(curves.len(), 2);
    assert!(
        matches!(curves[0].geometry, cadmpeg_ir::drawings::DrawingCurveGeometry::Circle { radius, .. } if radius.get() == 4.0)
    );
    assert_eq!(
        curves[1].source,
        Some(cadmpeg_ir::drawings::CurveSource::CenterLine)
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "drawing.geometry-format-not-transferred"));
    let extended = document.replace("Extend value=\"0\"", "Extend value=\"1\"");
    let result = decode_document(&extended).unwrap();
    assert_eq!(drawing(&result, "View").curves().len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "drawing.center-line-not-transferred"));
}

#[test]
fn group_and_page_scales_extend_a_center_line() {
    let line = r##"<CenterLine type="TechDraw::CenterLine"><Start X="0" Y="1" Z="0"/><End X="0" Y="6" Z="0"/><Mode value="0"/><HShift value="0"/><VShift value="0"/><Rotate value="0"/><Extend value="5"/><Type value="1"/><Flip value="0"/><Faces FaceCount="0"/><Edges EdgeCount="0"/><CLPoints CLPointCount="0"/><Style value="1"/><Weight value="0.25"/><Color value="#000000"/><Visible value="1"/><GeometryType value="7"/><GeomType value="7"/><ExtractType value="0"/><EdgeClass value="5"/><HLRVisible value="1"/><Reversed value="0"/><Ref3D value="-1"/><Cosmetic value="1"/><Source value="2"/><SourceIndex value="-1"/><CosmeticTag value="test"/><Points PointsCount="2"><Point X="0" Y="-1" Z="0"/><Point X="0" Y="-6" Z="0"/></Points></CenterLine>"##;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="TechDraw::DrawPage" name="Page" id="1"/>
 <Object type="TechDraw::DrawProjGroup" name="Group" id="2"/>
 <Object type="TechDraw::DrawProjGroupItem" name="Item" id="3"/>
 <Object type="TechDraw::DrawViewPart" name="OnPage" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Page"><Properties Count="2">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="4"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="2"><Link value="Group"/><Link value="OnPage"/></LinkList></Property>
 </Properties></Object>
 <Object name="Group"><Properties Count="3">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="0.5"/></Property>
  <Property name="ScaleType" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Item"/></LinkList></Property>
 </Properties></Object>
 <Object name="Item"><Properties Count="2">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
  <Property name="CenterLines" type="TechDraw::PropertyCenterLineList"><CenterLineList count="1">{line}</CenterLineList></Property>
 </Properties></Object>
 <Object name="OnPage"><Properties Count="3">
  <Property name="Scale" type="App::PropertyFloatConstraint"><Float value="3"/></Property>
  <Property name="ScaleType" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="CenterLines" type="TechDraw::PropertyCenterLineList"><CenterLineList count="1">{line}</CenterLineList></Property>
 </Properties></Object>
</ObjectData></Document>"#
    );
    let result = decode_document(&document).unwrap();
    assert!(definition(&result, "Item")["scale"].is_null());
    assert!(definition(&result, "OnPage")["scale"].is_null());
    assert_eq!(
        definition(&result, "Group")["scale"],
        cadmpeg_core::json!(0.5)
    );
    assert_eq!(
        definition(&result, "Page")["scale"],
        cadmpeg_core::json!(4.0)
    );
    let ends = |name: &str| {
        let curves = drawing(&result, name).curves();
        assert_eq!(
            curves.len(),
            1,
            "{name}: Extend 5 uses the scale in force, not the stored Scale 3"
        );
        let cadmpeg_ir::drawings::DrawingCurveGeometry::Line { start, end } = &curves[0].geometry
        else {
            panic!("{name} center line");
        };
        (start.get(), end.get())
    };
    assert_eq!(ends("Item"), ([0.0, -9.0], [0.0, 16.0]));
    assert_eq!(ends("OnPage"), ([0.0, -0.25], [0.0, 7.25]));
}

#[test]
fn techdraw_nonempty_saved_geometry_has_loss_without_inferred_value() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects><ObjectData Count="1"><Object name="Dimension"><Properties Count="1"><Property name="SavedGeometry" type="Part::PropertyTopoShapeList"><ShapeList count="1"><TopoShape file="saved.brp"/></ShapeList></Property></Properties></Object></ObjectData></Document>"#;
    let vertex = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 2 3 4 0 0 1001000 *\n+1 0 *";
    let result =
        decode_entries(&[("Document.xml", document.as_bytes()), ("saved.brp", vertex)]).unwrap();
    let (_, dimension) = crate::test_support::dimension(result.ir(), "Dimension");
    assert_eq!(dimension.nominal, None);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "drawing.dimension-geometry-not-transferred"));
}

#[test]
fn a_tolerance_the_source_shows_as_texts_is_options() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawViewDimension" name="Dimension"/></Objects><ObjectData Count="1"><Object name="Dimension"><Properties Count="5"><Property name="ArbitraryTolerances" type="App::PropertyBool"><Bool value="true"/></Property><Property name="OverTolerance" type="App::PropertyQuantityConstraint"><Float value="0.2"/></Property><Property name="FormatSpecOverTolerance" type="App::PropertyString"><String value="LIMIT"/></Property><Property name="X" type="App::PropertyDistance"><Float value="7"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="8"/></Property></Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(result.ir().model.drawings.is_empty());
    let (annotation, dimension) = crate::test_support::dimension(result.ir(), "Dimension");
    assert_eq!(dimension.tolerance, None);
    let literal = |kind: &str, value: serde_json::Value| cadmpeg_core::json!({"kind": kind, "value": {"kind": "literal", "value": value}});
    assert_eq!(
        json::to_value(&annotation.native_options).expect("options"),
        cadmpeg_core::json!({
            "fcstd:ArbitraryTolerances": literal("bool", true.into()),
            "fcstd:FormatSpecOverTolerance": literal("text", "LIMIT".into()),
            "fcstd:lower_deviation": literal("length", 0.0.into()),
            "fcstd:upper_deviation": literal("length", 0.2.into())
        })
    );
    let (shown, _) = crate::test_support::presentation(result.ir(), "Dimension");
    assert_eq!(
        json::to_value(&shown.native_options).expect("options"),
        cadmpeg_core::json!({
            "fcstd:X": literal("length", 7.0.into()),
            "fcstd:Y": literal("length", 8.0.into())
        })
    );
}

#[test]
fn techdraw_cosmetic_vertex_and_blank_title_field_have_losses() {
    let vertex = r##"<CosmeticVertex type="TechDraw::CosmeticVertex"><Point X="2" Y="3" Z="0"/><Extract value="0"/><HLRVisible value="1"/><Ref3D value="-1"/><IsCenter value="0"/><Cosmetic value="1"/><CosmeticLink value="-1"/><CosmeticTag value="12345678-1234-1234-1234-123456789abc"/><PermaPoint X="2" Y="3" Z="0"/><LinkGeom value="0"/><Color value="#000000"/><Size value="1"/><Style value="1"/><Visible value="1"/><Tag value="12345678-1234-1234-1234-123456789abc"/></CosmeticVertex>"##;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="TechDraw::DrawViewPart" name="View"/><Object type="TechDraw::DrawSVGTemplate" name="Template"/></Objects><ObjectData Count="2"><Object name="View"><Properties Count="1"><Property name="CosmeticVertexes" type="TechDraw::PropertyCosmeticVertexList"><CosmeticVertexList count="1">{vertex}</CosmeticVertexList></Property></Properties></Object><Object name="Template"><Properties Count="2"><Property name="PageResult" type="App::PropertyFileIncluded"><FileIncluded file="sheet.svg"/></Property><Property name="EditableTexts" type="App::PropertyMap"><Map count="1"><Item key=" " value="TEST"/></Map></Property></Properties></Object></ObjectData></Document>"#
    );
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("sheet.svg", br#"<svg width="20mm" height="30mm"/>"#),
    ])
    .unwrap();
    for code in [
        "drawing.cosmetic-vertex-not-transferred",
        "drawing.title-block-not-transferred",
    ] {
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == code));
    }
}

#[test]
fn a_title_block_distinguishes_missing_empty_and_later_valid_values() {
    for (items, count, expected, losses) in [
        (r#"<Item key="Title"/>"#, 1, vec![], 1),
        (r#"<Item key="Title" value=""/>"#, 1, vec![("Title", "")], 0),
        (
            r#"<Item key="Title"/><Item key="Title" value="Part"/>"#,
            2,
            vec![("Title", "Part")],
            1,
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawSVGTemplate" name="Template"/></Objects><ObjectData Count="1"><Object name="Template"><Properties Count="2"><Property name="PageResult" type="App::PropertyFileIncluded"><FileIncluded file="sheet.svg"/></Property><Property name="EditableTexts" type="App::PropertyMap"><Map count="{count}">{items}</Map></Property></Properties></Object></ObjectData></Document>"#
        );
        let result = decode_entries(&[
            ("Document.xml", document.as_bytes()),
            ("sheet.svg", br#"<svg width="20mm" height="30mm"/>"#),
        ])
        .expect("title-block values");
        let cadmpeg_ir::drawings::DrawingDefinition::Template(template) =
            &drawing(&result, "Template").definition
        else {
            panic!("template definition");
        };
        let fields: Vec<_> = template
            .fields
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str()))
            .collect();
        assert_eq!(fields, expected, "{items}");
        let code = FreecadLossCode::DrawingTitleBlockNotTransferred
            .note(String::new())
            .code;
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == code)
                .count(),
            losses,
            "{items}"
        );
        assert_valid_document(result.ir());
    }
}

#[test]
fn a_title_block_keeps_the_first_text_of_a_repeated_name_and_names_the_repeat() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawSVGTemplate" name="Template"/></Objects><ObjectData Count="1"><Object name="Template"><Properties Count="2"><Property name="PageResult" type="App::PropertyFileIncluded"><FileIncluded file="sheet.svg"/></Property><Property name="EditableTexts" type="App::PropertyMap"><Map count="3"><Item key="Title" value="First"/><Item key="Title" value="Second"/><Item key="Author" value=""/></Map></Property></Properties></Object></ObjectData></Document>"#;
    let result = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("sheet.svg", br#"<svg width="20mm" height="30mm"/>"#),
    ])
    .expect("a template with a repeated text name");
    assert_eq!(
        definition(&result, "Template")["fields"],
        cadmpeg_core::json!([
            {"name": "Title", "value": "First"},
            {"name": "Author", "value": ""}
        ])
    );
    assert!(has_loss(
        &result,
        FreecadLossCode::DrawingTitleBlockNotTransferred,
        "\"Title\""
    ));
    assert_valid_document(result.ir());
}

fn template_page(property_type: &str) -> String {
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="TechDraw::DrawSVGTemplate" name="Template"/></Objects><ObjectData Count="1"><Object name="Template"><Properties Count="1"><Property name="PageResult" type="{property_type}"><FileIncluded file="sheet.svg"/></Property></Properties></Object></ObjectData></Document>"#
    )
}

fn template_of(result: &cadmpeg_ir::codec::DecodeResult) -> &cadmpeg_ir::drawings::Template {
    match &drawing(result, "Template").definition {
        cadmpeg_ir::drawings::DrawingDefinition::Template(template) => template,
        other => panic!("template, got {other:?}"),
    }
}

#[test]
fn an_inch_template_svg_transfers_its_sheet_and_its_geometry() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="11in" height="8.5in" viewBox="0 0 279.4 215.9"><rect x="10" y="20" width="30" height="40"/></svg>"#;
    let result = decode_entries(&[
        (
            "Document.xml",
            template_page("App::PropertyFileIncluded").as_bytes(),
        ),
        ("sheet.svg", svg),
    ])
    .expect("letter template");
    let template = template_of(&result);
    let size = template.size.as_ref().expect("sheet size");
    assert_eq!(
        (size.width.get(), size.height.get()),
        (11.0 * 25.4, 8.5 * 25.4)
    );
    let geometry = template.geometry.as_ref().expect("template geometry");
    let height = size.height.get();
    assert_eq!(geometry.curves.len(), 4);
    assert!(matches!(
        &geometry.curves[0],
        cadmpeg_ir::drawings::DrawingCurveGeometry::Line { start, end }
            if start.get() == [10.0, height - 20.0] && end.get() == [40.0, height - 20.0]
    ));
}

#[test]
fn a_page_result_of_another_type_does_not_open_the_template() {
    // PropertyString is given up before its file attribute becomes a side entry.
    // PropertyMap stays persisted, so the old reader opened that entry and set a size.
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="11in" height="8.5in" viewBox="0 0 279.4 215.9"><rect x="10" y="20" width="30" height="40"/></svg>"#;
    let result = decode_entries(&[
        ("Document.xml", template_page("App::PropertyMap").as_bytes()),
        ("sheet.svg", svg),
    ])
    .expect("wrong carrier type");
    let template = template_of(&result);
    assert!(template.size.is_none());
    assert!(template.geometry.is_none());
}

#[test]
fn an_svg_without_the_svg_namespace_has_no_sheet_size() {
    let result = decode_entries(&[
        (
            "Document.xml",
            template_page("App::PropertyFileIncluded").as_bytes(),
        ),
        (
            "sheet.svg",
            br#"<svg width="20mm" height="30mm" viewBox="0 0 20 30"><rect width="20" height="30"/></svg>"#,
        ),
    ])
    .expect("svg without a namespace");
    let template = template_of(&result);
    assert!(template.size.is_none());
    assert!(template.geometry.is_none());
    assert!(has_loss(
        &result,
        FreecadLossCode::DrawingSheetNotTransferred,
        ""
    ));
}

#[test]
fn an_unreadable_file_included_template_svg_charges_sheet_not_transferred() {
    let result = decode_entries(&[
        (
            "Document.xml",
            template_page("App::PropertyFileIncluded").as_bytes(),
        ),
        ("sheet.svg", b"<svg"),
    ])
    .expect("malformed template svg");
    let template = template_of(&result);
    assert!(template.size.is_none());
    assert!(template.geometry.is_none());
    assert!(has_loss(
        &result,
        FreecadLossCode::DrawingSheetNotTransferred,
        ""
    ));
    assert!(has_loss(
        &result,
        FreecadLossCode::TemplateNotTransferred,
        ""
    ));
}

#[test]
fn custom_enum_measure_type_retains_parameter_xml() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="TechDraw::DrawPage" name="Page" id="1"/>
 <Object type="TechDraw::DrawViewDimension" name="Dim" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Page"><Properties Count="1">
  <Property name="Views" type="App::PropertyLinkList"><LinkList count="1"><Link value="Dim"/></LinkList></Property>
 </Properties></Object>
 <Object name="Dim"><Properties Count="1">
  <Property name="MeasureType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="True"/></CustomEnumList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_document(document).expect("custom enum drawing parameter");
    let drawings = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("native")
        .arena_as::<crate::native::DrawingRecord>("drawings")
        .expect("drawings");
    let dim = drawings
        .iter()
        .find(|drawing| drawing.object.ends_with("#Dim"))
        .expect("dim");
    assert_eq!(
        dim.parameters.get("MeasureType").map(String::as_str),
        Some(r#"<Integer value="0" CustomEnum="true"/>"#)
    );
}
