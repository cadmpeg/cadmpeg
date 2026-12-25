// SPDX-License-Identifier: Apache-2.0

use super::*;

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
        assert_eq!(axis_sense(&stated), (Some(sense), 0));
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
    assert_eq!(axis_sense(&stated), (Some(-1.0), 0));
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
        assert_eq!(axis_sense(&stated), (Some(sense), 0));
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
/// 221-byte record of each entity kind and in a 220-byte record. Another record
/// form keeps the assumption (DR-338). The stated axis stays.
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
        (6, 195, false),
        (7, 195, false),
        (7, 215, false),
        (7, 241, false),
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
