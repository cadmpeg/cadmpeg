// SPDX-License-Identifier: Apache-2.0
//! Stored values that a formula names.

use std::io::Cursor;

use cadmpeg_core::serde_erase;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::CadIr;

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

const REVERSED: &str = "fcstd:design:parameter#Pad:Reversed";
const OFFSET: &str = "fcstd:design:parameter#Plane:AttachmentOffset.Base.z";
const OFFSET_X: &str = "fcstd:design:parameter#Plane:AttachmentOffset.Base.x";
const OFFSET_ANGLE: &str = "fcstd:design:parameter#Plane:AttachmentOffset.Rotation.Angle";

/// A reversed pad with the label `Rib`, a datum plane 3 mm above the sketch
/// that it is attached to, and a box whose length stores `stored` and is bound
/// to `formula`.
fn decode(stored: f64, formula: &str) -> DecodeResult {
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Pad" type="PartDesign::Pad"/><Object name="Plane" type="PartDesign::Plane"/><Object name="Box" type="Part::Box"/></Objects>
<ObjectData Count="4">
<Object name="Sketch"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Pad"><Properties Count="4">
<Property name="Label" type="App::PropertyString"><String value="Rib"/></Property>
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Length" type="App::PropertyLength"><Float value="8"/></Property>
<Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
</Properties></Object>
<Object name="Plane"><Properties Count="4">
<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Sketch" sub=""/></LinkSubList></Property>
<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
<Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="3" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="3" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
</Properties></Object>
<Object name="Box"><Properties Count="4">
<Property name="Length" type="App::PropertyLength"><Float value="{stored}"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="3"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="{formula}"/></ExpressionEngine></Property>
</Properties></Object>
</ObjectData></Document>"#
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    decoded
}

fn parameter<'a>(ir: &'a CadIr, id: &str) -> Option<&'a DesignParameter> {
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
}

fn is_charged(decoded: &DecodeResult, code: FreecadLossCode) -> bool {
    let code = code.note("").code;
    decoded.report().losses.iter().any(|loss| loss.code == code)
}

/// The operation of object `name`, as text.
fn operation(ir: &CadIr, name: &str) -> String {
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, name))
        .unwrap();
    serde_erase::json::to_value(&feature.definition.operation)
        .unwrap()
        .to_string()
}

/// The expression of the box's length, which reads the parameter `id`.
fn assert_reads(decoded: &DecodeResult, id: &str) {
    let length = parameter(decoded.ir(), "fcstd:design:parameter#Box:Length").unwrap();
    let wire = serde_erase::json::to_value(&length.definition).unwrap();
    assert_eq!(wire["value"]["kind"], "neutral", "{wire}");
    assert!(wire.to_string().contains(id), "{wire}");
    for code in [
        FreecadLossCode::ParameterDependencyDropped,
        FreecadLossCode::ParameterExpressionDisagrees,
    ] {
        assert!(!is_charged(decoded, code), "{:?}", decoded.report().losses);
    }
}

#[test]
fn a_formula_reads_a_boolean_that_no_expression_binds() {
    for name in ["Pad", "Rib", "&lt;&lt;Rib&gt;&gt;"] {
        let decoded = decode(6.0, &format!("{name}.Reversed ? 6 mm : 2 mm"));
        let flag = parameter(decoded.ir(), REVERSED).unwrap();
        assert_eq!(flag.value, Some(ParameterValue::Boolean(true)));
        let wire = serde_erase::json::to_value(&flag.definition).unwrap();
        assert_eq!(wire["value"]["value"]["text"], "true", "{wire}");
        assert_reads(&decoded, REVERSED);
        // The pad reads the same parameter.
        assert!(operation(decoded.ir(), "Pad").contains(REVERSED));
    }
}

#[test]
fn a_formula_reads_an_offset_that_no_expression_binds() {
    for formula in [
        "Plane.AttachmentOffset.Base.z * 2",
        "Plane.AttachmentOffset.Base.z.Value * 2 mm",
    ] {
        let decoded = decode(6.0, formula);
        assert_reads(&decoded, OFFSET);
        assert!(operation(decoded.ir(), "Plane").contains(OFFSET));
    }
}

#[test]
fn each_component_that_a_formula_reads_has_a_place_of_its_own() {
    let decoded = decode(
        6.0,
        "Plane.AttachmentOffset.Rotation.Angle == 0 deg ? \
         Plane.AttachmentOffset.Base.z * 2 + Plane.AttachmentOffset.Base.x : 2 mm",
    );
    let positions = [OFFSET_ANGLE, OFFSET, OFFSET_X]
        .map(|id| parameter(decoded.ir(), id).unwrap().position)
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(positions.len(), 3);
}

#[test]
fn a_value_that_no_formula_names_has_no_parameter() {
    let decoded = decode(6.0, "Pad.Length - 2 mm");
    assert!(parameter(decoded.ir(), REVERSED).is_none());
    assert!(parameter(decoded.ir(), OFFSET).is_none());
}

#[test]
fn a_formula_of_an_absent_property_stays_a_dropped_reference() {
    let decoded = decode(6.0, "Pad.Unknown ? 6 mm : 2 mm");
    assert!(is_charged(
        &decoded,
        FreecadLossCode::ParameterDependencyDropped
    ));
}

#[test]
fn a_bound_flag_of_a_clone_has_a_parameter() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Clone" type="Part::FeaturePython"/></Objects>
<ObjectData Count="1"><Object name="Clone"><Properties Count="3">
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="IkNsb25lIg==" encoded="yes" module="draftobjects.clone" class="Clone"/></Property>
<Property name="Visibility" type="App::PropertyBool"><Bool value="true"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Visibility" expression="1 == 1"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let flag = parameter(decoded.ir(), "fcstd:design:parameter#Clone:Visibility").unwrap();
    assert_eq!(flag.value, Some(ParameterValue::Boolean(true)));
    assert!(!is_charged(
        &decoded,
        FreecadLossCode::ParameterBindingUnheld
    ));
}
