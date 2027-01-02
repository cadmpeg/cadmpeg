// SPDX-License-Identifier: Apache-2.0
//! Sketch dimensions between a sketch curve and the curve of a topology proxy
//! (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, Planar, PlanarCurve, SketchRelation};
use cadmpeg_ir::design::sketch_measure::Straight;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;

use super::super::origin_proxy::{self, ProjectedCurve2d, RefPlaneLine};
use super::super::{
    constraint_id, extreme_points, projected, MemberOutcome, PointPlan, RelationCtx, SEL_MIDPOINT,
};
use super::{
    axis_between, count_assumed, saved_line, AngleSide, OperandEntry, ParsedDim, ANGLE_OPERAND,
    EPS_DIM_MM, KIND_TO_REFERENCE, NOT_AN_OPERAND, NOT_A_LINE, NO_POINT,
};
use crate::units::MM_PER_M;

/// The refusal of an end of the line that a reference plane is drawn with.
const PLANE_END: &str = "drawn end of a reference plane";
const DISAGREES: &str = "stored distance disagrees with projected curve";

/// What the proxy operand of a dimension stands for.
struct Target {
    /// Its unbounded line, when it is a line or a reference plane seen edge-on.
    line: Option<RefPlaneLine>,
    /// The direction of the line, for an angle.
    straight: Option<Straight>,
    /// The curve whose points the keypoint selectors name.
    curve: Option<ProjectedCurve2d>,
    older_tag: bool,
    plane: bool,
}

impl Target {
    fn resolve(rctx: &RelationCtx<'_, '_>, proxy: u32) -> Option<Self> {
        let curve = projected::embedded(rctx, proxy).map(|embedded| embedded.curve);
        if let Some(line) = origin_proxy::resolve_ref_plane_line(
            rctx.cluster,
            rctx.types,
            rctx.listed_index,
            rctx.sketch.user_object,
            &rctx.sketch.frame,
            proxy,
        ) {
            return Some(Self {
                straight: Some(line.straight()),
                line: Some(line),
                curve,
                older_tag: false,
                plane: true,
            });
        }
        let held = projected::resolve(rctx, proxy)?;
        let straight = saved_line(&held.curve);
        let line = match curve.as_ref()? {
            ProjectedCurve2d::Line { start, end } => {
                RefPlaneLine::between(*start, *end, held.operand)
            }
            _ => None,
        };
        Some(Self {
            line,
            straight,
            curve,
            older_tag: held.older_tag,
            plane: held.plane,
        })
    }
}

/// The line of the proxy `entity` for an angle.
pub(super) fn whole_line(
    rctx: &RelationCtx<'_, '_>,
    entity: u32,
) -> Result<AngleSide, MemberOutcome> {
    let Some(target) = Target::resolve(rctx, entity) else {
        return Err(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[entity]),
        ));
    };
    let (Some(straight), Some(line)) = (target.straight, target.line) else {
        return Err(MemberOutcome::Unread(ANGLE_OPERAND));
    };
    Ok(AngleSide {
        line: straight,
        operand: line.operand,
        older_tag: target.older_tag,
    })
}

/// The part of the sketch curve that a dimension measures.
enum CurvePart {
    Whole(SketchEntityId),
    Point(PointPlan),
}

/// The part of the projected curve that a dimension measures.
enum ProjectedPart {
    Whole(Operand<Planar>),
    Point(Operand<Planar>),
}

/// A distance that the saved geometry has.
struct Reading {
    curve: CurvePart,
    projected: ProjectedPart,
    axis: DistanceAxis<Planar>,
    /// Whether the relation states the projected operand first.
    projected_first: bool,
    older_tag: bool,
    /// Whether this use of the projected curve is an assumption.
    assumed: bool,
}

fn order(dim: &ParsedDim, first_is_curve: bool) -> Option<(&OperandEntry, &OperandEntry)> {
    let [first, second] = dim.operands.as_slice() else {
        return None;
    };
    Some(if first_is_curve {
        (first, second)
    } else {
        (second, first)
    })
}

fn first_is_curve(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim) -> bool {
    dim.operands
        .first()
        .is_some_and(|operand| rctx.sketch.curves.contains_key(&operand.entity))
}

fn names_extreme(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim) -> bool {
    dim.operands
        .iter()
        .any(|operand| extreme_points::selects(rctx, operand.entity, operand.selector))
}

/// [`measure_selected`], with the centre of a curve in place of its extreme
/// point where both have the measured distance.
fn measure(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim) -> Result<Reading, MemberOutcome> {
    if !names_extreme(rctx, dim) {
        return measure_selected(rctx, dim);
    }
    let mut centered = dim.clone();
    for operand in &mut centered.operands {
        operand.selector = stated_selector(rctx, operand);
    }
    let from_line = dim
        .reference_line
        .is_some_and(|line| dim.operands.iter().any(|operand| operand.entity == line));
    let other_axis = || MemberOutcome::Unread(extreme_points::OTHER_AXIS);
    let reading = measure_selected(rctx, &centered).map_err(|outcome| match outcome {
        MemberOutcome::Disagrees(_) if !from_line && dim.flag_axis().is_none() => other_axis(),
        MemberOutcome::Disagrees(_) => MemberOutcome::Unread(extreme_points::OTHER_VALUE),
        outcome => outcome,
    })?;
    let (curve_op, proxy_op) = order(dim, first_is_curve(rctx, dim)).ok_or_else(other_axis)?;
    let line = match (&reading.curve, &reading.projected) {
        (CurvePart::Point(_), ProjectedPart::Point(_)) => None,
        (CurvePart::Whole(_), _) => Some(
            rctx.sketch
                .curves
                .get(&curve_op.entity)
                .and_then(|(_, curve)| saved_line(curve)),
        ),
        (_, ProjectedPart::Whole(_)) => {
            Some(Target::resolve(rctx, proxy_op.entity).and_then(|target| target.straight))
        }
    };
    let along_axis = match line {
        None => dim.flag_axis().is_some(),
        Some(line) => line
            .and_then(extreme_points::normal_axis)
            .is_some_and(|axis| from_line || dim.flag_axis() == Some(axis)),
    };
    if !along_axis {
        return Err(other_axis());
    }
    Ok(reading)
}

fn stated_selector(rctx: &RelationCtx<'_, '_>, operand: &OperandEntry) -> u32 {
    extreme_points::stated_selector(rctx, operand.entity, operand.selector)
}

/// The distance that `dim` states between its sketch curve and its projected
/// curve, in the order of §5.5.
fn measure_selected(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim) -> Result<Reading, MemberOutcome> {
    let proxy_first = !first_is_curve(rctx, dim);
    let Some((curve_op, proxy_op)) = order(dim, !proxy_first) else {
        return Err(MemberOutcome::Unread("unsupported operand count"));
    };
    let names_other = dim
        .reference_line
        .is_some_and(|line| line != curve_op.entity && line != proxy_op.entity);
    if names_other && dim.form.older {
        return Err(MemberOutcome::Unread(NOT_AN_OPERAND));
    }
    let (Some((curve_id, curve)), Some(target)) = (
        rctx.sketch.curves.get(&curve_op.entity),
        Target::resolve(rctx, proxy_op.entity),
    ) else {
        return Err(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[curve_op.entity, proxy_op.entity]),
        ));
    };
    let v_mm = dim.value * MM_PER_M;
    let fits = |measured: f64| (measured.abs() - v_mm).abs() <= EPS_DIM_MM;
    let reading = |curve, projected| Reading {
        curve,
        projected,
        axis: DistanceAxis::Aligned,
        projected_first: proxy_first,
        older_tag: target.older_tag,
        assumed: false,
    };

    if let (Some(line), PlanarCurve::Line { start, end }) = (&target.line, curve) {
        let ends = [start.get(), end.get()].map(|end| (end.u, end.v));
        if line.line_parallel(ends[0], ends[1])
            && ends.iter().all(|&end| fits(line.signed_distance(end)))
        {
            return Ok(reading(
                CurvePart::Whole(curve_id.clone()),
                ProjectedPart::Whole(line.operand.clone()),
            ));
        }
    }

    let selected = rctx
        .keypoints
        .plan(rctx.sketch, curve_op.entity, curve_op.selector)
        .and_then(|plan| {
            let at = rctx.keypoints.coords(&plan)?;
            Some((plan, at))
        });
    let from_curve = dim.reference_line == Some(curve_op.entity);
    let from_projected_point =
        from_curve && (dim.kind == KIND_TO_REFERENCE || (dim.form.older && proxy_op.selector != 0));
    let (line, selected) = match (target.line, selected) {
        (Some(line), Some((plan, at)))
            if !from_projected_point && fits(line.signed_distance(at)) =>
        {
            return Ok(reading(
                CurvePart::Point(plan),
                ProjectedPart::Whole(line.operand),
            ));
        }
        unmatched => unmatched,
    };

    let saved = saved_line(curve);
    let whole_only = target.curve.is_none();
    let point = target.curve.and_then(|curve| {
        origin_proxy::point_operand(&rctx.sketch.frame, curve, proxy_op.selector)
    });
    let drawn_end = target.plane && proxy_op.selector != SEL_MIDPOINT;
    let round = line.is_none();
    let from_saved = saved.zip(point.as_ref()).map(|(line, point)| {
        let at = Vector3::new(point.u, point.v, 0.0);
        line.distance(at)
    });
    let lines = line.is_some() && saved.is_some();
    // A zero selector names the whole curve, so it leaves no point to compare.
    let curve_known = selected.is_some() || curve_op.selector == 0;
    let point_known = point.is_some() || proxy_op.selector == 0 || whole_only;
    let refused = |known: bool, compared: bool| {
        if known && compared {
            MemberOutcome::Disagrees(DISAGREES)
        } else {
            MemberOutcome::Unread(NO_POINT)
        }
    };

    if names_other {
        return Err(MemberOutcome::Unread(NOT_AN_OPERAND));
    }
    if dim.reference_line.is_some() && !from_curve {
        return Err(if round {
            MemberOutcome::Unread(NOT_A_LINE)
        } else {
            refused(curve_known, lines || selected.is_some())
        });
    }
    if from_curve {
        if saved.is_none() {
            return Err(MemberOutcome::Unread(NOT_A_LINE));
        }
        return match (from_saved, point) {
            (Some(distance), Some(_)) if fits(distance) && drawn_end => {
                Err(MemberOutcome::Unread(PLANE_END))
            }
            (Some(distance), Some(point)) if fits(distance) => Ok(Reading {
                assumed: round,
                ..reading(
                    CurvePart::Whole(curve_id.clone()),
                    ProjectedPart::Point(point.operand),
                )
            }),
            (from_saved, _) => Err(refused(point_known, lines || from_saved.is_some())),
        };
    }

    let apart = selected
        .as_ref()
        .zip(point.as_ref())
        .map(|((_, at), point)| {
            let step = (point.u - at.0, point.v - at.1);
            let step = if proxy_first {
                (-step.0, -step.1)
            } else {
                step
            };
            axis_between(dim.orientation, step, v_mm)
        });
    let compared = lines || (!round && selected.is_some()) || from_saved.is_some();
    match (apart, selected, point) {
        (Some(Ok(_)), _, _) if drawn_end => Err(MemberOutcome::Unread(PLANE_END)),
        (Some(Ok((axis, swap))), Some((plan, _)), Some(point)) => Ok(Reading {
            axis,
            projected_first: proxy_first != swap,
            assumed: round,
            ..reading(CurvePart::Point(plan), ProjectedPart::Point(point.operand))
        }),
        (_, _, Some(_)) if from_saved.is_some_and(fits) && drawn_end => {
            Err(MemberOutcome::Unread(PLANE_END))
        }
        (_, _, Some(point)) if from_saved.is_some_and(fits) => Ok(Reading {
            assumed: true,
            ..reading(
                CurvePart::Whole(curve_id.clone()),
                ProjectedPart::Point(point.operand),
            )
        }),
        (Some(Err(outcome)), _, _) => Err(outcome),
        _ => Err(refused(curve_known && point_known, compared)),
    }
}

/// States the linear dimension `dim` with the value `length`.
pub(super) fn project_distance(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
    length: Length,
) -> Result<MemberOutcome, CodecError> {
    let Reading {
        curve,
        projected,
        axis,
        projected_first,
        older_tag,
        assumed,
    } = match measure(rctx, dim) {
        Ok(reading) => reading,
        Err(outcome) => return Ok(outcome),
    };
    let by_assumed_index =
        order(dim, first_is_curve(rctx, dim)).is_some_and(|(curve_op, proxy_op)| {
            (matches!(curve, CurvePart::Point(_)) && curve_op.index_assumed)
                || (matches!(projected, ProjectedPart::Point(_)) && proxy_op.index_assumed)
        });
    let curve = match curve {
        CurvePart::Whole(id) => id,
        CurvePart::Point(plan) => rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?,
    };
    let curve = Operand::Entity(curve);
    let (ProjectedPart::Whole(projected) | ProjectedPart::Point(projected)) = projected;
    projected::count_spline(rctx, &projected)?;
    let (a, b) = if projected_first {
        (projected, curve)
    } else {
        (curve, projected)
    };
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch dimension to a projected curve",
        SketchRelation::Distance {
            a,
            b,
            along: Some(axis),
            doubled: None,
            sides: None,
            value: Dimension::Literal(length),
        },
    )?;
    if assumed {
        projected::count_operand(rctx)?;
    }
    if names_extreme(rctx, dim) {
        extreme_points::count(rctx)?;
    }
    if by_assumed_index {
        count_assumed(&mut rctx.out.assumed_indices)?;
    }
    projected::count_tag(rctx, older_tag)?;
    Ok(MemberOutcome::Emitted)
}

/// Whether the point indices and the keypoint selectors of the record both give
/// the stored distance of `dim`, at different points.
pub(super) fn points_are_assumed(
    rctx: &RelationCtx<'_, '_>,
    dim: &ParsedDim,
    readings: &[ParsedDim],
) -> bool {
    let mut others = readings
        .iter()
        .filter(|other| other.form.count == dim.form.count && other.form.points != dim.form.points)
        .peekable();
    if others.peek().is_none() {
        return false;
    }
    let Ok(stated) = measure(rctx, dim) else {
        return false;
    };
    let curve_first = first_is_curve(rctx, dim);
    let Some((curve, proxy)) = order(dim, curve_first) else {
        return false;
    };
    others.any(|other| {
        let Some((other_curve, other_proxy)) = order(other, curve_first) else {
            return false;
        };
        let differs = (matches!(stated.curve, CurvePart::Point(_))
            && stated_selector(rctx, curve) != stated_selector(rctx, other_curve))
            || (matches!(stated.projected, ProjectedPart::Point(_))
                && stated_selector(rctx, proxy) != stated_selector(rctx, other_proxy));
        differs && measure(rctx, other).is_ok()
    })
}
