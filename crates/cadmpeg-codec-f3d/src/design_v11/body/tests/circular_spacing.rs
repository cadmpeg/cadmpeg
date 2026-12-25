// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, PlanarCurve, Sketch, SketchPlane, SketchSolve,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

/// Angles in degrees of the instances that an angular `Span` run of `count`
/// over `span` radians places on one side of the seed, without `skipped`:
/// periodic over a full turn, the first and the last instance at the ends of
/// any other span.
fn span_angles(count: u32, span: f64, skipped: &[i32]) -> Vec<f64> {
    let full = (span - std::f64::consts::TAU).abs() <= 1e-9;
    let step = span / f64::from(if full { count } else { count - 1 });
    (0..i32::try_from(count).unwrap())
        .filter(|index| !skipped.contains(index))
        .map(|index| (step * f64::from(index)).to_degrees())
        .collect()
}

/// The count, span, sides and skipped indices of a stated circular pattern.
fn circular_run(
    stated: Stated,
) -> (
    u32,
    f64,
    Option<RunSides<cadmpeg_ir::scalar::Angle>>,
    Vec<i32>,
) {
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("expected a circular layout")
    };
    let Spacing::Span {
        count: Some(Dimension::Literal(count)),
        span: Some(Dimension::Literal(span)),
    } = &layout.angular.spacing
    else {
        panic!("expected a literal span")
    };
    let PatternInstances::Implicit(changes) = &pattern.instances else {
        panic!("expected implicit instances")
    };
    let skipped = changes
        .iter()
        .filter(|change| change.change == InstanceChange::Skipped)
        .map(|change| change.index.0[0])
        .collect();
    (*count, span.get(), layout.angular.sides.clone(), skipped)
}

fn assert_angles(actual: &[f64], expected: &[f64]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 1e-9, "{actual:?} != {expected:?}");
    }
}

fn stated_with_one_seed(scope: DesignParameterScope) -> Stated {
    Document::new([scope])
        .groups([group(0, 100, &[101], DesignOperandRole::BODIES_B)])
        .stated()
}

/// `circular_suppressed.f3d`: six over a full turn with keys 4 and 6
/// suppressed leaves instances at 0, 60, 120 and 240 degrees.
#[test]
fn a_full_turn_with_a_read_payload_spaces_its_instances_by_the_turn_over_the_count() {
    let stated = stated_with_one_seed(circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, vec![4, 6])),
        false,
    ));
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    let (count, span, sides, skipped) = circular_run(stated);
    assert_eq!((count, span), (6, std::f64::consts::TAU));
    assert_eq!(sides, Some(RunSides::One));
    assert_eq!(skipped, [3, 5]);
    assert_angles(
        &span_angles(count, span, &skipped),
        &[0.0, 60.0, 120.0, 240.0],
    );
}

/// A one-sided full turn with no suppressed instance and no axis separator
/// charges no assumption.
#[test]
fn a_full_turn_without_a_separator_or_a_suppressed_instance_charges_no_assumption() {
    let stated = stated_with_one_seed(circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, Vec::new())),
        false,
    ));
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
}

/// The instance set of a full turn does not depend on the direction of
/// travel (DR-327): a 130-byte axis separator on a full turn with no
/// suppressed instance charges no assumption.
#[test]
fn a_full_turn_with_an_axis_separator_and_no_suppressed_instance_charges_no_assumption() {
    let stated = stated_with_one_seed(circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, Vec::new())),
        true,
    ));
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
}

/// The keys of suppressed instances name positions along the direction of
/// travel, which a 130-byte axis separator may reverse (DR-327): a full turn
/// with a separator and suppressed keys keeps the assumption with the
/// separator wording.
#[test]
fn a_full_turn_with_an_axis_separator_and_suppressed_instances_keeps_the_assumption() {
    let stated = stated_with_one_seed(circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, vec![4, 6])),
        true,
    ));
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing and its separator byte is assumed not to reverse the direction of travel"
    ));
    assert!(stated.lost("a suppressed instance"));
}

/// The z component of the stated axis direction and the flip steps of the axis.
fn axis_sense(stated: &Stated) -> (Option<f64>, usize) {
    let FeatureOperation::Pattern(pattern) = &stated.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("expected a circular layout")
    };
    let direction = layout.axis.resolved.as_ref().map(|axis| axis.direction);
    (
        direction.map(|direction| direction.as_raw().z),
        layout.axis.after.len(),
    )
}

/// Angles in degrees about the stored axis of the instances of a symmetric
/// partial turn, from its first step against the stated axis on. `sense` is 1
/// where the stated axis is the stored one, else -1.
fn symmetric_angles(count: u32, span: f64, skipped: &[i32], sense: f64) -> Vec<f64> {
    let count = i32::try_from(count).unwrap();
    let last = count - 1;
    let mut angles = (-(last / 2)..=last - last / 2)
        .filter(|index| !skipped.contains(index))
        .map(|index| sense * (span / f64::from(last) * f64::from(index)).to_degrees())
        .collect::<Vec<_>>();
    angles.sort_by(f64::total_cmp);
    angles
}

/// `circular_suppressed_symmetric.f3d`: five over a quarter turn with keys 2
/// and 5 suppressed leaves instances at -45, 0 and 22.5 degrees. Four over a
/// quarter turn lie from -60 to 30 degrees about the stored axis.
#[test]
fn a_symmetric_partial_turn_with_a_read_payload_places_its_instances() {
    for (count, keys, sense, expected) in [
        (5, vec![2, 5], 1.0, vec![-45.0, 0.0, 22.5]),
        (4, Vec::new(), -1.0, vec![-60.0, -30.0, 0.0, 30.0]),
        (4, vec![4], -1.0, vec![-30.0, 0.0, 30.0]),
    ] {
        let suppressed = !keys.is_empty();
        let stated = stated_with_one_seed(circular_with(
            count,
            std::f64::consts::FRAC_PI_2,
            Some((true, keys)),
            false,
        ));
        assert!(stated.complete());
        assert!(!noted_with(
            &stated,
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "equal spacing"
        ));
        assert_eq!(
            stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed),
            suppressed
        );
        assert_eq!(axis_sense(&stated), (Some(sense), usize::from(sense < 0.0)));
        let (stated_count, span, sides, skipped) = circular_run(stated);
        assert_eq!(stated_count, count);
        assert_eq!(
            sides,
            Some(RunSides::Symmetric {
                count: Some(SymmetricMeasure::Total),
                extent: Some(SymmetricMeasure::Total),
            })
        );
        assert_angles(&symmetric_angles(count, span, &skipped, sense), &expected);
    }
}

/// `circular_negative_angle.f3d`: a negative total angle turns against the
/// stored axis, so a positive span turns about the reversed axis.
#[test]
fn a_negative_total_angle_turns_about_the_reversed_axis() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let stated = stated_with_one_seed(circular_with(3, -quarter, Some((false, vec![3])), false));
    assert!(stated.complete());
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    assert_eq!(axis_sense(&stated), (Some(-1.0), 1));
    let (count, span, sides, skipped) = circular_run(stated);
    assert_eq!((count, span), (3, quarter));
    assert_eq!(sides, Some(RunSides::One));
    assert_eq!(skipped, [2]);

    for (count, sense) in [(5, -1.0), (4, 1.0)] {
        let stated =
            stated_with_one_seed(circular_with(count, -quarter, Some((true, vec![])), false));
        assert!(noted_with(
            &stated,
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "assumed to exchange the two sides"
        ));
        assert_eq!(axis_sense(&stated), (Some(sense), usize::from(sense < 0.0)));
    }
}

/// An axis that a historical identity selects is reversed by a flip step.
#[test]
fn a_negative_total_angle_flips_a_selected_axis() {
    use crate::records::feature::patterns::{DesignCircularPatternAxis, DesignPatternAxisWrapper};
    for (angle, flips) in [(1.5, 0), (-1.5, 1)] {
        let mut scope = circular_with(3, angle, Some((false, Vec::new())), false);
        scope.circular_pattern_construction_mut().unwrap().axis =
            DesignCircularPatternAxis::HistoricalEdge {
                wrappers: vec![DesignPatternAxisWrapper {
                    record_index: 15,
                    identity_offset: 0,
                }]
                .try_into()
                .unwrap(),
                persistent_identity: 77,
                resolved: None,
            };
        assert_eq!(axis_sense(&stated_with_one_seed(scope)), (None, flips));
    }
}

#[test]
fn a_symmetric_full_turn_or_an_axis_separator_keeps_the_equal_spacing_assumption() {
    for (angle, separator) in [
        (std::f64::consts::TAU, false),
        (std::f64::consts::FRAC_PI_2, true),
    ] {
        let stated =
            stated_with_one_seed(circular_with(5, angle, Some((true, Vec::new())), separator));
        assert!(noted_with(
            &stated,
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "equal spacing"
        ));
    }
}

/// A one-sided run over less than a full turn puts its last instance at the
/// total angle. The 130-byte axis separator keeps the assumption.
#[test]
fn a_one_sided_partial_turn_with_a_read_payload_ends_at_its_total_angle() {
    for (degrees, expected) in [
        (90.0_f64, [0.0, 45.0, 90.0]),
        (180.0, [0.0, 90.0, 180.0]),
        (300.0, [0.0, 150.0, 300.0]),
    ] {
        let plain = stated_with_one_seed(circular_with(
            3,
            degrees.to_radians(),
            Some((false, Vec::new())),
            false,
        ));
        assert!(!plain.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
        let (count, span, sides, skipped) = circular_run(plain);
        assert_eq!(sides, Some(RunSides::One));
        assert_angles(&span_angles(count, span, &skipped), &expected);
    }
    let separated = stated_with_one_seed(circular_with(
        3,
        std::f64::consts::FRAC_PI_2,
        Some((false, Vec::new())),
        true,
    ));
    assert!(noted_with(
        &separated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing and its separator byte"
    ));
}

/// A circular pattern whose stored axis an entity of `kind` supplies, in an axis
/// record of `length` bytes.
fn about_axis(
    kind: u32,
    length: u32,
    count: u32,
    degrees: f64,
    payload: Option<(bool, Vec<u32>)>,
) -> Stated {
    use crate::records::feature::patterns::DesignCircularPatternAxis;
    let mut scope = circular_with(count, degrees.to_radians(), payload, false);
    let construction = scope.circular_pattern_construction_mut().unwrap();
    let DesignCircularPatternAxis::Inline {
        entity_kind,
        record_length,
        ..
    } = &mut construction.axis
    else {
        panic!("expected a stored line")
    };
    *entity_kind = Some(kind);
    *record_length = Some(length);
    stated_with_one_seed(scope)
}

/// The stored displacement runs along the own direction of the entity that
/// supplies the axis, and a positive angle turns counterclockwise about it, in a
/// 221-byte record of each entity kind, in a 220-byte record, and in a typed
/// 395-byte record. Another record form keeps the assumption (DR-338). The stated axis stays.
#[test]
fn the_sense_of_travel_is_assumed_for_an_open_record_form() {
    let code = F3dLossCode::FeatureCircularPatternControlsAssumed;
    let text = "counterclockwise about the direction of the axis of this record form (DR-338)";
    for (kind, length, settled) in [
        (6, 221, true),
        (7, 221, true),
        (8, 221, true),
        (9, 221, true),
        (10, 221, true),
        (11, 221, true),
        (7, 220, true),
        (7, 395, true),
        (9, 395, true),
        (6, 195, false),
        (7, 195, false),
        (7, 215, false),
        (7, 241, false),
        (7, 495, false),
    ] {
        let one_sided = about_axis(kind, length, 3, 90.0, Some((false, vec![])));
        assert_eq!(
            noted_with(&one_sided, code, text),
            !settled,
            "{kind} {length}"
        );
        assert_eq!(axis_sense(&one_sided).0, Some(1.0));
        let unpaired = about_axis(kind, length, 4, 90.0, Some((true, vec![])));
        assert_eq!(unpaired.noted(code), !settled, "{kind} {length}, symmetric");
        assert_eq!(axis_sense(&unpaired).0, Some(-1.0));
    }
}

/// The direction of a historical axis is that of its carrier, about which the
/// sense of travel is an assumption (DR-338).
#[test]
fn the_sense_of_travel_about_a_historical_axis_is_assumed() {
    use crate::records::feature::patterns::{DesignCircularPatternAxis, DesignPatternAxisWrapper};
    for (count, angle, symmetric, charged) in [
        (3, std::f64::consts::FRAC_PI_2, false, true),
        (4, std::f64::consts::FRAC_PI_2, true, true),
        (3, std::f64::consts::TAU, false, false),
    ] {
        let mut scope = circular_with(count, angle, Some((symmetric, Vec::new())), false);
        scope.circular_pattern_construction_mut().unwrap().axis =
            DesignCircularPatternAxis::HistoricalEdge {
                wrappers: vec![DesignPatternAxisWrapper {
                    record_index: 15,
                    identity_offset: 0,
                }]
                .try_into()
                .unwrap(),
                persistent_identity: 77,
                resolved: None,
            };
        assert_eq!(
            noted_with(
                &stated_with_one_seed(scope),
                F3dLossCode::FeatureCircularPatternControlsAssumed,
                "the direction of the axis of a historical entity (DR-338)"
            ),
            charged
        );
    }
}

/// An angle above a full turn is neither the full turn nor the partial turn
/// whose spacing the payload states.
#[test]
fn an_angle_above_a_full_turn_keeps_the_equal_spacing_assumption() {
    for degrees in [450.0, -450.0] {
        for symmetric in [false, true] {
            let stated = about_axis(7, 221, 5, degrees, Some((symmetric, vec![])));
            assert!(noted_with(
                &stated,
                F3dLossCode::FeatureCircularPatternControlsAssumed,
                "equal spacing"
            ));
        }
    }
}

/// The assumption is charged where the reversed sense places other instances.
#[test]
fn the_assumed_sense_of_travel_is_charged_where_it_decides_a_placement() {
    for (count, degrees, payload, charged) in [
        (2, 90.0, Some((false, vec![])), true),
        (3, -90.0, Some((false, vec![])), true),
        (3, 90.0, None, true),
        (4, 360.0, Some((false, vec![3])), true),
        (5, 90.0, Some((true, vec![2])), true),
        (2, 180.0, Some((false, vec![])), false),
        (3, 240.0, Some((false, vec![])), false),
        (4, 360.0, Some((false, vec![])), false),
        (4, 360.0, Some((true, vec![])), false),
        (5, 90.0, Some((true, vec![])), false),
        (1, 90.0, Some((false, vec![])), false),
    ] {
        let label = format!("{count} over {degrees}, {payload:?}");
        let stated = about_axis(7, 241, count, degrees, payload);
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::FeatureCircularPatternControlsAssumed,
                "counterclockwise about the direction of the axis"
            ),
            charged,
            "{label}"
        );
    }
}

#[test]
fn a_circular_pattern_without_a_read_payload_assumes_equal_spacing() {
    let unread = stated_with_one_seed(circular_with(6, std::f64::consts::TAU, None, false));
    assert!(noted_with(
        &unread,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing"
    ));
    let separated = stated_with_one_seed(circular_with(3, std::f64::consts::FRAC_PI_2, None, true));
    assert!(noted_with(
        &separated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing and its separator byte"
    ));
}

/// A pattern about the stored line through (10, 0, 0) mm along Z, which an
/// entity of `kind` supplies, and the role of its axis input. `surface` is the
/// face that the selection operand resolves to.
fn axis_input(
    kind: u32,
    surface: Option<cadmpeg_ir::geometry::InlineSurface>,
) -> (Stated, Option<InputRole>) {
    use crate::records::feature::patterns::DesignCircularPatternAxis;
    let mut scope = circular_with(3, 1.5, Some((false, Vec::new())), false);
    let construction = scope.circular_pattern_construction_mut().unwrap();
    let DesignCircularPatternAxis::Inline { entity_kind, .. } = &mut construction.axis else {
        panic!("expected a stored line")
    };
    *entity_kind = Some(kind);
    let record = construction.selection_record_index;
    let mut faces = Vec::new();
    if let Some(surface) = surface {
        scope
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(4);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let mut face = face_at(7, 0.0);
        face.witness.surface = Some(surface);
        scope.input_states = vec![state(4, vec![face])];
        faces.push(face_operand(record, 7));
    }
    let mut document =
        Document::new([scope]).groups([group(0, 100, &[101], DesignOperandRole::BODIES_B)]);
    document.records.design_face_operands = faces;
    let stated = document.stated();
    let role = axis(&stated).inputs[0].role.clone();
    (stated, role)
}

fn axis(stated: &Stated) -> &Construction<kinds::Axis> {
    let FeatureOperation::Pattern(pattern) = &stated.operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("expected a circular layout")
    };
    &layout.axis
}

/// Entity kinds 6, 9 and 11 supply their own axis, kind 7 is an axis, and kinds
/// 8 and 10 are lines. A
/// selection that names no entity of the design is a native pick of its record
/// under a loss, beside the stored line.
#[test]
fn a_stored_axis_line_names_its_selection() {
    for (kind, relation) in [
        (6, Some(Relation::AxisOf)),
        (9, Some(Relation::AxisOf)),
        (11, Some(Relation::AxisOf)),
        (7, Some(Relation::Coincident)),
        (8, Some(Relation::Coincident)),
        (10, Some(Relation::Coincident)),
        (12, None),
    ] {
        let (stated, role) = axis_input(kind, None);
        assert_eq!(role.map(|role| role.relation), relation, "{kind}");
        assert_eq!(names(reference(&axis(&stated).inputs[0])), [14]);
        assert!(stated.complete());
        assert!(stated.native("layout"));
    }
}

/// The picked cylinder is stated where its axis is the stored line, and unread
/// where it is another line.
#[test]
fn a_face_with_another_axis_is_not_the_axis_selection() {
    use cadmpeg_ir::geometry::{analytic::CylinderSurface, InlineSurface};
    use cadmpeg_ir::math::{Point3, Vector3};
    for (x, agrees) in [(10.0, true), (11.0, false)] {
        let surface = InlineSurface::Cylinder(
            CylinderSurface::try_new(
                Point3::new(x, 0.0, 3.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                6.0,
            )
            .unwrap(),
        );
        let (stated, _) = axis_input(6, Some(surface.clone()));
        let selection = reference(&axis(&stated).inputs[0]);
        assert_eq!(stated.lost("the selection of the axis"), !agrees);
        if agrees {
            let witness = picks(selection)[0].witness.as_ref().unwrap();
            assert_eq!(witness.surface, Some(surface));
        } else {
            assert!(matches!(selection.picks, Picks::Unread));
        }
        assert_eq!(
            axis(&stated).resolved.as_ref().unwrap().direction,
            UnitVector3::Z_AXIS
        );
    }
}

/// The scope of a work axis through (`x`, 0, 0) cm whose direction has the Z
/// component `z`.
fn work_axis(x: f64, z: f64) -> DesignParameterScope {
    use crate::bytes::reference_fields::ReadField;
    use crate::records::feature::work_axes::{DesignWorkAxisCandidate, DesignWorkAxisConstruction};
    let mut scope = scope_at(DesignFeatureKind::WorkAxis, 459);
    let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
        panic!("work axis scope")
    };
    *slot = Some(DesignWorkAxisConstruction {
        candidates: vec![DesignWorkAxisCandidate {
            origin: [x, 0.0, 0.0].map(|value| ReadField::Value(real(value))),
            displacement: [0.0, 0.0, z].map(|value| ReadField::Value(real(value))),
            ..DesignWorkAxisCandidate::default()
        }],
        ..DesignWorkAxisConstruction::default()
    });
    scope
}

/// A sketch in `frame`.
fn sketch_in(id: cadmpeg_ir::design::ids::SketchId, frame: FrameValue) -> Sketch {
    Sketch {
        id,
        owner: crate::record_ids::neutral_feature_id(&scope_at(DesignFeatureKind::WorkAxis, 470)),
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction::new(Vec::new(), Some(frame)))),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
        },
        loops: Vec::new(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: None,
    }
}

/// The pick of the axis of a pattern about the line along Z through `x` cm,
/// whose selection operand names `identity` and `curve`, with one origin, one
/// work axis and one sketch circle in the design. The axis of the last two is
/// the line through `own.0` cm whose direction has the Z component `own.1`.
fn named_axis(x: f64, z: f64, identity: u64, curve: Option<u64>, own: (f64, f64)) -> Stated {
    named_axis_over(1.5, (x, z), (identity, curve), own, None)
}

/// `named_axis` over `angle` radians. `line` is the sketch line in the XZ plane
/// from its start to its end, which replaces the circle.
fn named_axis_over(
    angle: f64,
    (x, z): (f64, f64),
    (identity, curve): (u64, Option<u64>),
    own: (f64, f64),
    line: Option<[Point2; 2]>,
) -> Stated {
    use crate::records::feature::patterns::{DesignCircularPatternAxis, DesignPatternAxisEntity};
    use crate::test_support::origin_types::{component_row, origin_design_types};
    let unit = |x, y, z| UnitVector3::normalized(Vector3::new(x, y, z)).unwrap();
    let place = |point| FinitePoint2::new(point).unwrap();
    let (y_axis, z_axis, planar) = match line {
        Some([start, end]) => (
            UnitVector3::Z_AXIS,
            unit(0.0, -1.0, 0.0),
            PlanarCurve::Line {
                start: place(start),
                end: place(end),
            },
        ),
        None => (
            unit(0.0, own.1, 0.0),
            unit(0.0, 0.0, own.1),
            PlanarCurve::Circle {
                center: place(Point2::new(own.0 * 10.0, 0.0)),
                radius: cadmpeg_ir::scalar::PositiveLength::new(6.0).unwrap(),
            },
        ),
    };
    let frame = FrameValue {
        origin: FinitePoint3::ZERO,
        x_axis: UnitVector3::X_AXIS,
        y_axis,
        z_axis,
    };
    let located = |value| Located { value, offset: 0 };
    let mut scope = circular_with(3, angle, Some((false, Vec::new())), false);
    let construction = scope.circular_pattern_construction_mut().unwrap();
    construction.axis_entity = Some(DesignPatternAxisEntity {
        identity: located(identity),
        curve: curve.map(located),
        curve_secondary: None,
    });
    construction.axis = DesignCircularPatternAxis::inline(
        crate::test_support::reals([x, 0.0, 0.0]),
        0,
        [0.0, 0.0, z],
        0,
        Some(7),
        Some(221),
    )
    .unwrap();
    let mut document = Document::new([scope, work_axis(own.0, own.1)]).groups([group(
        0,
        100,
        &[101],
        DesignOperandRole::BODIES_B,
    )]);
    document.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
    document
        .records
        .design_types
        .push(component_row("f3d:Design/MetaStream.dat", [1]));
    let (native, mut entity) = super::split_compact_selection::sketch_line(494, 120, "axis");
    entity.definition = EntityDefinition::Free(planar);
    document.records.sketch_curve_identities.push(native);
    document
        .sketches
        .records
        .push(sketch_in(entity.sketch.clone(), frame));
    document.sketches.entities.push(entity);
    document.stated()
}

#[test]
fn an_axis_selection_picks_the_origin_axis_the_work_axis_or_the_sketch_curve() {
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::selection::PrincipalEntity;
    let origin = || PickTarget::Principal {
        entity: PrincipalEntity::ZAxis,
        container: None,
    };
    let circle = || {
        PickTarget::SketchEntity(SketchEntityId::mint("synthetic:test:sketch-entity#axis").unwrap())
    };
    let work = || datum(&scope_at(DesignFeatureKind::WorkAxis, 459));
    // The own axis of the work axis and of the circle lies along the stored
    // line, against it, and beside it.
    let (along, against, beside) = ((1.0, 1.0), (1.0, -1.0), (2.0, 1.0));
    for ((x, z), (identity, curve), own, target, reversed) in [
        ((0.0, 2.0), (42, None), along, origin(), Some(false)),
        ((0.0, -2.0), (42, None), along, origin(), Some(true)),
        ((1.0, 1.0), (458, None), along, work(), Some(false)),
        ((1.0, 1.0), (458, None), against, work(), Some(true)),
        ((1.0, 1.0), (458, None), beside, work(), None),
        ((1.0, 1.0), (494, Some(120)), along, circle(), Some(false)),
        ((1.0, 1.0), (494, Some(120)), against, circle(), Some(true)),
        ((1.0, 1.0), (494, Some(120)), beside, circle(), None),
    ] {
        let stated = named_axis(x, z, identity, curve, own);
        let input = &axis(&stated).inputs[0];
        assert_eq!(picks(reference(input))[0].target, target);
        assert_eq!(names(reference(input)), [14]);
        assert_eq!(input.reversed, reversed);
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::FeatureCircularPatternControlsAssumed,
                "another line than the stored one"
            ),
            reversed.is_none()
        );
        assert!(!stated.native("layout"));
        assert!(stated.complete());
    }
    // Identity 41 is the origin Y axis, which is not the stored line, and no
    // record of the design has identity 700.
    assert!(named_axis(0.0, 2.0, 41, None, along).lost("the selection of the axis"));
    assert!(named_axis(1.0, 1.0, 700, None, along).native("layout"));
}

/// A work axis or a sketch curve beside the stored line is charged over a full
/// turn too, where the sense decides no placement.
#[test]
fn an_axis_selection_beside_the_stored_line_is_charged_over_a_full_turn() {
    for selection in [(458, None), (494, Some(120))] {
        for (own, charged) in [((1.0, 1.0), false), ((2.0, 1.0), true)] {
            let stated = named_axis_over(std::f64::consts::TAU, (1.0, 1.0), selection, own, None);
            assert_eq!(
                noted_with(
                    &stated,
                    F3dLossCode::FeatureCircularPatternControlsAssumed,
                    "another line than the stored one"
                ),
                charged
            );
        }
    }
}

/// A sketch line gives its own direction from its start to its end.
#[test]
fn a_sketch_line_gives_the_axis_from_its_start_to_its_end() {
    let (low, high) = (Point2::new(10.0, 0.0), Point2::new(10.0, 20.0));
    for (line, reversed) in [([low, high], false), ([high, low], true)] {
        let stated = named_axis_over(1.5, (1.0, 1.0), (494, Some(120)), (1.0, 1.0), Some(line));
        assert_eq!(axis(&stated).inputs[0].reversed, Some(reversed));
        assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    }
}

/// A picked face whose axis lies within the linear tolerance of the design from
/// the stored line gives the axis.
#[test]
fn a_face_axis_within_the_linear_tolerance_is_the_axis_selection() {
    use cadmpeg_ir::geometry::{analytic::CylinderSurface, InlineSurface};
    let linear = cadmpeg_ir::units::Tolerances::default().linear.get();
    for (offset, agrees) in [(0.5 * linear, true), (4.0 * linear, false)] {
        let surface = InlineSurface::Cylinder(
            CylinderSurface::try_new(
                Point3::new(10.0 + offset, 0.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                6.0,
            )
            .unwrap(),
        );
        let (stated, _) = axis_input(6, Some(surface));
        assert_eq!(stated.lost("the selection of the axis"), !agrees);
        assert_eq!(axis(&stated).inputs[0].reversed, agrees.then_some(false));
    }
}
