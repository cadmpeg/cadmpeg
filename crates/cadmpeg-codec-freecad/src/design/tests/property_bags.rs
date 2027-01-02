// SPDX-License-Identifier: Apache-2.0
//! Length and angle properties of a CAM property bag as parameters.

use crate::test_support::test_archive::archive;
use crate::FcstdCodec;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};
use std::io::Cursor;

struct Bag<'a> {
    object_type: &'a str,
    proxy_type: &'a str,
    module: &'a str,
    class: &'a str,
    shank_type: &'a str,
    shank_dynamic: bool,
    member: bool,
    second_label: bool,
    path: &'a str,
}

const BAG: Bag<'static> = Bag {
    object_type: "App::FeaturePython",
    proxy_type: "App::PropertyPythonObject",
    module: "Path.Base.PropertyBag",
    class: "PropertyBag",
    shank_type: "App::PropertyLength",
    shank_dynamic: true,
    member: true,
    second_label: false,
    path: "&lt;&lt;Attributes&gt;&gt;.ShankDiameter",
};

fn document(bag: &Bag<'_>) -> String {
    let dynamic = r#" group="Shape" doc="" attr="0" ro="0" hide="0""#;
    let shank_attributes = if bag.shank_dynamic { dynamic } else { "" };
    let (other_object, other) = if bag.second_label {
        (
            r#" <Object type="App::FeaturePython" name="Other" id="4"/>
"#,
            r#" <Object name="Other"><Properties Count="1">
  <Property name="Label" type="App::PropertyString"><String value="Attributes"/></Property>
 </Properties></Object>
"#,
        )
    } else {
        ("", "")
    };
    let group = if bag.member {
        r#"<LinkList count="2"><Link value="PropertyBag"/><Link value="Pad"/></LinkList>"#
    } else {
        r#"<LinkList count="1"><Link value="Pad"/></LinkList>"#
    };
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="{count}">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="{object_type}" name="PropertyBag" id="3"/>
{other_object}</Objects>
<ObjectData Count="{count}">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList">{group}</Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pad"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="3">
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="{path}"/></ExpressionEngine></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="3.0000000000000000"/></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="30.0000000000000000"/></Property>
 </Properties></Object>
 <Object name="PropertyBag"><Properties Count="5">
  <Property name="Label" type="App::PropertyString"><String value="Attributes"/></Property>
  <Property name="Proxy" type="{proxy_type}"><Python value="bnVsbA==" encoded="yes" module="{module}" class="{class}"/></Property>
  <Property name="ShankDiameter" type="{shank_type}"{shank_attributes}><Float value="3.0000000000000000"/></Property>
  <Property name="TipAngle" type="App::PropertyAngle"{dynamic}><Float value="30.0000000000000000"/></Property>
  <Property name="Diameter" type="App::PropertyLength"{dynamic}><Float value="5.0000000000000000"/></Property>
 </Properties></Object>
{other}</ObjectData></Document>"#,
        count = if bag.second_label { 4 } else { 3 },
        object_type = bag.object_type,
        proxy_type = bag.proxy_type,
        module = bag.module,
        class = bag.class,
        shank_type = bag.shank_type,
        path = bag.path,
    )
}

fn decode(bag: &Bag<'_>) -> (CadIr, bool) {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document(bag))),
            &DecodeOptions::default(),
        )
        .expect("the document decodes");
    let dropped = decoded.report().losses.iter().any(|loss| {
        loss.code.to_string() == "fcstd/parameter.dependency-dropped"
            && loss.message.contains("ShankDiameter")
    });
    (decoded.ir().clone(), dropped)
}

fn parameter<'a>(
    ir: &'a CadIr,
    id: &str,
) -> Option<&'a cadmpeg_ir::design::parameter::DesignParameter> {
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
}

fn binds_shank(ir: &CadIr) -> bool {
    let length = parameter(ir, "fcstd:design:parameter#Pad:Length").expect("the pad length");
    json::to_value(&length.definition)
        .unwrap()
        .to_string()
        .contains(SHANK)
}

const SHANK: &str = "fcstd:design:parameter#PropertyBag:ShankDiameter";

#[test]
fn a_dynamic_length_or_angle_property_of_a_property_bag_is_a_parameter_that_expressions_bind() {
    for bag in [
        BAG,
        Bag {
            shank_type: "App::PropertyDistance",
            ..BAG
        },
        Bag {
            path: "PropertyBag.ShankDiameter",
            ..BAG
        },
    ] {
        let (ir, dropped) = decode(&bag);
        assert!(!dropped, "{}", document(&bag));
        let shank = parameter(&ir, SHANK).unwrap_or_else(|| panic!("{:?}", ir.design.parameters));
        assert_eq!(json::to_value(&shank.value).unwrap()["value"], 3.0);
        assert!(binds_shank(&ir), "{}", document(&bag));
    }
    let (ir, _) = decode(&BAG);
    let tip = parameter(&ir, "fcstd:design:parameter#PropertyBag:TipAngle").expect("the tip angle");
    let radians = json::to_value(&tip.value).unwrap()["value"]
        .as_f64()
        .expect("a number");
    assert!(
        (radians - 30.0_f64.to_radians()).abs() <= 1e-12,
        "{radians}"
    );
    let diameters = ir
        .design
        .parameters
        .iter()
        .filter(|parameter| parameter.id.as_str() == "fcstd:design:parameter#PropertyBag:Diameter")
        .count();
    assert_eq!(diameters, 1);
}

#[test]
fn a_property_of_another_object_a_static_property_or_another_type_stays_no_parameter() {
    for bag in [
        Bag {
            object_type: "Part::FeaturePython",
            ..BAG
        },
        Bag {
            proxy_type: "App::PropertyString",
            ..BAG
        },
        Bag {
            class: "ToolBit",
            ..BAG
        },
        Bag {
            module: "Path.Tool.Bit",
            ..BAG
        },
        Bag {
            shank_dynamic: false,
            ..BAG
        },
        Bag {
            shank_type: "App::PropertyFloat",
            ..BAG
        },
        Bag {
            member: false,
            ..BAG
        },
    ] {
        let (ir, dropped) = decode(&bag);
        assert!(parameter(&ir, SHANK).is_none(), "{}", document(&bag));
        assert!(!binds_shank(&ir), "{}", document(&bag));
        assert!(dropped, "{}", document(&bag));
    }
}

#[test]
fn a_label_that_names_two_objects_binds_no_property_bag_parameter() {
    let (ir, _) = decode(&Bag {
        second_label: true,
        ..BAG
    });
    assert!(parameter(&ir, SHANK).is_some());
    assert!(!binds_shank(&ir));
}

#[test]
fn varset_dynamic_length_with_extra_sibling_element_reads_as_parameter() {
    let dynamic = r#" group="Shape" doc="" attr="0" ro="0" hide="0""#;
    let xml = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1">
 <Object type="App::VarSet" name="Vars" id="1"/>
</Objects>
<ObjectData Count="1">
 <Object name="Vars"><Properties Count="1">
  <Property name="ShankDiameter" type="App::PropertyLength"{dynamic}><Extra v="1"/><Float value="3.0000000000000000"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
    );
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(archive(&xml)), &DecodeOptions::default())
        .expect("decodes");
    let param = parameter(decoded.ir(), "fcstd:design:parameter#Vars:ShankDiameter");
    assert!(
        param.is_some(),
        "App::VarSet dynamic length with leading extra sibling should still read: {:?}",
        decoded.ir().design.parameters
    );
    assert_eq!(json::to_value(&param.unwrap().value).unwrap()["value"], 3.0);
}

#[test]
fn a_dynamic_value_that_is_not_read_is_reported() {
    let dynamic = r#" group="Shape" doc="" attr="0" ro="0" hide="0""#;
    let xml = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1">
 <Object type="App::VarSet" name="Vars" id="1"/>
</Objects>
<ObjectData Count="1">
 <Object name="Vars"><Properties Count="1">
  <Property name="ShankDiameter" type="App::PropertyLength"{dynamic}><Extra><Float value="9"/></Extra><Float value="3.0000000000000000"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
    );
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(archive(&xml)), &DecodeOptions::default())
        .expect("decodes");
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.to_string() == "fcstd/feature.native-value-omitted"
            && loss.message.contains("ShankDiameter")
    }));
}
