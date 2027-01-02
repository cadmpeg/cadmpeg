// SPDX-License-Identifier: Apache-2.0
//! The exact NURBS of a decoded curve, and the join of the segments of a
//! compound curve into one NURBS.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::decoded_curve::DecodedCurve;
use crate::geometry_error::error;
use crate::geometry_error::GeometryError;
use crate::loss::Diagnostics;
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
use cadmpeg_ir::geometry::nurbs::{nurbs_curve_parameter_domain, NurbsCurve};
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::PositiveLength;
use std::f64::consts::TAU;

pub(crate) fn exact_nurbs(curve: &DecodedCurve, offset: usize) -> Result<NurbsJoin, GeometryError> {
    let (curve, computed) = match curve {
        DecodedCurve::Leaf { geometry, .. } => match geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                (nurbs.clone(), curve.is_computed())
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
                let center = circle_curve.center();
                let axis = circle_curve.frame().axis().as_raw();
                let ref_direction = circle_curve.frame().reference().as_raw();
                let radius = circle_curve.radius();
                let yaxis = axis.cross(*ref_direction);
                let circle = Circle {
                    center,
                    axis: *axis,
                    xaxis: *ref_direction,
                    yaxis,
                    radius,
                };
                (arc_nurbs(&circle, full_turn(offset)?, offset)?, true)
            }
            _ => return Err(error(offset, "curve has no exact NURBS representation")),
        },
        DecodedCurve::Compound {
            children,
            end_parameter,
            ..
        } => {
            let mut segments = Vec::new();
            let mut warnings = Diagnostics::new();
            let mut computed = false;
            for (index, (start, child)) in children.iter().enumerate() {
                let end = index
                    .checked_add(1)
                    .and_then(|next| children.get(next))
                    .map_or(*end_parameter, |(next, _)| *next);
                let target = crate::wire::increasing_interval(
                    cadmpeg_ir::scalar::FiniteVector::from([*start, end]),
                    offset,
                    "polycurve segment domain is invalid",
                )?;
                let mut piece = exact_nurbs(child, offset)?;
                warnings.append(&mut piece.warnings);
                let domain = nurbs_curve_parameter_domain(&piece.curve)
                    .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
                computed |= piece.computed || domain != Some(target.get());
                segments.push(remap_nurbs_domain(
                    piece.curve,
                    target.finite_components(),
                    offset,
                )?);
            }
            let mut joined = join_nurbs_segments(&segments, offset)?;
            joined.computed |= computed;
            joined.warnings.prepend(warnings);
            return Ok(joined);
        }
    };
    Ok(NurbsJoin {
        curve,
        computed,
        warnings: Diagnostics::new(),
    })
}

/// The arc of the spline that [`exact_nurbs`] makes of a circle.
pub(crate) fn full_turn(offset: usize) -> Result<RationalArc, GeometryError> {
    arc_over([0.0, TAU], [0.0, TAU], offset)
}

pub(crate) fn arc_over(
    angle: [f64; 2],
    domain: [f64; 2],
    offset: usize,
) -> Result<RationalArc, GeometryError> {
    RationalArc::circular(angle, domain)
        .ok_or_else(|| error(offset, "arc angle or parameter interval is invalid"))
}

pub(crate) fn remap_nurbs_domain(
    curve: NurbsCurve,
    target: [FiniteReal; 2],
    offset: usize,
) -> Result<NurbsCurve, GeometryError> {
    let degree =
        usize::try_from(curve.degree()).map_err(|_| error(offset, "curve degree is too large"))?;
    let end_index = degree
        .checked_add(1)
        .and_then(|offset_len| curve.knots().len().checked_sub(offset_len))
        .ok_or_else(|| error(offset, "curve knot vector is invalid"))?;
    let source = [
        *curve
            .knots()
            .get(degree)
            .ok_or_else(|| error(offset, "curve knot vector is invalid"))?,
        curve.knots()[end_index],
    ];
    let source = crate::wire::increasing_interval(
        cadmpeg_ir::scalar::FiniteVector::new(source)
            .ok_or_else(|| error(offset, "curve domain is invalid"))?,
        offset,
        "curve domain is invalid",
    )?
    .get();
    let target = crate::wire::increasing_interval(
        cadmpeg_ir::scalar::FiniteVector::from(target),
        offset,
        "curve target domain is invalid",
    )?
    .get();
    let mut remapped = Vec::new();
    for knot in curve.knots().iter().copied() {
        let fraction = cadmpeg_ir::scalar::parameter_fraction(knot, source[0], source[1])
            .map(cadmpeg_ir::scalar::FiniteReal::get)
            .ok_or_else(|| error(offset, "curve knot remap overflowed"))?;
        let value = if fraction == 0.0 {
            target[0]
        } else if fraction == 1.0 {
            target[1]
        } else {
            (1.0 - fraction) * target[0] + fraction * target[1]
        };
        remapped.push(
            value
                .is_finite()
                .then_some(value)
                .ok_or_else(|| error(offset, "curve knot remap overflowed"))?,
        );
    }
    curve
        .with_knots(remapped)
        .map_err(|error| GeometryError::malformed(offset, error.to_string()))
}

pub(crate) fn join_nurbs_segments(
    segments: &[NurbsCurve],
    offset: usize,
) -> Result<NurbsJoin, GeometryError> {
    let Some(degree) = segments.iter().map(|segment| segment.degree()).max() else {
        return Err(error(offset, "polycurve has no segments"));
    };
    if degree == 0 {
        return Err(error(offset, "polycurve segment degree must be positive"));
    }
    if index_from_u32(degree) > MAX_JOIN_DEGREE {
        return Err(error(offset, "polycurve degree exceeds MAX_JOIN_DEGREE"));
    }
    let mut elevated_poles = 0;
    let mut warnings = Diagnostics::new();
    let mut joined: Option<HomogeneousSpline> = None;
    for segment in segments {
        let mut next = elevated_segment(segment, degree, &mut elevated_poles, offset)?;
        let Some(previous) = &mut joined else {
            joined = Some(next);
            continue;
        };
        let gap = meet_halfway(previous, &mut next);
        if gap > 0.0 {
            warnings.push_coded(
                crate::loss::RhinoLossCode::PolycurveJoinGap,
                format_args!("polycurve join moved endpoints by half of gap {gap}"),
            );
        }
        previous
            .append(next)
            .ok_or_else(|| error(offset, "polycurve segment weights leave the finite range"))?;
    }
    let curve = joined
        .ok_or_else(|| error(offset, "polycurve has no segments"))?
        .without_equal_weights()
        .into_curve()
        .map_err(|error| GeometryError::malformed(offset, error.to_string()))?;
    Ok(NurbsJoin {
        curve,
        computed: segments.len() > 1,
        warnings,
    })
}

pub(crate) fn meet_halfway(previous: &mut HomogeneousSpline, next: &mut HomogeneousSpline) -> f64 {
    let (Some(end), Some(start)) = (previous.points().next_back(), next.points().next()) else {
        return 0.0;
    };
    let gap = end.distance(start);
    let size = [end, start]
        .iter()
        .flat_map(|point| [point.x, point.y, point.z])
        .fold(0.0_f64, |size, coordinate| size.max(coordinate.abs()));
    if gap <= JOIN_ROUNDING * size {
        return 0.0;
    }
    let midpoint = Point3::new(
        end.x.midpoint(start.x),
        end.y.midpoint(start.y),
        end.z.midpoint(start.z),
    );
    for pole in [
        previous.poles_mut().last_mut(),
        next.poles_mut().first_mut(),
    ]
    .into_iter()
    .flatten()
    {
        let weight = pole[3];
        *pole = [
            midpoint.x * weight,
            midpoint.y * weight,
            midpoint.z * weight,
            weight,
        ];
    }
    gap
}

pub(crate) const JOIN_ROUNDING: f64 = 8.0 * f64::EPSILON;

pub(crate) fn elevated_segment(
    segment: &NurbsCurve,
    target: u32,
    elevated_poles: &mut usize,
    offset: usize,
) -> Result<HomogeneousSpline, GeometryError> {
    let invalid = || error(offset, "polycurve segment knot vector is invalid");
    if segment.periodic() {
        return Err(invalid());
    }
    let spline = HomogeneousSpline::from(segment);
    let [start, end] = spline.domain();
    let spans = spline
        .knots()
        .chunk_by(|left, right| left == right)
        .filter(|run| start <= run[0] && run[0] < end)
        .count();
    *elevated_poles = spans
        .checked_mul(index_from_u32(target))
        .and_then(|poles| poles.checked_add(*elevated_poles))
        .filter(|poles| *poles <= MAX_JOIN_ELEVATED_POLES)
        .ok_or_else(|| {
            error(
                offset,
                "polycurve degree elevation exceeds MAX_JOIN_ELEVATED_POLES",
            )
        })?;
    spline.elevated(target).ok_or_else(invalid)
}

// resource-cap: MAX_JOIN_ELEVATED_POLES = 4
pub(crate) const MAX_JOIN_ELEVATED_POLES: usize = 1 << 20;

// resource-cap: MAX_JOIN_DEGREE = 2
pub(crate) const MAX_JOIN_DEGREE: usize = 64;

#[derive(Debug)]
pub(crate) struct NurbsJoin {
    pub(crate) curve: NurbsCurve,
    /// Whether the decoder computed the spline. A spline that the file stores
    /// whole is not.
    pub(crate) computed: bool,
    pub(crate) warnings: Diagnostics,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Circle {
    pub(crate) center: FinitePoint3,
    pub(crate) axis: Vector3,
    pub(crate) xaxis: Vector3,
    pub(crate) yaxis: Vector3,
    pub(crate) radius: PositiveLength,
}

pub(crate) fn arc_nurbs(
    circle: &Circle,
    arc: RationalArc,
    offset: usize,
) -> Result<NurbsCurve, GeometryError> {
    let radius = circle.radius.get();
    arc.curve(
        circle.center.get(),
        circle.xaxis.scale(radius),
        circle.yaxis.scale(radius),
    )
    .map_err(|error| GeometryError::malformed(offset, error.to_string()))
}
