//! Carrier admission tests for shape binders.

use crate::test_support::test_archive::archive;
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn transfers_shape_and_subshape_binder_construction() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="Source" id="1"/>
 <Object type="PartDesign::CoordinateSystem" name="Context" id="2"/>
 <Object type="PartDesign::ShapeBinder" name="ShapeBind" id="3"/>
 <Object type="PartDesign::SubShapeBinder" name="SubBind" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Source"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Context"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="ShapeBind"><Properties Count="2"><Property name="Support" type="App::PropertyLinkSubListGlobal"><LinkSubList count="1"><Link obj="Source" sub="Face1 Face2"/></LinkSubList></Property><Property name="TraceSupport" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object>
 <Object name="SubBind"><Properties Count="15">
  <Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="2"><XLink name="Source" sub="Edge1"/><XLink file="library.FCStd" name="RemotePart" sub="Face3"/></XLinkSubList></Property>
  <Property name="Context" type="App::PropertyXLink"><XLink name="Context"/></Property>
  <Property name="ClaimChildren" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Relative" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Fuse" type="App::PropertyBool"><Bool value="true"/></Property><Property name="MakeFace" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="BindMode" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="PartialLoad" type="App::PropertyBool"><Bool value="true"/></Property><Property name="BindCopyOnChange" type="App::PropertyEnumeration"><Integer value="2"/></Property><Property name="Refine" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Offset" type="App::PropertyFloat"><Float value="-2.5"/></Property><Property name="OffsetJoinType" type="App::PropertyEnumeration"><Integer value="2"/></Property><Property name="OffsetFill" type="App::PropertyBool"><Bool value="true"/></Property><Property name="OffsetOpenResult" type="App::PropertyBool"><Bool value="true"/></Property><Property name="OffsetIntersection" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("binders");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let FeatureOperation::Stored {
        origin: cadmpeg_ir::design::feature::StoredOrigin::Linked(shape),
        native_options,
        ..
    } = &feature("ShapeBind").definition.operation
    else {
        panic!("shape binder")
    };
    assert!(shape.source.is_some());
    assert!(native_options.contains_key("fcstd:TraceSupport"));
    let FeatureOperation::Stored {
        origin: cadmpeg_ir::design::feature::StoredOrigin::Linked(link),
        native_options,
        source_settings,
        ..
    } = &feature("SubBind").definition.operation
    else {
        panic!("subshape binder")
    };
    assert_eq!(link.associative, Some(false));
    for name in [
        "Relative",
        "Fuse",
        "MakeFace",
        "Offset",
        "OffsetJoinType",
        "OffsetFill",
        "OffsetOpenResult",
        "OffsetIntersection",
        "BindCopyOnChange",
        "Context",
    ] {
        assert!(
            native_options.contains_key(format!("fcstd:{name}").as_str()),
            "{name}"
        );
    }
    for name in ["ClaimChildren", "PartialLoad"] {
        assert!(source_settings.contains_key(format!("fcstd:{name}").as_str()));
    }
    assert_eq!(feature("SubBind").definition.refine, Some(false));
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let support = |owner: &str| {
        properties
            .iter()
            .find(|property| {
                property.owner.ends_with(&format!("#{owner}")) && property.name == "Support"
            })
            .unwrap()
    };
    assert_eq!(
        support("ShapeBind").links()[0]
            .as_ref()
            .unwrap()
            .subelements(),
        ["Face1 Face2"]
    );
    let links = support("SubBind").links();
    assert_eq!(links.len(), 2);
    assert_eq!(
        links[1].as_ref().unwrap().document_name(),
        Some("library.FCStd")
    );
    assert_eq!(links[1].as_ref().unwrap().object(), Some("RemotePart"));
    assert_eq!(links[1].as_ref().unwrap().subelements(), ["Face3"]);
    let losses = non_placement_losses(result.report());
    let [loss] = losses.as_slice() else {
        panic!("{losses:?}")
    };
    assert_eq!(loss.code.local_code(), "feature.native-value-omitted");
    assert!(loss
        .message
        .contains("feature fcstd:design:feature#SubBind: binder support are"));
}
