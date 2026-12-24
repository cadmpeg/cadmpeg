// SPDX-License-Identifier: Apache-2.0
//! What the solid shows of the sense of an extrude's draft.
//!
//! No field that states whether the draft narrows or widens the profile is
//! known. The side faces that the solid holds of the extrude show it: the
//! outward normal of each leans along the travel of the first direction where
//! the material narrows, and against it where the material widens. The walls
//! of a cut bound the removed volume from the other side.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Sense;

use super::super::names::class;
use super::Reader;

/// How far the lean of a side face can lie from the sine of the draft angle.
const EPS_LEAN: f64 = 1.0e-6;

/// Whether the draft of `angle` radians narrows the swept volume along
/// `travel`, where every side face that the solid holds of the extrude leans by
/// that angle to one side. `adds` states that the extrude adds its volume.
pub(super) fn narrows(
    reader: &Reader<'_>,
    travel: [f64; 3],
    angle: f64,
    adds: bool,
) -> Option<bool> {
    let context = reader.context;
    let source = reader.record.source_value()?;
    let travel = Vector3::new(travel[0], travel[1], travel[2]);
    let leans = context
        .names
        .identities()
        .iter()
        .filter(|identity| {
            matches!(
                identity.values[..],
                [class::FROM_SKETCH_ENTITY | class::FROM_SKETCH_ENTITY_3INT, producer, ..]
                    if producer == source
            )
        })
        .map(|identity| {
            let face = context
                .faces
                .iter()
                .find(|face| face.id == identity.target)?;
            let surface = context.surfaces.iter().find(|row| row.id == face.surface)?;
            let lean = lean(&surface.geometry, travel)?;
            Some(if face.sense == Sense::Reversed {
                -lean
            } else {
                lean
            })
        });
    side(leans, angle.sin()).map(|along| along == adds)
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
    use super::side;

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
}
