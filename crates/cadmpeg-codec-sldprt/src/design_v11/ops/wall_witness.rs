// SPDX-License-Identifier: Apache-2.0
//! What the solid shows of the sides of a wall with a thickness on each side of
//! an open profile.
//!
//! The wall type of the object gives both thicknesses and not the side of the
//! profile on which each lies. The solid can hold the two faces of the wall. One
//! bounds the first thickness and is named as the offset of its profile curve,
//! and the other bounds the second and is named as the face of that curve.

use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint2, UnitVector3};

use super::super::names::class;
use super::Reader;

/// How far a face can lie from the thickness that it bounds, in millimetres.
const EPS_WALL: f64 = 1.0e-4;
/// How far the cosine between a face normal and the direction across the
/// profile can lie from one.
const EPS_ACROSS: f64 = 1.0e-9;

/// Whether the first of the two `thicknesses`, in millimetres, of the feature's
/// wall lies on the left of the open profile `sketch`, seen against its normal,
/// in the direction of its first curve. `None` where that curve is no line, and
/// where the solid holds no face beside it that shows the side, or faces that
/// show both.
pub(super) fn first_on_left(
    reader: &Reader<'_>,
    sketch: &SketchId,
    thicknesses: [f64; 2],
) -> Option<bool> {
    let context = reader.context;
    let source = reader.record.source_value()?;
    let (origin, normal, across) = context.stored.get(sketch)?.frame?;
    let [normal, u] = [normal.get(), across.get()];
    let v = normal.cross(u);
    let place = |point: FinitePoint2| {
        let (origin, point) = (origin.get(), point.get());
        Point3::new(
            origin.x + point.u * u.x + point.v * v.x,
            origin.y + point.u * u.y + point.v * v.y,
            origin.z + point.u * u.z + point.v * v.z,
        )
    };
    let entities = context
        .entities
        .iter()
        .filter(|entity| entity.sketch == *sketch);
    let curves = entities.filter(|entity| entity.construction != Some(true));
    let mut curves = curves.filter_map(|entity| match &entity.definition {
        EntityDefinition::Free(PlanarCurve::Point(_)) | EntityDefinition::Defined { .. } => None,
        EntityDefinition::Free(curve) => Some(curve),
    });
    let PlanarCurve::Line { start, end } = curves.next()? else {
        return None;
    };
    let (start, end) = (place(*start), place(*end));
    let left = UnitVector3::normalized(normal.cross(end.vector_from(start)))?;
    let faces = context.names.identities().iter().filter_map(|identity| {
        let second = match identity.values[..] {
            [class::THIN_OFFSET, producer, ..] if producer == source => false,
            [class::FROM_SKETCH_ENTITY, producer, ..] if producer == source => true,
            _ => return None,
        };
        let face = context.faces.iter().find(|row| row.id == identity.target)?;
        let mut surfaces = context.surfaces.iter();
        let surface = surfaces.find(|row| row.id == face.surface)?;
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            return None;
        };
        let along = plane.frame().axis().as_raw().dot(*left.as_raw());
        let beside = (along.abs() - 1.0).abs() <= EPS_ACROSS;
        beside.then(|| (second, height(plane.origin().get(), start, left)))
    });
    side(faces, thicknesses)
}

/// How far `point` lies from the line through `start` to its `left`.
fn height(point: Point3, start: Point3, left: UnitVector3) -> f64 {
    let offset: Vector3 = point.vector_from(start);
    offset.dot(*left.as_raw())
}

/// Whether the first thickness lies on the left, from the `faces` of the wall:
/// whether each bounds the second thickness, and its place on the left of the
/// profile. A face at another distance shows nothing.
fn side(faces: impl Iterator<Item = (bool, f64)>, thicknesses: [f64; 2]) -> Option<bool> {
    let mut first_left = None;
    for (second, height) in faces {
        let thickness = thicknesses[usize::from(second)];
        if (height.abs() - thickness).abs() > EPS_WALL || thickness <= EPS_WALL {
            continue;
        }
        let left = (height > 0.0) != second;
        if *first_left.get_or_insert(left) != left {
            return None;
        }
    }
    first_left
}

#[cfg(test)]
mod tests {
    use super::side;

    #[test]
    fn each_face_of_the_wall_shows_the_side_of_its_thickness() {
        let shown = |faces: &[(bool, f64)]| side(faces.iter().copied(), [3.0, 1.0]);
        assert_eq!(shown(&[(false, 3.0), (true, -1.0)]), Some(true));
        assert_eq!(shown(&[(false, -3.0), (true, 1.0)]), Some(false));
        assert_eq!(shown(&[(true, 1.0)]), Some(false));
        // Faces of other curves of the profile lie at other distances.
        assert_eq!(shown(&[(false, 7.0), (false, 3.0)]), Some(true));
        assert_eq!(shown(&[(false, 3.0), (true, 1.0)]), None);
        assert_eq!(shown(&[(false, 1.0)]), None);
        assert_eq!(shown(&[]), None);
    }
}
