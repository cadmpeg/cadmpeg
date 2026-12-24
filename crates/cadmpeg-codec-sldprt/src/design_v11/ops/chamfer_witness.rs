// SPDX-License-Identifier: Apache-2.0
//! What the solid shows of the reference face of a distance-angle chamfer.
//!
//! The angle of the chamfer stands between the chamfer and its reference face.
//! Where the faces beside the edge are perpendicular, the chamfer makes the
//! complement of the angle with the other face.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use super::super::names::class;
use super::Reader;

/// How far, in radians, the angle between two faces can lie from the angle of
/// the chamfer.
const EPS_ANGLE: f64 = 1.0e-6;
/// How far the cosine between two axes can lie from `1`, or from `0`.
const EPS_AXIS: f64 = 1.0e-9;

/// The position in `sides`, the stored lists of the two faces beside the edge,
/// of the one face that every face of the chamfer meets at `angle` radians.
pub(super) fn reference(reader: &Reader<'_>, sides: &[Vec<u32>], angle: f64) -> Option<usize> {
    let source = reader.record.source_value()?;
    let chamfers = surfaces(
        reader,
        |values| matches!(values, [class::FILLET, producer, ..] if *producer == source),
    )?;
    let [one, other] = sides else {
        return None;
    };
    let one = surfaces(reader, |values| values == one)?;
    let other = surfaces(reader, |values| values == other)?;
    side(&chamfers, [&one, &other], angle)
}

/// The surfaces of the faces of the solid whose list `of` holds for, at least
/// one.
fn surfaces<'a>(
    reader: &Reader<'a>,
    of: impl Fn(&[u32]) -> bool,
) -> Option<Vec<&'a SurfaceGeometry>> {
    let context = reader.context;
    let identities = context.names.identities().iter();
    let faces = identities.filter(|identity| of(&identity.values));
    let found = faces
        .map(|identity| {
            let face = context.faces.iter().find(|row| row.id == identity.target)?;
            let surface = context.surfaces.iter().find(|row| row.id == face.surface)?;
            Some(&surface.geometry)
        })
        .collect::<Option<Vec<_>>>()?;
    (!found.is_empty()).then_some(found)
}

fn side(
    chamfers: &[&SurfaceGeometry],
    sides: [&[&SurfaceGeometry]; 2],
    angle: f64,
) -> Option<usize> {
    let meets = |faces: &[&SurfaceGeometry]| {
        let mut held = None;
        for chamfer in chamfers {
            for face in faces {
                let at = (between(chamfer, face)? - angle).abs() <= EPS_ANGLE;
                if *held.get_or_insert(at) != at {
                    return None;
                }
            }
        }
        held
    };
    match (meets(sides[0])?, meets(sides[1])?) {
        (true, false) => Some(0),
        (false, true) => Some(1),
        _ => None,
    }
}

/// The acute angle between `chamfer` and `face` along a common edge: two
/// planes, or a cone and a plane across its axis or a cylinder about it.
fn between(chamfer: &SurfaceGeometry, face: &SurfaceGeometry) -> Option<f64> {
    use SolvedSurfaceGeometry::{Cone, Cylinder, Plane};
    let along = |cosine: f64| 1.0 - cosine.abs() <= EPS_AXIS;
    match (chamfer.solved()?, face.solved()?) {
        (Plane(chamfer), Plane(face)) => {
            let normal = face.frame().axis().as_raw();
            let cosine = chamfer.frame().axis().as_raw().dot(*normal);
            Some(cosine.abs().min(1.0).acos())
        }
        (Cone(cone), Plane(face)) => {
            let normal = face.frame().axis().as_raw();
            along(cone.frame().axis().as_raw().dot(*normal))
                .then(|| FRAC_PI_2 - cone.half_angle().get().abs())
        }
        (Cone(cone), Cylinder(face)) => {
            let axis = face.frame().axis().as_raw();
            along(cone.frame().axis().as_raw().dot(*axis)).then(|| cone.half_angle().get().abs())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::{json, serde_erase::json};
    use cadmpeg_ir::geometry::SurfaceGeometry;

    use super::side;

    macro_rules! point {
        ($at:expr) => {{
            let [x, y, z]: [f64; 3] = $at;
            json!({"x": x, "y": y, "z": z})
        }};
    }

    macro_rules! surface {
        ($value:tt) => {
            json::from_value::<SurfaceGeometry>(json!({"kind": "solved", "value": $value})).unwrap()
        };
    }

    fn plane(normal: [f64; 3], u_axis: [f64; 3]) -> SurfaceGeometry {
        surface!({
            "kind": "plane", "origin": point!([0.0; 3]),
            "normal": point!(normal), "u_axis": point!(u_axis),
        })
    }

    const ANGLE: f64 = std::f64::consts::FRAC_PI_3;

    #[test]
    fn a_flat_chamfer_shows_the_face_that_its_angle_stands_on() {
        let (sine, cosine) = ANGLE.sin_cos();
        let top = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let wall = plane([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let chamfer = plane([sine, 0.0, cosine], [0.0, 1.0, 0.0]);
        let shown = |sides: [&[&SurfaceGeometry]; 2], angle| side(&[&chamfer], sides, angle);
        assert_eq!(shown([&[&top], &[&wall]], ANGLE), Some(0));
        assert_eq!(shown([&[&wall], &[&top]], ANGLE), Some(1));
        // Neither face, and both faces, stand at the angle.
        assert_eq!(shown([&[&top], &[&wall]], 0.3), None);
        assert_eq!(shown([&[&top], &[&top]], ANGLE), None);
    }

    #[test]
    fn a_conical_chamfer_shows_the_face_that_its_angle_stands_on() {
        let axis = point!([0.0, 0.0, 1.0]);
        let across = point!([1.0, 0.0, 0.0]);
        let cap = plane([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let wall = surface!({
            "kind": "cylinder", "origin": point!([0.0; 3]), "axis": axis,
            "ref_direction": across, "radius": 4.0,
        });
        let cone = surface!({
            "kind": "cone", "origin": point!([0.0; 3]), "axis": axis, "ref_direction": across,
            "radius": 4.0, "ratio": 1.0, "half_angle": std::f64::consts::FRAC_PI_2 - ANGLE,
        });
        assert_eq!(side(&[&cone], [&[&cap], &[&wall]], ANGLE), Some(0));
        let complement = std::f64::consts::FRAC_PI_2 - ANGLE;
        assert_eq!(side(&[&cone], [&[&cap], &[&wall]], complement), Some(1));
        // A cone whose axis the cap does not cross shows no face.
        let tilted = plane([0.6, 0.0, 0.8], [0.0, 1.0, 0.0]);
        assert_eq!(side(&[&cone], [&[&tilted], &[&wall]], ANGLE), None);
    }
}
