// SPDX-License-Identifier: Apache-2.0
//! A fold of the `SheetMetal` add-on that folds back the bend of a wall stored
//! in its unfolded state (`docs/formats/freecad_fcstd.md` §8).

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use super::bend_wall::flat::FlatState;
use super::bend_wall::{holds, StoredShapes};
use super::body::ReadBody;
use super::feature::ReadFeature;
use super::operation::ReadOperation;
use super::sheet_metal::ReadFold;
use super::v11::sketches::StoredSketch;
use crate::native::{COINCIDENT_MM as EPS_VERTEX_MM, PERPENDICULAR_TOLERANCE as EPS_PERPENDICULAR};

const NO_SHAPE: &str = "its shape or that of the sheet it folds is not decoded";

struct Unfolded<'a> {
    state: &'a FlatState,
    k_factor: f64,
    position: usize,
}

pub(super) fn settle(
    stored: &StoredShapes<'_>,
    bodies: &[ReadBody],
    entering: &HashMap<FeatureId, String>,
    sketches: &[StoredSketch],
    features: &mut [ReadFeature],
) {
    let mut settled = HashMap::<FeatureId, Result<(), &'static str>>::new();
    {
        let by_id = features
            .iter()
            .map(|feature| (&feature.id, feature))
            .collect::<HashMap<_, _>>();
        for body in bodies {
            let mut open = Vec::<Unfolded<'_>>::new();
            for (position, child) in body.children.iter().enumerate() {
                let Some(feature) = by_id.get(child) else {
                    continue;
                };
                match &feature.operation {
                    ReadOperation::BendWall(read) => {
                        let Ok(wall) = &read.wall else { continue };
                        if let (Some(state), Some(k_factor)) = (&wall.flat, wall.k_factor) {
                            open.push(Unfolded {
                                state,
                                k_factor: k_factor.get(),
                                position,
                            });
                        }
                    }
                    ReadOperation::Fold(fold) if !fold.unfold => {
                        let Some(line) = line(sketches, fold) else {
                            continue;
                        };
                        let Some(wall) = open.iter().find(|wall| is_on_bend(wall.state, line))
                        else {
                            continue;
                        };
                        let follows = body.children[wall.position..position].iter().any(|id| {
                            by_id
                                .get(id)
                                .is_some_and(|feature| fold.sheet.as_ref() == Some(&feature.object))
                        });
                        let result = if open.len() > 1 {
                            Err("more than one wall before it is unfolded")
                        } else if !follows {
                            Err("it does not fold the sheet of the unfolded wall")
                        } else if entering.get(child) != fold.sheet.as_ref() {
                            Err("a member between the sheet it folds and it changes the Body")
                        } else {
                            compare(stored, &feature.object, fold, wall, line)
                        };
                        if result.is_ok() {
                            open.clear();
                        }
                        settled.insert(child.clone(), result);
                    }
                    _ => {}
                }
            }
        }
    }
    for feature in features {
        if let ReadOperation::Fold(fold) = &mut feature.operation {
            fold.refold = settled.remove(&feature.id);
        }
    }
}

fn line(sketches: &[StoredSketch], fold: &ReadFold) -> Option<[Point3; 2]> {
    let sketch = sketches.iter().find(|sketch| sketch.id == fold.line)?;
    let frame = sketch.frame.as_ref()?;
    let mut curves = sketch
        .entities
        .iter()
        .filter(|entity| !entity.construction && !entity.geometry.is_point());
    let (Some(only), None) = (curves.next(), curves.next()) else {
        return None;
    };
    let Some(PlanarCurve::Line { start, end }) = &only.planar else {
        return None;
    };
    let in_space = |point: Point2| {
        frame
            .origin
            .get()
            .translated(Vector3::from(frame.x_axis), point.u)
            .translated(Vector3::from(frame.y_axis), point.v)
    };
    Some([in_space(start.get()), in_space(end.get())])
}

fn is_on_bend(state: &FlatState, line: [Point3; 2]) -> bool {
    let [[first, side], [second, other]] = line.map(|point| state.section_of(point));
    let near = |value: f64, expected: f64| (value - expected).abs() <= EPS_VERTEX_MM;
    line[1].distance(line[0]) > EPS_VERTEX_MM
        && near(first, second)
        && near(side, other)
        && (near(side, 0.0) || near(side, -state.thickness))
        && first >= -EPS_VERTEX_MM
        && first <= state.developed + EPS_VERTEX_MM
}

fn crossings(stored: &StoredShapes<'_>, state: &FlatState, edge: &str) -> Option<Vec<Point3>> {
    let straight = stored
        .ends(edge)
        .map_or_else(Vec::new, |ends| state.crossings(ends));
    let curve = stored.curve(edge);
    match curve.as_deref() {
        Some(SolvedCurveGeometry::Line(_)) => Some(straight),
        Some(SolvedCurveGeometry::Circle(circle)) => {
            let Some(range) = stored.range(edge) else {
                let whole = state.arc_crossings(circle, [0.0, TAU]);
                return whole.is_empty().then_some(whole);
            };
            Some(state.arc_crossings(circle, range))
        }
        _ => straight.is_empty().then_some(straight),
    }
}

fn compare(
    stored: &StoredShapes<'_>,
    object: &str,
    fold: &ReadFold,
    wall: &Unfolded<'_>,
    line: [Point3; 2],
) -> Result<(), &'static str> {
    let state = wall.state;
    let at = state.section_of(line[0])[0];
    if ![0.0, 0.5 * state.developed, state.developed]
        .iter()
        .any(|expected| (at - expected).abs() <= EPS_VERTEX_MM)
    {
        return Err("its line is not at the start, the middle, or the end of the unfolded bend");
    }
    if (fold.angle.get() - state.angle).abs() > EPS_PERPENDICULAR {
        return Err("its angle is not that of the wall whose bend its line is on");
    }
    if (fold.radius.get() - state.radius).abs() > EPS_VERTEX_MM {
        return Err("its radius is not that of the wall whose bend its line is on");
    }
    if (fold.neutral_factor.get() - wall.k_factor).abs() > EPS_PERPENDICULAR {
        return Err("its K-factor is not that of the wall whose bend its line is on");
    }

    let sheet = fold
        .sheet
        .as_deref()
        .ok_or("it names no one sheet to fold")?;
    let (flat, flat_vertices) = stored.shape(sheet).ok_or(NO_SHAPE)?;
    let (shape, vertices) = stored.shape(object).ok_or(NO_SHAPE)?;
    let axis = state.start.translated(state.towards, state.radius);
    let along = UnitVector3::normalized(state.along).ok_or("its bend line has no direction")?;
    let has_cylinder = |radius: f64| {
        stored
            .shape_faces
            .get(shape)
            .into_iter()
            .flatten()
            .any(|face| {
                stored
                    .surface(face)
                    .is_some_and(|surface| match surface.as_ref() {
                        SolvedSurfaceGeometry::Cylinder(cylinder) => parallel::cylinders(
                            ((axis, along), radius),
                            (
                                (cylinder.origin().get(), *cylinder.frame().axis()),
                                cylinder.radius().get(),
                            ),
                            EPS_VERTEX_MM,
                            EPS_PERPENDICULAR,
                        )
                        .is_some(),
                        _ => false,
                    })
            })
    };
    if !has_cylinder(state.radius) || !has_cylinder(state.radius + state.thickness) {
        return Err("its stored shape has no bend of its radius where the wall was unfolded");
    }

    let mut expected = flat_vertices
        .iter()
        .map(|vertex| state.folded(*vertex))
        .collect::<Vec<_>>();
    for face in stored.shape_faces.get(flat).into_iter().flatten() {
        for edge in stored.face_edges.get(face).into_iter().flatten() {
            let crossings = crossings(stored, state, edge)
                .ok_or("where a curve of its sheet crosses the bend it folds back is not known")?;
            for crossing in crossings {
                let folded = state.folded(crossing);
                if !holds(&expected, folded) {
                    expected.push(folded);
                }
            }
        }
    }
    let agrees = expected.iter().all(|vertex| holds(vertices, *vertex))
        && vertices.iter().all(|vertex| holds(&expected, *vertex));
    agrees
        .then_some(())
        .ok_or("its stored shape is not the flat sheet folded back about the bend of the wall")
}
