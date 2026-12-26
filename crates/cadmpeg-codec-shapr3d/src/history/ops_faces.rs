// SPDX-License-Identifier: Apache-2.0
//! Face, edge, shell, and construction-plane history operation readers:
//! `OffsetFace`, `Fillet`, `Chamfer`, `Shell`, `CreateCGPlaneWithFaceOffset`,
//! and `CreateCGPlaneWithMidPlane`.

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet, FilletSize,
    Offset, OffsetResult, OffsetSet, ShellFeature,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Thickness, WallSide};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::Selection;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Length, PositiveLength};

use crate::loss::Shapr3dLossCode;

use super::dispatch::{emit_native_step, HistoryContext, StepOutcome};
use super::expr::{bind_length_param, LengthBind};
use super::ids::step_feature_id;
use super::refs::{principal_plane_value, ResolvedRef, TargetKind};
use super::tree::StepNode;
use super::value::{insert_native_option, TypedValue, METRES_TO_MM};

fn bind_step_length(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    index: usize,
    slot_key: &str,
    extra_params: &mut Vec<DesignParameter>,
    extra_losses: &mut Vec<LossNote>,
) -> Option<(Dimension<Length>, Option<f64>)> {
    let &node_id = step.params.get(index)?;
    let owner = step_feature_id(step.id);
    let bind = LengthBind {
        tree: ctx.tree,
        params_by_name: &ctx.params_by_name,
        values_by_name: &ctx.vars.values_by_name,
        scope_id: &ctx.scope_id,
        owner: &owner,
    };
    bind_length_param(&bind, node_id, slot_key, extra_params, extra_losses)
}

/// Reader for `OffsetFace` (JSON `n=2`, `MessagePack` `n=5`).
pub(crate) fn read_offset_face(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if !matches!(step.params.len(), 2 | 5) {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "OffsetFace has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let Some(face_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "OffsetFace missing face name list");
    };
    let mut extra_params = Vec::new();
    let mut extra_losses = Vec::new();
    let Some((distance_dim, _)) = bind_step_length(
        ctx,
        step,
        1,
        "offset_distance",
        &mut extra_params,
        &mut extra_losses,
    ) else {
        return emit_native_step(ctx, step, "OffsetFace distance parameter is unreadable");
    };
    ctx.extra_params.extend(extra_params);

    let (faces, unresolved_faces) =
        ctx.refs
            .build_set_selection(ctx.names, &face_ids, TargetKind::Face);
    let mut native_options = NativeOptions::new();
    let mut non_direct_mode = false;
    if step.params.len() == 5 {
        let mode = ctx.param_literal(step, 2).and_then(TypedValue::as_int);
        let flag = ctx.param_literal(step, 3).and_then(TypedValue::as_int);
        let ref_faces = ctx
            .param_literal(step, 4)
            .and_then(TypedValue::as_name_list)
            .unwrap_or_default();
        if let Some(m) = mode {
            if m != 0 {
                non_direct_mode = true;
            }
            insert_native_option(
                &mut native_options,
                "offset_mode",
                NativeOption::Integer(Dimension::Literal(m)),
            );
        }
        if let Some(f) = flag {
            if f != 0 {
                insert_native_option(
                    &mut native_options,
                    "offset_flag",
                    NativeOption::Integer(Dimension::Literal(f)),
                );
            }
        }
        if !ref_faces.is_empty() {
            non_direct_mode = true;
            let mut entries = Vec::with_capacity(ref_faces.len());
            let mut ref_unresolved = 0usize;
            for &ref_id in &ref_faces {
                match ctx.refs.resolve_name(ctx.names, ref_id, TargetKind::Face) {
                    ResolvedRef::Entities(found) => {
                        for entity in found {
                            entries.push(NativeOption::text(entity.id().to_owned()));
                        }
                    }
                    _ => {
                        ref_unresolved += 1;
                        entries.push(NativeOption::text(format!("name:{ref_id}")));
                    }
                }
            }
            if ref_unresolved > 0 {
                extra_losses.push(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
                    "OffsetFace step `{}` keeps {ref_unresolved} unresolved reference face(s)",
                    step.id
                )));
            }
            insert_native_option(
                &mut native_options,
                "offset_ref_faces",
                NativeOption::List(entries),
            );
        }
    }

    let mut outcome = StepOutcome::new(FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            faces,
            distance: Some(distance_dim),
        }],
        result: OffsetResult::Move {},
        join: None,
        face_meeting: None,
        native_options,
        source_settings: NativeOptions::new(),
    })));
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    if unresolved_faces > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "OffsetFace step `{}` keeps {unresolved_faces} unresolved face reference(s)",
            step.id
        )));
    }
    if non_direct_mode {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "OffsetFace step `{}` uses a non-zero offset mode or reference face retained in native_options",
            step.id
        )));
    }
    outcome
}

/// Reader for `Fillet` (JSON `n=8`, `MessagePack` `n=9`).
pub(crate) fn read_fillet(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if !matches!(step.params.len(), 8 | 9) {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Fillet has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let Some(target_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Fillet missing target name list");
    };
    let mut extra_params = Vec::new();
    let mut extra_losses = Vec::new();
    let Some((radius_dim, radius_m)) = bind_step_length(
        ctx,
        step,
        3,
        "fillet_radius",
        &mut extra_params,
        &mut extra_losses,
    ) else {
        return emit_native_step(ctx, step, "Fillet radius parameter is unreadable");
    };

    let Some(positive_radius) = length_to_positive(radius_dim, radius_m) else {
        return emit_native_step(ctx, step, "Fillet radius is not positive");
    };
    ctx.extra_params.extend(extra_params);

    let has_non_edge_targets = target_ids.iter().any(|&raw_id| {
        i64::try_from(raw_id).ok().is_some_and(|id| {
            let unwrapped = ctx.names.unwrap_wrappers(id);
            ctx.names.get(unwrapped).is_some_and(|row| row.kind != 7)
        })
    });
    let target_kind = if has_non_edge_targets {
        TargetKind::Any
    } else {
        TargetKind::Edge
    };
    let (edges, unresolved_targets) =
        ctx.refs
            .build_ordered_selection(ctx.names, &target_ids, target_kind);

    let mut native_options = NativeOptions::new();
    retain_non_default_int(ctx, step, 1, 0, "fillet_p1", &mut native_options);
    retain_non_default_int(ctx, step, 2, 0, "fillet_p2", &mut native_options);
    retain_non_unset(ctx, step, 4, "fillet_p4", &mut native_options);
    retain_non_default_int(ctx, step, 5, 0, "fillet_p5", &mut native_options);
    retain_non_default_bool(ctx, step, 6, true, "fillet_p6", &mut native_options);
    retain_non_default_bool(ctx, step, 7, false, "fillet_p7", &mut native_options);
    if step.params.len() == 9 {
        retain_non_default_int(ctx, step, 8, 0, "fillet_p8", &mut native_options);
    }

    let mut outcome = StepOutcome::new(FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![FilletSet::Edges {
            edges,
            section: FilletSection {
                size: Some(FilletSize::Radius(positive_radius)),
                profile: None,
                weight: None,
            },
            spine: None,
            hold: [None, None],
        }],
        controls: BlendControls::default(),
        native_options,
        source_settings: NativeOptions::new(),
    })));
    if has_non_edge_targets {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Fillet step `{}` selects face or body boundary target(s) stored in an edge fillet set",
            step.id
        )));
    }
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    if unresolved_targets > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Fillet step `{}` keeps {unresolved_targets} unresolved target reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `Chamfer` (`n=6` JSON/MessagePack, `n=7` `MessagePack`).
pub(crate) fn read_chamfer(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if !matches!(step.params.len(), 6 | 7) {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "Chamfer has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let Some(edge_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Chamfer missing edge name list");
    };
    let mut extra_params = Vec::new();
    let mut extra_losses = Vec::new();
    let Some((first_dim, first_m)) = bind_step_length(
        ctx,
        step,
        3,
        "chamfer_distance",
        &mut extra_params,
        &mut extra_losses,
    ) else {
        return emit_native_step(ctx, step, "Chamfer distance parameter is unreadable");
    };
    let Some(first_pos) = length_to_positive(first_dim, first_m) else {
        return emit_native_step(ctx, step, "Chamfer distance is not positive");
    };

    let mut second_pos = None;
    let mut p4_unparsed = false;
    if step.params.len() > 4 {
        let is_unset = ctx.param_literal(step, 4).is_some_and(TypedValue::is_unset);
        if !is_unset {
            let mut second_params = Vec::new();
            let mut second_losses = Vec::new();
            if let Some((second_dim, second_m)) = bind_step_length(
                ctx,
                step,
                4,
                "chamfer_distance_2",
                &mut second_params,
                &mut second_losses,
            ) {
                if let Some(pos) = length_to_positive(second_dim, second_m) {
                    second_pos = Some(pos);
                    extra_params.extend(second_params);
                    extra_losses.extend(second_losses);
                } else {
                    p4_unparsed = true;
                }
            } else {
                p4_unparsed = true;
            }
        }
    }
    ctx.extra_params.extend(extra_params);

    let equal_flag = ctx.param_literal(step, 5).and_then(TypedValue::as_bool);
    let unequal_unverified = second_pos.is_some() || equal_flag == Some(false);
    let size = second_pos.map_or(ChamferSize::Distance(first_pos.clone()), |second| {
        ChamferSize::Distances {
            first: Some(first_pos),
            second: Some(second),
        }
    });

    let (edges, unresolved_edges) =
        ctx.refs
            .build_set_selection(ctx.names, &edge_ids, TargetKind::Edge);
    let mut unresolved_total = unresolved_edges;
    let reference = ctx
        .param_literal(step, 1)
        .and_then(TypedValue::as_name_id)
        .map(|ref_id| {
            let (sel, u) = ctx
                .refs
                .build_set_selection(ctx.names, &[ref_id], TargetKind::Face);
            unresolved_total += u;
            sel
        });

    let mut native_options = NativeOptions::new();
    if let Some(ref2_id) = ctx.param_literal(step, 2).and_then(TypedValue::as_name_id) {
        let ref2_opt = match ctx.refs.resolve_name(ctx.names, ref2_id, TargetKind::Face) {
            ResolvedRef::Entities(found) if found.len() == 1 => {
                NativeOption::text(found[0].id().to_owned())
            }
            ResolvedRef::Entities(found) if !found.is_empty() => NativeOption::List(
                found
                    .into_iter()
                    .map(|entity| NativeOption::text(entity.id().to_owned()))
                    .collect(),
            ),
            _ => {
                unresolved_total += 1;
                NativeOption::text(format!("name:{ref2_id}"))
            }
        };
        insert_native_option(&mut native_options, "chamfer_ref_face_2", ref2_opt);
    }
    if p4_unparsed {
        retain_non_unset(ctx, step, 4, "chamfer_p4", &mut native_options);
    }
    retain_non_default_bool(
        ctx,
        step,
        5,
        true,
        "chamfer_equal_flag",
        &mut native_options,
    );
    if step.params.len() == 7 {
        retain_non_default_int(ctx, step, 6, 0, "chamfer_p6", &mut native_options);
    }

    let mut outcome = StepOutcome::new(FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            edges,
            size: Some(size),
            reference,
            flip: None,
            measure: None,
        }],
        controls: BlendControls::default(),
        native_options,
        source_settings: NativeOptions::new(),
    })));
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    if unresolved_total > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Chamfer step `{}` keeps {unresolved_total} unresolved reference(s)",
            step.id
        )));
    }
    if p4_unparsed {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Chamfer step `{}` second distance parameter p4 is non-positive or unreadable and retained in native_options",
            step.id
        )));
    }
    if unequal_unverified {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
            "Chamfer step `{}` unequal two-distance layout and distance ordering are not established",
            step.id
        )));
    }
    outcome
}

/// Reader for `Shell` (`n=2`).
pub(crate) fn read_shell(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    if step.params.len() != 2 {
        return emit_native_step(
            ctx,
            step,
            &format!("Shell has unexpected parameter count {}", step.params.len()),
        );
    }
    let Some(face_ids) = ctx
        .param_literal(step, 0)
        .and_then(TypedValue::as_name_list)
    else {
        return emit_native_step(ctx, step, "Shell missing open-face list");
    };
    let mut extra_params = Vec::new();
    let mut extra_losses = Vec::new();
    let Some((thickness_dim, Some(thickness_m))) = bind_step_length(
        ctx,
        step,
        1,
        "shell_thickness",
        &mut extra_params,
        &mut extra_losses,
    ) else {
        return emit_native_step(ctx, step, "Shell thickness parameter is unreadable");
    };

    let (value, side) = if thickness_m < 0.0 {
        (negate_to_positive(thickness_dim), Some(WallSide::Inside))
    } else if thickness_m > 0.0 {
        (
            length_to_positive(thickness_dim, Some(thickness_m)),
            Some(WallSide::Outside),
        )
    } else {
        return emit_native_step(ctx, step, "Shell thickness is zero or invalid");
    };
    let Some(value) = value else {
        return emit_native_step(ctx, step, "Shell thickness is not representable");
    };
    ctx.extra_params.extend(extra_params);

    let (removed, unresolved_faces) =
        ctx.refs
            .build_set_selection(ctx.names, &face_ids, TargetKind::Face);

    let mut outcome = StepOutcome::new(FeatureOperation::Shell(Box::new(ShellFeature {
        bodies: None,
        removed,
        thickness: Some(Thickness::OneSide {
            value: Some(value),
            side,
        }),
        faces: Vec::new(),
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })));
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
        "Shell step `{}` wall-side sign convention relative to thickness sign is not established",
        step.id
    )));
    if unresolved_faces > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "Shell step `{}` keeps {unresolved_faces} unresolved face reference(s)",
            step.id
        )));
    }
    outcome
}

/// Reader for `CreateCGPlaneWithFaceOffset` (`n=3`).
pub(crate) fn read_cg_plane_face_offset(
    ctx: &mut HistoryContext<'_>,
    step: &StepNode,
) -> StepOutcome {
    if step.params.len() != 3 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "CreateCGPlaneWithFaceOffset has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let Some(face_id) = ctx.param_literal(step, 0).and_then(TypedValue::as_name_id) else {
        return emit_native_step(ctx, step, "CreateCGPlaneWithFaceOffset missing face ref");
    };
    let mut extra_params = Vec::new();
    let mut extra_losses = Vec::new();
    let Some((offset_dim, _)) = bind_step_length(
        ctx,
        step,
        1,
        "plane_offset",
        &mut extra_params,
        &mut extra_losses,
    ) else {
        return emit_native_step(ctx, step, "CreateCGPlaneWithFaceOffset offset unreadable");
    };
    ctx.extra_params.extend(extra_params);

    let is_zero_offset = matches!(offset_dim, Dimension::Literal(len) if len.get() == 0.0);
    let mut is_principal_plane = false;
    let resolved_plane = match ctx.refs.resolve_name(ctx.names, face_id, TargetKind::Plane) {
        ResolvedRef::PrincipalPlane { normal, .. } => {
            is_principal_plane = true;
            is_zero_offset
                .then(|| principal_plane_value(normal))
                .flatten()
        }
        _ => None,
    };
    let (sel, unresolved) =
        ctx.refs
            .build_ordered_selection(ctx.names, &[face_id], TargetKind::Plane);
    let input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Offset,
        }),
        reference: Some(InputReference::Picks(sel)),
        value: Some(ScalarDimension::Length(offset_dim)),
        reversed: None,
    };
    let mut source_settings = NativeOptions::new();
    if let Some(size_m) = ctx.param_literal(step, 2).and_then(TypedValue::as_length_m) {
        if let Some(len) = Length::new(size_m * METRES_TO_MM) {
            insert_native_option(
                &mut source_settings,
                "display_size",
                NativeOption::Length(Dimension::Literal(len)),
            );
        }
    }
    let mut outcome = StepOutcome::new(FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(Construction::new(vec![input], resolved_plane)),
        link: None,
        native_options: NativeOptions::new(),
        source_settings,
    })));
    for note in extra_losses {
        outcome = outcome.with_loss(note);
    }
    if !is_zero_offset {
        let message = if is_principal_plane {
            format!(
                "CreateCGPlaneWithFaceOffset step `{}` omits resolved position because offset sign relative to the principal plane normal is not established",
                step.id
            )
        } else {
            format!(
                "CreateCGPlaneWithFaceOffset step `{}` offset sign relative to the reference plane normal is not established",
                step.id
            )
        };
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryOptionPartial.note(message));
    }
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "CreateCGPlaneWithFaceOffset step `{}` keeps unresolved plane reference",
            step.id
        )));
    }
    outcome
}

/// Reader for `CreateCGPlaneWithMidPlane` (`n=3`).
pub(crate) fn read_cg_plane_mid_plane(
    ctx: &mut HistoryContext<'_>,
    step: &StepNode,
) -> StepOutcome {
    if step.params.len() != 3 {
        return emit_native_step(
            ctx,
            step,
            &format!(
                "CreateCGPlaneWithMidPlane has unexpected parameter count {}",
                step.params.len()
            ),
        );
    }
    let (Some(face_a), Some(face_b)) = (
        ctx.param_literal(step, 0).and_then(TypedValue::as_name_id),
        ctx.param_literal(step, 1).and_then(TypedValue::as_name_id),
    ) else {
        return emit_native_step(
            ctx,
            step,
            "CreateCGPlaneWithMidPlane missing reference faces",
        );
    };
    let (sel, unresolved): (Selection<_>, usize) =
        ctx.refs
            .build_ordered_selection(ctx.names, &[face_a, face_b], TargetKind::Plane);
    let input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Midway,
        }),
        reference: Some(InputReference::Picks(sel)),
        value: None,
        reversed: None,
    };
    let mut source_settings = NativeOptions::new();
    if let Some(size_m) = ctx.param_literal(step, 2).and_then(TypedValue::as_length_m) {
        if let Some(len) = Length::new(size_m * METRES_TO_MM) {
            insert_native_option(
                &mut source_settings,
                "display_size",
                NativeOption::Length(Dimension::Literal(len)),
            );
        }
    }
    let mut outcome = StepOutcome::new(FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(Construction::new(vec![input], None)),
        link: None,
        native_options: NativeOptions::new(),
        source_settings,
    })))
    .with_loss(Shapr3dLossCode::HistoryOptionPartial.note(format!(
        "CreateCGPlaneWithMidPlane step `{}` parameter layout and reference-plane ordering are not established",
        step.id
    )));
    if unresolved > 0 {
        outcome = outcome.with_loss(Shapr3dLossCode::HistoryReferenceUnresolved.note(format!(
            "CreateCGPlaneWithMidPlane step `{}` keeps {unresolved} unresolved plane reference(s)",
            step.id
        )));
    }
    outcome
}

fn length_to_positive(
    dim: Dimension<Length>,
    cached_m: Option<f64>,
) -> Option<Dimension<PositiveLength>> {
    match dim {
        Dimension::Literal(len) => PositiveLength::new(len.get()).map(Dimension::Literal),
        Dimension::Parameter(param) => {
            if cached_m.is_some_and(|m| m <= 0.0) {
                None
            } else {
                Some(Dimension::Parameter(param))
            }
        }
        Dimension::Negated(param) => {
            if cached_m.is_some_and(|m| m <= 0.0) {
                None
            } else {
                Some(Dimension::Negated(param))
            }
        }
    }
}

fn negate_to_positive(dim: Dimension<Length>) -> Option<Dimension<PositiveLength>> {
    match dim {
        Dimension::Literal(len) => PositiveLength::new(-len.get()).map(Dimension::Literal),
        Dimension::Parameter(param) => Some(Dimension::Negated(param)),
        Dimension::Negated(param) => Some(Dimension::Parameter(param)),
    }
}

fn retain_non_default_int(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    index: usize,
    default: i64,
    key: &str,
    options: &mut NativeOptions,
) {
    if let Some(val) = ctx.param_literal(step, index).and_then(TypedValue::as_int) {
        if val != default {
            insert_native_option(options, key, NativeOption::Integer(Dimension::Literal(val)));
        }
    }
}

fn retain_non_default_bool(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    index: usize,
    default: bool,
    key: &str,
    options: &mut NativeOptions,
) {
    if let Some(val) = ctx.param_literal(step, index).and_then(TypedValue::as_bool) {
        if val != default {
            insert_native_option(options, key, NativeOption::Bool(Dimension::Literal(val)));
        }
    }
}

pub(super) fn retain_non_unset(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    index: usize,
    key: &str,
    options: &mut NativeOptions,
) {
    if let Some(val) = ctx.param_literal(step, index) {
        if !val.is_unset() {
            if let Some(opt) = val.to_native_option() {
                insert_native_option(options, key, opt);
            }
        }
    }
}
