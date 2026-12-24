// SPDX-License-Identifier: Apache-2.0
//! Primitive colliders as `UsdGeom` `Capsule`, `Sphere`, and `Cube` prims
//! with the guide purpose (spec §16.3).

use cadmpeg_ir::physics::ColliderShape;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::reference::ReferenceRule;
use cadmpeg_ir::units::UnitVector3;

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

/// A rigid transform whose z axis is `axis` and whose origin is `origin`.
fn along(axis: UnitVector3, origin: [f64; 3]) -> Option<Transform> {
    let first = *ReferenceRule::USD_COLLIDER.direction(axis).as_raw();
    let axis = *axis.as_raw();
    let second = axis.cross(first);
    Transform::affine([
        [first.x, second.x, axis.x, origin[0]],
        [first.y, second.y, axis.y, origin[1]],
        [first.z, second.z, axis.z, origin[2]],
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
            let (axis, distance) = UnitVector3::normalized_with_length(end.vector_from(start))?;
            let middle = [
                f64::midpoint(start.x, end.x),
                f64::midpoint(start.y, end.y),
                f64::midpoint(start.z, end.z),
            ];
            let radius = radius.get() / length;
            let height = distance.get() / length;
            PrimitivePrim {
                type_name: "Capsule",
                transform: along(axis, middle)?,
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
