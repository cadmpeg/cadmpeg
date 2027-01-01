// SPDX-License-Identifier: Apache-2.0
//! Lowers parsed `AutoCAD` `.dxf` tables, blocks, entities, layers, colors,
//! and annotations into canonical `cadmpeg-ir` (`CadIr`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AppearanceId, BodyId, CurveId, EdgeId, LayerId, OccurrenceId, PmiId, PointId,
    ProductDefinitionId, RegionId, ShellId, TessellationId, VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{
    DimensionDisplay, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint3, FiniteVector, NonzeroVector, ParameterInterval, PositiveLength,
};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::acis_lower::{self, AcdsBinder, AcisStreamSpec, DrawingScale};
use crate::dimstyle::{DimStyleOverrides, DimStyleRecord};
use crate::loss::DxfLossCode;
use crate::lower_extra::{
    compute_dimension_measurement, dimension_kind_and_quantity, project_wcs_to_frame,
    split_dim_affixes, DimMeasureInput,
};
use crate::model::{
    AcisEntityKind, DxfEntity, EntityCommon, HatchEdge, HatchPath, HatchPathKind, LayerRecord,
    LwVertex, PolyVertex,
};
use crate::palette;
use crate::sections::DxfDocument;
use crate::space::{self, DrawingUnits};
use crate::spline;
use crate::tolerance::{self, ToleranceLowerInput, ToleranceLowerSink};
use crate::wave3_lower;

/// Maximum occurrences emitted for a single arrayed `INSERT` (`MINSERT`).
// resource-cap: MAX_MINSERT_CELLS = 2
const MAX_MINSERT_CELLS: usize = 16_384;

/// Angular tolerance treating a conic span as a full revolution.
const FULL_TURN_TOL_RAD: f64 = 1.0e-9;

/// Minimum segment length for distinct polyline/line endpoints (mm).
const MIN_LENGTH_MM: f64 = 1.0e-12;

/// Summary produced by lowering a [`DxfDocument`] into [`CadIr`].
#[derive(Debug, Default)]
pub(crate) struct LowerStats {
    pub(crate) unit_label: Option<&'static str>,
}

struct Lowerer<'a> {
    ctx: &'a DecodeContext<'a>,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    mm_per_unit: f64,
    units_unstated: bool,
    layer_info: HashMap<String, LayerRecord>,
    layer_ids: HashMap<String, LayerId>,
    layer_items: BTreeMap<String, BTreeSet<PresentationItem>>,
    color_appearances: HashMap<[u8; 3], AppearanceId>,
    dimstyles: HashMap<String, DimStyleRecord>,
    block_defs: HashMap<String, (ProductDefinitionId, [f64; 3], usize)>,
    block_handles: BTreeMap<String, String>,
    datum_ids: BTreeMap<(String, String), PmiId>,
    def_indices: HashMap<ProductDefinitionId, usize>,
    next_body: usize,
    next_curve: usize,
    next_vertex: usize,
    next_tess: usize,
    next_pmi: usize,
    next_occ: usize,
    next_view: usize,
    next_acis: usize,
    degenerate_count: usize,
    invalid_block_count: usize,
    cyclic_block_count: usize,
    hatch_fill_count: usize,
    ray_unbounded_count: usize,
    xline_unbounded_count: usize,
    tolerance_unrecognized_count: usize,
    tolerance_malformed_count: usize,
    mleader_unsupported_count: usize,
    mleader_unresolved_block_count: usize,
    viewport_frozen_layer_count: usize,
    minsert_capped: bool,
}

/// Lowers `doc` into `ir`, returning the length unit that the file states.
pub(crate) fn lower_document(
    ctx: &DecodeContext<'_>,
    doc: &DxfDocument,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<LowerStats, CodecError> {
    let (units, unit_sys, mm_per_unit) =
        DrawingUnits::resolve(doc.header.insunits, doc.header.measurement);
    let units_unstated = matches!(units, DrawingUnits::Unstated);
    let unit_label = unit_sys.and_then(|s| match s.length {
        cadmpeg_ir::design::units::UnitSymbol::In => Some("in"),
        cadmpeg_ir::design::units::UnitSymbol::Ft => Some("ft"),
        cadmpeg_ir::design::units::UnitSymbol::Mi => Some("mi"),
        cadmpeg_ir::design::units::UnitSymbol::Mm => Some("mm"),
        cadmpeg_ir::design::units::UnitSymbol::Cm => Some("cm"),
        cadmpeg_ir::design::units::UnitSymbol::M => Some("m"),
        cadmpeg_ir::design::units::UnitSymbol::Km => Some("km"),
        cadmpeg_ir::design::units::UnitSymbol::Yd => Some("yd"),
        cadmpeg_ir::design::units::UnitSymbol::Nm => Some("nm"),
        cadmpeg_ir::design::units::UnitSymbol::Um => Some("um"),
        _ => None,
    });

    let root_id = ProductDefinitionId::mint("dxf:model:product-definition#root")
        .map_err(|e| CodecError::Malformed(format!("invalid root definition id: {e}")))?;
    let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root_def);

    let mut layer_info: HashMap<String, LayerRecord> = HashMap::new();
    for lay in &doc.layers {
        layer_info.insert(lay.name.to_ascii_lowercase(), lay.clone());
    }
    if !layer_info.contains_key("0") {
        let mut default_lay = LayerRecord::new();
        default_lay.name.push('0');
        layer_info.insert("0".to_owned(), default_lay);
    }

    let mut dimstyles: HashMap<String, DimStyleRecord> = HashMap::new();
    for ds in &doc.dimstyles {
        dimstyles.insert(ds.name.to_ascii_lowercase(), ds.clone());
    }
    let block_handles = wave3_lower::build_block_handle_map(&doc.block_records, &doc.blocks);

    let mut lowerer = Lowerer {
        ctx,
        ir,
        losses,
        mm_per_unit,
        units_unstated,
        layer_info,
        layer_ids: HashMap::new(),
        layer_items: BTreeMap::new(),
        color_appearances: HashMap::new(),
        dimstyles,
        block_defs: HashMap::new(),
        block_handles,
        datum_ids: BTreeMap::new(),
        def_indices: HashMap::new(),
        next_body: 0,
        next_curve: 0,
        next_vertex: 0,
        next_tess: 0,
        next_pmi: 0,
        next_occ: 0,
        next_view: 0,
        next_acis: 0,
        degenerate_count: 0,
        invalid_block_count: 0,
        cyclic_block_count: 0,
        hatch_fill_count: 0,
        ray_unbounded_count: 0,
        xline_unbounded_count: 0,
        tolerance_unrecognized_count: 0,
        tolerance_malformed_count: 0,
        mleader_unsupported_count: 0,
        mleader_unresolved_block_count: 0,
        viewport_frozen_layer_count: 0,
        minsert_capped: false,
    };
    lowerer.def_indices.insert(root_id.clone(), 0);

    // Pre-create layer IDs in deterministic sorted order.
    let mut layer_names: Vec<String> = lowerer
        .layer_info
        .values()
        .map(|l| l.name.clone())
        .collect();
    layer_names.sort();
    for (idx, name) in layer_names.iter().enumerate() {
        let lid = LayerId::mint(format!("dxf:model:layer#{idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid layer id: {e}")))?;
        lowerer.layer_ids.insert(name.to_ascii_lowercase(), lid);
    }

    // Create ProductDefinition for each non-empty, unique block name.
    let mut block_names: Vec<String> = Vec::with_capacity(doc.blocks.len());
    for (idx, block) in doc.blocks.iter().enumerate() {
        let key = block.name.to_ascii_lowercase();
        if key.is_empty() || lowerer.block_defs.contains_key(&key) {
            block_names.push(String::new());
            continue;
        }
        let def_id = ProductDefinitionId::mint(format!("dxf:model:product-definition#block-{idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid block definition id: {e}")))?;
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.title = Some(block.name.clone());
        def.kind = Some(ProductDefinitionKind::Part);
        let def_idx = lowerer.ir.model.product_definitions.len();
        lowerer.ir.model.product_definitions.push(def);
        lowerer.def_indices.insert(def_id.clone(), def_idx);
        lowerer
            .block_defs
            .insert(key.clone(), (def_id, block.base_point, idx));
        block_names.push(key);
    }

    // Compute paper-space entities lazily into a dedicated definition if present.
    let has_paper_space = doc.entities.iter().any(is_paper_space_entity);
    let pspace_id = if has_paper_space {
        let pid = ProductDefinitionId::mint("dxf:model:product-definition#paper-space")
            .map_err(|e| CodecError::Malformed(format!("invalid paper-space id: {e}")))?;
        let mut pdef = ProductDefinition::new(pid.clone(), Storage::Embedded);
        pdef.title = Some("Paper Space".to_owned());
        pdef.kind = Some(ProductDefinitionKind::Part);
        let idx = lowerer.ir.model.product_definitions.len();
        lowerer.ir.model.product_definitions.push(pdef);
        lowerer.def_indices.insert(pid.clone(), idx);
        Some(pid)
    } else {
        None
    };

    // Build block adjacency map for cycle detection before emitting occurrences.
    let block_edges: HashMap<String, Vec<String>> = doc
        .blocks
        .iter()
        .map(|b| {
            let key = b.name.to_ascii_lowercase();
            let refs = b
                .entities
                .iter()
                .filter_map(|e| match e {
                    DxfEntity::Insert { block_name, .. } => Some(block_name.to_ascii_lowercase()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            (key, refs)
        })
        .collect();

    // Count ACIS entities without inline SAT so ACDSDATA single-payload fallback
    // only activates when unambiguously unique.
    let external_acis_count = doc
        .blocks
        .iter()
        .flat_map(|b| b.entities.iter())
        .chain(doc.entities.iter())
        .filter(|e| matches!(e, DxfEntity::Acis { sat_bytes, .. } if sat_bytes.is_empty()))
        .count();
    let mut acds_binder = AcdsBinder::new(&doc.acds_records, external_acis_count);

    // Lower block definitions first.
    for (idx, block) in doc.blocks.iter().enumerate() {
        let key = &block_names[idx];
        if key.is_empty() {
            continue;
        }
        let Some((def_id, _, _)) = lowerer.block_defs.get(key).cloned() else {
            continue;
        };
        for ent in &block.entities {
            lowerer.lower_entity(&def_id, Some(key), &block_edges, &mut acds_binder, ent)?;
        }
    }

    // Lower ENTITIES (model space vs paper space flag 67).
    for ent in &doc.entities {
        let target_def = if is_paper_space_entity(ent) {
            pspace_id.as_ref().unwrap_or(&root_id)
        } else {
            &root_id
        };
        lowerer.lower_entity(target_def, None, &block_edges, &mut acds_binder, ent)?;
    }

    acds_binder.report_unmatched(lowerer.losses);

    // Refine definition kinds now that occurrences are attached.
    for def in &mut lowerer.ir.model.product_definitions {
        if !def.occurrences.is_empty() {
            def.kind = Some(ProductDefinitionKind::Assembly);
        }
    }

    // Emit PresentationLayer entries.
    for name in layer_names {
        let key = name.to_ascii_lowercase();
        let Some(lid) = lowerer.layer_ids.get(&key).cloned() else {
            continue;
        };
        let mut layer = PresentationLayer::new(lid, name);
        if let Some(info) = lowerer.layer_info.get(&key) {
            layer.visible = Some(info.is_visible());
        }
        if let Some(items) = lowerer.layer_items.remove(&key) {
            layer.items = items.into_iter().map(Into::into).collect();
        }
        lowerer.ir.model.presentation_layers.push(layer);
    }

    // Flush honest structured losses.
    if lowerer.degenerate_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::EntityDegenerate.note(format!(
                "{} DXF entity record(s) were degenerate or had invalid normals and were skipped",
                lowerer.degenerate_count
            )));
    }
    if lowerer.invalid_block_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::BlockReferenceInvalid.note(format!(
                "{} DXF INSERT record(s) referenced missing or empty block definitions",
                lowerer.invalid_block_count
            )));
    }
    if lowerer.cyclic_block_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::BlockReferenceInvalid.note(format!(
                "{} DXF INSERT record(s) formed cyclic block references and were skipped",
                lowerer.cyclic_block_count
            )));
    }
    if lowerer.minsert_capped {
        lowerer.losses.push(
            DxfLossCode::BodyScanCapped
                .note("DXF arrayed INSERT (MINSERT) exceeded maximum cell count per insert"),
        );
    }
    if lowerer.hatch_fill_count > 0 {
        lowerer.losses.push(DxfLossCode::HatchFillNotTransferred.note(format!(
            "{} DXF HATCH entity record(s) transferred boundary geometry without pattern/solid fill metadata",
            lowerer.hatch_fill_count
        )));
    }
    if lowerer.ray_unbounded_count > 0 {
        lowerer.losses.push(DxfLossCode::CurveUnbounded.note(format!(
            "{} DXF RAY entity record(s) lowered as unbounded free curves preserving origin and direction",
            lowerer.ray_unbounded_count
        )));
    }
    if lowerer.xline_unbounded_count > 0 {
        lowerer.losses.push(DxfLossCode::CurveUnbounded.note(format!(
            "{} DXF XLINE entity record(s) lowered as unbounded free curves preserving origin and direction",
            lowerer.xline_unbounded_count
        )));
    }
    if lowerer.tolerance_unrecognized_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::MetadataUnreadable.note(format!(
                "{} DXF TOLERANCE entity record(s) contained unrecognized GD&T symbol(s)",
                lowerer.tolerance_unrecognized_count
            )));
    }
    if lowerer.tolerance_malformed_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::MetadataUnreadable.note(format!(
            "{} DXF TOLERANCE entity record(s) contained malformed feature control frame row(s)",
            lowerer.tolerance_malformed_count
        )));
    }
    if lowerer.mleader_unsupported_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::EntitiesPending.note(format!(
                "{} DXF MULTILEADER entity record(s) used unsupported content type(s)",
                lowerer.mleader_unsupported_count
            )));
    }
    if lowerer.mleader_unresolved_block_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::BlockReferenceInvalid.note(format!(
                "{} DXF MULTILEADER entity record(s) referenced unresolved or cyclic block content handle(s)",
                lowerer.mleader_unresolved_block_count
            )));
    }
    if lowerer.viewport_frozen_layer_count > 0 {
        lowerer
            .losses
            .push(DxfLossCode::MetadataUnreadable.note(format!(
                "{} DXF VIEWPORT entity record(s) carry per-viewport frozen layer overrides not representable as global layer visibility",
                lowerer.viewport_frozen_layer_count
            )));
    }

    lowerer.ir.finalize();
    Ok(LowerStats { unit_label })
}

impl Lowerer<'_> {
    fn bump_degenerate(&mut self) {
        if let Some(next) = self.degenerate_count.checked_add(1) {
            self.degenerate_count = next;
        }
    }

    fn ensure_layer_id(&mut self, name: &str) -> Result<LayerId, CodecError> {
        let key = name.to_ascii_lowercase();
        if let Some(lid) = self.layer_ids.get(&key) {
            return Ok(lid.clone());
        }
        let next_idx = self.layer_ids.len();
        let lid = LayerId::mint(format!("dxf:model:layer#dyn-{next_idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid layer id: {e}")))?;
        let mut rec = LayerRecord::new();
        name.clone_into(&mut rec.name);
        self.layer_info.insert(key.clone(), rec);
        self.layer_ids.insert(key, lid.clone());
        Ok(lid)
    }

    fn assign_layer_item(
        &mut self,
        layer_name: &str,
        item: PresentationItem,
    ) -> Result<(), CodecError> {
        let key = layer_name.to_ascii_lowercase();
        if !self.layer_ids.contains_key(&key) {
            drop(self.ensure_layer_id(layer_name)?);
        }
        self.layer_items.entry(key).or_default().insert(item);
        Ok(())
    }

    fn resolve_entity_rgb(&self, common: &EntityCommon) -> Option<[u8; 3]> {
        let lay = self.layer_info.get(&common.layer.to_ascii_lowercase());
        palette::resolve_color(
            common.true_color,
            common.aci_color,
            lay.and_then(|l| l.true_color),
            lay.and_then(|l| l.aci_color),
        )
    }

    fn ensure_color_appearance(&mut self, rgb: [u8; 3]) -> Result<AppearanceId, CodecError> {
        if let Some(id) = self.color_appearances.get(&rgb) {
            return Ok(id.clone());
        }
        let id = AppearanceId::mint(format!(
            "dxf:model:appearance#rgb-{:02x}{:02x}{:02x}",
            rgb[0], rgb[1], rgb[2]
        ))
        .map_err(|e| CodecError::Malformed(format!("invalid appearance id: {e}")))?;
        let mut app = Appearance::of_color(id.clone(), "dxf.color", palette::to_ir_color(rgb));
        app.name = Some(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
        self.ir.model.appearances.push(app);
        self.color_appearances.insert(rgb, id.clone());
        Ok(id)
    }

    fn lower_entity(
        &mut self,
        def_id: &ProductDefinitionId,
        current_block: Option<&str>,
        block_edges: &HashMap<String, Vec<String>>,
        acds_binder: &mut AcdsBinder<'_>,
        ent: &DxfEntity,
    ) -> Result<(), CodecError> {
        match ent {
            DxfEntity::Line { common, start, end } => {
                self.lower_line(def_id, common, *start, *end)?;
            }
            DxfEntity::Point { common, pos } => {
                self.lower_point(def_id, common, *pos)?;
            }
            DxfEntity::Ray {
                common,
                origin,
                direction,
            } => {
                self.lower_infinite_line(common, *origin, *direction, true)?;
            }
            DxfEntity::Xline {
                common,
                origin,
                direction,
            } => {
                self.lower_infinite_line(common, *origin, *direction, false)?;
            }
            DxfEntity::Circle {
                common,
                center,
                radius,
                extrusion,
            } => {
                self.lower_circle(def_id, common, *center, *radius, *extrusion)?;
            }
            DxfEntity::Arc {
                common,
                center,
                radius,
                start_angle_deg,
                end_angle_deg,
                extrusion,
            } => {
                self.lower_arc(
                    def_id,
                    common,
                    *center,
                    *radius,
                    [*start_angle_deg, *end_angle_deg],
                    *extrusion,
                )?;
            }
            DxfEntity::Ellipse {
                common,
                center,
                major_axis,
                ratio,
                start_param,
                end_param,
                extrusion,
            } => {
                self.lower_ellipse(
                    def_id,
                    common,
                    &EllipseSpec {
                        center: *center,
                        major_axis: *major_axis,
                        ratio: *ratio,
                        params: [*start_param, *end_param],
                        extrusion: *extrusion,
                    },
                )?;
            }
            DxfEntity::LwPolyline {
                common,
                elevation,
                flags,
                extrusion,
                vertices,
            } => {
                self.lower_lwpolyline(def_id, common, *elevation, *flags, *extrusion, vertices)?;
            }
            DxfEntity::Polyline {
                common,
                flags,
                elevation,
                mesh_m,
                mesh_n,
                extrusion,
                vertices,
            } => {
                self.lower_polyline(
                    def_id,
                    common,
                    &PolylineSpec {
                        flags: *flags,
                        elevation: *elevation,
                        mesh_mn: [*mesh_m, *mesh_n],
                        extrusion: *extrusion,
                        vertices,
                    },
                )?;
            }
            DxfEntity::Spline {
                common,
                flags,
                degree,
                knots,
                control_points,
                weights,
                fit_points,
            } => {
                self.lower_spline(
                    def_id,
                    common,
                    *flags,
                    *degree,
                    &SplineData {
                        knots,
                        control_points,
                        weights,
                        fit_points,
                    },
                )?;
            }
            DxfEntity::Face3d {
                common,
                corners,
                invis_flags,
            } => {
                self.lower_3dface(def_id, common, *corners, *invis_flags)?;
            }
            DxfEntity::SolidTrace {
                common,
                corners,
                elevation,
                extrusion,
                is_trace,
            } => {
                self.lower_solid_trace(
                    def_id, common, *corners, *elevation, *extrusion, *is_trace,
                )?;
            }
            DxfEntity::Text {
                common,
                ins_pt,
                align_pt,
                elevation,
                height,
                rotation_deg,
                text,
                horiz_align,
                vert_align,
                extrusion,
                ..
            } => {
                self.lower_text(
                    def_id,
                    common,
                    &TextSpec {
                        ins_pt: *ins_pt,
                        align_pt: *align_pt,
                        elevation: *elevation,
                        height: *height,
                        rotation_deg: *rotation_deg,
                        text,
                        horiz_align: *horiz_align,
                        vert_align: *vert_align,
                        extrusion: *extrusion,
                    },
                )?;
            }
            DxfEntity::Mtext {
                common,
                ins_pt,
                text_height,
                text,
                x_axis_dir,
                rotation_deg,
                extrusion,
                ..
            } => {
                self.lower_mtext(
                    def_id,
                    common,
                    &MtextSpec {
                        ins_pt: *ins_pt,
                        text_height: *text_height,
                        text,
                        x_axis_dir: *x_axis_dir,
                        rotation_deg: *rotation_deg,
                        extrusion: *extrusion,
                    },
                )?;
            }
            DxfEntity::Insert {
                common,
                block_name,
                ins_pt,
                scale,
                rotation_deg,
                extrusion,
                cols,
                rows,
                col_spacing,
                row_spacing,
            } => {
                self.lower_insert(
                    def_id,
                    current_block,
                    block_edges,
                    common,
                    &InsertSpec {
                        block_name,
                        ins_pt: *ins_pt,
                        scale: *scale,
                        rotation_deg: *rotation_deg,
                        extrusion: *extrusion,
                        cols: *cols,
                        rows: *rows,
                        col_spacing: *col_spacing,
                        row_spacing: *row_spacing,
                    },
                )?;
            }
            DxfEntity::Hatch {
                common,
                elevation,
                extrusion,
                pattern_name,
                solid_fill,
                paths,
            } => {
                self.lower_hatch(
                    def_id,
                    common,
                    &HatchSpec {
                        elevation: *elevation,
                        extrusion: *extrusion,
                        pattern_name: pattern_name.as_deref(),
                        solid_fill: *solid_fill,
                        paths,
                    },
                )?;
            }
            DxfEntity::Dimension {
                common,
                block_name,
                dim_style,
                dim_overrides,
                dim_type,
                override_text,
                measurement,
                def_pt,
                text_midpt,
                pt13,
                pt14,
                pt15,
                pt16,
                rotation_deg,
                text_rotation_deg,
                extrusion,
            } => {
                self.lower_dimension(
                    def_id,
                    current_block,
                    block_edges,
                    common,
                    &DimensionSpec {
                        block_name: block_name.as_deref(),
                        dim_style: dim_style.as_deref(),
                        dim_overrides: dim_overrides.as_ref(),
                        dim_type: *dim_type,
                        override_text,
                        measurement: *measurement,
                        def_pt: *def_pt,
                        text_midpt: *text_midpt,
                        pt13: *pt13,
                        pt14: *pt14,
                        pt15: *pt15,
                        pt16: *pt16,
                        rotation_deg: *rotation_deg,
                        text_rotation_deg: *text_rotation_deg,
                        extrusion: *extrusion,
                    },
                )?;
            }
            DxfEntity::Tolerance {
                common,
                dim_style,
                ins_pt,
                text,
                x_axis_dir,
                extrusion,
            } => {
                let mut items = Vec::new();
                let mut sink = ToleranceLowerSink {
                    ctx: self.ctx,
                    ir: self.ir,
                    next_pmi: &mut self.next_pmi,
                    datum_ids: &mut self.datum_ids,
                    unrecognized_count: &mut self.tolerance_unrecognized_count,
                    malformed_count: &mut self.tolerance_malformed_count,
                    layer_items: &mut items,
                };
                tolerance::lower_tolerance(
                    &ToleranceLowerInput {
                        def_id,
                        dim_style: dim_style.as_deref(),
                        ins_pt: *ins_pt,
                        text,
                        x_axis_dir: *x_axis_dir,
                        extrusion: *extrusion,
                        mm_per_unit: self.mm_per_unit,
                    },
                    &mut sink,
                )?;
                for item in items {
                    self.assign_layer_item(&common.layer, item)?;
                }
            }
            DxfEntity::MultiLeader { common, data } => {
                let plan = wave3_lower::plan_mleader(data);
                if plan.unsupported_content.is_some() {
                    if let Some(next) = self.mleader_unsupported_count.checked_add(1) {
                        self.mleader_unsupported_count = next;
                    }
                }
                for stroke in &plan.strokes {
                    self.lower_leader(
                        def_id,
                        common,
                        &LeaderSpec {
                            dim_style: None,
                            arrowhead_on: true,
                            path_type: i64::from(stroke.is_spline),
                            creation_flag: 0,
                            vertices: &stroke.points,
                            extrusion: [0.0, 0.0, 1.0],
                        },
                    )?;
                }
                if let Some(note) = &plan.mtext_note {
                    if let Some(pid) = wave3_lower::emit_mleader_note(
                        self.ctx,
                        self.ir,
                        def_id,
                        &mut self.next_pmi,
                        note,
                        self.mm_per_unit,
                        data.override_flags,
                    )? {
                        self.assign_layer_item(
                            &common.layer,
                            PresentationItem::Pmi { annotation: pid },
                        )?;
                    }
                }
                if let Some(block_plan) = &plan.block_ref {
                    let norm_h = wave3_lower::normalize_handle(&block_plan.handle);
                    let resolved = self.block_handles.get(&norm_h).and_then(|bname| {
                        let cyclic = current_block
                            .is_some_and(|owner| reaches_block(block_edges, bname, owner));
                        if cyclic {
                            None
                        } else {
                            self.block_defs
                                .get(bname)
                                .map(|(proto_id, base, _)| (bname.as_str(), proto_id, *base))
                        }
                    });
                    let def_idx = self.def_indices.get(def_id).copied();
                    if let Some(occ_id) = wave3_lower::emit_mleader_block(
                        self.ctx,
                        self.ir,
                        wave3_lower::MleaderBlockTarget {
                            def_idx,
                            mm_per_unit: self.mm_per_unit,
                            invisible: common.invisible,
                        },
                        &mut self.next_occ,
                        block_plan,
                        resolved,
                    )? {
                        self.assign_layer_item(
                            &common.layer,
                            PresentationItem::Occurrence { occurrence: occ_id },
                        )?;
                    } else if let Some(next) = self.mleader_unresolved_block_count.checked_add(1) {
                        self.mleader_unresolved_block_count = next;
                    }
                }
            }
            DxfEntity::Viewport { common, data } => {
                if wave3_lower::lower_viewport(
                    self.ctx,
                    self.ir,
                    def_id,
                    &mut self.next_view,
                    data,
                    self.mm_per_unit,
                    common,
                )? {
                    if let Some(next) = self.viewport_frozen_layer_count.checked_add(1) {
                        self.viewport_frozen_layer_count = next;
                    }
                }
            }
            DxfEntity::Leader {
                common,
                dim_style,
                arrowhead_on,
                path_type,
                creation_flag,
                vertices,
                extrusion,
            } => {
                self.lower_leader(
                    def_id,
                    common,
                    &LeaderSpec {
                        dim_style: dim_style.as_deref(),
                        arrowhead_on: *arrowhead_on,
                        path_type: *path_type,
                        creation_flag: *creation_flag,
                        vertices,
                        extrusion: *extrusion,
                    },
                )?;
            }
            DxfEntity::Acis {
                common,
                kind,
                sat_bytes,
                history_handle,
            } => {
                self.lower_acis(
                    def_id,
                    common,
                    *kind,
                    sat_bytes,
                    history_handle.as_deref(),
                    acds_binder,
                )?;
            }
        }
        Ok(())
    }

    fn alloc_curve_id(&mut self) -> Result<CurveId, CodecError> {
        let id = self.next_curve;
        self.next_curve = self
            .next_curve
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF curve id overflow".to_owned()))?;
        CurveId::mint(format!("dxf:geometry:curve#{id}"))
            .map_err(|e| CodecError::Malformed(format!("invalid curve id: {e}")))
    }

    fn alloc_edge_id(&mut self) -> Result<EdgeId, CodecError> {
        EdgeId::mint(format!("dxf:geometry:edge#{}", self.next_curve))
            .map_err(|e| CodecError::Malformed(format!("invalid edge id: {e}")))
    }

    fn alloc_vertex(&mut self, pos_mm: [f64; 3]) -> Result<VertexId, CodecError> {
        let idx = self.next_vertex;
        self.next_vertex = self
            .next_vertex
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF vertex id overflow".to_owned()))?;
        let pid = PointId::mint(format!("dxf:geometry:point#{idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid point id: {e}")))?;
        let vid = VertexId::mint(format!("dxf:geometry:vertex#{idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid vertex id: {e}")))?;
        let fp = FinitePoint3::new(Point3::new(pos_mm[0], pos_mm[1], pos_mm[2]))
            .ok_or_else(|| CodecError::Malformed("non-finite vertex position".to_owned()))?;
        self.ctx.charge_entities(2, "DXF vertex and point")?;
        self.ir
            .geometry
            .points
            .push(Point::new(pid.clone(), fp, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vid.clone(), pid));
        Ok(vid)
    }

    fn push_wire_body(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        name: &str,
        edges: Vec<EdgeId>,
        vertices: Vec<VertexId>,
    ) -> Result<(), CodecError> {
        if edges.is_empty() && vertices.is_empty() {
            return Ok(());
        }
        let idx = self.next_body;
        self.next_body = self
            .next_body
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF body id overflow".to_owned()))?;
        let ids = WireBodyIds {
            body: BodyId::mint(format!("dxf:geometry:body#{idx}"))
                .map_err(|e| CodecError::Malformed(format!("invalid body id: {e}")))?,
            region: RegionId::mint(format!("dxf:geometry:region#{idx}"))
                .map_err(|e| CodecError::Malformed(format!("invalid region id: {e}")))?,
            shell: ShellId::mint(format!("dxf:geometry:shell#{idx}"))
                .map_err(|e| CodecError::Malformed(format!("invalid shell id: {e}")))?,
        };
        let body_id = ids.body.clone();
        self.ctx.charge_entities(3, "DXF wire body")?;
        let resolved_rgb = self.resolve_entity_rgb(common);
        if let Some(rgb) = resolved_rgb {
            drop(self.ensure_color_appearance(rgb)?);
        }
        if let Some(body) = self.ir.geometry.push_wire_body(ids, edges, vertices) {
            body.name = Some(name.to_owned());
            if let Some(rgb) = resolved_rgb {
                body.color = Some(palette::to_ir_color(rgb));
            }
            if common.invisible {
                body.visible = Some(false);
            }
        }
        if let Some(&def_idx) = self.def_indices.get(def_id) {
            self.ir.model.product_definitions[def_idx]
                .bodies
                .push(body_id.clone());
        }
        self.assign_layer_item(&common.layer, PresentationItem::Body { body: body_id })?;
        Ok(())
    }

    fn emit_line_edge(&mut self, p0: [f64; 3], p1: [f64; 3]) -> Result<Option<EdgeId>, CodecError> {
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let dz = p1[2] - p0[2];
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        if !len.is_finite() || len <= MIN_LENGTH_MM {
            return Ok(None);
        }
        let dir = Vector3::new(dx / len, dy / len, dz / len);
        let Ok(line) = LineCurve::try_new(Point3::new(p0[0], p0[1], p0[2]), dir) else {
            return Ok(None);
        };
        let Ok(range) = ParameterInterval::new([0.0, len]) else {
            return Ok(None);
        };
        let cid = self.alloc_curve_id()?;
        let eid = self.alloc_edge_id()?;
        let v0 = self.alloc_vertex(p0)?;
        let v1 = self.alloc_vertex(p1)?;
        self.ctx.charge_entities(2, "DXF line curve and edge")?;
        self.ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let mut edge = Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, range));
        edge.ends = Some(EdgeEnds::new(v0, v1));
        self.ir.geometry.edges.push(edge);
        Ok(Some(eid))
    }

    fn emit_circle_edge(
        &mut self,
        circle: CircleCurve,
        start_rad: f64,
        end_rad: f64,
        closed: bool,
    ) -> Result<Option<EdgeId>, CodecError> {
        let Ok(range) = ParameterInterval::new([start_rad, end_rad]) else {
            return Ok(None);
        };
        let cid = self.alloc_curve_id()?;
        let eid = self.alloc_edge_id()?;
        let ends = if closed {
            None
        } else {
            let p0 = eval_circle(&circle, start_rad);
            let p1 = eval_circle(&circle, end_rad);
            let v0 = self.alloc_vertex(p0)?;
            let v1 = self.alloc_vertex(p1)?;
            Some(EdgeEnds::new(v0, v1))
        };
        self.ctx
            .charge_entities(2, "DXF circle/arc curve and edge")?;
        self.ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ));
        let carrier = if closed {
            EdgeCarrier::Curve(cid)
        } else {
            EdgeCarrier::Bounded(cid, range)
        };
        let mut edge = Edge::new(eid.clone(), carrier);
        edge.ends = ends;
        self.ir.geometry.edges.push(edge);
        Ok(Some(eid))
    }

    fn lower_line(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        start: [f64; 3],
        end: [f64; 3],
    ) -> Result<(), CodecError> {
        let (Some(p0), Some(p1)) = (
            space::wcs_to_mm(start, self.mm_per_unit),
            space::wcs_to_mm(end, self.mm_per_unit),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Some(eid) = self.emit_line_edge(p0, p1)? else {
            self.bump_degenerate();
            return Ok(());
        };
        self.push_wire_body(def_id, common, "LINE", vec![eid], Vec::new())
    }

    fn lower_point(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        pos: [f64; 3],
    ) -> Result<(), CodecError> {
        let Some(p) = space::wcs_to_mm(pos, self.mm_per_unit) else {
            self.bump_degenerate();
            return Ok(());
        };
        let vid = self.alloc_vertex(p)?;
        self.push_wire_body(def_id, common, "POINT", Vec::new(), vec![vid])
    }

    fn lower_infinite_line(
        &mut self,
        common: &EntityCommon,
        origin: [f64; 3],
        direction: [f64; 3],
        is_ray: bool,
    ) -> Result<(), CodecError> {
        let (Some(p), Some(dir)) = (
            space::wcs_to_mm(origin, self.mm_per_unit),
            space::normalize(direction),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Ok(line) = LineCurve::try_new(
            Point3::new(p[0], p[1], p[2]),
            Vector3::new(dir[0], dir[1], dir[2]),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        // Store unbounded lines as layer-owned free curves (CADIR forbids vertexless edges on open carriers).
        let cid = self.alloc_curve_id()?;
        self.ctx.charge_entities(1, "DXF unbounded line curve")?;
        self.ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        self.assign_layer_item(&common.layer, PresentationItem::Curve { curve: cid })?;
        if is_ray {
            if let Some(next) = self.ray_unbounded_count.checked_add(1) {
                self.ray_unbounded_count = next;
            }
        } else if let Some(next) = self.xline_unbounded_count.checked_add(1) {
            self.xline_unbounded_count = next;
        }
        Ok(())
    }

    fn lower_acis(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        kind: AcisEntityKind,
        sat_bytes: &[u8],
        history_handle: Option<&str>,
        acds_binder: &mut AcdsBinder<'_>,
    ) -> Result<(), CodecError> {
        let seq = self.next_acis;
        self.next_acis = self
            .next_acis
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF ACIS sequence overflow".to_owned()))?;
        let label = common
            .handle
            .as_deref()
            .map_or_else(|| format!("#{seq}"), |h| format!("handle {h}"));
        let (payload, is_binary) = if !sat_bytes.is_empty() {
            (sat_bytes, false)
        } else if let Some(sab) = acds_binder.bind(common.handle.as_deref(), history_handle) {
            (sab, true)
        } else {
            self.losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
                "{} {label} has no inline SAT stream or matching ACDSDATA ASM_Data record",
                kind.label()
            )));
            return Ok(());
        };
        let body_ids = acis_lower::decode_acis_stream(
            self.ctx,
            self.ir,
            &AcisStreamSpec {
                kind,
                label: &label,
                seq,
                bytes: payload,
                is_binary,
                drawing_scale: DrawingScale {
                    mm_per_unit: self.mm_per_unit,
                    units_unstated: self.units_unstated,
                },
            },
            self.losses,
        )?;
        if body_ids.is_empty() {
            return Ok(());
        }
        let resolved_rgb = self.resolve_entity_rgb(common);
        if let Some(rgb) = resolved_rgb {
            drop(self.ensure_color_appearance(rgb)?);
        }
        for bid in &body_ids {
            if let Some(body) = self.ir.geometry.bodies.iter_mut().find(|b| &b.id == bid) {
                if body.name.is_none() {
                    body.name = Some(kind.label().to_owned());
                }
                if let Some(rgb) = resolved_rgb {
                    body.color = Some(palette::to_ir_color(rgb));
                }
                if common.invisible {
                    body.visible = Some(false);
                }
            }
            if let Some(&def_idx) = self.def_indices.get(def_id) {
                self.ir.model.product_definitions[def_idx]
                    .bodies
                    .push(bid.clone());
            }
            self.assign_layer_item(&common.layer, PresentationItem::Body { body: bid.clone() })?;
        }
        Ok(())
    }

    fn lower_hatch(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &HatchSpec<'_>,
    ) -> Result<(), CodecError> {
        let HatchSpec {
            elevation,
            extrusion,
            pattern_name,
            solid_fill,
            paths,
        } = *spec;
        if space::arbitrary_axis_frame(extrusion).is_none() {
            self.bump_degenerate();
            return Ok(());
        }
        let mut emitted_any = false;
        for (pidx, path) in paths.iter().enumerate() {
            let mut edges = Vec::new();
            match &path.kind {
                HatchPathKind::Polyline { closed, vertices } => {
                    let n = vertices.len();
                    if n >= 2 {
                        let Some(seg_count) = (*closed).then_some(n).or_else(|| n.checked_sub(1))
                        else {
                            continue;
                        };
                        for i in 0..seg_count {
                            let Some(next_i) = i.checked_add(1).and_then(|v| v.checked_rem(n))
                            else {
                                break;
                            };
                            let a = vertices[i];
                            let b = vertices[next_i];
                            if a.bulge.is_finite() && a.bulge != 0.0 {
                                if let Some(arc) = space::bulge_arc_to_wcs_mm(
                                    a.point,
                                    b.point,
                                    elevation,
                                    extrusion,
                                    a.bulge,
                                    self.mm_per_unit,
                                ) {
                                    if let Some(eid) = self.emit_circle_edge(
                                        arc.circle,
                                        arc.start_param,
                                        arc.end_param,
                                        false,
                                    )? {
                                        edges.push(eid);
                                        continue;
                                    }
                                }
                            }
                            let (Some(w0), Some(w1)) = (
                                space::ocs_to_wcs_mm(
                                    [a.point[0], a.point[1], elevation],
                                    extrusion,
                                    self.mm_per_unit,
                                ),
                                space::ocs_to_wcs_mm(
                                    [b.point[0], b.point[1], elevation],
                                    extrusion,
                                    self.mm_per_unit,
                                ),
                            ) else {
                                continue;
                            };
                            if let Some(eid) = self.emit_line_edge(w0, w1)? {
                                edges.push(eid);
                            }
                        }
                    }
                }
                HatchPathKind::Edges(segs) => {
                    for seg in segs {
                        if let Some(eid) = self.lower_hatch_edge(elevation, extrusion, seg)? {
                            edges.push(eid);
                        }
                    }
                }
            }
            if !edges.is_empty() {
                let role = if (path.flags & 1) != 0 {
                    format!("hatch-path-{pidx}-outer")
                } else if (path.flags & 16) != 0 {
                    format!("hatch-path-{pidx}-island")
                } else {
                    format!("hatch-path-{pidx}")
                };
                self.push_wire_body(def_id, common, &role, edges, Vec::new())?;
                emitted_any = true;
            }
        }
        if !emitted_any {
            self.bump_degenerate();
            return Ok(());
        }
        if solid_fill || pattern_name.is_some() {
            if let Some(next) = self.hatch_fill_count.checked_add(1) {
                self.hatch_fill_count = next;
            }
        }
        Ok(())
    }

    fn lower_hatch_edge(
        &mut self,
        elevation: f64,
        extrusion: [f64; 3],
        seg: &HatchEdge,
    ) -> Result<Option<EdgeId>, CodecError> {
        match seg {
            HatchEdge::Line { start, end } => {
                let (Some(p0), Some(p1)) = (
                    space::ocs_to_wcs_mm(
                        [start[0], start[1], elevation],
                        extrusion,
                        self.mm_per_unit,
                    ),
                    space::ocs_to_wcs_mm([end[0], end[1], elevation], extrusion, self.mm_per_unit),
                ) else {
                    return Ok(None);
                };
                self.emit_line_edge(p0, p1)
            }
            HatchEdge::CircularArc {
                center,
                radius,
                start_angle_deg,
                end_angle_deg,
                ccw,
            } => {
                let r_mm = *radius * self.mm_per_unit;
                if !r_mm.is_finite()
                    || r_mm <= 0.0
                    || !start_angle_deg.is_finite()
                    || !end_angle_deg.is_finite()
                {
                    return Ok(None);
                }
                let (Some((ax, _, az)), Some(c)) = (
                    space::arbitrary_axis_frame(extrusion),
                    space::ocs_to_wcs_mm(
                        [center[0], center[1], elevation],
                        extrusion,
                        self.mm_per_unit,
                    ),
                ) else {
                    return Ok(None);
                };
                let s_rad = start_angle_deg.to_radians();
                let e_rad = end_angle_deg.to_radians();
                let (axis, u, t0, t1) = if *ccw {
                    let sweep = (e_rad - s_rad).rem_euclid(TAU);
                    let s0 = s_rad.rem_euclid(TAU);
                    (az, ax, s0, s0 + sweep)
                } else {
                    let sweep = (s_rad - e_rad).rem_euclid(TAU);
                    let s0 = (-s_rad).rem_euclid(TAU);
                    ([-az[0], -az[1], -az[2]], ax, s0, s0 + sweep)
                };
                let Ok(circle) = CircleCurve::try_new(
                    Point3::new(c[0], c[1], c[2]),
                    Vector3::new(axis[0], axis[1], axis[2]),
                    Vector3::new(u[0], u[1], u[2]),
                    r_mm,
                ) else {
                    return Ok(None);
                };
                let span = t1 - t0;
                let closed =
                    span <= 0.0 || cadmpeg_ir::scalar::is_full_turn(span, FULL_TURN_TOL_RAD);
                let end = if closed { t0 + TAU } else { t1 };
                self.emit_circle_edge(circle, t0, end, closed)
            }
            HatchEdge::EllipticArc {
                center,
                major_endpoint,
                ratio,
                start_angle_deg,
                end_angle_deg,
                ccw,
            } => {
                if !ratio.is_finite()
                    || *ratio <= 0.0
                    || !start_angle_deg.is_finite()
                    || !end_angle_deg.is_finite()
                {
                    return Ok(None);
                }
                let (Some((_, _, az)), Some(c), Some(m_wcs)) = (
                    space::arbitrary_axis_frame(extrusion),
                    space::ocs_to_wcs_mm(
                        [center[0], center[1], elevation],
                        extrusion,
                        self.mm_per_unit,
                    ),
                    space::ocs_to_wcs_mm(
                        [major_endpoint[0], major_endpoint[1], 0.0],
                        extrusion,
                        self.mm_per_unit,
                    ),
                ) else {
                    return Ok(None);
                };
                let r0 = (m_wcs[0] * m_wcs[0] + m_wcs[1] * m_wcs[1] + m_wcs[2] * m_wcs[2]).sqrt();
                let r1 = r0 * *ratio;
                if !r0.is_finite() || r0 <= 0.0 || !r1.is_finite() || r1 <= 0.0 {
                    return Ok(None);
                }
                let axis = if *ccw {
                    Vector3::new(az[0], az[1], az[2])
                } else {
                    Vector3::new(-az[0], -az[1], -az[2])
                };
                let first_dir = Vector3::new(m_wcs[0] / r0, m_wcs[1] / r0, m_wcs[2] / r0);
                let Ok((ellipse, shift)) = EllipseCurve::try_from_semiaxes(
                    Point3::new(c[0], c[1], c[2]),
                    axis,
                    first_dir,
                    [r0, r1],
                ) else {
                    return Ok(None);
                };
                let s_rad = start_angle_deg.to_radians();
                let e_rad = end_angle_deg.to_radians();
                let span = (e_rad - s_rad).rem_euclid(TAU);
                let closed =
                    span == 0.0 || cadmpeg_ir::scalar::is_full_turn(span, FULL_TURN_TOL_RAD);
                let (t0, t1) = if closed {
                    (shift, shift + TAU)
                } else if *ccw {
                    (s_rad + shift, s_rad + shift + span)
                } else {
                    let eff = (s_rad - e_rad).rem_euclid(TAU);
                    (-s_rad + shift, -s_rad + shift + eff)
                };
                let Ok(range) = ParameterInterval::new([t0, t1]) else {
                    return Ok(None);
                };
                let cid = self.alloc_curve_id()?;
                let eid = self.alloc_edge_id()?;
                let ends = if closed {
                    None
                } else {
                    let v0 = self.alloc_vertex(eval_ellipse(&ellipse, t0))?;
                    let v1 = self.alloc_vertex(eval_ellipse(&ellipse, t1))?;
                    Some(EdgeEnds::new(v0, v1))
                };
                self.ctx
                    .charge_entities(2, "DXF hatch ellipse curve and edge")?;
                self.ir.geometry.curves.push(Curve::new(
                    cid.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
                ));
                let carrier = if closed {
                    EdgeCarrier::Curve(cid)
                } else {
                    EdgeCarrier::Bounded(cid, range)
                };
                let mut edge = Edge::new(eid.clone(), carrier);
                edge.ends = ends;
                self.ir.geometry.edges.push(edge);
                Ok(Some(eid))
            }
            HatchEdge::Spline {
                degree,
                rational,
                periodic,
                knots,
                control_points,
                weights,
                fit_points,
            } => {
                let nurbs = if !control_points.is_empty() && !knots.is_empty() {
                    let Ok(deg) = u32::try_from(*degree) else {
                        return Ok(None);
                    };
                    let mut poles = Vec::with_capacity(control_points.len());
                    for cp in control_points {
                        let Some(p) = space::ocs_to_wcs_mm(
                            [cp[0], cp[1], elevation],
                            extrusion,
                            self.mm_per_unit,
                        ) else {
                            return Ok(None);
                        };
                        poles.push(Point3::new(p[0], p[1], p[2]));
                    }
                    let w_opt = if *rational && !weights.is_empty() {
                        if weights.len() == poles.len()
                            && weights.iter().all(|w| w.is_finite() && *w > 0.0)
                        {
                            Some(weights.clone())
                        } else {
                            return Ok(None);
                        }
                    } else {
                        None
                    };
                    let Ok(n) = NurbsCurve::from_lanes(deg, knots.clone(), poles, w_opt, *periodic)
                    else {
                        return Ok(None);
                    };
                    n
                } else if fit_points.len() >= 2 {
                    let mut pts = Vec::with_capacity(fit_points.len());
                    for fp in fit_points {
                        let Some(p) = space::ocs_to_wcs_mm(
                            [fp[0], fp[1], elevation],
                            extrusion,
                            self.mm_per_unit,
                        ) else {
                            return Ok(None);
                        };
                        pts.push(p);
                    }
                    let Some(n) = spline::interpolate_fit_points(&pts) else {
                        return Ok(None);
                    };
                    n
                } else {
                    return Ok(None);
                };
                let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                    nurbs.degree(),
                    nurbs.knots().as_slice(),
                    nurbs.pole_rows().count(),
                ) else {
                    return Ok(None);
                };
                let Ok(range) = ParameterInterval::new([domain[0], domain[1]]) else {
                    return Ok(None);
                };
                let ends = if *periodic {
                    None
                } else {
                    let (Some(p0), Some(p1)) = (
                        spline::evaluate_nurbs_point(&nurbs, domain[0]),
                        spline::evaluate_nurbs_point(&nurbs, domain[1]),
                    ) else {
                        return Ok(None);
                    };
                    let v0 = self.alloc_vertex(p0)?;
                    let v1 = self.alloc_vertex(p1)?;
                    Some(EdgeEnds::new(v0, v1))
                };
                let cid = self.alloc_curve_id()?;
                let eid = self.alloc_edge_id()?;
                self.ctx
                    .charge_entities(2, "DXF hatch spline curve and edge")?;
                self.ir.geometry.curves.push(Curve::new(
                    cid.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
                ));
                let carrier = if *periodic {
                    EdgeCarrier::Curve(cid)
                } else {
                    EdgeCarrier::Bounded(cid, range)
                };
                let mut edge = Edge::new(eid.clone(), carrier);
                edge.ends = ends;
                self.ir.geometry.edges.push(edge);
                Ok(Some(eid))
            }
        }
    }

    fn lower_dimension(
        &mut self,
        def_id: &ProductDefinitionId,
        current_block: Option<&str>,
        block_edges: &HashMap<String, Vec<String>>,
        common: &EntityCommon,
        spec: &DimensionSpec<'_>,
    ) -> Result<(), CodecError> {
        let (kind, quantity, label) = dimension_kind_and_quantity(spec.dim_type);
        let is_angle = matches!(quantity, PmiQuantity::Angle);
        let stored_raw = spec.measurement.filter(|v| v.is_finite() && *v >= 0.0);
        let computed_raw = compute_dimension_measurement(&DimMeasureInput {
            dim_type: spec.dim_type,
            def_pt: spec.def_pt,
            pt13: spec.pt13,
            pt14: spec.pt14,
            pt15: spec.pt15,
            pt16: spec.pt16,
            rotation_deg: spec.rotation_deg,
            extrusion: spec.extrusion,
        });
        let val_raw = stored_raw.or(computed_raw);
        let unit_scale = if is_angle { 1.0 } else { self.mm_per_unit };
        let applied = wave3_lower::resolve_dim_style(
            &self.dimstyles,
            spec.dim_style,
            spec.dim_overrides,
            is_angle,
            unit_scale,
            self.mm_per_unit,
        );
        let nominal = val_raw
            .and_then(|v| PmiValue::new(v * applied.linear_scale_factor * unit_scale, quantity));
        let mut dim = match PmiDimension::admit(kind.clone(), nominal, None) {
            Ok(d) => d,
            Err(_) => {
                let mut fallback = PmiDimension::new(kind);
                fallback.nominal = nominal.map(Dimension::Literal);
                fallback
            }
        };
        if let Some(tol) = applied.tolerance.clone() {
            dim.tolerance = Some(tol);
        }
        if let Some(dec) = applied.decimals {
            dim.decimals = Some(dec);
        }
        dim.measured = Some(MeasuredIn::Model);
        match spec.dim_type & 0x07 {
            0 => {
                let rot = spec.rotation_deg.to_radians();
                let (s, c) = rot.portable_sin_cos();
                dim.along = NonzeroVector::new([c, s, 0.0]).map(MeasuredAlong::Direction);
            }
            6 => {
                let dir = if (spec.dim_type & 0x40) != 0 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                dim.along = NonzeroVector::new(dir).map(MeasuredAlong::Direction);
            }
            _ => {}
        }

        let dim_idx = self.next_pmi;
        self.next_pmi = self
            .next_pmi
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF PMI id overflow".to_owned()))?;
        let dim_id = PmiId::mint(format!("dxf:model:pmi#{dim_idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid pmi id: {e}")))?;
        let mut dim_ann = PmiAnnotation::new(
            dim_id.clone(),
            vec![PmiTarget::Product {
                product: def_id.clone(),
            }
            .into()],
            PmiDefinition::Dimension(dim),
        );
        dim_ann.name = Some(format!("DIM_{label}"));
        if let Some(style) = spec.dim_style {
            insert_native_opt(
                &mut dim_ann.source_settings,
                "dxf:dimstyle",
                NativeOption::text(style.to_owned()),
            );
        }
        if let Some(bname) = spec.block_name {
            insert_native_opt(
                &mut dim_ann.source_settings,
                "dxf:display_block",
                NativeOption::text(bname.to_owned()),
            );
        }
        if !spec.override_text.is_empty() {
            insert_native_opt(
                &mut dim_ann.native_options,
                "dxf:override_text",
                NativeOption::text(spec.override_text.to_owned()),
            );
        }
        wave3_lower::record_dimstyle_settings(&mut dim_ann.source_settings, &applied);
        self.ctx.charge_entities(1, "DXF dimension annotation")?;
        self.ir.model.pmi.push(dim_ann);
        self.assign_layer_item(&common.layer, PresentationItem::Pmi { annotation: dim_id })?;

        let prec = usize::from(applied.decimals.unwrap_or(4));
        let format_num = |n: PmiValue| format!("{:.prec$}", n.value.get());
        let cleaned_override = spline::clean_dxf_text(spec.override_text, false);
        let shown = if cleaned_override.is_empty() || cleaned_override == "<>" {
            nominal.map(|n| applied.resolved.format_with_dimpost(&format_num(n)))
        } else if cleaned_override.contains("<>") {
            let (pre, post) = split_dim_affixes(&cleaned_override);
            let body = nominal.map(format_num).unwrap_or_default();
            Some(format!(
                "{}{}{}",
                pre.as_deref().unwrap_or(""),
                body,
                post.as_deref().unwrap_or("")
            ))
        } else {
            Some(cleaned_override)
        };
        if let Some(shown_text) = shown {
            let placement =
                space::ocs_plane_transform_mm(spec.text_midpt, spec.extrusion, self.mm_per_unit)
                    .map(|plane| Placement::Plane {
                        plane,
                        at: FiniteVector::new([0.0, 0.0]),
                        rotation: spec
                            .text_rotation_deg
                            .is_finite()
                            .then(|| spec.text_rotation_deg.to_radians())
                            .and_then(Angle::new),
                    });
            let mut pres = Presentation::new(Some(shown_text), placement, Vec::new());
            let mut display = DimensionDisplay::new();
            display.number_format.clone_from(&applied.number_format);
            pres.form = Some(PresentationForm::Dimension(display));
            if let Some(h) = applied.text_height_mm.and_then(PositiveLength::new) {
                pres.text_style = Some(TextStyle {
                    height: Some(h),
                    ..TextStyle::new()
                });
            }
            self.push_pmi(def_id, common, &format!("DIM_{label}_TEXT"), pres)?;
        }

        // Lower referenced anonymous `*D...` display block when present in BLOCKS.
        if let Some(bname) = spec.block_name {
            let key = bname.to_ascii_lowercase();
            let cyclic = current_block.is_some_and(|owner| reaches_block(block_edges, &key, owner));
            if !cyclic {
                if let Some((proto_id, _, _)) = self.block_defs.get(&key).cloned() {
                    let occ_idx = self.next_occ;
                    self.next_occ = self.next_occ.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("DXF occurrence id overflow".to_owned())
                    })?;
                    let occ_id = OccurrenceId::mint(format!("dxf:model:occurrence#{occ_idx}"))
                        .map_err(|e| {
                            CodecError::Malformed(format!("invalid occurrence id: {e}"))
                        })?;
                    let mut occ = Occurrence::new(occ_id.clone(), proto_id, None);
                    occ.name = Some(bname.to_owned());
                    if common.invisible {
                        occ.visible = Some(false);
                    }
                    self.ctx
                        .charge_entities(1, "DXF dimension block occurrence")?;
                    self.ir.model.occurrences.push(occ);
                    if let Some(&def_idx) = self.def_indices.get(def_id) {
                        self.ir.model.product_definitions[def_idx]
                            .occurrences
                            .push(occ_id.clone());
                    }
                    self.assign_layer_item(
                        &common.layer,
                        PresentationItem::Occurrence { occurrence: occ_id },
                    )?;
                }
            }
        }
        Ok(())
    }

    fn lower_leader(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &LeaderSpec<'_>,
    ) -> Result<(), CodecError> {
        let LeaderSpec {
            dim_style,
            arrowhead_on,
            path_type,
            creation_flag,
            vertices,
            extrusion,
        } = *spec;
        if vertices.len() < 2 {
            self.bump_degenerate();
            return Ok(());
        }
        let mut pts_mm = Vec::with_capacity(vertices.len());
        for &v in vertices {
            let Some(p) = space::wcs_to_mm(v, self.mm_per_unit) else {
                self.bump_degenerate();
                return Ok(());
            };
            pts_mm.push(p);
        }

        // Emit geometric curve wire for leader segments.
        let mut edges = Vec::new();
        if path_type == 1 {
            if let Some(nurbs) = spline::interpolate_fit_points(&pts_mm) {
                if let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                    nurbs.degree(),
                    nurbs.knots().as_slice(),
                    nurbs.pole_rows().count(),
                ) {
                    if let Ok(range) = ParameterInterval::new([domain[0], domain[1]]) {
                        if let (Some(p0), Some(p1)) = (
                            spline::evaluate_nurbs_point(&nurbs, domain[0]),
                            spline::evaluate_nurbs_point(&nurbs, domain[1]),
                        ) {
                            let cid = self.alloc_curve_id()?;
                            let eid = self.alloc_edge_id()?;
                            let v0 = self.alloc_vertex(p0)?;
                            let v1 = self.alloc_vertex(p1)?;
                            self.ctx
                                .charge_entities(2, "DXF leader spline curve and edge")?;
                            self.ir.geometry.curves.push(Curve::new(
                                cid.clone(),
                                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
                            ));
                            let mut edge = Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, range));
                            edge.ends = Some(EdgeEnds::new(v0, v1));
                            self.ir.geometry.edges.push(edge);
                            edges.push(eid);
                        }
                    }
                }
            }
        }
        if edges.is_empty() {
            for pair in pts_mm.windows(2) {
                if let Some(eid) = self.emit_line_edge(pair[0], pair[1])? {
                    edges.push(eid);
                }
            }
        }
        if !edges.is_empty() {
            self.push_wire_body(def_id, common, "LEADER", edges, Vec::new())?;
        }

        // Also emit PMI Leader presentation preserving annotation metadata.
        let tip = vertices[0];
        let tip_mm = pts_mm[0];
        let origin_wcs = Point3::new(tip_mm[0], tip_mm[1], tip_mm[2]);
        let placement = space::ocs_plane_transform_mm(tip, extrusion, self.mm_per_unit)
            .map(|plane| Placement::Plane {
                plane,
                at: FiniteVector::new([0.0, 0.0]),
                rotation: None,
            })
            .or_else(|| FinitePoint3::new(origin_wcs).map(Placement::Point));
        let path: Vec<FiniteVector<2>> = vertices
            .iter()
            .filter_map(|&p| project_wcs_to_frame(p, tip, extrusion, self.mm_per_unit))
            .collect();
        let mut pres = Presentation::new(None, placement, Vec::new());
        pres.form = Some(PresentationForm::Leader { path });
        let idx = self.next_pmi;
        self.next_pmi = self
            .next_pmi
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
        ann.name = Some("LEADER".to_owned());
        insert_native_opt(
            &mut ann.source_settings,
            "dxf:arrowhead_on",
            NativeOption::Bool(Dimension::Literal(arrowhead_on)),
        );
        insert_native_opt(
            &mut ann.source_settings,
            "dxf:path_type",
            NativeOption::Integer(Dimension::Literal(path_type)),
        );
        insert_native_opt(
            &mut ann.source_settings,
            "dxf:creation_flag",
            NativeOption::Integer(Dimension::Literal(creation_flag)),
        );
        if let Some(style) = dim_style {
            insert_native_opt(
                &mut ann.source_settings,
                "dxf:dimstyle",
                NativeOption::text(style.to_owned()),
            );
        }
        self.ctx.charge_entities(1, "DXF leader annotation")?;
        self.ir.model.pmi.push(ann);
        self.assign_layer_item(&common.layer, PresentationItem::Pmi { annotation: pid })?;
        Ok(())
    }

    fn lower_circle(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        center_ocs: [f64; 3],
        radius: f64,
        extrusion: [f64; 3],
    ) -> Result<(), CodecError> {
        let radius_mm = radius * self.mm_per_unit;
        let (Some((ax, _, az)), Some(center_mm)) = (
            space::arbitrary_axis_frame(extrusion),
            space::ocs_to_wcs_mm(center_ocs, extrusion, self.mm_per_unit),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Ok(circle) = CircleCurve::try_new(
            Point3::new(center_mm[0], center_mm[1], center_mm[2]),
            Vector3::new(az[0], az[1], az[2]),
            Vector3::new(ax[0], ax[1], ax[2]),
            radius_mm,
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Some(eid) = self.emit_circle_edge(circle, 0.0, TAU, true)? else {
            self.bump_degenerate();
            return Ok(());
        };
        self.push_wire_body(def_id, common, "CIRCLE", vec![eid], Vec::new())
    }

    fn lower_arc(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        center_ocs: [f64; 3],
        radius: f64,
        angles_deg: [f64; 2],
        extrusion: [f64; 3],
    ) -> Result<(), CodecError> {
        let [start_deg, end_deg] = angles_deg;
        let radius_mm = radius * self.mm_per_unit;
        if !start_deg.is_finite() || !end_deg.is_finite() {
            self.bump_degenerate();
            return Ok(());
        }
        let (Some((ax, _, az)), Some(center_mm)) = (
            space::arbitrary_axis_frame(extrusion),
            space::ocs_to_wcs_mm(center_ocs, extrusion, self.mm_per_unit),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Ok(circle) = CircleCurve::try_new(
            Point3::new(center_mm[0], center_mm[1], center_mm[2]),
            Vector3::new(az[0], az[1], az[2]),
            Vector3::new(ax[0], ax[1], ax[2]),
            radius_mm,
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let start = start_deg.to_radians();
        let mut end = end_deg.to_radians();
        while end <= start {
            end += TAU;
        }
        let span = end - start;
        let closed = span >= TAU - FULL_TURN_TOL_RAD;
        let final_end = if closed { start + TAU } else { end };
        let Some(eid) = self.emit_circle_edge(circle, start, final_end, closed)? else {
            self.bump_degenerate();
            return Ok(());
        };
        self.push_wire_body(def_id, common, "ARC", vec![eid], Vec::new())
    }

    fn lower_ellipse(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &EllipseSpec,
    ) -> Result<(), CodecError> {
        let EllipseSpec {
            center,
            major_axis,
            ratio,
            params,
            extrusion,
        } = *spec;
        let [start_param, end_param] = params;
        if !ratio.is_finite() || ratio <= 0.0 || !start_param.is_finite() || !end_param.is_finite()
        {
            self.bump_degenerate();
            return Ok(());
        }
        let (Some(center_mm), Some(major_dir)) = (
            space::wcs_to_mm(center, self.mm_per_unit),
            space::normalize(major_axis),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let major_len = (major_axis[0] * major_axis[0]
            + major_axis[1] * major_axis[1]
            + major_axis[2] * major_axis[2])
            .sqrt()
            * self.mm_per_unit;
        let minor_len = major_len * ratio;
        let Some(raw_n) = space::normalize(extrusion) else {
            self.bump_degenerate();
            return Ok(());
        };
        // Orthogonalize normal against major direction to satisfy OrthonormalFrame3.
        let dot = raw_n[0] * major_dir[0] + raw_n[1] * major_dir[1] + raw_n[2] * major_dir[2];
        let orth_n = [
            raw_n[0] - dot * major_dir[0],
            raw_n[1] - dot * major_dir[1],
            raw_n[2] - dot * major_dir[2],
        ];
        let Some(axis) = space::normalize(orth_n) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Ok((ellipse, shift)) = EllipseCurve::try_from_semiaxes(
            Point3::new(center_mm[0], center_mm[1], center_mm[2]),
            Vector3::new(axis[0], axis[1], axis[2]),
            Vector3::new(major_dir[0], major_dir[1], major_dir[2]),
            [major_len, minor_len],
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let t0 = start_param + shift;
        let mut t1 = end_param + shift;
        while t1 <= t0 {
            t1 += TAU;
        }
        let span = t1 - t0;
        let closed = span >= TAU - FULL_TURN_TOL_RAD;
        let final_t1 = if closed { t0 + TAU } else { t1 };
        let Ok(range) = ParameterInterval::new([t0, final_t1]) else {
            self.bump_degenerate();
            return Ok(());
        };
        let cid = self.alloc_curve_id()?;
        let eid = self.alloc_edge_id()?;
        let ends = if closed {
            None
        } else {
            let p0 = eval_ellipse(&ellipse, t0);
            let p1 = eval_ellipse(&ellipse, final_t1);
            let v0 = self.alloc_vertex(p0)?;
            let v1 = self.alloc_vertex(p1)?;
            Some(EdgeEnds::new(v0, v1))
        };
        self.ctx.charge_entities(2, "DXF ellipse curve and edge")?;
        self.ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        ));
        let carrier = if closed {
            EdgeCarrier::Curve(cid)
        } else {
            EdgeCarrier::Bounded(cid, range)
        };
        let mut edge = Edge::new(eid.clone(), carrier);
        edge.ends = ends;
        self.ir.geometry.edges.push(edge);
        self.push_wire_body(def_id, common, "ELLIPSE", vec![eid], Vec::new())
    }

    fn lower_lwpolyline(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        elevation: f64,
        flags: i64,
        extrusion: [f64; 3],
        vertices: &[LwVertex],
    ) -> Result<(), CodecError> {
        let closed = (flags & 1) != 0;
        let segs: Vec<([f64; 2], f64)> = vertices.iter().map(|v| ([v.x, v.y], v.bulge)).collect();
        self.lower_2d_polyline_segments(
            def_id,
            common,
            &Poly2dSpec {
                label: "LWPOLYLINE",
                verts: &segs,
                elevation,
                extrusion,
                closed,
            },
        )
    }

    fn lower_2d_polyline_segments(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &Poly2dSpec<'_>,
    ) -> Result<(), CodecError> {
        let Poly2dSpec {
            label,
            verts,
            elevation,
            extrusion,
            closed,
        } = *spec;
        if verts.len() < 2 || space::arbitrary_axis_frame(extrusion).is_none() {
            self.bump_degenerate();
            return Ok(());
        }
        let n = verts.len();
        let seg_count = if closed {
            n
        } else {
            let Some(count) = n.checked_sub(1) else {
                self.bump_degenerate();
                return Ok(());
            };
            count
        };
        let mut edges = Vec::with_capacity(seg_count);
        for i in 0..seg_count {
            let Some(next_i) = i.checked_add(1).and_then(|v| v.checked_rem(n)) else {
                break;
            };
            let (p0, bulge) = verts[i];
            let (p1, _) = verts[next_i];
            if bulge.is_finite() && bulge != 0.0 {
                if let Some(arc) = space::bulge_arc_to_wcs_mm(
                    p0,
                    p1,
                    elevation,
                    extrusion,
                    bulge,
                    self.mm_per_unit,
                ) {
                    if let Some(eid) =
                        self.emit_circle_edge(arc.circle, arc.start_param, arc.end_param, false)?
                    {
                        edges.push(eid);
                        continue;
                    }
                }
            }
            let (Some(w0), Some(w1)) = (
                space::ocs_to_wcs_mm([p0[0], p0[1], elevation], extrusion, self.mm_per_unit),
                space::ocs_to_wcs_mm([p1[0], p1[1], elevation], extrusion, self.mm_per_unit),
            ) else {
                continue;
            };
            if let Some(eid) = self.emit_line_edge(w0, w1)? {
                edges.push(eid);
            }
        }
        if edges.is_empty() {
            self.bump_degenerate();
            return Ok(());
        }
        self.push_wire_body(def_id, common, label, edges, Vec::new())
    }

    fn lower_polyline(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &PolylineSpec<'_>,
    ) -> Result<(), CodecError> {
        let PolylineSpec {
            flags,
            elevation,
            mesh_mn,
            extrusion,
            vertices,
        } = *spec;
        let [mesh_m, mesh_n] = mesh_mn;
        if (flags & 64) != 0 {
            return self.lower_polyface_mesh(def_id, common, vertices);
        }
        if (flags & 16) != 0 {
            return self.lower_polygon_mesh(def_id, common, flags, mesh_m, mesh_n, vertices);
        }
        let closed = (flags & 1) != 0;
        if (flags & 8) != 0 {
            // 3D WCS polyline.
            let n = vertices.len();
            if n < 2 {
                self.bump_degenerate();
                return Ok(());
            }
            let seg_count = if closed {
                n
            } else {
                let Some(count) = n.checked_sub(1) else {
                    self.bump_degenerate();
                    return Ok(());
                };
                count
            };
            let mut edges = Vec::with_capacity(seg_count);
            for i in 0..seg_count {
                let Some(next_i) = i.checked_add(1).and_then(|v| v.checked_rem(n)) else {
                    break;
                };
                let (Some(w0), Some(w1)) = (
                    space::wcs_to_mm(vertices[i].pos, self.mm_per_unit),
                    space::wcs_to_mm(vertices[next_i].pos, self.mm_per_unit),
                ) else {
                    continue;
                };
                if let Some(eid) = self.emit_line_edge(w0, w1)? {
                    edges.push(eid);
                }
            }
            if edges.is_empty() {
                self.bump_degenerate();
                return Ok(());
            }
            return self.push_wire_body(def_id, common, "POLYLINE3D", edges, Vec::new());
        }
        let segs: Vec<([f64; 2], f64)> = vertices
            .iter()
            .map(|v| ([v.pos[0], v.pos[1]], v.bulge))
            .collect();
        self.lower_2d_polyline_segments(
            def_id,
            common,
            &Poly2dSpec {
                label: "POLYLINE",
                verts: &segs,
                elevation,
                extrusion,
                closed,
            },
        )
    }

    fn lower_polyface_mesh(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        vertices: &[PolyVertex],
    ) -> Result<(), CodecError> {
        let mut pts = Vec::new();
        let mut tris = Vec::new();
        let mut cutter = RingCutter::default();
        let mut feat_edges = Vec::new();
        for v in vertices {
            let is_mesh_vert = (v.flags & 128) != 0 && (v.flags & 64) != 0;
            let is_face_rec = (v.flags & 128) != 0 && (v.flags & 64) == 0;
            if is_mesh_vert {
                if let Some(p) = space::wcs_to_mm(v.pos, self.mm_per_unit) {
                    pts.push(p);
                }
            } else if is_face_rec {
                let mut indices: Vec<(u32, bool)> = Vec::with_capacity(4);
                for raw_idx in v.face_indices {
                    if raw_idx == 0 {
                        continue;
                    }
                    let hidden = raw_idx < 0;
                    let Ok(one_based) = u32::try_from(raw_idx.unsigned_abs()) else {
                        continue;
                    };
                    let Some(zero_based) = one_based.checked_sub(1) else {
                        continue;
                    };
                    if usize::try_from(zero_based)
                        .ok()
                        .is_some_and(|i| i < pts.len())
                    {
                        indices.push((zero_based, hidden));
                    }
                }
                match indices.as_slice() {
                    [(a, ha), (b, hb), (c, hc)] => {
                        tris.push([*a, *b, *c]);
                        if !*ha {
                            feat_edges.push([*a, *b]);
                        }
                        if !*hb {
                            feat_edges.push([*b, *c]);
                        }
                        if !*hc {
                            feat_edges.push([*c, *a]);
                        }
                    }
                    [(a, ha), (b, hb), (c, hc), (d, hd)] => {
                        cutter.cut(&pts, [*a, *b, *c, *d], &mut tris);
                        if !*ha {
                            feat_edges.push([*a, *b]);
                        }
                        if !*hb {
                            feat_edges.push([*b, *c]);
                        }
                        if !*hc {
                            feat_edges.push([*c, *d]);
                        }
                        if !*hd {
                            feat_edges.push([*d, *a]);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.push_tessellation(def_id, common, "PFACE_MESH", pts, tris, feat_edges)
    }

    fn lower_polygon_mesh(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        flags: i64,
        mesh_m: usize,
        mesh_n: usize,
        vertices: &[PolyVertex],
    ) -> Result<(), CodecError> {
        let Some(expected) = mesh_m.checked_mul(mesh_n) else {
            self.bump_degenerate();
            return Ok(());
        };
        if mesh_m < 2 || mesh_n < 2 || vertices.len() < expected {
            self.bump_degenerate();
            return Ok(());
        }
        let mut pts = Vec::with_capacity(expected);
        for v in vertices.iter().take(expected) {
            let Some(p) = space::wcs_to_mm(v.pos, self.mm_per_unit) else {
                self.bump_degenerate();
                return Ok(());
            };
            pts.push(p);
        }
        let closed_m = (flags & 1) != 0;
        let closed_n = (flags & 32) != 0;
        let m_steps = if closed_m {
            mesh_m
        } else {
            let Some(v) = mesh_m.checked_sub(1) else {
                self.bump_degenerate();
                return Ok(());
            };
            v
        };
        let n_steps = if closed_n {
            mesh_n
        } else {
            let Some(v) = mesh_n.checked_sub(1) else {
                self.bump_degenerate();
                return Ok(());
            };
            v
        };
        let mut tris = Vec::new();
        let mut cutter = RingCutter::default();
        for i in 0..m_steps {
            let Some(i1) = i.checked_add(1).and_then(|v| v.checked_rem(mesh_m)) else {
                break;
            };
            for j in 0..n_steps {
                let Some(j1) = j.checked_add(1).and_then(|v| v.checked_rem(mesh_n)) else {
                    break;
                };
                let (Some(a), Some(b), Some(c), Some(d)) = (
                    i.checked_mul(mesh_n)
                        .and_then(|v| v.checked_add(j))
                        .and_then(|v| u32::try_from(v).ok()),
                    i.checked_mul(mesh_n)
                        .and_then(|v| v.checked_add(j1))
                        .and_then(|v| u32::try_from(v).ok()),
                    i1.checked_mul(mesh_n)
                        .and_then(|v| v.checked_add(j1))
                        .and_then(|v| u32::try_from(v).ok()),
                    i1.checked_mul(mesh_n)
                        .and_then(|v| v.checked_add(j))
                        .and_then(|v| u32::try_from(v).ok()),
                ) else {
                    continue;
                };
                cutter.cut(&pts, [a, b, c, d], &mut tris);
            }
        }
        self.push_tessellation(def_id, common, "POLYGON_MESH", pts, tris, Vec::new())
    }

    fn lower_spline(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        flags: i64,
        degree: i64,
        data: &SplineData<'_>,
    ) -> Result<(), CodecError> {
        let SplineData {
            knots,
            control_points,
            weights,
            fit_points,
        } = *data;
        let periodic = (flags & 2) != 0;
        let closed = (flags & 1) != 0;
        let nurbs = if !control_points.is_empty() {
            let Ok(deg) = u32::try_from(degree) else {
                self.bump_degenerate();
                return Ok(());
            };
            let mut poles = Vec::with_capacity(control_points.len());
            for &cp in control_points {
                let Some(p) = space::wcs_to_mm(cp, self.mm_per_unit) else {
                    self.bump_degenerate();
                    return Ok(());
                };
                poles.push(Point3::new(p[0], p[1], p[2]));
            }
            let w_opt = if weights.is_empty() {
                None
            } else if weights.len() == poles.len()
                && weights.iter().all(|w| w.is_finite() && *w > 0.0)
            {
                Some(weights.to_vec())
            } else {
                self.bump_degenerate();
                return Ok(());
            };
            match NurbsCurve::from_lanes(deg, knots.to_vec(), poles, w_opt, periodic) {
                Ok(n) => n,
                Err(_) => {
                    self.bump_degenerate();
                    return Ok(());
                }
            }
        } else if fit_points.len() >= 2 {
            let mut scaled = Vec::with_capacity(fit_points.len());
            for &fp in fit_points {
                let Some(p) = space::wcs_to_mm(fp, self.mm_per_unit) else {
                    self.bump_degenerate();
                    return Ok(());
                };
                scaled.push(p);
            }
            let Some(n) = spline::interpolate_fit_points(&scaled) else {
                self.bump_degenerate();
                return Ok(());
            };
            n
        } else {
            self.bump_degenerate();
            return Ok(());
        };

        let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
            nurbs.degree(),
            nurbs.knots().as_slice(),
            nurbs.pole_rows().count(),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Ok(range) = ParameterInterval::new([domain[0], domain[1]]) else {
            self.bump_degenerate();
            return Ok(());
        };
        let ends = if closed {
            None
        } else {
            let (Some(p0), Some(p1)) = (
                spline::evaluate_nurbs_point(&nurbs, domain[0]),
                spline::evaluate_nurbs_point(&nurbs, domain[1]),
            ) else {
                self.bump_degenerate();
                return Ok(());
            };
            let v0 = self.alloc_vertex(p0)?;
            let v1 = self.alloc_vertex(p1)?;
            Some(EdgeEnds::new(v0, v1))
        };
        let cid = self.alloc_curve_id()?;
        let eid = self.alloc_edge_id()?;
        self.ctx.charge_entities(2, "DXF spline curve and edge")?;
        self.ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        ));
        let carrier = if closed {
            EdgeCarrier::Curve(cid)
        } else {
            EdgeCarrier::Bounded(cid, range)
        };
        let mut edge = Edge::new(eid.clone(), carrier);
        edge.ends = ends;
        self.ir.geometry.edges.push(edge);
        self.push_wire_body(def_id, common, "SPLINE", vec![eid], Vec::new())
    }

    fn lower_3dface(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        corners: [[f64; 3]; 4],
        invis_flags: i64,
    ) -> Result<(), CodecError> {
        let mut pts = Vec::with_capacity(4);
        for c in corners {
            let Some(p) = space::wcs_to_mm(c, self.mm_per_unit) else {
                self.bump_degenerate();
                return Ok(());
            };
            pts.push(p);
        }
        let is_tri = pts[2] == pts[3];
        let (verts, tris, edge_defs): FaceMeshBuild<'_> = if is_tri {
            (
                vec![pts[0], pts[1], pts[2]],
                vec![[0, 1, 2]],
                &[(0, 1, 1), (1, 2, 2), (2, 0, 4)],
            )
        } else {
            let mut tris = Vec::new();
            RingCutter::default().cut(&pts, [0, 1, 2, 3], &mut tris);
            (pts, tris, &[(0, 1, 1), (1, 2, 2), (2, 3, 4), (3, 0, 8)])
        };
        let mut feat_edges = Vec::new();
        for &(a, b, bit) in edge_defs {
            if (invis_flags & bit) == 0 {
                feat_edges.push([a, b]);
            }
        }
        self.push_tessellation(def_id, common, "3DFACE", verts, tris, feat_edges)
    }

    fn lower_solid_trace(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        corners: [[f64; 2]; 4],
        elevation: f64,
        extrusion: [f64; 3],
        is_trace: bool,
    ) -> Result<(), CodecError> {
        let mut pts = Vec::with_capacity(4);
        for c in corners {
            let Some(p) =
                space::ocs_to_wcs_mm([c[0], c[1], elevation], extrusion, self.mm_per_unit)
            else {
                self.bump_degenerate();
                return Ok(());
            };
            pts.push(p);
        }
        // DXF SOLID/TRACE stores vertices in bowtie order: perimeter is 0 -> 1 -> 3 -> 2.
        let is_tri = corners[2] == corners[3];
        let (verts, tris, edges) = if is_tri {
            (
                vec![pts[0], pts[1], pts[2]],
                vec![[0, 1, 2]],
                vec![[0, 1], [1, 2], [2, 0]],
            )
        } else {
            let ring = vec![pts[0], pts[1], pts[3], pts[2]];
            let mut tris = Vec::new();
            RingCutter::default().cut(&ring, [0, 1, 2, 3], &mut tris);
            (ring, tris, vec![[0, 1], [1, 2], [2, 3], [3, 0]])
        };
        let label = if is_trace { "TRACE" } else { "SOLID" };
        self.push_tessellation(def_id, common, label, verts, tris, edges)
    }

    fn push_tessellation(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        name: &str,
        vertices_mm: Vec<[f64; 3]>,
        mut triangles: Vec<[u32; 3]>,
        mut feature_edges: Vec<[u32; 2]>,
    ) -> Result<(), CodecError> {
        if vertices_mm.len() < 3 {
            self.bump_degenerate();
            return Ok(());
        }
        triangles.retain(|&[a, b, c]| {
            let (Some(ia), Some(ib), Some(ic)) = (
                usize::try_from(a).ok(),
                usize::try_from(b).ok(),
                usize::try_from(c).ok(),
            ) else {
                return false;
            };
            let (Some(pa), Some(pb), Some(pc)) = (
                vertices_mm.get(ia),
                vertices_mm.get(ib),
                vertices_mm.get(ic),
            ) else {
                return false;
            };
            pa != pb && pb != pc && pc != pa
        });
        if triangles.is_empty() {
            self.bump_degenerate();
            return Ok(());
        }
        let points: Vec<Point3> = vertices_mm
            .into_iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect();
        let idx = self.next_tess;
        self.next_tess = self
            .next_tess
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DXF tessellation id overflow".to_owned()))?;
        let tid = TessellationId::mint(format!("dxf:model:tessellation#{idx}"))
            .map_err(|e| CodecError::Malformed(format!("invalid tessellation id: {e}")))?;
        let Ok(mut tess) = Tessellation::new(
            tid.clone(),
            TessellationMesh::List {
                vertices: points,
                triangles,
            },
            Vec::new(),
        ) else {
            self.bump_degenerate();
            return Ok(());
        };
        feature_edges.retain(|&[a, b]| a != b);
        for pair in &mut feature_edges {
            if pair[0] > pair[1] {
                pair.swap(0, 1);
            }
        }
        feature_edges.sort_unstable();
        feature_edges.dedup();
        if !feature_edges.is_empty() {
            if let Ok(with_edges) = tess.clone().with_feature_edges(feature_edges) {
                tess = with_edges;
            }
        }
        let resolved_rgb = self.resolve_entity_rgb(common);
        if let Some(rgb) = resolved_rgb {
            drop(self.ensure_color_appearance(rgb)?);
        }
        tess.of = Meshed::Definition {
            definition: def_id.clone(),
            name: NonBlankString::new(name.to_owned()),
            color: resolved_rgb.map(palette::to_ir_color),
            visible: (!common.invisible).then_some(true).or(Some(false)),
        };
        self.ctx.charge_entities(1, "DXF tessellation")?;
        self.ir.model.tessellations.push(tess);
        self.assign_layer_item(
            &common.layer,
            PresentationItem::Tessellation { tessellation: tid },
        )?;
        Ok(())
    }

    fn lower_text(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &TextSpec<'_>,
    ) -> Result<(), CodecError> {
        let TextSpec {
            ins_pt,
            align_pt,
            elevation,
            height,
            rotation_deg,
            text,
            horiz_align,
            vert_align,
            extrusion,
        } = *spec;
        let use_align = matches!(horiz_align, 1 | 2 | 4) || vert_align != 0;
        let pt2 = if use_align {
            align_pt.unwrap_or(ins_pt)
        } else {
            ins_pt
        };
        let Some(plane) =
            space::ocs_plane_transform_mm([pt2[0], pt2[1], elevation], extrusion, self.mm_per_unit)
        else {
            self.bump_degenerate();
            return Ok(());
        };
        let cleaned = spline::clean_dxf_text(text, false);
        let rot = rotation_deg
            .is_finite()
            .then(|| rotation_deg.to_radians())
            .and_then(Angle::new);
        let placement = Some(Placement::Plane {
            plane,
            at: FiniteVector::new([0.0, 0.0]),
            rotation: rot,
        });
        let mut pres = Presentation::new(Some(cleaned), placement, Vec::new());
        pres.form = Some(PresentationForm::Note);
        if let Some(h) = PositiveLength::new(height * self.mm_per_unit) {
            pres.text_style = Some(TextStyle {
                height: Some(h),
                ..TextStyle::new()
            });
        }
        self.push_pmi(def_id, common, "TEXT", pres)
    }

    fn lower_mtext(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        spec: &MtextSpec<'_>,
    ) -> Result<(), CodecError> {
        let MtextSpec {
            ins_pt,
            text_height,
            text,
            x_axis_dir,
            rotation_deg,
            extrusion,
        } = *spec;
        let Some((ax, ay, _)) = space::arbitrary_axis_frame(extrusion) else {
            self.bump_degenerate();
            return Ok(());
        };
        let Some(plane) = space::ocs_plane_transform_mm(ins_pt, extrusion, self.mm_per_unit) else {
            self.bump_degenerate();
            return Ok(());
        };
        let rot_rad = if let Some(dir) = x_axis_dir {
            let x = dir[0] * ax[0] + dir[1] * ax[1] + dir[2] * ax[2];
            let y = dir[0] * ay[0] + dir[1] * ay[1] + dir[2] * ay[2];
            y.portable_atan2(x)
        } else {
            rotation_deg.unwrap_or(0.0).to_radians()
        };
        let cleaned = spline::clean_dxf_text(text, true);
        let placement = Some(Placement::Plane {
            plane,
            at: FiniteVector::new([0.0, 0.0]),
            rotation: Angle::new(rot_rad),
        });
        let mut pres = Presentation::new(Some(cleaned), placement, Vec::new());
        pres.form = Some(PresentationForm::Note);
        if let Some(h) = PositiveLength::new(text_height * self.mm_per_unit) {
            pres.text_style = Some(TextStyle {
                height: Some(h),
                ..TextStyle::new()
            });
        }
        self.push_pmi(def_id, common, "MTEXT", pres)
    }

    fn push_pmi(
        &mut self,
        def_id: &ProductDefinitionId,
        common: &EntityCommon,
        name: &str,
        pres: Presentation,
    ) -> Result<(), CodecError> {
        let idx = self.next_pmi;
        self.next_pmi = self
            .next_pmi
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
        ann.name = Some(name.to_owned());
        self.ctx.charge_entities(1, "DXF text annotation")?;
        self.ir.model.pmi.push(ann);
        self.assign_layer_item(&common.layer, PresentationItem::Pmi { annotation: pid })?;
        Ok(())
    }

    fn lower_insert(
        &mut self,
        def_id: &ProductDefinitionId,
        current_block: Option<&str>,
        block_edges: &HashMap<String, Vec<String>>,
        common: &EntityCommon,
        spec: &InsertSpec<'_>,
    ) -> Result<(), CodecError> {
        let InsertSpec {
            block_name,
            ins_pt,
            scale,
            rotation_deg,
            extrusion,
            cols,
            rows,
            col_spacing,
            row_spacing,
        } = *spec;
        let key = block_name.to_ascii_lowercase();
        let Some((proto_id, base_point, _)) = self.block_defs.get(&key).cloned() else {
            if let Some(next) = self.invalid_block_count.checked_add(1) {
                self.invalid_block_count = next;
            }
            return Ok(());
        };
        if let Some(owner_blk) = current_block {
            if reaches_block(block_edges, &key, owner_blk) {
                if let Some(next) = self.cyclic_block_count.checked_add(1) {
                    self.cyclic_block_count = next;
                }
                return Ok(());
            }
        }
        let rot_rad = rotation_deg.to_radians();
        let total_cells = usize::from(rows)
            .checked_mul(usize::from(cols))
            .unwrap_or(MAX_MINSERT_CELLS);
        let emit_cells = total_cells.min(MAX_MINSERT_CELLS);
        if total_cells > MAX_MINSERT_CELLS {
            self.minsert_capped = true;
        }
        let mut emitted = 0_usize;
        for row in 0..rows {
            if emitted >= emit_cells {
                break;
            }
            for col in 0..cols {
                if emitted >= emit_cells {
                    break;
                }
                let cell_off = [f64::from(col) * col_spacing, f64::from(row) * row_spacing];
                let Some(xform) = space::build_insert_transform(
                    ins_pt,
                    base_point,
                    scale,
                    rot_rad,
                    extrusion,
                    cell_off,
                    self.mm_per_unit,
                ) else {
                    self.bump_degenerate();
                    emitted = emitted.checked_add(1).unwrap_or(emit_cells);
                    continue;
                };
                let idx = self.next_occ;
                self.next_occ = self.next_occ.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("DXF occurrence id overflow".to_owned())
                })?;
                let occ_id = OccurrenceId::mint(format!("dxf:model:occurrence#{idx}"))
                    .map_err(|e| CodecError::Malformed(format!("invalid occurrence id: {e}")))?;
                let mut occ = Occurrence::new(occ_id.clone(), proto_id.clone(), Some(xform));
                occ.name = Some(block_name.to_owned());
                if common.invisible {
                    occ.visible = Some(false);
                }
                self.ctx.charge_entities(1, "DXF block occurrence")?;
                self.ir.model.occurrences.push(occ);
                if let Some(&def_idx) = self.def_indices.get(def_id) {
                    self.ir.model.product_definitions[def_idx]
                        .occurrences
                        .push(occ_id.clone());
                }
                self.assign_layer_item(
                    &common.layer,
                    PresentationItem::Occurrence { occurrence: occ_id },
                )?;
                emitted = emitted.checked_add(1).unwrap_or(emit_cells);
            }
        }
        Ok(())
    }
}

struct EllipseSpec {
    center: [f64; 3],
    major_axis: [f64; 3],
    ratio: f64,
    params: [f64; 2],
    extrusion: [f64; 3],
}

struct Poly2dSpec<'a> {
    label: &'a str,
    verts: &'a [([f64; 2], f64)],
    elevation: f64,
    extrusion: [f64; 3],
    closed: bool,
}

struct PolylineSpec<'a> {
    flags: i64,
    elevation: f64,
    mesh_mn: [usize; 2],
    extrusion: [f64; 3],
    vertices: &'a [PolyVertex],
}

type FaceMeshBuild<'a> = (Vec<[f64; 3]>, Vec<[u32; 3]>, &'a [(u32, u32, i64)]);

struct SplineData<'a> {
    knots: &'a [f64],
    control_points: &'a [[f64; 3]],
    weights: &'a [f64],
    fit_points: &'a [[f64; 3]],
}

struct TextSpec<'a> {
    ins_pt: [f64; 2],
    align_pt: Option<[f64; 2]>,
    elevation: f64,
    height: f64,
    rotation_deg: f64,
    text: &'a str,
    horiz_align: i64,
    vert_align: i64,
    extrusion: [f64; 3],
}

struct MtextSpec<'a> {
    ins_pt: [f64; 3],
    text_height: f64,
    text: &'a str,
    x_axis_dir: Option<[f64; 3]>,
    rotation_deg: Option<f64>,
    extrusion: [f64; 3],
}

struct InsertSpec<'a> {
    block_name: &'a str,
    ins_pt: [f64; 3],
    scale: [f64; 3],
    rotation_deg: f64,
    extrusion: [f64; 3],
    cols: u16,
    rows: u16,
    col_spacing: f64,
    row_spacing: f64,
}

struct HatchSpec<'a> {
    elevation: f64,
    extrusion: [f64; 3],
    pattern_name: Option<&'a str>,
    solid_fill: bool,
    paths: &'a [HatchPath],
}

struct LeaderSpec<'a> {
    dim_style: Option<&'a str>,
    arrowhead_on: bool,
    path_type: i64,
    creation_flag: i64,
    vertices: &'a [[f64; 3]],
    extrusion: [f64; 3],
}

struct DimensionSpec<'a> {
    block_name: Option<&'a str>,
    dim_style: Option<&'a str>,
    dim_overrides: Option<&'a DimStyleOverrides>,
    dim_type: i64,
    override_text: &'a str,
    measurement: Option<f64>,
    def_pt: [f64; 3],
    text_midpt: [f64; 3],
    pt13: [f64; 3],
    pt14: [f64; 3],
    pt15: [f64; 3],
    pt16: [f64; 3],
    rotation_deg: f64,
    text_rotation_deg: f64,
    extrusion: [f64; 3],
}

fn is_paper_space_entity(ent: &DxfEntity) -> bool {
    match ent {
        DxfEntity::Line { common, .. }
        | DxfEntity::Point { common, .. }
        | DxfEntity::Ray { common, .. }
        | DxfEntity::Xline { common, .. }
        | DxfEntity::Circle { common, .. }
        | DxfEntity::Arc { common, .. }
        | DxfEntity::Ellipse { common, .. }
        | DxfEntity::LwPolyline { common, .. }
        | DxfEntity::Polyline { common, .. }
        | DxfEntity::Spline { common, .. }
        | DxfEntity::Hatch { common, .. }
        | DxfEntity::Dimension { common, .. }
        | DxfEntity::Tolerance { common, .. }
        | DxfEntity::Leader { common, .. }
        | DxfEntity::MultiLeader { common, .. }
        | DxfEntity::Viewport { common, .. }
        | DxfEntity::Face3d { common, .. }
        | DxfEntity::SolidTrace { common, .. }
        | DxfEntity::Text { common, .. }
        | DxfEntity::Mtext { common, .. }
        | DxfEntity::Insert { common, .. }
        | DxfEntity::Acis { common, .. } => common.paper_space,
    }
}

fn reaches_block(edges: &HashMap<String, Vec<String>>, start: &str, target: &str) -> bool {
    if start == target {
        return true;
    }
    let mut stack = vec![start];
    let mut visited = BTreeSet::new();
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur) {
            continue;
        }
        if let Some(children) = edges.get(cur) {
            for next in children {
                if next == target {
                    return true;
                }
                stack.push(next.as_str());
            }
        }
    }
    false
}

fn insert_native_opt(
    map: &mut cadmpeg_ir::design::options::NativeOptions,
    key: &str,
    value: NativeOption,
) {
    if let Ok(name) = cadmpeg_ir::design::names::CodecName::try_from(key.to_owned()) {
        map.insert(name, value);
    }
}

fn eval_circle(circle: &CircleCurve, param: f64) -> [f64; 3] {
    let center = circle.center().get();
    let radius = circle.radius().get();
    let axis_u = *circle.frame().reference().as_raw();
    let axis_v = *circle.frame().binormal().as_raw();
    let (sin_t, cos_t) = param.portable_sin_cos();
    [
        center.x + radius * (cos_t * axis_u.x + sin_t * axis_v.x),
        center.y + radius * (cos_t * axis_u.y + sin_t * axis_v.y),
        center.z + radius * (cos_t * axis_u.z + sin_t * axis_v.z),
    ]
}

fn eval_ellipse(ellipse: &EllipseCurve, param: f64) -> [f64; 3] {
    let center = ellipse.center().get();
    let maj_r = ellipse.major_radius().get();
    let min_r = ellipse.minor_radius().get();
    let axis_u = *ellipse.frame().reference().as_raw();
    let axis_v = *ellipse.frame().binormal().as_raw();
    let (sin_t, cos_t) = param.portable_sin_cos();
    [
        center.x + maj_r * cos_t * axis_u.x + min_r * sin_t * axis_v.x,
        center.y + maj_r * cos_t * axis_u.y + min_r * sin_t * axis_v.y,
        center.z + maj_r * cos_t * axis_u.z + min_r * sin_t * axis_v.z,
    ]
}

/// Cuts quads into triangles, reusing its buffers from one quad to the next.
#[derive(Default)]
struct RingCutter {
    corners: Vec<Point3>,
    cuts: Vec<[usize; 3]>,
}

impl RingCutter {
    /// Appends to `triangles` the two triangles of the quad `ring`, whose
    /// entries are positions in `points`. Both lie inside its outline where
    /// the outline does not cross itself.
    fn cut(&mut self, points: &[[f64; 3]], ring: [u32; 4], triangles: &mut Vec<[u32; 3]>) {
        self.corners.clear();
        self.corners.extend(
            ring.iter()
                .filter_map(|&at| points.get(usize::try_from(at).ok()?))
                .map(|&[x, y, z]| Point3::new(x, y, z)),
        );
        if self.corners.len() != ring.len() {
            return;
        }
        self.cuts.clear();
        cadmpeg_tessellate::polygon(
            &self.corners,
            cadmpeg_tessellate::POLYGON_EAR_LIMIT,
            &mut self.cuts,
        );
        triangles.extend(self.cuts.iter().map(|cut| cut.map(|corner| ring[corner])));
    }
}
