// SPDX-License-Identifier: Apache-2.0
//! Attachment-frame transfer unit tests.

use crate::test_support::test_archive::{archive, assert_valid_document};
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

#[test]
fn link_sub_support_without_map_mode_is_not_silently_dropped() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Pad" name="Pad" id="1"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Pad"><Properties Count="0"/></Object>
 <Object name="Sketch"><Properties Count="3">
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  <Property name="Support" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Face6"/></LinkSub></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decode");
    let sketch = result.ir().design.sketches.first().expect("sketch");
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch")
    };
    assert!(!plane.inputs.is_empty());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("without a MapMode")));
}

#[test]
fn a_script_object_with_a_string_map_mode_does_not_refuse_the_document() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box" id="1"/>
 <Object type="Part::FeaturePython" name="Script" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Script"><Properties Count="2">
  <Property name="MapMode" type="App::PropertyString"><String value="custom"/></Property>
  <Property name="AttachmentSupport" type="App::PropertyString"><String value="custom"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("document must still decode");
    assert!(result
        .ir()
        .design
        .features
        .iter()
        .any(|feature| crate::test_support::of_object(feature, "Box")));
}

#[test]
fn primitive_with_both_support_names_follows_file_order_and_reports_conflict() {
    let repeated_code = crate::loss::FreecadLossCode::PersistencePropertyRepeated
        .note("")
        .code;
    let current = r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Base" sub="Face1"/></LinkSubList></Property>"#;
    let former = r#"<Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Base" sub="Face2"/></LinkSubList></Property>"#;
    let empty_former = r#"<Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="0"/></Property>"#;
    let dynamic_former = r#"<Property name="Support" type="App::PropertyLinkSubList" group="User" doc="" attr="0" ro="0" hide="0"><LinkSubList count="1"><Link obj="Base" sub="Face2"/></LinkSubList></Property>"#;

    for (label, props, expected_sub, expected_taken) in [
        (
            "Support before AttachmentSupport",
            format!("{former}{current}"),
            "Face1",
            Some("took AttachmentSupport"),
        ),
        (
            "AttachmentSupport before Support",
            format!("{current}{former}"),
            "Face2",
            Some("took Support"),
        ),
        (
            "empty later Support",
            format!("{current}{empty_former}"),
            "Face1",
            None,
        ),
        (
            "dynamic later Support",
            format!("{current}{dynamic_former}"),
            "Face1",
            None,
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Feature" name="Base" id="1"/>
 <Object type="Part::Box" name="Box" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Box"><Properties Count="8">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  {props}
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="2" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect(label);
        let namespace = result.ir().native.namespace_any("fcstd").expect("native");
        let attachments = namespace
            .arena_as::<crate::native::AttachmentRecord>("attachments")
            .expect("attachments");
        let attachment = attachments
            .iter()
            .find(|record| record.object == "fcstd:native:object#Box")
            .expect("Box attachment record must be retained");
        assert_eq!(
            attachment.supports[0]
                .as_ref()
                .expect("support")
                .subelements(),
            [expected_sub],
            "{label}"
        );
        assert_eq!(
            attachment.map_mode.map(|mode| mode.to_string()),
            Some("5".to_owned()),
            "{label}"
        );
        assert_eq!(
            attachment.placement().expect("placement").rows()[0][3],
            10.0,
            "{label}"
        );
        assert_eq!(
            attachment.offset().expect("offset").rows()[0][3],
            2.0,
            "{label}"
        );
        assert!(
            !result.report().losses.iter().any(|loss| loss.code
                == crate::loss::FreecadLossCode::FeaturePrimitivePlacementUnresolved
                    .note("")
                    .code),
            "{label}"
        );
        let conflict_losses: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == repeated_code)
            .collect();
        match expected_taken {
            Some(taken) => {
                assert_eq!(conflict_losses.len(), 1, "{label}: {conflict_losses:?}");
                assert!(
                    conflict_losses[0].message.contains(taken),
                    "{label}: {}",
                    conflict_losses[0].message
                );
            }
            None => assert!(conflict_losses.is_empty(), "{label}: {conflict_losses:?}"),
        }
        let primitive = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Box"))
            .expect("Box feature");
        let cadmpeg_ir::design::feature::FeatureOperation::Primitive(primitive) =
            &primitive.definition.operation
        else {
            panic!(
                "{label}: expected Primitive, got {:?}",
                primitive.definition.operation
            );
        };
        assert_eq!(
            primitive
                .placement
                .as_ref()
                .expect("primitive placement")
                .resolved
                .as_ref()
                .expect("resolved placement")
                .origin
                .get()
                .x,
            10.0,
            "{label}"
        );
    }
}

#[test]
fn property_link_sub_support_sets_flat_face_in_file_order() {
    let mode_7 = r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="7"/></Property>"#;
    let corrupt_mode = r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="99"/></Property>"#;
    let support_link = r#"<Property name="Support" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face2"/></LinkSub></Property>"#;
    let support_empty = r#"<Property name="Support" type="App::PropertyLinkSub"><LinkSub value="" count="0"/></Property>"#;
    let support_dynamic = r#"<Property name="Support" type="App::PropertyLinkSub" group="User" doc="" attr="0" ro="0" hide="0"><LinkSub value="Base" count="1"><Sub value="Face2"/></LinkSub></Property>"#;
    let attachment_support = r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Base" sub="Face1"/></LinkSubList></Property>"#;
    let unresolved = crate::loss::FreecadLossCode::FeaturePrimitivePlacementUnresolved
        .note("")
        .code;

    for (label, count, props, expected_mode, expected_sub, expected_placed, expect_mode_loss) in [
        (
            "MapMode=7 before non-empty Support",
            6,
            format!("{mode_7}{support_link}"),
            Some("5"),
            Some("Face2"),
            true,
            false,
        ),
        (
            "MapMode=7 after non-empty Support",
            6,
            format!("{support_link}{mode_7}"),
            Some("7"),
            Some("Face2"),
            false,
            false,
        ),
        (
            "MapMode absent with non-empty Support",
            5,
            support_link.to_owned(),
            Some("5"),
            Some("Face2"),
            true,
            false,
        ),
        (
            "MapMode absent with non-empty Support before AttachmentSupport",
            6,
            format!("{support_link}{attachment_support}"),
            Some("5"),
            Some("Face1"),
            true,
            false,
        ),
        (
            "MapMode=7 before Support before AttachmentSupport",
            7,
            format!("{mode_7}{support_link}{attachment_support}"),
            Some("5"),
            Some("Face1"),
            true,
            false,
        ),
        (
            "MapMode=7 before empty Support",
            6,
            format!("{mode_7}{support_empty}"),
            Some("7"),
            None,
            false,
            false,
        ),
        (
            "MapMode absent with empty Support",
            5,
            support_empty.to_owned(),
            None,
            None,
            true,
            false,
        ),
        (
            "corrupt MapMode before non-empty Support",
            6,
            format!("{corrupt_mode}{support_link}"),
            Some("5"),
            Some("Face2"),
            true,
            true,
        ),
        (
            "MapMode=7 before dynamic non-empty Support",
            6,
            format!("{mode_7}{support_dynamic}"),
            Some("7"),
            None,
            false,
            false,
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Feature" name="Base" id="1"/>
 <Object type="Part::Box" name="Box" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Box"><Properties Count="{count}">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  {props}
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect(label);
        let namespace = result.ir().native.namespace_any("fcstd").expect("native");
        let attachments = namespace
            .arena_as::<crate::native::AttachmentRecord>("attachments")
            .expect("attachments");
        let attachment = attachments
            .iter()
            .find(|record| record.object == "fcstd:native:object#Box");
        assert_eq!(
            attachment
                .and_then(|record| record.map_mode)
                .map(|mode| mode.to_string()),
            expected_mode.map(str::to_owned),
            "{label}"
        );
        if let Some(sub) = expected_sub {
            assert_eq!(
                attachment.expect("Box attachment").supports[0]
                    .as_ref()
                    .expect("support")
                    .subelements(),
                [sub],
                "{label}"
            );
        }
        let has_mode_loss = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("selects no map mode"));
        assert_eq!(has_mode_loss, expect_mode_loss, "{label}");
        let has_unresolved = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unresolved);
        assert_eq!(has_unresolved, !expected_placed, "{label}");
        let objects = namespace
            .arena_as::<crate::native::ObjectRecord>("objects")
            .expect("objects");
        let properties = namespace
            .arena_as::<crate::native::PropertyRecord>("properties")
            .expect("properties");
        let nodes = namespace
            .arena_as::<crate::native::ProductNodeRecord>("product_nodes")
            .expect("product_nodes");
        let by_owner = crate::native::properties_by_owner(&properties);
        let parents = crate::product::ParentMap::new(&nodes, &objects, &by_owner);
        let box_object = objects
            .iter()
            .find(|object| object.id() == "fcstd:native:object#Box")
            .expect("Box object");
        assert_eq!(
            crate::design::primitive_placement::resolve(box_object, &parents, &by_owner).is_some(),
            expected_placed,
            "{label}"
        );
    }
}

#[test]
fn unreadable_attachment_support_does_not_fall_back_to_legacy_support() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Feature" name="Base" id="1"/>
 <Object type="Part::Box" name="Box" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Box"><Properties Count="8">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Support" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face2"/></LinkSub></Property>
  <Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Base" sub="Face1"/></LinkSubList></Property>
  <Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decode");
    let namespace = result.ir().native.namespace_any("fcstd").expect("native");
    let attachments = namespace
        .arena_as::<crate::native::AttachmentRecord>("attachments")
        .expect("attachments");
    let attachment = attachments
        .iter()
        .find(|record| record.object == "fcstd:native:object#Box")
        .expect("Box attachment");
    assert!(
        attachment.supports.is_empty(),
        "unreadable AttachmentSupport must not fall back to legacy Support: {:?}",
        attachment.supports
    );
    assert_eq!(
        attachment.map_mode.map(|mode| mode.to_string()),
        Some("5".to_owned())
    );
    assert!(attachment.placement().is_some());
    assert!(attachment.offset().is_some());
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("AttachmentSupport")),
        "expected loss for unreadable AttachmentSupport: {:?}",
        result.report().losses
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code.local_code() == "feature.operand-not-transferred"
                && loss.message.contains("unreadable attachment support")
        }),
        "expected feature loss for unreadable attachment support: {:?}",
        result.report().losses
    );
}

#[test]
fn unreadable_later_legacy_support_does_not_fall_back_to_attachment_support() {
    let empty_attachment = r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="0"/></Property>"#;
    let valid_attachment = r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Base" sub="Face1"/></LinkSubList></Property>"#;
    let unreadable_support = r#"<Property name="Support" type="App::PropertyLinkSub"><LinkSub value="Base" count="2"><Sub value="Face2"/></LinkSub></Property>"#;
    let mode_0 = r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#;
    for (label, count, props, expected_mode) in [
        (
            "valid AttachmentSupport before unreadable Support",
            7,
            format!("{valid_attachment}{unreadable_support}"),
            None,
        ),
        (
            "empty AttachmentSupport before unreadable Support",
            7,
            format!("{empty_attachment}{unreadable_support}"),
            None,
        ),
        (
            "MapMode=0 and AttachmentSupport before unreadable Support",
            8,
            format!("{mode_0}{valid_attachment}{unreadable_support}"),
            Some("0"),
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Feature" name="Base" id="1"/>
 <Object type="Part::Box" name="Box" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Box"><Properties Count="{count}">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  {props}
 </Properties></Object>
</ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("decode");
        let namespace = result.ir().native.namespace_any("fcstd").expect("native");
        let attachments = namespace
            .arena_as::<crate::native::AttachmentRecord>("attachments")
            .expect("attachments");
        let attachment = attachments
            .iter()
            .find(|record| record.object == "fcstd:native:object#Box")
            .expect("Box attachment");
        assert!(
            attachment.supports.is_empty(),
            "{label}: unreadable later Support must not fall back to AttachmentSupport: {:?}",
            attachment.supports
        );
        assert_eq!(
            attachment.map_mode.map(|mode| mode.to_string()),
            expected_mode.map(str::to_owned),
            "{label}"
        );
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code.local_code() == "persistence.payload-unresolved"
                    && loss.message.contains("Support")
            }),
            "{label}: expected unreadable Support loss: {:?}",
            result.report().losses
        );
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code.local_code() == "persistence.property-repeated"
                    && loss.message.contains("took Support")
                    && loss.message.contains("dropped AttachmentSupport")
            }),
            "{label}: expected repeated property loss preferring unreadable Support: {:?}",
            result.report().losses
        );
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code.local_code() == "feature.primitive-placement-unresolved" }),
            "{label}: expected unresolved primitive placement loss: {:?}",
            result.report().losses
        );
    }
}
