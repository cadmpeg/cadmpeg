// SPDX-License-Identifier: Apache-2.0
//! Core typed operation readers: `MaterializeSketchPlane`, `Extrude`,
//! `MaterializeImportedBodies`, `Delete`, and `Transform`.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::names::{CodecId, NativeName, NativeNameValue};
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
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::scalar::{Angle, Length};

use crate::loss::Shapr3dLossCode;
use crate::names::HistoryNameTable;

use super::dispatch::{emit_native_step, HistoryContext, StepOutcome};
use super::expr::{bind_length_param, LengthBind};
use super::ids::{sketch_id_for_controller, step_feature_id};
use super::tree::StepNode;
use super::value::{build_frame_value, insert_native_option, TypedValue, METRES_TO_MM};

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
            outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                "MaterializeSketchPlane step `{}` references support plane name {name_id}",
                step.id
            )));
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
    ctx.extra_params.extend(extra_params);

    let (profile, has_inner_loops, unresolved_profile) =
        build_profile_selection(&profile_ids, Some(ctx.names));
    if unresolved_profile {
        extra_losses.push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Extrude step `{}` profile keeps native HistoryNames references",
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
    let extent_mode = ctx
        .param_literal(step, 10)
        .and_then(TypedValue::as_int)
        .unwrap_or(0);

    let mut origin = None;
    let mut native_options = NativeOptions::new();

    if symmetric {
        span = Some(Span::symmetric(
            distance_dim.clone(),
            SymmetricMeasure::PerSide,
        ));
        extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
            "Extrude step `{}` symmetric distance measure (per-side vs total) is not established",
            step.id
        )));
    } else if matches!(distance_dim, Dimension::Literal(_)) && extent_mode != 2 {
        if let Some(d_m) = distance_m {
            if d_m < 0.0 {
                if let Some(pos_mm) = Length::new(-d_m * METRES_TO_MM) {
                    direction = Some(ExtrudeDirection::ProfileNormal {
                        reversed: Some(Dimension::Literal(true)),
                    });
                    span = Some(Span::one_side(Limit::Amount(Dimension::Literal(pos_mm))));
                }
            }
        }
    }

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
            ctx.extra_params.extend(offset_params);
            if let Some((offset_dim, _)) = offset {
                origin = Some(ExtrudeOrigin::Offset(offset_dim));
                extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                    "Extrude step `{}` start offset mapped from p[11]",
                    step.id
                )));
            }
        }
    } else if extent_mode == 2 {
        if let Some(to_face_id) = ctx.param_literal(step, 12).and_then(TypedValue::as_name_id) {
            let target = SetSelection {
                at: Anchor::Input,
                picks: Picks::Named(Members::one(native_name_pick(to_face_id))),
                native: None,
            };
            span = Some(Span::one_side(Limit::ToGeometry {
                target,
                offset: None,
                extend: None,
                far: None,
            }));
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` to-face limit retains native HistoryNames target {to_face_id}",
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
            "Extrude step `{}` carries unverified extent mode {extent_mode}",
            step.id
        )));
    }

    let draft = ctx
        .param_literal(step, 2)
        .and_then(TypedValue::as_angle_rad)
        .filter(|rad| rad.abs() > 0.0)
        .and_then(Angle::new)
        .map(|angle| ExtrudeDraft {
            end: Some(Dimension::Literal(angle)),
            start: None,
            neutral: None,
            holes: None,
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
        1 => Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: build_targets(&target_ids),
        }),
        3 => {
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` boolean mode 3 mapped to cut",
                step.id
            )));
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                targets: build_targets(&target_ids),
            })
        }
        other => {
            insert_native_option(
                &mut native_options,
                "boolean_mode",
                NativeOption::Integer(Dimension::Literal(other)),
            );
            extra_losses.push(Shapr3dLossCode::HistoryExtrudeOptionPartial.note(format!(
                "Extrude step `{}` carries unverified boolean mode {other}",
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

    let mut body_picks = Vec::new();
    let mut face_picks = Vec::new();
    let mut other_count = 0usize;
    for &raw_id in &target_ids {
        match classify_name_target(Some(ctx.names), raw_id) {
            TargetKind::Body => body_picks.push(native_name_pick(raw_id)),
            TargetKind::Face => face_picks.push(native_name_pick(raw_id)),
            TargetKind::Other => other_count += 1,
        }
    }

    if !body_picks.is_empty() && face_picks.is_empty() && other_count == 0 {
        let Ok(bodies) = SetSelection::named(Anchor::Input, body_picks) else {
            return emit_native_step(ctx, step, "Delete body selection contains duplicates");
        };
        return StepOutcome::new(FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
            bodies,
            retain: Some(Retention::DeleteSelected),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
        .with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Delete step `{}` body target(s) retained as native HistoryNames",
            step.id
        )));
    }
    if !face_picks.is_empty() && body_picks.is_empty() && other_count == 0 {
        let Ok(faces) = SetSelection::named(Anchor::Input, face_picks) else {
            return emit_native_step(ctx, step, "Delete face selection contains duplicates");
        };
        return StepOutcome::new(FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
            faces,
            heal: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
        .with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Delete step `{}` face target(s) retained as native HistoryNames",
            step.id
        )))
        .with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Delete step `{}` face-delete mapping and face-healing behavior are not established",
            step.id
        )));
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
        let Ok(body_sel) = SetSelection::named(
            Anchor::Input,
            bodies.into_iter().map(native_name_pick).collect(),
        ) else {
            return emit_native_step(ctx, step, "Transform body selection contains duplicates");
        };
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
        outcome
            .extra_losses
            .push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                "Transform step `{}` body selection retained as native HistoryNames",
                step.id
            )));
        return outcome;
    }

    if !faces.is_empty() && bodies.is_empty() && edges.is_empty() && !copy {
        let Ok(face_sel) = SetSelection::named(
            Anchor::Input,
            faces.into_iter().map(native_name_pick).collect(),
        ) else {
            return emit_native_step(ctx, step, "Transform face selection contains duplicates");
        };
        let mut outcome = StepOutcome::new(FeatureOperation::MoveFaces(Box::new(MoveFaces {
            faces: face_sel,
            transformation,
            native_options,
            source_settings: NativeOptions::new(),
        })));
        outcome.extra_losses = losses;
        outcome
            .extra_losses
            .push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                "Transform step `{}` face selection retained as native HistoryNames",
                step.id
            )));
        return outcome;
    }

    emit_native_step(ctx, step, "Transform targets edges or mixes entity kinds")
}

fn build_profile_selection(
    profile_ids: &[u64],
    names: Option<&HistoryNameTable>,
) -> (OrderedSelection, bool, bool) {
    let mut picks = Vec::with_capacity(profile_ids.len());
    let mut has_inner_loops = false;
    let unresolved = true;

    for &raw_id in profile_ids {
        if let (Some(table), Ok(id)) = (names, i64::try_from(raw_id)) {
            let unwrapped = table.unwrap_wrappers(id);
            if let Some(record) = table.get(unwrapped) {
                if record.kind == 3 {
                    if let Some(holes) = record
                        .data
                        .get("finsOfInnerLoops")
                        .and_then(|v| v.as_array())
                    {
                        if !holes.is_empty() {
                            has_inner_loops = true;
                        }
                    }
                }
            }
        }
        picks.push(native_name_pick(raw_id));
    }

    let sel = OrderedSelection::named(Anchor::Input, picks).unwrap_or(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    });
    (sel, has_inner_loops, unresolved)
}

fn build_targets(target_ids: &[u64]) -> Option<Targets> {
    if target_ids.is_empty() {
        return None;
    }
    let picks = target_ids.iter().copied().map(native_name_pick).collect();
    SetSelection::named(Anchor::Input, picks)
        .ok()
        .map(Targets::Selected)
}

fn native_name_pick(name_id: u64) -> Picked {
    let native = CodecId::new(crate::dialect::registry_ids::FORMAT).and_then(|codec| {
        let value = match i64::try_from(name_id) {
            Ok(signed) => NativeNameValue::Integers(vec![signed]),
            Err(_) => NativeNameValue::Text(NonBlankString::new(name_id.to_string())?),
        };
        Some(NativeName { codec, value })
    });
    Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

enum TargetKind {
    Body,
    Face,
    Other,
}

fn classify_name_target(names: Option<&HistoryNameTable>, raw_id: u64) -> TargetKind {
    let (Some(table), Ok(id)) = (names, i64::try_from(raw_id)) else {
        return TargetKind::Other;
    };
    let unwrapped = table.unwrap_wrappers(id);
    let Some(record) = table.get(unwrapped) else {
        return TargetKind::Other;
    };
    match record.kind {
        5 => TargetKind::Body,
        6 | 9 => TargetKind::Face,
        0 | 1 => match record
            .data
            .get("qualifier")
            .and_then(serde_json::Value::as_i64)
        {
            Some(4) => TargetKind::Body,
            Some(0..=2) => TargetKind::Face,
            _ => TargetKind::Other,
        },
        11 => {
            if record
                .data
                .get("identifier")
                .is_none_or(serde_json::Value::is_null)
            {
                TargetKind::Body
            } else {
                TargetKind::Other
            }
        }
        _ => TargetKind::Other,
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

fn parse_frame_map(map: &BTreeMap<String, TypedValue>) -> Option<FrameValue> {
    let pos = map
        .get("center")
        .and_then(TypedValue::as_map)
        .and_then(|center| center.get("position"))
        .and_then(TypedValue::as_vec3)?;
    let axis = map
        .get("axis")
        .and_then(TypedValue::as_map)
        .and_then(|a| a.get("coordinates"))
        .and_then(TypedValue::as_vec3)?;
    let ref_dir = map
        .get("referenceDirection")
        .and_then(TypedValue::as_map)
        .and_then(|r| r.get("coordinates"))
        .and_then(TypedValue::as_vec3)?;

    build_frame_value(pos, axis, ref_dir)
}
