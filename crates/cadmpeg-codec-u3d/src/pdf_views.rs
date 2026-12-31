// SPDX-License-Identifier: Apache-2.0
//! Integration of ISO 32000-1 §13.6 PDF `/Type /3DView` and `/Type /3DNode`
//! overrides with decoded U3D scene-graph `Occurrence`s.
//!
//! Node overrides match decoded U3D `Occurrence`s strictly by exact node name
//! (`/N`). Fuzzy matching or spatial proximity is never used.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, SavedViewId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::views::SavedView;
use cadmpeg_ir::CadIr;

use crate::loss::U3dLossCode;
use crate::pdf::{Pdf3dNodeOverride, Pdf3dView};

/// Minimum absolute determinant required when accepting a PDF `/M` 3x3 linear
/// block as a valid affine override transform.
const MIN_AFFINE_DET: f64 = 1.0e-12;

/// Lowers parsed 3D PDF `/Type /3DView` records into neutral [`SavedView`]s
/// and applies `/Type /3DNode` overrides strictly by exact U3D node name.
///
/// Default views (`view.is_default == true`, referenced by a readable
/// annotation's `/3DV`) apply visibility, transform, and opacity overrides
/// onto matching U3D [`Occurrence`](cadmpeg_ir::products::Occurrence)s.
/// Non-default views still validate node references and override values so
/// unknown names or invalid matrices are reported honestly.
pub(crate) fn apply_pdf_views_and_nodes(
    ctx: &DecodeContext<'_>,
    views: &[Pdf3dView],
    scale_to_mm: f64,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for view in views {
        let camera = view.to_view_camera();
        let section = view.to_view_section();
        if camera.is_none() && section.is_none() {
            losses.push(U3dLossCode::PdfViewIncomplete.note(format!(
                "PDF /Type /3DView obj {} {} lacks complete camera or cross-section data for neutral SavedView",
                view.object_id.0, view.object_id.1
            )));
        } else {
            let view_id = SavedViewId::mint(format!(
                "u3d:model:saved-view#pdf-obj-{}-{}",
                view.object_id.0, view.object_id.1
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d saved view id: {error}")))?;
            ctx.charge_entities(1, "U3D PDF saved view")?;
            let mut saved = SavedView::new(view_id, view.is_default);
            saved.name = view.display_name().map(str::to_owned);
            saved.camera = camera;
            saved.section = section;
            ir.model.saved_views.push(saved);
        }

        for (node_idx, node_ov) in view.nodes.iter().enumerate() {
            apply_single_node_override(ctx, view, node_idx, node_ov, scale_to_mm, ir, losses)?;
        }
    }
    Ok(())
}

fn apply_single_node_override(
    ctx: &DecodeContext<'_>,
    view: &Pdf3dView,
    node_idx: usize,
    node_ov: &Pdf3dNodeOverride,
    scale_to_mm: f64,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(node_name) = node_ov.node_name.as_deref().filter(|s| !s.is_empty()) else {
        losses.push(U3dLossCode::PdfViewIncomplete.note(format!(
            "PDF /Type /3DView obj {} {} /Type /3DNode entry {node_idx} omits node name /N",
            view.object_id.0, view.object_id.1
        )));
        return Ok(());
    };

    let matched_indices: Vec<usize> = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .filter_map(|(idx, occ)| (occ.name.as_deref() == Some(node_name)).then_some(idx))
        .collect();

    if matched_indices.is_empty() {
        losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(format!(
            "PDF /Type /3DView obj {} {} /Type /3DNode `/N ({node_name})` matches no U3D occurrence name exactly",
            view.object_id.0, view.object_id.1
        )));
        return Ok(());
    }

    let validated_transform = match node_ov.matrix {
        Some(m) => {
            let tf = convert_pdf_matrix_12(m, scale_to_mm);
            if tf.is_none() {
                losses.push(U3dLossCode::PdfViewIncomplete.note(format!(
                    "PDF /Type /3DView obj {} {} /Type /3DNode `/N ({node_name})` carries an invalid /M transform matrix",
                    view.object_id.0, view.object_id.1
                )));
            }
            tf
        }
        None => None,
    };

    let validated_opacity = match node_ov.opacity {
        Some(raw) if raw.is_finite() && (0.0..=1.0).contains(&raw) => Some(raw),
        Some(raw) => {
            losses.push(U3dLossCode::PdfViewIncomplete.note(format!(
                "PDF /Type /3DView obj {} {} /Type /3DNode `/N ({node_name})` carries invalid opacity /O {raw}",
                view.object_id.0, view.object_id.1
            )));
            None
        }
        None => None,
    };

    if !view.is_default {
        return Ok(());
    }

    for occ_idx in matched_indices {
        let Some(occ) = ir.model.occurrences.get_mut(occ_idx) else {
            continue;
        };
        if let Some(vis) = node_ov.visible {
            occ.visible = Some(vis);
        }
        if let Some(tf) = validated_transform {
            occ.transform = Some(tf);
        }
        let occ_id = occ.id.clone();
        if let Some(opacity) = validated_opacity {
            let app_id = AppearanceId::mint(format!(
                "u3d:model:appearance#pdf-view-{}-{}-node-{node_idx}-occ-{occ_idx}",
                view.object_id.0, view.object_id.1
            ))
            .map_err(|error| {
                CodecError::malformed(format_args!("u3d pdf override appearance id: {error}"))
            })?;
            let binding_id = AppearanceBindingId::mint(format!(
                "u3d:model:appearance-binding#pdf-view-{}-{}-node-{node_idx}-occ-{occ_idx}",
                view.object_id.0, view.object_id.1
            ))
            .map_err(|error| {
                CodecError::malformed(format_args!(
                    "u3d pdf override appearance binding id: {error}"
                ))
            })?;

            let mut appearance = Appearance::new(app_id.clone());
            appearance.name = Some(format!("{node_name} (3DView override)"));
            appearance.schema = Some("pdf-3dnode-override".to_owned());
            appearance.base_color = Color::new(1.0, 1.0, 1.0, opacity);
            if let Some(val) = FiniteReal::new(opacity) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("opacity"), val);
            }
            ctx.charge_entities(1, "U3D PDF 3DNode opacity appearance")?;
            ir.model.appearances.push(appearance);
            ctx.charge_entities(1, "U3D PDF 3DNode opacity binding")?;
            let mut binding =
                AppearanceBinding::new(binding_id, AppearanceTarget::Occurrence(occ_id), app_id);
            binding.precedence = Some(AppearancePrecedence::Outer);
            ir.model.appearance_bindings.push(binding);
        }
    }
    Ok(())
}

/// Converts an ISO 32000-1 §13.6.3 12-float row-vector transform `[a b c d e f
/// g h i tx ty tz]` into a CADIR column-vector affine [`Transform`].
///
/// Rejects non-finite values and singular 3x3 linear blocks.
pub(crate) fn convert_pdf_matrix_12(m: [f64; 12], scale_to_mm: f64) -> Option<Transform> {
    if !scale_to_mm.is_finite() || scale_to_mm <= 0.0 || !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
        + m[2] * (m[3] * m[7] - m[4] * m[6]);
    if !det.is_finite() || det.abs() < MIN_AFFINE_DET {
        return None;
    }
    let rows = [
        [m[0], m[3], m[6], m[9] * scale_to_mm],
        [m[1], m[4], m[7], m[10] * scale_to_mm],
        [m[2], m[5], m[8], m[11] * scale_to_mm],
    ];
    Transform::affine(rows)
}
