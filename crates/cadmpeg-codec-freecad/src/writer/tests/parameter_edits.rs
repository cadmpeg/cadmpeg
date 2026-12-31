// SPDX-License-Identifier: Apache-2.0
//! Parameter edits that a write puts into the retained `Document.xml`.

use std::io::Cursor;

use cadmpeg_check::edit::Editor;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{self, Expression, Neutral};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::report::export::{ExportReport, WritePath};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, DecodeResult};

use super::patching::export_messages;
use crate::native::{ObjectRecord, PropertyRecord};
use crate::test_support::native_arena;
use crate::test_support::test_archive::archive;
use crate::FcstdCodec;

const DOCUMENT: &str = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="Spreadsheet::Sheet" name="Sheet" id="1"/><Object type="Part::Cylinder" name="Rod" id="2"/><Object type="Part::Box" name="Box" id="3"/><Object type="Sketcher::SketchObject" name="Sketch" id="4"/></Objects><ObjectData Count="4">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="2" xlink="1"><XLinks count="0"/><Cell address="A1" alias="width" content="=5 mm"/><Cell address="A2" content="=A1 * 2"/></Cells></Property></Properties></Object>
<Object name="Rod"><Properties Count="3"><Property name="Radius" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property></Properties></Object>
<Object name="Box"><Properties Count="4"><Property name="Length" type="App::PropertyLength"><Float value="3"/></Property><Property name="Width" type="App::PropertyLength"><Float value="5"/></Property><Property name="Height" type="App::PropertyLength"><Float value="4"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Width" expression="Sheet.width"/></ExpressionEngine></Property></Properties></Object>
<Object name="Sketch"><Properties Count="2"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomCircle" id="1"><Circle CenterX="0" CenterY="0" CenterZ="0" NormalX="0" NormalY="0" NormalZ="1" AngleXU="0" Radius="6"/><Construction value="0"/></Geometry></GeometryList></Property><Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Name="rim" Type="11" Value="6" First="0" FirstPos="0" Second="-2000" SecondPos="0" Third="-2000" ThirdPos="0"/></ConstraintList></Property></Properties></Object>
</ObjectData></Document>"#;

fn decode(bytes: Vec<u8>) -> DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn parameter<'ir>(ir: &'ir CadIr, name: &str) -> &'ir DesignParameter {
    let parameters = ir.design.parameters.iter();
    parameters
        .clone()
        .find(|parameter| parameter.id.as_str().ends_with(name))
        .unwrap_or_else(|| {
            panic!(
                "{name}: {:?}",
                parameters.map(|it| &it.id).collect::<Vec<_>>()
            )
        })
}

/// Gives a parameter the expression `text`, in which `$0` is `reads`.
fn set(ir: &mut CadIr, name: &str, text: &str, reads: Option<&str>) {
    let id = parameter(ir, name).id.clone();
    let reads = reads
        .map(|read| ParameterRef::new(RefTarget::Parameter(parameter(ir, read).id.clone())))
        .into_iter()
        .collect::<Vec<_>>();
    let tree = expr::parse(text, &reads, &[]).expect("expression");
    Editor::new(ir, &Strictness::default())
        .expect("the document validates")
        .set_parameter_expression(&id, Expression::Neutral(Neutral(tree)))
        .expect("the edit applies");
}

fn write(ir: &CadIr, source: &DecodeResult) -> (ExportReport, DecodeResult) {
    let mut bytes = Vec::new();
    let input = EncodeInput::new(ir, Some(source.source_fidelity()));
    let report = FcstdCodec
        .plan(input)
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("the document is written");
    (report, decode(bytes))
}

fn attribute(ir: &CadIr, (owner, property, tag, name): (&str, &str, &str, &str)) -> String {
    native_arena::<PropertyRecord>(ir, "properties")
        .iter()
        .find(|it| it.owner.ends_with(owner) && it.name == property)
        .and_then(|it| it.values().iter().rfind(|value| value.tag == tag))
        .and_then(|value| value.attributes.get(name))
        .expect("attribute")
        .clone()
}

#[test]
fn a_parameter_edit_is_written_where_the_document_stores_the_parameter() {
    let source = decode(archive(DOCUMENT));
    for (name, text, reads, place, written) in [
        (
            "Rod:Height",
            "12.5[mm]",
            None,
            ("Rod", "Height", "Float", "value"),
            "12.5",
        ),
        (
            "Rod:Angle",
            "45[deg]",
            None,
            ("Rod", "Angle", "Float", "value"),
            "45",
        ),
        (
            "Sheet:cell:A2",
            "$0 * 3",
            Some("Sheet:cell:A1"),
            ("Sheet", "cells", "Cell", "content"),
            "=(A1 * 3)",
        ),
        (
            "Box:Width",
            "$0 + 1[mm]",
            Some("Sketch:constraint:1"),
            ("Box", "ExpressionEngine", "Expression", "expression"),
            "(Sketch.Constraints.rim + 1 mm)",
        ),
        (
            "Sketch:constraint:1",
            "7[mm]",
            None,
            ("Sketch", "Constraints", "Constrain", "Value"),
            "7",
        ),
    ] {
        let mut edited = source.ir().clone();
        set(&mut edited, name, text, reads);
        let (report, output) = write(&edited, &source);
        assert!(
            matches!(report.write_path(), WritePath::Patched { .. }),
            "{name}"
        );
        assert_eq!(
            export_messages(&report, "edit.dropped"),
            Vec::<&str>::new(),
            "{name}"
        );
        assert_eq!(attribute(output.ir(), place), written, "{name}");
        let stored = &source.ir().design.parameters;
        for ((after, now), before) in output
            .ir()
            .design
            .parameters
            .iter()
            .zip(&edited.design.parameters)
            .zip(stored)
        {
            assert_eq!(after.id, now.id);
            assert_eq!(after.definition, now.definition, "{name}: {}", now.id);
            if before.value.is_some() {
                assert_eq!(after.value, now.value, "{name}: {}", now.id);
            }
        }
        let touched = native_arena::<ObjectRecord>(output.ir(), "objects")
            .iter()
            .any(|object| object.name() == place.0 && object.attributes.contains_key("Touched"));
        assert!(touched, "{name}");
    }
}

#[test]
fn an_edit_of_a_decoded_document_ends_the_replay_of_its_source() {
    let decoded = decode(archive(DOCUMENT));
    let mut edited = decoded.ir().clone();
    set(&mut edited, "Rod:Height", "12.5[mm]", None);
    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(&edited, Some(decoded.source_fidelity())).unedited())
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("the document is written");
    let height = ("Rod", "Height", "Float", "value");
    assert_eq!(attribute(decode(bytes).ir(), height), "12.5");
}

#[test]
fn an_edit_without_a_form_is_named_and_the_other_edits_are_written() {
    let source = decode(archive(DOCUMENT));
    let mut edited = source.ir().clone();
    set(&mut edited, "Rod:Height", "12[mm]", None);
    set(&mut edited, "Box:Length", "$0 * 2", Some("Sheet:cell:A1"));
    let (report, output) = write(&edited, &source);
    let dropped = export_messages(&report, "edit.dropped");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(dropped[0].contains(parameter(&edited, "Box:Length").id.as_str()));
    assert!(!dropped[0].contains(parameter(&edited, "Rod:Height").id.as_str()));
    let place = |object, property| (object, property, "Float", "value");
    assert_eq!(attribute(output.ir(), place("Rod", "Height")), "12");
    assert_eq!(attribute(output.ir(), place("Box", "Length")), "3");
}

#[test]
fn an_edit_outside_the_design_names_the_document_beside_a_written_parameter() {
    let source = decode(archive(DOCUMENT));
    let mut edited = source.ir().clone();
    set(&mut edited, "Rod:Radius", "3[mm]", None);
    edited.source.as_mut().expect("source").attributes.insert(
        cadmpeg_core::nonblank_literal!("edited_after_decode"),
        "1".to_owned(),
    );
    let (report, output) = write(&edited, &source);
    let dropped = export_messages(&report, "edit.dropped");
    let document = crate::native::native_id("document", "0");
    assert!(
        matches!(dropped.as_slice(), [message] if message.contains(document.as_str())),
        "{dropped:?}"
    );
    let radius = ("Rod", "Radius", "Float", "value");
    assert_eq!(attribute(output.ir(), radius), "3");
}
