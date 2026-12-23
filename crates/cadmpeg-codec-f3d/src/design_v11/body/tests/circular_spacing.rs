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
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, Vec::new())),
        false,
    )])
    .groups(seeds())
    .stated();
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
}

/// The instance set of a full turn does not depend on the direction of
/// travel (DR-327): a 130-byte axis separator on a full turn with no
/// suppressed instance charges no assumption.
#[test]
fn a_full_turn_with_an_axis_separator_and_no_suppressed_instance_charges_no_assumption() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, Vec::new())),
        true,
    )])
    .groups(seeds())
    .stated();
    assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
}

/// The keys of suppressed instances name positions along the direction of
/// travel, which a 130-byte axis separator may reverse (DR-327): a full turn
/// with a separator and suppressed keys keeps the assumption with the
/// separator wording.
#[test]
fn a_full_turn_with_an_axis_separator_and_suppressed_instances_keeps_the_assumption() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let stated = Document::new([circular_with(
        6,
        std::f64::consts::TAU,
        Some((false, vec![4, 6])),
        true,
    )])
    .groups(seeds())
    .stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing and its separator byte is assumed not to reverse the direction of travel"
    ));
    assert!(stated.lost("a suppressed instance"));
}

/// `circular_suppressed_symmetric.f3d`: a symmetric partial turn has equal
/// steps, and its per-side count and angle stay omitted.
#[test]
fn a_symmetric_partial_turn_with_a_read_payload_has_equal_spacing() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    for (count, keys) in [(5, vec![2, 5]), (4, Vec::new())] {
        let stated = Document::new([circular_with(
            count,
            std::f64::consts::FRAC_PI_2,
            Some((true, keys)),
            false,
        )])
        .groups(seeds())
        .stated();
        assert!(!stated.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
        assert!(stated.lost("the count and angle on each side of the angular run"));
    }
}

#[test]
fn a_symmetric_full_turn_or_an_axis_separator_keeps_the_equal_spacing_assumption() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    for (angle, separator) in [
        (std::f64::consts::TAU, false),
        (std::f64::consts::FRAC_PI_2, true),
    ] {
        let stated = Document::new([circular_with(5, angle, Some((true, Vec::new())), separator)])
            .groups(seeds())
            .stated();
        assert!(noted_with(
            &stated,
            F3dLossCode::FeatureCircularPatternControlsAssumed,
            "equal spacing"
        ));
    }
}

/// A one-sided run that is not a full turn keeps the equal-spacing
/// assumption even when its payload reads (DR-1030).
#[test]
fn a_one_sided_partial_turn_with_a_read_payload_keeps_the_equal_spacing_assumption() {
    let seeds = || [group(0, 100, &[101], DesignOperandRole::BODIES_B)];
    let plain = Document::new([circular_with(
        3,
        std::f64::consts::FRAC_PI_2,
        Some((false, Vec::new())),
        false,
    )])
    .groups(seeds())
    .stated();
    assert!(noted_with(
        &plain,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing (DR-1030)"
    ));
    let separated = Document::new([circular_with(
        3,
        std::f64::consts::FRAC_PI_2,
        Some((false, Vec::new())),
        true,
    )])
    .groups(seeds())
    .stated();
    assert!(noted_with(
        &separated,
        F3dLossCode::FeatureCircularPatternControlsAssumed,
        "equal spacing and its separator byte"
    ));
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
