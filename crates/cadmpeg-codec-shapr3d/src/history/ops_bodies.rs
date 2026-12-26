// SPDX-License-Identifier: Apache-2.0
//! Body, transform, boolean, pattern, and swept history operation readers:
//! `Align`, `Rotate`, `Loft`, `Boolean`, `Union`, `Subtract`, `Split`,
//! `Revolve`, `Scale`, `LinearPattern`, `Sweep`, `Mirror`, and `ProjectEdge`.

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameValue, InputReference, InputRole, Relation, Subject,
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
use cadmpeg_ir::scalar::{Angle, Length, NonZeroReal};
use cadmpeg_ir::units::UnitVector3;

use crate::loss::Shapr3dLossCode;

use super::dispatch::{emit_native_step, HistoryContext, StepOutcome};
use super::ops_faces::retain_non_unset;
use super::refs::{principal_plane_value, ResolvedRef, TargetKind};
use super::tree::StepNode;
use super::value::{build_frame_value, TypedValue, METRES_TO_MM};

/// Maximum difference between scale factors treated as uniform.
const UNIFORM_SCALE_TOL: f64 = 1e-12;
/// Maximum rounding error when reading an integer pattern count from a float.
const PATTERN_COUNT_TOL: f64 = 1e-6;

/// Reader for `Align` (`n=5`).
pub(crate) fn read_align(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 5 {
        return emit_native_step(
            ctx,
            step,
            &format!("Align has unexpected parameter count {}", step.params.len()),
        );
    }
    let Some(body_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Align missing body name list");
    };
    let (bodies, unresolved) = ctx
        .refs
        .build_set_selection(ctx.names, &body_ids, TargetKind::Body);
    let from = parse_align_frame(ctx.param_literal(step, 1));
    let to = parse_align_frame(ctx.param_literal(step, 2));

    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 1, "align_source_frame", &mut native_options);
    retain_non_unset(ctx, step, 2, "align_target_frame", &mut native_options);
    retain_non_unset(ctx, step, 3, "align_p3", &mut native_options);
    retain_non_unset(ctx, step, 4, "align_p4", &mut native_options);

    let step_item = match (from, to) {
        (Some(from_frame), Some(to_frame)) => TransformStep::FrameToFrame {
            from: Construction::new(Vec::new(), Some(from_frame)),
            to: Construction::new(Vec::new(), Some(to_frame)),
        },
        _ => TransformStep::Native(cadmpeg_core::nonblank_const!("shapr3d:align-derived-frame")),
    };
    let mut outcome = StepOutcome::new(FeatureOperation::TransformBodies(Box::new(
        TransformBodies {
            bodies,
            transformation: Transformation {
                steps: vec![step_item],
                resolved: None,
            },
            mode: Some(TransformMode::Move),
            native_options,
            source_settings: NativeOptions::new(),
        },
    )))
    .with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
        "Align step `{}` keeps derived frame references in native_options",
        step.id
    )));
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Align step `{}` keeps {unresolved} unresolved body reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Rotate` (`n=6` or `n=7`).
pub(crate) fn read_rotate(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if !matches!(step.params.len(), 6 | 7) {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Rotate has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let body_ids = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let face_ids = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let edge_ids = ctx
        .param_literal(step, 2)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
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

    let (axis_sel, axis_unres) =
        ctx.refs
            .build_ordered_selection(ctx.names, &[axis_id], TargetKind::Axis);
    let rotate_step = TransformStep::Rotate {
        axis: Construction::on_pick(Some(Relation::Coincident), axis_sel, None),
        angle: Some(Dimension::Literal(angle)),
    };
    let mut native_options = NativeOptions::new();
    if step.params.len() == 7 {
        retain_non_unset(ctx, step, 6, "rotate_p6", &mut native_options);
    }
    let mode = if copy {
        TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            divisions: None,
        }
    } else {
        TransformMode::Move
    };

    let mut dropped_losses = Vec::new();
    let (operation, mut unresolved) = if body_ids.is_empty() {
        let (faces, u) = ctx
            .refs
            .build_set_selection(ctx.names, &face_ids, TargetKind::Face);
        if !edge_ids.is_empty() {
            retain_non_unset(ctx, step, 2, "rotate_edges", &mut native_options);
            dropped_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
                "Rotate step `{}` drops edge selection retained in native_options",
                step.id
            )));
        }
        (
            FeatureOperation::MoveFaces(Box::new(MoveFaces {
                faces,
                transformation: Transformation {
                    steps: vec![rotate_step],
                    resolved: None,
                },
                native_options,
                source_settings: NativeOptions::new(),
            })),
            u,
        )
    } else {
        let (bodies, u) = ctx
            .refs
            .build_set_selection(ctx.names, &body_ids, TargetKind::Body);
        if !face_ids.is_empty() {
            retain_non_unset(ctx, step, 1, "rotate_faces", &mut native_options);
            dropped_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
                "Rotate step `{}` drops secondary face selection retained in native_options",
                step.id
            )));
        }
        if !edge_ids.is_empty() {
            retain_non_unset(ctx, step, 2, "rotate_edges", &mut native_options);
            dropped_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
                "Rotate step `{}` drops edge selection retained in native_options",
                step.id
            )));
        }
        (
            FeatureOperation::TransformBodies(Box::new(TransformBodies {
                bodies,
                transformation: Transformation {
                    steps: vec![rotate_step],
                    resolved: None,
                },
                mode: Some(mode),
                native_options,
                source_settings: NativeOptions::new(),
            })),
            u,
        )
    };
    unresolved += axis_unres;
    let mut outcome = StepOutcome::new(operation);
    for note in dropped_losses {
        outcome = outcome.with_loss(note);
    }
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Rotate step `{}` keeps {unresolved} unresolved reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Loft` (`n=8`).
pub(crate) fn read_loft(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 8 {
        return emit_native_step(
            ctx,
            step,
            &format!("Loft has unexpected parameter count {}", step.params.len()),
        );
    }
    let Some(profile_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Loft missing profile list");
    };
    let mut unresolved = 0;
    let mut sections = Vec::with_capacity(profile_ids.len());
    for &pid in &profile_ids {
        let (sel, u) = ctx
            .refs
            .build_ordered_selection(ctx.names, &[pid], TargetKind::Any);
        unresolved += u;
        sections.push(Section {
            form: SectionForm::Profile(sel),
            flip: None,
            seam: None,
            condition: None,
            trim_support: None,
            spine_point: None,
        });
    }
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 1, "loft_closed", &mut native_options);
    retain_non_unset(ctx, step, 2, "loft_guides", &mut native_options);
    retain_non_unset(ctx, step, 3, "loft_alignment", &mut native_options);
    retain_non_unset(ctx, step, 4, "loft_start_mode", &mut native_options);
    retain_non_unset(ctx, step, 5, "loft_start_weight", &mut native_options);
    retain_non_unset(ctx, step, 6, "loft_end_mode", &mut native_options);
    retain_non_unset(ctx, step, 7, "loft_end_weight", &mut native_options);

    let mut outcome = StepOutcome::new(FeatureOperation::Loft(Box::new(Loft {
        start: None,
        sections,
        end: None,
        cross: Vec::new(),
        spine: None,
        guides: Vec::new(),
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: None,
            closed: ctx
                .param_literal(step, 1)
                .and_then(TypedValue::as_bool)
                .map(Dimension::Literal),
            relimit: None,
            smoothing: None,
            merge_tangent_faces: None,
            section_law: None,
        },
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Loft", step.id));
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Loft step `{}` keeps {unresolved} unresolved profile reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Boolean` (`n=7`).
pub(crate) fn read_boolean(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 7 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Boolean has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let (Some(target_ids), Some(tool_ids), Some(mode)) = (
        ctx.param_literal(step, 0)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 1)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 2).and_then(TypedValue::as_int),
    ) else {
        return emit_native_step(ctx, step, "Boolean missing operands or mode");
    };
    let (target, u_t) = ctx
        .refs
        .build_set_selection(ctx.names, &target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx
        .refs
        .build_ordered_selection(ctx.names, &tool_ids, TargetKind::Body);
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 3, "boolean_p3", &mut native_options);
    retain_non_unset(ctx, step, 4, "boolean_p4", &mut native_options);
    retain_non_unset(ctx, step, 5, "boolean_p5", &mut native_options);
    retain_non_unset(ctx, step, 6, "boolean_p6", &mut native_options);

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
        tools,
        op: Some(op),
        tools_after,
        new_component: None,
        native_options,
        source_settings: NativeOptions::new(),
    })));
    if mode_loss {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Boolean step `{}` mode {mode} operation semantics and flag tuple are not established",
            step.id
        )));
    }
    let unresolved = u_t + u_tools;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Boolean step `{}` keeps {unresolved} unresolved body reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Union` (`n=8`).
pub(crate) fn read_union(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 8 {
        return emit_native_step(
            ctx,
            step,
            &format!("Union has unexpected parameter count {}", step.params.len()),
        );
    }
    let mut target_ids = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let mut tool_ids = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let combined = ctx
        .param_literal(step, 6)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    if target_ids.is_empty() && tool_ids.is_empty() {
        if let Some((first, rest)) = combined.split_first() {
            target_ids.push(*first);
            tool_ids.extend_from_slice(rest);
        }
    }
    let (target, u_t) = ctx
        .refs
        .build_set_selection(ctx.names, &target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx
        .refs
        .build_ordered_selection(ctx.names, &tool_ids, TargetKind::Body);
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 2, "union_p2", &mut native_options);
    retain_non_unset(ctx, step, 3, "union_p3", &mut native_options);
    retain_non_unset(ctx, step, 4, "union_p4", &mut native_options);
    retain_non_unset(ctx, step, 5, "union_p5", &mut native_options);
    retain_non_unset(ctx, step, 7, "union_p7", &mut native_options);

    let mut outcome = StepOutcome::new(FeatureOperation::Combine(Box::new(Combine {
        target: (!target_ids.is_empty()).then_some(target),
        tools,
        op: Some(BooleanOp::Join),
        tools_after: Some(ToolDisposition::Consumed),
        new_component: None,
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Union", step.id));
    let unresolved = u_t + u_tools;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Union step `{}` keeps {unresolved} unresolved body reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Subtract` (`n=6`).
pub(crate) fn read_subtract(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 6 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Subtract has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let (Some(target_ids), Some(tool_ids)) = (
        ctx.param_literal(step, 0)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 1)
            .and_then(TypedValue::as_name_list),
    ) else {
        return emit_native_step(ctx, step, "Subtract missing target or tool list");
    };
    let (target, u_t) = ctx
        .refs
        .build_set_selection(ctx.names, &target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx
        .refs
        .build_ordered_selection(ctx.names, &tool_ids, TargetKind::Body);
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
    let mut outcome = StepOutcome::new(FeatureOperation::Combine(Box::new(Combine {
        target: (!target_ids.is_empty()).then_some(target),
        tools,
        op: Some(BooleanOp::Cut),
        tools_after: Some(ToolDisposition::Consumed),
        new_component: None,
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Subtract", step.id));
    let unresolved = u_t + u_tools;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Subtract step `{}` keeps {unresolved} unresolved body reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Split` (`n=3`).
pub(crate) fn read_split(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 3 {
        return emit_native_step(
            ctx,
            step,
            &format!("Split has unexpected parameter count {}", step.params.len()),
        );
    }
    let (Some(target_ids), Some(tool_ids)) = (
        ctx.param_literal(step, 0)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 1)
            .and_then(TypedValue::as_name_list),
    ) else {
        return emit_native_step(ctx, step, "Split missing target or tool list");
    };
    let (targets, u_t) = ctx
        .refs
        .build_set_selection(ctx.names, &target_ids, TargetKind::Body);
    let (tools, u_tools) = ctx
        .refs
        .build_set_selection(ctx.names, &tool_ids, TargetKind::Any);
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 2, "split_keep_tools", &mut native_options);
    let mut outcome = StepOutcome::new(FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: (!target_ids.is_empty()).then_some(targets),
            tools: SplitTool::Geometry {
                tools,
                extend: None,
            },
            method: None,
            kept: None,
        },
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Split", step.id));
    let unresolved = u_t + u_tools;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Split step `{}` keeps {unresolved} unresolved reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Revolve` (`n=4`).
pub(crate) fn read_revolve(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 4 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Revolve has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let (Some(profile_ids), Some(axis_id), Some(angle_rad)) = (
        ctx.param_literal(step, 0)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 1).and_then(TypedValue::as_name_id),
        ctx.param_literal(step, 2)
            .and_then(TypedValue::as_angle_rad),
    ) else {
        return emit_native_step(ctx, step, "Revolve missing profile, axis, or angle");
    };
    let (profile, u_p) = ctx
        .refs
        .build_ordered_selection(ctx.names, &profile_ids, TargetKind::Any);
    let (axis_sel, u_a) = ctx
        .refs
        .build_ordered_selection(ctx.names, &[axis_id], TargetKind::Axis);
    let mut native_options = NativeOptions::new();
    retain_non_unset(ctx, step, 3, "revolve_offset", &mut native_options);
    let span = Angle::new(angle_rad).map(|a| Span::one_side(Limit::Amount(Dimension::Literal(a))));
    let mut outcome = StepOutcome::new(FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops: None,
        axis: Some(Construction::on_pick(
            Some(Relation::Coincident),
            axis_sel,
            None,
        )),
        span,
        fit: None,
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Revolve", step.id));
    let unresolved = u_p + u_a;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Revolve step `{}` keeps {unresolved} unresolved reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Scale` (`n=9`).
pub(crate) fn read_scale(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 9 {
        return emit_native_step(
            ctx,
            step,
            &format!("Scale has unexpected parameter count {}", step.params.len()),
        );
    }
    let body_ids = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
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
            extra_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
                "Scale step `{}` uniform flag disagrees with per-axis factors",
                step.id
            )));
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
        retain_non_unset(ctx, step, 4, "scale_factor_x", &mut native_options);
        retain_non_unset(ctx, step, 5, "scale_factor_y", &mut native_options);
        retain_non_unset(ctx, step, 6, "scale_factor_z", &mut native_options);
        extra_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Scale step `{}` carries zero or invalid scale factor(s) retained in native_options",
            step.id
        )));
    }
    let (bodies, unresolved) = ctx
        .refs
        .build_set_selection(ctx.names, &body_ids, TargetKind::Body);
    retain_non_unset(ctx, step, 1, "scale_faces", &mut native_options);
    retain_non_unset(ctx, step, 2, "scale_edges", &mut native_options);
    retain_non_unset(ctx, step, 3, "scale_center_frame", &mut native_options);
    let mode = if copy {
        TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            divisions: None,
        }
    } else {
        TransformMode::Move
    };
    let mut outcome = StepOutcome::new(FeatureOperation::TransformBodies(Box::new(
        TransformBodies {
            bodies,
            transformation: Transformation {
                steps: vec![TransformStep::Scale {
                    center: Some(Locus::Centroid),
                    factors,
                }],
                resolved: None,
            },
            mode: Some(mode),
            native_options,
            source_settings: NativeOptions::new(),
        },
    )))
    .with_loss(low_sample_loss("Scale", step.id));
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Scale step `{}` keeps {unresolved} unresolved body reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `LinearPattern` (`n=15`).
pub(crate) fn read_linear_pattern(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 15 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "LinearPattern has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let body_ids = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let face_ids = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let mut active_runs = Vec::new();
    let mut skipped_axes = Vec::new();
    for axis_idx in 0..3 {
        let base = 3 + axis_idx * 4;
        let raw_dir = ctx.param_literal(step, base);
        let raw_count = ctx.param_literal(step, base + 2);
        let raw_spacing = ctx.param_literal(step, base + 3);
        let dir = raw_dir
            .and_then(TypedValue::as_map)
            .and_then(|map| map.get("coordinates"))
            .and_then(TypedValue::as_vec3)
            .and_then(|v| UnitVector3::normalized(v.into()));
        let count = raw_count.and_then(TypedValue::as_real).and_then(|v| {
            let rounded = v.round();
            if (v - rounded).abs() <= PATTERN_COUNT_TOL {
                f64_to_u32_exact(rounded).filter(|&c| c >= 1)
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
        1 => PatternLayout::Linear(LinearLayout {
            first: active_runs.remove(0),
            second: None,
            seed_only: None,
        }),
        2 => {
            let second = active_runs.remove(1);
            let first = active_runs.remove(0);
            PatternLayout::Linear(LinearLayout {
                first,
                second: Some(second),
                seed_only: None,
            })
        }
        3 => {
            let third = active_runs.remove(2);
            let second = active_runs.remove(1);
            let first = active_runs.remove(0);
            PatternLayout::Composite(vec![
                CompositeStage::Linear(LinearLayout {
                    first,
                    second: Some(second),
                    seed_only: None,
                }),
                CompositeStage::Linear(LinearLayout {
                    first: third,
                    second: None,
                    seed_only: None,
                }),
            ])
        }
        _ => return emit_native_step(ctx, step, "LinearPattern has no active axis run"),
    };
    let mut native_options = NativeOptions::new();
    let mut extra_losses = Vec::new();
    let (seeds, unresolved) = if body_ids.is_empty() {
        let (faces, u) = ctx
            .refs
            .build_set_selection(ctx.names, &face_ids, TargetKind::Face);
        (PatternSeeds::Faces(faces), u)
    } else {
        if !face_ids.is_empty() {
            retain_non_unset(ctx, step, 1, "pattern_faces", &mut native_options);
            extra_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
                "LinearPattern step `{}` drops secondary face selection retained in native_options",
                step.id
            )));
        }
        let (bodies, u) = ctx
            .refs
            .build_set_selection(ctx.names, &body_ids, TargetKind::Body);
        (PatternSeeds::Bodies { bodies, join: None }, u)
    };
    for axis_idx in skipped_axes {
        let base = 3 + axis_idx * 4;
        retain_non_unset(
            ctx,
            step,
            base,
            &format!("pattern_axis{axis_idx}_dir"),
            &mut native_options,
        );
        retain_non_unset(
            ctx,
            step,
            base + 2,
            &format!("pattern_axis{axis_idx}_count"),
            &mut native_options,
        );
        retain_non_unset(
            ctx,
            step,
            base + 3,
            &format!("pattern_axis{axis_idx}_spacing"),
            &mut native_options,
        );
        extra_losses.push(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "LinearPattern step `{}` skips axis {axis_idx} with invalid direction, count, or spacing",
            step.id
        )));
    }
    retain_non_unset(ctx, step, 2, "pattern_center", &mut native_options);
    let mut outcome = StepOutcome::new(FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("LinearPattern", step.id));
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "LinearPattern step `{}` keeps {unresolved} unresolved seed reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Sweep` (`n=2`).
pub(crate) fn read_sweep(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 2 {
        return emit_native_step(
            ctx,
            step,
            &format!("Sweep has unexpected parameter count {}", step.params.len()),
        );
    }
    let (Some(profile_ids), Some(path_ids)) = (
        ctx.param_literal(step, 0)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 1)
            .and_then(TypedValue::as_name_list),
    ) else {
        return emit_native_step(ctx, step, "Sweep missing profile or path list");
    };
    let (profile, u_p) = ctx
        .refs
        .build_ordered_selection(ctx.names, &profile_ids, TargetKind::Any);
    let (path, u_path) = ctx
        .refs
        .build_ordered_selection(ctx.names, &path_ids, TargetKind::Edge);
    let mut outcome = StepOutcome::new(FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Profile(profile),
        path,
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling: None,
        },
        guides: Vec::new(),
        extent: None,
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Sweep", step.id));
    let unresolved = u_p + u_path;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Sweep step `{}` keeps {unresolved} unresolved reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Mirror` (`n=5`).
pub(crate) fn read_mirror(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 5 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Mirror has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let body_ids = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let face_ids = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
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
    let (plane_sel, u_plane) =
        ctx.refs
            .build_ordered_selection(ctx.names, &[plane_id], TargetKind::Plane);
    let plane_input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(plane_sel)),
        value: None,
        reversed: None,
    };
    let mut native_options = NativeOptions::new();
    let mut dropped_faces = false;
    let (seeds, u_seeds) = if body_ids.is_empty() {
        let (faces, u) = ctx
            .refs
            .build_set_selection(ctx.names, &face_ids, TargetKind::Face);
        (PatternSeeds::Faces(faces), u)
    } else {
        if !face_ids.is_empty() {
            retain_non_unset(ctx, step, 1, "mirror_faces", &mut native_options);
            dropped_faces = true;
        }
        let (bodies, u) = ctx
            .refs
            .build_set_selection(ctx.names, &body_ids, TargetKind::Body);
        (PatternSeeds::Bodies { bodies, join: None }, u)
    };
    retain_non_unset(ctx, step, 3, "mirror_keep_original", &mut native_options);
    retain_non_unset(ctx, step, 4, "mirror_p4", &mut native_options);
    let mut outcome = StepOutcome::new(FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout: PatternLayout::Mirror(MirrorLayout {
            plane: Construction::new(vec![plane_input], resolved_plane),
            stitch_tolerance: None,
        }),
        instances: PatternInstances::Implicit(Vec::new()),
        native_options,
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("Mirror", step.id));
    if dropped_faces {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Mirror step `{}` drops secondary face selection retained in native_options",
            step.id
        )));
    }
    let unresolved = u_plane + u_seeds;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Mirror step `{}` keeps {unresolved} unresolved reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `ProjectEdge` (`n=2`).
pub(crate) fn read_project_edge(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 2 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "ProjectEdge has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let (Some(source_ids), Some(onto_ids)) = (
        ctx.param_literal(step, 0)
            .and_then(TypedValue::as_name_list),
        ctx.param_literal(step, 1)
            .and_then(TypedValue::as_name_list),
    ) else {
        return emit_native_step(ctx, step, "ProjectEdge missing source or target list");
    };
    let (source, u_s) = ctx
        .refs
        .build_set_selection(ctx.names, &source_ids, TargetKind::Edge);
    let (onto, u_o) = ctx
        .refs
        .build_set_selection(ctx.names, &onto_ids, TargetKind::Any);
    let mut outcome = StepOutcome::new(FeatureOperation::Curve(Box::new(CurveFeature {
        definition: CurveDefinition::Projection {
            source,
            onto,
            direction: None,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
    .with_loss(low_sample_loss("ProjectEdge", step.id));
    let unresolved = u_s + u_o;
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "ProjectEdge step `{}` keeps {unresolved} unresolved reference(s)",
            step.id
        )));
    }
    outcome
}

fn parse_align_frame(value: Option<&TypedValue>) -> Option<FrameValue> {
    let map = value?.as_map()?;
    let origin = map
        .get("center")
        .and_then(TypedValue::as_map)
        .and_then(|c| c.get("position"))
        .and_then(TypedValue::as_vec3)?;
    let normal = map
        .get("axis")
        .and_then(TypedValue::as_map)
        .and_then(|a| a.get("coordinates"))
        .and_then(TypedValue::as_vec3)?;
    let ref_dir = map
        .get("referenceDirection")
        .and_then(TypedValue::as_map)
        .and_then(|r| r.get("coordinates"))
        .and_then(TypedValue::as_vec3)?;
    build_frame_value(origin, normal, ref_dir)
}

fn f64_to_u32_exact(value: f64) -> Option<u32> {
    if !value.is_finite() || value < 0.0 || value > f64::from(u32::MAX) {
        return None;
    }
    if value == 0.0 {
        return Some(0);
    }
    let bits = value.to_bits();
    let exp = i32::try_from((bits >> 52) & 0x7ff).ok()? - 1023;
    if !(0..32).contains(&exp) {
        return None;
    }
    let mantissa = (bits & ((1_u64 << 52) - 1)) | (1_u64 << 52);
    let shift = u32::try_from(52 - exp).ok()?;
    if mantissa & ((1_u64 << shift) - 1) != 0 {
        return None;
    }
    u32::try_from(mantissa >> shift).ok()
}

fn low_sample_loss(op: &str, step_id: i64) -> cadmpeg_ir::report::loss::LossNote {
    Shapr3dLossCode::HistoryOptionPartial.note(format!(
        "{op} step `{step_id}` parameter layout and option semantics are not established"
    ))
}
