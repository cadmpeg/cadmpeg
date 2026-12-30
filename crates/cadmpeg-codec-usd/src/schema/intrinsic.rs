// SPDX-License-Identifier: Apache-2.0
//! The `UsdGeom` intrinsic primitives (spec §11.5), in scene units.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::schema::{real, token, Issues};
use crate::stage::Prim;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    Z,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Primitive {
    Cube {
        size: f64,
    },
    Sphere {
        radius: f64,
    },
    Plane {
        width: f64,
        length: f64,
        axis: Axis,
    },
    /// A cylinder, a cone, or a frustum. One radius can be zero.
    Frustum {
        bottom: f64,
        top: f64,
        height: f64,
        axis: Axis,
    },
    Capsule {
        bottom: f64,
        top: f64,
        height: f64,
        axis: Axis,
    },
}

fn axis(prim: &Prim<'_>, issues: &mut Issues) -> Result<Axis, String> {
    match token(prim, "axis", issues).as_deref() {
        None | Some("Z") => Ok(Axis::Z),
        Some("X") => Ok(Axis::X),
        Some("Y") => Ok(Axis::Y),
        Some(_) => Err("the axis is not X, Y, or Z".to_owned()),
    }
}

pub(crate) fn read(prim: &Prim<'_>, issues: &mut Issues) -> Result<Primitive, String> {
    let type_name = prim.type_name().unwrap_or_default();
    let mut size = |name: &str, unauthored: f64| real(prim, name, issues).unwrap_or(unauthored);
    let positive = |value: f64| value.is_finite() && value > 0.0;
    let (primitive, valid) = match type_name {
        "Cube" => {
            let size = size("size", 2.0);
            (Primitive::Cube { size }, positive(size))
        }
        "Sphere" => {
            let radius = size("radius", 1.0);
            (Primitive::Sphere { radius }, positive(radius))
        }
        "Plane" => {
            let (width, length) = (size("width", 2.0), size("length", 2.0));
            let axis = axis(prim, issues)?;
            let plane = Primitive::Plane {
                width,
                length,
                axis,
            };
            (plane, positive(width) && positive(length))
        }
        "Cylinder" | "Cone" | "Cylinder_1" => {
            let (bottom, top) = match type_name {
                "Cylinder_1" => (size("radiusBottom", 1.0), size("radiusTop", 1.0)),
                "Cone" => (size("radius", 1.0), 0.0),
                _ => [size("radius", 1.0); 2].into(),
            };
            let height = size("height", 2.0);
            let axis = axis(prim, issues)?;
            let frustum = Primitive::Frustum {
                bottom,
                top,
                height,
                axis,
            };
            // One radius can be zero, which is an apex.
            let radii = bottom >= 0.0 && top >= 0.0 && positive(bottom + top);
            (frustum, radii && positive(height))
        }
        "Capsule" | "Capsule_1" => {
            let (bottom, top) = if type_name == "Capsule" {
                [size("radius", 0.5); 2].into()
            } else {
                (size("radiusBottom", 0.5), size("radiusTop", 0.5))
            };
            let height = size("height", 1.0);
            let axis = axis(prim, issues)?;
            let capsule = Primitive::Capsule {
                bottom,
                top,
                height,
                axis,
            };
            (
                capsule,
                positive(bottom) && positive(top) && positive(height),
            )
        }
        _ => return Err(format!("{type_name} is not an intrinsic primitive")),
    };
    if valid {
        Ok(primitive)
    } else {
        Err(format!("a {type_name} dimension is not a positive number"))
    }
}
