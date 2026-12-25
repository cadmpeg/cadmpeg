// SPDX-License-Identifier: Apache-2.0
//! Extrude draft-angle transfer unit tests.

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::archive;
use crate::FcstdCodec;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;
#[test]
fn a_zero_taper_angle_is_the_native_no_draft_sentinel() {
    let pad = |taper: &str| {
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="{taper}"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        )
    };
    let draft_of = |result: &cadmpeg_ir::codec::DecodeResult| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Pad"))
            .unwrap();
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("blind pad")
        };
        extrude.draft.clone()
    };

    let zero = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&pad("0"))),
            &DecodeOptions::default(),
        )
        .expect("a zero taper decodes");
    assert!(draft_of(&zero).is_none());

    let five = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&pad("5"))),
            &DecodeOptions::default(),
        )
        .expect("a five-degree taper decodes");
    assert!(draft_of(&five).is_some());

    for taper in ["90", "-90", "120"] {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&pad(taper))),
                &DecodeOptions::default(),
            )
            .expect("a taper that is no slope costs only its feature");
        assert_eq!(native_extrusions(&decoded), ["Pad"], "{taper}");
    }
}

/// The objects of `result` that stay native with a loss.
pub(super) fn native_extrusions(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<&str> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Native { .. } | FeatureOperation::Unresolved { .. }
            )
        })
        .filter_map(|feature| {
            ["Pad", "Extrusion"].into_iter().find(|object| {
                crate::test_support::of_object(feature, object)
                    && result.report().losses.iter().any(|loss| {
                        FreecadLossCode::FeatureNativeKindRetained.note("").code == loss.code
                            && loss
                                .message
                                .contains(&crate::native::native_id("object", object))
                    })
            })
        })
        .collect()
}

#[test]
fn a_taper_of_a_right_angle_costs_only_a_side_that_tapers() {
    let native = |class: &str, end: u8| {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::{class}" name="Pad" id="2"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="{end}"/></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="120"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("a taper that is no slope costs at most its feature");
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Pad"))
            .unwrap();
        if let FeatureOperation::Extrude(extrude) = &feature.definition.operation {
            assert!(extrude.draft.is_none(), "{class} {end}");
        }
        !native_extrusions(&decoded).is_empty()
    };
    assert!(native("Pocket", 1), "through all");
    assert!(!native("Pocket", 2), "up to the first");
    assert!(!native("Pad", 1), "up to the last");
}

#[test]
fn a_reverse_taper_of_a_right_angle_leaves_the_part_extrusion_native() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Profile"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Profile"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="5">
<Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property>
<Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
<Property name="LengthFwd" type="App::PropertyDistance"><Float value="6"/></Property>
<Property name="LengthRev" type="App::PropertyDistance"><Float value="2"/></Property>
<Property name="TaperAngleRev" type="App::PropertyAngle"><Float value="-95"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("a taper that is no slope costs only its feature");
    assert_eq!(native_extrusions(&decoded), ["Extrusion"]);
}
