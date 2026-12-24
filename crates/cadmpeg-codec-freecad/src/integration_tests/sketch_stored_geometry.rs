// SPDX-License-Identifier: Apache-2.0
//! The sketches of stored files against the values and the shapes that the
//! same files store.

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::path::Path;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, DistanceAxis, EntityDefinition, Operand, Planar, PlanarCurve,
    RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::CadIr;

use crate::test_support::decode_valid;

const LENGTH_TOLERANCE: f64 = 1.0e-6;
const ANGLE_TOLERANCE: f64 = 1.0e-9;
const POINT_TOLERANCE: f64 = 1.0e-9;

/// The files with sketch constraints and the number of dimensions each
/// stores: distances, angles, radii, and diameters.
const DIMENSIONS: &[(&str, usize)] = &[
    ("cam/cam-1.0.2", 20),
    ("cam/cam-1.1.4", 25),
    ("cam/cam-loose-1.0.2", 5),
    ("cam/cam-loose-1.1.4", 10),
    ("cam/cam-stock-1.1.4", 35),
    ("core_design_product", 2),
    ("design_history", 3),
    ("named_constraint_0.21.2_N10a", 2),
    ("named_constraint_0.21.2_N11a", 2),
    ("named_constraint_0.21.2_P12a", 2),
    ("named_constraint_1.0.2_N10a", 2),
    ("named_constraint_1.0.2_N11a", 2),
    ("named_constraint_1.0.2_P12a", 2),
    ("named_constraint_1.1.4_N10a", 2),
    ("named_constraint_1.1.4_N11a", 2),
    ("named_constraint_1.1.4_P12a", 2),
    ("recipe-0.21.2-F14b", 2),
    ("recipe-0.21.2-F14d", 2),
    ("recipe-1.0.2-F14b", 2),
    ("recipe-1.0.2-F14d", 2),
    ("recipe-1.1.4-F14b", 2),
    ("recipe-1.1.4-F14d", 2),
    ("recipes/0.21.2-F06b", 3),
    ("recipes/0.21.2-S02f", 2),
    ("recipes/0.21.2-S08a", 2),
    ("recipes/0.21.2-S12a", 8),
    ("recipes/1.0.2-F06b", 3),
    ("recipes/1.0.2-S02f", 2),
    ("recipes/1.1.4-F06b", 3),
    ("recipes/1.1.4-F15b", 3),
    ("recipes/1.1.4-F15c", 3),
    ("recipes/1.1.4-S02a", 2),
    ("recipes/1.1.4-S02b", 2),
    ("recipes/1.1.4-S02c", 2),
    ("recipes/1.1.4-S02d", 2),
    ("recipes/1.1.4-S02e", 2),
    ("recipes/1.1.4-S02f", 2),
    ("recipes/1.1.4-S02g", 2),
    ("recipes/1.1.4-S03a", 2),
    ("recipes/1.1.4-S06a", 2),
    ("recipes/1.1.4-S08a", 2),
    ("recipes/1.1.4-S09a", 6),
    ("recipes/1.1.4-S11a", 2),
    ("recipes/1.1.4-S12a", 8),
    ("sketch_constraints", 7),
];

fn fixture(name: &str) -> CadIr {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures")
        .join(format!("{name}.FCStd"));
    decode_valid(&std::fs::read(path).unwrap_or_else(|error| panic!("{name}: {error}")))
}

/// The solved curves and the parameter values of a document.
struct Solved<'a> {
    curves: BTreeMap<&'a str, &'a PlanarCurve>,
    parameters: BTreeMap<&'a ParameterId, f64>,
}

impl<'a> Solved<'a> {
    fn of(ir: &'a CadIr) -> Self {
        Self {
            curves: ir
                .design
                .sketch_entities
                .iter()
                .filter_map(|entity| match &entity.definition {
                    EntityDefinition::Free(curve) => Some((entity.id.as_str(), curve)),
                    EntityDefinition::Defined { .. } => None,
                })
                .collect(),
            parameters: ir
                .design
                .parameters
                .iter()
                .filter_map(|parameter| match &parameter.value {
                    Some(ParameterValue::Number(value)) => Some((&parameter.id, value.get())),
                    _ => None,
                })
                .collect(),
        }
    }

    fn value<T>(&self, dimension: &Dimension<T>) -> f64 {
        let Dimension::Parameter(parameter) = dimension else {
            panic!("a sketch dimension binds its parameter")
        };
        self.parameters[parameter]
    }

    fn point(&self, operand: &Operand<Planar>) -> Option<[f64; 2]> {
        match operand {
            Operand::Frame(PrincipalEntity::Origin) => Some([0.0, 0.0]),
            Operand::Entity(id) => match self.curves[id.as_str()] {
                PlanarCurve::Point(point) => Some([point.get().u, point.get().v]),
                _ => None,
            },
            _ => None,
        }
    }

    /// A point of the line `operand` and its direction.
    fn line(&self, operand: &Operand<Planar>) -> Option<[[f64; 2]; 2]> {
        match operand {
            Operand::Frame(PrincipalEntity::XAxis) => Some([[0.0, 0.0], [1.0, 0.0]]),
            Operand::Frame(PrincipalEntity::YAxis) => Some([[0.0, 0.0], [0.0, 1.0]]),
            Operand::Entity(id) => match self.curves[id.as_str()] {
                PlanarCurve::Line { start, end } => {
                    let (start, end) = (start.get(), end.get());
                    Some([[start.u, start.v], [end.u - start.u, end.v - start.v]])
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The bound value of a dimension, the same quantity measured on the
    /// solved curves, and the tolerance of the two.
    fn dimension(&self, relation: &SketchRelation<Planar>) -> Option<[f64; 3]> {
        match relation {
            SketchRelation::Distance {
                a, b, along, value, ..
            } => {
                let first = self.point(a).expect("the first point of a distance");
                let measured = match (self.point(b), along) {
                    (Some(second), Some(DistanceAxis::Horizontal)) => second[0] - first[0],
                    (Some(second), Some(DistanceAxis::Vertical)) => second[1] - first[1],
                    (Some(second), None | Some(DistanceAxis::Aligned)) => {
                        (second[0] - first[0]).hypot(second[1] - first[1])
                    }
                    (None, None) => {
                        let [through, [x, y]] = self.line(b).expect("a point or a line");
                        (x * (first[1] - through[1]) - y * (first[0] - through[0])).abs()
                            / x.hypot(y)
                    }
                    form => panic!("{form:?}"),
                };
                Some([self.value(value), measured, LENGTH_TOLERANCE])
            }
            SketchRelation::Radial { of, measure, value } => {
                let radius = match self.curves[of.as_str()] {
                    PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. } => {
                        radius.get()
                    }
                    curve => panic!("{curve:?}"),
                };
                let measured = match measure {
                    RadialMeasure::Radius => radius,
                    RadialMeasure::Diameter => 2.0 * radius,
                    other => panic!("{other:?}"),
                };
                Some([self.value(value), measured, LENGTH_TOLERANCE])
            }
            SketchRelation::Angle {
                between: AngleOperands::Between([a, b]),
                sector:
                    Some(AngleSector::Directed {
                        second_reversed,
                        clockwise: false,
                    }),
                value,
            } => {
                let direction = |operand| {
                    let [_, [x, y]] = self.line(operand).expect("a line of an angle");
                    y.atan2(x)
                };
                let turn = if *second_reversed { TAU / 2.0 } else { 0.0 };
                let expected = self.value(value).rem_euclid(TAU);
                let measured = (direction(b) + turn - direction(a)).rem_euclid(TAU);
                // The two sides of a full turn are one angle.
                let measured = if (measured - expected).abs() > TAU / 2.0 {
                    measured - TAU * (measured - expected).signum()
                } else {
                    measured
                };
                Some([expected, measured, ANGLE_TOLERANCE])
            }
            _ => None,
        }
    }
}

/// Each driving dimension of each file agrees with the solved geometry that
/// the file stores, with the sign and the sector that its relation states.
#[test]
fn stored_sketch_geometry_agrees_with_its_dimensions() {
    let mut disagreements = Vec::new();
    for (name, stored) in DIMENSIONS {
        let ir = fixture(name);
        let solved = Solved::of(&ir);
        let mut measured_dimensions = 0;
        for constraint in &ir.design.sketch_constraints {
            if constraint.active == Some(Dimension::Literal(false)) {
                continue;
            }
            let Some([expected, measured, tolerance]) = solved.dimension(&constraint.relation)
            else {
                continue;
            };
            measured_dimensions += 1;
            if (expected - measured).abs() > tolerance {
                disagreements.push(format!(
                    "{name} {}: stores {expected}, its geometry measures {measured}",
                    constraint.id
                ));
            }
        }
        assert_eq!(measured_dimensions, *stored, "{name}");
        disagreements.extend(
            cadmpeg_ir::validate_neutral(&ir)
                .expect("validate the neutral model")
                .findings
                .into_iter()
                .filter(|finding| {
                    finding.rule.as_str() == "design.solved-sketch-geometry-misses-constraint"
                })
                .map(|finding| format!("{name}: {}", finding.message)),
        );
    }
    assert_eq!(disagreements, Vec::<String>::new());
}

/// The arc and the line that a perpendicular constraint joins at their ends
/// have one end point, and the line passes through the center of the arc. No
/// other constraint of the sketch joins the two ends.
#[test]
fn a_stored_perpendicularity_at_two_ends_shares_the_end_point() {
    for (name, id) in [
        (
            "cam/cam-1.0.2",
            "fcstd:design:sketch-constraint#Sketch002:17",
        ),
        (
            "cam/cam-1.1.4",
            "fcstd:design:sketch-constraint#Sketch003:17",
        ),
    ] {
        let ir = fixture(name);
        let solved = Solved::of(&ir);
        let relation = |id: &str| {
            &ir.design
                .sketch_constraints
                .iter()
                .find(|constraint| constraint.id.as_str() == id)
                .unwrap_or_else(|| panic!("{name}: {id}"))
                .relation
        };
        let SketchRelation::Perpendicular {
            a: Operand::Entity(arc),
            b: line,
        } = relation(id)
        else {
            panic!("{name}: {:?}", relation(id))
        };
        let PlanarCurve::Arc { center, .. } = solved.curves[arc.as_str()] else {
            panic!("{name}: {arc}")
        };
        let [through, [x, y]] = solved.line(line).expect("the line");
        let center = center.get();
        let offset = (x * (center.v - through[1]) - y * (center.u - through[0])) / x.hypot(y);
        assert!(offset.abs() < POINT_TOLERANCE, "{name}: {offset}");
        let SketchRelation::Coincident { a, b } = relation(&format!("{id}:ends")) else {
            panic!("{name}: the ends")
        };
        let [a_at, b_at] = [a, b].map(|end| solved.point(end).expect("an end point"));
        assert!((a_at[0] - b_at[0]).hypot(a_at[1] - b_at[1]) < POINT_TOLERANCE);
        let joined = ir
            .design
            .sketch_constraints
            .iter()
            .filter(|constraint| {
                matches!(&constraint.relation, SketchRelation::Coincident { a: first, b: second }
                    if (first, second) == (a, b) || (first, second) == (b, a))
            })
            .count();
        assert_eq!(joined, 1, "{name}");
    }
}

/// The ends of each bounded conic, from its axis angle and its bounds, are
/// vertices of the shape that the sketch stores. The bounds of each conic are
/// not symmetric about its axis, so the opposite sense gives other points.
#[test]
fn stored_conics_end_at_the_vertices_of_the_stored_shape() {
    let ir = fixture("sketch_conics");
    let is_vertex = |[u, v]: [f64; 2]| {
        ir.geometry.points.iter().any(|point| {
            let at = point.position().get();
            (at.x - u).hypot(at.y - v) < POINT_TOLERANCE && at.z.abs() < POINT_TOLERANCE
        })
    };
    let mut conics = 0;
    for curve in Solved::of(&ir).curves.into_values() {
        // The origin, the axis, the bounds, and the point in the frame of the
        // conic at a parameter.
        type Local = Box<dyn Fn(f64) -> [f64; 2]>;
        let (origin, axis, bounds, local): (_, _, _, Local) = match curve {
            PlanarCurve::Ellipse {
                center,
                major,
                radii,
                range: Some([start, end]),
            } => {
                let [a, b] = radii.map(cadmpeg_ir::scalar::PositiveLength::get);
                (
                    center.get(),
                    major.get(),
                    [start.get(), end.get()],
                    Box::new(move |t: f64| [a * t.cos(), b * t.sin()]),
                )
            }
            PlanarCurve::Hyperbola {
                center,
                major,
                radii,
                range: Some([start, end]),
            } => {
                let [a, b] = radii.map(cadmpeg_ir::scalar::PositiveLength::get);
                (
                    center.get(),
                    major.get(),
                    [start.get(), end.get()],
                    Box::new(move |t: f64| [a * t.cosh(), b * t.sinh()]),
                )
            }
            PlanarCurve::Parabola {
                vertex,
                axis,
                focal,
                range: Some([start, end]),
            } => {
                let focal = focal.get();
                (
                    vertex.get(),
                    axis.get(),
                    [start.get(), end.get()],
                    Box::new(move |t: f64| [t * t / (4.0 * focal), t]),
                )
            }
            _ => continue,
        };
        conics += 1;
        let at = |t: f64| {
            let [x, y] = local(t);
            [
                origin.u + x * axis[0] - y * axis[1],
                origin.v + x * axis[1] + y * axis[0],
            ]
        };
        for bound in bounds {
            assert!(is_vertex(at(bound)), "{curve:?} at {bound}");
            assert!(!is_vertex(at(-bound)), "{curve:?} at {}", -bound);
        }
    }
    assert_eq!(conics, 3);
}
