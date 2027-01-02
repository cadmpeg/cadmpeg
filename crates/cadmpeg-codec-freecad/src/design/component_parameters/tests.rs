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

#[test]
fn bound_body_member_vector_string_and_area_properties_project_as_parameters() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object name="Sheet" type="Spreadsheet::Sheet"/>
 <Object name="Body" type="PartDesign::Body"/>
 <Object name="Sprocket" type="Part::Part2DObjectPython"/>
 <Object name="Extrude" type="Part::Extrusion"/>
 <Object name="Sketch" type="Sketcher::SketchObject"/>
</Objects>
<ObjectData Count="5">
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="4">
   <Cell address="A1" content="12" alias="z"/>
   <Cell address="B1" content="15.875 mm" alias="P"/>
   <Cell address="C1" content="'Plan"/>
   <Cell address="D1" content="=Extrude.Area"/>
  </Cells></Property>
 </Properties></Object>
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Sprocket"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Sprocket"/></Property>
 </Properties></Object>
 <Object name="Sprocket"><Properties Count="4">
  <Property name="NumberOfTeeth" type="App::PropertyInteger" group="Sprocket" doc="" attr="0" ro="0" hide="0"><Integer value="12"/></Property>
  <Property name="Pitch" type="App::PropertyLength" group="Sprocket" doc="" attr="0" ro="0" hide="0"><Float value="15.875"/></Property>
  <Property name="Label" type="App::PropertyString"><String value="Plan"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="3">
   <Expression path="NumberOfTeeth" expression="Sheet.z"/>
   <Expression path="Pitch" expression="Sheet.P"/>
   <Expression path="Label" expression="Sheet.C1"/>
  </ExpressionEngine></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Extrude"><Properties Count="6">
  <Property name="Base" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="10" valueY="0" valueZ="0"/></Property>
  <Property name="ExtraTranslation" type="App::PropertyVectorDistance" group="Alignment" doc="" attr="0" ro="0" hide="0"><PropertyVector valueX="15.875" valueY="0" valueZ="0"/></Property>
  <Property name="Area" type="App::PropertyArea" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="250"/></Property>
  <Property name="Volume" type="App::PropertyVolume" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="1000"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="5">
   <Expression path="Dir.x" expression="10"/>
   <Expression path=".ExtraTranslation.x" expression="Sheet.P"/>
   <Expression path=".ExtraTranslation.y" expression="0 mm"/>
   <Expression path=".ExtraTranslation.z" expression="0 mm"/>
   <Expression path="Volume" expression="250 mm^2 * 4 mm"/>
  </ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    assert!(
        !is_charged(&decoded, FreecadLossCode::ParameterBindingUnheld),
        "{:?}",
        decoded.report().losses
    );
    assert!(
        !is_charged(&decoded, FreecadLossCode::ParameterDependencyDropped),
        "{:?}",
        decoded.report().losses
    );
    assert_eq!(
        parameter(
            decoded.ir(),
            "fcstd:design:parameter#Sprocket:NumberOfTeeth"
        )
        .and_then(|p| p.value.clone()),
        Some(ParameterValue::Integer(12))
    );
    assert_eq!(
        parameter(decoded.ir(), "fcstd:design:parameter#Sprocket:Label")
            .and_then(|p| p.value.clone()),
        Some(ParameterValue::Text("Plan".to_owned()))
    );
    for id in [
        "fcstd:design:parameter#Extrude:Dir.x",
        "fcstd:design:parameter#Extrude:ExtraTranslation.x",
        "fcstd:design:parameter#Extrude:ExtraTranslation.y",
        "fcstd:design:parameter#Extrude:ExtraTranslation.z",
    ] {
        let param = parameter(decoded.ir(), id).expect(id);
        assert_eq!(
            param.position, None,
            "{id} should not claim a list position"
        );
    }
    assert!(parameter(decoded.ir(), "fcstd:design:parameter#Extrude:Area").is_some());
    assert!(parameter(decoded.ir(), "fcstd:design:parameter#Extrude:Volume").is_some());
    assert!(parameter(decoded.ir(), "fcstd:design:parameter#Extrude:Label").is_none());
}

#[test]
fn linked_object_labels_referenced_by_formulas_project_as_scope_parameters() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object name="Sheet" type="Spreadsheet::Sheet"/>
 <Object name="Vars" type="App::VarSet"/>
 <Object name="Mat" type="App::MaterialObjectPython"/>
</Objects>
<ObjectData Count="3">
 <Object name="Mat"><Properties Count="2">
  <Property name="Label" type="App::PropertyString"><String value="Stainless"/></Property>
  <Property name="Label2" type="App::PropertyString"><String value="Grade304"/></Property>
 </Properties></Object>
 <Object name="Vars"><Properties Count="3">
  <Property name="Label" type="App::PropertyString"><String value="Variables"/></Property>
  <Property name="Material" type="App::PropertyLink" group="Base" doc="" attr="0" ro="0" hide="0"><Link value="Mat"/></Property>
  <Property name="Empty" type="App::PropertyLink" group="Base" doc="" attr="0" ro="0" hide="0"><Link value=""/></Property>
 </Properties></Object>
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="3">
   <Cell address="A1" content="=Vars.Material.Label"/>
   <Cell address="A2" content="=Vars.Material.Label2"/>
   <Cell address="A3" content="=Vars.Empty.Label"/>
  </Cells></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let label = parameter(decoded.ir(), "fcstd:design:parameter#Mat:Label").unwrap();
    assert!(label.owner.is_none());
    assert_eq!(label.value, Some(ParameterValue::Text("Stainless".into())));
    let label2 = parameter(decoded.ir(), "fcstd:design:parameter#Mat:Label2").unwrap();
    assert!(label2.owner.is_none());
    assert_eq!(label2.value, Some(ParameterValue::Text("Grade304".into())));
    assert!(parameter(decoded.ir(), "fcstd:design:parameter#Vars:Label").is_none());
    let dropped_code = FreecadLossCode::ParameterDependencyDropped.note("").code;
    let dropped: Vec<&str> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == dropped_code)
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(dropped[0].contains("#Sheet:cell:A3"), "{dropped:?}");
}

#[test]
fn dynamic_component_uses_pre_parsed_values_without_reparsing_raw_xml() {
    use crate::native::{PropertyBody, PropertyRecord, RetainedXml, ValueRecord};
    use crate::property_type::PropertyFamily;
    use std::collections::BTreeMap;
    let property = PropertyRecord {
        id: "fcstd:native:property#VarSet:Length".to_owned(),
        owner: "fcstd:native:object#VarSet".to_owned(),
        name: "Length".to_owned(),
        type_name: "App::PropertyLength".to_owned(),
        family: PropertyFamily::Unknown,
        status: None,
        body: PropertyBody::Persisted {
            dynamic: None,
            values: vec![ValueRecord {
                tag: "Float".to_owned(),
                order: 0,
                attributes: BTreeMap::from([("value".to_owned(), "42.5".to_owned())]),
                text: None,
                raw_xml: String::new(),
            }],
            links: Vec::new(),
            side_entries: Vec::new(),
        },
        order: 0,
        xml: RetainedXml::from_text("<Property><broken".to_owned(), 0).expect("raw xml"),
    };
    let (value, text) = crate::facts::dynamic_scalar(&property).expect("pre-parsed value");
    assert_eq!(text, "42.5");
    assert!(matches!(value, crate::facts::StoredValue::Length(l) if l.get() == 42.5));
}

#[test]
fn a_vector_with_an_unreadable_axis_gives_no_component() {
    let vector = |name: &str, y: &str| {
        format!(
            r#"<Property name="{name}" type="App::PropertyVector"><PropertyVector valueX="7" valueY="{y}" valueZ="1"/></Property>"#
        )
    };
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Box" type="Part::Box"/></Objects>
<ObjectData Count="2">
<Object name="Sketch"><Properties Count="2">{good}{bad}</Properties></Object>
<Object name="Box"><Properties Count="4">
<Property name="Length" type="App::PropertyLength"><Float value="7"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="7"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="4"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="2"><Expression path="Length" expression="Sketch.Good.x"/><Expression path="Width" expression="Sketch.Bad.x"/></ExpressionEngine></Property>
</Properties></Object>
</ObjectData></Document>"#,
        good = vector("Good", "2"),
        bad = vector("Bad", "nan"),
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let held = |id: &str| parameter(decoded.ir(), id).is_some();
    assert!(held("fcstd:design:parameter#Sketch:Good.x"));
    assert!(!held("fcstd:design:parameter#Sketch:Bad.x"));
}
