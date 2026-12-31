// SPDX-License-Identifier: Apache-2.0
//! Lowering helpers for DXF Wave 3 features: `MULTILEADER`, `VIEWPORT`, and
//! `DIMSTYLE`/`DSTYLE` application on `DIMENSION`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::ids::{OccurrenceId, PmiId, ProductDefinitionId, SavedViewId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::pmi::display::NumberFormat;
use cadmpeg_ir::pmi::stated::StatedTolerance;
use cadmpeg_ir::pmi::PmiQuantity;
use cadmpeg_ir::pmi::{
    Placement, PmiAnnotation, PmiDefinition, PmiTarget, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::scalar::{Angle, FiniteVector, PositiveLength};
use cadmpeg_ir::CadIr;

use crate::dimstyle::{DimStyleOverrides, DimStyleRecord, ResolvedDimStyle};
use crate::mleader::{build_branch_line_points, MleaderData};
use crate::model::EntityCommon;
use crate::mtext;
use crate::space;
use crate::viewport::{self, ViewportData};

/// Tolerance for omitting default `DIMLFAC == 1.0` from `source_settings`.
const UNIT_SCALE_TOL: f64 = 1.0e-12;

/// Summary of `DIMSTYLE` + `DSTYLE` resolution applied to one `DIMENSION`.
pub(crate) struct AppliedDimStyle {
    pub(crate) linear_scale_factor: f64,
    pub(crate) tolerance: Option<StatedTolerance>,
    pub(crate) decimals: Option<u8>,
    pub(crate) text_height_mm: Option<f64>,
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) dimpost: Option<String>,
    pub(crate) number_format: Option<NumberFormat>,
    pub(crate) resolved: ResolvedDimStyle,
}

/// Resolves effective dimension style for one `DIMENSION` entity.
pub(crate) fn resolve_dim_style(
    styles: &HashMap<String, DimStyleRecord>,
    style_name: Option<&str>,
    overrides: Option<&DimStyleOverrides>,
    is_angle: bool,
    unit_scale: f64,
    mm_per_unit: f64,
) -> AppliedDimStyle {
    let base = style_name
        .and_then(|n| styles.get(&n.to_ascii_lowercase()))
        .or_else(|| styles.get("standard"));
    let resolved = ResolvedDimStyle::resolve(base, overrides);
    let linear_scale_factor = if is_angle {
        1.0
    } else {
        resolved.linear_scale_factor()
    };
    let tolerance = if is_angle {
        resolved.tolerance(1.0, PmiQuantity::Angle)
    } else {
        resolved.tolerance(unit_scale, PmiQuantity::Length)
    };
    let decimals = resolved.decimals_u8();
    let text_height_mm = resolved.text_height_mm(mm_per_unit);
    let (pre, suf) = resolved.dimpost_affixes();
    let number_format = if pre.is_some() || suf.is_some() || decimals.is_some() {
        let mut fmt = NumberFormat::new();
        fmt.prefix = pre;
        fmt.suffix = suf;
        fmt.decimals = decimals;
        Some(fmt)
    } else {
        None
    };
    AppliedDimStyle {
        linear_scale_factor,
        tolerance,
        decimals,
        text_height_mm,
        dimscale: resolved.dimscale,
        dimtxt: resolved.dimtxt,
        dimasz: resolved.dimasz,
        dimpost: resolved.dimpost.clone(),
        number_format,
        resolved,
    }
}

/// Records resolved `DIMSTYLE` metadata into `source_settings`.
pub(crate) fn record_dimstyle_settings(settings: &mut NativeOptions, applied: &AppliedDimStyle) {
    if let Some(v) = applied.dimscale {
        if let Some(real) = cadmpeg_ir::scalar::FiniteReal::new(v) {
            insert_opt(
                settings,
                "dxf:dimscale",
                NativeOption::Real(Dimension::Literal(real)),
            );
        }
    }
    if let Some(v) = applied.dimtxt {
        if let Some(real) = cadmpeg_ir::scalar::FiniteReal::new(v) {
            insert_opt(
                settings,
                "dxf:dimtxt",
                NativeOption::Real(Dimension::Literal(real)),
            );
        }
    }
    if let Some(v) = applied.dimasz {
        if let Some(real) = cadmpeg_ir::scalar::FiniteReal::new(v) {
            insert_opt(
                settings,
                "dxf:dimasz",
                NativeOption::Real(Dimension::Literal(real)),
            );
        }
    }
    if (applied.linear_scale_factor - 1.0).abs() > UNIT_SCALE_TOL {
        if let Some(real) = cadmpeg_ir::scalar::FiniteReal::new(applied.linear_scale_factor) {
            insert_opt(
                settings,
                "dxf:dimlfac",
                NativeOption::Real(Dimension::Literal(real)),
            );
        }
    }
    if let Some(post) = &applied.dimpost {
        if !post.is_empty() {
            insert_opt(settings, "dxf:dimpost", NativeOption::text(post.clone()));
        }
    }
}

/// Lowers a `MULTILEADER`'s content (MTEXT callout, block reference, or
/// unsupported-content fallback) and returns the branch polylines to emit as
/// wire geometry + PMI leader annotations.
pub(crate) struct MleaderStroke {
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) is_spline: bool,
}

/// Extracted leader strokes and content actions for one `MULTILEADER`.
pub(crate) struct MleaderContentPlan {
    pub(crate) strokes: Vec<MleaderStroke>,
    pub(crate) unsupported_content: Option<i64>,
    pub(crate) block_ref: Option<MleaderBlockPlan>,
    pub(crate) mtext_note: Option<MleaderNotePlan>,
}

pub(crate) struct MleaderBlockPlan {
    pub(crate) handle: String,
    pub(crate) position: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) scale: [f64; 3],
    pub(crate) rotation_rad: f64,
}

pub(crate) struct MleaderNotePlan {
    pub(crate) text: String,
    pub(crate) location: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) rotation_rad: f64,
    pub(crate) height: Option<f64>,
}

/// Plans stroke geometry, PMI callout note, and block occurrence for a `MULTILEADER`.
pub(crate) fn plan_mleader(data: &MleaderData) -> MleaderContentPlan {
    let is_spline = data.leader_type == Some(2);
    let mut strokes = Vec::new();
    for branch in &data.branches {
        for line in &branch.lines {
            let pts = build_branch_line_points(branch, line);
            if pts.len() >= 2 {
                strokes.push(MleaderStroke {
                    points: pts,
                    is_spline,
                });
            }
        }
    }

    let mut unsupported_content = None;
    let mut block_ref = None;
    let mut mtext_note = None;

    let is_block = data.content_type == Some(1)
        || data.has_block
        || (data.block_handle.is_some() && !data.has_mtext && data.mtext.is_none());
    let is_mtext = data.content_type == Some(2) || data.has_mtext || data.mtext.is_some();

    if data.content_type == Some(3) || data.content_type.is_some_and(|c| !(0..=2).contains(&c)) {
        unsupported_content = data.content_type;
    } else if is_block {
        if let Some(handle) = &data.block_handle {
            let content_s = data.content_scale.unwrap_or(1.0);
            let raw_scale = data.block_scale.unwrap_or([1.0, 1.0, 1.0]);
            let scale = [
                raw_scale[0] * content_s,
                raw_scale[1] * content_s,
                raw_scale[2] * content_s,
            ];
            block_ref = Some(MleaderBlockPlan {
                handle: handle.clone(),
                position: data
                    .block_position
                    .or(data.content_base)
                    .unwrap_or([0.0, 0.0, 0.0]),
                normal: data.block_normal.unwrap_or([0.0, 0.0, 1.0]),
                scale,
                rotation_rad: data.block_rotation_rad.unwrap_or(0.0),
            });
        } else {
            // Declared block content with missing handle.
            block_ref = Some(MleaderBlockPlan {
                handle: String::new(),
                position: data.content_base.unwrap_or([0.0, 0.0, 0.0]),
                normal: [0.0, 0.0, 1.0],
                scale: [1.0, 1.0, 1.0],
                rotation_rad: 0.0,
            });
        }
    } else if is_mtext {
        if let Some(raw) = &data.mtext {
            let cleaned = mtext::clean_dxf_text(raw, true);
            if !cleaned.is_empty() {
                let normal = data.text_normal.unwrap_or([0.0, 0.0, 1.0]);
                let rotation_rad = if let (Some(dir), Some((ax, ay, _))) =
                    (data.text_direction, space::arbitrary_axis_frame(normal))
                {
                    let x = dir[0] * ax[0] + dir[1] * ax[1] + dir[2] * ax[2];
                    let y = dir[0] * ay[0] + dir[1] * ay[1] + dir[2] * ay[2];
                    y.portable_atan2(x)
                } else {
                    data.text_rotation_rad.unwrap_or(0.0)
                };
                let height = data.text_height.map(|h| {
                    let s = data.content_scale.unwrap_or(1.0);
                    if s.is_finite() && s > 0.0 {
                        h * s
                    } else {
                        h
                    }
                });
                mtext_note = Some(MleaderNotePlan {
                    text: cleaned,
                    location: data
                        .text_location
                        .or(data.content_base)
                        .unwrap_or([0.0, 0.0, 0.0]),
                    normal,
                    rotation_rad,
                    height,
                });
            }
        }
    }

    MleaderContentPlan {
        strokes,
        unsupported_content,
        block_ref,
        mtext_note,
    }
}

/// Emits a `MULTILEADER` callout note PMI annotation.
pub(crate) fn emit_mleader_note(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    def_id: &ProductDefinitionId,
    next_pmi: &mut usize,
    note: &MleaderNotePlan,
    mm_per_unit: f64,
    override_flags: i64,
) -> Result<Option<PmiId>, CodecError> {
    let Some(plane) = space::ocs_plane_transform_mm(note.location, note.normal, mm_per_unit) else {
        return Ok(None);
    };
    let mut pres = Presentation::new(
        Some(note.text.clone()),
        Some(Placement::Plane {
            plane,
            at: FiniteVector::new([0.0, 0.0]),
            rotation: Angle::new(note.rotation_rad),
        }),
        Vec::new(),
    );
    pres.form = Some(PresentationForm::Note);
    if let Some(h) = note
        .height
        .and_then(|v| PositiveLength::new(v * mm_per_unit))
    {
        pres.text_style = Some(TextStyle {
            height: Some(h),
            ..TextStyle::new()
        });
    }
    let idx = *next_pmi;
    *next_pmi = next_pmi
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("DXF PMI id overflow".to_owned()))?;
    let pid = PmiId::mint(format!("dxf:model:pmi#{idx}"))
        .map_err(|e| CodecError::Malformed(format!("invalid pmi id: {e}")))?;
    let mut ann = PmiAnnotation::new(
        pid.clone(),
        vec![PmiTarget::Product {
            product: def_id.clone(),
        }
        .into()],
        PmiDefinition::Presentation(pres),
    );
    ann.name = Some("MULTILEADER_TEXT".to_owned());
    if override_flags != 0 {
        insert_opt(
            &mut ann.source_settings,
            "dxf:mleader_override_flags",
            NativeOption::Integer(Dimension::Literal(override_flags)),
        );
    }
    ctx.charge_entities(1, "DXF multileader note")?;
    ir.model.pmi.push(ann);
    Ok(Some(pid))
}

/// Placement context for emitting a `MULTILEADER` block-content occurrence.
#[derive(Clone, Copy)]
pub(crate) struct MleaderBlockTarget {
    pub(crate) def_idx: Option<usize>,
    pub(crate) mm_per_unit: f64,
    pub(crate) invisible: bool,
}

/// Emits a `MULTILEADER` block-content occurrence when its handle resolves.
pub(crate) fn emit_mleader_block(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    target: MleaderBlockTarget,
    next_occ: &mut usize,
    plan: &MleaderBlockPlan,
    resolved_block: Option<(&str, &ProductDefinitionId, [f64; 3])>,
) -> Result<Option<OccurrenceId>, CodecError> {
    let Some((bname, proto_id, base_point)) = resolved_block else {
        return Ok(None);
    };
    let Some(xform) = space::build_insert_transform(
        plan.position,
        base_point,
        plan.scale,
        plan.rotation_rad,
        plan.normal,
        [0.0, 0.0],
        target.mm_per_unit,
    ) else {
        return Ok(None);
    };
    let idx = *next_occ;
    *next_occ = next_occ
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("DXF occurrence id overflow".to_owned()))?;
    let occ_id = OccurrenceId::mint(format!("dxf:model:occurrence#{idx}"))
        .map_err(|e| CodecError::Malformed(format!("invalid occurrence id: {e}")))?;
    let mut occ = Occurrence::new(occ_id.clone(), proto_id.clone(), Some(xform));
    occ.name = Some(bname.to_owned());
    if target.invisible {
        occ.visible = Some(false);
    }
    ctx.charge_entities(1, "DXF multileader block occurrence")?;
    ir.model.occurrences.push(occ);
    if let Some(idx) = target.def_idx {
        ir.model.product_definitions[idx]
            .occurrences
            .push(occ_id.clone());
    }
    Ok(Some(occ_id))
}

/// Lowers one DXF `VIEWPORT` entity into a [`cadmpeg_ir::views::SavedView`]
/// when it is a model-view viewport (`id != 1`). Returns `true` if the viewport
/// carries per-viewport frozen layer overrides.
pub(crate) fn lower_viewport(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    def_id: &ProductDefinitionId,
    next_view: &mut usize,
    vp: &ViewportData,
    mm_per_unit: f64,
    _common: &EntityCommon,
) -> Result<bool, CodecError> {
    let has_frozen = !vp.frozen_layers.is_empty();
    let idx = *next_view;
    let Ok(sv_id) = SavedViewId::mint(format!("dxf:model:saved-view#{idx}")) else {
        return Ok(has_frozen);
    };
    if let Some(sv) = viewport::build_saved_view(sv_id, def_id, vp, mm_per_unit) {
        *next_view = next_view
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF saved view id overflow".to_owned()))?;
        ctx.charge_entities(1, "DXF viewport saved view")?;
        ir.model.saved_views.push(sv);
    }
    Ok(has_frozen)
}

/// Builds a case-insensitive handle -> block-name lookup combining
/// `TABLES`/`BLOCK_RECORD` entries and `BLOCK` header handles (`5`).
pub(crate) fn build_block_handle_map(
    block_records: &[(String, String)],
    blocks: &[crate::model::BlockRecord],
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (handle, name) in block_records {
        let h = normalize_handle(handle);
        if !h.is_empty() && !name.is_empty() {
            map.insert(h, name.to_ascii_lowercase());
        }
    }
    for b in blocks {
        if let Some(handle) = &b.handle {
            let h = normalize_handle(handle);
            if !h.is_empty() && !b.name.is_empty() {
                map.entry(h).or_insert_with(|| b.name.to_ascii_lowercase());
            }
        }
    }
    map
}

pub(crate) fn normalize_handle(handle: &str) -> String {
    let trimmed = handle.trim().trim_start_matches('0');
    if trimmed.is_empty() {
        if handle.trim().is_empty() {
            String::new()
        } else {
            "0".to_owned()
        }
    } else {
        trimmed.to_ascii_uppercase()
    }
}

fn insert_opt(map: &mut NativeOptions, key: &str, value: NativeOption) {
    if let Ok(name) = CodecName::try_from(key.to_owned()) {
        map.insert(name, value);
    }
}
