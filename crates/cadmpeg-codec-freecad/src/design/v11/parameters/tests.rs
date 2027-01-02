// SPDX-License-Identifier: Apache-2.0

use crate::test_support::decode_valid;
use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use crate::facts::StoredValue;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

const CONSTRAINT_BOUND: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/named_constraint_1.1.4_N10a.FCStd"
));
const SHEET_BOUND: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/named_constraint_1.1.4_P12a.FCStd"
));
const CORE_OPERATIONS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/core_operations.FCStd"
));

fn parameter<'a>(ir: &'a CadIr, id: &str) -> &'a DesignParameter {
    cadmpeg_test_support::ids::find_by_id(&ir.design.parameters, id, |p| p.id.as_str())
}

fn neutral(parameter: &DesignParameter) -> (String, Vec<String>) {
    let wire = json::to_value(&parameter.definition).unwrap();
    assert_eq!(wire["kind"], "expression", "{wire}");
    assert_eq!(wire["value"]["kind"], "neutral", "{wire}");
    let text = wire["value"]["value"]["text"].as_str().unwrap().to_owned();
    let refs = wire["value"]["value"]["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| reference["target"]["value"].as_str().unwrap().to_owned())
        .collect();
    (text, refs)
}

#[test]
fn a_property_bound_to_a_named_constraint_is_a_neutral_expression() {
    let ir = decode_valid(CONSTRAINT_BOUND);
    let width = "fcstd:design:parameter#Sketch:constraint:10";
    assert_eq!(
        neutral(parameter(&ir, "fcstd:design:parameter#Pad:Length")),
        ("$0 / 2".to_owned(), vec![width.to_owned()])
    );
    let width = parameter(&ir, width);
    assert_eq!(neutral(width), ("40[mm]".to_owned(), Vec::new()));
    assert_eq!(
        width
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("width")
    );
    assert_eq!(width.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
}

#[test]
fn a_reference_to_a_sheet_alias_names_the_cell_parameter() {
    let ir = decode_valid(SHEET_BOUND);
    let sheet =
        cadmpeg_ir::design::ids::FeatureId::mint("fcstd:design:feature#Parameters").unwrap();
    let cell = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner == Some(ParameterOwner::Feature(sheet.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "plate_w")
        })
        .unwrap_or_else(|| panic!("{:?}", ir.design.parameters));
    assert!(
        cell.id.as_str().contains("Parameters:cell:"),
        "{}",
        cell.id.as_str()
    );
    assert_eq!(
        neutral(parameter(&ir, "fcstd:design:parameter#Pad:Length")),
        ("$0 / 2".to_owned(), vec![cell.id.as_str().to_owned()])
    );
}

#[test]
fn a_dimensionless_reference_bound_to_a_length_is_in_millimetres() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="w" content="12"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Name="width" Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="12"/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Constraints.width" expression="Sheet.w"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    let distance = parameter(&ir, "fcstd:design:parameter#Sketch:constraint:1");
    assert_eq!(distance.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    let (text, refs) = neutral(distance);
    assert_eq!(text, "$0 * 1[mm]");
    assert_eq!(refs.len(), 1);
}

#[test]
fn a_dimensionless_reference_bound_to_an_angle_is_in_degrees() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="tilt" content="30"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Name="tilt" Type="9" First="0" FirstPos="0" Value="0.5235987755982988"/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Constraints.tilt" expression="Sheet.tilt"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    let angle = parameter(&ir, "fcstd:design:parameter#Sketch:constraint:1");
    assert_eq!(angle.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    let (text, refs) = neutral(angle);
    assert_eq!(text, "$0 * 1[deg]");
    assert_eq!(refs.len(), 1);
}

#[test]
fn a_cell_of_unknown_quantity_is_an_assumed_real_that_a_lone_reference_keeps() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="w" content="=width0 * 2"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Name="width" Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="12"/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Constraints.width" expression="Sheet.w"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let cell = parameter(ir, "fcstd:design:parameter#Sheet:cell:A1");
    assert_eq!(cell.kind, None);
    let unkinded = crate::loss::FreecadLossCode::ParameterKindUnread.note("");
    assert_eq!(unkinded.code.to_string(), "fcstd/parameter.kind-unread");
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unkinded.code && loss.message.contains("Sheet:cell:A1")),
        "{:?}",
        decoded.report().losses
    );
    let distance = parameter(ir, "fcstd:design:parameter#Sketch:constraint:1");
    let cadmpeg_ir::design::parameter::ParameterDefinition::Expression(Expression::Source {
        tokens,
        unplaced,
        ..
    }) = &distance.definition
    else {
        panic!("{:?}", distance.definition);
    };
    assert_eq!(
        json::to_value(tokens).unwrap(),
        cadmpeg_core::json!([{"kind": "text", "value": "Sheet.w"}])
    );
    assert_eq!(
        json::to_value(unplaced).unwrap()[0]["target"]["value"],
        "fcstd:design:parameter#Sheet:cell:A1"
    );
}

#[test]
fn a_cell_reads_its_content_as_freecad_does() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="11">
<Cell address="A1" content="3 bolts"/>
<Cell address="A2" content="-abc"/>
<Cell address="A3" content="2*3"/>
<Cell address="A4" content="=2*3"/>
<Cell address="A5" content="-5 mm"/>
<Cell address="A6" content="1/2"/>
<Cell address="A7" content="2 in" displayUnit="in"/>
<Cell address="A8" content="3 dm" displayUnit="kg"/>
<Cell address="A9" content="5 mA"/>
<Cell address="A10" content="'note" displayUnit="mm"/>
<Cell address="A11" content="3 dm" displayUnit="dm"/>
</Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    let cell =
        |address: &str| parameter(&ir, &format!("fcstd:design:parameter#Sheet:cell:{address}"));
    let text = |address: &str, text: &str| {
        assert_eq!(cell(address).kind, Some(ValueKind::Text), "{address}");
        assert_eq!(
            cell(address).value,
            Some(cadmpeg_ir::design::parameter::ParameterValue::Text(
                text.to_owned()
            )),
            "{address}"
        );
    };
    text("A1", "3 bolts");
    text("A2", "-abc");
    text("A3", "2*3");
    text("A5", "-5 mm");
    text("A10", "note");

    assert_eq!(cell("A4").kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(neutral(cell("A4")), ("2 * 3".to_owned(), Vec::new()));

    assert_eq!(cell("A6").kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(neutral(cell("A6")), ("1 / 2".to_owned(), Vec::new()));
    assert_eq!(
        cell("A6").value,
        FiniteReal::new(0.5).map(cadmpeg_ir::design::parameter::ParameterValue::Number)
    );

    assert_eq!(cell("A7").kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(neutral(cell("A7")), ("2[in]".to_owned(), Vec::new()));
    assert_eq!(
        cell("A7").unit,
        Some(cadmpeg_ir::design::units::Unit(vec![
            cadmpeg_ir::design::units::UnitFactor {
                symbol: cadmpeg_ir::design::units::UnitSymbol::In,
                power: std::num::NonZeroI8::new(1).unwrap(),
            }
        ]))
    );
    assert!(cell("A7").source_settings.is_empty());

    assert_eq!(cell("A8").kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        cell("A8").value,
        FiniteReal::new(300.0).map(cadmpeg_ir::design::parameter::ParameterValue::Number)
    );
    assert_eq!(
        cell("A8").definition,
        cadmpeg_ir::design::parameter::ParameterDefinition::Expression(Expression::Source {
            dialect: cadmpeg_ir::design::expr::ExpressionDialect::FreeCad,
            tokens: vec![cadmpeg_ir::design::expr::ExpressionToken::Text(
                "3 dm".to_owned()
            )],
            unplaced: Vec::new(),
        })
    );
    assert_eq!(cell("A8").unit, None);
    for address in ["A8", "A11"] {
        let native = json::to_value(&cell(address).native_options).unwrap();
        assert!(native.get("fcstd:displayUnit").is_some(), "{native}");
        assert!(cell(address).source_settings.is_empty(), "{address}");
    }
    let settings = json::to_value(&cell("A10").source_settings).unwrap();
    assert!(settings.get("fcstd:displayUnit").is_some(), "{settings}");
    assert!(cell("A10").native_options.is_empty());

    assert_eq!(
        cell("A9").kind,
        Some(ValueKind::Native(
            cadmpeg_core::text::NonBlankString::new("mA".to_owned()).unwrap()
        ))
    );
    assert_eq!(
        cell("A9").value,
        FiniteReal::new(5.0).map(cadmpeg_ir::design::parameter::ParameterValue::Number)
    );
}

fn literal_text(text: &str, value: &StoredValue, carrier: Option<&str>) -> Option<String> {
    let node = super::literal(text, Some(value), carrier)?;
    let parameter = Expression::Neutral(Neutral(node));
    let wire = json::to_value(&parameter).unwrap();
    Some(wire["value"]["text"].as_str().unwrap().to_owned())
}

#[test]
fn pattern_count_is_a_unitless_integer_literal() {
    let ir = decode_valid(CORE_OPERATIONS);
    let count = parameter(&ir, "fcstd:design:parameter#LinearPattern:Occurrences");
    assert_eq!(count.kind, Some(ValueKind::Integer));
    assert_eq!(neutral(count), ("4".to_owned(), Vec::new()));
}

#[test]
fn integer_properties_require_an_exact_unambiguous_literal() {
    let integer = Some("App::PropertyInteger");
    let constrained = Some("App::PropertyIntegerConstraint");
    let four = StoredValue::Integer(4);
    assert_eq!(
        literal_text(" +04 ", &four, constrained).as_deref(),
        Some("4")
    );
    assert_eq!(
        literal_text("-5", &StoredValue::Integer(-5), integer).as_deref(),
        Some("-5")
    );
    for text in ["", "5", "4.0", "4.1", "2 + 2", "4 mm", "Sheet.count"] {
        assert_eq!(literal_text(text, &four, integer), None, "{text}");
    }
    for carrier in [None, Some("App::PropertyEnumeration")] {
        assert_eq!(literal_text("4", &four, carrier), None);
    }
    let inexact = StoredValue::Integer(9_007_199_254_740_993);
    assert_eq!(literal_text("9007199254740993", &inexact, integer), None);
}

#[test]
fn a_literal_takes_its_carriers_unit_not_the_one_its_number_agrees_in() {
    let half_turn = StoredValue::Angle(Angle::new(std::f64::consts::PI).unwrap());
    assert_eq!(
        literal_text(
            "3.141592653589793",
            &half_turn,
            Some(super::CONSTRAINT_LIST)
        )
        .as_deref(),
        Some("3.14159265358979[rad]")
    );
    let degrees = StoredValue::Angle(Angle::new(180_f64.to_radians()).unwrap());
    assert_eq!(
        literal_text("180", &degrees, Some("App::PropertyAngle")).as_deref(),
        Some("180[deg]")
    );
    assert_eq!(literal_text("180", &degrees, None), None);
}

#[test]
fn a_stored_value_with_no_text_is_a_literal_in_its_carriers_unit() {
    let text = |value: &StoredValue, carrier: Option<&str>| {
        let node = super::stored_literal(value, carrier)?;
        let wire = json::to_value(Expression::Neutral(Neutral(node))).unwrap();
        Some(wire["value"]["text"].as_str().unwrap().to_owned())
    };
    let degrees = StoredValue::Angle(Angle::new(12.5_f64.to_radians()).unwrap());
    assert_eq!(
        text(&degrees, Some("App::PropertyAngle")).as_deref(),
        Some("12.5[deg]")
    );
    assert_eq!(text(&degrees, None), None);
    let length = StoredValue::Length(Length::new(-3.0).unwrap());
    assert_eq!(text(&length, None).as_deref(), Some("-3[mm]"));
}

#[test]
fn a_literal_is_the_shortest_decimal_at_fifteen_significant_digits() {
    let length = StoredValue::Length(Length::new(5.751_842_036_105_048).unwrap());
    assert_eq!(
        literal_text("5.751842036105048", &length, Some("App::PropertyLength")).as_deref(),
        Some("5.75184203610505[mm]")
    );
    let tenth = StoredValue::Length(Length::new(0.300_000_000_000_000_04).unwrap());
    assert_eq!(
        literal_text("0.30000000000000004", &tenth, None).as_deref(),
        Some("0.3[mm]")
    );
}

#[test]
fn a_text_and_a_boolean_reference_are_neutral_and_a_boolean_multiplies_as_a_number() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="6">
<Cell address="A1" content="5 mm"/>
<Cell address="A2" content="note"/>
<Cell address="A3" content="=A1 == A1"/>
<Cell address="B2" content="=A2"/>
<Cell address="B3" content="=A3"/>
<Cell address="C3" content="=A3 * 2"/>
</Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    let id = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    let cell = |address: &str| parameter(&ir, &id(address));
    assert_eq!(neutral(cell("B2")), ("$0".to_owned(), vec![id("A2")]));
    assert_eq!(cell("B2").kind, Some(ValueKind::Text));
    assert_eq!(neutral(cell("B3")), ("$0".to_owned(), vec![id("A3")]));
    assert_eq!(cell("B3").kind, Some(ValueKind::Boolean));
    assert_eq!(
        neutral(cell("C3")),
        ("if($0, 1, 0) * 2".to_owned(), vec![id("A3")])
    );
}

#[test]
fn sheet_cells_are_parameters_named_by_their_alias() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="6">
<Cell address="A1" alias="w" content="12 mm" alignment="center|vcenter" style="bold"/>
<Cell address="A2" content="=w * 2"/>
<Cell address="A3" alias="label" content="'Plate"/>
<Cell address="A4" content="note"/>
<Cell address="B1" alias="taller" content="=A1 + 1 mm"/>
<Cell address="B2" content="=Sheet.w / 4"/>
</Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    let cell =
        |address: &str| parameter(&ir, &format!("fcstd:design:parameter#Sheet:cell:{address}"));
    let name = |address: &str| {
        cell(address)
            .name
            .as_ref()
            .map(|name| name.as_str().to_owned())
    };
    let width = "fcstd:design:parameter#Sheet:cell:A1".to_owned();
    assert_eq!(name("A1").as_deref(), Some("w"));
    assert_eq!(cell("A1").kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(neutral(cell("A1")), ("12[mm]".to_owned(), Vec::new()));
    let settings = json::to_value(&cell("A1").source_settings).unwrap();
    assert_eq!(
        settings["fcstd:alignment"]["value"]["value"], "center|vcenter",
        "{settings}"
    );
    assert_eq!(
        settings["fcstd:style"]["value"]["value"], "bold",
        "{settings}"
    );

    assert_eq!(name("A2"), None);
    assert_eq!(cell("A2").kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(cell("A2").value, None);
    assert_eq!(
        neutral(cell("A2")),
        ("$0 * 2".to_owned(), vec![width.clone()])
    );

    for (address, text) in [("A3", "Plate"), ("A4", "note")] {
        assert_eq!(cell(address).kind, Some(ValueKind::Text));
        assert_eq!(
            cell(address).value,
            Some(cadmpeg_ir::design::parameter::ParameterValue::Text(
                text.to_owned()
            ))
        );
        assert_eq!(
            cell(address).definition,
            cadmpeg_ir::design::parameter::ParameterDefinition::Expression(Expression::Neutral(
                Neutral(cadmpeg_ir::design::expr::Node::Text(text.to_owned()))
            ))
        );
    }
    assert_eq!(name("A3").as_deref(), Some("label"));

    assert_eq!(
        neutral(cell("B1")),
        ("$0 + 1[mm]".to_owned(), vec![width.clone()])
    );
    assert_eq!(neutral(cell("B2")), ("$0 / 4".to_owned(), vec![width]));
}

#[test]
fn a_lone_reference_to_a_formula_cell_takes_the_cells_quantity() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="2"><Cell address="A1" alias="w" content="6mm"/><Cell address="A2" alias="double" content="=w * 2"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Name="width" Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="12"/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Constraints.width" expression="Sheet.double"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    let distance = parameter(&ir, "fcstd:design:parameter#Sketch:constraint:1");
    assert_eq!(
        neutral(distance),
        (
            "$0".to_owned(),
            vec!["fcstd:design:parameter#Sheet:cell:A2".to_owned()]
        )
    );
}

fn decode_with_losses(document: &str) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    (decoded.ir().clone(), decoded.report().losses.clone())
}

fn charged(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    code: crate::loss::FreecadLossCode,
    id: &str,
) -> bool {
    let code = code.note("").code;
    losses
        .iter()
        .any(|loss| loss.code == code && loss.message.contains(id))
}

fn consumer(
    property_type: &str,
    value: &str,
    expression: &str,
) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    decode_with_losses(&format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="PartDesign::Feature" name="Consumer"/><Object type="PartDesign::Feature" name="Operand"/></Objects><ObjectData Count="2"><Object name="Consumer"><Properties Count="2"><Property name="Length" type="{property_type}">{value}</Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="{expression}"/></ExpressionEngine></Property></Properties></Object><Object name="Operand"><Properties Count="1"><Property name="Length" type="App::PropertyLength"><Float value="5"/></Property></Properties></Object></ObjectData></Document>"#
    ))
}

#[test]
fn a_path_whose_object_has_no_such_property_names_the_own_property() {
    for (expression, named) in [
        ("Length.Value * 2", "Consumer:Length"),
        ("Length.Size * 2", "Length:Size"),
    ] {
        let (ir, _) = decode_with_losses(&format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="PartDesign::Feature" name="Consumer"/><Object type="PartDesign::Feature" name="Length"/></Objects><ObjectData Count="2"><Object name="Consumer"><Properties Count="3"><Property name="Radius" type="App::PropertyLength"><Float value="14"/></Property><Property name="Length" type="App::PropertyLength"><Float value="7"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Radius" expression="{expression}"/></ExpressionEngine></Property></Properties></Object><Object name="Length"><Properties Count="1"><Property name="Size" type="App::PropertyLength"><Float value="7"/></Property></Properties></Object></ObjectData></Document>"#
        ));
        let radius = parameter(&ir, "fcstd:design:parameter#Consumer:Radius");
        let (_, references) = neutral(radius);
        assert_eq!(
            references,
            [format!("fcstd:design:parameter#{named}")],
            "{expression}"
        );
    }
}

#[test]
fn a_formula_of_an_integer_with_no_double_keeps_its_references() {
    let (ir, _) = consumer(
        "App::PropertyInteger",
        r#"<Integer value="9007199254740993"/>"#,
        "Operand.Length * 2",
    );
    let length = parameter(&ir, "fcstd:design:parameter#Consumer:Length");
    let ParameterDefinition::Expression(expression @ Expression::Source { .. }) =
        &length.definition
    else {
        panic!("{length:?}");
    };
    let operand = parameter(&ir, "fcstd:design:parameter#Operand:Length");
    assert!(
        matches!(expression.references()[..], [ParameterRef { target: RefTarget::Parameter(id), .. }] if *id == operand.id),
        "{expression:?}"
    );
}

#[test]
fn a_bound_formula_larger_than_the_reader_parses_is_charged() {
    let long = format!("Operand.Length{}", " + 1 mm".repeat(600));
    for (expression, dropped) in [("Operand.Length + 1 mm", false), (long.as_str(), true)] {
        let (_, losses) = consumer("App::PropertyLength", r#"<Float value="6"/>"#, expression);
        assert_eq!(
            charged(
                &losses,
                crate::loss::FreecadLossCode::ParameterDependencyDropped,
                "fcstd:design:parameter#Consumer:Length"
            ),
            dropped,
            "{losses:?}"
        );
    }
}

#[test]
fn a_formula_cell_takes_the_kind_freecad_computes() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Vars" type="App::VarSet"/></Objects>
<ObjectData Count="2">
<Object name="Vars"><Properties Count="4">
<Property name="Label" type="App::PropertyString"><String value="Settings"/></Property>
<Property name="L" type="App::PropertyLength" status="1"><Float value="4"/></Property>
<Property name="Face" type="App::PropertyArea" status="1"><Float value="9"/></Property>
<Property name="Count" type="App::PropertyInteger" status="1"><Integer value="3"/></Property>
</Properties></Object>
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="16">
<Cell address="A1" alias="w" content="5 mm"/>
<Cell address="A2" content="=abs(A1)"/>
<Cell address="A3" content="=A1^2"/>
<Cell address="A4" content="=str(A1)"/>
<Cell address="A5" content="=Vars.L"/>
<Cell address="A6" content="=.A1 * 2"/>
<Cell address="A7" content="=&lt;&lt;w&gt;&gt;"/>
<Cell address="A8" content="=Vars.Label"/>
<Cell address="A9" content="=Vars.Face"/>
<Cell address="A10" content="=&lt;&lt;Settings&gt;&gt;.L"/>
<Cell address="A11" content="=Vars.Count * 2"/>
<Cell address="A12" content="=A3 / A2"/>
<Cell address="A13" content="=trunc(A1 / 1 mm)"/>
<Cell address="A14" content="=2 +"/>
<Cell address="A15" content="=A15 + 1 mm"/>
<Cell address="A16" content="inf"/>
</Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let id = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    let cell = |address: &str| parameter(&ir, &id(address));
    let quantity = |address: &str, quantity: Quantity| {
        assert_eq!(
            cell(address).kind,
            Some(ValueKind::Quantity(quantity)),
            "{address}"
        );
        assert!(
            !charged(
                &losses,
                crate::loss::FreecadLossCode::ParameterKindUnread,
                &id(address)
            ),
            "{address}: {losses:?}"
        );
    };
    quantity("A2", Quantity::LENGTH);
    quantity("A3", Quantity::AREA);
    quantity("A5", Quantity::LENGTH);
    quantity("A6", Quantity::LENGTH);
    quantity("A9", Quantity::AREA);
    quantity("A10", Quantity::LENGTH);
    quantity("A11", Quantity::REAL);
    quantity("A12", Quantity::LENGTH);
    quantity("A13", Quantity::REAL);
    for address in ["A4", "A7", "A8"] {
        assert_eq!(cell(address).kind, Some(ValueKind::Text), "{address}");
    }
    assert_eq!(neutral(cell("A3")), ("$0^2".to_owned(), vec![id("A1")]));

    for address in ["A5", "A8", "A9", "A10", "A11"] {
        assert!(
            charged(
                &losses,
                crate::loss::FreecadLossCode::ParameterDependencyDropped,
                &id(address)
            ),
            "{address}: {losses:?}"
        );
    }

    assert_eq!(cell("A14").kind, Some(ValueKind::Text));
    assert_eq!(
        cell("A14").value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Text(
            "=2 +".to_owned()
        ))
    );

    assert_eq!(cell("A15").kind, None);
    assert!(charged(
        &losses,
        crate::loss::FreecadLossCode::ParameterKindUnread,
        &id("A15")
    ));

    assert_eq!(cell("A16").kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(cell("A16").value, None);
    assert!(charged(
        &losses,
        crate::loss::FreecadLossCode::ParameterValueNonFinite,
        &id("A16")
    ));
}

#[test]
fn text_times_a_number_a_linked_label_a_comparison_and_an_aggregate_take_freecads_kind() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Vars" type="App::VarSet"/><Object name="Steel" type="App::FeaturePython"/></Objects>
<ObjectData Count="3">
<Object name="Steel"><Properties Count="1">
<Property name="Label" type="App::PropertyString"><String value="S235"/></Property>
</Properties></Object>
<Object name="Vars"><Properties Count="6">
<Property name="Count" type="App::PropertyInteger" status="1"><Integer value="3"/></Property>
<Property name="Ratio" type="App::PropertyFloat" status="1"><Float value="2"/></Property>
<Property name="Flag" type="App::PropertyBool" status="1"><Bool value="true"/></Property>
<Property name="Material" type="App::PropertyLink" status="1"><Link value="Steel"/></Property>
<Property name="Other" type="App::PropertyXLink" status="1"><XLink file="" name="Steel"/></Property>
<Property name="Part" type="App::PropertyXLink" status="1"><XLink file="" name="Steel" sub=""/></Property>
</Properties></Object>
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="33">
<Cell address="A1" content="5 mm"/>
<Cell address="B1" content="=str(A1) * Vars.Flag + &lt;&lt;-&gt;&gt; * (1 - Vars.Flag)"/>
<Cell address="B2" content="=Vars.Material.Label"/>
<Cell address="B3" content="=Vars.Other.Label2"/>
<Cell address="B4" content="=(&lt;&lt;%s x %s&gt;&gt; % tuple(1; 2) + &lt;&lt;a&gt;&gt;) * Vars.Flag"/>
<Cell address="B5" content="=Vars.Flag * (&lt;&lt;a&gt;&gt; + &lt;&lt;b&gt;&gt;)"/>
<Cell address="B6" content="=&lt;&lt;a&gt;&gt; == 1"/>
<Cell address="B7" content="=A1 &gt; 2"/>
<Cell address="B8" content="=sum(&lt;&lt;a&gt;&gt;; 2 mm)"/>
<Cell address="B9" content="=sum(C1:C2)"/>
<Cell address="D1" content="=str(A1) * 2 mm"/>
<Cell address="D2" content="=Vars.Material.Shape"/>
<Cell address="C1" content="'abc"/>
<Cell address="C2" content="3 mm"/>
<Cell address="C3" content="=sum(C2:C2)"/>
<Cell address="E1" content="=True"/>
<Cell address="E2" content="=Vars.Flag"/>
<Cell address="E3" content="=E1 != E2"/>
<Cell address="E4" content="=str(A1) * 1.5"/>
<Cell address="E5" content="=Vars.Part.Label"/>
<Cell address="E6" content="=&lt;&lt;a&gt;&gt; &lt; 1"/>
<Cell address="E7" content="=Vars.Material.Shape == 1"/>
<Cell address="E8" content="=A1 &gt; cos(0)"/>
<Cell address="G1" content="=str(A1) * Vars.Count"/>
<Cell address="G2" content="=str(A1) * F1"/>
<Cell address="G3" content="=str(A1) * F2"/>
<Cell address="G4" content="=str(A1) * Vars.Ratio"/>
<Cell address="G5" content="=Vars.Part == 1"/>
<Cell address="G6" content="=F3 == 1"/>
<Cell address="G7" content="=G3 + &lt;&lt;!&gt;&gt;"/>
<Cell address="F1" content="3"/>
<Cell address="F2" content="=F1 / 3"/>
<Cell address="F3" content="=None"/>
</Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let id = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    let cell = |address: &str| parameter(&ir, &id(address));
    let unkinded = |address: &str| {
        charged(
            &losses,
            crate::loss::FreecadLossCode::ParameterKindUnread,
            &id(address),
        )
    };

    let integer = |address: &str| {
        charged(
            &losses,
            crate::loss::FreecadLossCode::ParameterIntegerAssumed,
            &id(address),
        )
    };

    for address in ["B1", "B2", "B3", "B4", "B5", "G1", "G2"] {
        assert_eq!(cell(address).kind, Some(ValueKind::Text), "{address}");
        assert!(!unkinded(address), "{address}: {losses:?}");
        assert!(!integer(address), "{address}: {losses:?}");
    }

    assert_eq!(cell("G3").kind, Some(ValueKind::Text));
    assert!(!unkinded("G3"), "{losses:?}");
    assert!(integer("G3"), "{losses:?}");
    assert_eq!(cell("G7").kind, Some(ValueKind::Text));
    assert!(!unkinded("G7"), "{losses:?}");
    assert!(!integer("G7"), "{losses:?}");

    for address in ["B6", "B7", "E1", "E2", "E3", "E7"] {
        assert_eq!(cell(address).kind, Some(ValueKind::Boolean), "{address}");
        assert!(!unkinded(address), "{address}: {losses:?}");
    }

    for (address, quantity) in [("B8", Quantity::LENGTH), ("C3", Quantity::LENGTH)] {
        assert_eq!(
            cell(address).kind,
            Some(ValueKind::Quantity(quantity)),
            "{address}"
        );
        assert!(!unkinded(address), "{address}: {losses:?}");
    }

    for address in ["B9", "D1", "D2", "E4", "E5", "E6", "E8", "G4", "G5", "G6"] {
        assert_eq!(cell(address).kind, None, "{address}");
        assert!(unkinded(address), "{address}: {losses:?}");
    }
}

#[test]
fn a_comparison_freecad_refuses_an_aggregate_and_a_remainder_take_freecads_kind() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Vars" type="App::VarSet"/></Objects>
<ObjectData Count="2">
<Object name="Vars"><Properties Count="4">
<Property name="Empty" type="App::PropertyLink" status="1"><Link value=""/></Property>
<Property name="Gone" type="App::PropertyXLink" status="1"><XLink file="" stamp="" name=""/></Property>
<Property name="Proxy" type="App::PropertyPythonObject" status="1"><Python value="bnVsbA==" encoded="yes"/></Property>
<Property name="Ids" type="App::PropertyIntegerSet" status="1"><IntegerSet count="2"><I v="1"/><I v="2"/></IntegerSet></Property>
</Properties></Object>
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="12">
<Cell address="A1" content="5 mm"/>
<Cell address="H1" content="=tuple(1; 2) == 1"/>
<Cell address="H2" content="=cos(5 mm) == 1"/>
<Cell address="H3" content="=Vars.Empty == 1"/>
<Cell address="H4" content="=Vars.Gone != 1"/>
<Cell address="H5" content="=Vars.Proxy == 1"/>
<Cell address="H6" content="=Vars.Ids == 1"/>
<Cell address="H7" content="=(A1 &gt; 2 ? None : 1) == 1"/>
<Cell address="J1" content="=sum(Vars.Empty; Vars.Ids; 2 mm)"/>
<Cell address="J2" content="=sum(Vars.Proxy; 2 mm)"/>
<Cell address="J3" content="=sum(1 mm + 2 °; 2 mm)"/>
<Cell address="K1" content="=cos(0) % 2 mm"/>
</Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let id = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    let cell = |address: &str| parameter(&ir, &id(address));
    let unkinded = |address: &str| {
        charged(
            &losses,
            crate::loss::FreecadLossCode::ParameterKindUnread,
            &id(address),
        )
    };

    for address in ["H1", "H2", "H3", "H4", "H5", "H6", "H7", "J2", "J3"] {
        assert_eq!(cell(address).kind, None, "{address}");
        assert!(unkinded(address), "{address}: {losses:?}");
    }

    for (address, quantity) in [("J1", Quantity::LENGTH), ("K1", Quantity::REAL)] {
        assert_eq!(
            cell(address).kind,
            Some(ValueKind::Quantity(quantity)),
            "{address}"
        );
        assert!(!unkinded(address), "{address}: {losses:?}");
    }
}

fn bound_constraint(is_driving: &str) -> CadIr {
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="2">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="w" content="12"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Name="" Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="12" IsDriving="{is_driving}"/>
</ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Constraints[0]" expression="Sheet.w"/></ExpressionEngine></Property>
</Properties></Object></ObjectData></Document>"#
    );
    decode_valid(&archive(&document))
}

#[test]
fn driven_constraint_keeps_its_source_expression_on_the_named_native_object() {
    const DISTANCE: &str = "fcstd:design:parameter#Sketch:constraint:1";
    let driven = bound_constraint("0");
    assert_eq!(
        parameter(&driven, DISTANCE).definition,
        cadmpeg_ir::design::parameter::ParameterDefinition::Driven
    );
    let feature = driven
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Sketch"))
        .unwrap();
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("fcstd:native:object#Sketch")
    );
    let properties = driven
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let engine = properties
        .iter()
        .find(|property| {
            property.owner == "fcstd:native:object#Sketch" && property.name == "ExpressionEngine"
        })
        .unwrap();
    assert!(engine.values().iter().any(|value| value
        .attributes
        .get("path")
        .is_some_and(|path| path == "Constraints[0]")
        && value
            .attributes
            .get("expression")
            .is_some_and(|expression| expression == "Sheet.w")));
    let driving = bound_constraint("1");
    assert!(matches!(
        parameter(&driving, DISTANCE).definition,
        cadmpeg_ir::design::parameter::ParameterDefinition::Expression(_)
    ));
}

#[test]
fn a_constraint_parameter_is_placed_by_its_index_in_the_constraint_list() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sketch" type="Sketcher::SketchObject"/></Objects>
<ObjectData Count="1">
<Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="12" EndY="0"/></Geometry><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="5" EndX="7" EndY="5"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="2">
<Constrain Name="" Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="12" IsDriving="1"/>
<Constrain Name="" Type="6" First="1" FirstPos="1" Second="1" SecondPos="2" Value="7" IsDriving="1"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode_valid(&archive(document));
    for (key, position) in [(1, 0), (2, 1)] {
        let id = format!("fcstd:design:parameter#Sketch:constraint:{key}");
        assert_eq!(parameter(&ir, &id).position, Some(position), "{id}");
    }
}

#[test]
fn spreadsheet_constants_keep_their_kind_and_units() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1"><Object name="Sheet"><Properties Count="1">
<Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="4">
<Cell address="A1" content="=pi mm"/>
<Cell address="A2" content="=true"/>
<Cell address="A3" content="=false"/>
<Cell address="A4" content="=true mm"/>
</Cells></Property></Properties></Object></ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    for (address, kind) in [
        ("A1", ValueKind::Quantity(Quantity::LENGTH)),
        ("A2", ValueKind::Boolean),
        ("A3", ValueKind::Boolean),
        ("A4", ValueKind::Quantity(Quantity::LENGTH)),
    ] {
        let id = format!("fcstd:design:parameter#Sheet:cell:{address}");
        assert_eq!(parameter(&ir, &id).kind, Some(kind), "{address}");
        assert!(
            !charged(
                &losses,
                crate::loss::FreecadLossCode::ParameterKindUnread,
                &id
            ),
            "{address}: {losses:?}"
        );
    }
    let pi = parameter(&ir, "fcstd:design:parameter#Sheet:cell:A1");
    assert_eq!(neutral(pi), ("pi * 1[mm]".to_owned(), vec![]));
}

#[test]
fn spreadsheet_range_tokens_bind_endpoints_and_report_implicit_members() {
    use cadmpeg_ir::design::dimension::RefTarget;
    use cadmpeg_ir::design::expr::ExpressionToken;
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1"><Object name="Sheet"><Properties Count="1">
<Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="6">
<Cell address="A1" alias="Start" content="2 mm"/>
<Cell address="A2" content="3 mm"/>
<Cell address="A3" content="4 mm"/>
<Cell address="B1" content="=sum(Start : A2)"/>
<Cell address="B2" content="=sum($A$1:A3)"/>
<Cell address="B3" content="=sum(A1:Missing)"/>
</Cells></Property></Properties></Object></ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let id = |address| format!("fcstd:design:parameter#Sheet:cell:{address}");
    let check = |address, expected: &[&str], kind, dropped| {
        let key = id(address);
        let cell = parameter(&ir, &key);
        assert_eq!(cell.kind, kind, "{address}");
        let ParameterDefinition::Expression(Expression::Source { tokens, .. }) = &cell.definition
        else {
            panic!("{address}: {:?}", cell.definition);
        };
        let parts = tokens
            .iter()
            .map(|token| match token {
                ExpressionToken::Text(text) => text.as_str(),
                ExpressionToken::Reference(reference) => match &reference.target {
                    RefTarget::Parameter(id) => id.as_str(),
                    target @ RefTarget::External { .. } => panic!("{target:?}"),
                },
            })
            .collect::<Vec<_>>();
        assert_eq!(parts, expected, "{address}");
        assert_eq!(
            charged(
                &losses,
                crate::loss::FreecadLossCode::ParameterDependencyDropped,
                &key
            ),
            dropped,
            "{address}: {losses:?}"
        );
    };
    check(
        "B1",
        &["sum(", &id("A1"), " : ", &id("A2"), ")"],
        Some(ValueKind::Quantity(Quantity::LENGTH)),
        false,
    );
    check(
        "B2",
        &["sum(", &id("A1"), ":", &id("A3"), ")"],
        Some(ValueKind::Quantity(Quantity::LENGTH)),
        true,
    );
    check("B3", &["sum(", &id("A1"), ":Missing)"], None, true);
}

#[test]
fn spreadsheet_expressions_bind_unicode_aliases() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1"><Object name="Sheet"><Properties Count="1">
<Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="3">
<Cell address="A1" alias="Länge" content="2 mm"/>
<Cell address="A2" content="=Länge + 1 mm"/>
<Cell address="A3" content="=Sheet.Länge + 1 mm&#160;"/>
</Cells></Property></Properties></Object></ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let target = "fcstd:design:parameter#Sheet:cell:A1";
    for address in ["A2", "A3"] {
        let key = format!("fcstd:design:parameter#Sheet:cell:{address}");
        let cell = parameter(&ir, &key);
        assert_eq!(
            cell.kind,
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            "{address}"
        );
        assert_eq!(
            neutral(cell),
            ("$0 + 1[mm]".to_owned(), vec![target.to_owned()])
        );
        assert!(
            !charged(
                &losses,
                crate::loss::FreecadLossCode::ParameterDependencyDropped,
                &key
            ),
            "{address}: {losses:?}"
        );
    }
}

#[test]
fn a_spreadsheet_path_through_a_local_link_takes_the_stored_property_kind() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Vars" type="App::VarSet"/><Object name="Segment" type="App::FeaturePython"/></Objects>
<ObjectData Count="3">
<Object name="Vars"><Properties Count="2">
<Property name="Member" type="App::PropertyLink"><Link value="Segment"/></Property>
<Property name="Empty" type="App::PropertyLink"><Link value=""/></Property>
</Properties></Object>
<Object name="Segment"><Properties Count="1">
<Property name="Length" type="App::PropertyLength"><Float value="12"/></Property>
</Properties></Object>
<Object name="Sheet"><Properties Count="1">
<Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="2">
<Cell address="A1" content="=Vars.Member.Length"/>
<Cell address="A2" content="=Vars.Empty.Length"/>
</Cells></Property></Properties></Object></ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let linked = "fcstd:design:parameter#Sheet:cell:A1";
    let missing = "fcstd:design:parameter#Sheet:cell:A2";
    assert_eq!(
        parameter(&ir, linked).kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    assert_eq!(parameter(&ir, linked).value, None);
    let expression = json::to_value(&parameter(&ir, linked).definition).unwrap();
    assert_eq!(
        expression["value"]["value"]["tokens"][0]["value"],
        "Vars.Member.Length"
    );
    assert!(!charged(
        &losses,
        crate::loss::FreecadLossCode::ParameterKindUnread,
        linked
    ));
    assert_eq!(parameter(&ir, missing).kind, None);
    assert!(charged(
        &losses,
        crate::loss::FreecadLossCode::ParameterKindUnread,
        missing
    ));
}

#[test]
fn varset_dynamic_scalar_properties_project_as_scope_parameters_and_bind_formulas() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object name="VarSet" type="App::VarSet"/>
 <Object name="VarSet001" type="App::VarSet"/>
 <Object name="Box" type="Part::Box"/>
 <Object name="Sheet" type="Spreadsheet::Sheet"/>
</Objects>
<ObjectData Count="4">
 <Object name="VarSet"><Properties Count="8">
  <Property name="Label" type="App::PropertyString"><String value="Params"/></Property>
  <Property name="Width" type="App::PropertyLength" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="25"/></Property>
  <Property name="Offset" type="App::PropertyDistance" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="5"/></Property>
  <Property name="Slope" type="App::PropertyAngle" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="30"/></Property>
  <Property name="Count" type="App::PropertyInteger" group="Base" doc="" attr="0" ro="0" hide="0"><Integer value="4"/></Property>
  <Property name="Scale" type="App::PropertyFloat" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="1.5"/></Property>
  <Property name="Enabled" type="App::PropertyBool" group="Base" doc="" attr="0" ro="0" hide="0"><Bool value="true"/></Property>
  <Property name="Title" type="App::PropertyString" group="Base" doc="" attr="0" ro="0" hide="0"><String value="Cabinet"/></Property>
 </Properties></Object>
 <Object name="VarSet001"><Properties Count="1">
  <Property name="Width" type="App::PropertyLength" group="Extra" doc="" attr="0" ro="0" hide="0"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Box"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="30"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="40"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="3">
   <Expression path="Length" expression="VarSet.Width + VarSet.Offset"/>
   <Expression path="Width" expression="VarSet001.Width"/>
   <Expression path="Height" expression="&lt;&lt;Params&gt;&gt;.Width * 1 + VarSet.Count * 1 mm + 11 mm"/>
  </ExpressionEngine></Property>
 </Properties></Object>
 <Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="2">
  <Cell address="A1" content="=VarSet.Width * VarSet.Scale"/>
  <Cell address="A2" content="=VarSet.Enabled"/>
 </Cells></Property></Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "parameter.dependency-dropped"),
        "{losses:?}"
    );
    let width = parameter(&ir, "fcstd:design:parameter#VarSet:Width");
    assert_eq!(width.owner, None);
    assert_eq!(
        width
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("VarSet.Width")
    );
    let width2 = parameter(&ir, "fcstd:design:parameter#VarSet001:Width");
    assert_eq!(width2.owner, None);
    assert_eq!(
        width2
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("VarSet001.Width")
    );
    let title = parameter(&ir, "fcstd:design:parameter#VarSet:Title");
    assert_eq!(title.kind, Some(ValueKind::Text));
    assert_eq!(
        title.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Text(
            "Cabinet".to_owned()
        ))
    );
    let box_len = parameter(&ir, "fcstd:design:parameter#Box:Length");
    assert_eq!(
        neutral(box_len),
        (
            "$0 + $1".to_owned(),
            vec![
                "fcstd:design:parameter#VarSet:Width".to_owned(),
                "fcstd:design:parameter#VarSet:Offset".to_owned(),
            ]
        )
    );
}

#[test]
fn feature_dynamic_scalar_properties_bind_formulas_without_unread_flag_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object name="Prop" type="Part::Feature"/>
 <Object name="Box" type="Part::Box"/>
</Objects>
<ObjectData Count="2">
 <Object name="Prop"><Properties Count="3">
  <Property name="BaseWidth" type="App::PropertyLength" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="120"/></Property>
  <Property name="Extra" type="App::PropertyDistance" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="5"/></Property>
  <Property name="ShowHandles" type="App::PropertyBool" group="Handles" doc="" attr="0" ro="0" hide="0"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Box"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="125"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="2">
   <Expression path="Length" expression="Prop.BaseWidth + Prop.Extra"/>
   <Expression path="Width" expression="Prop.ShowHandles ? 10 mm : 5 mm"/>
  </ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "parameter.dependency-dropped"),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "feature.operand-not-transferred"),
        "{losses:?}"
    );
    let box_len = parameter(&ir, "fcstd:design:parameter#Box:Length");
    assert_eq!(
        neutral(box_len),
        (
            "$0 + $1".to_owned(),
            vec![
                "fcstd:design:parameter#Prop:BaseWidth".to_owned(),
                "fcstd:design:parameter#Prop:Extra".to_owned(),
            ]
        )
    );
}

#[test]
fn hiddenref_of_enumeration_string_has_text_kind() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1">
 <Object name="Sheet"><Properties Count="2">
  <Property name="Size" type="App::PropertyEnumeration" group="Size" doc="" attr="0" ro="0" hide="0">
   <Integer value="0" CustomEnum="true"/>
   <CustomEnumList count="2"><Enum value="Small"/><Enum value="Large"/></CustomEnumList>
  </Property>
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1">
   <Cell address="A2" content="=hiddenref(.Size.String)"/>
  </Cells></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    let cell = parameter(&ir, "fcstd:design:parameter#Sheet:cell:A2");
    assert_eq!(cell.kind, Some(ValueKind::Text));
    assert!(
        !charged(
            &losses,
            crate::loss::FreecadLossCode::ParameterKindUnread,
            "fcstd:design:parameter#Sheet:cell:A2"
        ),
        "{losses:?}"
    );
}

#[test]
fn labelled_sheet_alias_matching_a_unit_symbol_resolves_to_neutral_reference() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object name="Spreadsheet" type="Spreadsheet::Sheet"/>
 <Object name="Pad" type="PartDesign::Pad"/>
</Objects>
<ObjectData Count="2">
 <Object name="Spreadsheet"><Properties Count="2">
  <Property name="Label" type="App::PropertyString"><String value="Data"/></Property>
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1">
   <Cell address="L2" content="=30mm" alias="H"/>
  </Cells></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="Length" type="App::PropertyLength"><Float value="30"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1">
   <Expression path="Length" expression="&lt;&lt;Data&gt;&gt;.H"/>
  </ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    assert!(
        losses.iter().all(|loss| !matches!(
            loss.code.local_code(),
            "parameter.dependency-dropped" | "parameter.expression-disagrees"
        )),
        "{losses:?}"
    );
    let pad_len = parameter(&ir, "fcstd:design:parameter#Pad:Length");
    assert_eq!(
        neutral(pad_len),
        (
            "$0".to_owned(),
            vec!["fcstd:design:parameter#Spreadsheet:cell:L2".to_owned()]
        )
    );
}

#[test]
fn labelled_sheet_alias_matching_a_unit_symbol_reports_stale_disagreement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object name="Spreadsheet" type="Spreadsheet::Sheet"/>
 <Object name="Pad" type="PartDesign::Pad"/>
</Objects>
<ObjectData Count="2">
 <Object name="Spreadsheet"><Properties Count="2">
  <Property name="Label" type="App::PropertyString"><String value="Data"/></Property>
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1">
   <Cell address="L2" content="=40mm" alias="H"/>
  </Cells></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="Length" type="App::PropertyLength"><Float value="35"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1">
   <Expression path="Length" expression="&lt;&lt;Data&gt;&gt;.H"/>
  </ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    assert!(
        charged(
            &losses,
            crate::loss::FreecadLossCode::ParameterExpressionDisagrees,
            "fcstd:design:parameter#Pad:Length"
        ),
        "{losses:?}"
    );
    let pad_len = parameter(&ir, "fcstd:design:parameter#Pad:Length");
    let cadmpeg_ir::design::parameter::ParameterDefinition::Expression(
        cadmpeg_ir::design::expr::Expression::Source { unplaced, .. },
    ) = &pad_len.definition
    else {
        panic!("expected source expression, got {:?}", pad_len.definition);
    };
    assert_eq!(unplaced.len(), 1);
    assert_eq!(
        unplaced[0].target,
        cadmpeg_ir::design::dimension::RefTarget::Parameter(
            cadmpeg_ir::design::ids::ParameterId::mint(
                "fcstd:design:parameter#Spreadsheet:cell:L2"
            )
            .unwrap()
        )
    );
}

#[test]
fn a_varset_value_of_each_quantity_type_that_states_a_number_is_read() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="VarSet" type="App::VarSet"/></Objects>
<ObjectData Count="1">
 <Object name="VarSet"><Properties Count="6">
  <Property name="Feed" type="App::PropertySpeed" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="25"/></Property>
  <Property name="Weight" type="App::PropertyMass" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="3"/></Property>
  <Property name="Ratio" type="App::PropertyQuantity" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="1.5"/></Property>
  <Property name="Flux" type="App::PropertyHeatFlux" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="4"/></Property>
  <Property name="Spring" type="App::PropertyStiffness" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="5"/></Property>
  <Property name="Bed" type="App::PropertyStiffnessDensity" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="6"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let (ir, _) = decode_with_losses(document);
    for name in ["Feed", "Weight", "Ratio", "Flux", "Spring", "Bed"] {
        let read = parameter(&ir, &format!("fcstd:design:parameter#VarSet:{name}"));
        assert!(read.value.is_some(), "{name}: {read:?}");
    }
}

#[test]
fn a_varset_value_of_an_unsupported_quantity_dimension_emits_a_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="VarSet" type="App::VarSet"/></Objects>
<ObjectData Count="1">
 <Object name="VarSet"><Properties Count="1">
  <Property name="Temp" type="App::PropertyTemperature" group="Base" doc="" attr="0" ro="0" hide="0"><Float value="300"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let (ir, losses) = decode_with_losses(document);
    assert!(
        !ir.design
            .parameters
            .iter()
            .any(|parameter| parameter.id.as_str() == "fcstd:design:parameter#VarSet:Temp"),
        "{:?}",
        ir.design.parameters
    );
    assert!(
        losses.iter().any(|loss| {
            loss.code.local_code() == "feature.native-value-omitted"
                && loss.message.contains("Temp")
        }),
        "{losses:?}"
    );
}
