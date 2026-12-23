// SPDX-License-Identifier: Apache-2.0
//! Primitive colliders as `UsdGeom` `Capsule`, `Sphere`, and `Cube` prims
//! with the guide purpose (spec §16.3).

use cadmpeg_ir::physics::ColliderShape;
use cadmpeg_ir::transform::Transform;

use super::super::text::{floats, real};

/// The prim of a primitive collider, in scene units of `length` millimetres.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::writer) struct PrimitivePrim {
    /// The prim type.
    pub(in crate::writer) type_name: &'static str,
    /// The placement of the prim in its parent's coordinates, with its
    /// translation in millimetres.
    pub(in crate::writer) transform: Transform,
    /// The scale op of the prim, in scene units.
    pub(in crate::writer) scale: [f64; 3],
    /// The shape attributes of the prim.
    pub(in crate::writer) properties: Vec<String>,
}

/// A rigid transform whose z axis is the unit vector `axis` and whose origin
/// is `origin`.
fn along(axis: [f64; 3], origin: [f64; 3]) -> Option<Transform> {
    let [along_x, along_y, along_z] = axis.map(f64::abs);
    // The world axis least aligned with `axis` fixes the x axis.
    let seed = if along_x <= along_y && along_x <= along_z {
        [1.0, 0.0, 0.0]
    } else if along_y <= along_z {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let first = cross(seed, axis);
    let norm = first.iter().map(|value| value * value).sum::<f64>().sqrt();
    if norm <= 0.0 {
        return None;
    }
    let first = first.map(|value| value / norm);
    let second = cross(axis, first);
    Transform::affine([
        [first[0], second[0], axis[0], origin[0]],
        [first[1], second[1], axis[1], origin[1]],
        [first[2], second[2], axis[2], origin[2]],
    ])
}

fn extent(half: [f64; 3]) -> String {
    format!(
        "float3[] extent = [{}, {}]",
        floats(&half.map(|value| -value)),
        floats(&half)
    )
}

/// The prim of `shape`, or `None` for a shape that is not a primitive or
/// has no placement.
pub(super) fn prim(shape: &ColliderShape, length: f64) -> Option<PrimitivePrim> {
    Some(match shape {
        ColliderShape::Capsule { start, end, radius } => {
            let (start, end) = (start.get(), end.get());
            let delta = [end.x - start.x, end.y - start.y, end.z - start.z];
            let distance = delta.iter().map(|value| value * value).sum::<f64>().sqrt();
            if !(distance > 0.0 && distance.is_finite()) {
                return None;
            }
            let middle = [
                f64::midpoint(start.x, end.x),
                f64::midpoint(start.y, end.y),
                f64::midpoint(start.z, end.z),
            ];
            let radius = radius.get() / length;
            let height = distance / length;
            PrimitivePrim {
                type_name: "Capsule",
                transform: along(delta.map(|value| value / distance), middle)?,
                scale: [1.0; 3],
                properties: vec![
                    "uniform token axis = \"Z\"".to_owned(),
                    extent([radius, radius, height / 2.0 + radius]),
                    format!("double height = {}", real(height)),
                    format!("double radius = {}", real(radius)),
                ],
            }
        }
        ColliderShape::Sphere { center, radius } => {
            let center = center.get();
            let radius = radius.get() / length;
            PrimitivePrim {
                type_name: "Sphere",
                transform: Transform::affine([
                    [1.0, 0.0, 0.0, center.x],
                    [0.0, 1.0, 0.0, center.y],
                    [0.0, 0.0, 1.0, center.z],
                ])?,
                scale: [1.0; 3],
                properties: vec![
                    extent([radius; 3]),
                    format!("double radius = {}", real(radius)),
                ],
            }
        }
        ColliderShape::Cuboid { placement, size } => PrimitivePrim {
            type_name: "Cube",
            transform: *placement,
            scale: size.map(|value| value.get() / length),
            properties: vec![extent([0.5; 3]), "double size = 1".to_owned()],
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
