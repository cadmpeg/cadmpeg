//! The points at the poles of a spline, which its spline group joins.

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use super::super::{Incidence, Sketches};
use super::*;

const POLES: [Point2; 3] = [
    Point2 { u: 100.0, v: 0.0 },
    Point2 { u: 110.0, v: 0.0 },
    Point2 { u: 110.0, v: 10.0 },
];

/// A sketch with the lines `line1` and `line2`, the curve `spline` of record 3,
/// and the points `point1` on, with the records of the curves that name each.
struct Group {
    spline: SketchGeometry,
    lines: [[Point2; 2]; 2],
    points: Vec<(Point2, &'static [u32])>,
    /// The number of the point that is the stored sketch origin.
    origin: Option<usize>,
    groups: Vec<Vec<&'static str>>,
}

fn spline(weights: Option<Vec<f64>>, periodic: bool) -> SketchGeometry {
    spline_of(POLES, weights, periodic)
}

fn spline_of(poles: [Point2; 3], weights: Option<Vec<f64>>, periodic: bool) -> SketchGeometry {
    SketchGeometry::Curve(PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            poles.to_vec(),
            weights,
            periodic,
        )
        .unwrap(),
    ))
}

impl Group {
    fn new() -> Self {
        Self {
            spline: spline(None, false),
            lines: [[POLES[0], POLES[1]], [POLES[1], POLES[2]]],
            points: vec![
                (POLES[0], &[1, 3]),
                (POLES[1], &[1, 2]),
                (POLES[2], &[2, 3]),
            ],
            origin: None,
            groups: vec![vec!["line1", "line2", "spline"]],
        }
    }

    fn restated(self) -> (Sketches, Vec<LossNote>) {
        let mut model = model();
        let keyed = |kind: &str, index: usize| format!("{kind}#{index}");
        for (line, index) in self.lines.into_iter().zip(1..) {
            model.entities.push(recorded(
                drawn(
                    &format!("line{index}"),
                    SketchGeometry::line(line[0], line[1]),
                ),
                &keyed("curve", index),
            ));
        }
        model.entities.push(recorded(
            drawn("spline", Some(self.spline)),
            &keyed("curve", 3),
        ));
        for ((at, _), index) in self.points.iter().zip(1..) {
            model.entities.push(recorded(
                drawn(&format!("point{index}"), SketchGeometry::point(*at)),
                &keyed("point", index),
            ));
        }
        for (members, index) in self.groups.iter().zip(1..) {
            model.constraints.push(related(
                &format!("group{index}"),
                SketchConstraintDefinition::SplineGroup {
                    entities: members.iter().map(|key| eid(key)).collect(),
                },
            ));
        }
        let curves = [1_u32, 2, 3].map(|index| (format!("{STREAM}:sketch-curve#{index}"), index));
        let points = self
            .points
            .iter()
            .zip(1..)
            .map(|((_, curves), index)| {
                (
                    format!("{STREAM}:sketch-point#{index}"),
                    *curves,
                    self.origin == Some(index),
                )
            })
            .collect::<Vec<_>>();
        let incidence = Incidence::new(
            curves.iter().map(|(id, index)| (id.as_str(), *index)),
            points
                .iter()
                .map(|(id, curves, origin)| (id.as_str(), *curves, *origin)),
        );
        restated(&model, &incidence)
    }
}

fn poles(out: &Sketches) -> Vec<(String, u32)> {
    out.entities
        .iter()
        .flat_map(|held| {
            held.roles.iter().filter_map(|role| match role.role {
                DefiningRole::Pole(index) => {
                    assert_eq!(role.of, eid("spline"));
                    Some((held.id.as_str().to_owned(), index))
                }
                _ => None,
            })
        })
        .collect()
}

fn native_groups(out: &Sketches, losses: &[LossNote]) -> usize {
    let native = out
        .constraints
        .iter()
        .filter(|held| held.id.as_str().contains("group"))
        .inspect(|held| {
            assert!(matches!(held.relation, SketchRelation::Native { .. }));
            assert!(names(
                losses,
                F3dLossCode::DesignSketchRelationNative,
                held.id.as_str()
            ));
        })
        .count();
    assert_eq!(
        native,
        losses
            .iter()
            .filter(|loss| {
                loss.code == F3dLossCode::DesignSketchRelationNative.kind()
                    && loss.message.contains("group")
            })
            .count()
    );
    native
}

#[test]
fn a_spline_group_states_the_points_at_the_poles_of_its_spline() {
    for weights in [None, Some(vec![2.0; 3])] {
        let mut group = Group::new();
        group.spline = spline(weights, false);
        let (out, losses) = group.restated();
        assert_eq!(
            poles(&out),
            [
                (entity("point1"), 0),
                (entity("point2"), 1),
                (entity("point3"), 2)
            ]
        );
        assert_eq!(native_groups(&out, &losses), 0);
        assert_eq!(
            roles_of(&out, "point1"),
            [
                role("line1", DefiningRole::Start),
                role("spline", DefiningRole::Start),
                role("spline", DefiningRole::Pole(0)),
            ]
        );
        assert_eq!(
            roles_of(&out, "point2"),
            [
                role("line1", DefiningRole::End),
                role("line2", DefiningRole::Start),
                role("spline", DefiningRole::Pole(1)),
            ]
        );
    }
}

#[test]
fn a_closed_control_polygon_has_one_point_at_its_first_and_last_pole() {
    let mut group = Group::new();
    group.spline = spline_of([POLES[0], POLES[1], POLES[0]], None, false);
    group.lines[1][1] = POLES[0];
    group.points = vec![(POLES[0], &[1, 2, 3]), (POLES[1], &[1, 2])];
    let (out, losses) = group.restated();
    assert_eq!(
        poles(&out),
        [
            (entity("point1"), 0),
            (entity("point1"), 2),
            (entity("point2"), 1)
        ]
    );
    assert_eq!(native_groups(&out, &losses), 0);
}

#[test]
fn a_group_that_is_no_control_polygon_leaves_the_poles_of_another_group() {
    let mut group = Group::new();
    group.groups.push(vec!["line1", "spline"]);
    let (out, losses) = group.restated();
    assert_eq!(poles(&out).len(), 3);
    assert_eq!(native_groups(&out, &losses), 1);
}

#[test]
fn a_spline_group_that_is_no_control_polygon_stays_native() {
    let mut cases = Vec::new();
    let mut case = |name: &'static str, native: usize, change: &dyn Fn(&mut Group)| {
        let mut group = Group::new();
        change(&mut group);
        cases.push((name, native, group));
    };
    case("periodic", 1, &|group| group.spline = spline(None, true));
    case("weighted", 1, &|group| {
        group.spline = spline(Some(vec![1.0, 2.0, 1.0]), false);
    });
    case("no spline", 1, &|group| {
        group.spline = SketchGeometry::line(POLES[0], POLES[2]).unwrap();
    });
    case("a line is absent", 1, &|group| {
        group.groups = vec![vec!["line1", "spline"]];
    });
    case("a line is left over", 1, &|group| {
        group.groups = vec![vec!["line1", "line2", "line1", "spline"]];
    });
    case("a line is a circle", 1, &|group| {
        group.groups = vec![vec!["line1", "circle", "spline"]];
    });
    case("the lines are out of order", 1, &|group| {
        group.groups = vec![vec!["line2", "line1", "spline"]];
    });
    case("a start is off its pole", 1, &|group| {
        group.lines[1][0].u += 1.5e-6;
        group.points[1].0.u += 0.75e-6;
    });
    case("an end is off its pole", 1, &|group| {
        group.lines[0][1].u += 1.5e-6;
        group.points[1].0.u += 0.75e-6;
    });
    case("no point at the first pole", 1, &|group| {
        group.points[0].1 = &[3];
    });
    case("no point at the last pole", 1, &|group| {
        group.points[2].1 = &[3];
    });
    case("two points at one pole", 1, &|group| {
        group.points[1].1 = &[1];
        group.points.push((POLES[1], &[2]));
    });
    case("the spline starts at another point", 1, &|group| {
        group.points[0].1 = &[1];
        group.points.push((POLES[0], &[3]));
    });
    case("the spline ends at another point", 1, &|group| {
        group.points[2].1 = &[2];
        group.points.push((POLES[2], &[3]));
    });
    case("two points at the start of the spline", 1, &|group| {
        group.points.push((POLES[0], &[3]));
    });
    case("a pole at the sketch origin", 1, &|group| {
        group.origin = Some(1);
    });
    case("two groups of one spline", 2, &|group| {
        group.groups.push(group.groups[0].clone());
    });
    for (name, native, group) in cases {
        let (out, losses) = group.restated();
        assert_eq!(poles(&out), [], "{name}");
        assert_eq!(native_groups(&out, &losses), native, "{name}");
    }
}
