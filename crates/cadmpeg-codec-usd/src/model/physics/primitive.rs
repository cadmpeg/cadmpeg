// SPDX-License-Identifier: Apache-2.0
//! Primitive colliders: `Capsule`, `Sphere`, and `Cube` prims with
//! `PhysicsCollisionAPI` and the guide purpose (spec §16.3).
//!
//! The collider states its shape in the coordinates of the definition that
//! holds the prim, in millimetres.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::schema::physics::PrimitiveShape;
use crate::schema::physx::Holder;
use crate::stage::Prim;

/// Relative tolerance of the orthogonality and of the uniform scale of a
/// primitive's transform.
const TOLERANCE: f64 = 1e-6;

/// The unit axes and the scales of the linear part of `matrix`, where its
/// columns are orthogonal and it keeps orientation.
fn frame(matrix: Transform) -> Option<([Vector3; 3], [f64; 3])> {
    let [first, second, third] = matrix
        .linear_columns()
        .map(|column| UnitVector3::normalized_with_length(column.get()));
    let ((first, x_scale), (second, y_scale), (third, z_scale)) = (first?, second?, third?);
    let [first, second, third] = [first, second, third].map(Vector3::from);
    if [(first, second), (first, third), (second, third)]
        .iter()
        .any(|(left, right)| left.dot(*right).abs() > TOLERANCE)
    {
        return None;
    }
    // The axes are made exactly orthonormal: z from x and y, then y from z
    // and x.
    let z = Vector3::from(UnitVector3::normalized(first.cross(second))?);
    let y = Vector3::from(UnitVector3::normalized(z.cross(first))?);
    if z.dot(third) <= 0.0 {
        return None;
    }
    Some((
        [first, y, z],
        [x_scale, y_scale, z_scale].map(PositiveReal::get),
    ))
}

/// The one scale of `scales`, where they agree.
fn uniform(scales: [f64; 3]) -> Option<f64> {
    let [first, second, third] = scales;
    let largest = first.max(second).max(third);
    (largest - first.min(second).min(third) <= TOLERANCE * largest).then_some(first)
}

/// The shape of `shape` placed by `matrix`, with millimetres per scene unit
/// `scale`, or `None` where the placement does not keep the shape.
fn placed(shape: PrimitiveShape, matrix: Transform, scale: f64) -> Option<ColliderShape> {
    let (axes, scales) = frame(matrix)?;
    let origin = matrix.translation().get();
    let point = |offset: Vector3| {
        let reached = (origin + offset).scale(scale);
        FinitePoint3::new(Point3::new(reached.x, reached.y, reached.z))
    };
    Some(match shape {
        PrimitiveShape::Capsule {
            axis,
            height,
            radius,
        } => {
            let factor = uniform(scales)?;
            let half = axes[axis].scale(height * factor / 2.0);
            ColliderShape::Capsule {
                start: point(half.scale(-1.0))?,
                end: point(half)?,
                radius: PositiveReal::new(radius * factor * scale)?,
            }
        }
        PrimitiveShape::Sphere { radius } => ColliderShape::Sphere {
            center: point(Vector3::new(0.0, 0.0, 0.0))?,
            radius: PositiveReal::new(radius * uniform(scales)? * scale)?,
        },
        PrimitiveShape::Cube { size } => {
            let [x, y, z] = axes;
            ColliderShape::Cuboid {
                placement: Transform::affine([
                    [x.x, y.x, z.x, origin.x * scale],
                    [x.y, y.y, z.y, origin.y * scale],
                    [x.z, y.z, z.z, origin.z * scale],
                ])?,
                size: [
                    PositiveReal::new(size * scales[0] * scale)?,
                    PositiveReal::new(size * scales[1] * scale)?,
                    PositiveReal::new(size * scales[2] * scale)?,
                ],
            }
        }
    })
}

impl crate::model::Builder<'_, '_, '_, '_> {
    /// Adds the collider of primitive collider `prim`, whose placement in
    /// the coordinates of definition `owner` is `placement`. Returns
    /// whether `prim` is such a collider; a prim that is not is read as
    /// geometry.
    pub(in crate::model) fn primitive_collider(
        &mut self,
        prim: &Prim<'_>,
        owner: &str,
        placement: Transform,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        if !crate::schema::physics::is_primitive_collider(prim, &mut self.issues) {
            return Ok(false);
        }
        let Some(shape) = crate::schema::physics::primitive_shape(prim, &mut self.issues)
            .ok()
            .and_then(|shape| placed(shape, placement, self.scale))
        else {
            return Ok(false);
        };
        let data = crate::schema::physics::collision(prim, &mut self.issues);
        let material = self.physics_material(prim)?;
        let id = crate::ids::collider(&prim.path);
        self.colliders.insert(id.clone());
        self.ir.model.colliders.push(Collider {
            id: id.clone(),
            target: PhysicsTarget::Definition {
                definition: crate::ids::definition(owner),
            }
            .into(),
            shape,
            enabled: data.enabled,
            material,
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
