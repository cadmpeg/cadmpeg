// SPDX-License-Identifier: Apache-2.0
//! Class-`3d` surface copies.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::blends::{
    RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::transform::Transform;

use super::{B5Profile, B5Record, B5Surface};
use crate::checked::ExactUnitVector3;
use crate::layout::b5_surface_copy_tail as tail;
use crate::wire;
use crate::wire::bytes::{allocation_reference, compact_int, read_f64_array, AllocationReference};
use cadmpeg_core::decode::View;

/// Largest rounding of the stored images.
const IMAGE_TOLERANCE: f64 = 2.0e-9;

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct SurfaceCopy {
    pub(in crate::families) base: CopiedBase,
    pub(in crate::families) scale: PositiveReal,
    pub(in crate::families) placement: Transform,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) enum CopiedBase {
    Surface(u32),
    Ruled(Box<NurbsSurface>),
}

/// The fields that follow the base reference of a class-`3d` record.
pub(in crate::families) struct CopyTail {
    /// `u0`, `v0`, `u1`, `v1`.
    pub(in crate::families) bounds: [f64; 4],
    /// The knot that each bound counts from.
    pub(in crate::families) ordinals: [u32; 4],
    pub(in crate::families) map: Transform,
}

impl CopyTail {
    /// `ordinal` reads one knot ordinal in the integer form of the family.
    pub(in crate::families) fn read(
        bytes: &[u8],
        ordinal: impl Fn(&[u8], &mut usize) -> Option<u32>,
    ) -> Option<Self> {
        let mut at = tail::ORDINALS;
        let mut ordinals = [0; 4];
        for value in &mut ordinals {
            *value = ordinal(bytes, &mut at)?;
        }
        (bytes.len() == at.checked_add(tail::LEN.checked_sub(tail::IMAGE_X)?)?).then_some(())?;
        let vector = |field: usize| {
            let at = at.checked_add(field.checked_sub(tail::IMAGE_X)?)?;
            Some(Vector3::from(
                read_f64_array::<3>(bytes, at)?.map(FiniteReal::get),
            ))
        };
        let images = [
            vector(tail::IMAGE_X)?,
            vector(tail::IMAGE_Y)?,
            vector(tail::IMAGE_Z)?,
        ];
        Some(Self {
            bounds: read_f64_array::<4>(bytes, tail::BOUNDS)?.map(FiniteReal::get),
            ordinals,
            map: Transform::from_columns(images)?
                .with_translation(FiniteVector3::new(vector(tail::TRANSLATION)?)?),
        })
    }

    /// The base surface and the rigid map of a consolidated class-`3d` copy.
    pub(in crate::families) fn read_rigid_3d(
        payload: &[u8],
    ) -> Option<(AllocationReference, Transform)> {
        const ORTHOGONALITY_TOLERANCE: f64 = 1.0e-9;
        let mut at = 0;
        let base = allocation_reference(payload, &mut at)?;
        let Self {
            bounds: [u0, v0, u1, v1],
            ordinals,
            map,
        } = Self::read(payload.get(at..)?, |bytes, at| {
            let value = View::u32_le_at(bytes, *at)?;
            *at = at.checked_add(size_of::<u32>())?;
            Some(value)
        })?;
        if u0 >= u1 || v0 >= v1 || ordinals.contains(&0) {
            return None;
        }
        let [Some(x), Some(y), Some(z)] = [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ]
        .map(|axis| map.apply_vector(axis)?.unit_nonzero()) else {
            return None;
        };
        Transform::from_columns([x, y, z])?.rigid_mirrored(ORTHOGONALITY_TOLERANCE)?;
        Some((base, map))
    }
}

/// The copies that `records` state, by the id of the result surface. The
/// result of a class-`40` record over a copied guide is a copy.
pub(super) fn surface_copies<'a>(
    records: &[B5Record],
    record: impl Fn(u32) -> Option<&'a B5Record>,
) -> BTreeMap<u32, SurfaceCopy> {
    records
        .iter()
        .filter_map(|stated| {
            let copy = SurfaceCopy::read(stated).or_else(|| copied_ruling(stated, &record))?;
            Some((stated.object_id, copy))
        })
        .collect()
}

/// The copy that a class-`40` record rules over the guide that its class-`3d`
/// guide reference maps.
fn copied_ruling<'a>(
    ruled: &B5Record,
    record: impl Fn(u32) -> Option<&'a B5Record>,
) -> Option<SurfaceCopy> {
    let mut mapped = None;
    let surface = super::ruled_surface(ruled, |guide| {
        let copy = SurfaceCopy::read(record(guide)?)?;
        let CopiedBase::Surface(base) = copy.base else {
            return None;
        };
        mapped = Some(copy);
        record(base)
    })?;
    let B5Surface::Nurbs(surface) = surface else {
        return None;
    };
    Some(SurfaceCopy {
        base: CopiedBase::Ruled(Box::new(surface)),
        ..mapped?
    })
}

impl SurfaceCopy {
    fn read(record: &B5Record) -> Option<Self> {
        (record.family == 0xb5 && record.class == 0x3d).then_some(())?;
        let (references, position) = wire::tokens::counted_refs(&record.payload)?;
        let [base] = references[..] else {
            return None;
        };
        let stated = CopyTail::read(record.payload.get(position..)?, compact_int)?;
        let (placement, scale) = match stated.map.nearest_rigid(IMAGE_TOLERANCE) {
            Some(placement) => (placement, PositiveReal::ONE),
            None => stated.map.scaled_rigid(IMAGE_TOLERANCE)?,
        };
        Some(Self {
            base: CopiedBase::Surface(base),
            scale,
            placement: placement.into(),
        })
    }

    fn point(&self, point: FinitePoint3) -> Option<FinitePoint3> {
        self.placement.apply_point(point.scaled(self.scale)?.get())
    }

    fn vector(&self, vector: FiniteVector3) -> Option<FiniteVector3> {
        self.placement
            .apply_vector(vector.get().scale(self.scale.get()))
    }

    fn length(&self, length: PositiveLength) -> Option<PositiveLength> {
        PositiveLength::new(length.get() * self.scale.get())
    }

    fn chart_scale(&self, scale: PositiveReal) -> Option<PositiveReal> {
        PositiveReal::new(scale.get() * self.scale.get())
    }

    fn unit(&self, direction: &UnitVector3) -> Option<UnitVector3> {
        UnitVector3::new(self.placement.apply_vector(*direction.as_raw())?.get())
    }

    fn exact_unit(&self, direction: &ExactUnitVector3) -> Option<ExactUnitVector3> {
        let image = self.placement.apply_vector(direction.get().into())?;
        ExactUnitVector3::new(image.get().into())
    }

    fn frame(&self, frame: &OrthonormalFrame3) -> Option<OrthonormalFrame3> {
        OrthonormalFrame3::new(
            self.unit(frame.axis())?.into(),
            self.unit(frame.reference())?.into(),
        )
    }

    /// The copy of `source` as the surface `object_id`, in the native chart of
    /// `source`.
    pub(super) fn surface(&self, source: &B5Surface, object_id: u32) -> Option<B5Surface> {
        let mut copy = source.clone();
        match &mut copy {
            B5Surface::UnresolvedNurbs { .. } | B5Surface::Unknown { .. } => return None,
            B5Surface::Plane {
                origin,
                frame,
                direction_v,
                chart_scale,
                ..
            } => {
                *origin = self.point(*origin)?;
                *frame = self.frame(frame)?;
                *direction_v = self.exact_unit(direction_v)?;
                *chart_scale = self.chart_scale(*chart_scale)?;
            }
            B5Surface::Cylinder {
                origin,
                frame,
                radius,
                chart_scale,
                ..
            } => {
                *origin = self.point(*origin)?;
                *frame = self.frame(frame)?;
                *radius = self.length(*radius)?;
                *chart_scale = self.chart_scale(*chart_scale)?;
            }
            B5Surface::Cone {
                origin,
                frame,
                direction_y,
                reference_radius,
                chart_scale,
                surface,
                ..
            } => {
                *origin = self.point(*origin)?;
                *frame = self.frame(frame)?;
                *direction_y = self.unit(direction_y)?;
                *reference_radius = FiniteReal::new(reference_radius.get() * self.scale.get())?;
                *chart_scale = self.chart_scale(*chart_scale)?;
                if let Some(cone) = surface {
                    *cone = ConeSurface::new(
                        self.point(cone.origin())?,
                        *frame,
                        cone.radius().scaled(self.scale)?,
                        cone.ratio(),
                        cone.half_angle(),
                    );
                }
            }
            B5Surface::Sphere {
                center,
                frame,
                direction_y,
                radius,
                ..
            } => {
                *center = self.point(*center)?;
                *frame = self.frame(frame)?;
                *direction_y = self.unit(direction_y)?;
                *radius = self.length(*radius)?;
            }
            B5Surface::Torus {
                center,
                frame,
                direction_y,
                major_radius,
                minor_radius,
                ..
            } => {
                *center = self.point(*center)?;
                *frame = self.frame(frame)?;
                *direction_y = self.exact_unit(direction_y)?;
                *major_radius = self.length(*major_radius)?;
                *minor_radius = self.length(*minor_radius)?;
            }
            B5Surface::Revolution {
                profile_curve,
                axis_origin,
                axis_direction,
                ..
            } => {
                *profile_curve = object_id;
                *axis_origin = self.point(*axis_origin)?;
                *axis_direction = self.unit(axis_direction)?;
            }
            B5Surface::Nurbs(surface) => *surface = self.nurbs(surface)?,
            B5Surface::RollingBall {
                carrier_object_id,
                definition,
            } => {
                *carrier_object_id = object_id;
                **definition = self.rolling_ball(definition)?;
            }
        }
        Some(copy)
    }

    pub(super) fn nurbs(&self, surface: &NurbsSurface) -> Option<NurbsSurface> {
        let mut surface = surface.clone();
        surface
            .try_map_control_points(|_, point| self.point(point).ok_or(()))
            .ok()?;
        Some(surface)
    }

    pub(super) fn profile(&self, source: &B5Profile) -> Option<B5Profile> {
        Some(match source {
            B5Profile::Line {
                point,
                direction,
                parameter_range,
            } => B5Profile::Line {
                point: self.point(*point)?,
                direction: self.vector(*direction)?,
                parameter_range: *parameter_range,
            },
            B5Profile::Conic {
                center,
                directions: [x, y],
                scale,
                parameter_range,
            } => B5Profile::Conic {
                center: self.point(*center)?,
                directions: [self.vector(*x)?, self.vector(*y)?],
                scale: *scale,
                parameter_range: *parameter_range,
            },
        })
    }

    fn rolling_ball(
        &self,
        definition: &ProceduralSurfaceDefinition,
    ) -> Option<ProceduralSurfaceDefinition> {
        let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition else {
            return None;
        };
        let derivative = |derivative: &RollingBallJetDerivative<FiniteReal, FiniteVector3>| {
            Some(RollingBallJetDerivative {
                first_limit: self.vector(derivative.first_limit)?,
                second_limit: self.vector(derivative.second_limit)?,
                center: self.vector(derivative.center)?,
                angle: derivative.angle,
            })
        };
        let stations = jet
            .stations()
            .iter()
            .map(|station| {
                let site = &station.site;
                Some(RollingBallJetStation {
                    knot: station.knot,
                    multiplicity: station.multiplicity,
                    site: RollingBallJetSite {
                        first_limit: self.point(site.first_limit)?,
                        second_limit: self.point(site.second_limit)?,
                        center: self.point(site.center)?,
                        angle: site.angle,
                        first_derivative: derivative(&site.first_derivative)?,
                        second_derivative: derivative(&site.second_derivative)?,
                    },
                })
            })
            .collect::<Option<Vec<_>>>()?;
        RollingBallJetStations::from_parts(jet.degree(), stations)
            .ok()
            .map(ProceduralSurfaceDefinition::RollingBallJet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetrically_perturbed_0x3d_placement_orthonormalizes_symmetrically() {
        let mut payload = vec![0x81, 0x85];
        for value in [0.0_f64, 0.0, 1.0, 1.0] {
            payload.extend(value.to_le_bytes());
        }
        payload.extend([0x05, 0x05, 0x05, 0x05]);
        for value in [
            [1.0, 0.6e-9, 0.0],
            [0.6e-9, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 2.0, 3.0],
        ]
        .into_iter()
        .flatten()
        {
            payload.extend(f64::to_le_bytes(value));
        }
        let copy = SurfaceCopy::read(&B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x3d,
            object_id: 10,
            payload,
        })
        .expect("symmetric 0.6e-9 perturbation must be admitted and polar-orthonormalized");
        let x = copy.unit(&UnitVector3::X_AXIS).expect("rotated x");
        let y = copy.unit(&UnitVector3::Y_AXIS).expect("rotated y");
        assert!(x.as_raw().y.abs() <= 1.0e-15, "got {:?}", x.as_raw());
        assert!(y.as_raw().x.abs() <= 1.0e-15, "got {:?}", y.as_raw());
    }
}
