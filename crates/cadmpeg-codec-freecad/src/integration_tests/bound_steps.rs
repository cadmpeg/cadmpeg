// SPDX-License-Identifier: Apache-2.0
//! Attachment offsets and helix values that expressions bind.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::{FrameAxis, PostStep};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive, assert_valid_document, rewrite_entry};
use crate::FcstdCodec;

const EPS: f64 = 1.0e-9;

fn decode(bytes: Vec<u8>) -> DecodeResult {
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("document");
    assert_valid_document(result.ir());
    result
}

fn recipe(file: &str) -> DecodeResult {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/recipes")
        .join(format!("{file}.FCStd"));
    decode(std::fs::read(path).expect("CC0 recipe"))
}

fn parameter<'a>(ir: &'a CadIr, key: &str) -> &'a DesignParameter {
    let id = format!("fcstd:design:parameter#{key}");
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
        .unwrap_or_else(|| panic!("{id}"))
}

fn assert_number(parameter: &DesignParameter, expected: f64) {
    let Some(ParameterValue::Number(value)) = &parameter.value else {
        panic!("{parameter:?}")
    };
    assert!((value.get() - expected).abs() < EPS, "{parameter:?}");
}

/// The parameters that the neutral expression of `parameter` names.
fn references(parameter: &DesignParameter) -> Vec<String> {
    let wire = cadmpeg_core::serde_erase::json::to_value(&parameter.definition).unwrap();
    assert_eq!(wire["value"]["kind"], "neutral", "{wire}");
    wire["value"]["value"]["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| reference["target"]["value"].as_str().unwrap().to_owned())
        .collect()
}

fn messages(result: &DecodeResult, code: FreecadLossCode) -> Vec<&str> {
    let code = code.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|note| note.code == code)
        .map(|note| note.message.as_str())
        .collect()
}

/// No loss names a component of an attachment offset.
fn assert_offsets_held(result: &DecodeResult) {
    for note in &result.report().losses {
        assert!(!note.message.contains("AttachmentOffset"), "{note:?}");
    }
}

fn operation<'a>(ir: &'a CadIr, object: &str) -> &'a FeatureOperation {
    &ir.design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, object))
        .unwrap_or_else(|| panic!("{object}"))
        .definition
        .operation
}

/// The offset steps of the datum plane `object`.
fn plane_steps<'a>(ir: &'a CadIr, object: &str) -> &'a [PostStep] {
    let FeatureOperation::Datum(datum) = operation(ir, object) else {
        panic!("{object}: datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("{object}: plane")
    };
    &plane.after
}

/// The distance of the translation of `steps` along `axis`: the parameter it
/// names, or its number.
fn translation(steps: &[PostStep], axis: FrameAxis) -> Result<&ParameterId, f64> {
    let distance = steps
        .iter()
        .find_map(|step| match step {
            PostStep::Translate {
                axis: along,
                distance,
            } if *along == axis => Some(distance),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{steps:?}"));
    match distance {
        Dimension::Parameter(id) => Ok(id),
        Dimension::Literal(value) => Err(value.get()),
        Dimension::Negated(_) => panic!("{steps:?}"),
    }
}

/// F16d binds the Y offset of its datum plane to half a sketch dimension and
/// stores a turn of 30 degrees about X that no expression binds.
#[test]
fn a_bound_offset_of_a_datum_plane_names_its_parameter() {
    let result = recipe("1.1.4-F16d");
    let ir = result.ir();
    let y = parameter(ir, "DatumPlane:AttachmentOffset.Base.y");
    assert_number(y, 15.0);
    let [height]: [String; 1] = references(y).try_into().unwrap();
    let height = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == height)
        .unwrap();
    assert_eq!(height.name.as_ref().unwrap().as_str(), "height");
    assert_number(height, 30.0);
    let steps = plane_steps(ir, "DatumPlane");
    assert_eq!(translation(steps, FrameAxis::Y), Ok(&y.id));
    assert_eq!(translation(steps, FrameAxis::X), Err(0.0));
    assert_eq!(translation(steps, FrameAxis::Z), Err(0.0));
    let turn = steps.iter().find_map(|step| match step {
        PostStep::Rotate {
            axis: FrameAxis::X,
            angle: Dimension::Literal(angle),
        } => Some(angle.get()),
        _ => None,
    });
    assert!((turn.unwrap() - 30.0_f64.to_radians()).abs() < EPS);
    assert!(messages(&result, FreecadLossCode::ParameterBindingUnheld).is_empty());
    assert_offsets_held(&result);
}

/// F13b binds the height, pitch, and hand of a coil and the turn of its
/// section to spreadsheet cells.
#[test]
fn a_coil_names_the_parameters_of_its_height_pitch_and_hand() {
    let result = recipe("1.1.4-F13b");
    let ir = result.ir();
    let height = parameter(ir, "AdditiveHelix:Height");
    let pitch = parameter(ir, "AdditiveHelix:Pitch");
    assert_number(height, 20.0);
    assert_number(pitch, 5.0);
    let cell = |address: &str| format!("fcstd:design:parameter#CoilParameters:cell:{address}");
    assert_eq!(references(height), [cell("B1"), cell("B3")]);
    assert_eq!(references(pitch), [cell("B1")]);
    let FeatureOperation::HelicalSweep(sweep) = operation(ir, "AdditiveHelix") else {
        panic!("helical sweep")
    };
    let HelixShape::Helix {
        law:
            Some(HelixLaw::PitchHeight {
                pitch: Some(Dimension::Parameter(stated_pitch)),
                height: Some(Dimension::Parameter(stated_height)),
            }),
        taper: None,
    } = &sweep.helix.shape
    else {
        panic!("{:?}", sweep.helix.shape)
    };
    assert_eq!(stated_pitch, &pitch.id);
    assert_eq!(stated_height, &height.id);
    let hand = parameter(ir, "AdditiveHelix:LeftHanded:hand");
    assert_eq!(hand.value, Some(ParameterValue::Text("left".to_owned())));
    assert_eq!(
        references(hand),
        ["fcstd:design:parameter#AdditiveHelix:LeftHanded"]
    );
    assert_eq!(
        sweep.helix.hand,
        Some(Dimension::Parameter(hand.id.clone()))
    );

    let turn = parameter(ir, "Sketch:AttachmentOffset.Rotation.Angle");
    assert_number(turn, -(5.0 / (20.0 * std::f64::consts::PI)).atan());
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch")
    };
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch")
    };
    assert!(plane.after.iter().any(|step| matches!(
        step,
        PostStep::Rotate { axis: FrameAxis::X, angle: Dimension::Parameter(id) } if *id == turn.id
    )));

    assert!(messages(&result, FreecadLossCode::ParameterBindingUnheld).is_empty());
    assert_offsets_held(&result);
}

/// A plane is offset by half a sketch dimension, which a cell sets.
#[test]
fn a_bound_offset_follows_a_sketch_dimension_to_a_cell() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Plane" type="PartDesign::Plane"/></Objects>
<ObjectData Count="3">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" alias="depth" content="=30 mm"/></Cells></Property></Properties></Object>
<Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="30" EndY="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Name="height" Type="6" First="0" FirstPos="1" Second="0" SecondPos="2" Value="30"/></ConstraintList></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".Constraints.height" expression="Sheet.depth"/></ExpressionEngine></Property>
</Properties></Object>
<Object name="Plane"><Properties Count="5">
<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Sketch" sub=""/></LinkSubList></Property>
<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>
<Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="2" Py="0" Pz="-15" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="2" Py="0" Pz="-15" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path=".AttachmentOffset.Base.z" expression="-Sketch.Constraints.height / 2"/></ExpressionEngine></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let result = decode(archive(document));
    let ir = result.ir();
    let offset = parameter(ir, "Plane:AttachmentOffset.Base.z");
    let height = parameter(ir, "Sketch:constraint:1");
    let cell = parameter(ir, "Sheet:cell:A1");
    assert_number(offset, -15.0);
    assert_number(height, 30.0);
    assert_number(cell, 30.0);
    assert_eq!(references(offset), [height.id.as_str()]);
    assert_eq!(references(height), [cell.id.as_str()]);
    let steps = plane_steps(ir, "Plane");
    assert_eq!(translation(steps, FrameAxis::Z), Ok(&offset.id));
    assert_eq!(translation(steps, FrameAxis::X), Err(2.0));
    assert!(messages(&result, FreecadLossCode::ParameterBindingUnheld).is_empty());
    assert_offsets_held(&result);
}

/// Asserts that the operation of `object` holds the option `key` of its field
/// `options` as the parameter `id`.
fn assert_option_names(ir: &CadIr, object: &str, [options, key]: [&str; 2], id: &ParameterId) {
    let wire = cadmpeg_core::serde_erase::json::to_value(operation(ir, object)).unwrap();
    let option = &wire["value"][options][key];
    assert_eq!(option["kind"], "real", "{wire}");
    assert_eq!(option["value"]["kind"], "parameter", "{wire}");
    assert_eq!(option["value"]["value"], id.as_str(), "{wire}");
}

/// The segment length of a Part helix is a number of turns, and the tolerance
/// of a coil is a plain number.
#[test]
fn a_bound_helix_setting_is_a_plain_number_that_the_operation_names() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Coil" type="PartDesign::AdditiveHelix"/><Object name="Curve" type="Part::Helix"/></Objects>
<ObjectData Count="3">
<Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomCircle"><Circle CenterX="10" CenterY="0" CenterZ="0" NormalX="0" NormalY="0" NormalZ="1" Radius="1"/></Geometry></GeometryList></Property>
</Properties></Object>
<Object name="Coil"><Properties Count="10">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="0"/></Property>
<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property>
<Property name="Pitch" type="App::PropertyLength"><Float value="4"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
<Property name="Turns" type="App::PropertyFloatConstraint"><Float value="2.5"/></Property>
<Property name="Growth" type="App::PropertyDistance"><Float value="0"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="0"/></Property>
<Property name="Tolerance" type="App::PropertyFloatConstraint"><Float value="0.25"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Tolerance" expression="1 / 4"/></ExpressionEngine></Property>
</Properties></Object>
<Object name="Curve"><Properties Count="5">
<Property name="Pitch" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
<Property name="Radius" type="App::PropertyLength"><Float value="3"/></Property>
<Property name="SegmentLength" type="App::PropertyQuantityConstraint"><Float value="0.5"/></Property>
<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="SegmentLength" expression="1 / 2"/></ExpressionEngine></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let result = decode(archive(document));
    let ir = result.ir();
    for (object, name, value, options) in [
        ("Coil", "Tolerance", 0.25, "source_settings"),
        ("Curve", "SegmentLength", 0.5, "native_options"),
    ] {
        let bound = parameter(ir, &format!("{object}:{name}"));
        assert_number(bound, value);
        assert_eq!(
            bound.kind,
            Some(ValueKind::Quantity(Quantity::REAL)),
            "{bound:?}"
        );
        let key = format!("fcstd:{name}");
        assert_option_names(ir, object, [options, &key], &bound.id);
    }
    assert!(messages(&result, FreecadLossCode::ParameterBindingUnheld).is_empty());
}

/// A setting that no expression binds has no parameter.
#[test]
fn a_literal_helix_tolerance_has_no_parameter() {
    let result = recipe("1.1.4-F13b");
    assert!(
        result
            .ir()
            .design
            .parameters
            .iter()
            .all(|parameter| parameter.id.as_str()
                != "fcstd:design:parameter#AdditiveHelix:Tolerance")
    );
}

/// The rotation about the axis `x`, `y`, `z` by `angle`.
fn rotation([x, y, z]: [f64; 3], angle: f64) -> Transform {
    let length = (x * x + y * y + z * z).sqrt();
    let (sine, cosine) = (angle / 2.0).portable_sin_cos();
    let part = sine / length;
    crate::placement::placement_components(&[0.0, 0.0, 0.0, x * part, y * part, z * part, cosine])
        .expect("a rotation")
        .transform()
}

/// FreeCAD stores the bound angle as it is, about the axis the offset had
/// before. The steps of each plane, with the value of the parameter that they
/// name, give the rotation about that axis.
#[test]
fn a_bound_offset_angle_turns_about_each_stored_axis() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/turned_offsets.FCStd");
    let result = decode(std::fs::read(path).expect("CC0 fixture"));
    let ir = result.ir();
    for (axis, stored, named) in [
        ("AlongZ", [0.0, 0.0, 1.0], FrameAxis::Z),
        ("AgainstZ", [0.0, 0.0, -1.0], FrameAxis::Z),
        ("AgainstX", [-1.0, 0.0, 0.0], FrameAxis::X),
        ("Tilted", [1.0, 2.0, 3.0], FrameAxis::Z),
    ] {
        for (suffix, degrees) in [("30", 30.0_f64), ("Minus30", -30.0), ("200", 200.0)] {
            let object = format!("{axis}{suffix}");
            let bound = parameter(ir, &format!("{object}:AttachmentOffset.Rotation.Angle"));
            assert_number(bound, degrees.to_radians());
            let mut names = 0;
            let mut turned = Transform::identity();
            for step in plane_steps(ir, &object) {
                let step = match step {
                    PostStep::Fixed(step) => *step,
                    PostStep::Rotate { axis, angle } => {
                        let angle = match angle {
                            Dimension::Literal(angle) => angle.get(),
                            Dimension::Parameter(id) | Dimension::Negated(id) => {
                                assert_eq!((id, *axis), (&bound.id, named), "{object}");
                                names += 1;
                                if matches!(angle, Dimension::Negated(_)) {
                                    -degrees.to_radians()
                                } else {
                                    degrees.to_radians()
                                }
                            }
                        };
                        let axis = match axis {
                            FrameAxis::X => [1.0, 0.0, 0.0],
                            FrameAxis::Y => [0.0, 1.0, 0.0],
                            FrameAxis::Z => [0.0, 0.0, 1.0],
                        };
                        rotation(axis, angle)
                    }
                    PostStep::Translate { .. } => continue,
                    step => panic!("{object}: {step:?}"),
                };
                turned = turned.compose(step).expect("a rotation");
            }
            assert_eq!(names, 1, "{object}");
            let expected = rotation(stored, degrees.to_radians()).rows();
            for (found, expected) in turned
                .rows()
                .iter()
                .flatten()
                .zip(expected.iter().flatten())
            {
                assert!((found - expected).abs() < EPS, "{object}: {turned:?}");
            }
        }
    }
    let segment = parameter(ir, "Helix:SegmentLength");
    assert_number(segment, 0.5);
    assert!(messages(&result, FreecadLossCode::ParameterBindingUnheld).is_empty());
    assert_offsets_held(&result);
}

/// Each offset of 30 degrees here stores an angle of 45 degrees beside the
/// quaternion of 30.
#[test]
fn a_bound_offset_angle_that_is_not_the_stored_rotation_is_charged() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/turned_offsets.FCStd");
    let file = std::fs::read(path).expect("CC0 fixture");
    let result = decode(rewrite_entry(&file, "Document.xml", |document| {
        let document = std::str::from_utf8(document).expect("UTF-8 document");
        assert!(document.contains(r#"A="0.5235987755982988""#));
        document
            .replace(r#"A="0.5235987755982988""#, r#"A="0.7853981633974483""#)
            .into_bytes()
    }));
    let charged = messages(&result, FreecadLossCode::FeatureOperandNotTransferred);
    let of = |object: &str| {
        charged.iter().any(|message| {
            message.contains(object) && message.contains("AttachmentOffset.Rotation.Angle")
        })
    };
    for axis in ["AlongZ", "AgainstZ", "AgainstX", "Tilted"] {
        assert!(of(&format!("{axis}30")), "{axis}: {charged:?}");
        assert!(!of(&format!("{axis}200")), "{axis}: {charged:?}");
    }
}
