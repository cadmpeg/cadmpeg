// SPDX-License-Identifier: Apache-2.0
//! Primitive colliders: `Capsule`, `Sphere`, and `Cube` prims with
//! `PhysicsCollisionAPI` and the guide purpose (spec §16.3).
//!
//! The collider states its shape in the coordinates of the definition that
//! holds the prim, in millimetres.

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::solver::SolverTarget;
use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

use crate::schema::physics::PrimitiveShape;
use crate::schema::physx::Holder;
use crate::schema::xform::Affine;
use crate::stage::Prim;

/// Relative tolerance of the orthogonality and of the uniform scale of a
/// primitive's transform.
const TOLERANCE: f64 = 1e-6;

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

/// The unit axes and the scales of the linear part of `matrix`, where its
/// columns are orthogonal and it keeps orientation.
fn frame(matrix: &Affine) -> Option<([[f64; 3]; 3], [f64; 3])> {
    let columns = [0, 1, 2].map(|column| [0, 1, 2].map(|row| matrix[row][column]));
    let scales = columns.map(|column| dot(column, column).sqrt());
    if scales
        .iter()
        .any(|scale| !(scale.is_finite() && *scale > 0.0))
    {
        return None;
    }
    for (first, second) in [(0, 1), (0, 2), (1, 2)] {
        if dot(columns[first], columns[second]).abs() > TOLERANCE * scales[first] * scales[second] {
            return None;
        }
    }
    let x = columns[0].map(|value| value / scales[0]);
    let y = columns[1].map(|value| value / scales[1]);
    // The axes are made exactly orthonormal: z from x and y, then y from z
    // and x.
    let z = cross(x, y);
    let y = cross(z, x);
    if dot(z, columns[2]) <= 0.0 {
        return None;
    }
    Some(([x, y, z], scales))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let c = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    let norm = dot(c, c).sqrt();
    c.map(|value| value / norm)
}

/// The one scale of `scales`, where they agree.
fn uniform(scales: [f64; 3]) -> Option<f64> {
    let [first, second, third] = scales;
    let largest = first.max(second).max(third);
    (largest - first.min(second).min(third) <= TOLERANCE * largest).then_some(first)
}

/// The shape of `shape` placed by `matrix`, with millimetres per scene unit
/// `scale`, or `None` where the placement does not keep the shape.
fn placed(shape: PrimitiveShape, matrix: &Affine, scale: f64) -> Option<ColliderShape> {
    let (axes, scales) = frame(matrix)?;
    let origin = [matrix[0][3], matrix[1][3], matrix[2][3]];
    let point = |offset: [f64; 3]| {
        FinitePoint3::new(Point3::new(
            (origin[0] + offset[0]) * scale,
            (origin[1] + offset[1]) * scale,
            (origin[2] + offset[2]) * scale,
        ))
    };
    Some(match shape {
        PrimitiveShape::Capsule {
            axis,
            height,
            radius,
        } => {
            let factor = uniform(scales)?;
            let half = axes[axis].map(|value| value * height * factor / 2.0);
            ColliderShape::Capsule {
                start: point(half.map(|value| -value))?,
                end: point(half)?,
                radius: PositiveReal::new(radius * factor * scale)?,
            }
        }
        PrimitiveShape::Sphere { radius } => ColliderShape::Sphere {
            center: point([0.0; 3])?,
            radius: PositiveReal::new(radius * uniform(scales)? * scale)?,
        },
        PrimitiveShape::Cube { size } => {
            let [x, y, z] = axes;
            ColliderShape::Cuboid {
                placement: Transform::affine([
                    [x[0], y[0], z[0], origin[0] * scale],
                    [x[1], y[1], z[1], origin[1] * scale],
                    [x[2], y[2], z[2], origin[2] * scale],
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
        placement: &Affine,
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
