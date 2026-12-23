// SPDX-License-Identifier: Apache-2.0
//! Analytic surfaces that a `b5 03 3d` record copies without a scale.

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, OrthonormalFrame3, UnitVector3};

use super::surface_copy::CopyRecord;
use super::{B5Profile, B5Record, B5Surface};
use crate::checked::ExactUnitVector3;
use crate::families::b5::vecmath::{add, components, coordinates, scale};

/// A source surface, its chart bounds, and the rigid motion that places it.
pub(super) struct SurfacePlacement {
    pub(super) source: u32,
    /// Lower and upper bounds of the first, then of the second, parameter.
    bounds: [IncreasingParameterInterval; 2],
    /// Images of the model axes.
    axes: [[f64; 3]; 3],
    /// Image of the model origin.
    origin: [f64; 3],
}

/// Largest rounding of a stored placement axis.
const EPS_PLACEMENT_AXIS: f64 = 1.0e-9;

/// Admit three right-handed unit axes and remove their rounding.
fn orthonormal_axes(stored: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let [x, y, z] = stored.map(Vector3::from);
    let along = z.unit()?;
    let across = (x - along.scale(x.dot(along))).unit()?;
    let axes = [across, along.cross(across), along];
    axes.iter()
        .zip([x, y, z])
        .all(|(axis, stored)| (*axis - stored).norm() <= EPS_PLACEMENT_AXIS)
        .then(|| axes.map(Into::into))
}

impl SurfacePlacement {
    pub(super) fn parse(record: &B5Record) -> Option<Self> {
        let copy = CopyRecord::read(record)?;
        // An analytic chart has no knots, so its ordinals are one.
        (copy.ordinals == [[1; 2]; 2]).then_some(())?;
        let [u, v] = copy.bounds.map(IncreasingParameterInterval::new);
        Some(Self {
            source: copy.base,
            bounds: [u?, v?],
            axes: orthonormal_axes(copy.images)?,
            origin: copy.translation,
        })
    }

    fn rotate(&self, vector: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = self.axes;
        add(
            add(scale(x, vector[0]), scale(y, vector[1])),
            scale(z, vector[2]),
        )
    }

    fn point(&self, point: FinitePoint3) -> Option<FinitePoint3> {
        FinitePoint3::new(add(self.origin, self.rotate(coordinates(point))).into())
    }

    fn direction(&self, direction: &UnitVector3) -> Option<UnitVector3> {
        UnitVector3::new(Vector3::from(self.rotate(components(direction))))
    }

    /// Place a cylinder or a revolution whose chart has the stored bounds.
    /// `profile` is the identity of the placed profile of a revolution.
    pub(super) fn surface(&self, source: &B5Surface, profile: u32) -> Option<B5Surface> {
        match source {
            B5Surface::Cylinder {
                origin,
                frame,
                radius,
                u_range,
                v_range,
                angular_scale,
                chart_origin,
            } => (self.bounds == [*u_range, *v_range]).then_some(B5Surface::Cylinder {
                origin: self.point(*origin)?,
                frame: OrthonormalFrame3::new(
                    self.direction(frame.axis())?.into(),
                    self.direction(frame.reference())?.into(),
                )?,
                radius: *radius,
                u_range: *u_range,
                v_range: *v_range,
                angular_scale: *angular_scale,
                chart_origin: *chart_origin,
            }),
            B5Surface::Revolution {
                axis_origin,
                axis_direction,
                profile_range,
                angular_range,
                angular_scale,
                ..
            } => {
                (self.bounds == [*profile_range, *angular_range]).then_some(B5Surface::Revolution {
                    profile_curve: profile,
                    axis_origin: self.point(*axis_origin)?,
                    axis_direction: self.direction(axis_direction)?,
                    profile_range: *profile_range,
                    angular_range: *angular_range,
                    angular_scale: *angular_scale,
                })
            }
            _ => None,
        }
    }

    pub(super) fn profile(&self, source: &B5Profile) -> Option<B5Profile> {
        let direction = |value: &ExactUnitVector3| ExactUnitVector3::new(self.rotate(value.get()));
        Some(match source {
            B5Profile::Line {
                point,
                direction: along,
                parameter_range,
            } => B5Profile::Line {
                point: self.point(*point)?,
                direction: direction(along)?,
                parameter_range: *parameter_range,
            },
            B5Profile::Conic {
                center,
                directions: [x, y],
                scale,
                parameter_range,
            } => {
                let direction = |value: &FiniteVector3| {
                    FiniteVector3::new(self.rotate(value.get().into()).into())
                };
                B5Profile::Conic {
                    center: self.point(*center)?,
                    directions: [direction(x)?, direction(y)?],
                    scale: *scale,
                    parameter_range: *parameter_range,
                }
            }
            B5Profile::Arc {
                center,
                direction_x,
                direction_y,
                radius,
                parameter_range,
            } => B5Profile::Arc {
                center: self.point(*center)?,
                direction_x: direction(direction_x)?,
                direction_y: direction(direction_y)?,
                radius: *radius,
                parameter_range: *parameter_range,
            },
        })
    }
}

#[cfg(test)]
mod tests;
