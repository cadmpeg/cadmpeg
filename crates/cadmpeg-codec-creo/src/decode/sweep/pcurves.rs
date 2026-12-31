// SPDX-License-Identifier: Apache-2.0
//! Extrusion and revolution pcurves.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::native::annotate;
use super::super::sketch::intersect::section_point_in_model;
use super::nurbs::{oriented_sketch_nurbs_curve, placed_section_nurbs};
use super::profiles::{circular_pcurve, line_pcurve, profile_arc};
use super::surfaces::{revolved_nurbs_surface, revolved_section_surface};
use crate::decode::analytic::edges::nurbs_intrinsic_parameter_range;
use crate::decode::operation::RevolutionAxis;
use crate::decode::section::SectionGeometry;
use crate::vecmath::dot;
use crate::vecmath::normalize;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::analytic_surface_parameters_solved;
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::pcurve::PcurveMetadata;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::{
    pcurve::{Pcurve, PcurveGeometry},
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{PcurveId, SurfaceId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

const EPS_SENSE_ALIGN: f64 = 1.0e-8;
const EPS_RADIUS_NONZERO: f64 = 1.0e-12;
const EPS_RESIDUAL_AGREEMENT: f64 = 1.0e-9;
const EPS_SURFACE_DIFFERENCE_STEP: f64 = 1.0e-6;

fn nurbs_sense_sample(lower: f64, upper: f64) -> (f64, f64) {
    let span = upper - lower;
    if span.is_finite() {
        (lower + span * 0.5, span.abs() * EPS_SURFACE_DIFFERENCE_STEP)
    } else {
        (
            lower.midpoint(upper),
            (upper * EPS_SURFACE_DIFFERENCE_STEP - lower * EPS_SURFACE_DIFFERENCE_STEP).abs(),
        )
    }
}

/// A pcurve of a body that a feature sweeps, with the offset of the feature.
pub(super) struct SweptPcurve {
    pub(super) id: PcurveId,
    pub(super) source_offset: usize,
    pub(super) geometry: PcurveGeometry,
}

pub(super) fn add_extrusion_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    surface_id: &SurfaceId,
    SweptPcurve {
        id,
        source_offset,
        geometry,
    }: SweptPcurve,
) -> Result<PcurveId, cadmpeg_core::CodecError> {
    let parameter_range = match &geometry {
        PcurveGeometry::Nurbs { nurbs } => usize::try_from(nurbs.degree())
            .ok()
            .and_then(|degree| {
                Some([
                    *nurbs.knots().get(degree)?,
                    *nurbs.knots().get(nurbs.pole_rows().count())?,
                ])
            })
            .filter(|range| range[0] < range[1])
            .unwrap_or([0.0, 1.0]),
        _ => [0.0, 1.0],
    };
    annotate(
        annotations,
        &id,
        "FeatDefs",
        cadmpeg_core::decode::u64_from_index(source_offset),
        "extrusion_trim_pcurve",
        Exactness::Derived,
    )?;
    ctx.charge_entities(1, "admit Creo model pcurves")?;
    let pcurve = Pcurve {
        id: id.clone(),
        geometry,
        metadata: PcurveMetadata::general(
            None,
            Some(
                cadmpeg_ir::scalar::FiniteVector::new(parameter_range)
                    .ok_or(PcurveMetadata::NON_FINITE_PARAMETER_RANGE)
                    .map_err(cadmpeg_core::CodecError::malformed)?,
            ),
            None,
        ),
    };
    if !source_carriers.admit_pcurve(ctx, ir, pcurve, surface_id)? {
        return Err(cadmpeg_core::CodecError::malformed(
            "a trim of a swept body has a coordinate with no finite value in millimetres",
        ));
    }
    Ok(id)
}

fn revolution_boundary_pcurve(
    surface: &SurfaceGeometry,
    point: [f64; 3],
    axis: &RevolutionAxis,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let Some(axis_direction) = normalize([axis.direction.x, axis.direction.y, axis.direction.z])
    else {
        return Ok(None);
    };
    let turn_about = |carrier_axis: Vector3| {
        if carrier_axis
            .dot(Vector3::from(axis_direction))
            .is_sign_negative()
        {
            -std::f64::consts::TAU
        } else {
            std::f64::consts::TAU
        }
    };
    let point = Point3::from(point);
    Ok(match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let (center, _) = plane_surface.project(axis.origin.get());
            let (at, _) = plane_surface.project(point);
            let radial = [at.u - center.u, at.v - center.v];
            let radius = radial[0].portable_hypot(radial[1]);
            let scale = [center.u, center.v, at.u, at.v]
                .into_iter()
                .map(f64::abs)
                .fold(1.0, f64::max);
            if !matches!(
                radius.partial_cmp(&(EPS_RADIUS_NONZERO * scale)),
                Some(std::cmp::Ordering::Greater)
            ) {
                return Ok(None);
            }
            let start = radial[1].portable_atan2(radial[0]);
            let direction = turn_about(*plane_surface.frame().axis().as_raw());
            let center = [center.u, center.v];
            return Ok(circular_pcurve(
                center,
                radius,
                start,
                start + direction,
                record,
                refusal,
            ));
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface))
            if !is_on_torus(torus_surface, point) =>
        {
            None
        }
        SurfaceGeometry::Solved(solved) => {
            let (Some(form), Some(at)) = (
                RevolvedForm::of(solved),
                analytic_surface_parameters_solved(solved, point),
            ) else {
                return Ok(None);
            };
            line_pcurve([at.u, at.v], [at.u + turn_about(form.z), at.v])
        }
        SurfaceGeometry::Procedural { .. } => None,
    })
}

fn is_on_torus(torus: &TorusSurface, point: Point3) -> bool {
    let from_center = point.vector_from(torus.center().get());
    let axis = *torus.frame().axis().as_raw();
    let axial = from_center.dot(axis);
    let axial_component = axis.scale(axial);
    let radial = Vector3::new(
        from_center.x - axial_component.x,
        from_center.y - axial_component.y,
        from_center.z - axial_component.z,
    )
    .norm();
    let major = torus.major_radius().get();
    let minor = torus.minor_radius().get();
    let residual = |signed: f64| {
        ((signed - major).mul_add(signed - major, axial * axial) - minor * minor).abs()
    };
    let scale = minor.abs().max(radial).max(1.0);
    residual(radial).min(residual(-radial)) <= EPS_RESIDUAL_AGREEMENT * scale * scale
}

pub(in super::super) fn revolved_brep_surface(
    transform: &crate::placement::FeatureSectionTransform,
    geometry: &SectionGeometry,
    reversed: bool,
    axis: &RevolutionAxis,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<SurfaceGeometry> {
    if matches!(geometry, SectionGeometry::Nurbs { .. }) {
        let directrix = oriented_sketch_nurbs_curve(geometry, reversed)?;
        let placed_directrix = placed_section_nurbs(transform, &directrix)?;
        let surface = revolved_nurbs_surface(&placed_directrix, axis, record, refusal)?;
        return Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            surface,
        )));
    }
    revolved_section_surface(transform, geometry, axis)
}

#[derive(Clone, Copy)]
pub(in super::super) enum RevolutionBoundary {
    Start,
    End,
}

impl RevolutionBoundary {
    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    pub(super) const fn opposite(self) -> Self {
        match self {
            Self::Start => Self::End,
            Self::End => Self::Start,
        }
    }
}

pub(in super::super) fn revolution_profile_boundary_pcurve(
    transform: &crate::placement::FeatureSectionTransform,
    segment: &super::profiles::ProfileEntity,
    surface: &SurfaceGeometry,
    axis: &RevolutionAxis,
    boundary_point: ([f64; 2], RevolutionBoundary),
    diagnostics: &mut crate::lane_refusal::LaneRefusalContext<'_, '_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let (section_point, boundary) = boundary_point;

    if matches!(
        segment.geometry(),
        super::profiles::ProfileGeometry::Nurbs { .. }
    ) {
        let Some(sketch) = segment.geometry().to_sketch() else {
            return Ok(None);
        };
        let Some(nurbs) = oriented_sketch_nurbs_curve(&sketch, segment.reversed()) else {
            return Ok(None);
        };
        let Some(range) = nurbs_intrinsic_parameter_range(&nurbs) else {
            return Ok(None);
        };
        let [lower, upper] = cadmpeg_ir::scalar::FiniteReal::raw_array(range);
        let parameter = match boundary {
            RevolutionBoundary::Start => lower,
            RevolutionBoundary::End => upper,
        };
        return Ok(line_pcurve(
            [parameter, 0.0],
            [parameter, std::f64::consts::TAU],
        ));
    }
    revolution_boundary_pcurve(
        surface,
        section_point_in_model(transform, section_point),
        axis,
        diagnostics.record,
        diagnostics.refusals,
    )
}

pub(in super::super) fn revolution_face_sense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    transform: &crate::placement::FeatureSectionTransform,
    segment: &super::profiles::ProfileEntity,
    surface: &SurfaceGeometry,
    axis: &RevolutionAxis,
    profile_area: f64,
    diagnostics: (
        &dyn std::fmt::Display,
        &mut crate::lane_refusal::LaneRefusals,
    ),
) -> Result<Option<Sense>, cadmpeg_core::CodecError> {
    let (record, refusal) = diagnostics;

    macro_rules! require_some {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    let is_nurbs = matches!(
        segment.geometry(),
        super::profiles::ProfileGeometry::Nurbs { .. }
    );
    let (point, tangent, pcurve_parameter, u_epsilon) = if is_nurbs {
        let geometry = require_some!(segment.geometry().to_sketch());
        let nurbs = require_some!(oriented_sketch_nurbs_curve(&geometry, segment.reversed()));
        let [lower, upper] = cadmpeg_ir::scalar::FiniteReal::raw_array(require_some!(
            nurbs_intrinsic_parameter_range(&nurbs)
        ));
        let (parameter, u_epsilon) = nurbs_sense_sample(lower, upper);
        let carrier = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
        let point = require_some!(cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
                ctx, &carrier, parameter
            ))?
        )?);
        let tangent = require_some!(cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_tangent(
                ctx, &carrier, parameter
            ))?
        )?);
        ([point.x, point.y], [tangent.x, tangent.y], 0.5, u_epsilon)
    } else if let Some((center, radius, start, delta)) = profile_arc(segment) {
        let angle = start + 0.5 * delta;
        let point = on_circle(Point2::new(center[0], center[1]), radius, angle);
        (
            [point.u, point.v],
            [
                -delta.signum() * angle.portable_sin(),
                delta.signum() * angle.portable_cos(),
            ],
            0.0,
            EPS_SURFACE_DIFFERENCE_STEP,
        )
    } else {
        (
            [
                0.5 * (segment.start()[0] + segment.end()[0]),
                0.5 * (segment.start()[1] + segment.end()[1]),
            ],
            [
                segment.end()[0] - segment.start()[0],
                segment.end()[1] - segment.start()[1],
            ],
            0.0,
            EPS_SURFACE_DIFFERENCE_STEP,
        )
    };
    let outward = if profile_area.is_sign_positive() {
        [tangent[1], -tangent[0]]
    } else {
        [-tangent[1], tangent[0]]
    };
    let outward = require_some!(normalize(std::array::from_fn(|index| {
        outward[0] * transform.u_axis()[index] + outward[1] * transform.v_axis()[index]
    })));
    let model_point = section_point_in_model(transform, point);
    let pcurve = if is_nurbs {
        let geometry = require_some!(segment.geometry().to_sketch());
        let nurbs = require_some!(oriented_sketch_nurbs_curve(&geometry, segment.reversed()));
        let [lower, upper] = cadmpeg_ir::scalar::FiniteReal::raw_array(require_some!(
            nurbs_intrinsic_parameter_range(&nurbs)
        ));
        let (parameter, _) = nurbs_sense_sample(lower, upper);
        require_some!(line_pcurve(
            [parameter, 0.0],
            [parameter, std::f64::consts::TAU]
        ))
    } else {
        require_some!(revolution_boundary_pcurve(
            surface,
            model_point,
            axis,
            record,
            refusal
        )?)
    };
    let uv = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            ctx,
            &pcurve,
            pcurve_parameter
        ))?
    )?);
    let before_u = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx,
            surface,
            uv.u - u_epsilon,
            uv.v
        ))?
    )?);
    let after_u = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx,
            surface,
            uv.u + u_epsilon,
            uv.v
        ))?
    )?);
    let before_v = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx,
            surface,
            uv.u,
            uv.v - EPS_SURFACE_DIFFERENCE_STEP
        ))?
    )?);
    let after_v = require_some!(cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx,
            surface,
            uv.u,
            uv.v + EPS_SURFACE_DIFFERENCE_STEP
        ))?
    )?);
    let du = [
        after_u.x - before_u.x,
        after_u.y - before_u.y,
        after_u.z - before_u.z,
    ];
    let dv = [
        after_v.x - before_v.x,
        after_v.y - before_v.y,
        after_v.z - before_v.z,
    ];
    let carrier_normal = require_some!(normalize(crate::vecmath::cross(du, dv)));
    let alignment = dot(carrier_normal, outward);
    if !matches!(
        (alignment.abs()).partial_cmp(&(EPS_SENSE_ALIGN)),
        Some(std::cmp::Ordering::Greater)
    ) {
        return Ok(None);
    }
    Ok(Some(if alignment.is_sign_positive() {
        Sense::Forward
    } else {
        Sense::Reversed
    }))
}

#[cfg(test)]
mod tests;
