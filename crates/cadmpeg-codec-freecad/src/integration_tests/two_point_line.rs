// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::{
    ConstructionInput, FrameAxis, InputRole, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};

use crate::loss::FreecadLossCode;
use crate::test_support::feature_of;
use crate::test_support::test_archive::assert_valid_document;
use crate::test_support::two_point_line::{
    assert_supported, coincident_picks, constructions, decode_document, document, document_xml,
    two_bodies_document, LINE_SHAPE,
};

const EPS_DIRECTION: f64 = 1.0e-12;

#[test]
fn two_point_line_on_an_origin_axis_needs_no_shape() {
    let xml = document_xml(r#"<Link obj="Y_Axis" sub=""/>"#)
        .replace(r#"Py="0" Pz="0" Q0="0""#, r#"Py="25" Pz="0" Q0="0""#)
        .replace(
            r#"Py="0" Pz="0" Q0="-0.707"#,
            r#"Py="0" Pz="-25" Q0="-0.707"#,
        );
    let decoded = decode_document(&xml, LINE_SHAPE);
    let ir = decoded.ir();
    assert_valid_document(ir);
    let (axis, frame) = constructions(ir);
    for (inputs, subject) in [
        (&axis.inputs, Subject::Whole),
        (&frame.inputs, Subject::ZAxis),
    ] {
        let picks = coincident_picks(inputs, subject);
        assert_eq!(picks.len(), 1);
        assert_eq!(
            picks[0].target,
            PickTarget::Principal {
                entity: PrincipalEntity::YAxis,
                container: None,
            }
        );
    }
    for after in [&axis.after, &frame.after] {
        assert!(matches!(
            after.as_slice(),
            [PostStep::Translate {
                axis: FrameAxis::Y,
                ..
            }]
        ));
    }
    let axis = axis.resolved.as_ref().unwrap();
    let frame = frame.resolved.as_ref().unwrap();
    assert!(axis.origin.as_raw().x.abs() < EPS_DIRECTION);
    assert!((axis.origin.as_raw().z + 25.0).abs() < EPS_DIRECTION);
    assert!((axis.direction.as_raw().y - 1.0).abs() < EPS_DIRECTION);
    assert!(frame.origin.as_raw().x.abs() < EPS_DIRECTION);
    assert!((frame.origin.as_raw().z + 25.0).abs() < EPS_DIRECTION);
    assert!((frame.z_axis.as_raw().y - 1.0).abs() < EPS_DIRECTION);
    assert_supported(&decoded);
}

#[test]
fn two_point_line_on_a_straight_edge_is_coincident_with_the_edge() {
    let decoded = document(r#"<Link obj="Base" sub="Edge1"/>"#, LINE_SHAPE);
    let ir = decoded.ir();
    assert_valid_document(ir);
    let (axis, frame) = constructions(ir);
    for (inputs, subject) in [
        (&axis.inputs, Subject::Whole),
        (&frame.inputs, Subject::ZAxis),
    ] {
        let picks = coincident_picks(inputs, subject);
        assert_eq!(picks.len(), 1);
        assert!(matches!(
            &picks[0].target,
            PickTarget::Native { within: Some(_) }
        ));
        assert_eq!(
            picks[0].native.as_ref().unwrap().value,
            NativeNameValue::Text(cadmpeg_core::nonblank_literal!("Edge1"))
        );
    }
    assert!(axis.after.is_empty());
    assert!(frame.after.is_empty());
    let axis = axis.resolved.as_ref().unwrap();
    let frame = frame.resolved.as_ref().unwrap();
    assert!(axis.origin.as_raw().x.abs() < EPS_DIRECTION);
    assert!(axis.origin.as_raw().z.abs() < EPS_DIRECTION);
    assert!((axis.direction.as_raw().y - 1.0).abs() < EPS_DIRECTION);
    assert!(frame.origin.as_raw().x.abs() < EPS_DIRECTION);
    assert!(frame.origin.as_raw().z.abs() < EPS_DIRECTION);
    assert!((frame.z_axis.as_raw().y - 1.0).abs() < EPS_DIRECTION);
    assert_supported(&decoded);
}

#[test]
fn two_point_line_through_two_vertices_has_one_input_per_point() {
    let decoded = document(
        r#"<Link obj="Base" sub="Vertex1"/><Link obj="Base" sub="Vertex2"/>"#,
        LINE_SHAPE,
    );
    let ir = decoded.ir();
    assert_valid_document(ir);
    let (axis, frame) = constructions(ir);
    for (inputs, subject) in [
        (&axis.inputs, Subject::Whole),
        (&frame.inputs, Subject::ZAxis),
    ] {
        let picks = coincident_picks(inputs, subject);
        assert_eq!(picks.len(), 2);
        for (pick, name) in picks.iter().zip(["Vertex1", "Vertex2"]) {
            let NativeNameValue::Text(actual) = &pick.native.as_ref().unwrap().value else {
                panic!("vertex name");
            };
            assert_eq!(actual.as_str(), name);
        }
    }
    let axis = axis.resolved.as_ref().unwrap();
    let frame = frame.resolved.as_ref().unwrap();
    assert!(axis.origin.as_raw().x.abs() < EPS_DIRECTION);
    assert!(axis.origin.as_raw().z.abs() < EPS_DIRECTION);
    assert!((axis.direction.as_raw().y - 1.0).abs() < EPS_DIRECTION);
    assert!(frame.origin.as_raw().x.abs() < EPS_DIRECTION);
    assert!(frame.origin.as_raw().z.abs() < EPS_DIRECTION);
    assert!((frame.z_axis.as_raw().y - 1.0).abs() < EPS_DIRECTION);
    assert_supported(&decoded);
}

#[test]
fn two_point_line_keeps_unread_roles_for_unsupported_references() {
    let arc = LINE_SHAPE
        .replace("1 0 0 0 0 1 0\n", "2 0 0 0 0 0 1 1 0 0 0 1 0 1\n")
        .replace("Ve 0.001 0 0 0", "Ve 0.001 1 0 0")
        .replace("0 0 1 0 1001000 +3", "0 0 1.5707963267948966 0 1001000 +3");
    for (links, shape) in [
        (r#"<Link obj="Base" sub="Edge1"/>"#, arc.as_str()),
        (
            r#"<Link obj="Base" sub="Vertex1"/><Link obj="Base" sub="Vertex2"/><Link obj="Base" sub="Edge1"/>"#,
            LINE_SHAPE,
        ),
        (r#"<Link obj="Base" sub="Edge99"/>"#, LINE_SHAPE),
        (r#"<Link obj="Base" sub=""/>"#, LINE_SHAPE),
        (r#"<Link obj="Base" sub="Vertex1"/>"#, LINE_SHAPE),
        (
            r#"<Link obj="Base" sub="Vertex1"/><Link obj="Base" sub="Edge1"/>"#,
            LINE_SHAPE,
        ),
        (
            r#"<Link obj="Base" sub="Vertex1"/><Link obj="Base" sub="Vertex99"/>"#,
            LINE_SHAPE,
        ),
        (r#"<Link obj="Missing" sub="Edge1"/>"#, LINE_SHAPE),
    ] {
        let decoded = document(links, shape);
        assert_valid_document(decoded.ir());
        let (axis, frame) = constructions(decoded.ir());
        for inputs in [&axis.inputs, &frame.inputs] {
            assert_eq!(inputs.len(), 1, "{links}");
            assert!(inputs[0].role.is_none(), "{links}");
        }
        for code in [
            FreecadLossCode::FeatureOperandNotTransferred,
            FreecadLossCode::DesignSketchSupportUnread,
        ] {
            assert!(
                decoded
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code == code.note("").code),
                "{links}: {code:?}"
            );
        }
    }
}

#[test]
fn a_zero_offset_axis_datum_keeps_its_pick_without_restating_the_principal() {
    let decoded = document(r#"<Link obj="Y_Axis" sub=""/>"#, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let (axis, frame) = constructions(decoded.ir());
    assert_eq!(axis.inputs.len(), 1);
    assert!(axis.inputs[0].role.is_none());
    assert_eq!(axis.inputs[0].reference, frame.inputs[0].reference);
    assert!(axis.after.is_empty());
    assert!(frame.after.is_empty());
    assert_eq!(
        coincident_picks(&frame.inputs, Subject::ZAxis)[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::YAxis,
            container: None
        }
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::FeatureOperandNotTransferred.note("").code));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::DesignSketchSupportUnread.note("").code));
}

#[test]
fn a_frame_must_lie_on_the_support_and_point_along_it() {
    let xml = document_xml(r#"<Link obj="Base" sub="Edge1"/>"#);
    for changed in [
        xml.replace(
            r#"Px="0" Py="0" Pz="0" Q0="-0.707"#,
            r#"Px="1" Py="0" Pz="0" Q0="-0.707"#,
        ),
        xml.replace(
            r#"Q0="-0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476""#,
            r#"Q0="0" Q1="0" Q2="0" Q3="1""#,
        ),
        xml.replace(
            r#"Px="0" Py="0" Pz="0" Q0="-0.707"#,
            r#"Px="0.00001" Py="0" Pz="0" Q0="-0.707"#,
        ),
    ] {
        let decoded = decode_document(&changed, LINE_SHAPE);
        assert_valid_document(decoded.ir());
        let (axis, frame) = constructions(decoded.ir());
        assert!(axis.inputs[0].role.is_none());
        assert!(frame.inputs[0].role.is_none());
        for code in [
            FreecadLossCode::FeatureOperandNotTransferred,
            FreecadLossCode::DesignSketchSupportUnread,
        ] {
            assert!(decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.note("").code));
        }
    }
    let within = xml.replace(
        r#"Px="0" Py="0" Pz="0" Q0="-0.707"#,
        r#"Px="0.0000005" Py="0" Pz="0" Q0="-0.707"#,
    );
    let decoded = decode_document(&within, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let (axis, frame) = constructions(decoded.ir());
    coincident_picks(&axis.inputs, Subject::Whole);
    coincident_picks(&frame.inputs, Subject::ZAxis);
    assert_supported(&decoded);
}

#[test]
fn a_whole_datum_line_supplies_its_placed_z_axis() {
    let xml = document_xml(r#"<Link obj="Reference" sub=""/>"#)
        .replace(r#"<Objects Count="5">"#, r#"<Objects Count="6"><Object type="PartDesign::Line" name="Reference"/>"#)
        .replace(r#"<ObjectData Count="5">"#, r#"<ObjectData Count="6">
<Object name="Reference"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="-0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476"/></Property></Properties></Object>"#);
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let (axis, frame) = constructions(decoded.ir());
    for (inputs, subject) in [
        (&axis.inputs, Subject::Whole),
        (&frame.inputs, Subject::ZAxis),
    ] {
        assert_eq!(
            coincident_picks(inputs, subject)[0].target,
            PickTarget::Datum {
                feature: feature_of(decoded.ir(), "Reference").id.clone(),
                part: None
            }
        );
    }
    assert_supported(&decoded);
}

#[test]
fn map_reversed_is_a_step_after_the_line_attachment() {
    let xml = document_xml(r#"<Link obj="Base" sub="Edge1"/>"#)
        .replace(r#"<Properties Count="4">"#, r#"<Properties Count="5"><Property name="MapReversed" type="App::PropertyBool"><Bool value="true"/></Property>"#)
        .replace(r#"<Properties Count="5"><Property name="MapMode""#, r#"<Properties Count="6"><Property name="MapReversed" type="App::PropertyBool"><Bool value="true"/></Property><Property name="MapMode""#);
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let (axis, frame) = constructions(decoded.ir());
    for (inputs, after, subject) in [
        (&axis.inputs, &axis.after, Subject::Whole),
        (&frame.inputs, &frame.after, Subject::ZAxis),
    ] {
        coincident_picks(inputs, subject);
        assert!(matches!(after.as_slice(), [PostStep::Flip(_)]));
    }
    assert_supported(&decoded);
}

#[test]
fn a_flatface_plane_beside_a_sketch_does_not_restate_the_principal_plane() {
    let xml = document_xml(r#"<Link obj="Y_Axis" sub=""/>"#)
        .replace("Y_Axis", "XY_Plane")
        .replace("App::Line", "App::Plane")
        .replace("PartDesign::Line", "PartDesign::Plane")
        .replace(r#"<Integer value="29"/>"#, r#"<Integer value="5"/>"#)
        .replace(
            r#"Q0="-0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476""#,
            r#"Q0="0" Q1="0" Q2="0" Q3="1""#,
        );
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let ir = decoded.ir();
    let FeatureOperation::Datum(datum) = &feature_of(ir, "Datum").definition.operation else {
        panic!("datum");
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane");
    };
    let SketchPlane::Placed(frame) = &ir.design.sketches[0].plane else {
        panic!("frame");
    };
    assert!(plane.inputs[0].role.is_none());
    assert!(plane.after.is_empty());
    assert_eq!(
        coincident_picks(&frame.inputs, Subject::Whole)[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::XyPlane,
            container: None
        }
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::FeatureOperandNotTransferred.note("").code));

    let mut former = ir.clone();
    let feature = former
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == feature_of(ir, "Datum").id)
        .unwrap();
    let FeatureOperation::Datum(datum) = &mut feature.definition.operation else {
        panic!("datum");
    };
    let DatumElement::Plane(plane) = &mut datum.element else {
        panic!("plane");
    };
    plane.inputs[0].role = Some(InputRole {
        subject: Subject::Whole,
        relation: Relation::Coincident,
    });
    let validation = cadmpeg_check::validate::validate_neutral(&former).expect("validation");
    assert!(validation.findings.iter().any(
        |finding| finding.rule.as_str() == "design.pick-names-principal-datum-feature-restates"
    ));
}

#[test]
fn each_body_axis_uses_its_own_principal_frame() {
    let decoded = decode_document(&two_bodies_document(), LINE_SHAPE);
    assert_valid_document(decoded.ir());
    for sketch in &decoded.ir().design.sketches {
        let SketchPlane::Placed(frame) = &sketch.plane else {
            panic!("sketch frame");
        };
        let picks = coincident_picks(&frame.inputs, Subject::ZAxis);
        let PickTarget::Principal {
            entity,
            container: Some(container),
        } = &picks[0].target
        else {
            panic!("body axis");
        };
        assert_eq!(*entity, PrincipalEntity::YAxis);
        let expected = if sketch.owner == feature_of(decoded.ir(), "Sketch").id {
            "fcstd:design:container#Body"
        } else {
            "fcstd:design:container#Body2"
        };
        assert_eq!(container.as_str(), expected);
    }
    assert_eq!(decoded.ir().design.sketches.len(), 2);
    for name in ["Datum", "Datum2"] {
        let FeatureOperation::Datum(datum) = &feature_of(decoded.ir(), name).definition.operation
        else {
            panic!("datum");
        };
        let DatumElement::Axis(axis) = &datum.element else {
            panic!("axis");
        };
        assert!(axis.inputs[0].role.is_none());
    }
}

#[test]
fn a_reference_in_another_body_must_agree_in_the_owners_frames() {
    let xml = two_bodies_document().replace(r#"obj="Y_Axis2""#, r#"obj="Y_Axis""#);
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let sketch = decoded
        .ir()
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.owner == feature_of(decoded.ir(), "Sketch2").id)
        .unwrap();
    let SketchPlane::Placed(frame) = &sketch.plane else {
        panic!("frame");
    };
    assert!(frame.inputs[0].role.is_none());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::DesignSketchSupportUnread.note("").code));
}

#[test]
fn an_unreadable_owner_placement_states_no_role() {
    let xml = two_bodies_document().replace(r#"Px="100""#, r#"Px="unread""#);
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let sketch = decoded
        .ir()
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.owner == feature_of(decoded.ir(), "Sketch").id)
        .unwrap();
    let SketchPlane::Placed(frame) = &sketch.plane else {
        panic!("frame");
    };
    assert!(frame.inputs[0].role.is_none());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::DesignSketchSupportUnread.note("").code));
}

#[test]
fn a_datum_plane_states_no_role_for_the_line_of_its_z_axis() {
    let xml = document_xml(r#"<Link obj="Base" sub="Edge1"/>"#)
        .replace("PartDesign::Line", "PartDesign::Plane");
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let FeatureOperation::Datum(datum) = &feature_of(decoded.ir(), "Datum").definition.operation
    else {
        panic!("datum");
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("plane");
    };
    assert_eq!(plane.inputs.len(), 1);
    assert!(plane.inputs[0].role.is_none());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::FeatureOperandNotTransferred.note("").code));
}

fn datum_inputs(ir: &cadmpeg_ir::CadIr) -> &[ConstructionInput] {
    let FeatureOperation::Datum(datum) = &feature_of(ir, "Datum").definition.operation else {
        panic!("datum");
    };
    match &datum.element {
        DatumElement::Plane(plane) => &plane.inputs,
        DatumElement::Frame(frame) => &frame.inputs,
        _ => panic!("plane or frame"),
    }
}

#[test]
fn a_zero_offset_coordinate_system_does_not_restate_the_principal_axis() {
    let xml = document_xml(r#"<Link obj="Y_Axis" sub=""/>"#)
        .replace("PartDesign::Line", "PartDesign::CoordinateSystem");
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let inputs = datum_inputs(decoded.ir());
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].role.is_none());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == FreecadLossCode::FeatureOperandNotTransferred.note("").code));

    let moved = xml
        .replace(r#"Py="0" Pz="0" Q0="0""#, r#"Py="25" Pz="0" Q0="0""#)
        .replace(
            r#"Py="0" Pz="0" Q0="-0.707"#,
            r#"Py="0" Pz="-25" Q0="-0.707"#,
        );
    let decoded = decode_document(&moved, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    assert_eq!(
        coincident_picks(datum_inputs(decoded.ir()), Subject::ZAxis)[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::YAxis,
            container: None
        }
    );
    assert_supported(&decoded);
}

#[test]
fn a_datum_plane_translated_to_the_origin_point_does_not_restate_it() {
    let xml = document_xml(r#"<Link obj="Y_Axis" sub=""/>"#)
        .replace(r#"<String value="Y_Axis"/>"#, r#"<String value="Origin"/>"#)
        .replace("Y_Axis", "OriginPoint")
        .replace("App::Line", "App::Point")
        .replace("PartDesign::Line", "PartDesign::Plane")
        .replace(r#"<Integer value="29"/>"#, r#"<Integer value="1"/>"#);
    let decoded = decode_document(&xml, LINE_SHAPE);
    assert_valid_document(decoded.ir());
    let inputs = datum_inputs(decoded.ir());
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].role.is_none());
    let SketchPlane::Placed(frame) = &decoded.ir().design.sketches[0].plane else {
        panic!("frame");
    };
    assert_eq!(
        coincident_picks(&frame.inputs, Subject::Whole)[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::Origin,
            container: None
        }
    );
}
