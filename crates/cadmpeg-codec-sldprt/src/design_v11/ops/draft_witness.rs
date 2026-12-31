// SPDX-License-Identifier: Apache-2.0
//! What the solid shows of the sense of an extrude's draft.
//!
//! No field that states whether the draft narrows or widens the profile is
//! known. The side faces that the solid holds of the extrude show it: the
//! outward normal of each leans along the travel of the first direction where
//! the material narrows, and against it where the material widens. The walls
//! of a cut bound the removed volume from the other side.

use cadmpeg_ir::design::regions::linear_form::Side;
use cadmpeg_ir::eval::SpanBasis;
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsSurface};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{NonZeroReal, UnitVector3};
use cadmpeg_ir::topology::{Face, Sense};

use super::super::names::class;
use super::Reader;
use crate::sole;

const EPS_LEAN: f64 = 1.0e-6;
const EPS_SIDE: f64 = 1.0e-4;
const EPS_SPLINE_LEAN: f64 = 1.0e-4;
/// How far the lean of a wall can lie from the sine of the draft, as a part of the sine: a spline
/// wall approximates the draft.
const EPS_SINE: f64 = 0.01;
/// The parts of each parameter range of a spline wall at which it shows its lean.
const WALL_SAMPLES: [f64; 2] = [0.25, 0.75];
/// The step to each side of a sample that gives the directions of the wall, as a part of the range.
const WALL_STEP: f64 = 1.0e-3;

pub(super) fn narrows(
    reader: &Reader<'_>,
    travel: UnitVector3,
    angle: f64,
    adds: bool,
) -> Option<bool> {
    let leans = side_faces(reader)?
        .into_iter()
        .map(|face| face_lean(reader, face?, travel));
    side(leans, angle.sin()).map(|along| along == adds)
}

fn side_faces<'a>(reader: &Reader<'a>) -> Option<Vec<Option<&'a Face>>> {
    let context = reader.context;
    let source = reader.record.source_value()?;
    let faces = context
        .identities_of_producer(source)
        .iter()
        .filter(|identity| {
            matches!(
                identity.values[..],
                [
                    class::FROM_SKETCH_ENTITY | class::FROM_SKETCH_ENTITY_3INT,
                    ..
                ]
            )
        })
        .map(|identity| context.face(&identity.target));
    Some(faces.collect())
}

/// The lean of the outward normal of `face` along `travel`.
fn face_lean(reader: &Reader<'_>, face: &Face, travel: UnitVector3) -> Option<f64> {
    let lean = lean(&reader.context.surface(face)?.geometry, travel)?;
    Some(if face.sense == Sense::Reversed {
        -lean
    } else {
        lean
    })
}

/// The leans of the side faces on each side of the profile plane.
pub(super) struct Leans {
    pub(super) sides: [Vec<f64>; 2],
    /// Whether every side face is here, each on one side.
    pub(super) all: bool,
}

/// The leans of the side faces. A face through the profile plane is a wall of both sides.
pub(super) fn leans_by_side(
    reader: &Reader<'_>,
    origin: Point3,
    travel: UnitVector3,
) -> Option<Leans> {
    let faces = side_faces(reader)?;
    let mut sides = [Vec::new(), Vec::new()];
    let mut all = true;
    for face in faces {
        let placed = face.and_then(|face| {
            let points = reader.context.solid.face_points(face)?;
            let heights = points
                .iter()
                .map(|point| point.vector_from(origin).dot(*travel.as_raw()));
            let side = Side::of_values(heights, EPS_SIDE).positive();
            Some((side, face_lean(reader, face, travel)?))
        });
        all &= matches!(placed, Some((Some(_), _)));
        let Some((side, lean)) = placed else {
            continue;
        };
        if side != Some(false) {
            sides[0].push(lean);
        }
        if side != Some(true) {
            sides[1].push(-lean);
        }
    }
    Some(Leans { sides, all })
}

pub(super) fn narrow_sides(
    leans: &[Vec<f64>; 2],
    angles: [Option<f64>; 2],
    adds: bool,
) -> Option<[Option<bool>; 2]> {
    let mut narrow = [None, None];
    for ((leans, angle), narrow) in leans.iter().zip(angles).zip(&mut narrow) {
        if let Some(angle) = angle {
            let along = side(leans.iter().copied().map(Some), angle.sin())?;
            *narrow = Some(along == adds);
        } else if leans.iter().any(|lean| lean.abs() > EPS_LEAN) {
            return None;
        }
    }
    Some(narrow)
}

/// The sense on each side where the faces of that side show it. No side shows one where faces of a
/// side that has no draft lean.
pub(super) fn each_side(
    leans: &[Vec<f64>; 2],
    angles: [Option<f64>; 2],
    adds: bool,
) -> [Option<bool>; 2] {
    let stray = leans
        .iter()
        .zip(angles)
        .any(|(leans, angle)| angle.is_none() && leans.iter().any(|lean| lean.abs() > EPS_LEAN));
    if stray {
        return [None; 2];
    }
    let shown = |at: usize| {
        let along = side(leans[at].iter().copied().map(Some), angles[at]?.sin())?;
        Some(along == adds)
    };
    [shown(0), shown(1)]
}

fn lean(geometry: &SurfaceGeometry, travel: UnitVector3) -> Option<f64> {
    let travel = *travel.as_raw();
    match geometry.solved()? {
        SolvedSurfaceGeometry::Plane(plane) => Some(plane.frame().axis().as_raw().dot(travel)),
        SolvedSurfaceGeometry::Cone(cone) => {
            let axis = cone.frame().axis().as_raw().dot(travel);
            ((axis.abs() - 1.0).abs() <= EPS_LEAN).then(|| -axis * cone.half_angle().get().sin())
        }
        SolvedSurfaceGeometry::Nurbs(wall) => spline_lean(wall, travel),
        _ => None,
    }
}

/// The lean of the normal of a spline wall, which has one lean all over.
fn spline_lean(wall: &NurbsSurface, travel: Vector3) -> Option<f64> {
    let domain = |degree: u32, knots: &KnotVector| {
        let knots = knots.as_slice();
        let degree = usize::try_from(degree).ok()?;
        let end = knots.len().checked_sub(degree)?.checked_sub(1)?;
        Some([*knots.get(degree)?, *knots.get(end)?])
    };
    let domains = [
        domain(wall.u_degree(), wall.u_knots())?,
        domain(wall.v_degree(), wall.v_knots())?,
    ];
    let weights = wall.weights();
    let leans = WALL_SAMPLES.map(|part| {
        let [(u, u_step), (v, v_step)] = domains.map(|[start, end]| {
            let range = end - start;
            (start + part * range, WALL_STEP * range)
        });
        let point = |u, v| wall_point(wall, weights.as_deref(), [u, v]);
        let along = point(u + u_step, v)?.vector_from(point(u - u_step, v)?);
        let across = point(u, v + v_step)?.vector_from(point(u, v - v_step)?);
        let lean = UnitVector3::normalized(along.cross(across))?
            .as_raw()
            .dot(travel);
        Some(if wall.normal_reversed() { -lean } else { lean })
    });
    sole::unanimous_by(leans, |lean, first| {
        lean.zip(*first)
            .is_some_and(|(lean, first)| (lean - first).abs() <= EPS_SPLINE_LEAN)
    })?
}

fn wall_point(
    wall: &NurbsSurface,
    weights: Option<&[Vec<NonZeroReal>]>,
    [u, v]: [f64; 2],
) -> Option<Point3> {
    let along = SpanBasis::at(wall.u_knots().as_slice(), wall.u_count(), u)?;
    let across = SpanBasis::at(wall.v_knots().as_slice(), wall.v_count(), v)?;
    let [scaled @ .., weight] = along.blend(|row| {
        across.blend(|column| {
            let pole = wall.pole(row, column)?.get();
            let weight = match weights {
                Some(rows) => rows.get(row)?.get(column)?.get(),
                None => 1.0,
            };
            Some([pole.x * weight, pole.y * weight, pole.z * weight, weight])
        })
    })?;
    let place: [f64; 3] = scaled.map(|value: f64| value / weight);
    (weight != 0.0).then(|| Point3::from(place))
}

fn side(leans: impl Iterator<Item = Option<f64>>, sine: f64) -> Option<bool> {
    sole::unanimous(leans.map(|lean| {
        let lean = lean.filter(|lean| {
            (lean.abs() - sine).abs() <= EPS_LEAN.max(EPS_SINE * sine) && *lean != 0.0
        })?;
        Some(lean > 0.0)
    }))?
}

#[cfg(test)]
mod tests {
    use super::{each_side, narrow_sides, spline_lean, NurbsSurface, Vector3};
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
    use cadmpeg_ir::math::Point3;

    #[test]
    fn a_side_whose_faces_show_no_draft_leaves_the_other_side_its_sense() {
        let sine = 0.1_f64.asin();
        let both = [Some(sine), Some(sine)];
        let shown = |first: &[f64], second: &[f64], angles| {
            each_side(&[first.to_vec(), second.to_vec()], angles, true)
        };
        assert_eq!(shown(&[0.1], &[], both), [Some(true), None]);
        assert_eq!(shown(&[0.1, -0.1], &[-0.1], both), [None, Some(false)]);
        assert_eq!(shown(&[0.1], &[0.1], [Some(sine), None]), [None; 2]);
    }

    #[test]
    fn a_spline_wall_has_the_lean_of_its_normal() {
        let wall = |lean: f64, reversed| {
            let row = |height: f64| {
                let out = height * lean.tan();
                vec![
                    Point3::new(-out, 0.0, height),
                    Point3::new(-out, 5.0, height),
                ]
            };
            let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
            let rows = vec![row(0.0), row(10.0)];
            let poles = NurbsPoleGrid::Polynomial { rows };
            NurbsSurface::new(axis(), axis(), poles, reversed).unwrap()
        };
        let up = Vector3::new(0.0, 0.0, 1.0);
        let lean = spline_lean(&wall(0.1, false), up).unwrap();
        assert!((lean.abs() - 0.1_f64.sin()).abs() < 1.0e-12);
        assert_eq!(spline_lean(&wall(0.1, true), up), Some(-lean));
    }

    #[test]
    fn each_side_of_two_directions_shows_its_own_draft() {
        let sine = 0.1_f64.asin();
        let drafts = |first: &[f64], second: &[f64], angles| {
            narrow_sides(&[first.to_vec(), second.to_vec()], angles, true)
        };
        let both = [Some(sine), Some(sine)];
        assert_eq!(
            drafts(&[0.1, 0.1], &[-0.1], both),
            Some([Some(true), Some(false)])
        );
        let second = [None, Some(sine)];
        assert_eq!(drafts(&[], &[0.1], second), Some([None, Some(true)]));
        assert_eq!(drafts(&[0.0], &[0.1], second), Some([None, Some(true)]));
        assert_eq!(drafts(&[0.1], &[0.1], second), None);
        assert_eq!(drafts(&[0.1], &[], second), None);
        assert_eq!(drafts(&[0.1], &[], both), None);
    }
}
