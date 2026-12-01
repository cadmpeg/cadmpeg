// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, PartBody};
use crate::{StepCodec, StepSchema, StepWriteOptions};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::pmi::{DatumTargetForm, Movable, PmiAnnotation, PmiDefinition};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::transform::Transform;

/// A box with the corner (10, 10, 10), and the datum target #1061 of the
/// datum #1060 at (4, 5, 10). Its feature is the aspect #1001 of the face on
/// z = 10 where `related` says so.
fn decode(related: bool, records: &str) -> DecodeResult {
    let part = part(&[PartBody::Solid {
        min: [0.0; 3],
        max: [10.0; 3],
    }]);
    let shell = part.records.rsplit_once("CLOSED_SHELL").expect("shell").1;
    let faces = shell.split_once("))").expect("faces").0;
    let top = faces.rsplit(',').next().expect("face");
    let (shape, representation, unit) = (part.shape, part.representation, part.length_unit);
    let feature = if related { 1061 } else { 1001 };
    let text = format!(
        "{}#1001=SHAPE_ASPECT('','',#{shape},.T.);
#1002=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#1001,#{representation},{top});
#1003=FEATURE_FOR_DATUM_TARGET_RELATIONSHIP('','',#1001,#{feature});
#1010=CARTESIAN_POINT('',(4.,5.,10.));
#1011=DIRECTION('',(0.,0.,1.));
#1012=DIRECTION('',(1.,0.,0.));
#1013=AXIS2_PLACEMENT_3D('orientation',#1010,#1011,#1012);
#1014=DIRECTION('movable direction',(0.,1.,0.));
#1060=DATUM('','',#{shape},.F.,'A');
#1062=SHAPE_ASPECT_RELATIONSHIP('','',#1061,#1060);
#1063=PROPERTY_DEFINITION('',$,#1061);
#1064=SHAPE_DEFINITION_REPRESENTATION(#1063,#1065);
#1071=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(1.25),#{unit}) REPRESENTATION_ITEM('target width'));
#1072=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(2.),#{unit}) REPRESENTATION_ITEM('target length'));
#1073=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(3.),#{unit}) REPRESENTATION_ITEM('target diameter'));
#1074=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(4.),#{unit}) REPRESENTATION_ITEM('depth'));
{records}",
        part.records
    );
    let text = text.replace("#CONTEXT", &format!("#{}", part.context));
    let result = decode_inline(&text);
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).expect("checks");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    result
}

/// The datum target #1061 of form `description` with the parameters `items`.
fn target(description: &str, items: &str) -> String {
    format!(
        "#1061=PLACED_DATUM_TARGET_FEATURE('','{description}',#7,.T.,'1');
#1065=SHAPE_REPRESENTATION_WITH_PARAMETERS('',({items}),#CONTEXT);
"
    )
}

fn annotation(result: &DecodeResult, id: u64) -> &PmiAnnotation {
    let id = format!("step:presentation:pmi#{id}");
    let mut annotations = result.ir().model.pmi.iter();
    annotations
        .find(|annotation| annotation.id.as_str() == id)
        .expect("annotation")
}

fn placed(result: &DecodeResult) -> (Option<Transform>, Option<Movable>) {
    match &annotation(result, 1061).definition {
        PmiDefinition::DatumTarget {
            placement, movable, ..
        } => (*placement, *movable),
        other => panic!("{other:?}"),
    }
}

fn unread(result: &DecodeResult) -> Vec<&str> {
    let code = StepLossCode::PmiDatumTargetParameterUnread.kind();
    let losses = result.report().losses.iter();
    let unread = losses.filter(|loss| loss.code == code);
    unread.map(|loss| loss.message.as_str()).collect()
}

fn opaque(result: &DecodeResult, id: u64) -> bool {
    let records = result.ir().native_unknowns("step").expect("unknowns");
    let suffix = format!("#{id}");
    records
        .iter()
        .any(|record| record.id.as_str().ends_with(&suffix))
}

#[test]
fn a_placed_datum_target_states_its_datum_form_placement_and_movement() {
    let length = PositiveLength::new;
    for (description, items, expected) in [
        ("point", "#1013", DatumTargetForm::Point),
        (
            "line",
            "#1013,#1072",
            DatumTargetForm::Line { length: length(2.) },
        ),
        (
            "rectangle",
            "#1013,#1071,#1072",
            DatumTargetForm::Rectangle {
                length: length(2.),
                width: length(1.25),
            },
        ),
        (
            "circle",
            "#1013,#1073,#1014",
            DatumTargetForm::Circle {
                diameter: length(3.),
            },
        ),
        (
            "circular curve",
            "#1073,#1013",
            DatumTargetForm::CircularCurve {
                diameter: length(3.),
            },
        ),
    ] {
        let result = decode(true, &target(description, items));
        let PmiDefinition::DatumTarget { form, datum, .. } = &annotation(&result, 1061).definition
        else {
            panic!("datum target");
        };
        assert_eq!(form.as_ref(), Some(&expected));
        assert_eq!(datum.as_ref(), Some(&annotation(&result, 1060).id));
        let (placement, movable) = placed(&result);
        let rows = placement.expect("placement").affine_rows();
        assert_eq!(rows.map(|row| row[3]), [4., 5., 10.]);
        assert_eq!(rows.map(|row| row[0]), [1., 0., 0.]);
        let direction = movable.map(|movable| movable.direction.expect("direction"));
        let direction = direction.map(|direction| *direction.as_raw());
        assert_eq!(direction, (description == "circle").then_some([0., 1., 0.]));
        assert!(annotation(&result, 1060).targets.is_empty());
        assert_eq!(unread(&result), [""; 0]);
        for id in [1013, 1063, 1064, 1065] {
            assert!(!opaque(&result, id), "#{id}");
        }
    }
}

#[test]
fn a_datum_target_parameter_with_no_member_is_charged() {
    let target = target("circle", "#1013,#1071,#1073,#1074");
    let result = decode(
        true,
        &format!(
            "{target}#1075=DATUM('','',#7,.F.,'B');
#1076=SHAPE_ASPECT_RELATIONSHIP('','',#1061,#1075);"
        ),
    );
    let unread = unread(&result);
    for named in ["target width", "#1074", "2 datums"] {
        assert!(unread.iter().any(|why| why.contains(named)), "{named}");
    }
    assert_eq!(unread.len(), 3);
}

#[test]
fn coordinates_are_stated_in_the_one_definition_of_the_target() {
    let other = "#2003=PRODUCT('Q','Other','',(#2));
#2004=PRODUCT_DEFINITION_FORMATION('','',#2003);
#2006=PRODUCT_DEFINITION('design','',#2004,#5);
#2007=PRODUCT_DEFINITION_SHAPE('','',#2006);
";
    let records = target("circle", "#1013,#1014,#1073");
    let two = records.clone() + other;
    let of_other = two.replace("#7,.T.", "#2007,.T.");
    for (related, records) in [(false, &records), (true, &records), (true, &two)] {
        let result = decode(related, records);
        let (placement, movable) = placed(&result);
        assert!(placement.is_some() && movable.is_some_and(|movable| movable.direction.is_some()));
    }
    for (related, records) in [(false, &two), (true, &of_other)] {
        let result = decode(related, records);
        assert_eq!(placed(&result), (None, Some(Movable { direction: None })));
        let unread = unread(&result);
        for item in ["orientation", "movable direction"] {
            assert!(unread.iter().any(|why| why.contains(item)), "{item}");
        }
        assert_eq!(unread.len(), 2);
        assert!(opaque(&result, 1063));
    }
}

#[test]
fn a_placement_is_stated_where_the_geometry_of_the_target_agrees() {
    let geometry = "#1080=LINE('',#1010,#1081);
#1081=VECTOR('',#1012,1.);
#1082=LINE('',#1010,#1083);
#1083=VECTOR('',#1084,1.);
#1084=DIRECTION('',(0.,1.,0.));
#1085=AXIS2_PLACEMENT_3D('',#1010,#1011,#1084);
#1086=CIRCLE('',#1085,1.5);
#1087=AXIS2_PLACEMENT_3D('',#1010,#1084,#1012);
#1088=CIRCLE('',#1087,1.5);
#1089=CARTESIAN_POINT('',(4.,6.,10.));
";
    for (description, item, agrees) in [
        ("line", 1080, true),
        ("line", 1082, false),
        ("circular curve", 1086, true),
        ("circular curve", 1088, false),
        ("point", 1010, true),
        ("point", 1089, false),
    ] {
        let target = target(description, "#1013");
        for aspect in [1061, 1001] {
            let result = decode(
                true,
                &format!(
                    "{target}{geometry}#1090=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{aspect},#1091,#{item});
#1091=SHAPE_REPRESENTATION('',(#{item}),#CONTEXT);"
                ),
            );
            assert_eq!(placed(&result).0.is_some(), agrees, "#{item}");
            assert_eq!(unread(&result).is_empty(), agrees, "#{item}");
        }
    }
}

#[test]
fn a_placement_is_normal_to_the_plane_of_the_feature() {
    for (description, stated) in [("circle", false), ("point", true)] {
        let records = target(description, "#1092")
            + "#1092=AXIS2_PLACEMENT_3D('orientation',#1010,#1012,#1011);";
        let result = decode(true, &records);
        assert_eq!(placed(&result).0.is_some(), stated, "{description}");
    }
}

#[test]
fn datum_target_writes_and_round_trips() {
    let source = String::from_utf8(
        include_bytes!("../../../../tests/fixtures/ap242_semantic_pmi.p21").to_vec(),
    )
    .expect("fixture is UTF-8")
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#30=DATUM_TARGET('datum target','circle',#5,.F.,'A');\nENDSEC;\nEND-ISO-10303-21;",
    );
    let result = StepCodec::default()
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode datum target");
    let target = result
        .ir()
        .model
        .pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("datum target"))
        .expect("datum target annotation");
    assert_eq!(super::entities(&target.targets), []);
    assert!(matches!(
        &target.definition,
        PmiDefinition::DatumTarget {
            form: Some(DatumTargetForm::Circle { diameter: None }),
            identification,
            ..
        } if identification.as_ref().map(NonBlankString::as_str) == Some("A")
    ));

    let mut output = Vec::new();
    let report = write_step(
        result.ir(),
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write datum target");
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PmiAnnotationNotWritten.kind()));
    assert!(String::from_utf8_lossy(&output).contains("DATUM_TARGET("));

    let roundtrip = StepCodec::default()
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode written datum target");
    assert!(roundtrip.ir().model.pmi.iter().any(|annotation| matches!(
        &annotation.definition,
        PmiDefinition::DatumTarget {
            form: Some(DatumTargetForm::Circle { diameter: None }),
            identification,
            ..
        } if annotation.name.as_deref() == Some("datum target")
            && annotation.targets.is_empty()
            && identification.as_ref()
            .map(NonBlankString::as_str)
            == Some("A")
    )));

    let mut source_less_ir = result.ir().clone();
    source_less_ir
        .model
        .pmi
        .iter_mut()
        .find(|annotation| annotation.name.as_deref() == Some("datum target"))
        .expect("source datum target")
        .targets
        .clear();
    let mut source_less_output = Vec::new();
    let source_less_report = write_step(
        &source_less_ir,
        &mut source_less_output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write source-less datum target");
    assert!(!source_less_report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PmiAnnotationNotWritten.kind()));
    assert!(String::from_utf8_lossy(&source_less_output).contains("DATUM_TARGET("));
}
