// SPDX-License-Identifier: Apache-2.0
//! What the solid shows of the sense of an extrude's draft.
//!
//! No field that states whether the draft narrows or widens the profile is
//! known. The side faces that the solid holds of the extrude show it: the
//! outward normal of each leans along the travel of the first direction where
//! the material narrows, and against it where the material widens. The walls
//! of a cut bound the removed volume from the other side.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Face, Sense};

use super::super::names::class;
use super::Reader;

/// How far the lean of a side face can lie from the sine of the draft angle.
const EPS_LEAN: f64 = 1.0e-6;
/// How far, in millimetres, a face of one side can reach across the plane of the profile.
const EPS_SIDE: f64 = 1.0e-4;

/// Whether the draft of `angle` radians narrows the swept volume along
/// `travel`, where every side face that the solid holds of the extrude leans by
/// that angle to one side. `adds` states that the extrude adds its volume.
pub(super) fn narrows(
    reader: &Reader<'_>,
    travel: [f64; 3],
    angle: f64,
    adds: bool,
) -> Option<bool> {
    let travel = Vector3::new(travel[0], travel[1], travel[2]);
    let leans = side_faces(reader)?
        .into_iter()
        .map(|face| face_lean(reader, face?, travel));
    side(leans, angle.sin()).map(|along| along == adds)
}

/// The faces of the solid that the curves of the profile sweep. A face that a
/// name of the solid states and the solid does not hold is `None`.
fn side_faces<'a>(reader: &Reader<'a>) -> Option<Vec<Option<&'a Face>>> {
    let context = reader.context;
    let source = reader.record.source_value()?;
    let faces = context.names.identities().iter().filter(|identity| {
        matches!(
            identity.values[..],
            [class::FROM_SKETCH_ENTITY | class::FROM_SKETCH_ENTITY_3INT, producer, ..]
                if producer == source
        )
    });
    let faces = faces.map(|identity| context.faces.iter().find(|row| row.id == identity.target));
    Some(faces.collect())
}

/// The lean of the outward normal of `face` along `travel`.
fn face_lean(reader: &Reader<'_>, face: &Face, travel: Vector3) -> Option<f64> {
    let mut surfaces = reader.context.surfaces.iter();
    let surface = surfaces.find(|row| row.id == face.surface)?;
    let lean = lean(&surface.geometry, travel)?;
    Some(if face.sense == Sense::Reversed {
        -lean
    } else {
        lean
    })
}

/// The lean of each side face of an extrude of two directions, by the side of
/// the profile plane, at `origin` across `travel`, that the face lies on: the
/// side of the travel first. Each lean is along the travel of its own side.
/// `None` where a face reaches across the plane.
pub(super) fn leans_by_side(
    reader: &Reader<'_>,
    origin: Point3,
    travel: [f64; 3],
) -> Option<[Vec<f64>; 2]> {
    let travel = Vector3::new(travel[0], travel[1], travel[2]);
    let length = travel.norm();
    let mut sides = [Vec::new(), Vec::new()];
    for face in side_faces(reader)? {
        let face = face?;
        let points = reader.context.solid.face_points(face)?;
        let heights = points
            .iter()
            .map(|point| point.vector_from(origin).dot(travel) / length);
        let (low, high) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
            (low.min(at), high.max(at))
        });
        let lean = face_lean(reader, face, travel)?;
        match (low >= -EPS_SIDE, high <= EPS_SIDE) {
            (true, false) => sides[0].push(lean),
            (false, true) => sides[1].push(-lean),
            _ => return None,
        }
    }
    Some(sides)
}

/// Whether the draft of each side of an extrude of two directions narrows the
/// swept volume away from the profile, where `angles` holds the draft angle of
/// each side that has one, in radians, and `leans` the leans of its faces.
/// `None` where a side without a draft leans, or a side with one holds no face
/// that shows it.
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

/// The cosine between the normal of the surface `geometry` and `travel`, which
/// is one for the whole surface of a plane, and of a cone about `travel`.
fn lean(geometry: &SurfaceGeometry, travel: Vector3) -> Option<f64> {
    let length = travel.norm();
    match geometry.solved()? {
        SolvedSurfaceGeometry::Plane(plane) => {
            Some(plane.frame().axis().as_raw().dot(travel) / length)
        }
        // The normal leans against the axis along which the radius grows.
        SolvedSurfaceGeometry::Cone(cone) => {
            let axis = cone.frame().axis().as_raw().dot(travel) / length;
            ((axis.abs() - 1.0).abs() <= EPS_LEAN).then(|| -axis * cone.half_angle().get().sin())
        }
        _ => None,
    }
}

/// Whether every one of `leans` is `sine` to the side of the travel, or
/// against it. `None` for a lean of another size, and where they differ.
fn side(leans: impl Iterator<Item = Option<f64>>, sine: f64) -> Option<bool> {
    let mut along = None;
    for lean in leans {
        let lean = lean?;
        if (lean.abs() - sine).abs() > EPS_LEAN || lean == 0.0 {
            return None;
        }
        if *along.get_or_insert(lean > 0.0) != (lean > 0.0) {
            return None;
        }
    }
    along
}

#[cfg(test)]
mod tests {
    use super::{narrow_sides, side};

    #[test]
    fn the_side_faces_give_the_sense_where_all_lean_by_the_angle() {
        let sine = 0.1_f64;
        for (leans, along) in [
            (vec![Some(0.1), Some(0.1)], Some(true)),
            (vec![Some(-0.1)], Some(false)),
            (vec![Some(0.1), Some(-0.1)], None),
            (vec![Some(0.1), Some(0.0)], None),
            (vec![Some(0.1), None], None),
            (vec![Some(0.2)], None),
            (Vec::new(), None),
        ] {
            assert_eq!(side(leans.into_iter(), sine), along);
        }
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
        // The side without a draft can hold no face, and its faces do not lean.
        let second = [None, Some(sine)];
        assert_eq!(drafts(&[], &[0.1], second), Some([None, Some(true)]));
        assert_eq!(drafts(&[0.0], &[0.1], second), Some([None, Some(true)]));
        assert_eq!(drafts(&[0.1], &[0.1], second), None);
        assert_eq!(drafts(&[0.1], &[], second), None);
        assert_eq!(drafts(&[0.1], &[], both), None);
    }
}
