// SPDX-License-Identifier: Apache-2.0
//! `<DefaultView>` and root document sections, through the public decode.

use std::io::Cursor;

use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::views::ViewProjection;

use crate::loss::ThreeDxmlLossCode;
use crate::ThreeDxmlCodec;

/// A root with one sub-assembly, which holds one part 10 mm along x.
fn model(sections: &str) -> DecodeResult {
    let document = format!(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<Header><SchemaVersion>4.3</SchemaVersion></Header>
<ProductStructure root="1">
<Reference3D xsi:type="Reference3DType" id="1" name="Top"/>
<Instance3D xsi:type="Instance3DType" id="2" name="Sub.1">
<IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>3</IsInstanceOf>
<RelativeMatrix>1 0 0 0 1 0 0 0 1 0 0 0</RelativeMatrix>
</Instance3D>
<Reference3D xsi:type="Reference3DType" id="3" name="Sub"/>
<Instance3D xsi:type="Instance3DType" id="4" name="Part.1">
<IsAggregatedBy>3</IsAggregatedBy><IsInstanceOf>5</IsInstanceOf>
<RelativeMatrix>1 0 0 0 1 0 0 0 1 10 0 0</RelativeMatrix>
</Instance3D>
<Reference3D xsi:type="Reference3DType" id="5" name="Part"/>
</ProductStructure>
{sections}
</Model_3dxml>"#
    );
    ThreeDxmlCodec
        .decode(
            &mut Cursor::new(document.into_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode")
}

const VIEWPOINT: &str = r#"<Viewpoint xsi:type="ParallelViewpointType" targetDistance="50" visualizedHeight="30" nearPlaneDistance="10" farPlaneDistance="90">
<Position>0 -50 5</Position><Sight>0 1 0</Sight><Right>1 0 0</Right><Up>0 0 1</Up>
</Viewpoint>"#;

/// How many loss notes carry `code`.
fn losses(result: &DecodeResult, code: ThreeDxmlLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| code.matches(loss))
        .count()
}

#[test]
fn a_parallel_viewpoint_is_the_home_view() {
    let result = model(&format!("<DefaultView>{VIEWPOINT}</DefaultView>"));
    let views = &result.ir().model.saved_views;
    assert_eq!(views.len(), 1);
    assert!(views[0].home);
    assert!(views[0].definition.is_none());
    let camera = views[0].camera.as_ref().expect("camera");
    let (eye, target) = (camera.eye.get(), camera.target.get());
    assert_eq!((eye.x, eye.y, eye.z), (0.0, -50.0, 5.0));
    assert_eq!((target.x, target.y, target.z), (0.0, 0.0, 5.0));
    let up = Vector3::from(camera.up);
    assert_eq!((up.x, up.y, up.z), (0.0, 0.0, 1.0));
    assert!(matches!(
        camera.projection,
        ViewProjection::Orthographic { height } if height.get() == 60.0
    ));
    // The two clipping distances have no place in a view.
    assert_eq!(losses(&result, ThreeDxmlLossCode::ViewNotTransferred), 1);
}

#[test]
fn a_perspective_viewpoint_states_half_its_field_of_view() {
    let result = model(
        r#"<DefaultView>
<Viewpoint xsi:type="PerspectiveViewpointType" fieldOfView="15" targetDistance="50">
<Position>0 -50 0</Position><Sight>0 1 0</Sight><Up>0 0 1</Up></Viewpoint>
</DefaultView>"#,
    );
    let camera = result.ir().model.saved_views[0]
        .camera
        .as_ref()
        .expect("camera");
    assert!(matches!(
        camera.projection,
        ViewProjection::Perspective { field_of_view }
            if (field_of_view.get() - 30.0_f64.to_radians()).abs() < 1e-12
    ));
}

#[test]
fn a_viewpoint_of_an_unknown_type_or_without_a_height_is_named() {
    let result = model(
        r#"<DefaultView>
<Viewpoint xsi:type="OtherViewpointType" targetDistance="50">
<Position>0 -50 0</Position><Sight>0 1 0</Sight><Up>0 0 1</Up></Viewpoint>
<Viewpoint xsi:type="ParallelViewpointType" targetDistance="50">
<Position>0 -50 0</Position><Sight>0 1 0</Sight><Up>0 0 1</Up></Viewpoint>
</DefaultView>"#,
    );
    assert!(result.ir().model.saved_views.is_empty());
    assert_eq!(losses(&result, ThreeDxmlLossCode::ViewNotTransferred), 2);
}

#[test]
fn a_position_that_repeats_the_product_structure_changes_nothing() {
    let result = model(
        r"<DefaultView><DefaultViewProperty>
<OccurenceId><id>urn:3DXML:Top.3dxml#2</id><id>urn:3DXML:Top.3dxml#4</id></OccurenceId>
<RelativePosition>1 0 0 0 1 0 0 0 1 10 0 0</RelativePosition>
</DefaultViewProperty></DefaultView>",
    );
    assert!(result
        .ir()
        .model
        .occurrences
        .iter()
        .all(|occurrence| occurrence.overrides.is_empty()));
}

#[test]
fn properties_of_a_nested_instance_hold_for_its_path_only() {
    let result = model(
        r#"<DefaultView><DefaultViewProperty>
<OccurenceId><id>urn:3DXML:Top.3dxml#2</id><id>urn:3DXML:Top.3dxml#4</id></OccurenceId>
<RelativePosition>1 0 0 0 1 0 0 0 1 25 0 0</RelativePosition>
<GraphicProperties xsi:type="GraphicPropertiesType">
<GeneralAttributes visible="false"/>
<SurfaceAttributes xsi:type="SurfaceAttributesType">
<Color xsi:type="RGBAColorType" red="1" green="0" blue="0" alpha="1"/>
</SurfaceAttributes></GraphicProperties>
</DefaultViewProperty></DefaultView>"#,
    );
    let model = &result.ir().model;
    let sub = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Sub.1"))
        .expect("sub");
    let part = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Part.1"))
        .expect("part");
    assert_eq!(part.visible, None);
    assert_eq!(sub.overrides.len(), 1);
    assert_eq!(sub.overrides[0].visible, Some(false));
    let moved = sub.overrides[0].transform.expect("position").rows();
    assert_eq!(moved[0][3], 25.0);

    assert_eq!(model.appearance_bindings.len(), 1);
    let binding = &model.appearance_bindings[0];
    assert_eq!(
        binding.target.entity,
        AppearanceTarget::Occurrence(part.id.clone())
    );
    assert_eq!(
        binding.target.path,
        Some([sub.id.clone()].into_iter().collect())
    );
    assert_eq!(binding.precedence, Some(AppearancePrecedence::Outer));
}

#[test]
fn a_root_instance_takes_its_visibility_and_keeps_its_structure_placement() {
    let result = model(
        r#"<DefaultView><DefaultViewProperty>
<OccurenceId><id>urn:3DXML:Top.3dxml#2</id></OccurenceId>
<RelativePosition>1 0 0 0 1 0 0 0 1 0 0 7</RelativePosition>
<GraphicProperties><GeneralAttributes visible="false" selectable="true"/></GraphicProperties>
</DefaultViewProperty></DefaultView>"#,
    );
    let sub = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Sub.1"))
        .expect("sub");
    assert_eq!(sub.visible, Some(false));
    assert_eq!(sub.transform.expect("placement").rows()[2][3], 0.0);
    // The differing placement.
    assert_eq!(
        losses(&result, ThreeDxmlLossCode::ViewPropertyNotTransferred),
        1
    );
}

#[test]
fn a_root_turned_from_y_to_z_states_that_y_is_up() {
    // The scene's view along +y, with z up, of a root whose y axis is up.
    let result = model(&format!(
        r"<DefaultView>{VIEWPOINT}<DefaultViewProperty>
<OccurenceId><id>urn:3DXML:Top.3dxml#1</id></OccurenceId>
<RelativePosition>1 0 0 -0 0 1 0 -1 0 0 0 0</RelativePosition>
</DefaultViewProperty></DefaultView>"
    ));
    assert_eq!(result.ir().up_axis, Some(UpAxis::Y));
    let camera = result.ir().model.saved_views[0]
        .camera
        .as_ref()
        .expect("camera");
    // The viewed point stays; the directions turn back by the root's rotation.
    let (eye, target) = (camera.eye.get(), camera.target.get());
    assert_eq!((target.x, target.y, target.z), (0.0, 0.0, 5.0));
    assert_eq!((eye.x, eye.y, eye.z), (0.0, 0.0, 55.0));
    let up = Vector3::from(camera.up);
    assert_eq!((up.x, up.y, up.z), (0.0, 1.0, 0.0));
    assert_eq!(losses(&result, ThreeDxmlLossCode::ViewFrameAssumed), 1);
}

#[test]
fn the_marker_for_no_colour_binds_nothing() {
    let result = model(
        r#"<DefaultView><DefaultViewProperty>
<OccurenceId><id>urn:3DXML:Top.3dxml#2</id></OccurenceId>
<GraphicProperties><SurfaceAttributes><Color red="-1" green="-1" blue="-1" alpha="1"/></SurfaceAttributes></GraphicProperties>
</DefaultViewProperty></DefaultView>"#,
    );
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert_eq!(
        losses(&result, ThreeDxmlLossCode::ViewPropertyNotTransferred),
        0
    );
}

#[test]
fn each_kind_of_unread_content_is_named_once() {
    let result = model(
        r#"<DefaultView>
<DefaultViewProperty><OccurenceId><id>urn:3DXML:Top.3dxml#99</id></OccurenceId></DefaultViewProperty>
<DefaultViewProperty><OccurenceId><id>urn:3DXML:Top.3dxml#2</id></OccurenceId>
<GraphicProperties><LineAttributes thickness="2"/></GraphicProperties></DefaultViewProperty>
<Section/><Section/>
</DefaultView>"#,
    );
    // The unknown path, the line attributes, and the unknown element.
    assert_eq!(
        losses(&result, ThreeDxmlLossCode::ViewPropertyNotTransferred),
        3
    );
}

#[test]
fn a_root_section_that_is_not_read_is_named() {
    let result = model("<Annotations><Set/><Set/><Set/></Annotations>");
    assert_eq!(
        losses(&result, ThreeDxmlLossCode::DocumentSectionNotTransferred),
        1
    );
}

#[test]
fn a_preview_picture_of_the_package_is_kept_as_an_asset() {
    let picture = b"\x89PNG\r\n\x1a\nrest";
    let manifest = b"<Manifest><Root>A.3dxml</Root></Manifest>";
    let root = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#;
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", manifest),
        RawEntry::stored("A.3dxml", root),
        RawEntry::stored("Preview2D.png", picture),
    ]);
    let result = ThreeDxmlCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    let assets = &result.ir().model.assets;
    assert_eq!(assets.len(), 1);
    assert_eq!(
        assets[0]
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/png")
    );
}

#[test]
fn preview_count_cap_bounds_embedded_assets() {
    let picture = b"\x89PNG\r\n\x1a\nrest";
    let manifest = b"<Manifest><Root>A.3dxml</Root></Manifest>";
    let root = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#;
    let names: Vec<String> = (0..80).map(|i| format!("Preview_{i}.png")).collect();
    let mut entries = vec![
        RawEntry::stored("Manifest.xml", manifest),
        RawEntry::stored("A.3dxml", root),
    ];
    for name in &names {
        entries.push(RawEntry::stored(name, picture));
    }
    let result = ThreeDxmlCodec
        .decode(
            &mut Cursor::new(archive(&entries)),
            &DecodeOptions::default(),
        )
        .expect("decode");
    assert_eq!(result.ir().model.assets.len(), 64);
    assert_eq!(losses(&result, ThreeDxmlLossCode::PreviewNotTransferred), 1);
}

#[test]
fn bad_and_oversized_previews_do_not_abort_decode() {
    use cadmpeg_test_support::zip_fixture::{deflate_stored_block, DEFLATE};
    let good = b"\x89PNG\r\n\x1a\ngood";
    let big = vec![b'x'; 2048];
    let manifest = b"<Manifest><Root>A.3dxml</Root></Manifest>";
    let root = br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#;
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", manifest),
        RawEntry::stored("A.3dxml", root),
        RawEntry::compressed("PreviewBig.png", DEFLATE, &deflate_stored_block(&big), &big),
        RawEntry::stored("PreviewBad.png", b"not-an-image"),
        RawEntry::stored("PreviewGood.png", good),
    ]);
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    policy.limits.max_decompressed_bytes_per_expand = 512;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let result = ThreeDxmlCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("bad or oversized preview must not abort decode");
    assert_eq!(result.ir().model.assets.len(), 1);
    assert_eq!(
        result.ir().model.assets[0]
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("PreviewGood.png")
    );
    assert_eq!(losses(&result, ThreeDxmlLossCode::PreviewNotTransferred), 2);
}

#[test]
fn no_colour_marker_with_transparency_is_reported() {
    let result = model(
        r#"<DefaultView><DefaultViewProperty>
<OccurenceId><id>urn:3DXML:Top.3dxml#2</id></OccurenceId>
<GraphicProperties><SurfaceAttributes><Color red="-1" green="-1" blue="-1" alpha="0.5"/></SurfaceAttributes></GraphicProperties>
</DefaultViewProperty></DefaultView>"#,
    );
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert_eq!(
        losses(&result, ThreeDxmlLossCode::ViewPropertyNotTransferred),
        1
    );
}
