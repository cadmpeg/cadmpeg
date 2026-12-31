// SPDX-License-Identifier: Apache-2.0
//! Primitive colliders: `Capsule`, `Sphere`, and `Cube` prims with
//! `PhysicsCollisionAPI` and the guide purpose (spec §16.3).
//!
//! The collider states its shape in the coordinates of the definition that
//! holds the prim, in millimetres.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::transform::Transform;

use crate::schema::intrinsic::{Axis, Primitive};
use crate::schema::physx::Holder;
use crate::stage::Prim;

const TOLERANCE: f64 = 1e-6;

fn frame(matrix: Transform) -> Option<([Vector3; 3], [f64; 3])> {
    let [first, second, third] = matrix
        .linear_columns()
        .map(|column| UnitVector3::normalized_with_length(column.get()));
    let ((first, x_scale), (second, y_scale), (third, z_scale)) = (first?, second?, third?);
    let turn = Transform::from_columns([first, second, third].map(Vector3::from))?
        .nearest_rigid(TOLERANCE)?;
    Some((
        turn.linear_columns().map(FiniteVector3::get),
        [x_scale, y_scale, z_scale].map(PositiveReal::get),
    ))
}

fn uniform(scales: [f64; 3]) -> Option<f64> {
    let [first, second, third] = scales;
    let largest = first.max(second).max(third);
    (largest - first.min(second).min(third) <= TOLERANCE * largest).then_some(first)
}

fn placed(
    shape: Primitive,
    matrix: Transform,
    scale: f64,
) -> Result<ColliderShape, Option<&'static str>> {
    let (axes, scales) = frame(matrix).ok_or(None)?;
    let origin = matrix.translation().get();
    let point = |offset: Vector3, property: &'static str| {
        let reached = Vector3::new(
            origin.x + offset.x,
            origin.y + offset.y,
            origin.z + offset.z,
        )
        .scale(scale);
        FinitePoint3::new(Point3::new(reached.x, reached.y, reached.z)).ok_or(Some(property))
    };
    let positive_scaled = |value: f64, factor: f64, property: &'static str| {
        let scaled = value * factor * scale;
        PositiveReal::new(scaled).ok_or_else(|| (!scaled.is_finite()).then_some(property))
    };
    Ok(match shape {
        Primitive::Capsule {
            bottom: radius,
            top,
            height,
            axis,
        } if radius == top => {
            let factor = uniform(scales).ok_or(None)?;
            let [x, y, z] = axes;
            let along = match axis {
                Axis::X => x,
                Axis::Y => y,
                Axis::Z => z,
            };
            let half = along.scale(height * factor / 2.0);
            ColliderShape::Capsule {
                start: point(half.scale(-1.0), "height")?,
                end: point(half, "height")?,
                radius: positive_scaled(radius, factor, "radius")?,
            }
        }
        Primitive::Sphere { radius } => {
            let factor = uniform(scales).ok_or(None)?;
            ColliderShape::Sphere {
                center: point(Vector3::new(0.0, 0.0, 0.0), "xformOp:translate")?,
                radius: positive_scaled(radius, factor, "radius")?,
            }
        }
        Primitive::Cube { size } => {
            let [x, y, z] = axes;
            ColliderShape::Cuboid {
                placement: Transform::affine([
                    [x.x, y.x, z.x, origin.x * scale],
                    [x.y, y.y, z.y, origin.y * scale],
                    [x.z, y.z, z.z, origin.z * scale],
                ])
                .ok_or(Some("xformOp:translate"))?,
                size: [
                    positive_scaled(size, scales[0], "size")?,
                    positive_scaled(size, scales[1], "size")?,
                    positive_scaled(size, scales[2], "size")?,
                ],
            }
        }
        _ => return Err(None),
    })
}

impl crate::model::Builder<'_, '_, '_, '_> {
    pub(in crate::model) fn primitive_collider(
        &mut self,
        prim: &Prim<'_>,
        owner: &str,
        placement: Transform,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        if !crate::schema::physics::is_primitive_collider(prim, &mut self.issues) {
            return Ok(false);
        }
        let shape = match crate::schema::intrinsic::read(prim, &mut self.issues) {
            Ok(shape) => match placed(shape, placement, self.scale) {
                Ok(shape) => shape,
                Err(overflow) => {
                    if let Some(property) = overflow {
                        self.tallies
                            .physics_properties
                            .push(format!("{}.{property}", prim.path));
                    }
                    return Ok(false);
                }
            },
            Err(_) => return Ok(false),
        };
        let data = crate::schema::physics::collision(prim, &mut self.issues);
        let material = self.physics_material(prim)?;
        let id = crate::ids::collider(&prim.path);
        self.colliders.insert(id.clone());
        self.ir.model.colliders.push(Collider {
            material,
            ..Collider::new(
                id.clone(),
                PhysicsTarget::Definition {
                    definition: crate::ids::definition(owner),
                }
                .into(),
                shape,
                data.enabled,
            )
        });
        self.admit("usd_collider")?;
        self.physx(
            prim,
            &[Holder::Collision],
            Some(&SolverTarget::Collider { collider: id }),
            None,
        );
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
