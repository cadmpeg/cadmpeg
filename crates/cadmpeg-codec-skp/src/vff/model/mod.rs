// SPDX-License-Identifier: Apache-2.0
//! `model.dat` TLV decoding into [`SkpModel`] with deferred reference records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;

use crate::loss::SkpLossCode;
use crate::model::{
    ArcParams, AttrValue, CurveKind, DefIdx, DiagnosticKind, DrawFlags, InstanceKind,
    LayerFolderIdx, LayerIdx, MaterialIdx, SceneIdx, SkpModel, SkpTransform, Span, UvMapping,
    VertexIdx,
};

use super::tags::{
    TAG_AXES, TAG_CAMERA_MODEL, TAG_CLASSIFICATIONS, TAG_DEFINITIONS, TAG_DEF_BEHAVIOUR,
    TAG_DIM_STYLE, TAG_ENTITIES, TAG_ENTITY_ATTRS, TAG_ENTITY_BASE, TAG_ENTITY_ID, TAG_FLAGS,
    TAG_FONTS, TAG_FRONT_MATERIAL, TAG_LAYERS, TAG_LAYER_REF, TAG_LINE_STYLES, TAG_MATERIALS,
    TAG_MODEL_PROPS, TAG_MODEL_ROOT, TAG_OPTIONS_MODEL, TAG_PAGES_MODEL, TAG_RENDERING,
    TAG_ROOT_NATIVE_FLAG, TAG_ROOT_NATIVE_WORD, TAG_SHADOWS, TAG_STYLES, TAG_TEXT_STYLE,
    TAG_WATERMARK_LIST, TAG_WATERMARK_MGR, TAG_WATERMARK_SELECTED,
};
mod attrs;
mod geometry;
mod looks;
mod notes;

use super::tlv::{draw_flags_from_u8, is_all_zero, next_tlv, next_tlv_soft, read_var_le_u64};
use super::{
    VffModelSummary, MAX_MODEL_TLV_NODES, MAX_UNKNOWN_TLV_RECORDS, MAX_UNMAPPED_TAG_KINDS,
    MAX_VFF_TLV_DEPTH,
};

/// Relative semi-axis mismatch above which an arc frame is treated as elliptical.
pub(super) const ELLIPSE_RADIUS_REL_TOL: f64 = 1e-6;

// ---------------------------------------------------------------------------
// Deferred reference resolution records
// ---------------------------------------------------------------------------

pub(super) struct PendingEdge {
    pub(super) def: DefIdx,
    pub(super) entity_id: u64,
    pub(super) start_vid: Option<u64>,
    pub(super) end_vid: Option<u64>,
    pub(super) curve_id: Option<u64>,
    pub(super) mat_id: Option<u64>,
    pub(super) layer_id: Option<u64>,
    pub(super) flags: DrawFlags,
    pub(super) attr_dicts: Span,
}

pub(super) struct PendingEdgeUse {
    pub(super) edge_id: u64,
    pub(super) reversed: bool,
}

pub(super) struct PendingFace {
    pub(super) def: DefIdx,
    pub(super) entity_id: u64,
    pub(super) plane: [f64; 4],
    pub(super) loops: Vec<Vec<PendingEdgeUse>>,
    pub(super) front_mat_id: Option<u64>,
    pub(super) back_mat_id: Option<u64>,
    pub(super) uv_mappings: [Option<UvMapping>; 2],
    pub(super) layer_id: Option<u64>,
    pub(super) flags: DrawFlags,
    pub(super) attr_dicts: Span,
}

pub(super) struct PendingCurve {
    pub(super) def: DefIdx,
    pub(super) entity_id: u64,
    pub(super) kind: CurveKind,
    pub(super) arc: Option<ArcParams>,
    pub(super) attr_dicts: Span,
}

pub(super) struct PendingInstance {
    pub(super) owner: DefIdx,
    pub(super) entity_id: u64,
    pub(super) kind: InstanceKind,
    pub(super) def_id: u64,
    pub(super) transform: SkpTransform,
    pub(super) name: Option<String>,
    pub(super) guid: Option<[u8; 16]>,
    pub(super) mat_id: Option<u64>,
    pub(super) layer_id: Option<u64>,
    pub(super) flags: DrawFlags,
    pub(super) attr_dicts: Span,
}

pub(super) struct PendingLayerRefs {
    pub(super) layer: LayerIdx,
    pub(super) line_style_id: Option<u64>,
    pub(super) material_idx: Option<MaterialIdx>,
}

pub(super) struct PendingSceneRefs {
    pub(super) scene: SceneIdx,
    pub(super) style_id: Option<u64>,
}

pub(super) struct PendingTextRefs {
    pub(super) def: DefIdx,
    pub(super) idx: usize,
    pub(super) font_id: Option<u64>,
    pub(super) mat_id: Option<u64>,
    pub(super) layer_id: Option<u64>,
}

pub(super) struct PendingDimRefs {
    pub(super) def: DefIdx,
    pub(super) idx: usize,
    pub(super) font_id: Option<u64>,
    pub(super) mat_id: Option<u64>,
    pub(super) layer_id: Option<u64>,
}

pub(super) struct PendingGuideRefs {
    pub(super) def: DefIdx,
    pub(super) is_line: bool,
    pub(super) idx: usize,
    pub(super) layer_id: Option<u64>,
}

pub(super) struct PendingSectionRefs {
    pub(super) def: DefIdx,
    pub(super) idx: usize,
    pub(super) layer_id: Option<u64>,
}

pub(super) struct VffBuilder {
    pub(super) model: SkpModel,
    pub(super) pending_edges: Vec<PendingEdge>,
    pub(super) pending_faces: Vec<PendingFace>,
    pub(super) pending_curves: Vec<PendingCurve>,
    pub(super) pending_instances: Vec<PendingInstance>,
    pub(super) pending_layers: Vec<PendingLayerRefs>,
    pub(super) pending_layer_folders: Vec<(LayerFolderIdx, Vec<u64>)>,
    pub(super) pending_scenes: Vec<PendingSceneRefs>,
    pub(super) pending_texts: Vec<PendingTextRefs>,
    pub(super) pending_dims: Vec<PendingDimRefs>,
    pub(super) pending_guides: Vec<PendingGuideRefs>,
    pub(super) pending_sections: Vec<PendingSectionRefs>,
    pub(super) pending_active_layer: Option<u64>,
    pub(super) pending_active_scene: Option<u64>,
    pub(super) pending_selected_style: Option<u64>,
    pub(super) working_style_name: Option<String>,
    pub(super) pending_active_sections: BTreeMap<DefIdx, u64>,
    /// Per-definition local vertex maps for fast O(1) edge vertex resolution.
    pub(super) def_vertices: Vec<HashMap<u64, VertexIdx>>,
    pub(super) node_budget: WorkBudget,
    pub(super) unknown_budget: WorkBudget,
    pub(super) node_capped: bool,
    pub(super) unknown_capped: bool,
    pub(super) unmapped_tags: BTreeMap<(&'static str, u16), u64>,
    pub(super) unmapped_ro_count: u64,
    pub(super) unknown_overflow_count: u64,
    pub(super) native_flag_020c_count: u64,
    pub(super) native_word_020d_count: u64,
    pub(super) unmapped_ro_tags: BTreeSet<u16>,
    pub(super) polyline3d_skipped: u64,
}

#[derive(Default)]
pub(super) struct DrawingHeader {
    pub(super) entity_id: u64,
    pub(super) mat_id: Option<u64>,
    pub(super) layer_id: Option<u64>,
    pub(super) flags: DrawFlags,
    pub(super) attr_dicts: Span,
}

pub(super) type ParsedAttrDict = (String, Vec<(String, AttrValue)>);

impl VffBuilder {
    pub(super) fn new(model: SkpModel) -> Self {
        Self {
            model,
            pending_edges: Vec::new(),
            pending_faces: Vec::new(),
            pending_curves: Vec::new(),
            pending_instances: Vec::new(),
            pending_layers: Vec::new(),
            pending_layer_folders: Vec::new(),
            pending_scenes: Vec::new(),
            pending_texts: Vec::new(),
            pending_dims: Vec::new(),
            pending_guides: Vec::new(),
            pending_sections: Vec::new(),
            pending_active_layer: None,
            pending_active_scene: None,
            pending_selected_style: None,
            working_style_name: None,
            pending_active_sections: BTreeMap::new(),
            def_vertices: vec![HashMap::new()],
            node_budget: WorkBudget::new(MAX_MODEL_TLV_NODES),
            unknown_budget: WorkBudget::new(MAX_UNKNOWN_TLV_RECORDS),
            node_capped: false,
            unknown_capped: false,
            unmapped_tags: BTreeMap::new(),
            unmapped_ro_count: 0,
            unknown_overflow_count: 0,
            native_flag_020c_count: 0,
            native_word_020d_count: 0,
            unmapped_ro_tags: BTreeSet::new(),
            polyline3d_skipped: 0,
        }
    }

    pub(super) fn next_tlv<'a>(
        &mut self,
        cursor: &mut View<'a>,
        context: &str,
    ) -> Option<(u16, View<'a>)> {
        if !self.node_budget.charge() {
            if !self.node_capped {
                self.node_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("{context}: model TLV node cap reached"),
                    None,
                );
            }
            cursor.seek_to_end();
            return None;
        }
        next_tlv_soft(cursor, &mut self.model, context)
    }

    pub(super) fn note_unmapped(&mut self, scope: &'static str, tag: u16) {
        if !self.unknown_budget.charge() {
            if !self.unknown_capped {
                self.unknown_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    format!("{scope}: unknown/unmapped TLV record cap reached"),
                    None,
                );
            }
            if let Some(next) = self.unknown_overflow_count.checked_add(1) {
                self.unknown_overflow_count = next;
            }
            return;
        }
        let key = (scope, tag);
        if self.unmapped_tags.len() < MAX_UNMAPPED_TAG_KINDS
            || self.unmapped_tags.contains_key(&key)
        {
            let count = self.unmapped_tags.entry(key).or_insert(0);
            if let Some(next) = count.checked_add(1) {
                *count = next;
            } else if let Some(overflow) = self.unknown_overflow_count.checked_add(1) {
                self.unknown_overflow_count = overflow;
            }
        } else if let Some(next) = self.unknown_overflow_count.checked_add(1) {
            self.unknown_overflow_count = next;
        }
    }

    pub(super) fn note_unmapped_ro(&mut self, tag: u16) {
        if let Some(next) = self.unmapped_ro_count.checked_add(1) {
            self.unmapped_ro_count = next;
        }
        if !self.unknown_budget.charge() {
            if !self.unknown_capped {
                self.unknown_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    "rendering-option: unknown TLV record cap reached",
                    None,
                );
            }
            return;
        }
        if self.unmapped_ro_tags.len() < MAX_UNMAPPED_TAG_KINDS {
            self.unmapped_ro_tags.insert(tag);
        }
    }

    fn root_behaviour_has_nonzero(&mut self, mut payload: View<'_>) -> bool {
        while let Some((tag, mut inner)) = self.next_tlv(&mut payload, "root behaviour") {
            if tag != TAG_DEF_BEHAVIOUR {
                continue;
            }
            while let Some((_ft, fval)) = self.next_tlv(&mut inner, "root behaviour field") {
                if !is_all_zero(fval.window()) {
                    return true;
                }
            }
        }
        false
    }

    fn is_empty_watermark_manager(&mut self, mut payload: View<'_>) -> bool {
        let mut saw_container = false;
        loop {
            if !self.node_budget.charge() {
                if !self.node_capped {
                    self.node_capped = true;
                    self.model.push_diagnostic(
                        DiagnosticKind::ScanCapped,
                        "watermark: model TLV node cap reached".to_owned(),
                        None,
                    );
                }
                return false;
            }
            let Ok(next) = next_tlv(&mut payload) else {
                return false;
            };
            let Some((tag, mut inner)) = next else {
                break;
            };
            if tag != TAG_WATERMARK_MGR || saw_container {
                return false;
            }
            saw_container = true;
            loop {
                if !self.node_budget.charge() {
                    if !self.node_capped {
                        self.node_capped = true;
                        self.model.push_diagnostic(
                            DiagnosticKind::ScanCapped,
                            "watermark field: model TLV node cap reached".to_owned(),
                            None,
                        );
                    }
                    return false;
                }
                let Ok(child) = next_tlv(&mut inner) else {
                    return false;
                };
                let Some((child_tag, child_val)) = child else {
                    break;
                };
                match child_tag {
                    TAG_WATERMARK_LIST if child_val.is_empty() => {}
                    TAG_WATERMARK_SELECTED
                        if child_val.window().len() == 4 && is_all_zero(child_val.window()) => {}
                    _ => return false,
                }
            }
            if !inner.is_empty() {
                return false;
            }
        }
        payload.is_empty()
    }

    pub(super) fn enter_tlv_depth(&mut self, depth: usize, op: &str) -> bool {
        if depth > MAX_VFF_TLV_DEPTH {
            self.model
                .push_diagnostic(DiagnosticKind::NestingExceeded, op.to_owned(), None);
            return false;
        }
        true
    }

    pub(super) fn parse_model_dat(
        &mut self,
        ctx: &DecodeContext<'_>,
        view: View<'_>,
        budget: &WorkBudget,
    ) -> Result<VffModelSummary, CodecError> {
        let mut cursor = view;
        let Some((root_tag, mut root_body)) = next_tlv(&mut cursor)? else {
            return Err(CodecError::malformed("model.dat is empty"));
        };
        if root_tag != TAG_MODEL_ROOT {
            return Err(CodecError::malformed(format_args!(
                "model.dat root tag 0x{root_tag:04x} is not 0x{TAG_MODEL_ROOT:04x}"
            )));
        }
        if !cursor.is_empty() {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                format!(
                    "model.dat has {} trailing byte(s) after root 0x{TAG_MODEL_ROOT:04x}",
                    cursor.remaining()
                ),
                None,
            );
        }
        let _root_depth = ctx.enter_nested("skp model.dat root")?;
        let mut section_count = 0usize;
        let mut scan_capped = false;

        while let Some((tag, payload)) = self.next_tlv(&mut root_body, "model.dat") {
            if !budget.charge() {
                scan_capped = true;
                self.model.push_diagnostic(
                    DiagnosticKind::ScanCapped,
                    "model.dat top-level section cap reached",
                    None,
                );
                break;
            }
            let Some(next) = section_count.checked_add(1) else {
                scan_capped = true;
                break;
            };
            section_count = next;
            let section_result = ctx.run_part(|| match tag {
                TAG_ENTITIES => self.parse_entities_section(ctx, payload, 1),
                TAG_MATERIALS => self.parse_materials_section(ctx, payload, 1),
                TAG_LAYERS => self.parse_layers_section(ctx, payload, 1),
                TAG_DEFINITIONS => self.parse_definitions_section(ctx, payload, 1),
                TAG_CAMERA_MODEL => self
                    .parse_camera_wrapper(ctx, payload, 1)
                    .map(|camera| self.model.camera = camera),
                TAG_RENDERING => self
                    .parse_rendering_wrapper(ctx, payload, 1)
                    .map(|options| self.model.rendering_options = options),
                TAG_AXES => self
                    .parse_axes_wrapper(ctx, payload, 1)
                    .map(|axes| self.model.axes = axes),
                TAG_FONTS => self.parse_fonts_section(ctx, payload, 1),
                TAG_TEXT_STYLE => self.parse_text_style_wrapper(ctx, payload, 1),
                TAG_DIM_STYLE => self.parse_dim_style_wrapper(ctx, payload, 1),
                TAG_OPTIONS_MODEL => self.parse_options_section(ctx, payload, 1),
                TAG_SHADOWS => self
                    .parse_shadows_wrapper(ctx, payload, 1)
                    .map(|shadows| self.model.shadows = shadows),
                TAG_STYLES => self.parse_styles_section(ctx, payload, 1),
                TAG_PAGES_MODEL => self.parse_pages_section(ctx, payload, 1),
                TAG_LINE_STYLES => self.parse_line_styles_section(ctx, payload, 1),
                TAG_MODEL_PROPS => self
                    .parse_attr_list(ctx, payload, 1, None)
                    .map(|attrs| self.model.model_attr_dicts = attrs),
                TAG_CLASSIFICATIONS => self.parse_classifications_section(ctx, payload, 1),
                TAG_ROOT_NATIVE_FLAG => {
                    if let Some(next) = self.native_flag_020c_count.checked_add(1) {
                        self.native_flag_020c_count = next;
                    }
                    Ok(())
                }
                TAG_ROOT_NATIVE_WORD => {
                    if let Some(next) = self.native_word_020d_count.checked_add(1) {
                        self.native_word_020d_count = next;
                    }
                    Ok(())
                }
                0x0063 | 0x01F5 | 0x020A | 0x020F => Ok(()),
                0x0201 => {
                    if !payload.is_empty() {
                        self.note_unmapped("root", tag);
                    }
                    Ok(())
                }
                0x0203 => {
                    if !self.is_empty_watermark_manager(payload) {
                        self.note_unmapped("root", tag);
                    }
                    Ok(())
                }
                0x020E => {
                    if self.root_behaviour_has_nonzero(payload) {
                        self.note_unmapped("root", tag);
                    }
                    Ok(())
                }
                0x0210 | 0x0211 | 0x0213 => {
                    if payload.window().len() > 12 {
                        self.note_unmapped("root", tag);
                    }
                    Ok(())
                }
                0x0214 => {
                    if !is_all_zero(payload.window()) {
                        self.note_unmapped("root", tag);
                    }
                    Ok(())
                }
                0x0215 | 0x0218 => {
                    if payload.window().len() > 6 {
                        self.note_unmapped("root", tag);
                    }
                    Ok(())
                }
                other => {
                    self.note_unmapped("root", other);
                    Ok(())
                }
            })?;
            if let Err(error) = section_result {
                let kind = if matches!(error, CodecError::ResourceLimit(_)) {
                    DiagnosticKind::NestingExceeded
                } else {
                    DiagnosticKind::MalformedRecord
                };
                self.model.push_diagnostic(
                    kind,
                    format!("model.dat section 0x{tag:04x} skipped: {error}"),
                    None,
                );
            }
        }
        Ok(VffModelSummary {
            section_count,
            scan_capped: scan_capped || self.node_capped,
        })
    }

    pub(super) fn parse_entity_base(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        mut uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<(u64, Span), CodecError> {
        if !self.enter_tlv_depth(depth, "entity base") {
            return Ok((0, Span::EMPTY));
        }
        let _d = ctx.enter_nested("skp entity base")?;
        let mut eid = 0_u64;
        let mut attrs = Span::EMPTY;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "entity base") {
            match tag {
                TAG_ENTITY_ID => {
                    if let Some(id) = read_var_le_u64(val.window()) {
                        eid = id;
                    }
                }
                TAG_ENTITY_ATTRS => {
                    attrs = self.parse_attr_list(
                        ctx,
                        val,
                        add_depth(depth, 1)?,
                        uv_out.as_deref_mut(),
                    )?;
                }
                _ => {}
            }
        }
        Ok((eid, attrs))
    }

    pub(super) fn parse_drawing_header(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        mut uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<DrawingHeader, CodecError> {
        if !self.enter_tlv_depth(depth, "drawing header") {
            return Ok(DrawingHeader::default());
        }
        let _d = ctx.enter_nested("skp drawing header")?;
        let mut hdr = DrawingHeader::default();
        while let Some((tag, val)) = self.next_tlv(&mut payload, "drawing") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) = self.parse_entity_base(
                        ctx,
                        val,
                        add_depth(depth, 1)?,
                        uv_out.as_deref_mut(),
                    )?;
                    hdr.entity_id = id;
                    hdr.attr_dicts = attrs;
                }
                TAG_FRONT_MATERIAL => hdr.mat_id = read_var_le_u64(val.window()),
                TAG_LAYER_REF => hdr.layer_id = read_var_le_u64(val.window()),
                TAG_FLAGS => {
                    if let Some(&b) = val.window().first() {
                        hdr.flags = draw_flags_from_u8(b);
                    }
                }
                _ => {}
            }
        }
        Ok(hdr)
    }
}

pub(super) fn add_depth(depth: usize, delta: usize) -> Result<usize, CodecError> {
    depth
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed("skp VFF TLV depth overflow"))
}

pub(super) fn summarize_diagnostics(
    state: &VffBuilder,
    meta: Option<&super::VffMetaSummary>,
    losses: &mut Vec<LossNote>,
) {
    let model = &state.model;
    let mut counts: BTreeMap<DiagnosticKind, u64> = BTreeMap::new();
    for diag in &model.diagnostics {
        let count = counts.entry(diag.kind).or_insert(0);
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }
    for (kind, count) in counts {
        let code = match kind {
            DiagnosticKind::TruncatedRecord
            | DiagnosticKind::MalformedRecord
            | DiagnosticKind::DuplicateEntityId
            | DiagnosticKind::ResourceSkipped => SkpLossCode::RecordMalformed,
            DiagnosticKind::DanglingReference => SkpLossCode::DanglingReference,
            DiagnosticKind::CycleSkipped => SkpLossCode::DefinitionCycle,
            DiagnosticKind::NestingExceeded => SkpLossCode::NestingLimit,
            DiagnosticKind::XmlError => SkpLossCode::MaterialXmlUnreadable,
            DiagnosticKind::TextureError => SkpLossCode::TextureUnreadable,
            DiagnosticKind::ScanCapped => SkpLossCode::ModelScanCapped,
        };
        losses.push(code.note(format!("{count} VFF diagnostic(s) of kind {kind:?}")));
    }
    if model.dropped_diagnostics > 0 {
        losses.push(SkpLossCode::ModelScanCapped.note(format!(
            "{} additional VFF diagnostic(s) dropped past cap",
            model.dropped_diagnostics
        )));
    }
    if state.polyline3d_skipped > 0 {
        losses.push(
            SkpLossCode::PolylineSkipped
                .note(format!(
                    "{} VFF Polyline3d record(s) skipped",
                    state.polyline3d_skipped
                ))
                .with_count(state.polyline3d_skipped),
        );
    }
    for ((scope, tag), count) in &state.unmapped_tags {
        losses.push(SkpLossCode::RecordUnsupported.note(format!(
            "{scope} tag 0x{tag:04x}: {count} record(s) skipped"
        )));
    }
    if state.unknown_overflow_count > 0 {
        losses.push(
            SkpLossCode::RecordUnsupported
                .note(format!(
                    "{} additional unmapped VFF TLV record(s) skipped",
                    state.unknown_overflow_count
                ))
                .with_count(state.unknown_overflow_count),
        );
    }
    let mut native_parts: Vec<String> = Vec::new();
    let mut native_total: Option<u64> = Some(0);
    if let Some(meta) = meta {
        if meta.native_flag_0070_count > 0 {
            native_parts.push(format!("meta 0x0070 ({})", meta.native_flag_0070_count));
            native_total = native_total.and_then(|t| t.checked_add(meta.native_flag_0070_count));
        }
    }
    if state.native_flag_020c_count > 0 {
        native_parts.push(format!("root 0x020c ({})", state.native_flag_020c_count));
        native_total = native_total.and_then(|t| t.checked_add(state.native_flag_020c_count));
    }
    if state.native_word_020d_count > 0 {
        native_parts.push(format!("root 0x020d ({})", state.native_word_020d_count));
        native_total = native_total.and_then(|t| t.checked_add(state.native_word_020d_count));
    }
    if state.unmapped_ro_count > 0 {
        native_parts.push(format!(
            "rendering-option: {} record(s) across {} tag(s) skipped",
            state.unmapped_ro_count,
            state.unmapped_ro_tags.len()
        ));
        native_total = native_total.and_then(|t| t.checked_add(state.unmapped_ro_count));
    }
    if !native_parts.is_empty() {
        let mut note = SkpLossCode::RecordUnsupported
            .note(format!(
                "native metadata/display records not transferred: {}",
                native_parts.join("; ")
            ))
            .with_severity(Severity::Info);
        if let Some(total) = native_total {
            note = note.with_count(total);
        }
        losses.push(note);
    }
}
