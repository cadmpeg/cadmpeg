// SPDX-License-Identifier: Apache-2.0
//! Conic-arc classification and bounded neutral projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::curve_conversion::arc_range;
use super::free_edge::{FreeEdge, FreeSpan};
use super::geometry::{points_coincide, WireProjectionInput, WireProjectionOutcome};
use super::ownership::ArcOwners;
use super::push_geometry_loss;
use cadmpeg_ir::unknown::part::Cause;

use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
use std::cell::LazyCell;
use std::collections::BTreeSet;

const EPS_CONIC_DEGENERATE: f64 = 1.0e-10;
const EPS_CONIC_EXACT_GEOMETRY: f64 = 1.0e-12;

const CONIC_STANDARD_POSITION_RELATIVE_EPSILON: f64 = EPS_CONIC_EXACT_GEOMETRY;

pub(super) fn project(
    input: &mut WireProjectionInput<'_, '_>,
) -> Result<WireProjectionOutcome, CodecError> {
    let WireProjectionInput {
        ir,
        directory,
        entries,
        records,
        global,
        ctx,
        sequences,
    } = input;
    let (directory, global, ctx) = (*directory, *global, *ctx);
    let (ir, sequences) = (&mut **ir, &mut **sequences);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let mut wire_edges = Vec::new();
    let owners = LazyCell::new(|| ArcOwners::new(directory, records));

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 104 && (0..=3).contains(&entry.form))
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
            continue;
        };
        let values = std::array::from_fn(|index| {
            index
                .checked_add(1)
                .and_then(|field| record.number(field))
                .and_then(FiniteReal::new)
        });
        #[rustfmt::skip]
        let [
            Some(coeff_a), Some(coeff_b), Some(coeff_c), Some(coeff_d), Some(coeff_e),
            Some(coeff_f), Some(plane_z), Some(start_x), Some(start_y), Some(end_x), Some(end_y),
        ] = values
        else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("conic coefficients or endpoints are invalid"),
            );
            continue;
        };
        let [coeff_a, coeff_b, coeff_c, coeff_d, coeff_e, coeff_f, plane_z, start_x, start_y, end_x, end_y] =
            [
                coeff_a, coeff_b, coeff_c, coeff_d, coeff_e, coeff_f, plane_z, start_x, start_y,
                end_x, end_y,
            ]
            .map(FiniteReal::get);
        let coefficient_scale = coeff_a
            .abs()
            .max(coeff_b.abs())
            .max(coeff_c.abs())
            .max(coeff_d.abs())
            .max(coeff_e.abs())
            .max(coeff_f.abs());
        let zero = |value: f64| {
            value.abs() <= coefficient_scale * CONIC_STANDARD_POSITION_RELATIVE_EPSILON
        };
        if !zero(coeff_b) || (!zero(coeff_d) && !zero(coeff_e)) {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic axes or center are not in the required standard position"),
            );
            continue;
        }
        let Some(transform) =
            super::require_geometry_transform(entry, entries, records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let Some((basis_x, scale_x)) = transform
            .apply_vector(Vector3::new(1.0, 0.0, 0.0))
            .and_then(|v| {
                let raw = v.get();
                let n = raw.norm();
                n.is_finite().then_some(())?;
                Some((UnitVector3::normalized_nonzero(v)?, n))
            })
        else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic placement collapses the x axis"),
            );
            continue;
        };
        let Some((basis_y, scale_y)) = transform
            .apply_vector(Vector3::new(0.0, 1.0, 0.0))
            .and_then(|v| {
                let raw = v.get();
                let n = raw.norm();
                n.is_finite().then_some(())?;
                Some((UnitVector3::normalized_nonzero(v)?, n))
            })
        else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic placement collapses the y axis"),
            );
            continue;
        };
        if basis_x.as_raw().dot(*basis_y.as_raw()).abs() > EPS_CONIC_DEGENERATE {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic placement produces non-orthogonal principal axes"),
            );
            continue;
        }
        let Some((mut axis, mut axis_raw)) = ({
            let v = basis_x.as_raw().cross(*basis_y.as_raw());
            let n = v.norm();
            (n.is_finite() && n > 0.0)
                .then(|| (UnitVector3::normalized_by_reciprocal(v), v.scale(1.0 / n)))
        }) else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic placement collapses its plane"),
            );
            continue;
        };
        let Some(plane_origin) = transform.apply_point(Point3::new(0.0, 0.0, plane_z * factor))
        else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let Some(start_position) = transform.apply_point(Point3::new(
            start_x * factor,
            start_y * factor,
            plane_z * factor,
        )) else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let Some(end_position) = transform.apply_point(Point3::new(
            end_x * factor,
            end_y * factor,
            plane_z * factor,
        )) else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let start = start_position.get();
        let end = end_position.get();

        let geometry_and_range = if zero(coeff_e)
            && coeff_a != 0.0
            && coeff_c != 0.0
            && coeff_a.is_sign_positive() == coeff_c.is_sign_positive()
        {
            let radius_x = if coeff_f.is_sign_positive() == coeff_a.is_sign_positive() {
                0.0
            } else {
                coeff_f.abs().sqrt() / coeff_a.abs().sqrt()
            };
            let radius_y = if coeff_f.is_sign_positive() == coeff_c.is_sign_positive() {
                0.0
            } else {
                coeff_f.abs().sqrt() / coeff_c.abs().sqrt()
            };
            if radius_x <= 0.0 || radius_y <= 0.0 {
                None
            } else {
                let Some((payload, _)) = super::admit_value(
                    axis.ok_or("EllipseCurve.axis/major_direction must form an orthonormal frame")
                        .and_then(|axis| {
                            cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_semiaxes(
                                plane_origin.get(),
                                *axis.as_raw(),
                                *basis_x.as_raw(),
                                [radius_x * factor * scale_x, radius_y * factor * scale_y],
                            )
                        }),
                    entry,
                    super::LossDomain::Geometry,
                    &mut losses,
                ) else {
                    continue;
                };
                let major_direction = *payload.frame().reference();
                let minor_direction = payload.frame().binormal();
                let [major_radius, minor_radius] =
                    [payload.major_radius().get(), payload.minor_radius().get()];
                let parameter = |point: Point3| {
                    let delta = point.vector_from(plane_origin.get());
                    (delta.dot(*minor_direction.as_raw()) / minor_radius)
                        .atan2(delta.dot(*major_direction.as_raw()) / major_radius)
                };
                let [first, last] = [start, end].map(parameter);
                let complete = points_coincide(start, end, global.minimum_resolution_mm())
                    && owners.closes(
                        entry.sequence,
                        f64::rem_euclid(last - first, std::f64::consts::TAU),
                    );
                arc_range([first, if complete { first } else { last }]).map(|range| {
                    (
                        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(payload)),
                        range,
                    )
                })
            }
        } else if zero(coeff_e)
            && coeff_a != 0.0
            && coeff_c != 0.0
            && coeff_a.is_sign_positive() != coeff_c.is_sign_positive()
        {
            let (major, minor, major_radius, minor_radius) =
                if coeff_f.is_sign_positive() == coeff_a.is_sign_positive() {
                    (
                        basis_y,
                        basis_x.reversed(),
                        coeff_f.abs().sqrt() / coeff_c.abs().sqrt(),
                        coeff_f.abs().sqrt() / coeff_a.abs().sqrt(),
                    )
                } else {
                    (
                        basis_x,
                        basis_y,
                        coeff_f.abs().sqrt() / coeff_a.abs().sqrt(),
                        coeff_f.abs().sqrt() / coeff_c.abs().sqrt(),
                    )
                };
            if major_radius <= 0.0 || minor_radius <= 0.0 {
                None
            } else {
                let major_scale = if major.as_raw().dot(*basis_x.as_raw()).abs() > 0.5 {
                    scale_x
                } else {
                    scale_y
                };
                let minor_scale = if minor.as_raw().dot(*basis_x.as_raw()).abs() > 0.5 {
                    scale_x
                } else {
                    scale_y
                };
                let major_radius = major_radius * factor * major_scale;
                let minor_radius = minor_radius * factor * minor_scale;
                let branch = if start.vector_from(plane_origin.get()).dot(*major.as_raw()) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                let major_direction = if branch < 0.0 {
                    major.reversed()
                } else {
                    major
                };
                let parameter = |point: Point3, axis: Vector3| {
                    let minor_direction = axis.cross(*major_direction.as_raw());
                    (point.vector_from(plane_origin.get()).dot(minor_direction) / minor_radius)
                        .asinh()
                };
                let mut start_parameter = parameter(start, axis_raw);
                let mut end_parameter = parameter(end, axis_raw);
                if end_parameter < start_parameter {
                    axis = axis.map(UnitVector3::reversed);
                    axis_raw = axis_raw.scale(-1.0);
                    start_parameter = parameter(start, axis_raw);
                    end_parameter = parameter(end, axis_raw);
                }
                let Some(payload) = super::admit_value(
                    axis.and_then(|axis| OrthonormalFrame3::from_units(axis, major_direction))
                        .ok_or("HyperbolaCurve.axis/major_direction must form an orthonormal frame")
                        .and_then(|frame| {
                            let major_radius = PositiveLength::new(major_radius)
                                .ok_or("HyperbolaCurve.major_radius must be positive and finite")?;
                            let minor_radius = PositiveLength::new(minor_radius)
                                .ok_or("HyperbolaCurve.minor_radius must be positive and finite")?;
                            Ok(cadmpeg_ir::geometry::analytic::HyperbolaCurve::new(
                                plane_origin,
                                frame,
                                major_radius,
                                minor_radius,
                            ))
                        }),
                    entry,
                    super::LossDomain::Geometry,
                    &mut losses,
                ) else {
                    continue;
                };
                (end_parameter > start_parameter).then_some((
                    CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(payload)),
                    [start_parameter, end_parameter],
                ))
            }
        } else if (zero(coeff_c) && zero(coeff_f) && !zero(coeff_a) && !zero(coeff_e))
            || (zero(coeff_a) && zero(coeff_f) && !zero(coeff_c) && !zero(coeff_d))
        {
            let (basis_axis, quad_coeff, linear_coeff, quad_scale, linear_scale) =
                if zero(coeff_c) && !zero(coeff_a) && !zero(coeff_e) {
                    (basis_y, coeff_a, coeff_e, scale_x, scale_y)
                } else {
                    (basis_x, coeff_c, coeff_d, scale_y, scale_x)
                };
            let opening = if -quad_coeff / linear_coeff >= 0.0 {
                1.0
            } else {
                -1.0
            };
            let major_direction = if opening < 0.0 {
                basis_axis.reversed()
            } else {
                basis_axis
            };
            let Some(focal) = cadmpeg_ir::scalar::product_quotient(
                [linear_coeff, factor, quad_scale, quad_scale],
                [4.0, quad_coeff, linear_scale],
            )
            .map(cadmpeg_ir::scalar::FiniteReal::abs) else {
                push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("parabola focal distance is not representable"),
                );
                continue;
            };
            let focal_distance = focal.get();
            let parameter = |point: Point3, axis: Vector3| {
                cadmpeg_ir::scalar::multiply_divide(
                    cadmpeg_ir::scalar::FiniteReal::new(
                        point
                            .vector_from(plane_origin.get())
                            .dot(axis.cross(*major_direction.as_raw())),
                    )?,
                    cadmpeg_ir::scalar::FiniteReal::HALF,
                    focal,
                )
                .map(cadmpeg_ir::scalar::FiniteReal::get)
            };
            let (Some(mut start_parameter), Some(mut end_parameter)) =
                (parameter(start, axis_raw), parameter(end, axis_raw))
            else {
                push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("parabola endpoint parameter is not representable"),
                );
                continue;
            };
            if end_parameter < start_parameter {
                axis = axis.map(UnitVector3::reversed);
                start_parameter = -start_parameter;
                end_parameter = -end_parameter;
            }
            let Some(payload) = super::admit_value(
                axis.and_then(|axis| OrthonormalFrame3::from_units(axis, major_direction))
                    .ok_or("ParabolaCurve.axis/major_direction must form an orthonormal frame")
                    .and_then(|frame| {
                        let focal_distance = PositiveLength::new(focal_distance)
                            .ok_or("ParabolaCurve.focal_distance must be positive and finite")?;
                        Ok(cadmpeg_ir::geometry::analytic::ParabolaCurve::new(
                            plane_origin,
                            frame,
                            focal_distance,
                        ))
                    }),
                entry,
                super::LossDomain::Geometry,
                &mut losses,
            ) else {
                continue;
            };
            (focal_distance > 0.0 && end_parameter > start_parameter).then_some((
                CurveGeometry::Solved(SolvedCurveGeometry::Parabola(payload)),
                [start_parameter, end_parameter],
            ))
        } else {
            None
        };

        let Some((geometry, parameter_range)) = geometry_and_range else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!(
                    "standard-position coefficients do not define a nondegenerate conic arc"
                ),
            );
            continue;
        };
        let Some(evaluated_start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter_range[0]),
        )?)?
        else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic start point cannot be evaluated"),
            );
            continue;
        };
        let Some(evaluated_end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter_range[1]),
        )?)?
        else {
            push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("conic terminate point cannot be evaluated"),
            );
            continue;
        };
        let resolution = global.minimum_resolution_mm();
        if !points_coincide(start, evaluated_start.get(), resolution) {
            push_geometry_loss(&mut losses, entry, Cause::Undecoded, format_args!("conic start point disagrees with the evaluated carrier beyond the minimum resolution"));
            continue;
        }
        if !points_coincide(end, evaluated_end.get(), resolution) {
            push_geometry_loss(&mut losses, entry, Cause::Undecoded, format_args!("conic terminate point disagrees with the evaluated carrier beyond the minimum resolution"));
            continue;
        }
        let tolerance = if resolution > 0.0 {
            let Some(value) = cadmpeg_ir::scalar::PositiveLength::new(resolution) else {
                push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("conic tolerance must be finite"),
                );
                continue;
            };
            Some(value)
        } else {
            None
        };
        let closed = matches!(
            &geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
        ) && super::curve_conversion::angularly_equal(
            parameter_range[1] - parameter_range[0],
            std::f64::consts::TAU,
        );
        let staged = match FreeEdge::stage(
            ctx,
            "iges_geometry_conics",
            entry,
            geometry,
            FreeSpan {
                start: start_position,
                end: (!closed).then_some(end_position),
                parameter_range: Some(parameter_range),
                tolerance,
            },
        ) {
            Ok(staged) => staged,
            Err(error) => {
                let message = super::non_resource_error(error)?;
                push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("{message}"),
                );
                continue;
            }
        };

        wire_edges.push(staged.push(ir, sequences));
        decoded.insert(entry.sequence);
    }

    Ok(WireProjectionOutcome {
        decoded,
        losses,
        wire_edges,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests;
