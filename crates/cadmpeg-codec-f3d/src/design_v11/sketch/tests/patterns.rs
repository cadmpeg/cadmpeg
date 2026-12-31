//! The circular and rectangular sketch patterns that a design states.

use super::super::{project, Records, Sketches};
use super::*;

fn patterned(
    keys: &[&str],
    relations: Vec<(&str, SketchConstraintDefinition)>,
    width: f64,
) -> (Vec<Stated<Planar>>, Vec<LossNote>) {
    let mut model = model();
    for (key, u) in keys.iter().zip(1..) {
        model.entities.push(drawn(
            key,
            SketchGeometry::point(Point2::new(f64::from(u), 80.0)),
        ));
    }
    for (key, definition) in relations {
        model.constraints.push(related(key, definition));
    }
    let stated: &'static [Parameter] = Box::leak(Box::new([length("width", width)]));
    let parameters = in_scope_of(stated, &["width"]);
    let parameters = parameters.iter().collect::<Vec<_>>();
    let unordered = BTreeSet::new();
    let mut scope = scope(&model, &unordered, &parameters);
    scope.records = Box::leak(Box::new(Records::new(
        &model,
        stated,
        Box::leak(Box::default()),
        &mut Vec::new(),
    )));
    let mut features = [unresolved_sketch(OWNER)];
    let mut out = Sketches::default();
    let mut losses = Vec::new();
    project(&scope, &mut features, &mut out, &mut losses)
        .expect("the session admits the evaluation");
    (out.constraints, losses)
}

fn pattern_of(constraints: &[Stated<Planar>], key: &str) -> SketchPattern<Planar> {
    match &constraints
        .iter()
        .find(|candidate| candidate.id.as_str() == constraint(key))
        .unwrap()
        .relation
    {
        SketchRelation::Pattern(pattern) => (**pattern).clone(),
        relation => panic!("a pattern: {relation:#?}"),
    }
}

fn circular(
    angle: f64,
    step: CircularStep,
    instances: &[(&str, f64)],
) -> SketchConstraintDefinition {
    SketchConstraintDefinition::CircularPattern {
        pattern: SketchCircularPattern {
            center: eid("pc"),
            angle: Angle::new(angle).unwrap(),
            step,
            angle_parameter: None,
            count_parameter: None,
            seed: vec![eid("s0")],
            instances: instances
                .iter()
                .map(|(key, angle)| SketchCircularPatternInstance {
                    angle: NonZeroAngle::new(*angle).unwrap(),
                    entities: vec![eid(key)],
                })
                .collect(),
        },
    }
}

#[test]
fn a_circular_pattern_spans_its_angle_or_steps_onto_its_seed() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let (constraints, losses) = patterned(
        &["pc", "s0", "s1", "s2", "s3", "s4"],
        vec![
            (
                "turn",
                circular(
                    2.0 * PI,
                    CircularStep::PerInstance,
                    &[("s1", FRAC_PI_2), ("s2", PI), ("s3", 3.0 * FRAC_PI_2)],
                ),
            ),
            (
                "rounded",
                circular(
                    2.0 * PI + 5.0e-9,
                    CircularStep::PerInstance,
                    &[("s1", FRAC_PI_2), ("s2", PI), ("s3", 3.0 * FRAC_PI_2)],
                ),
            ),
            (
                "arc",
                circular(
                    FRAC_PI_2,
                    CircularStep::PerGap,
                    &[("s1", FRAC_PI_4), ("s2", FRAC_PI_2)],
                ),
            ),
            (
                "closed",
                circular(
                    2.0 * PI,
                    CircularStep::PerGap,
                    &[
                        ("s1", FRAC_PI_2),
                        ("s2", PI),
                        ("s3", 3.0 * FRAC_PI_2),
                        ("s4", 2.0 * PI),
                    ],
                ),
            ),
        ],
        30.0,
    );
    let instances = |keys: &[&str]| {
        keys.iter()
            .zip(1..)
            .map(|(key, index)| SketchPatternInstance {
                entities: vec![eid(key)],
                ..SketchPatternInstance::new(InstanceIndex(vec![index]))
            })
            .collect::<Vec<_>>()
    };
    let angle = |value: f64| Some(Dimension::Literal(Angle::new(value).unwrap()));
    for (key, spacing, copies) in [
        (
            "turn",
            Spacing::Span {
                count: Some(Dimension::Literal(4)),
                span: angle(2.0 * PI),
            },
            &["s1", "s2", "s3"][..],
        ),
        (
            "rounded",
            Spacing::Span {
                count: Some(Dimension::Literal(4)),
                span: angle(2.0 * PI),
            },
            &["s1", "s2", "s3"],
        ),
        (
            "arc",
            Spacing::Span {
                count: Some(Dimension::Literal(3)),
                span: angle(FRAC_PI_2),
            },
            &["s1", "s2"],
        ),
        (
            "closed",
            Spacing::Pitch {
                count: Some(Dimension::Literal(5)),
                pitch: angle(FRAC_PI_2),
            },
            &["s1", "s2", "s3", "s4"],
        ),
    ] {
        assert_eq!(
            pattern_of(&constraints, key),
            SketchPattern {
                seeds: vec![eid("s0")],
                instances: instances(copies),
                ..SketchPattern::new(SketchPatternLayout::Circular {
                    center: Operand::Entity(eid("pc")),
                    spacing,
                    sides: None,
                })
            }
        );
    }
    for key in ["turn", "arc", "closed"] {
        assert!(!names(
            &losses,
            F3dLossCode::DesignSketchRelationNative,
            &constraint(key)
        ));
    }
}

#[test]
fn a_suppressed_instance_of_a_circular_pattern_has_no_entities_and_counts() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let SketchConstraintDefinition::CircularPattern { mut pattern } = circular(
        2.0 * PI,
        CircularStep::PerInstance,
        &[("s1", FRAC_PI_2), ("s2", PI)],
    ) else {
        panic!("expected a circular pattern")
    };
    pattern.instances.push(SketchCircularPatternInstance {
        angle: NonZeroAngle::new(3.0 * FRAC_PI_2).unwrap(),
        entities: Vec::new(),
    });
    let (constraints, losses) = patterned(
        &["pc", "s0", "s1", "s2"],
        vec![(
            "turn",
            SketchConstraintDefinition::CircularPattern { pattern },
        )],
        30.0,
    );
    let pattern = pattern_of(&constraints, "turn");
    assert!(matches!(
        pattern.layout,
        SketchPatternLayout::Circular {
            spacing: Spacing::Span {
                count: Some(Dimension::Literal(4)),
                ..
            },
            ..
        }
    ));
    assert_eq!(
        pattern
            .instances
            .iter()
            .map(|instance| (instance.entities.len(), instance.suppressed))
            .collect::<Vec<_>>(),
        [(1, None), (1, None), (0, Some(true))]
    );
    assert!(!names(
        &losses,
        F3dLossCode::DesignSketchRelationNative,
        &constraint("turn")
    ));
}

#[test]
fn a_rectangular_pattern_runs_against_a_negative_spacing_and_negates_its_distance() {
    let direction = |u: f64, v: f64, spacing: f64, distance| SketchPatternDirection {
        direction: UnitVector2::new([u, v]).unwrap(),
        spacing: Length::new(spacing).unwrap(),
        distance,
        count_parameter: None,
    };
    let (constraints, losses) = patterned(
        &["r00", "r10", "r01", "r11"],
        vec![(
            "grid",
            SketchConstraintDefinition::RectangularPattern {
                pattern: SketchRectangularPattern {
                    directions: [
                        direction(
                            1.0,
                            0.0,
                            -30.0,
                            Some(SketchPatternDistance::Spacing {
                                parameter: bind("width"),
                            }),
                        ),
                        direction(0.0, 1.0, 4.0, None),
                    ],
                    rows: vec![
                        vec![vec![eid("r00")], vec![eid("r01")]],
                        vec![vec![eid("r10")], vec![eid("r11")]],
                    ],
                },
            },
        )],
        -30.0,
    );
    let instance = |index: [i32; 2], key: &str| SketchPatternInstance {
        entities: vec![eid(key)],
        ..SketchPatternInstance::new(InstanceIndex(index.to_vec()))
    };
    assert_eq!(
        pattern_of(&constraints, "grid"),
        SketchPattern {
            seeds: vec![eid("r00")],
            instances: vec![
                instance([0, 1], "r01"),
                instance([1, 0], "r10"),
                instance([1, 1], "r11"),
            ],
            ..SketchPattern::new(SketchPatternLayout::Linear {
                directions: vec![
                    SketchPatternAxis {
                        direction: Some(PatternDirection::Angle(Dimension::Literal(
                            Angle::new(std::f64::consts::PI).unwrap()
                        ))),
                        ..SketchPatternAxis::new(Spacing::Pitch {
                            count: Some(Dimension::Literal(2)),
                            pitch: Some(Dimension::Negated(bind("width"))),
                        })
                    },
                    SketchPatternAxis {
                        direction: Some(PatternDirection::Angle(Dimension::Literal(
                            Angle::new(std::f64::consts::FRAC_PI_2).unwrap()
                        ))),
                        ..SketchPatternAxis::new(Spacing::Pitch {
                            count: Some(Dimension::Literal(2)),
                            pitch: Some(Dimension::Literal(Length::new(4.0).unwrap())),
                        })
                    },
                ],
            })
        }
    );
    for code in [
        F3dLossCode::DesignSketchRelationNative,
        F3dLossCode::DesignSketchDimensionUnbound,
    ] {
        assert!(!names(&losses, code, &constraint("grid")), "{losses:#?}");
    }
}
