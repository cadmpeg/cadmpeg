// SPDX-License-Identifier: Apache-2.0

use super::*;

fn noted_with(stated: &Stated, code: F3dLossCode, text: &str) -> bool {
    stated
        .losses
        .iter()
        .any(|loss| loss.code == code.kind() && loss.message.contains(text))
}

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

/// `circular_suppressed.f3d`: six over a full turn with keys 4 and 6
/// suppressed leaves instances at 0, 60, 120 and 240 degrees.
#[test]
fn a_full_turn_with_a_read_payload_spaces_its_instances_by_the_turn_over_the_count() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, vec![4, 6])),
        false,
    )])
    .groups(seeds())
    .stated();
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    let (count, span, sides, skipped) = circular_run(stated);
    assert_eq!(sides, Some(RunSides::One));
    assert_eq!(skipped, [3, 5]);
    assert_angles(
        &span_angles(count, span, &skipped),
        &[0.0, 60.0, 120.0, 240.0],
    );
}

/// Three over a quarter turn place the last instance at the total angle.
#[test]
fn a_partial_turn_with_a_read_payload_places_its_last_instance_at_the_total_angle() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        3,
        std::f64::consts::FRAC_PI_2,
        Some((false, Vec::new())),
        false,
    )])
    .groups(seeds())
    .stated();
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    let (count, span, sides, skipped) = circular_run(stated);
    assert_eq!(sides, Some(RunSides::One));
    assert_angles(&span_angles(count, span, &skipped), &[0.0, 45.0, 90.0]);
}

/// `circular_suppressed_symmetric.f3d`: five over a quarter turn, symmetric,
/// run from minus half the total angle to plus half of it.
#[test]
fn a_symmetric_run_with_a_read_payload_spans_half_the_total_angle_to_each_side() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        5,
        std::f64::consts::FRAC_PI_2,
        Some((true, vec![2, 5])),
        false,
    )])
    .groups(seeds())
    .stated();
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
    assert!(stated.lost("the count and angle on each side of the angular run"));
    let (count, span, sides, _) = circular_run(stated);
    assert!(matches!(sides, Some(RunSides::Symmetric { .. })));
    let step = span.to_degrees() / f64::from(count - 1);
    let angles = span_angles(count, span, &[])
        .iter()
        .map(|angle| angle - span.to_degrees() / 2.0)
        .collect::<Vec<_>>();
    assert!((step - 22.5).abs() < 1e-9);
    assert_angles(&angles, &[-45.0, -22.5, 0.0, 22.5, 45.0]);
}

#[test]
fn a_circular_pattern_without_a_read_payload_assumes_equal_spacing() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let unread = Document::new([circular_with(6, std::f64::consts::TAU, None, false)])
        .groups(seeds())
        .stated();
    assert!(noted_with(
        &unread,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing"
    ));
    let separated = Document::new([circular_with(3, std::f64::consts::FRAC_PI_2, None, true)])
        .groups(seeds())
        .stated();
    assert!(noted_with(
        &separated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing and its separator byte"
    ));
}

#[test]
fn a_read_payload_on_a_separated_partial_axis_keeps_the_travel_assumption() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        3,
        std::f64::consts::FRAC_PI_2,
        Some((false, Vec::new())),
        true,
    )])
    .groups(seeds())
    .stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "separator byte is assumed not to reverse the direction of travel (DR-327)"
    ));
    assert!(!noted_with(
        &stated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing"
    ));
}
