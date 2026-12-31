// SPDX-License-Identifier: Apache-2.0
//! The `UsdGeom` intrinsic primitives (spec §11.5) as B-rep records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::brep::primitive::{self, Segment};
use crate::brep::Brep;
use crate::schema::intrinsic::{Axis, Primitive};

fn frustum(bottom: f64, top: f64, height: f64, axis: Axis) -> Brep {
    let (low, high) = (-height / 2.0, height / 2.0);
    let mut points = vec![[0.0, low]];
    if bottom > 0.0 {
        points.push([bottom, low]);
    }
    if top > 0.0 {
        points.push([top, high]);
    }
    points.push([0.0, high]);
    let segments: Vec<Segment> = points.windows(2).map(|_| Segment::Line).collect();
    primitive::revolved(&points, &segments, axis)
}

pub(crate) fn records(shape: Primitive) -> Result<Brep, String> {
    Ok(match shape {
        Primitive::Cube { size } => primitive::cube(size),
        Primitive::Sphere { radius } => primitive::sphere(radius),
        Primitive::Plane {
            width,
            length,
            axis,
        } => primitive::plane(width, length, axis),
        Primitive::Frustum {
            bottom,
            top,
            height,
            axis,
        } => frustum(bottom, top, height, axis),
        Primitive::Capsule {
            bottom,
            top,
            height,
            axis,
        } => {
            if bottom != top {
                return Err("a capsule with unequal radii has no spherical caps".to_owned());
            }
            let (low, high) = (-height / 2.0, height / 2.0);
            primitive::revolved(
                &[
                    [0.0, low - bottom],
                    [bottom, low],
                    [top, high],
                    [0.0, high + top],
                ],
                &[
                    Segment::Arc { center: low },
                    Segment::Line,
                    Segment::Arc { center: high },
                ],
                axis,
            )
        }
    })
}
