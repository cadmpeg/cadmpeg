// SPDX-License-Identifier: Apache-2.0
//! What the points of an offset dimension, and the solid, show of the offset
//! of an extrude's end from a face.
//!
//! The points run from the face to the end. Points on the travel show a
//! translation along it. Points off the travel, as at a curved face, lie one
//! distance apart along the normal of the face, which shows an offset of the
//! surface. A dimension without points leaves the solid: the end cap lies the
//! distance before or after the plane of the face.

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Vector3;

use super::super::names::class;
use super::Reader;

/// How far the unit direction of a dimension can lie from the travel that it
/// runs along.
const EPS_ALONG: f64 = 1.0e-6;
/// The least lean along the travel that gives an offset a side.
const EPS_LEAN: f64 = 1.0e-3;
/// How far, in millimetres, a cap can lie from the plane that the offset gives.
const EPS_CAP: f64 = 1.0e-4;
/// The end of an extrude in the identity of its cap.
const END_CAP: u32 = 1;

/// The offset of an end from a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Offset {
    /// The offset lies farther along the travel than the face.
    pub(super) beyond: bool,
    /// The face moves along the travel, not along its normals.
    pub(super) translated: bool,
}

/// The offset that the points `measured` of its dimension show, from the face
/// to the end, relative to `travel`.
pub(super) fn measured(measured: &[([f64; 3], [f64; 3])], travel: [f64; 3]) -> Option<Offset> {
    let mut offsets = measured.iter().map(|(start, end)| {
        let vector = Vector3::new(end[0] - start[0], end[1] - start[1], end[2] - start[2]);
        let travel = Vector3::new(travel[0], travel[1], travel[2]);
        let length = vector.norm() * travel.norm();
        let lean = vector.dot(travel) / length;
        (length > 0.0 && lean.abs() > EPS_LEAN).then(|| Offset {
            beyond: lean > 0.0,
            translated: 1.0 - lean.abs() <= EPS_ALONG,
        })
    });
    let first = offsets.next()??;
    offsets.all(|offset| offset == Some(first)).then_some(first)
}

/// The offset by `distance` millimetres that the solid shows between the
/// plane of the face that `target` picks and the end cap of the extrude, both
/// across `travel`.
pub(super) fn solid(
    reader: &Reader<'_>,
    target: &SetSelection,
    travel: [f64; 3],
    distance: f64,
) -> Option<Offset> {
    let source = reader.record.source_value()?;
    let Picks::Named(picks) = &target.picks else {
        return None;
    };
    let [pick] = picks.as_slice() else {
        return None;
    };
    let NativeNameValue::Integers(list) = &pick.native.as_ref()?.value else {
        return None;
    };
    let travel = Vector3::new(travel[0], travel[1], travel[2]);
    let heights = |of: &dyn Fn(&[u32]) -> bool| {
        let identities = reader.context.names.identities().iter();
        let faces = identities.filter(|identity| of(&identity.values));
        faces
            .map(|identity| height(reader, &identity.target, travel))
            .collect::<Vec<_>>()
    };
    let target = heights(&|values| {
        values
            .iter()
            .copied()
            .map(i64::from)
            .eq(list.iter().copied())
    });
    let caps = heights(&|values| {
        matches!(values, [class::END_FACE | class::END_FACE_3INT, producer, _, _, end, ..]
            if *producer == source && *end == END_CAP)
    });
    let beyond = apart(one_height(&target)?, one_height(&caps)?, distance)?;
    Some(Offset {
        beyond,
        translated: true,
    })
}

/// Whether `cap` lies `distance` after `face`, or before it.
fn apart(face: f64, cap: f64, distance: f64) -> Option<bool> {
    let step = cap - face;
    (distance > EPS_CAP && (step.abs() - distance).abs() <= EPS_CAP).then_some(step > 0.0)
}

/// The one height of the planes `heights`.
fn one_height(heights: &[Option<f64>]) -> Option<f64> {
    let first = (*heights.first()?)?;
    heights
        .iter()
        .all(|height| height.is_some_and(|height| (height - first).abs() <= EPS_CAP))
        .then_some(first)
}

/// How far along `travel` the plane of `face` lies, where it lies across it.
fn height(reader: &Reader<'_>, face: &FaceId, travel: Vector3) -> Option<f64> {
    let context = reader.context;
    let face = context.faces.iter().find(|row| &row.id == face)?;
    let surface = context.surfaces.iter().find(|row| row.id == face.surface)?;
    across(&surface.geometry, travel)
}

fn across(geometry: &SurfaceGeometry, travel: Vector3) -> Option<f64> {
    let SolvedSurfaceGeometry::Plane(plane) = geometry.solved()? else {
        return None;
    };
    let length = travel.norm();
    let normal = plane.frame().axis().as_raw();
    let origin = plane.origin().get();
    let height = origin.x * travel.x + origin.y * travel.y + origin.z * travel.z;
    (1.0 - normal.dot(travel).abs() / length <= EPS_ALONG).then_some(height / length)
}

#[cfg(test)]
mod tests {
    use super::{apart, measured, one_height, Offset};

    #[test]
    fn the_points_of_an_offset_give_its_side_and_its_kind() {
        let up = [0.0, 0.0, 1.0];
        let offset = |beyond, translated| Some(Offset { beyond, translated });
        let origin = [0.0; 3];
        assert_eq!(
            measured(&[(origin, [0.0, 0.0, 0.5])], up),
            offset(true, true)
        );
        assert_eq!(
            measured(&[(origin, [0.0, 0.0, -0.5])], up),
            offset(false, true)
        );
        assert_eq!(
            measured(&[(origin, [0.3, 0.0, 0.4])], up),
            offset(true, false)
        );
        assert_eq!(
            measured(&[(origin, [0.3, 0.0, -0.4])], up),
            offset(false, false)
        );
        assert_eq!(measured(&[(origin, [0.5, 0.0, 0.0])], up), None);
        assert_eq!(measured(&[(origin, origin)], up), None);
        assert_eq!(measured(&[], up), None);
        let two = [(origin, [0.0, 0.0, 0.5]), (origin, [0.0, 0.0, -0.5])];
        assert_eq!(measured(&two, up), None);
    }

    #[test]
    fn a_cap_shows_the_side_only_at_the_distance_of_the_offset() {
        assert_eq!(apart(10.0, 35.4, 25.4), Some(true));
        assert_eq!(apart(10.0, -15.4, 25.4), Some(false));
        assert_eq!(apart(10.0, 30.0, 25.4), None);
        assert_eq!(apart(10.0, 10.0, 0.0), None);
        assert_eq!(one_height(&[Some(1.0), Some(1.0)]), Some(1.0));
        assert_eq!(one_height(&[Some(1.0), Some(2.0)]), None);
        assert_eq!(one_height(&[Some(1.0), None]), None);
        assert_eq!(one_height(&[]), None);
    }
}
