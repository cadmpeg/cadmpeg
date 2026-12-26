// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use super::{angle_between, read_number, NoteText, Written};
use crate::ids::Stem;
use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::IgesCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::{
    DimensionDisplay, Placement, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    PmiQuantity, PmiTarget, Presentation, PresentationForm,
};

fn entity(
    entity_type: i64,
    form: i64,
    status: &'static str,
    parameters: impl Into<String>,
) -> OwnedTestEntity {
    OwnedTestEntity {
        entity_type,
        form,
        label: format!("E{entity_type}"),
        status,
        parameters: parameters.into(),
    }
}

const PART: &str = "00010100";
const ANNOTATION: &str = "00000100";
const PROPERTY: &str = "00010000";

/// A one-string note with the text `text`.
fn note(text: &str) -> OwnedTestEntity {
    let length = text.len();
    entity(
        212,
        0,
        PART,
        format!("212,1,{length},4,2.5,18,,0,0,0,10,6,0,{length}H{text};"),
    )
}

/// A leader of one segment from `tip` to `tail`.
fn arrow(tip: [f64; 2], tail: [f64; 2]) -> OwnedTestEntity {
    entity(
        214,
        2,
        PART,
        format!(
            "214,1,2,1,0,{:?},{:?},{:?},{:?};",
            tip[0], tip[1], tail[0], tail[1]
        ),
    )
}

fn decoded(entities: &[OwnedTestEntity]) -> DecodeResult {
    IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(entities)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

fn annotation(result: &DecodeResult, stem: &Stem) -> PmiAnnotation {
    let id = crate::ids::pmi(stem);
    result
        .ir()
        .model
        .pmi
        .iter()
        .find(|annotation| annotation.id == id)
        .unwrap_or_else(|| panic!("{id:?}: {:#?}", result.ir().model.pmi))
        .clone()
}

fn dimension(result: &DecodeResult, sequence: u32) -> PmiDimension {
    match annotation(result, &Stem::directory(sequence)).definition {
        PmiDefinition::Dimension(dimension) => dimension,
        other => panic!("a dimension: {other:#?}"),
    }
}

fn presentation(annotation: PmiAnnotation) -> Presentation {
    match annotation.definition {
        PmiDefinition::Presentation(presentation) => presentation,
        other => panic!("a presentation: {other:#?}"),
    }
}

fn display(result: &DecodeResult, sequence: u32) -> DimensionDisplay {
    let stem = Stem::directory(sequence).slot(0_u32);
    match presentation(annotation(result, &stem)).form {
        Some(PresentationForm::Dimension(display)) => display,
        other => panic!("a dimension display: {other:#?}"),
    }
}

fn count(result: &DecodeResult, code: IgesLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

fn nominal(dimension: &PmiDimension) -> (f64, PmiQuantity) {
    let value = dimension.literal_nominal().expect("a nominal value");
    (value.value.get(), value.quantity)
}

/// The dimension at D11 of the distance `span` between two witness lines from
/// the model x axis, with the note `text` and the trailing pointers
/// `trailing`. The dimension line is at y = 5.
fn linear(form: i64, text: &str, span: f64, trailing: &str) -> Vec<OwnedTestEntity> {
    vec![
        note(text),
        arrow([0.0, 5.0], [10.0, 5.0]),
        arrow([span, 5.0], [15.0, 5.0]),
        entity(106, 40, PART, "106,1,3,0,0,0,0,1,0,6;"),
        entity(
            106,
            40,
            PART,
            format!("106,1,3,0,{span:?},0,{span:?},1,{span:?},6;"),
        ),
        entity(216, form, ANNOTATION, format!("216,1,3,5,7,9{trailing};")),
    ]
}

#[test]
fn a_note_states_a_number_only_where_it_reads_as_one_decimal_number() {
    let number = |value: f64, decimals: i32| NoteText::Number(Written { value, decimals });
    for (text, expected) in [
        ("25.40", number(25.4, 2)),
        ("R5", number(5.0, 0)),
        ("DIA 12.5 REF", number(12.5, 1)),
        (".5", number(0.5, 1)),
        ("-3.0", number(-3.0, 1)),
        ("(8)", number(8.0, 0)),
        ("A", NoteText::NoNumber),
        ("1/2", NoteText::Unread),
        ("5+0.1", NoteText::Unread),
        ("2X", NoteText::Unread),
        ("2X 5", NoteText::Unread),
        ("M8", NoteText::Unread),
        ("A-5", NoteText::Unread),
        ("1.2.3", NoteText::Unread),
        ("25,4", NoteText::Unread),
    ] {
        assert_eq!(read_number(text), expected, "{text}");
    }
}

#[test]
fn the_angle_between_two_directions_is_at_most_a_half_turn() {
    let (sine, cosine) = 2.5_f64.sin_cos();
    for right in [[cosine, sine], [cosine, -sine]] {
        let angle = angle_between([0.0, 0.0], [1.0, 0.0], right);
        assert!((angle - 2.5).abs() < 1.0e-12);
    }
}

#[test]
fn a_linear_dimension_states_its_value_lines_and_measured_curve() {
    let mut entities = linear(0, "25.40", 25.4, ",1,15,0");
    entities.push(entity(110, 0, "00000000", "110,0,0,0,25.4,0,0;"));
    entities.push(entity(402, 13, "00000200", "402,1,1,11,13;"));
    let result = decoded(&entities);

    let stated = dimension(&result, 11);
    assert_eq!(stated.dimension, PmiDimensionKind::Linear);
    let (value, quantity) = nominal(&stated);
    assert!((value - 25.4).abs() < 1.0e-9);
    assert_eq!(quantity, PmiQuantity::Length);
    assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 0);

    let targets = annotation(&result, &Stem::directory(11_u32)).targets;
    let [target] = &targets[..] else {
        panic!("one target: {targets:#?}");
    };
    assert_eq!(
        target.entity,
        PmiTarget::Curve {
            curve: crate::ids::curve(&Stem::directory(13_u32))
        }
    );

    let drawn = display(&result, 11);
    assert_eq!(
        drawn
            .anchors
            .iter()
            .map(|anchor| anchor.get())
            .collect::<Vec<_>>(),
        [[0.0, 0.0], [25.4, 0.0]]
    );
    assert_eq!(
        drawn.line_at.map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 5.0])
    );

    let semantic = crate::ids::pmi(&Stem::directory(11_u32));
    let leader = presentation(annotation(&result, &Stem::directory(5_u32)));
    assert_eq!(leader.semantics, std::slice::from_ref(&semantic));
    let Some(PresentationForm::Leader { path }) = &leader.form else {
        panic!("a leader: {leader:#?}");
    };
    assert_eq!(
        path.iter().map(|point| point.get()).collect::<Vec<_>>(),
        [[25.4, 5.0], [15.0, 5.0]]
    );
    let text = presentation(annotation(&result, &Stem::directory(1_u32).slot(1_usize)));
    assert_eq!(text.text.as_deref(), Some("25.40"));
    assert_eq!(text.semantics, [semantic]);
}

#[test]
fn a_value_that_the_lines_do_not_draw_is_an_assumption() {
    let result = decoded(&linear(0, "99", 25.4, ""));
    assert_eq!(nominal(&dimension(&result, 11)).0, 99.0);
    assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 1);

    let unread = decoded(&linear(0, "M8", 25.4, ""));
    assert_eq!(dimension(&unread, 11).nominal, None);
    assert_eq!(count(&unread, IgesLossCode::DimensionValueNotStated), 1);

    let symbolic = decoded(&linear(0, "A", 25.4, ""));
    assert_eq!(dimension(&symbolic, 11).nominal, None);
    assert_eq!(count(&symbolic, IgesLossCode::DimensionValueNotStated), 0);
}

#[test]
fn the_forms_of_a_linear_dimension_are_a_distance_a_diameter_and_a_radius() {
    for (form, kind) in [
        (0, PmiDimensionKind::Linear),
        (1, PmiDimensionKind::Diameter),
        (2, PmiDimensionKind::Radius),
    ] {
        let result = decoded(&linear(form, "20", 20.0, ""));
        let stated = dimension(&result, 11);
        assert_eq!(stated.dimension, kind);
        assert_eq!(nominal(&stated).0, 20.0);
        assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 0);
    }
}

/// The unit property states inches, so one written unit is 25.4 mm.
#[test]
fn units_and_tolerance_properties_state_the_value_in_millimetres() {
    let mut entities = linear(0, "1.000", 25.4, ",0,2,13,15");
    entities.push(entity(406, 28, PROPERTY, "406,6,0,1,1,4HINCH,0,3;"));
    entities.push(entity(406, 29, PROPERTY, "406,8,0,2,2,0.1,-0.05,0,0,2;"));
    let result = decoded(&entities);
    let stated = dimension(&result, 11);
    assert!((nominal(&stated).0 - 25.4).abs() < 1.0e-9);
    let Some(Tolerance::Deviations(deviations)) = &stated.tolerance else {
        panic!("deviations: {stated:#?}");
    };
    assert!((deviations.upper.get() - 2.54).abs() < 1.0e-9);
    assert!((deviations.lower.get() + 1.27).abs() < 1.0e-9);
    assert_eq!(
        display(&result, 11)
            .number_format
            .and_then(|format| format.decimals),
        Some(3)
    );
    assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 0);
    assert_eq!(count(&result, IgesLossCode::DimensionPropertyNotStated), 0);
}

/// The arrowheads are at 0 and 30 degrees about the vertex.
#[test]
fn an_angular_dimension_states_its_angle_in_radians() {
    let (sine, cosine) = std::f64::consts::FRAC_PI_6.sin_cos();
    let result = decoded(&[
        note("30.0"),
        arrow([10.0, 0.0], [9.9, 1.0]),
        arrow([10.0 * cosine, 10.0 * sine], [9.0, 4.0]),
        entity(202, 0, ANNOTATION, "202,1,0,0,0,0,10,3,5;"),
    ]);
    let stated = dimension(&result, 7);
    assert_eq!(stated.dimension, PmiDimensionKind::Angular);
    let (value, quantity) = nominal(&stated);
    assert!((value - std::f64::consts::FRAC_PI_6).abs() < 1.0e-12);
    assert_eq!(quantity, PmiQuantity::Angle);
    assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 0);
}

/// The arrowhead is 5 from the centre (1, 2): a radius of 5, a diameter of 10.
#[test]
fn radius_and_diameter_dimensions_measure_from_their_centre() {
    for (entity_type, text, parameters, kind) in [
        (222, "R5", "222,1,3,1,2;", PmiDimensionKind::Radius),
        (206, "10", "206,1,3,0,1,2;", PmiDimensionKind::Diameter),
    ] {
        let result = decoded(&[
            note(text),
            arrow([4.0, 6.0], [7.0, 10.0]),
            entity(entity_type, 0, ANNOTATION, parameters),
        ]);
        let stated = dimension(&result, 5);
        assert_eq!(stated.dimension, kind);
        assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 0);
        assert_eq!(
            display(&result, 5)
                .line_at
                .map(cadmpeg_ir::units::FiniteVector::get),
            Some([4.0, 6.0])
        );
    }
}

#[test]
fn an_ordinate_dimension_anchors_at_its_witness_line() {
    let result = decoded(&[
        note("7"),
        entity(106, 40, PART, "106,1,3,0,7,0,7,1,7,6;"),
        entity(218, 0, ANNOTATION, "218,1,3;"),
    ]);
    assert_eq!(dimension(&result, 5).dimension, PmiDimensionKind::Ordinate);
    let drawn = display(&result, 5);
    assert_eq!(drawn.anchors.len(), 1);
    assert_eq!(drawn.anchors[0].get(), [7.0, 0.0]);
    assert_eq!(drawn.line_at, None);
}

#[test]
fn a_point_dimension_is_a_balloon_with_its_enclosure() {
    let result = decoded(&[
        note("7"),
        entity(214, 1, PART, "214,3,2,1,0,1,2,3,4,5,6,8,6;"),
        entity(100, 0, PART, "100,0,10,6,12,6,12,6;"),
        entity(220, 0, ANNOTATION, "220,1,3,5;"),
    ]);
    let balloon = presentation(annotation(&result, &Stem::directory(7_u32).slot(0_u32)));
    let Some(PresentationForm::Balloon { tip: Some(tip) }) = balloon.form else {
        panic!("a balloon: {balloon:#?}");
    };
    assert_eq!(tip.get(), [1.0, 2.0]);
    assert_eq!(balloon.curves, [crate::ids::curve(&Stem::directory(5_u32))]);
    assert!(balloon.semantics.is_empty());
}

/// The flag note states its note at (3, 4) and turns it by 0.5; the note's own
/// place is (10, 6) with no rotation.
#[test]
fn a_flag_note_places_its_note() {
    let result = decoded(&[note("7"), entity(208, 0, ANNOTATION, "208,3,4,0,0.5,1,0;")]);
    let text = presentation(annotation(&result, &Stem::directory(1_u32).slot(1_usize)));
    let Some(Placement::Plane {
        at: Some(at),
        rotation: Some(rotation),
        ..
    }) = text.placement
    else {
        panic!("a plane placement: {text:#?}");
    };
    assert_eq!(at.get(), [3.0, 4.0]);
    assert_eq!(rotation.get(), 0.5);
}

/// The view paper is not model space, so nothing confirms the value.
#[test]
fn a_dimension_that_a_drawing_lists_lies_on_its_sheet() {
    let mut entities = linear(0, "20", 20.0, "");
    entities[5].status = PART;
    entities.push(entity(404, 0, ANNOTATION, "404,0,1,11;"));
    let result = decoded(&entities);
    let stem = Stem::directory(11_u32).slot(0_u32);
    let drawn = presentation(annotation(&result, &stem));
    assert!(
        matches!(drawn.placement, Some(Placement::Drawing { .. })),
        "{drawn:#?}"
    );
    assert_eq!(count(&result, IgesLossCode::DimensionValueAssumed), 1);
    assert_eq!(
        count(&result, IgesLossCode::DrawingAnnotationsNotProjected),
        0
    );
}

/// The drawing has a negative view count, so no sheet holds the dimension that
/// it lists.
#[test]
fn a_dimension_of_a_drawing_that_is_not_decoded_charges_its_lines() {
    let mut entities = linear(0, "20", 20.0, "");
    entities[5].status = PART;
    entities.push(entity(404, 0, ANNOTATION, "404,-1,1,11;"));
    let result = decoded(&entities);
    assert_eq!(nominal(&dimension(&result, 11)).0, 20.0);
    let display = crate::ids::pmi(&Stem::directory(11_u32).slot(0_u32));
    assert!(result
        .ir()
        .model
        .pmi
        .iter()
        .all(|annotation| annotation.id != display));
    assert_eq!(count(&result, IgesLossCode::AnnotationGeometryNotStated), 1);
}

#[test]
fn a_dimensions_witness_lines_have_colored_segments_on_their_levels() {
    use crate::test_support::test_owned::owned_test_file_with_directory_fields;
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::presentation::PresentationItem;
    use cadmpeg_ir::references::InstanceTarget;

    let entities = linear(0, "10", 10.0, "");
    let bytes = owned_test_file_with_directory_fields(
        &entities,
        &[(7, 2), (9, 4)],
        &[],
        &[(7, 2), (9, 7)],
        &[],
        &[],
    );
    let result = crate::test_support::decode(bytes);
    let drawn = presentation(annotation(&result, &Stem::directory(11_u32).slot(0_u32)));
    assert_eq!(drawn.curves.len(), 2);
    for (sequence, level, color, x) in [(7_u32, 2, 2_i64, 0.0), (9, 7, 4, 10.0)] {
        let id = crate::ids::curve(&Stem::directory(11_u32).slot(sequence).slot(1_usize));
        assert!(drawn.curves.contains(&id));
        let curve = result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == id)
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(line)) = &curve.geometry else {
            panic!("a line segment");
        };
        let points = line.control_points();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].get(), Point3::new(x, 1.0, 0.0));
        assert_eq!(points[1].get(), Point3::new(x, 6.0, 0.0));
        assert!(result.ir().model.presentation_layers.iter().any(|layer| {
            layer.name == level.to_string()
                && layer
                    .items
                    .contains(&InstanceTarget::new(PresentationItem::Curve {
                        curve: id.clone(),
                    }))
        }));
        assert!(result.ir().model.appearance_bindings.iter().any(|binding| {
            binding.target == InstanceTarget::new(AppearanceTarget::Curve(id.clone()))
                && binding.appearance == crate::ids::appearance_standard(&Stem::number(color))
        }));
    }
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}
