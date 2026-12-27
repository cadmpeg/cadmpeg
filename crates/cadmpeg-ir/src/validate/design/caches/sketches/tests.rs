// SPDX-License-Identifier: Apache-2.0

use crate::validate::design::fixture::{line, point2};
use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use crate::design::dimension::Dimension;
use crate::design::evaluation::EvaluationStatus;
use crate::design::ops::sketch::{
    AngleOperands, BlockInstance, DefiningRole, EntityDefinition, EntityForm, EntityRole, Operand,
    Planar, PlanarCurve, RadialMeasure, Sketch, SketchConstraint, SketchEntity, SketchPlane,
    SketchRelation, SketchSolve,
};
use crate::design::parameter::ParameterValue;
use crate::design::units::{Quantity, ValueKind};
use crate::document::CadIr;
use crate::report::Severity;
use crate::scalar::{Angle, FiniteReal, Length, PositiveAngle, PositiveLength};
use crate::transform::Transform2;
use crate::units::UnitVector2;
use crate::validate::design::fixture::{design_findings, document, id, parameter};

const LINEAR: f64 = 1.0 / 1024.0;
const ANGULAR: f64 = 1.0 / 1024.0;

const MISSES: &str = "design.solved-sketch-geometry-misses-constraint";

fn entity(key: &str, curve: PlanarCurve, roles: Vec<EntityRole<Planar>>) -> SketchEntity<Planar> {
    SketchEntity {
        id: id("sketch-entity", key),
        sketch: id("sketch", "profile"),
        definition: EntityDefinition::Free(curve),
        roles,
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn on(key: &str) -> Operand<Planar> {
    Operand::Entity(id("sketch-entity", key))
}

fn sketched(
    entities: Vec<SketchEntity<Planar>>,
    relation: Option<SketchRelation<Planar>>,
) -> CadIr {
    let mut ir = document();
    ir.tolerances.linear = PositiveLength::new(LINEAR).unwrap();
    ir.tolerances.angular = PositiveAngle::new(ANGULAR).unwrap();
    ir.design.sketches.push(Sketch {
        loops: Vec::new(),
        id: id("sketch", "profile"),
        owner: id("feature", "extrude"),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    ir.design.sketch_entities = entities;
    ir.design.sketch_constraints = relation
        .into_iter()
        .map(|relation| SketchConstraint {
            id: id("sketch-constraint", "c"),
            sketch: id("sketch", "profile"),
            relation,
            name: None,
            active: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        })
        .collect();
    ir
}

fn warnings(ir: &CadIr, rule: &str) -> Vec<Option<String>> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| finding.severity == Severity::Warning && finding.rule.as_str() == rule)
        .map(|finding| finding.entity)
        .collect()
}

fn on_line(offset: f64) -> CadIr {
    sketched(
        vec![
            entity("line", line([0.0, 0.0], [10.0, 0.0]), Vec::new()),
            entity("point", PlanarCurve::Point(point2(5.0, offset)), Vec::new()),
        ],
        Some(SketchRelation::Coincident {
            a: on("point"),
            b: on("line"),
        }),
    )
}

#[test]
fn a_point_coincident_with_a_line_lies_on_it() {
    assert!(warnings(&on_line(0.0), MISSES).is_empty());
    assert!(warnings(&on_line(LINEAR), MISSES).is_empty());
    assert_eq!(
        warnings(&on_line(2.0 * LINEAR), MISSES),
        vec![Some("test:design:sketch-constraint#c".to_owned())]
    );
    let mut stale = on_line(2.0 * LINEAR);
    stale.design.sketches[0].solve.status = EvaluationStatus::Stale;
    assert!(warnings(&stale, MISSES).is_empty());
}

fn distance(value: Dimension<Length>, cached: Option<f64>) -> CadIr {
    let mut ir = sketched(
        vec![
            entity("a", PlanarCurve::Point(point2(0.0, 0.0)), Vec::new()),
            entity("b", PlanarCurve::Point(point2(10.0, 0.0)), Vec::new()),
        ],
        Some(SketchRelation::Distance {
            a: on("a"),
            b: on("b"),
            along: None,
            doubled: None,
            value,
        }),
    );
    let mut bound = parameter("d", ValueKind::Quantity(Quantity::LENGTH));
    bound.value = cached.map(|value| ParameterValue::Number(FiniteReal::new(value).unwrap()));
    ir.design.parameters.push(bound);
    ir
}

#[test]
fn a_distance_reads_its_literal_or_its_parameter_cache() {
    let literal = |value: f64| Dimension::Literal(Length::new(value).unwrap());
    assert!(warnings(&distance(literal(10.0), None), MISSES).is_empty());
    assert!(warnings(&distance(literal(10.0 + LINEAR), None), MISSES).is_empty());
    assert_eq!(
        warnings(&distance(literal(10.0 + 2.0 * LINEAR), None), MISSES).len(),
        1
    );
    let bound = || Dimension::Parameter(id("parameter", "d"));
    assert!(warnings(&distance(bound(), Some(10.0)), MISSES).is_empty());
    assert_eq!(warnings(&distance(bound(), Some(11.0)), MISSES).len(), 1);
    assert!(warnings(&distance(bound(), None), MISSES).is_empty());
}

#[test]
fn a_radial_dimension_and_an_angle_read_their_circle_and_lines() {
    let circle = PlanarCurve::Circle {
        center: point2(1.0, 1.0),
        radius: PositiveLength::new(5.0).unwrap(),
    };
    let diameter = |value: f64| {
        sketched(
            vec![entity("circle", circle.clone(), Vec::new())],
            Some(SketchRelation::Radial {
                of: id("sketch-entity", "circle"),
                measure: RadialMeasure::Diameter,
                value: Dimension::Literal(Length::new(value).unwrap()),
            }),
        )
    };
    assert!(warnings(&diameter(10.0), MISSES).is_empty());
    assert_eq!(warnings(&diameter(11.0), MISSES).len(), 1);

    let angle = |value: f64| {
        sketched(
            vec![
                entity("x", line([0.0, 0.0], [1.0, 0.0]), Vec::new()),
                entity("y", line([0.0, 0.0], [0.0, 1.0]), Vec::new()),
            ],
            Some(SketchRelation::Angle {
                between: AngleOperands::Between([on("x"), on("y")]),
                sector: None,
                value: Dimension::Literal(Angle::new(value).unwrap()),
            }),
        )
    };
    assert!(warnings(&angle(FRAC_PI_2), MISSES).is_empty());
    assert!(warnings(&angle(3.0 * FRAC_PI_2), MISSES).is_empty());
    assert_eq!(warnings(&angle(1.0), MISSES).len(), 1);
}

#[test]
fn a_point_lies_at_the_end_of_the_curve_it_bounds() {
    let ended = |v: f64| {
        let role = EntityRole {
            of: id("sketch-entity", "line"),
            role: DefiningRole::End,
        };
        sketched(
            vec![
                entity("line", line([0.0, 0.0], [10.0, 0.0]), Vec::new()),
                entity("end", PlanarCurve::Point(point2(10.0, v)), vec![role]),
            ],
            None,
        )
    };
    let rule = "design.point-entity";
    assert!(warnings(&ended(LINEAR), rule).is_empty());
    assert_eq!(
        warnings(&ended(2.0 * LINEAR), rule),
        vec![Some("test:design:sketch-entity#end".to_owned())]
    );
}

#[test]
fn a_point_lies_at_the_end_of_an_unclamped_spline_and_of_a_derived_curve() {
    use crate::geometry::pcurve::PcurveNurbs;

    let spline = PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            2,
            (0..7).map(f64::from).collect::<Vec<_>>(),
            [[0.0, 0.0], [2.0, 4.0], [6.0, 4.0], [8.0, 0.0]]
                .map(|[u, v]| crate::math::Point2::new(u, v))
                .to_vec(),
            None,
            false,
        )
        .unwrap(),
    );
    let mut instanced = entity("curve", line([1.0, 2.0], [10.0, 0.0]), Vec::new());
    instanced.definition = EntityDefinition::Defined {
        form: Box::new(EntityForm::Instanced {
            instance: id("sketch-entity", "block"),
            of: id("sketch-entity", "source"),
        }),
        solved: Some(line([1.0, 2.0], [10.0, 0.0])),
    };
    for curve in [entity("curve", spline, Vec::new()), instanced] {
        let started = |v: f64| {
            let role = EntityRole {
                of: id("sketch-entity", "curve"),
                role: DefiningRole::Start,
            };
            sketched(
                vec![
                    curve.clone(),
                    entity("start", PlanarCurve::Point(point2(1.0, v)), vec![role]),
                ],
                None,
            )
        };
        let rule = "design.point-entity";
        assert!(warnings(&started(2.0), rule).is_empty());
        assert_eq!(
            warnings(&started(50.0), rule),
            vec![Some("test:design:sketch-entity#start".to_owned())]
        );
    }
}

#[test]
fn a_point_lies_at_the_center_of_the_conic_it_centers() {
    let center = point2(3.0, 4.0);
    let major = UnitVector2::new([1.0, 0.0]).unwrap();
    let radii = [2.0, 1.0].map(|radius| PositiveLength::new(radius).unwrap());
    for conic in [
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range: None,
        },
        PlanarCurve::Hyperbola {
            center,
            major,
            radii,
            range: None,
        },
    ] {
        let centered = |v: f64| {
            let role = EntityRole {
                of: id("sketch-entity", "conic"),
                role: DefiningRole::Center,
            };
            sketched(
                vec![
                    entity("conic", conic.clone(), Vec::new()),
                    entity("center", PlanarCurve::Point(point2(3.0, v)), vec![role]),
                ],
                None,
            )
        };
        let rule = "design.point-entity";
        assert!(warnings(&centered(4.0 + LINEAR), rule).is_empty());
        assert_eq!(
            warnings(&centered(4.0 + 2.0 * LINEAR), rule),
            vec![Some("test:design:sketch-entity#center".to_owned())]
        );
    }
}

#[test]
fn a_direction_reads_the_linear_tolerance_of_its_segment_ends() {
    let perpendicular = |lean: f64| {
        sketched(
            vec![
                entity("a", line([0.0, 0.0], [10.0, 0.0]), Vec::new()),
                entity("b", line([0.0, 0.0], [lean, 10.0]), Vec::new()),
            ],
            Some(SketchRelation::Perpendicular {
                a: on("a"),
                b: on("b"),
            }),
        )
    };
    assert!(warnings(&perpendicular(0.0), MISSES).is_empty());
    assert!(warnings(&perpendicular(2.0 * LINEAR), MISSES).is_empty());
    assert_eq!(warnings(&perpendicular(20.0 * LINEAR), MISSES).len(), 1);
}

#[test]
fn inactive_constraints_do_not_check_solved_geometry() {
    let mut ir = on_line(2.0 * LINEAR);
    assert_eq!(warnings(&ir, MISSES).len(), 1);
    ir.design.sketch_constraints[0].active = Some(Dimension::Literal(false));
    assert!(warnings(&ir, MISSES).is_empty());
    ir.design.sketch_constraints[0].active = Some(Dimension::Literal(true));
    assert_eq!(warnings(&ir, MISSES).len(), 1);
    let mut active = parameter("active", ValueKind::Boolean);
    active.value = Some(ParameterValue::Boolean(false));
    ir.design.parameters.push(active);
    ir.design.sketch_constraints[0].active = Some(Dimension::Parameter(id("parameter", "active")));
    assert!(warnings(&ir, MISSES).is_empty());
    ir.design.parameters.last_mut().unwrap().value = Some(ParameterValue::Boolean(true));
    assert_eq!(warnings(&ir, MISSES).len(), 1);
}

#[test]
fn spatial_constraints_check_current_active_geometry() {
    use crate::design::ops::sketch::{BoundedCurve, Spatial, SpatialCurve, SpatialSketch};
    use crate::geometry::{analytic::LineCurve, InlineCurve};
    use crate::math::{Point3, Vector3};
    use crate::topology::IncreasingParameterInterval;
    use crate::units::FinitePoint3;

    let mut ir = document();
    ir.design.spatial_sketches.push(SpatialSketch {
        id: id("spatial-sketch", "s"),
        owner: id("feature", "extrude"),
        name: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    let entity = |key, x| SketchEntity::<Spatial> {
        id: id("spatial-sketch-entity", key),
        sketch: id("spatial-sketch", "s"),
        definition: EntityDefinition::Free(SpatialCurve::Point(
            FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap(),
        )),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    };
    ir.design
        .spatial_sketch_entities
        .extend([entity("a", 0.0), entity("b", 1.0)]);
    ir.design
        .spatial_sketch_constraints
        .push(SketchConstraint::<Spatial> {
            id: id("spatial-sketch-constraint", "c"),
            sketch: id("spatial-sketch", "s"),
            relation: SketchRelation::Coincident {
                a: Operand::Entity(id("spatial-sketch-entity", "a")),
                b: Operand::Entity(id("spatial-sketch-entity", "b")),
            },
            name: None,
            active: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
    let warnings = |ir: &CadIr| {
        design_findings(ir)
            .iter()
            .filter(|f| {
                f.rule.as_str() == "design.solved-spatial-sketch-geometry-misses-constraint"
                    && f.severity == Severity::Warning
            })
            .count()
    };
    assert_eq!(warnings(&ir), 1);
    ir.design.spatial_sketch_constraints[0].active = Some(Dimension::Literal(false));
    assert_eq!(warnings(&ir), 0);
    ir.design.spatial_sketch_constraints[0].active = None;
    ir.design.spatial_sketch_entities[1] = entity("b", 0.0);
    assert_eq!(warnings(&ir), 0);
    ir.design.spatial_sketch_entities[1] = entity("b", 1.0);
    ir.design.spatial_sketches[0].solve.status = EvaluationStatus::Stale;
    assert_eq!(warnings(&ir), 0);

    ir.design.spatial_sketches[0].solve.status = EvaluationStatus::Current;
    ir.design.spatial_sketch_entities[0].definition =
        EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Line(
                LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            ),
            range: Some(IncreasingParameterInterval::new([0.0, 2.0]).unwrap()),
        }));
    ir.design.spatial_sketch_constraints[0].relation = SketchRelation::Length {
        of: vec![id("spatial-sketch-entity", "a")],
        value: Dimension::Literal(Length::new(3.0).unwrap()),
    };
    assert_eq!(warnings(&ir), 1);
    ir.design.spatial_sketch_constraints[0].relation = SketchRelation::Length {
        of: vec![id("spatial-sketch-entity", "a")],
        value: Dimension::Literal(Length::new(2.0).unwrap()),
    };
    assert_eq!(warnings(&ir), 0);

    let line = |key, along_y: bool| SketchEntity::<Spatial> {
        id: id("spatial-sketch-entity", key),
        sketch: id("spatial-sketch", "s"),
        definition: EntityDefinition::Free(SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Line(
                LineCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    if along_y {
                        Vector3::new(0.0, 1.0, 0.0)
                    } else {
                        Vector3::new(1.0, 0.0, 0.0)
                    },
                )
                .unwrap(),
            ),
            range: Some(IncreasingParameterInterval::new([0.0, 2.0]).unwrap()),
        })),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    };
    ir.design.spatial_sketch_entities = vec![line("a", false), line("b", true)];
    ir.design.spatial_sketch_constraints[0].relation = SketchRelation::Parallel {
        a: Operand::Entity(id("spatial-sketch-entity", "a")),
        b: Operand::Entity(id("spatial-sketch-entity", "b")),
    };
    assert_eq!(warnings(&ir), 1);
    ir.design.spatial_sketch_constraints[0].relation = SketchRelation::Perpendicular {
        a: Operand::Entity(id("spatial-sketch-entity", "a")),
        b: Operand::Entity(id("spatial-sketch-entity", "b")),
    };
    assert_eq!(warnings(&ir), 0);

    ir.design.spatial_sketch_entities = vec![entity("a", 0.0), entity("b", 1.0)];
    let mut span = parameter("span", ValueKind::Quantity(Quantity::LENGTH));
    span.value = Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()));
    ir.design.parameters.push(span);
    ir.design.spatial_sketch_constraints[0].relation = SketchRelation::Distance {
        a: Operand::Entity(id("spatial-sketch-entity", "a")),
        b: Operand::Entity(id("spatial-sketch-entity", "b")),
        along: None,
        doubled: None,
        value: Dimension::Parameter(id("parameter", "span")),
    };
    assert_eq!(warnings(&ir), 0);
    ir.design.parameters.last_mut().unwrap().value =
        Some(ParameterValue::Number(FiniteReal::new(5.0).unwrap()));
    assert_eq!(warnings(&ir), 1);
    ir.design.configurations[0].overrides.parameters.insert(
        id("parameter", "span"),
        crate::design::configuration::ParameterOverride {
            expression: None,
            value: Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap())),
        },
    );
    assert_eq!(warnings(&ir), 0);
    ir.design.spatial_sketch_constraints[0].relation = SketchRelation::Equal {
        members: vec![
            Operand::Entity(id("spatial-sketch-entity", "a")),
            Operand::Entity(id("spatial-sketch-entity", "b")),
        ],
    };
    ir.design.spatial_sketch_entities = vec![line("a", false), line("b", false)];
    assert_eq!(warnings(&ir), 0);
    if let EntityDefinition::Free(SpatialCurve::Bounded(curve)) =
        &mut ir.design.spatial_sketch_entities[1].definition
    {
        curve.range = Some(IncreasingParameterInterval::new([0.0, 4.0]).unwrap());
    }
    assert_eq!(warnings(&ir), 1);
}

#[test]
fn the_distance_between_parallel_lines_is_read_within_the_angular_tolerance() {
    let apart = |second: PlanarCurve, value: f64| {
        let ir = sketched(
            vec![
                entity("a", line([0.0, 0.0], [10.0, 0.0]), Vec::new()),
                entity("b", second, Vec::new()),
            ],
            Some(SketchRelation::Distance {
                a: on("a"),
                b: on("b"),
                along: None,
                doubled: None,
                value: Dimension::Literal(Length::new(value).unwrap()),
            }),
        );
        warnings(&ir, MISSES).len()
    };
    let exact = || line([0.0, 5.0], [10.0, 5.0]);
    assert_eq!(apart(exact(), 5.0), 0);
    assert_eq!(apart(exact(), 5.0 + 2.0 * LINEAR), 1);
    let turned = || line([0.0, 5.0], [10.0, 5.0 + 5.0 * ANGULAR]);
    for value in [5.0, 5.0 + 5.0 * ANGULAR] {
        assert_eq!(apart(turned(), value), 0);
    }
    assert_eq!(apart(turned(), 4.0), 1);
    assert_eq!(apart(turned(), 6.0), 1);
    let crossing = line([0.0, 5.0], [10.0, 6.0]);
    assert_eq!(apart(crossing, 1.0), 0);
    let unbounded = PlanarCurve::InfiniteLine {
        through: point2(1000.0, 5.0),
        direction: crate::units::UnitVector2::new([1.0, 0.0]).unwrap(),
    };
    assert_eq!(apart(unbounded.clone(), 5.0), 0);
    assert_eq!(apart(unbounded, 6.0), 1);
}

#[test]
fn a_segment_far_along_a_parallel_line_is_read_at_its_ends() {
    let ir = |value: f64| {
        sketched(
            vec![
                entity("a", line([0.0, 0.0], [1.0, LINEAR]), Vec::new()),
                entity("b", line([1000.0, 5.0], [1001.0, 5.0]), Vec::new()),
            ],
            Some(SketchRelation::Distance {
                a: on("a"),
                b: on("b"),
                along: None,
                doubled: None,
                value: Dimension::Literal(Length::new(value).unwrap()),
            }),
        )
    };
    assert!(warnings(&ir(5.0), MISSES).is_empty());
    assert_eq!(warnings(&ir(50.0), MISSES).len(), 1);
}

#[test]
fn a_length_is_the_sum_of_its_lines() {
    let sized = |value: f64| {
        let ir = sketched(
            vec![
                entity("a", line([0.0, 0.0], [3.0, 4.0]), Vec::new()),
                entity("b", line([3.0, 4.0], [3.0, 6.0]), Vec::new()),
            ],
            Some(SketchRelation::Length {
                of: ["a", "b"].map(|key| id("sketch-entity", key)).to_vec(),
                value: Dimension::Literal(Length::new(value).unwrap()),
            }),
        );
        warnings(&ir, MISSES).len()
    };
    assert_eq!(sized(7.0), 0);
    assert_eq!(sized(7.0 + 2.0 * LINEAR), 1);
}

#[test]
fn a_block_instance_placement_agrees_with_its_insertion_and_resolved_operands() {
    let instance = |angle: Option<f64>, scale: Option<f64>, placement: Transform2| SketchEntity {
        id: id("sketch-entity", "inst"),
        sketch: id("sketch", "profile"),
        definition: EntityDefinition::Defined {
            form: Box::new(EntityForm::BlockInstance(BlockInstance {
                block: id("sketch", "block"),
                angle: angle.map(|value| Dimension::Literal(Angle::new(value).unwrap())),
                scale: scale.map(|value| Dimension::Literal(FiniteReal::new(value).unwrap())),
                placement: Some(placement),
            })),
            solved: None,
        },
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    };
    let insertion = |u: f64, v: f64| {
        entity(
            "pt",
            PlanarCurve::Point(point2(u, v)),
            vec![EntityRole {
                of: id("sketch-entity", "inst"),
                role: DefiningRole::Insertion,
            }],
        )
    };
    let (sin, cos) = FRAC_PI_2.sin_cos();
    let uniform =
        Transform2::affine([[2.0 * cos, -2.0 * sin, 5.0], [2.0 * sin, 2.0 * cos, -3.0]]).unwrap();
    let ok = sketched(
        vec![
            instance(Some(FRAC_PI_2), Some(2.0), uniform),
            insertion(5.0, -3.0),
        ],
        None,
    );
    let insertion_rule = "design.point-entity";
    let placement_rule = "design.blockinstance-placement-not-angle-scale";
    assert!(warnings(&ok, insertion_rule).is_empty());
    assert!(warnings(&ok, placement_rule).is_empty());

    let bad_insertion = sketched(
        vec![
            instance(Some(FRAC_PI_2), Some(2.0), uniform),
            insertion(5.0 + 2.0 * LINEAR, -3.0),
        ],
        None,
    );
    assert_eq!(warnings(&bad_insertion, insertion_rule).len(), 1);
    assert!(warnings(&bad_insertion, placement_rule).is_empty());
    let mut solved = bad_insertion;
    let EntityDefinition::Defined { solved: curve, .. } =
        &mut solved.design.sketch_entities[0].definition
    else {
        panic!("the block instance is a defined entity");
    };
    *curve = Some(PlanarCurve::Point(point2(5.0, -3.0)));
    assert_eq!(warnings(&solved, insertion_rule).len(), 1);

    let bad_linear = sketched(
        vec![
            instance(Some(0.0), Some(2.0), uniform),
            insertion(5.0, -3.0),
        ],
        None,
    );
    assert_eq!(warnings(&bad_linear, placement_rule).len(), 1);

    let non_uniform = Transform2::affine([[2.0, 0.5, 5.0], [0.0, -3.0, -3.0]]).unwrap();
    let absent_operands = sketched(
        vec![instance(None, None, non_uniform), insertion(5.0, -3.0)],
        None,
    );
    assert!(warnings(&absent_operands, insertion_rule).is_empty());
    assert!(warnings(&absent_operands, placement_rule).is_empty());

    let mut stale = bad_linear;
    stale.design.sketches[0].solve.status = EvaluationStatus::Stale;
    assert!(warnings(&stale, placement_rule).is_empty());
}
