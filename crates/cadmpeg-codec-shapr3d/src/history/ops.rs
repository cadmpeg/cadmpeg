// SPDX-License-Identifier: Apache-2.0
//! Core typed operation readers: `MaterializeSketchPlane`, `Extrude`,
//! `MaterializeImportedBodies`, `Delete`, and `Transform`.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ops::body::{
    DeleteBodies, DeleteFaces, MoveFaces, Retention, TransformBodies, TransformMode, TransformStep,
    Transformation,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, NativeOptions, SolidOutput,
    SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::scalar::{Angle, Length};

use crate::loss::Shapr3dLossCode;
use crate::names::HistoryNameTable;

use super::dispatch::{emit_native_step, HistoryContext, StepOutcome};
use super::expr::{bind_length_param, LengthBind};
use super::ids::{sketch_id_for_controller, step_feature_id};
use super::refs::{ResolvedRef, TargetKind};
use super::tree::StepNode;
use super::value::{insert_native_option, parse_frame_map, TypedValue, METRES_TO_MM};

/// Reader for `MaterializeSketchPlane` (3- and 4-parameter layouts).
pub(crate) fn read_sketch_plane(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(sketch_id_raw) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_sketch_id)
    else {
        return emit_native_step(ctx, step, "MaterializeSketchPlane missing SketchID");
    };
    let sketch_id = sketch_id_for_controller(sketch_id_raw);
    let mut outcome = StepOutcome::new(FeatureOperation::Sketch(sketch_id));
    if let Some(support) = ctx.param_literal(step, 1) {
        if let Some(name_id) = support.as_name_id() {
            if matches!(
                ctx.refs.resolve_name(ctx.names, name_id, TargetKind::Plane),
                ResolvedRef::Unresolved { .. }
            ) {
                outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(
                    format!(
                        "MaterializeSketchPlane step `{}` keeps unresolved support plane reference {name_id}",
                        step.id
                    ),
                ));
            }
        }
    }
    outcome
}

/// Reader for `Extrude` (JSON `n=8/10` and `MessagePack` `n=14/15` layouts).
pub(crate) fn read_extrude(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(profile_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Extrude missing profile name list");
    };
    let Some(&p1_node_id) = step.params.get(1) else {
        return emit_native_step(ctx, step, "Extrude missing distance parameter");
    };

    let feature_id = step_feature_id(step.id);
    let mut extra_params = Vec::new();
    let mut extra_losses = Vec::new();
    let bind = LengthBind {
        tree: ctx.tree,
        params_by_name: &ctx.params_by_name,
        values_by_name: &ctx.vars.values_by_name,
        scope_id: &ctx.scope_id,
        owner: &feature_id,
    };
    let Some((distance_dim, distance_m)) = bind_length_param(
        &bind,
        p1_node_id,
        "distance",
        &mut extra_params,
        &mut extra_losses,
    ) else {
        return emit_native_step(ctx, step, "Extrude distance parameter is unreadable");
    };
    let mut start_offset_dim = None;
    let extent_mode = ctx
        .param_literal(step, 10)
        .and_then(TypedValue::as_int)
        .unwrap_or(0);
    if extent_mode == 1 {
        if let Some(&p11_node_id) = step.params.get(11) {
            let mut offset_params = Vec::new();
            let offset = bind_length_param(
                &bind,
                p11_node_id,
                "start_offset",
                &mut offset_params,
                &mut extra_losses,
            );
            extra_params.extend(offset_params);
            if let Some((offset_dim, _)) = offset {
                start_offset_dim = Some(offset_dim);
            }
        }
    }
    ctx.push_extra_params(extra_params);

    let (profile, unresolved_profile) =
        ctx.refs
            .build_ordered_selection(ctx.names, &profile_ids, TargetKind::Any);
    let has_inner_loops = profile_has_inner_loops(&profile_ids, ctx.names);
    if unresolved_profile > 0 {
        extra_losses.push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Extrude step `{}` keeps {unresolved_profile} unresolved profile reference(s)",
            step.id
        )));
    }

    let mut direction = Some(ExtrudeDirection::ProfileNormal {
        reversed: Some(Dimension::Literal(false)),
    });
    let mut span = Some(Span::one_side(Limit::Amount(distance_dim.clone())));

    let symmetric = ctx
        .param_literal(step, 9)
        .and_then(TypedValue::as_int)
        .unwrap_or(0)
        == 1;

    let mut origin = None;
    let mut native_options = NativeOptions::new();

    if symmetric {
        let sym_dim = match (distance_dim.clone(), distance_m) {
            (Dimension::Literal(len), Some(d_m)) if d_m < 0.0 => {
                extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                    "Extrude step `{}` symmetric negative distance normalized to positive per-side span",
                    step.id
                )));
                Length::new(-len.get()).map_or(distance_dim.clone(), Dimension::Literal)
            }
            (Dimension::Parameter(pid), Some(d_m)) if d_m < 0.0 => {
                extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                    "Extrude step `{}` symmetric negative parameter distance negated using its cached sign",
                    step.id
                )));
                Dimension::Negated(pid)
            }
            _ => distance_dim.clone(),
        };
        span = Some(Span::symmetric(sym_dim, SymmetricMeasure::PerSide));
        extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
            "Extrude step `{}` symmetric distance measure (per-side vs total) is not established",
            step.id
        )));
    }

    let mut resolved_to_geometry = false;
    if extent_mode == 1 {
        if let Some(offset_dim) = start_offset_dim {
            origin = Some(ExtrudeOrigin::Offset(offset_dim));
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` start offset mapped from p[11]",
                step.id
            )));
        }
    } else if extent_mode == 2 {
        if let Some(&p11_node_id) = step.params.get(11) {
            if let Some(p11_m) = ctx
                .tree
                .literal(p11_node_id)
                .and_then(TypedValue::as_length_m)
            {
                if p11_m.abs() > 0.0 {
                    if let Some(len) = Length::new(p11_m * METRES_TO_MM) {
                        insert_native_option(
                            &mut native_options,
                            "to_face_offset",
                            NativeOption::Length(Dimension::Literal(len)),
                        );
                        extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(
                            format!(
                                "Extrude step `{}` extent mode 2 carries non-zero p[11] offset",
                                step.id
                            ),
                        ));
                    }
                }
            }
        }
        if let Some(to_face_id) = ctx.param_literal(step, 12).and_then(TypedValue::as_name_id) {
            let (target, unresolved_to_face) =
                ctx.refs
                    .build_set_selection(ctx.names, &[to_face_id], TargetKind::Face);
            span = Some(Span::one_side(Limit::ToGeometry {
                target,
                offset: None,
                extend: None,
                far: None,
            }));
            resolved_to_geometry = true;
            if unresolved_to_face > 0 {
                extra_losses.push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                    "Extrude step `{}` keeps unresolved to-face target {to_face_id}",
                    step.id
                )));
            }
        } else {
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` extent mode 2 lacks a readable target face reference in p[12]",
                step.id
            )));
        }
    } else if extent_mode != 0 {
        insert_native_option(
            &mut native_options,
            "extrude_extent_mode",
            NativeOption::Integer(Dimension::Literal(extent_mode)),
        );
        extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
            "Extrude step `{}` extent mode {extent_mode} meaning is not established",
            step.id
        )));
    }

    if !symmetric && !resolved_to_geometry {
        if let Some(d_m) = distance_m {
            if d_m < 0.0 {
                match distance_dim {
                    Dimension::Literal(_) => {
                        if let Some(pos_mm) = Length::new(-d_m * METRES_TO_MM) {
                            direction = Some(ExtrudeDirection::ProfileNormal {
                                reversed: Some(Dimension::Literal(true)),
                            });
                            span = Some(Span::one_side(Limit::Amount(Dimension::Literal(pos_mm))));
                        }
                    }
                    Dimension::Parameter(pid) => {
                        direction = Some(ExtrudeDirection::ProfileNormal {
                            reversed: Some(Dimension::Literal(true)),
                        });
                        span = Some(Span::one_side(Limit::Amount(Dimension::Negated(pid))));
                        extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(
                            format!(
                                "Extrude step `{}` reverses direction from cached negative parameter value",
                                step.id
                            ),
                        ));
                    }
                    Dimension::Negated(_) => {}
                }
            }
        }
    }

    let draft = ctx
        .param_literal(step, 2)
        .and_then(TypedValue::as_angle_rad)
        .and_then(Angle::new)
        .and_then(|angle| {
            ExtrudeDraft::for_span(
                span.as_ref(),
                Some(Dimension::Literal(angle)),
                None,
                false,
                None,
                None,
            )
        });

    let mode = ctx
        .param_literal(step, 5)
        .and_then(TypedValue::as_int)
        .unwrap_or(0);
    let target_ids = ctx
        .param_literal(step, 6)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();

    let boolean = match mode {
        0 => {
            if !target_ids.is_empty() {
                insert_native_option(
                    &mut native_options,
                    "context_targets",
                    NativeOption::List(
                        target_ids
                            .iter()
                            .map(|id| NativeOption::text(format!("name:{id}")))
                            .collect(),
                    ),
                );
            }
            Some(Boolean::NewBody)
        }
        1 => {
            let (targets, unresolved_targets) = resolve_targets(ctx, &target_ids);
            if unresolved_targets > 0 {
                extra_losses.push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                    "Extrude step `{}` keeps {unresolved_targets} unresolved boolean target reference(s)",
                    step.id
                )));
            }
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                targets,
            })
        }
        3 => {
            let (targets, unresolved_targets) = resolve_targets(ctx, &target_ids);
            if unresolved_targets > 0 {
                extra_losses.push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                    "Extrude step `{}` keeps {unresolved_targets} unresolved boolean target reference(s)",
                    step.id
                )));
            }
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` boolean mode 3 mapped to cut",
                step.id
            )));
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                targets,
            })
        }
        other => {
            insert_native_option(
                &mut native_options,
                "boolean_mode",
                NativeOption::Integer(Dimension::Literal(other)),
            );
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` boolean mode {other} meaning is not established",
                step.id
            )));
            None
        }
    };

    if let Some(p3) = ctx.param_literal(step, 3).and_then(TypedValue::as_list) {
        if !p3.is_empty() {
            if let Some(opt) = ctx
                .param_literal(step, 3)
                .and_then(TypedValue::to_native_option)
            {
                insert_native_option(&mut native_options, "p3", opt);
                extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                    "Extrude step `{}` carries non-empty context body list p[3]",
                    step.id
                )));
            }
        }
    }
    if let Some(p4) = ctx.param_literal(step, 4).and_then(TypedValue::as_int) {
        if p4 != 0 {
            insert_native_option(
                &mut native_options,
                "p4",
                NativeOption::Integer(Dimension::Literal(p4)),
            );
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` carries non-zero flag p[4]={p4}",
                step.id
            )));
        }
    }
    if let Some(p13) = ctx
        .param_literal(step, 13)
        .and_then(TypedValue::as_length_m)
    {
        if p13.abs() > 0.0 {
            if let Some(len) = Length::new(p13 * METRES_TO_MM) {
                insert_native_option(
                    &mut native_options,
                    "p13",
                    NativeOption::Length(Dimension::Literal(len)),
                );
                extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                    "Extrude step `{}` carries non-zero length p[13]",
                    step.id
                )));
            }
        }
    }
    if let Some(p14) = ctx.param_literal(step, 14) {
        if !p14.is_unset() {
            if let Some(opt) = p14.to_native_option() {
                insert_native_option(&mut native_options, "p14", opt);
                extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                    "Extrude step `{}` carries non-unset parameter p[14]",
                    step.id
                )));
            }
        }
    }

    let extrude = Extrude {
        profile,
        loops: has_inner_loops.then_some(LoopNesting::Alternate),
        direction,
        origin,
        span,
        draft,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean,
        },
        native_options,
        source_settings: NativeOptions::new(),
    };

    let mut outcome =
        StepOutcome::new(FeatureOperation::Extrude(Box::new(extrude))).with_feature_id(feature_id);
    outcome.extra_losses = extra_losses;
    outcome
}

/// Reader for `MaterializeImportedBodies` (`p[0]` = `List<ImportedBodyID>`).
pub(crate) fn read_imported_bodies(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(imported_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_imported_body_list)
    else {
        return emit_native_step(
            ctx,
            step,
            "MaterializeImportedBodies missing ImportedBodyID list",
        );
    };
    let mut native_options = NativeOptions::new();
    insert_native_option(
        &mut native_options,
        "imported_body_ids",
        NativeOption::List(
            imported_ids
                .iter()
                .map(|id| NativeOption::text(format!("import:{id}")))
                .collect(),
        ),
    );
    let bodies = ctx
        .imported_body_outputs(&imported_ids)
        .filter(|list| !list.is_empty());
    if let Some(removed) = ctx.removed_imported_body_ids(&imported_ids) {
        if !removed.is_empty() {
            insert_native_option(
                &mut native_options,
                "removed_imported_body_ids",
                NativeOption::List(
                    removed
                        .into_iter()
                        .map(|id| NativeOption::text(format!("import:{id}")))
                        .collect(),
                ),
            );
        }
    }
    StepOutcome::new(FeatureOperation::Stored {
        bodies,
        tessellations: Vec::new(),
        origin: StoredOrigin::Imported {},
        native_options,
        source_settings: NativeOptions::new(),
    })
}

/// Reader for `Delete` (`p[0]` = `List<NameID>`).
pub(crate) fn read_delete(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(target_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Delete missing target name list");
    };
    if target_ids.is_empty() {
        return emit_native_step(ctx, step, "Delete has empty target list");
    }

    let mut body_ids = Vec::new();
    let mut face_ids = Vec::new();
    let mut other_count = 0usize;
    for &raw_id in &target_ids {
        match classify_delete_target(ctx, raw_id) {
            DeleteTargetKind::Body => body_ids.push(raw_id),
            DeleteTargetKind::Face => face_ids.push(raw_id),
            DeleteTargetKind::Other => other_count += 1,
        }
    }

    if !body_ids.is_empty() && face_ids.is_empty() && other_count == 0 {
        let (bodies, unresolved) =
            ctx.refs
                .build_set_selection(ctx.names, &body_ids, TargetKind::Body);
        let mut outcome =
            StepOutcome::new(FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
                bodies,
                retain: Some(Retention::DeleteSelected),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })));
        if unresolved > 0 {
            outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                "Delete step `{}` keeps {unresolved} unresolved body target reference(s)",
                step.id
            )));
        }
        return outcome;
    }
    if !face_ids.is_empty() && body_ids.is_empty() && other_count == 0 {
        let (faces, unresolved) =
            ctx.refs
                .build_set_selection(ctx.names, &face_ids, TargetKind::Face);
        let mut outcome = StepOutcome::new(FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
            faces,
            heal: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
        .with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Delete step `{}` face-delete mapping and face-healing behavior are not established",
            step.id
        )));
        if unresolved > 0 {
            outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                "Delete step `{}` keeps {unresolved} unresolved face target reference(s)",
                step.id
            )));
        }
        return outcome;
    }

    emit_native_step(ctx, step, "Delete targets mix body, face, or edge kinds")
}

/// Reader for `Transform` (`n=6`: bodies, faces, edges, start frame, end frame, copy).
pub(crate) fn read_transform(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let bodies = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let faces = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let edges = ctx
        .param_literal(step, 2)
        .and_then(TypedValue::as_name_list)
        .unwrap_or_default();
    let copy = ctx
        .param_literal(step, 5)
        .and_then(TypedValue::as_bool)
        .unwrap_or(false);

    let start_map = ctx.param_literal(step, 3).and_then(TypedValue::as_map);
    let end_map = ctx.param_literal(step, 4).and_then(TypedValue::as_map);
    let start_frame = start_map.and_then(parse_frame_map);
    let end_frame = end_map.and_then(parse_frame_map);

    let mut native_options = NativeOptions::new();
    let mut losses = Vec::new();
    let steps = match (start_frame, end_frame) {
        (Some(from), Some(to)) => vec![TransformStep::FrameToFrame {
            from: Construction::new(Vec::new(), Some(from)),
            to: Construction::new(Vec::new(), Some(to)),
        }],
        (None, Some(to)) if is_translation_only_delta(start_map, end_map) => {
            let p = to.origin.get();
            let delta = [
                Length::new(p.x).map(Dimension::Literal),
                Length::new(p.y).map(Dimension::Literal),
                Length::new(p.z).map(Dimension::Literal),
            ];
            if let Some(opt) = ctx
                .param_literal(step, 3)
                .and_then(TypedValue::to_native_option)
            {
                insert_native_option(&mut native_options, "start_frame", opt);
            }
            losses.push(Shapr3dLossCode::HistoryTransformPartial.note(format!(
                "Transform step `{}` maps relative center.type=12 translation delta to Components",
                step.id
            )));
            vec![TransformStep::Components { frame: None, delta }]
        }
        _ => {
            if let Some(opt) = ctx
                .param_literal(step, 3)
                .and_then(TypedValue::to_native_option)
            {
                insert_native_option(&mut native_options, "start_frame", opt);
            }
            if let Some(opt) = ctx
                .param_literal(step, 4)
                .and_then(TypedValue::to_native_option)
            {
                insert_native_option(&mut native_options, "end_frame", opt);
            }
            losses.push(Shapr3dLossCode::HistoryTransformPartial.note(format!(
                "Transform step `{}` uses symbolic frame center or partial axes",
                step.id
            )));
            vec![TransformStep::Native(cadmpeg_core::nonblank_const!(
                "frame_to_frame"
            ))]
        }
    };
    let transformation = Transformation {
        steps,
        resolved: None,
    };

    if !bodies.is_empty() && faces.is_empty() && edges.is_empty() {
        let (body_sel, unresolved) =
            ctx.refs
                .build_set_selection(ctx.names, &bodies, TargetKind::Body);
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
                bodies: body_sel,
                transformation,
                mode: Some(mode),
                native_options,
                source_settings: NativeOptions::new(),
            },
        )));
        outcome.extra_losses = losses;
        if unresolved > 0 {
            outcome
                .extra_losses
                .push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                    "Transform step `{}` keeps {unresolved} unresolved body reference(s)",
                    step.id
                )));
        }
        return outcome;
    }

    if !faces.is_empty() && bodies.is_empty() && edges.is_empty() && !copy {
        let (face_sel, unresolved) =
            ctx.refs
                .build_set_selection(ctx.names, &faces, TargetKind::Face);
        let mut outcome = StepOutcome::new(FeatureOperation::MoveFaces(Box::new(MoveFaces {
            faces: face_sel,
            transformation,
            native_options,
            source_settings: NativeOptions::new(),
        })));
        outcome.extra_losses = losses;
        if unresolved > 0 {
            outcome
                .extra_losses
                .push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                    "Transform step `{}` keeps {unresolved} unresolved face reference(s)",
                    step.id
                )));
        }
        return outcome;
    }

    let reason = if !faces.is_empty() && bodies.is_empty() && edges.is_empty() && copy {
        "Transform face copy is not mapped to a typed operation"
    } else {
        "Transform targets edges or mixes entity kinds"
    };
    emit_native_step(ctx, step, reason)
}

fn profile_has_inner_loops(profile_ids: &[u64], names: &HistoryNameTable) -> bool {
    for &raw_id in profile_ids {
        let Ok(id) = i64::try_from(raw_id) else {
            continue;
        };
        let unwrapped = names.unwrap_wrappers(id);
        if let Some(record) = names.get(unwrapped) {
            if record.kind == 3
                && record
                    .data
                    .get("finsOfInnerLoops")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|holes| !holes.is_empty())
            {
                return true;
            }
        }
    }
    false
}

fn resolve_targets(ctx: &HistoryContext<'_>, target_ids: &[u64]) -> (Option<Targets>, usize) {
    if target_ids.is_empty() {
        return (None, 0);
    }
    let (sel, unresolved): (SetSelection, usize) =
        ctx.refs
            .build_set_selection(ctx.names, target_ids, TargetKind::Body);
    (Some(Targets::Selected(sel)), unresolved)
}

enum DeleteTargetKind {
    Body,
    Face,
    Other,
}

fn classify_delete_target(ctx: &HistoryContext<'_>, raw_id: u64) -> DeleteTargetKind {
    if let ResolvedRef::Entities(items) = ctx.refs.resolve_name(ctx.names, raw_id, TargetKind::Any)
    {
        if let [single] = items.as_slice() {
            return match single {
                EntityRef::Body(_) => DeleteTargetKind::Body,
                EntityRef::Face(_) => DeleteTargetKind::Face,
                _ => DeleteTargetKind::Other,
            };
        }
    }
    let Ok(id) = i64::try_from(raw_id) else {
        return DeleteTargetKind::Other;
    };
    let unwrapped = ctx.names.unwrap_wrappers(id);
    let Some(record) = ctx.names.get(unwrapped) else {
        return DeleteTargetKind::Other;
    };
    match record.kind {
        5 | 8 => DeleteTargetKind::Body,
        6 | 9 => DeleteTargetKind::Face,
        0 | 1 => match record
            .data
            .get("qualifier")
            .and_then(serde_json::Value::as_i64)
        {
            Some(4) => DeleteTargetKind::Body,
            Some(0..=2) => DeleteTargetKind::Face,
            _ => DeleteTargetKind::Other,
        },
        11 => {
            if record
                .data
                .get("identifier")
                .is_none_or(serde_json::Value::is_null)
            {
                DeleteTargetKind::Body
            } else {
                DeleteTargetKind::Other
            }
        }
        _ => DeleteTargetKind::Other,
    }
}

fn is_translation_only_delta(
    start_map: Option<&BTreeMap<String, TypedValue>>,
    end_map: Option<&BTreeMap<String, TypedValue>>,
) -> bool {
    let (Some(start), Some(end)) = (start_map, end_map) else {
        return false;
    };
    let start_type = start
        .get("center")
        .and_then(TypedValue::as_map)
        .and_then(|c| c.get("type"))
        .and_then(TypedValue::as_int);
    if start_type != Some(12) {
        return false;
    }
    let start_axis = start
        .get("axis")
        .and_then(TypedValue::as_map)
        .and_then(|a| a.get("coordinates"))
        .and_then(TypedValue::as_vec3);
    let end_axis = end
        .get("axis")
        .and_then(TypedValue::as_map)
        .and_then(|a| a.get("coordinates"))
        .and_then(TypedValue::as_vec3);
    let start_ref = start
        .get("referenceDirection")
        .and_then(TypedValue::as_map)
        .and_then(|r| r.get("coordinates"))
        .and_then(TypedValue::as_vec3);
    let end_ref = end
        .get("referenceDirection")
        .and_then(TypedValue::as_map)
        .and_then(|r| r.get("coordinates"))
        .and_then(TypedValue::as_vec3);
    matches!((start_axis, end_axis, start_ref, end_ref), (Some(sa), Some(ea), Some(sr), Some(er)) if sa == ea && sr == er)
}
