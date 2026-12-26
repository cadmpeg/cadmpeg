// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_second_side_draft_is_read_only_by_the_extent_that_carries_one() {
    let document = |side_type: u32| {
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Pad" name="Pad" id="3"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="7">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="SideType" type="App::PropertyEnumeration"><Integer value="{side_type}"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Type2" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length2" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="TaperAngle2" type="App::PropertyAngle"><Float value="120"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        )
    };

    let native = |side_type| {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document(side_type))),
                &DecodeOptions::default(),
            )
            .expect("the taper costs at most its feature");
        super::super::taper::native_extrusions(&decoded).len()
    };
    assert_eq!(
        native(0),
        0,
        "a one-sided pad states no second side to receive TaperAngle2"
    );
    assert_eq!(
        native(1),
        1,
        "a two-sided pad carries the second side's draft"
    );
}

#[test]
fn implicit_extrusion_length_preserves_a_large_finite_direction() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Profile"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Profile"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="4">
<Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property>
<Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1e200"/></Property>
<Property name="LengthFwd" type="App::PropertyDistance"><Float value="0"/></Property>
<Property name="LengthRev" type="App::PropertyDistance"><Float value="0"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Extrusion"))
        .unwrap();
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &feature.definition.operation
    else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(cadmpeg_ir::design::ops::shared::Span::Between { end, .. }) if matches!(end.as_ref(), cadmpeg_ir::design::ops::shared::Limit::Amount(cadmpeg_ir::design::dimension::Dimension::Literal(length)) if length.get() == 1e200))
    );
}
