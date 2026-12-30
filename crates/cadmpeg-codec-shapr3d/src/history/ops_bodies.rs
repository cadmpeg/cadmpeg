// SPDX-License-Identifier: Apache-2.0
//! Body, transform, boolean, pattern, and swept history operation readers:
//! `Align`, `Rotate`, `Loft`, `Boolean`, `Union`, `Subtract`, `Split`,
//! `Revolve`, `Scale`, `LinearPattern`, `Sweep`, `Mirror`, and `ProjectEdge`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::convert::truncate_f64_to_u32;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    Combine, MoveFaces, Pattern, PatternInstances, PatternSeeds, ScaleFactors, Split, SplitMode,
    SplitTool, TransformBodies, TransformMode, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::shared::{
    CompositeStage, Limit, LinearLayout, LinearRun, Locus, MirrorLayout, PatternLayout, PatternRun,
    Span, ToolDisposition,
};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::ops::swept::{
    Loft, LoftShape, Revolve, Section, SectionForm, SpineLimits, Sweep, SweepControls, SweepSection,
};
use cadmpeg_ir::design::options::{BooleanOp, NativeOptions, SolidOutput};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroReal};

use crate::loss::Shapr3dLossCode;

use super::dispatch::{emit_native_step, HistoryContext, StepOutcome};
use super::ops::move_or_copy;
use super::ops_faces::retain_non_unset;
use super::refs::{principal_plane_value, ResolvedRef, TargetKind};
use super::tree::StepNode;
use super::value::{parse_frame_map, TypedValue, METRES_TO_MM};

/// Maximum difference between scale factors treated as uniform.
const UNIFORM_SCALE_TOL: f64 = 1e-12;
/// Maximum rounding error when reading an integer pattern count from a float.
const PATTERN_COUNT_TOL: f64 = 1e-6;

/// Reader for `Align` (`n=5`).
pub(crate) fn read_align(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(body_ids) = ctx.names_at(step, 0) else {
        return emit_native_step(ctx, step, "Align missing body name list");
    };
    let (bodies, unresolved) = ctx.select(&body_ids, TargetKind::Body);
    let from = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_map)
        .and_then(parse_frame_map);
    let to = ctx
        .param_literal(step, 2)
        .and_then(TypedValue::as_map)
        .and_then(parse_frame_map);

    let mut native_options = NativeOptions::new();
    for (index, key) in [
        (1, "align_source_frame"),
        (2, "align_target_frame"),
        (3, "align_p3"),
        (4, "align_p4"),
    ] {
        retain_non_unset(ctx, step, index, key, &mut native_options);
    }

    let step_item = match (from, to) {
        (Some(from_frame), Some(to_frame)) => TransformStep::FrameToFrame {
            from: Construction::new(Vec::new(), Some(from_frame)),
            to: Construction::new(Vec::new(), Some(to_frame)),
        },
        _ => TransformStep::Native(cadmpeg_core::nonblank_const!("shapr3d:align-derived-frame")),
    };
    StepOutcome::new(FeatureOperation::TransformBodies(Box::new(
        TransformBodies {
            mode: Some(TransformMode::Move),
            native_options,
            ..TransformBodies::new(
                bodies,
                Transformation {
                    steps: vec![step_item],
                    ..Transformation::new()
                },
            )
        },
    )))
    .with_loss(step.note(
        Shapr3dLossCode::HistoryOptionPartial,
        "keeps derived frame references in native_options",
    ))
    .with_unresolved(step, unresolved, "body reference")
}

/// Reader for `Rotate` (`n=6` or `n=7`).
pub(crate) fn read_rotate(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let body_ids = ctx.names_at(step, 0).unwrap_or_default();
    let face_ids = ctx.names_at(step, 1).unwrap_or_default();
    let edge_ids = ctx.names_at(step, 2).unwrap_or_default();
    let Some(axis_id) = ctx.param_literal(step, 3).and_then(TypedValue::as_name_id) else {
        return emit_native_step(ctx, step, "Rotate missing axis reference");
    };
    let Some(angle_rad) = ctx
        .param_literal(step, 4)
        .and_then(TypedValue::as_angle_rad)
    else {
        return emit_native_step(ctx, step, "Rotate missing angle");
    };
    let Some(angle) = Angle::new(angle_rad) else {
        return emit_native_step(ctx, step, "Rotate angle is not representable");
    };
    if body_ids.is_empty() && face_ids.is_empty() {
        return emit_native_step(ctx, step, "Rotate has no body or face selection");
    }
    let copy = ctx
        .param_literal(step, 5)
        .and_then(TypedValue::as_bool)
        .unwrap_or(false);

    let (axis_sel, axis_unres) = ctx.select(&[axis_id], TargetKind::Axis);
    let rotate_step = TransformStep::Rotate {
        axis: Construction::on_pick(Some(Relation::Coincident), axis_sel, None),
        angle: Some(Dimension::Literal(angle)),
    };
    let mut native_options = NativeOptions::new();
    if step.params.len() == 7 {
        retain_non_unset(ctx, step, 6, "rotate_p6", &mut native_options);
    }

    let mut dropped_losses = Vec::new();
    let (operation, unresolved) = if body_ids.is_empty() {
        let (faces, u) = ctx.select(&face_ids, TargetKind::Face);
        if !edge_ids.is_empty() {
            retain_non_unset(ctx, step, 2, "rotate_edges", &mut native_options);
            dropped_losses.push(step.note(
                Shapr3dLossCode::HistoryOptionPartial,
                "drops edge selection retained in native_options",
            ));
        }
        (
            FeatureOperation::MoveFaces(Box::new(MoveFaces {
                native_options,
                ..MoveFaces::new(
                    faces,
                    Transformation {
                        steps: vec![rotate_step],
                        ..Transformation::new()
                    },
                )
            })),
            u,
        )
    } else {
        let (bodies, u) = ctx.select(&body_ids, TargetKind::Body);
        if !face_ids.is_empty() {
            retain_non_unset(ctx, step, 1, "rotate_faces", &mut native_options);
            dropped_losses.push(step.note(
                Shapr3dLossCode::HistoryOptionPartial,
                "drops secondary face selection retained in native_options",
            ));
        }
        if !edge_ids.is_empty() {
            retain_non_unset(ctx, step, 2, "rotate_edges", &mut native_options);
            dropped_losses.push(step.note(
                Shapr3dLossCode::HistoryOptionPartial,
                "drops edge selection retained in native_options",
            ));
        }
        (
            FeatureOperation::TransformBodies(Box::new(TransformBodies {
                mode: Some(move_or_copy(copy)),
                native_options,
                ..TransformBodies::new(
                    bodies,
                    Transformation {
                        steps: vec![rotate_step],
                        ..Transformation::new()
                    },
                )
            })),
            u,
        )
    };
    let Some(total_unresolved) = unresolved.checked_add(axis_unres) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(operation)
        .with_losses(dropped_losses)
        .with_unresolved(step, total_unresolved, "reference")
}

/// Reader for `Loft` (`n=8`).
pub(crate) fn read_loft(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(profile_ids) = ctx.names_at(step, 0) else {
        return emit_native_step(ctx, step, "Loft missing profile list");
    };
    let mut unresolved = 0_usize;
    let mut sections = Vec::with_capacity(profile_ids.len());
    for &pid in &profile_ids {
        let (sel, u) = ctx.select(&[pid], TargetKind::Any);
        let Some(next) = unresolved.checked_add(u) else {
            return emit_native_step(ctx, step, "unresolved reference count overflow");
        };
        unresolved = next;
        sections.push(Section::new(SectionForm::Profile(sel)));
    }
    let mut native_options = NativeOptions::new();
    for (index, key) in [
        (1, "loft_closed"),
        (2, "loft_guides"),
        (3, "loft_alignment"),
        (4, "loft_start_mode"),
        (5, "loft_start_weight"),
        (6, "loft_end_mode"),
        (7, "loft_end_weight"),
    ] {
        retain_non_unset(ctx, step, index, key, &mut native_options);
    }

    StepOutcome::new(FeatureOperation::Loft(Box::new(Loft {
        sections,
        native_options,
        ..Loft::new(
            LoftShape {
                closed: ctx
                    .param_literal(step, 1)
                    .and_then(TypedValue::as_bool)
                    .map(Dimension::Literal),
                ..LoftShape::new()
            },
            SolidOutput::new(),
        )
    })))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "profile reference")
}

/// Reader for `Boolean` (`n=7`).
pub(crate) fn read_boolean(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let (Some(target_ids), Some(tool_ids), Some(mode)) = (
        ctx.names_at(step, 0),
        ctx.names_at(step, 1),
        ctx.param_literal(step, 2).and_then(TypedValue::as_int),
    ) else {
        return emit_native_step(ctx, step, "Boolean missing operands or mode");
    };
    let (target, u_t) = ctx.select(&target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx.select(&tool_ids, TargetKind::Body);
    let mut native_options = NativeOptions::new();
    for (index, key) in [
        (3, "boolean_p3"),
        (4, "boolean_p4"),
        (5, "boolean_p5"),
        (6, "boolean_p6"),
    ] {
        retain_non_unset(ctx, step, index, key, &mut native_options);
    }

    let (op, mode_loss) = match mode {
        0 => (BooleanOp::Join, false),
        other => (
            BooleanOp::Native(
                cadmpeg_core::text::NonBlankString::new(format!("shapr3d:boolean-{other}"))
                    .unwrap_or_else(|| cadmpeg_core::nonblank_const!("shapr3d:boolean-unknown")),
            ),
            true,
        ),
    };
    let p3 = ctx.param_literal(step, 3).and_then(TypedValue::as_bool);
    let p4 = ctx.param_literal(step, 4).and_then(TypedValue::as_bool);
    let p5 = ctx.param_literal(step, 5).and_then(TypedValue::as_bool);
    let p6 = ctx.param_literal(step, 6).and_then(TypedValue::as_bool);
    let tools_after = (mode == 0
        && matches!(
            (p3, p4, p5, p6),
            (Some(false), Some(false), Some(false), Some(true))
        ))
    .then_some(ToolDisposition::Consumed);

    let mut outcome = StepOutcome::new(FeatureOperation::Combine(Box::new(Combine {
        target: (!target_ids.is_empty()).then_some(target),
        op: Some(op),
        tools_after,
        native_options,
        ..Combine::new(tools)
    })));
    if mode_loss {
        outcome = outcome.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            format!("mode {mode} operation semantics and flag tuple are not established"),
        ));
    }
    let Some(unresolved) = u_t.checked_add(u_tools) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    outcome.with_unresolved(step, unresolved, "body reference")
}

/// Reader for `Union` (`n=8`).
pub(crate) fn read_union(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let mut target_ids = ctx.names_at(step, 0).unwrap_or_default();
    let mut tool_ids = ctx.names_at(step, 1).unwrap_or_default();
    let combined = ctx.names_at(step, 6).unwrap_or_default();
    if target_ids.is_empty() && tool_ids.is_empty() {
        if let Some((first, rest)) = combined.split_first() {
            target_ids.push(*first);
            tool_ids.extend_from_slice(rest);
        }
    }
    let (target, u_t) = ctx.select(&target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx.select(&tool_ids, TargetKind::Body);
    let mut native_options = NativeOptions::new();
    for (index, key) in [
        (2, "union_p2"),
        (3, "union_p3"),
        (4, "union_p4"),
        (5, "union_p5"),
        (7, "union_p7"),
    ] {
        retain_non_unset(ctx, step, index, key, &mut native_options);
    }

    let Some(unresolved) = u_t.checked_add(u_tools) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(FeatureOperation::Combine(Box::new(Combine {
        target: (!target_ids.is_empty()).then_some(target),
        op: Some(BooleanOp::Join),
        tools_after: Some(ToolDisposition::Consumed),
        native_options,
        ..Combine::new(tools)
    })))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "body reference")
}

/// Reader for `Subtract` (`n=6`).
pub(crate) fn read_subtract(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let (Some(target_ids), Some(tool_ids)) = (ctx.names_at(step, 0), ctx.names_at(step, 1)) else {
        return emit_native_step(ctx, step, "Subtract missing target or tool list");
    };
    let (target, u_t) = ctx.select(&target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx.select(&tool_ids, TargetKind::Body);
    let mut native_options = NativeOptions::new();
    for idx in 2..6 {
        retain_non_unset(
            ctx,
            step,
            idx,
            &format!("subtract_p{idx}"),
            &mut native_options,
        );
    }
    let Some(unresolved) = u_t.checked_add(u_tools) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(FeatureOperation::Combine(Box::new(Combine {
        target: (!target_ids.is_empty()).then_some(target),
        op: Some(BooleanOp::Cut),
        tools_after: Some(ToolDisposition::Consumed),
        native_options,
        ..Combine::new(tools)
    })))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "body reference")
}

/// Reader for `Split` (`n=3`).
pub(crate) fn read_split(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let (Some(target_ids), Some(tool_ids)) = (ctx.names_at(step, 0), ctx.names_at(step, 1)) else {
        return emit_native_step(ctx, step, "Split missing target or tool list");
    };
    let (targets, u_t) = ctx.select(&target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx.select(&tool_ids, TargetKind::Any);
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 2, "split_keep_tools", &mut native_options);
    let Some(unresolved) = u_t.checked_add(u_tools) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(FeatureOperation::Split(Box::new(Split {
        native_options,
        ..Split::new(SplitMode::ByTools {
            targets: (!target_ids.is_empty()).then_some(targets),
            tools: SplitTool::Geometry {
                tools,
                extend: None,
            },
            method: None,
            kept: None,
        })
    })))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "reference")
}

/// Reader for `Revolve` (`n=4`).
pub(crate) fn read_revolve(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let (Some(profile_ids), Some(axis_id), Some(angle_rad)) = (
        ctx.names_at(step, 0),
        ctx.param_literal(step, 1).and_then(TypedValue::as_name_id),
        ctx.param_literal(step, 2)
            .and_then(TypedValue::as_angle_rad),
    ) else {
        return emit_native_step(ctx, step, "Revolve missing profile, axis, or angle");
    };
    let (profile, u_p) = ctx.select(&profile_ids, TargetKind::Any);
    let (axis_sel, u_a) = ctx.select(&[axis_id], TargetKind::Axis);
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 3, "revolve_offset", &mut native_options);
    let span = Angle::new(angle_rad).map(|a| Span::one_side(Limit::Amount(Dimension::Literal(a))));
    let Some(unresolved) = u_p.checked_add(u_a) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(FeatureOperation::Revolve(Box::new(Revolve {
        axis: Some(Construction::on_pick(
            Some(Relation::Coincident),
            axis_sel,
            None,
        )),
        span,
        native_options,
        ..Revolve::new(profile, SolidOutput::new())
    })))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "reference")
}

/// Reader for `Scale` (`n=9`).
pub(crate) fn read_scale(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let body_ids = ctx.names_at(step, 0).unwrap_or_default();
    let (Some(sx), Some(sy), Some(sz)) = (
        ctx.param_literal(step, 4).and_then(TypedValue::as_real),
        ctx.param_literal(step, 5).and_then(TypedValue::as_real),
        ctx.param_literal(step, 6).and_then(TypedValue::as_real),
    ) else {
        return emit_native_step(ctx, step, "Scale missing scale factors");
    };
    let uniform = ctx
        .param_literal(step, 7)
        .and_then(TypedValue::as_bool)
        .unwrap_or(false);
    let copy = ctx
        .param_literal(step, 8)
        .and_then(TypedValue::as_bool)
        .unwrap_or(false);
    let (px, py, pz) = (
        NonZeroReal::new(sx),
        NonZeroReal::new(sy),
        NonZeroReal::new(sz),
    );
    let uniform_match =
        (sx - sy).abs() <= UNIFORM_SCALE_TOL && (sy - sz).abs() <= UNIFORM_SCALE_TOL;
    let mut native_options = NativeOptions::new();
    let mut extra_losses = Vec::new();
    let factors = if uniform && uniform_match {
        px.map(|f| ScaleFactors::Uniform(Dimension::Literal(f)))
    } else {
        if uniform && !uniform_match {
            retain_non_unset(ctx, step, 7, "scale_uniform", &mut native_options);
            extra_losses.push(step.note(
                Shapr3dLossCode::HistoryOptionPartial,
                "uniform flag disagrees with per-axis factors",
            ));
        }
        Some(ScaleFactors::PerAxis {
            factors: [
                px.map(Dimension::Literal),
                py.map(Dimension::Literal),
                pz.map(Dimension::Literal),
            ],
            frame: None,
        })
    };
    if px.is_none() || py.is_none() || pz.is_none() {
        for (index, key) in [
            (4, "scale_factor_x"),
            (5, "scale_factor_y"),
            (6, "scale_factor_z"),
        ] {
            retain_non_unset(ctx, step, index, key, &mut native_options);
        }
        extra_losses.push(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "carries zero or invalid scale factor(s) retained in native_options",
        ));
    }
    let (bodies, unresolved) = ctx.select(&body_ids, TargetKind::Body);
    for (index, key) in [
        (1, "scale_faces"),
        (2, "scale_edges"),
        (3, "scale_center_frame"),
    ] {
        retain_non_unset(ctx, step, index, key, &mut native_options);
    }
    StepOutcome::new(FeatureOperation::TransformBodies(Box::new(
        TransformBodies {
            mode: Some(move_or_copy(copy)),
            native_options,
            ..TransformBodies::new(
                bodies,
                Transformation {
                    steps: vec![TransformStep::Scale {
                        center: Some(Locus::Centroid),
                        factors,
                    }],
                    ..Transformation::new()
                },
            )
        },
    )))
    .with_open_layout(step)
    .with_losses(extra_losses)
    .with_unresolved(step, unresolved, "body reference")
}

/// Reader for `LinearPattern` (`n=15`).
pub(crate) fn read_linear_pattern(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    const LINEAR_PATTERN_AXES: [(usize, usize, usize); 3] = [(3, 5, 6), (7, 9, 10), (11, 13, 14)];
    let body_ids = ctx.names_at(step, 0).unwrap_or_default();
    let face_ids = ctx.names_at(step, 1).unwrap_or_default();
    let mut active_runs = Vec::new();
    let mut skipped_axes = Vec::new();
    for (axis_idx, (dir_idx, count_idx, spacing_idx)) in LINEAR_PATTERN_AXES.into_iter().enumerate()
    {
        let raw_dir = ctx.param_literal(step, dir_idx);
        let raw_count = ctx.param_literal(step, count_idx);
        let raw_spacing = ctx.param_literal(step, spacing_idx);
        let dir = raw_dir
            .and_then(TypedValue::as_map)
            .and_then(|map| map.get("coordinates"))
            .and_then(TypedValue::as_vec3)
            .and_then(|v| UnitVector3::normalized(v.into()));
        let count = raw_count.and_then(TypedValue::as_real).and_then(|v| {
            let rounded = v.round();
            if (v - rounded).abs() <= PATTERN_COUNT_TOL {
                truncate_f64_to_u32(rounded).filter(|&c| c >= 1)
            } else {
                None
            }
        });
        let pitch = raw_spacing
            .and_then(TypedValue::as_length_m)
            .and_then(|m| Length::new(m * METRES_TO_MM));
        match count {
            Some(1) => {}
            Some(c) => {
                if let (Some(direction), Some(pitch)) = (dir, pitch) {
                    active_runs.push(LinearRun {
                        direction: Construction::new(Vec::new(), Some(direction)),
                        run: PatternRun {
                            spacing: cadmpeg_ir::design::ops::shared::Spacing::Pitch {
                                count: Some(Dimension::Literal(c)),
                                pitch: Some(Dimension::Literal(pitch)),
                            },
                            sides: None,
                            seed: None,
                            increments: Vec::new(),
                        },
                    });
                } else {
                    skipped_axes.push(axis_idx);
                }
            }
            None => {
                if !raw_count.is_some_and(TypedValue::is_unset) {
                    skipped_axes.push(axis_idx);
                }
            }
        }
    }
    let layout = match active_runs.len() {
        1 => PatternLayout::Linear(LinearLayout::new(active_runs.remove(0))),
        2 => {
            let second = active_runs.remove(1);
            let first = active_runs.remove(0);
            PatternLayout::Linear(LinearLayout {
                second: Some(second),
                ..LinearLayout::new(first)
            })
        }
        3 => {
            let third = active_runs.remove(2);
            let second = active_runs.remove(1);
            let first = active_runs.remove(0);
            PatternLayout::Composite(vec![
                CompositeStage::Linear(LinearLayout {
                    second: Some(second),
                    ..LinearLayout::new(first)
                }),
                CompositeStage::Linear(LinearLayout::new(third)),
            ])
        }
        _ => return emit_native_step(ctx, step, "LinearPattern has no active axis run"),
    };
    let mut native_options = NativeOptions::new();
    let mut extra_losses = Vec::new();
    let (seeds, unresolved) = if body_ids.is_empty() {
        let (faces, u) = ctx.select(&face_ids, TargetKind::Face);
        (PatternSeeds::Faces(faces), u)
    } else {
        if !face_ids.is_empty() {
            retain_non_unset(ctx, step, 1, "pattern_faces", &mut native_options);
            extra_losses.push(step.note(
                Shapr3dLossCode::HistoryOptionPartial,
                "drops secondary face selection retained in native_options",
            ));
        }
        let (bodies, u) = ctx.select(&body_ids, TargetKind::Body);
        (PatternSeeds::Bodies { bodies, join: None }, u)
    };
    for axis_idx in skipped_axes {
        let Some(&(dir_idx, count_idx, spacing_idx)) = LINEAR_PATTERN_AXES.get(axis_idx) else {
            continue;
        };
        retain_non_unset(
            ctx,
            step,
            dir_idx,
            &format!("pattern_axis{axis_idx}_dir"),
            &mut native_options,
        );
        retain_non_unset(
            ctx,
            step,
            count_idx,
            &format!("pattern_axis{axis_idx}_count"),
            &mut native_options,
        );
        retain_non_unset(
            ctx,
            step,
            spacing_idx,
            &format!("pattern_axis{axis_idx}_spacing"),
            &mut native_options,
        );
        extra_losses.push(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            format!("skips axis {axis_idx} with invalid direction, count, or spacing"),
        ));
    }
    retain_non_unset(ctx, step, 2, "pattern_center", &mut native_options);
    StepOutcome::new(FeatureOperation::Pattern(Box::new(Pattern {
        native_options,
        ..Pattern::new(seeds, layout, PatternInstances::Implicit(Vec::new()))
    })))
    .with_open_layout(step)
    .with_losses(extra_losses)
    .with_unresolved(step, unresolved, "seed reference")
}

/// Reader for `Sweep` (`n=2`).
pub(crate) fn read_sweep(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let (Some(profile_ids), Some(path_ids)) = (ctx.names_at(step, 0), ctx.names_at(step, 1)) else {
        return emit_native_step(ctx, step, "Sweep missing profile or path list");
    };
    let (profile, u_p) = ctx.select(&profile_ids, TargetKind::Any);
    let (path, u_path) = ctx.select(&path_ids, TargetKind::Edge);
    let Some(unresolved) = u_p.checked_add(u_path) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(FeatureOperation::Sweep(Box::new(Sweep::new(
        SweepSection::Profile(profile),
        path,
        SweepControls::new(),
        SpineLimits::new(),
        SolidOutput::new(),
    ))))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "reference")
}

/// Reader for `Mirror` (`n=5`).
pub(crate) fn read_mirror(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let body_ids = ctx.names_at(step, 0).unwrap_or_default();
    let face_ids = ctx.names_at(step, 1).unwrap_or_default();
    let Some(plane_id) = ctx.param_literal(step, 2).and_then(TypedValue::as_name_id) else {
        return emit_native_step(ctx, step, "Mirror missing mirror plane");
    };
    let resolved_plane = match ctx
        .refs
        .resolve_name(ctx.names, plane_id, TargetKind::Plane)
    {
        ResolvedRef::PrincipalPlane { normal, .. } => principal_plane_value(normal),
        _ => None,
    };
    let (plane_sel, u_plane) = ctx.select(&[plane_id], TargetKind::Plane);
    let plane_input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(plane_sel)),
        ..ConstructionInput::new()
    };
    let mut native_options = NativeOptions::new();
    let mut dropped_faces = false;
    let (seeds, u_seeds) = if body_ids.is_empty() {
        let (faces, u) = ctx.select(&face_ids, TargetKind::Face);
        (PatternSeeds::Faces(faces), u)
    } else {
        if !face_ids.is_empty() {
            retain_non_unset(ctx, step, 1, "mirror_faces", &mut native_options);
            dropped_faces = true;
        }
        let (bodies, u) = ctx.select(&body_ids, TargetKind::Body);
        (PatternSeeds::Bodies { bodies, join: None }, u)
    };
    for (index, key) in [(3, "mirror_keep_original"), (4, "mirror_p4")] {
        retain_non_unset(ctx, step, index, key, &mut native_options);
    }
    let mut outcome = StepOutcome::new(FeatureOperation::Pattern(Box::new(Pattern {
        native_options,
        ..Pattern::new(
            seeds,
            PatternLayout::Mirror(MirrorLayout::new(Construction::new(
                vec![plane_input],
                resolved_plane,
            ))),
            PatternInstances::Implicit(Vec::new()),
        )
    })))
    .with_open_layout(step);
    if dropped_faces {
        outcome = outcome.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "drops secondary face selection retained in native_options",
        ));
    }
    let Some(unresolved) = u_plane.checked_add(u_seeds) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    outcome.with_unresolved(step, unresolved, "reference")
}

/// Reader for `ProjectEdge` (`n=2`).
pub(crate) fn read_project_edge(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let (Some(source_ids), Some(onto_ids)) = (ctx.names_at(step, 0), ctx.names_at(step, 1)) else {
        return emit_native_step(ctx, step, "ProjectEdge missing source or target list");
    };
    let (source, u_s) = ctx.select(&source_ids, TargetKind::Edge);
    let (onto, u_o) = ctx.select(&onto_ids, TargetKind::Any);
    let Some(unresolved) = u_s.checked_add(u_o) else {
        return emit_native_step(ctx, step, "unresolved reference count overflow");
    };
    StepOutcome::new(FeatureOperation::Curve(Box::new(CurveFeature::new(
        CurveDefinition::Projection {
            source,
            onto,
            direction: None,
        },
    ))))
    .with_open_layout(step)
    .with_unresolved(step, unresolved, "reference")
}
