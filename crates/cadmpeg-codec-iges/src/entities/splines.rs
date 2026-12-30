// SPDX-License-Identifier: Apache-2.0
//! Piecewise parametric spline projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::free_edge::{FreeEdge, FreeSpan};
use super::geometry::{
    points_coincide, source_object, DeclaredInterval, WireProjectionInput, WireProjectionOutcome,
};
use cadmpeg_ir::unknown::part::Cause;

use crate::directory::DirectoryEntry;
use crate::global::RealPrecision;
use crate::loss::IgesLossCode;
use crate::parameter::ParameterRecord;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{
    nurbs::{KnotVector, NurbsCurve, NurbsSurface, NurbsSurfaceAxis},
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use std::collections::BTreeSet;

const EPS_SPLINE_JOINT_ROUNDING: f64 = 1.0e-10;

// resource-cap: MAX_SPLINE_SEGMENTS = 2
const MAX_SPLINE_SEGMENTS: usize = 100_000;
// resource-cap: MAX_SPLINE_SURFACE_POLES = 2
const MAX_SPLINE_SURFACE_POLES: usize = 1_000_000;

fn declared_interval(
    record: &ParameterRecord,
    index: usize,
    value: f64,
    precision: RealPrecision,
) -> DeclaredInterval {
    DeclaredInterval::around(value, record.number_uncertainty(index, value, precision))
}

fn terminal_intervals(
    record: &ParameterRecord,
    coefficient_start: usize,
    coefficients: &[f64],
    width: DeclaredInterval,
    precision: RealPrecision,
) -> Option<[DeclaredInterval; 4]> {
    let coefficient = |offset: usize| -> Option<DeclaredInterval> {
        Some(declared_interval(
            record,
            coefficient_start.checked_add(offset)?,
            *coefficients.get(offset)?,
            precision,
        ))
    };
    let [a, b, c, d] = [
        coefficient(0)?,
        coefficient(1)?,
        coefficient(2)?,
        coefficient(3)?,
    ];
    let width_squared = width.multiply(width);
    let width_cubed = width_squared.multiply(width);
    Some([
        a.add(b.multiply(width))
            .add(c.multiply(width_squared))
            .add(d.multiply(width_cubed)),
        b.add(c.multiply(width).scale(2.0))
            .add(d.multiply(width_squared).scale(3.0)),
        c.add(d.multiply(width).scale(3.0)),
        d,
    ])
}

type IntervalVector = [DeclaredInterval; 3];

fn interval_dot(left: IntervalVector, right: IntervalVector) -> DeclaredInterval {
    left.into_iter()
        .zip(right)
        .fold(DeclaredInterval::around(0.0, 0.0), |sum, (left, right)| {
            sum.add(left.multiply(right))
        })
}

fn interval_unit_tangent(vector: IntervalVector) -> Option<IntervalVector> {
    let speed_squared = interval_dot(vector, vector);
    let inverse_speed = speed_squared.sqrt()?.reciprocal()?;
    Some(vector.map(|component| component.multiply(inverse_speed)))
}

fn interval_curvature(
    derivative: IntervalVector,
    second_derivative: IntervalVector,
) -> Option<IntervalVector> {
    let speed_squared = interval_dot(derivative, derivative);
    let inverse_speed_fourth = speed_squared.multiply(speed_squared).reciprocal()?;
    let derivative_second_dot = interval_dot(derivative, second_derivative);
    Some(std::array::from_fn(|index| {
        second_derivative[index]
            .multiply(speed_squared)
            .subtract(derivative[index].multiply(derivative_second_dot))
            .multiply(inverse_speed_fourth)
    }))
}

fn intervals_overlap(left: IntervalVector, right: IntervalVector) -> bool {
    left.into_iter()
        .zip(right)
        .all(|(left, right)| left.overlaps(right))
}

/// Whether the end of one piece and the start of the next are one point: the
/// Global resolution does not tell them apart, or they differ only by the
/// rounding of the power series that gives the end.
fn pieces_meet(end: Point3, start: Point3, resolution: f64) -> bool {
    let rounding = [end.x, end.y, end.z]
        .into_iter()
        .fold(1.0, |extent: f64, value| extent.max(value.abs()))
        * EPS_SPLINE_JOINT_ROUNDING;
    points_coincide(end, start, resolution) || end.distance(start) <= rounding
}

fn power_to_bezier(coefficients: [f64; 4], width: f64) -> [f64; 4] {
    let [a, b, c, d] = coefficients;
    [
        a,
        a + b * width / 3.0,
        a + 2.0 * b * width / 3.0 + c * width * width / 3.0,
        a + b * width + c * width * width + d * width * width * width,
    ]
}

fn patch_bezier(coefficients: &[f64], u_width: f64, v_width: f64) -> [[f64; 4]; 4] {
    let mut u_converted = [[0.0; 4]; 4];
    for (v_power, row) in coefficients.chunks_exact(4).take(4).enumerate() {
        let converted = power_to_bezier([row[0], row[1], row[2], row[3]], u_width);
        for (u_slot, value) in u_converted.iter_mut().zip(converted) {
            u_slot[v_power] = value;
        }
    }
    let mut result = [[0.0; 4]; 4];
    for (slot, row) in result.iter_mut().zip(u_converted) {
        *slot = power_to_bezier(row, v_width);
    }
    result
}

fn stage_edge(
    ctx: &DecodeContext<'_>,
    entry: &DirectoryEntry,
    nurbs: NurbsCurve,
    parameter_range: [FiniteReal; 2],
    resolution: f64,
) -> Result<Option<FreeEdge>, CodecError> {
    let Some(parameter_range) =
        IncreasingParameterInterval::between(parameter_range[0], parameter_range[1])
    else {
        return Ok(None);
    };
    let [lower, upper] = parameter_range.endpoints();
    let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, lower),
    )?)?
    else {
        return Ok(None);
    };
    let Some(end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, upper),
    )?)?
    else {
        return Ok(None);
    };
    let closed = super::geometry::points_coincide(start.get(), end.get(), resolution);
    FreeEdge::stage(
        ctx,
        "iges_geometry_splines",
        entry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        FreeSpan {
            start,
            end: (!closed).then_some(end),
            parameter_range: Some(parameter_range.endpoints()),
            tolerance: None,
        },
    )
    .map(Some)
}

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

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 112 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
            continue;
        };
        let curve_type = record.integer(1);
        let declared_continuity = record.integer(2).filter(|value| (0..=2).contains(value));
        let declared_dimensions = record.integer(3).filter(|value| matches!(value, 2 | 3));
        let mut claim_inconsistent = curve_type.is_none_or(|value| !(1..=6).contains(&value))
            || declared_continuity.is_none()
            || declared_dimensions.is_none();
        let continuity = declared_continuity.unwrap_or(0);
        let dimensions = declared_dimensions.unwrap_or(3);
        let Some(raw_segment_count) = record.integer(4) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline header segment count is invalid"),
            );
            continue;
        };
        let Some(segment_count) = usize::try_from(raw_segment_count)
            .ok()
            .filter(|count| (1..=MAX_SPLINE_SEGMENTS).contains(count))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                if usize::try_from(raw_segment_count).is_ok_and(|count| count > MAX_SPLINE_SEGMENTS)
                {
                    Cause::Undecoded
                } else {
                    Cause::Unreadable
                },
                format_args!("segment count is outside 1..={MAX_SPLINE_SEGMENTS}"),
            );
            continue;
        };
        let Some(breakpoint_count) = segment_count.checked_add(1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("breakpoint count overflows"),
            );
            continue;
        };
        let Some(breakpoint_end) = 5_usize.checked_add(breakpoint_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("breakpoint range overflows"),
            );
            continue;
        };
        let Some(breakpoints) = (5..breakpoint_end)
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect::<Option<Vec<_>>>()
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("breakpoint array is truncated or non-finite"),
            );
            continue;
        };
        if breakpoints
            .windows(2)
            .any(|pair| pair[0].get() >= pair[1].get())
        {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("breakpoints are not strictly increasing"),
            );
            continue;
        }
        let Some(coefficient_start) = 6_usize.checked_add(segment_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("coefficient start overflows"),
            );
            continue;
        };
        let Some(coefficient_count) = segment_count.checked_mul(12) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("coefficient count overflows"),
            );
            continue;
        };
        let Some(coefficient_end) = coefficient_start.checked_add(coefficient_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("coefficient range overflows"),
            );
            continue;
        };
        let Some(coefficients) = (coefficient_start..coefficient_end)
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect::<Option<Vec<_>>>()
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("coefficient array is truncated or non-finite"),
            );
            continue;
        };
        let Some(transform) =
            super::require_geometry_transform(entry, entries, records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let mut control_points = Vec::new();
        let mut continuous = true;
        let precision = global.real_precision();
        let resolution = global.minimum_resolution_mm();
        let mut previous_terminal_point: Option<FinitePoint3> = None;
        let mut previous_terminal_tangent = None;
        let mut previous_terminal_curvature = None;
        for (segment, admitted_values) in coefficients.chunks_exact(12).enumerate() {
            let values: [f64; 12] = std::array::from_fn(|index| admitted_values[index].get());
            let (Some(next_segment), Some(bp_index)) =
                (segment.checked_add(1), 5_usize.checked_add(segment))
            else {
                continuous = false;
                break;
            };
            let (Some(bp_next_index), Some(bp_low), Some(bp_high)) = (
                bp_index.checked_add(1),
                breakpoints.get(segment),
                breakpoints.get(next_segment),
            ) else {
                continuous = false;
                break;
            };
            let width = bp_high.get() - bp_low.get();
            let width_interval = declared_interval(record, bp_next_index, bp_high.get(), precision)
                .subtract(declared_interval(record, bp_index, bp_low.get(), precision));
            let Some(segment_start) = segment
                .checked_mul(12)
                .and_then(|offset| coefficient_start.checked_add(offset))
            else {
                continuous = false;
                break;
            };
            let (Some(y_start), Some(z_start)) =
                (segment_start.checked_add(4), segment_start.checked_add(8))
            else {
                continuous = false;
                break;
            };
            let (Some(ix), Some(iy), Some(iz)) = (
                terminal_intervals(
                    record,
                    segment_start,
                    &values[0..4],
                    width_interval,
                    precision,
                ),
                terminal_intervals(record, y_start, &values[4..8], width_interval, precision),
                terminal_intervals(record, z_start, &values[8..12], width_interval, precision),
            ) else {
                continuous = false;
                break;
            };
            let intervals = [ix, iy, iz];
            if !values
                .chunks_exact(4)
                .any(|component| component[1] != 0.0 || component[2] != 0.0 || component[3] != 0.0)
            {
                continuous = false;
                break;
            }
            if dimensions == 2
                && (1_usize..4).zip(&values[9..12]).any(|(power, &value)| {
                    z_start.checked_add(power).is_none_or(|index| {
                        !declared_interval(record, index, value, precision).contains(0.0)
                    })
                })
            {
                claim_inconsistent = true;
            }
            let x = power_to_bezier([values[0], values[1], values[2], values[3]], width);
            let y = power_to_bezier([values[4], values[5], values[6], values[7]], width);
            let z = power_to_bezier([values[8], values[9], values[10], values[11]], width);
            let Some(start_point) =
                transform.apply_point(Point3::new(x[0] * factor, y[0] * factor, z[0] * factor))
            else {
                continuous = false;
                break;
            };
            let Some(end_point) =
                transform.apply_point(Point3::new(x[3] * factor, y[3] * factor, z[3] * factor))
            else {
                continuous = false;
                break;
            };
            // GE-03: IGES §2.2.4.3.19 supplies the positional comparison only.
            if previous_terminal_point
                .is_some_and(|previous| !pieces_meet(previous.get(), start_point.get(), resolution))
            {
                continuous = false;
                break;
            }
            let axis_intervals =
                |axis_start: usize, axis_values: [f64; 4]| -> Option<[DeclaredInterval; 4]> {
                    Some([
                        declared_interval(record, axis_start, axis_values[0], precision),
                        declared_interval(
                            record,
                            axis_start.checked_add(1)?,
                            axis_values[1],
                            precision,
                        ),
                        declared_interval(
                            record,
                            axis_start.checked_add(2)?,
                            axis_values[2],
                            precision,
                        ),
                        declared_interval(
                            record,
                            axis_start.checked_add(3)?,
                            axis_values[3],
                            precision,
                        ),
                    ])
                };
            let (Some(sx), Some(sy), Some(sz)) = (
                axis_intervals(segment_start, [values[0], values[1], values[2], values[3]]),
                axis_intervals(y_start, [values[4], values[5], values[6], values[7]]),
                axis_intervals(z_start, [values[8], values[9], values[10], values[11]]),
            ) else {
                continuous = false;
                break;
            };
            let starts = [sx, sy, sz];
            if continuity >= 1 && segment > 0 {
                let start_derivative = starts.map(|component| component[1]);
                let start_tangent = interval_unit_tangent(start_derivative);
                if start_tangent
                    .zip(previous_terminal_tangent)
                    .is_none_or(|(start, previous)| !intervals_overlap(previous, start))
                {
                    claim_inconsistent = true;
                }
                if continuity >= 2 {
                    let start_curvature = interval_curvature(
                        start_derivative,
                        starts.map(|component| component[2].scale(2.0)),
                    );
                    if start_curvature
                        .zip(previous_terminal_curvature)
                        .is_none_or(|(start, previous)| !intervals_overlap(previous, start))
                    {
                        claim_inconsistent = true;
                    }
                }
            }
            if next_segment < segment_count && continuity >= 1 {
                let terminal_derivative = intervals.map(|component| component[1]);
                previous_terminal_tangent = interval_unit_tangent(terminal_derivative);
                if previous_terminal_tangent.is_none() {
                    claim_inconsistent = true;
                }
                if continuity >= 2 {
                    previous_terminal_curvature = interval_curvature(
                        terminal_derivative,
                        intervals.map(|component| component[2].scale(2.0)),
                    );
                    if previous_terminal_curvature.is_none() {
                        claim_inconsistent = true;
                    }
                }
            }
            let Some(bezier) = (0..4)
                .map(|index| {
                    transform.apply_point(Point3::new(
                        x[index] * factor,
                        y[index] * factor,
                        z[index] * factor,
                    ))
                })
                .collect::<Option<Vec<_>>>()
            else {
                continuous = false;
                break;
            };
            if control_points.is_empty() {
                control_points.extend(bezier);
            } else {
                control_points.extend_from_slice(&bezier[1..]);
            }
            previous_terminal_point = Some(end_point);
        }
        if !continuous {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!(
                    "spline segments are positionally discontinuous, degenerate, or non-finite"
                ),
            );
            continue;
        }
        let tail_start = coefficient_end;
        let tail = tail_start.checked_add(12).and_then(|tail_end| {
            (tail_start..tail_end)
                .map(|index| record.number(index).and_then(FiniteReal::new))
                .collect::<Option<Vec<_>>>()
        });
        let Some(last_chunk) = coefficients.chunks_exact(12).next_back() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("coefficient array is empty"),
            );
            continue;
        };
        let last_values: [f64; 12] = std::array::from_fn(|index| last_chunk[index].get());
        let (Some(last_segment), Some(last_bp_end)) = (
            segment_count.checked_sub(1),
            5_usize.checked_add(segment_count),
        ) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("last spline segment index overflows"),
            );
            continue;
        };
        let (Some(last_segment_start), Some(last_bp_start)) = (
            last_segment
                .checked_mul(12)
                .and_then(|offset| coefficient_start.checked_add(offset)),
            5_usize.checked_add(last_segment),
        ) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("last spline segment offset overflows"),
            );
            continue;
        };
        let (Some(last_y_start), Some(last_z_start)) = (
            last_segment_start.checked_add(4),
            last_segment_start.checked_add(8),
        ) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("last spline segment offset overflows"),
            );
            continue;
        };
        let last_width = declared_interval(
            record,
            last_bp_end,
            breakpoints[segment_count].get(),
            precision,
        )
        .subtract(declared_interval(
            record,
            last_bp_start,
            breakpoints[last_segment].get(),
            precision,
        ));
        let (Some(tx), Some(ty), Some(tz)) = (
            terminal_intervals(
                record,
                last_segment_start,
                &last_values[0..4],
                last_width,
                precision,
            ),
            terminal_intervals(
                record,
                last_y_start,
                &last_values[4..8],
                last_width,
                precision,
            ),
            terminal_intervals(
                record,
                last_z_start,
                &last_values[8..12],
                last_width,
                precision,
            ),
        ) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("last spline segment interval index overflows"),
            );
            continue;
        };
        let expected_tail = [tx, ty, tz];
        let tail_defect = match tail {
            None => Some("terminal derivative block is missing or unreadable"),
            Some(tail)
                if expected_tail.iter().flatten().zip(&tail).enumerate().any(
                    |(offset, (expected, actual))| {
                        tail_start.checked_add(offset).is_none_or(|index| {
                            !declared_interval(record, index, actual.get(), precision)
                                .overlaps(*expected)
                        })
                    },
                ) =>
            {
                Some("terminal derivative block disagrees with the last polynomial")
            }
            Some(_) => None,
        };
        let mut knots = Vec::new();
        knots.extend([breakpoints[0].get(); 4]);
        for breakpoint in &breakpoints[1..segment_count] {
            knots.extend([breakpoint.get(); 3]);
        }
        knots.extend([breakpoints[segment_count].get(); 4]);
        let construction = KnotVector::new(knots).and_then(|knots| {
            NurbsCurve::from_checked_lanes(3, knots, control_points, None, false)
        });
        let nurbs = match construction {
            Ok(nurbs) => nurbs,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("converted spline cardinalities are inconsistent: {error}"),
                );
                continue;
            }
        };
        let Some(staged) = stage_edge(
            ctx,
            entry,
            nurbs,
            [breakpoints[0], breakpoints[segment_count]],
            global.minimum_resolution_mm(),
        )?
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("converted spline endpoints cannot be evaluated"),
            );
            continue;
        };

        wire_edges.push(staged.push(ir, sequences));
        for reason in [
            claim_inconsistent.then_some(
                "spline type, continuity, or dimensionality claim is unusable or inconsistent",
            ),
            tail_defect,
        ]
        .into_iter()
        .flatten()
        {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::SplineClaimRecovered,
                format_args!("{reason}; retained the coefficient-defined curve"),
            );
        }
        super::push_attributed_loss(&mut losses, entry, IgesLossCode::SplineHeaderNotTransferred,
            format_args!("Type 112 curve type, continuity, and dimensionality are retained only in native parameters"));
        decoded.insert(entry.sequence);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 114 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
            continue;
        };
        let (Some(curve_type), Some(patch_type)) = (record.integer(1), record.integer(2)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface type fields are not integers"),
            );
            continue;
        };
        if !(1..=6).contains(&curve_type) || !matches!(patch_type, 0 | 1) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface type enum is out of range"),
            );
            continue;
        }
        let dimensions = [record.integer(3), record.integer(4)];
        let [Some(raw_u_segments), Some(raw_v_segments)] = dimensions else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface dimensions are invalid"),
            );
            continue;
        };
        let [Some(u_segments), Some(v_segments)] = [raw_u_segments, raw_v_segments]
            .map(|value| usize::try_from(value).ok().filter(|count| *count > 0))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface dimensions are invalid"),
            );
            continue;
        };
        let (Some(u_count), Some(v_count)) = (
            u_segments
                .checked_mul(3)
                .and_then(|value| value.checked_add(1)),
            v_segments
                .checked_mul(3)
                .and_then(|value| value.checked_add(1)),
        ) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface pole dimensions overflow"),
            );
            continue;
        };
        let Some(pole_count) = u_count
            .checked_mul(v_count)
            .filter(|count| *count <= MAX_SPLINE_SURFACE_POLES)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("spline-surface pole count exceeds {MAX_SPLINE_SURFACE_POLES}"),
            );
            continue;
        };
        let Some(u_breakpoint_count) = u_segments.checked_add(1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("u-breakpoint count overflows"),
            );
            continue;
        };
        let Some(v_breakpoint_count) = v_segments.checked_add(1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("v-breakpoint count overflows"),
            );
            continue;
        };
        let Some(u_breakpoint_end) = 5_usize.checked_add(u_breakpoint_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("u-breakpoint range overflows"),
            );
            continue;
        };
        let Some(u_breakpoints) = (5..u_breakpoint_end)
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect::<Option<Vec<_>>>()
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("u-breakpoints are truncated or non-finite"),
            );
            continue;
        };
        let v_breakpoint_start = u_breakpoint_end;
        let Some(v_breakpoint_end) = v_breakpoint_start.checked_add(v_breakpoint_count) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("v-breakpoint range overflows"),
            );
            continue;
        };
        let Some(v_breakpoints) = (v_breakpoint_start..v_breakpoint_end)
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect::<Option<Vec<_>>>()
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("v-breakpoints are truncated or non-finite"),
            );
            continue;
        };
        if u_breakpoints
            .windows(2)
            .any(|pair| pair[0].get() >= pair[1].get())
            || v_breakpoints
                .windows(2)
                .any(|pair| pair[0].get() >= pair[1].get())
        {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface breakpoints are not increasing"),
            );
            continue;
        }
        let Some(transform) =
            super::require_geometry_transform(entry, entries, records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let coefficient_start = v_breakpoint_end;
        let Some(block_columns) = v_segments.checked_add(1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface block stride overflows"),
            );
            continue;
        };
        let Some(total_block_count) = u_segments
            .checked_add(1)
            .and_then(|rows| rows.checked_mul(block_columns))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface placeholder grid overflows"),
            );
            continue;
        };
        let Some(required_parameter_count) = total_block_count
            .checked_mul(48)
            .and_then(|count| coefficient_start.checked_add(count))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface parameter count overflows"),
            );
            continue;
        };
        let placeholders_truncated = record.parameter_end() < required_parameter_count;
        let mut grid = ctx.alloc_filled(pole_count, None, "iges spline surface control grid")?;
        let mut valid = true;
        'patches: for u_patch in 0..u_segments {
            for v_patch in 0..v_segments {
                let Some(block_index) = u_patch
                    .checked_mul(block_columns)
                    .and_then(|value| value.checked_add(v_patch))
                else {
                    valid = false;
                    break 'patches;
                };
                let Some(block_start) = block_index
                    .checked_mul(48)
                    .and_then(|value| coefficient_start.checked_add(value))
                else {
                    valid = false;
                    break 'patches;
                };
                let mut values = [0.0; 48];
                for (offset, value) in values.iter_mut().enumerate() {
                    let Some(field_index) = block_start.checked_add(offset) else {
                        valid = false;
                        break 'patches;
                    };
                    let Some(coefficient) = record.number(field_index).and_then(FiniteReal::new)
                    else {
                        valid = false;
                        break 'patches;
                    };
                    *value = coefficient.get();
                }
                let (Some(u_next), Some(v_next)) = (u_patch.checked_add(1), v_patch.checked_add(1))
                else {
                    valid = false;
                    break 'patches;
                };
                let (Some(u_low), Some(u_high), Some(v_low), Some(v_high)) = (
                    u_breakpoints.get(u_patch),
                    u_breakpoints.get(u_next),
                    v_breakpoints.get(v_patch),
                    v_breakpoints.get(v_next),
                ) else {
                    valid = false;
                    break 'patches;
                };
                let u_width = u_high.get() - u_low.get();
                let v_width = v_high.get() - v_low.get();
                let coordinates = [
                    patch_bezier(&values[0..16], u_width, v_width),
                    patch_bezier(&values[16..32], u_width, v_width),
                    patch_bezier(&values[32..48], u_width, v_width),
                ];
                for (u_local, x_row) in coordinates[0].iter().enumerate() {
                    for (v_local, x) in x_row.iter().enumerate() {
                        let Some(point) = transform.apply_point(Point3::new(
                            *x * factor,
                            coordinates[1][u_local][v_local] * factor,
                            coordinates[2][u_local][v_local] * factor,
                        )) else {
                            valid = false;
                            break 'patches;
                        };
                        let (Some(u_index), Some(v_index)) = (
                            u_patch.checked_mul(3).and_then(|v| v.checked_add(u_local)),
                            v_patch.checked_mul(3).and_then(|v| v.checked_add(v_local)),
                        ) else {
                            valid = false;
                            break 'patches;
                        };
                        let Some(index) = u_index
                            .checked_mul(v_count)
                            .and_then(|v| v.checked_add(v_index))
                        else {
                            valid = false;
                            break 'patches;
                        };
                        let Some(slot) = grid.get_mut(index) else {
                            valid = false;
                            break 'patches;
                        };
                        if slot.is_some_and(|existing: FinitePoint3| {
                            !pieces_meet(
                                existing.get(),
                                point.get(),
                                global.minimum_resolution_mm(),
                            )
                        }) {
                            valid = false;
                            break 'patches;
                        }
                        *slot = Some(point);
                    }
                }
            }
        }
        if !valid {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("spline-surface patch indexing or continuity is invalid"),
            );
            continue;
        }
        let mut u_knots = Vec::new();
        u_knots.extend([u_breakpoints[0].get(); 4]);
        for breakpoint in &u_breakpoints[1..u_segments] {
            u_knots.extend([breakpoint.get(); 3]);
        }
        u_knots.extend([u_breakpoints[u_segments].get(); 4]);
        let mut v_knots = Vec::new();
        v_knots.extend([v_breakpoints[0].get(); 4]);
        for breakpoint in &v_breakpoints[1..v_segments] {
            v_knots.extend([breakpoint.get(); 3]);
        }
        v_knots.extend([v_breakpoints[v_segments].get(); 4]);
        let (Ok(_u_count), Ok(_v_count)) = (u32::try_from(u_count), u32::try_from(v_count)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("spline-surface pole dimensions exceed u32"),
            );
            continue;
        };
        let mut rows = Vec::new();
        'rows: for points in grid.chunks(v_count) {
            let mut row = Vec::new();
            for point in points {
                let Some(point) = point else {
                    valid = false;
                    break 'rows;
                };
                row.push(*point);
            }
            rows.push(row);
        }
        if !valid {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("spline-surface patch grid is incomplete"),
            );
            continue;
        }
        let construction = KnotVector::new(u_knots).and_then(|u_knots| {
            KnotVector::new(v_knots).and_then(|v_knots| {
                NurbsSurface::from_checked_lanes(
                    NurbsSurfaceAxis::new(3, u_knots, false),
                    NurbsSurfaceAxis::new(3, v_knots, false),
                    cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(rows, None),
                    false,
                )
            })
        });
        let nurbs = match construction {
            Ok(nurbs) => nurbs,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!(
                        "converted spline-surface cardinalities are inconsistent: {error}"
                    ),
                );
                continue;
            }
        };
        sequences.record_surface(
            &crate::ids::surface(&crate::ids::Stem::directory(entry.sequence)),
            entry.sequence,
        );

        ctx.charge_entities(1, "iges_geometry_splines")?;
        ir.geometry.surfaces.push(Surface {
            source_object: Some(source_object(entry)?),
            ..Surface::new(
                crate::ids::surface(&crate::ids::Stem::directory(entry.sequence)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
            )
        });
        if placeholders_truncated {
            super::push_attributed_loss(&mut losses, entry, IgesLossCode::SplineClaimRecovered,
                format_args!("unused trailing spline-surface placeholders are missing; retained the coefficient-defined patches"));
        }
        super::push_attributed_loss(
            &mut losses,
            entry,
            IgesLossCode::SplineHeaderNotTransferred,
            format_args!("Type 114 curve and patch types are retained only in native parameters"),
        );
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
