// SPDX-License-Identifier: Apache-2.0
//! The limits and the rest of a joint in the coordinate of its offset.

use super::*;

const ALIGNED: Option<DesignJointFrameSense> = Some(DesignJointFrameSense::Aligned);
const OPPOSED: Option<DesignJointFrameSense> = Some(DesignJointFrameSense::Opposed);

fn placed(
    code: u32,
    sense: Option<DesignJointFrameSense>,
    offset: [f64; 3],
    angle: f64,
    lanes: DesignJointLimitLanes,
) -> (JointOffset, AxisLimits, Vec<LossNote>) {
    placed_on(on("b"), code, sense, (offset, angle), lanes)
}

fn placed_on(
    second: Operand,
    code: u32,
    sense: Option<DesignJointFrameSense>,
    (offset, angle): ([f64; 3], f64),
    lanes: DesignJointLimitLanes,
) -> (JointOffset, AxisLimits, Vec<LossNote>) {
    placed_within(second, code, sense, (offset, angle, None), lanes)
}

fn placed_within(
    second: Operand,
    code: u32,
    sense: Option<DesignJointFrameSense>,
    (offset, angle, limits): ([f64; 3], f64, Option<ScopeLimits>),
    lanes: DesignJointLimitLanes,
) -> (JointOffset, AxisLimits, Vec<LossNote>) {
    let motion = motion(70, &[code], Some(lanes));
    let mut joint = joint(
        "placed",
        70,
        JointForm::Motion(ScopeMotion {
            kind: motion.kind(),
            angle: finite(angle),
            offset: offset.map(finite),
            limits,
        }),
        [connector(on("a"), STORED), connector(second, STORED)],
    );
    joint.sense = sense;
    let mut features = [unresolved("placed", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            70,
            Source {
                motion: Some(&motion),
                ..Source::default()
            },
        )],
    );
    let JointKind::Motion { offset, limits, .. } = &the_joint(&features[0]).kind else {
        panic!("a motion")
    };
    let [limits] = limits.as_slice() else {
        panic!("one freedom with limits: {limits:?}")
    };
    (offset.clone(), limits.clone(), losses)
}

fn angle(value: f64) -> Dimension<Angle> {
    Dimension::Literal(Angle::new(value).unwrap())
}

fn length(value: f64) -> Dimension<Length> {
    Dimension::Literal(Length::new(value).unwrap())
}

fn turn(axis: FrameAxis, [min, max, rest]: [f64; 3]) -> AxisLimits {
    AxisLimits::Rotation {
        axis,
        limits: Some(Bounds {
            min: Some(angle(min)),
            max: Some(angle(max)),
            ..Bounds::new()
        }),
        rest: Some(angle(rest)),
    }
}

fn slide(axis: FrameAxis, [min, max, rest]: [f64; 3]) -> AxisLimits {
    AxisLimits::Translation {
        axis,
        limits: Some(Bounds {
            min: Some(length(min)),
            max: Some(length(max)),
            ..Bounds::new()
        }),
        rest: Some(length(rest)),
    }
}

#[test]
fn a_range_and_a_rest_count_from_the_offset_position() {
    let offset = [4.0, 6.0, 8.0];
    let range = || lanes((1, 1), -0.5, 1.5, Some((1, 0.25)));
    for (code, angle, aligned, opposed) in [
        (
            2,
            0.75,
            turn(FrameAxis::Z, [-2.25, -0.25, -1.0]),
            turn(FrameAxis::Z, [0.25, 2.25, 1.0]),
        ),
        (
            0,
            0.0,
            turn(FrameAxis::X, [-1.5, 0.5, -0.25]),
            turn(FrameAxis::X, [-1.5, 0.5, -0.25]),
        ),
        (
            1,
            0.0,
            turn(FrameAxis::Y, [-1.5, 0.5, -0.25]),
            turn(FrameAxis::Y, [-0.5, 1.5, 0.25]),
        ),
        (
            6,
            0.0,
            slide(FrameAxis::X, [-19.0, 1.0, -6.5]),
            slide(FrameAxis::X, [-19.0, 1.0, -6.5]),
        ),
        (
            7,
            0.0,
            slide(FrameAxis::Y, [-21.0, -1.0, -8.5]),
            slide(FrameAxis::Y, [1.0, 21.0, 8.5]),
        ),
        (
            8,
            0.75,
            slide(FrameAxis::Z, [-23.0, -3.0, -10.5]),
            slide(FrameAxis::Z, [3.0, 23.0, 10.5]),
        ),
    ] {
        for (sense, expected) in [(ALIGNED, aligned), (OPPOSED, opposed)] {
            let (_, limits, losses) = placed(code, sense, offset, angle, range());
            assert_eq!(limits, expected, "code {code} {sense:?}");
            let charged = sense == OPPOSED && code != 2;
            let charge = charged.then(|| F3dLossCode::AssemblyJointLimitsAssumed.kind());
            assert_eq!(
                crate::test_support::loss_codes(&losses),
                charge.into_iter().collect::<Vec<_>>(),
                "code {code} {sense:?}"
            );
        }
    }
}

#[test]
fn a_scope_range_equal_to_the_stated_range_is_no_second_range() {
    for (sense, stated) in [(ALIGNED, [-2.25, -0.25]), (OPPOSED, [0.25, 2.25])] {
        for (maximum, assumed) in [(1.5, false), (1.25, true)] {
            let scope = ScopeLimits {
                kind: DesignAssemblyLimitKind::Angular,
                minimum: finite(-0.5),
                maximum: finite(maximum),
            };
            let (_, limits, losses) = placed_within(
                on("b"),
                2,
                sense,
                ([4.0, 6.0, 8.0], 0.75, Some(scope)),
                lanes((1, 1), -0.5, 1.5, None),
            );
            assert_eq!(
                limits,
                AxisLimits::Rotation {
                    axis: FrameAxis::Z,
                    limits: Some(Bounds {
                        min: Some(angle(stated[0])),
                        max: Some(angle(stated[1])),
                        ..Bounds::new()
                    }),
                    rest: None,
                }
            );
            assert_eq!(
                crate::test_support::loss_codes(&losses),
                assumed
                    .then(|| F3dLossCode::AssemblyJointLimitsAssumed.kind())
                    .into_iter()
                    .collect::<Vec<_>>(),
                "{sense:?} {maximum}"
            );
        }
    }
}

#[test]
fn the_value_zero_is_the_stated_offset() {
    for sense in [ALIGNED, OPPOSED] {
        let at_zero = || lanes((1, 1), 0.0, 0.0, Some((1, 0.0)));
        let (offset, limits, _) = placed(2, sense, [4.0, 6.0, 8.0], 0.75, at_zero());
        assert_eq!(
            limits,
            AxisLimits::Rotation {
                axis: FrameAxis::Z,
                limits: Some(Bounds {
                    min: offset.angle.clone(),
                    max: offset.angle.clone(),
                    ..Bounds::new()
                }),
                rest: offset.angle,
            }
        );
        for (code, axis) in [(6, FrameAxis::X), (7, FrameAxis::Y), (8, FrameAxis::Z)] {
            let (offset, limits, _) = placed(code, sense, [4.0, 6.0, 8.0], 0.0, at_zero());
            let along = match axis {
                FrameAxis::X => offset.x,
                FrameAxis::Y => offset.y,
                FrameAxis::Z => offset.z,
            };
            assert_eq!(
                limits,
                AxisLimits::Translation {
                    axis,
                    limits: Some(Bounds {
                        min: along.clone(),
                        max: along.clone(),
                        ..Bounds::new()
                    }),
                    rest: along,
                }
            );
        }
    }
}

#[test]
fn a_rest_without_a_range_counts_from_the_offset_position() {
    let rest = lanes((0, 0), 0.0, 0.0, Some((1, 0.5)));
    let (_, limits, losses) = placed(2, ALIGNED, [0.0; 3], 0.25, rest);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        limits,
        AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits: None,
            rest: Some(angle(-0.75)),
        }
    );
}

#[test]
fn a_one_sided_range_changes_side_with_the_sign() {
    for (sense, min, max) in [
        (DesignJointFrameSense::Aligned, None, Some(angle(-1.5))),
        (DesignJointFrameSense::Opposed, Some(angle(1.5)), None),
    ] {
        let mut limits = [AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits: Some(Bounds {
                min: Some(angle(1.0)),
                ..Bounds::new()
            }),
            rest: None,
        }];
        let stated = ScopeMotion {
            kind: JointMotion::Revolute { axis: FrameAxis::Z },
            angle: finite(0.5),
            ..ScopeMotion::RIGID
        };
        place_limits(
            &mut limits,
            &stated,
            sense == DesignJointFrameSense::Opposed,
        );
        assert_eq!(
            limits,
            [AxisLimits::Rotation {
                axis: FrameAxis::Z,
                limits: Some(Bounds {
                    min,
                    max,
                    ..Bounds::new()
                }),
                rest: None,
            }]
        );
    }
}

#[test]
fn a_range_without_a_known_sense_is_charged() {
    let range = || lanes((1, 1), -0.5, 1.5, None);
    for (code, charged) in [(6, false), (8, true)] {
        let external = Operand::external(None, "inserted".to_owned(), Vec::new());
        let (_, limits, losses) = placed_on(external, code, None, ([0.0; 3], 0.0), range());
        let (_, aligned, _) = placed(code, ALIGNED, [0.0; 3], 0.0, range());
        assert_eq!(limits, aligned);
        let expected = charged.then(|| F3dLossCode::AssemblyJointLimitsAssumed.kind());
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            expected.into_iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_range_across_the_angle_offset_stays_as_stored_and_is_charged() {
    let range = lanes((1, 1), -0.5, 1.5, Some((1, 0.25)));
    let (_, limits, losses) = placed(6, ALIGNED, [4.0, 0.0, 0.0], 0.75, range);
    assert_eq!(limits, slide(FrameAxis::X, [-5.0, 15.0, 2.5]));
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointLimitsAssumed.kind()]
    );
}
