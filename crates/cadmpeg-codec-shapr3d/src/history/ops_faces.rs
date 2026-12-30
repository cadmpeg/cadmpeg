// SPDX-License-Identifier: Apache-2.0
//! Face, edge, shell, and construction-plane history operation readers:
//! `OffsetFace`, `Fillet`, `Chamfer`, `Shell`, `CreateCGPlaneWithFaceOffset`,
//! and `CreateCGPlaneWithMidPlane`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, PlaneValue, Relation,
    ScalarDimension, Subject,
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
use cadmpeg_ir::design::selection::OrderedSelection;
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
    let Some(face_ids) = ctx.names_at(step, 0) else {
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

    let (faces, unresolved_faces) = ctx.select(&face_ids, TargetKind::Face);
    let mut native_options = NativeOptions::new();
    let mut non_direct_mode = false;
    if step.params.len() == 5 {
        let mode = ctx.param_literal(step, 2).and_then(TypedValue::as_int);
        let flag = ctx.param_literal(step, 3).and_then(TypedValue::as_int);
        let ref_faces = ctx.names_at(step, 4).unwrap_or_default();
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
                        let Some(next) = ref_unresolved.checked_add(1) else {
                            return emit_native_step(
                                ctx,
                                step,
                                "unresolved reference count overflow",
                            );
                        };
                        ref_unresolved = next;
                        entries.push(NativeOption::text(format!("name:{ref_id}")));
                    }
                }
            }
            extra_losses.extend(step.unresolved(ref_unresolved, "reference face"));
            insert_native_option(
                &mut native_options,
                "offset_ref_faces",
                NativeOption::List(entries),
            );
        }
    }

    let mut outcome = StepOutcome::new(FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            distance: Some(distance_dim),
            ..OffsetSet::new(faces)
        }],
        native_options,
        ..Offset::new(OffsetResult::Move {})
    })))
    .with_losses(extra_losses)
    .with_unresolved(step, unresolved_faces, "face reference");
    if non_direct_mode {
        outcome = outcome.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "uses a non-zero offset mode or reference face retained in native_options",
        ));
    }
    outcome
}

/// Reader for `Fillet` (JSON `n=8`, `MessagePack` `n=9`).
pub(crate) fn read_fillet(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(target_ids) = ctx.names_at(step, 0) else {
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
    let (edges, unresolved_targets) = ctx.select(&target_ids, target_kind);

    let mut native_options = NativeOptions::new();
    retain_unless(
        ctx,
        step,
        1,
        &TypedValue::Int(0),
        "fillet_p1",
        &mut native_options,
    );
    retain_unless(
        ctx,
        step,
        2,
        &TypedValue::Int(0),
        "fillet_p2",
        &mut native_options,
    );
    retain_non_unset(ctx, step, 4, "fillet_p4", &mut native_options);
    retain_unless(
        ctx,
        step,
        5,
        &TypedValue::Int(0),
        "fillet_p5",
        &mut native_options,
    );
    retain_unless(
        ctx,
        step,
        6,
        &TypedValue::Bool(true),
        "fillet_p6",
        &mut native_options,
    );
    retain_unless(
        ctx,
        step,
        7,
        &TypedValue::Bool(false),
        "fillet_p7",
        &mut native_options,
    );
    if step.params.len() == 9 {
        retain_unless(
            ctx,
            step,
            8,
            &TypedValue::Int(0),
            "fillet_p8",
            &mut native_options,
        );
    }

    let mut outcome = StepOutcome::new(FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![FilletSet::Edges {
            edges,
            section: FilletSection {
                size: Some(FilletSize::Radius(positive_radius)),
                ..FilletSection::new()
            },
            spine: None,
            hold: [None, None],
        }],
        native_options,
        ..Fillet::new(BlendControls::default())
    })));
    if has_non_edge_targets {
        outcome = outcome.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "selects face or body boundary target(s) stored in an edge fillet set",
        ));
    }
    outcome = outcome.with_losses(extra_losses);
    outcome.with_unresolved(step, unresolved_targets, "target reference")
}

/// Reader for `Chamfer` (`n=6` JSON/MessagePack, `n=7` `MessagePack`).
pub(crate) fn read_chamfer(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(edge_ids) = ctx.names_at(step, 0) else {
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

    let (edges, unresolved_edges) = ctx.select(&edge_ids, TargetKind::Edge);
    let mut unresolved_total = unresolved_edges;
    let reference = match ctx.param_literal(step, 1).and_then(TypedValue::as_name_id) {
        Some(ref_id) => {
            let (sel, u) = ctx.select(&[ref_id], TargetKind::Face);
            let Some(next) = unresolved_total.checked_add(u) else {
                return emit_native_step(ctx, step, "unresolved reference count overflow");
            };
            unresolved_total = next;
            Some(sel)
        }
        None => None,
    };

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
                let Some(next) = unresolved_total.checked_add(1) else {
                    return emit_native_step(ctx, step, "unresolved reference count overflow");
                };
                unresolved_total = next;
                NativeOption::text(format!("name:{ref2_id}"))
            }
        };
        insert_native_option(&mut native_options, "chamfer_ref_face_2", ref2_opt);
    }
    if p4_unparsed {
        retain_non_unset(ctx, step, 4, "chamfer_p4", &mut native_options);
    }
    retain_unless(
        ctx,
        step,
        5,
        &TypedValue::Bool(true),
        "chamfer_equal_flag",
        &mut native_options,
    );
    if step.params.len() == 7 {
        retain_unless(
            ctx,
            step,
            6,
            &TypedValue::Int(0),
            "chamfer_p6",
            &mut native_options,
        );
    }

    let mut outcome = StepOutcome::new(FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            size: Some(size),
            reference,
            ..ChamferSet::new(edges)
        }],
        native_options,
        ..Chamfer::new(BlendControls::default())
    })))
    .with_losses(extra_losses)
    .with_unresolved(step, unresolved_total, "reference");
    if p4_unparsed {
        outcome = outcome.with_loss(step.note(Shapr3dLossCode::HistoryOptionPartial, "second distance parameter p4 is non-positive or unreadable and retained in native_options"));
    }
    if unequal_unverified {
        outcome = outcome.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "unequal two-distance layout and distance ordering are not established",
        ));
    }
    outcome
}

/// Reader for `Shell` (`n=2`).
pub(crate) fn read_shell(ctx: &mut HistoryContext<'_>, step: &StepNode) -> StepOutcome {
    let Some(face_ids) = ctx.names_at(step, 0) else {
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

    let (removed, unresolved_faces) = ctx.select(&face_ids, TargetKind::Face);

    StepOutcome::new(FeatureOperation::Shell(Box::new(ShellFeature {
        thickness: Some(Thickness::OneSide {
            value: Some(value),
            side,
        }),
        ..ShellFeature::new(removed)
    })))
    .with_losses(extra_losses)
    .with_loss(step.note(
        Shapr3dLossCode::HistoryOptionPartial,
        "wall-side sign convention relative to thickness sign is not established",
    ))
    .with_unresolved(step, unresolved_faces, "face reference")
}

/// Reader for `CreateCGPlaneWithFaceOffset` (`n=3`).
pub(crate) fn read_cg_plane_face_offset(
    ctx: &mut HistoryContext<'_>,
    step: &StepNode,
) -> StepOutcome {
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
    let (sel, unresolved) = ctx.select(&[face_id], TargetKind::Plane);
    let mut outcome = cg_plane(
        ctx,
        step,
        ConstructionInput {
            value: Some(ScalarDimension::Length(offset_dim)),
            ..plane_input(Relation::Offset, sel)
        },
        resolved_plane,
    )
    .with_losses(extra_losses);
    if !is_zero_offset {
        outcome = outcome.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            if is_principal_plane {
                "omits resolved position because offset sign relative to the principal plane normal is not established"
            } else {
                "offset sign relative to the reference plane normal is not established"
            },
        ));
    }
    outcome.with_unresolved(step, unresolved, "plane reference")
}

/// Reader for `CreateCGPlaneWithMidPlane` (`n=3`).
pub(crate) fn read_cg_plane_mid_plane(
    ctx: &mut HistoryContext<'_>,
    step: &StepNode,
) -> StepOutcome {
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
    let (sel, unresolved) = ctx.select(&[face_a, face_b], TargetKind::Plane);
    cg_plane(ctx, step, plane_input(Relation::Midway, sel), None)
        .with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "parameter layout and reference-plane ordering are not established",
        ))
        .with_unresolved(step, unresolved, "plane reference")
}

fn plane_input(relation: Relation, planes: OrderedSelection) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation,
        }),
        reference: Some(InputReference::Picks(planes)),
        ..ConstructionInput::new()
    }
}

/// The construction plane of `step`, whose third parameter is the drawn size.
fn cg_plane(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    input: ConstructionInput,
    resolved: Option<PlaneValue>,
) -> StepOutcome {
    let mut source_settings = NativeOptions::new();
    let size = ctx.param_literal(step, 2).and_then(TypedValue::as_length_m);
    if let Some(size) = size.and_then(|metres| Length::new(metres * METRES_TO_MM)) {
        insert_native_option(
            &mut source_settings,
            "display_size",
            NativeOption::Length(Dimension::Literal(size)),
        );
    }
    StepOutcome::new(FeatureOperation::Datum(Box::new(Datum {
        source_settings,
        ..Datum::new(DatumElement::Plane(Construction::new(
            vec![input],
            resolved,
        )))
    })))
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

/// Keeps a parameter whose value differs from `default` as a native option,
/// and says whether it did.
pub(super) fn retain_unless(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    index: usize,
    default: &TypedValue,
    key: &str,
    options: &mut NativeOptions,
) -> bool {
    let value = ctx
        .param_literal(step, index)
        .filter(|value| *value != default);
    let Some(option) = value.and_then(TypedValue::to_native_option) else {
        return false;
    };
    insert_native_option(options, key, option);
    true
}

pub(super) fn retain_non_unset(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    index: usize,
    key: &str,
    options: &mut NativeOptions,
) -> bool {
    retain_unless(ctx, step, index, &TypedValue::Unset, key, options)
}
