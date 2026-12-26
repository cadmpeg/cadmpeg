// SPDX-License-Identifier: Apache-2.0
//! Analytic surfaces that a `b5 03 3d` record copies without a scale.

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, OrthonormalFrame3, UnitVector3};

use super::surface_copy::CopyRecord;
use super::{B5Profile, B5Record, B5Surface};
use crate::checked::ExactUnitVector3;

pub(super) struct SurfacePlacement {
    pub(super) source: u32,
    bounds: [IncreasingParameterInterval; 2],
    placement: Transform,
}

/// Largest rounding of a stored placement axis.
const EPS_PLACEMENT_AXIS: f64 = 1.0e-9;

impl SurfacePlacement {
    pub(super) fn parse(record: &B5Record) -> Option<Self> {
        let copy = CopyRecord::read(record)?;
        (copy.ordinals == [[1; 2]; 2]).then_some(())?;
        let [u, v] = copy.bounds.map(IncreasingParameterInterval::new);
        let axis = |row: usize| {
            [
                copy.images[0][row],
                copy.images[1][row],
                copy.images[2][row],
                copy.translation[row],
            ]
        };
        let placement = Transform::affine([axis(0), axis(1), axis(2)])?
            .nearest_rigid(2.0 * EPS_PLACEMENT_AXIS)?
            .into();
        Some(Self {
            source: copy.base,
            bounds: [u?, v?],
            placement,
        })
    }

    fn rotate(&self, vector: [f64; 3]) -> Option<[f64; 3]> {
        self.placement
            .apply_vector(Vector3::from(vector))
            .map(|value| value.get().into())
    }

    fn point(&self, point: FinitePoint3) -> Option<FinitePoint3> {
        self.placement.apply_point(point.get())
    }

    fn direction(&self, direction: &UnitVector3) -> Option<UnitVector3> {
        self.placement
            .apply_vector(*direction.as_raw())
            .and_then(|value| UnitVector3::new(value.get()))
    }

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
        let direction = |value: &ExactUnitVector3| ExactUnitVector3::new(self.rotate(value.get())?);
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
                    FiniteVector3::new(self.rotate(value.get().into())?.into())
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
mod tests {
    use super::*;

    fn copy_record(images: [[f64; 3]; 3], translation: [f64; 3]) -> B5Record {
        let mut payload = vec![0x81, 0x85];
        for value in [0.0_f64, 0.0, 1.0, 1.0] {
            payload.extend(value.to_le_bytes());
        }
        payload.extend([0x05, 0x05, 0x05, 0x05]);
        for value in images.into_iter().flatten().chain(translation) {
            payload.extend(value.to_le_bytes());
        }
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x3d,
            object_id: 10,
            payload,
        }
    }

    #[test]
    fn symmetrically_perturbed_0x3d_placement_orthonormalizes_symmetrically() {
        let record = copy_record(
            [[1.0, 0.6e-9, 0.0], [0.6e-9, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [1.0, 2.0, 3.0],
        );
        let placement = SurfacePlacement::parse(&record)
            .expect("symmetric 0.6e-9 perturbation must be admitted and polar-orthonormalized");
        let x = placement
            .direction(&UnitVector3::X_AXIS)
            .expect("rotated x");
        let y = placement
            .direction(&UnitVector3::Y_AXIS)
            .expect("rotated y");
        assert!(x.as_raw().y.abs() <= 1.0e-15, "got {:?}", x.as_raw());
        assert!(y.as_raw().x.abs() <= 1.0e-15, "got {:?}", y.as_raw());
    }
}
