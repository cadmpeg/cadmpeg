// SPDX-License-Identifier: Apache-2.0
//! Projection of [`super::ViewsData`] into neutral CADIR drawings, saved views,
//! PMI annotations, assets, and truthful transfer losses.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{image_media_type, image_media_type_from_bytes, Asset, AssetContent};
use cadmpeg_ir::design::dimension::Dimension as ParamDim;
use cadmpeg_ir::design::names::{CodecId, CodecName};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::drawings::{
    CurveSource, Drawing, DrawingCurve, DrawingCurveGeometry, DrawingDefinition, Placed, Sheet,
    SheetSize, View, ViewDerivation,
};
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::numeric::planar::product_corners;
use cadmpeg_ir::pmi::{
    MeasuredIn, Placement, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint3, FiniteReal, FiniteVector, InteriorAngle, NonzeroVector, PositiveLength,
    PositiveReal, UnitVector3,
};
use cadmpeg_ir::topology::ShellMember;
use cadmpeg_ir::views::{SavedView, SectionPlane, ViewCamera, ViewProjection, ViewSection};
use cadmpeg_ir::CadIr;

use crate::container::insert_attribute;
use crate::geometry::ElementGeometry;
use crate::ids::{self, view_asset_id as asset_id_for, DocKey};
use crate::loss::RvtLossCode;
use crate::model::RvtModel;
use crate::space;
use crate::structure::PlacementData;

use super::types::{
    BoundedSpace, CurveElemKind, DimKind, GridGeometry, RawCurve3d, ScheduleCell, ScheduleRecord,
    ViewKind, ViewRecord, ViewerRecord,
};

const MM_PER_POINT: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0 / 72.0;
// resource-cap: MAX_SCHEDULE_EMITTED_ROWS = 2
const MAX_SCHEDULE_EMITTED_ROWS: usize = 256;
const MIN_VEC_NORM_SQ: f64 = 1.0e-18;
const MIN_ANGLE_RAD: f64 = 1.0e-9;
const MIN_DIR_LEN_FT: f64 = 1.0e-6;
const MIN_PROJ_DIST_FT: f64 = 1.0e-6;
const MIN_VIEW_EXTENT_FT: f64 = 1.0e-6;
const MIN_VEC_LEN_FT: f64 = 1.0e-9;
const ORTHO_DOT_TOL: f64 = 1.0e-3;
const FULL_CIRCLE_SWEEP_TOL: f64 = 1.0e-6;
const GRID_Z_REACH_TOL_FT: f64 = 1.0e-3;

fn rvt_key(name: &str) -> Option<CodecName> {
    let codec = CodecId::new("rvt")?;
    CodecName::new(&codec, name)
}

fn put_opt(opts: &mut NativeOptions, key: &str, val: NativeOption) {
    if let Some(name) = rvt_key(key) {
        // discarded-value: recording the option on `opts` is the whole effect
        let _ = state_option(opts, name, val);
    }
}

fn put_text(opts: &mut NativeOptions, key: &str, val: &str) {
    put_opt(opts, key, NativeOption::text(val));
}

fn put_i64(opts: &mut NativeOptions, key: &str, val: i64) {
    put_opt(opts, key, NativeOption::Integer(ParamDim::Literal(val)));
}

fn put_u64(opts: &mut NativeOptions, key: &str, val: u64) {
    if let Ok(i) = i64::try_from(val) {
        put_i64(opts, key, i);
    }
}

fn put_bool(opts: &mut NativeOptions, key: &str, val: bool) {
    put_opt(opts, key, NativeOption::Bool(ParamDim::Literal(val)));
}

fn put_real(opts: &mut NativeOptions, key: &str, val: f64) {
    if let Some(r) = FiniteReal::new(val) {
        put_opt(opts, key, NativeOption::Real(ParamDim::Literal(r)));
    }
}

fn put_id_list(opts: &mut NativeOptions, key: &str, ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    let items: Vec<NativeOption> = ids
        .iter()
        .filter_map(|&id| i64::try_from(id).ok())
        .map(|i| NativeOption::Integer(ParamDim::Literal(i)))
        .collect();
    if !items.is_empty() {
        put_opt(opts, key, NativeOption::List(items));
    }
}

fn put_elem_id(opts: &mut NativeOptions, elem_id: u64) {
    put_u64(opts, "element_id", elem_id);
}

const CAT_TITLE_BLOCKS: i64 = -2_000_280;
// resource-cap: MAX_SYMBOL_CAT_HOPS = 2
const MAX_SYMBOL_CAT_HOPS: usize = 8;

fn resolve_pmi_target(
    doc: DocKey,
    elem_id: u64,
    emitted_occs: &BTreeSet<String>,
    emitted_defs: &BTreeSet<String>,
) -> Option<InstanceTarget<PmiTarget>> {
    let occ_id = ids::occurrence_id(doc, elem_id, 0);
    if emitted_occs.contains(occ_id.as_str()) {
        return Some(InstanceTarget::new(PmiTarget::Occurrence {
            occurrence: occ_id,
        }));
    }
    let inplace_id = ids::inplace_definition_id(doc, elem_id);
    if emitted_defs.contains(inplace_id.as_str()) {
        return Some(InstanceTarget::new(PmiTarget::Product {
            product: inplace_id,
        }));
    }
    let type_id = ids::family_type_definition_id(doc, elem_id);
    if emitted_defs.contains(type_id.as_str()) {
        return Some(InstanceTarget::new(PmiTarget::Product { product: type_id }));
    }
    let codec = CodecId::new("rvt")?;
    let name = NonBlankString::new(format!("e{elem_id}"))?;
    Some(InstanceTarget::new(PmiTarget::unresolved(codec, name)))
}

fn resolve_instance_category(
    inst: &crate::structure::FamilyInstanceRecord,
    placement: &PlacementData,
) -> Option<i64> {
    if let Some(cid) = inst.category_id {
        return Some(cid);
    }
    let mut cur_sym_id = inst.drawn_symbol_id.or(inst.master_symbol_id);
    let mut fam_id = None;
    for _ in 0..MAX_SYMBOL_CAT_HOPS {
        let Some(sid) = cur_sym_id else {
            break;
        };
        let Some(sym) = placement.symbols.get(&sid) else {
            break;
        };
        if let Some(cid) = sym.category_id {
            return Some(cid);
        }
        if fam_id.is_none() {
            fam_id = sym.family_id;
        }
        if sym.master_id == cur_sym_id {
            break;
        }
        cur_sym_id = sym.master_id;
    }
    if let Some(fid) = fam_id {
        if let Some(cid) = placement.families.get(&fid).and_then(|f| f.category_id) {
            return Some(cid);
        }
        for sur in placement.family_surrogates.values() {
            if sur.target_elem_id == Some(fid) {
                if let Some(cid) = sur.category_id {
                    return Some(cid);
                }
            }
        }
    }
    None
}

fn compute_sheet_sizes(
    sheet_ids: &BTreeSet<u64>,
    placement: &PlacementData,
    elem_geoms: &BTreeMap<u64, ElementGeometry>,
    ir: &CadIr,
) -> BTreeMap<u64, SheetSize> {
    let mut candidates: Vec<(u64, u64, Option<cadmpeg_ir::transform::Transform>)> = Vec::new();
    for inst in placement.family_instances.values() {
        let Some(sheet_id) = inst.owner_view_id.filter(|id| sheet_ids.contains(id)) else {
            continue;
        };
        if resolve_instance_category(inst, placement) != Some(CAT_TITLE_BLOCKS) {
            continue;
        }
        if let Some(sym_id) = inst.drawn_symbol_id.or(inst.master_symbol_id) {
            candidates.push((sheet_id, sym_id, inst.transform_mm));
        }
    }
    if candidates.is_empty() {
        return BTreeMap::new();
    }

    let target_body_ids: BTreeSet<&str> = candidates
        .iter()
        .filter_map(|(_, sym_id, _)| elem_geoms.get(sym_id))
        .flat_map(|eg| eg.bodies.iter().map(cadmpeg_ir::ids::BodyId::as_str))
        .collect();
    if target_body_ids.is_empty() {
        return BTreeMap::new();
    }

    let mut region_to_body: BTreeMap<&str, &str> = BTreeMap::new();
    for reg in &ir.geometry.regions {
        let body_key = reg.body.as_str();
        if target_body_ids.contains(body_key) {
            region_to_body.insert(reg.id.as_str(), body_key);
        }
    }
    let mut edge_to_bodies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut vertex_to_bodies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for shell in &ir.geometry.shells {
        let Some(&body_key) = region_to_body.get(shell.region.as_str()) else {
            continue;
        };
        for member in &shell.members {
            match member {
                ShellMember::WireEdge { id } => {
                    edge_to_bodies
                        .entry(id.as_str())
                        .or_default()
                        .push(body_key);
                }
                ShellMember::FreeVertex { id } => {
                    vertex_to_bodies
                        .entry(id.as_str())
                        .or_default()
                        .push(body_key);
                }
                ShellMember::Subd { .. } => {}
            }
        }
    }
    if edge_to_bodies.is_empty() && vertex_to_bodies.is_empty() {
        return BTreeMap::new();
    }

    for edge in &ir.geometry.edges {
        if let Some(bodies) = edge_to_bodies.get(edge.id.as_str()) {
            if let Some(ends) = &edge.ends {
                for vid in [ends.start.as_str(), ends.end.as_str()] {
                    vertex_to_bodies
                        .entry(vid)
                        .or_default()
                        .extend(bodies.iter().copied());
                }
            }
        }
    }
    let mut point_to_bodies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for vertex in &ir.geometry.vertices {
        if let Some(bodies) = vertex_to_bodies.get(vertex.id.as_str()) {
            point_to_bodies
                .entry(vertex.point.as_str())
                .or_default()
                .extend(bodies.iter().copied());
        }
    }
    let mut body_bounds: BTreeMap<&str, [f64; 4]> = BTreeMap::new();
    for point in &ir.geometry.points {
        if let Some(bodies) = point_to_bodies.get(point.id.as_str()) {
            let p = point.position().get();
            for &body_key in bodies {
                let entry = body_bounds.entry(body_key).or_insert([p.x, p.y, p.x, p.y]);
                if p.x < entry[0] {
                    entry[0] = p.x;
                }
                if p.y < entry[1] {
                    entry[1] = p.y;
                }
                if p.x > entry[2] {
                    entry[2] = p.x;
                }
                if p.y > entry[3] {
                    entry[3] = p.y;
                }
            }
        }
    }

    let mut out: BTreeMap<u64, (f64, SheetSize)> = BTreeMap::new();
    for (sheet_id, sym_id, trf_opt) in candidates {
        let Some(eg) = elem_geoms.get(&sym_id) else {
            continue;
        };
        let mut bbox: Option<[f64; 4]> = None;
        for bid in &eg.bodies {
            let Some(&b) = body_bounds.get(bid.as_str()) else {
                continue;
            };
            bbox = Some(match bbox {
                None => b,
                Some(cur) => [
                    cur[0].min(b[0]),
                    cur[1].min(b[1]),
                    cur[2].max(b[2]),
                    cur[3].max(b[3]),
                ],
            });
        }
        let Some([x0, y0, x1, y1]) = bbox else {
            continue;
        };
        let (w_mm, h_mm) = if let Some(trf) = trf_opt {
            let rows = trf.affine_rows();
            let corners = product_corners([x0, x1], [y0, y1]).map(<[f64; 2]>::from);
            let mut tx0 = f64::INFINITY;
            let mut ty0 = f64::INFINITY;
            let mut tx1 = f64::NEG_INFINITY;
            let mut ty1 = f64::NEG_INFINITY;
            for [cx, cy] in corners {
                let tx = rows[0][0] * cx + rows[0][1] * cy;
                let ty = rows[1][0] * cx + rows[1][1] * cy;
                tx0 = tx0.min(tx);
                ty0 = ty0.min(ty);
                tx1 = tx1.max(tx);
                ty1 = ty1.max(ty);
            }
            (tx1 - tx0, ty1 - ty0)
        } else {
            (x1 - x0, y1 - y0)
        };
        let (Some(width), Some(height)) = (PositiveLength::new(w_mm), PositiveLength::new(h_mm))
        else {
            continue;
        };
        let area = w_mm * h_mm;
        if out.get(&sheet_id).is_none_or(|(prev, _)| area > *prev) {
            out.insert(sheet_id, (area, SheetSize { width, height }));
        }
    }
    out.into_iter().map(|(k, (_, sz))| (k, sz)).collect()
}

/// Emits every views-module record into `ir` and appends truthful diagnostics to `losses`.
pub(super) fn emit_all(
    ctx: &DecodeContext<'_>,
    inputs: &super::ViewEmitInputs<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let model = inputs.model;
    let vdata = inputs.views;
    let placement = inputs.placement;
    let elem_geoms = inputs.elem_geoms;

    // Collect view-local detail lines grouped by owner view ID.
    let mut detail_curves_by_view: BTreeMap<u64, Vec<&super::types::CurveLineRecord>> =
        BTreeMap::new();
    let mut model_line_count = 0_usize;
    for (&curve_id, curve) in &vdata.curves {
        if curve.kind == CurveElemKind::DetailLine {
            if let Some(vid) = curve.owner_view_id {
                detail_curves_by_view.entry(vid).or_default().push(curve);
            }
        } else if curve.kind == CurveElemKind::ModelLine
            && elem_geoms
                .get(&curve_id)
                .is_none_or(|g| g.bodies.is_empty())
        {
            model_line_count += 1;
        }
    }

    // Collect placed viewports per sheet.
    let mut viewports_by_sheet: BTreeMap<u64, Vec<&super::types::ViewportRecord>> = BTreeMap::new();
    for vp in vdata.viewports.values() {
        if let Some(sheet_id) = vp.sheet_id {
            viewports_by_sheet.entry(sheet_id).or_default().push(vp);
        }
    }

    // Index valid emitted view DrawingIds so sheets/annotations never dangle.
    let valid_view_ids: BTreeSet<u64> = vdata.views.keys().copied().collect();
    let mut emitted_drawing_ids: BTreeSet<u64> = BTreeSet::new();
    let mut emitted_sheet_ids: BTreeSet<u64> = BTreeSet::new();

    let mut view_count = 0_usize;
    let mut sheet_count = 0_usize;
    let mut saved_view_count = 0_usize;
    let mut viewport_count = 0_usize;
    let mut unplaced_viewport_count = 0_usize;

    // First emit non-sheet views as DrawingDefinition::View (and 3D views as SavedView).
    for view in vdata.views.values() {
        if view.kind == ViewKind::Sheet {
            continue;
        }
        let did = ids::drawing_id(view.doc, view.id);
        let viewer = view.viewer_id.and_then(|vid| vdata.viewers.get(&vid));
        let mut drawing_view = View::default();
        if let Some(scale) = view.scale.and_then(PositiveReal::new) {
            drawing_view.scale = Some(scale);
        }
        if let Some(plane) = &view.plane {
            let origin_mm = space::xyz_ft_to_mm(plane.origin_ft);
            drawing_view.origin = FinitePoint3::new(origin_mm.into());
            drawing_view.direction = NonzeroVector::new(plane.view_dir);
            drawing_view.x_direction = NonzeroVector::new(plane.horz_dir);
            if view.kind == ViewKind::Section {
                drawing_view.derivation = Some(ViewDerivation::Section {
                    of: viewer
                        .and_then(|v| v.parent_view_id)
                        .filter(|pid| valid_view_ids.contains(pid))
                        .map(|pid| ids::drawing_id(view.doc, pid)),
                    mark: None,
                    origin: FinitePoint3::new(origin_mm.into()),
                    normal: NonzeroVector::new(plane.view_dir),
                });
            }
        }

        // Project detail lines belonging to this view into its local frame.
        if let Some(lines) = detail_curves_by_view.get(&view.id) {
            for line in lines {
                if let Some(geom) = project_curve_to_view(line.curve.as_ref(), view) {
                    drawing_view.curves.push(DrawingCurve::new(geom));
                }
            }
        }

        // Project grid lines crossing plan view elevations into the view as centerlines.
        if view.kind == ViewKind::Plan {
            let plan_z_ft = view_level_z_ft(view, model);
            for grid in vdata.grids.values() {
                if let Some(geom) = project_grid_to_view(grid.geometry.as_ref(), view, plan_z_ft) {
                    let mut dc = DrawingCurve::new(geom);
                    dc.source = Some(CurveSource::CenterLine);
                    drawing_view.curves.push(dc);
                }
            }
        }

        let mut drawing =
            Drawing::new(did.clone(), DrawingDefinition::View(Box::new(drawing_view)));
        if !view.name.is_empty() {
            drawing.name = Some(view.name.clone());
        }
        put_elem_id(&mut drawing.source_settings, view.id);
        populate_view_settings(view, viewer, vdata, &mut drawing.source_settings);

        if view.kind == ViewKind::Schedule {
            if let Some(sched) = vdata.schedules.get(&view.id) {
                populate_schedule_options(sched, &mut drawing.native_options, losses);
            }
        }

        ir.model.drawings.push(drawing);
        emitted_drawing_ids.insert(view.id);
        view_count += 1;

        if view.kind == ViewKind::ThreeD {
            if let Some(sv) = build_saved_view(view, viewer, vdata) {
                ir.model.saved_views.push(sv);
                saved_view_count += 1;
            }
        }
    }

    // Compute sheet paper sizes from placed titleblock symbol wire bounds.
    let sheet_ids: BTreeSet<u64> = vdata
        .views
        .values()
        .filter(|v| v.kind == ViewKind::Sheet && v.sheet.is_some())
        .map(|v| v.id)
        .collect();
    let sheet_sizes = compute_sheet_sizes(&sheet_ids, placement, elem_geoms, ir);

    // Index emitted product definitions and occurrences for PMI target resolution.
    let emitted_occs: BTreeSet<String> = ir
        .model
        .occurrences
        .iter()
        .map(|o| o.id.as_str().to_owned())
        .collect();
    let emitted_defs: BTreeSet<String> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.as_str().to_owned())
        .collect();

    // Emit sheets as DrawingDefinition::Sheet referencing already-emitted view DrawingIds.
    for view in vdata.views.values() {
        if view.kind != ViewKind::Sheet {
            continue;
        }
        let Some(sheet_meta) = &view.sheet else {
            continue;
        };
        let mut items = Vec::new();
        if let Some(vps) = viewports_by_sheet.get(&view.id) {
            for vp in vps {
                let Some(target_view_id) = vp.view_id else {
                    unplaced_viewport_count += 1;
                    continue;
                };
                if !emitted_drawing_ids.contains(&target_view_id) {
                    unplaced_viewport_count += 1;
                    continue;
                }
                let position = vp.offset_ft.and_then(|o| {
                    FiniteVector::new([space::feet_to_mm(o[0]), space::feet_to_mm(o[1])])
                });
                let rotation = match vp.orientation {
                    Some(1) => Angle::new(-std::f64::consts::FRAC_PI_2),
                    Some(2) => Angle::new(std::f64::consts::FRAC_PI_2),
                    _ => None,
                };
                let mut placed = Placed::new(ids::drawing_id(view.doc, target_view_id));
                placed.position = position;
                placed.rotation = rotation;
                items.push(placed);
                viewport_count += 1;
            }
        }
        let mut sheet = Sheet::new();
        sheet.items = items;
        sheet.size = sheet_sizes.get(&view.id).copied();
        if let Some(scale) = view.scale.and_then(PositiveReal::new) {
            sheet.scale = Some(scale);
        }
        if let Some(first_rev_id) = sheet_meta.revision_ids.first() {
            if let Some(rev) = vdata.revisions.get(first_rev_id) {
                if let Some(num) = rev.number.as_deref().and_then(NonBlankString::new) {
                    sheet.revision = Some(num);
                }
            }
        }

        let did = ids::drawing_id(view.doc, view.id);
        let mut drawing = Drawing::new(did, DrawingDefinition::Sheet(sheet));
        let display = if view.name.is_empty() {
            sheet_meta.number.clone()
        } else {
            format!("{} - {}", sheet_meta.number, view.name)
        };
        drawing.name = Some(display);
        put_elem_id(&mut drawing.source_settings, view.id);
        put_text(
            &mut drawing.source_settings,
            "sheet_number",
            &sheet_meta.number,
        );
        if let Some(d) = &sheet_meta.date {
            put_text(&mut drawing.source_settings, "sheet_date", d);
        }
        if let Some(v) = &sheet_meta.drawn_by {
            put_text(&mut drawing.source_settings, "drawn_by", v);
        }
        if let Some(v) = &sheet_meta.checked_by {
            put_text(&mut drawing.source_settings, "checked_by", v);
        }
        if let Some(v) = &sheet_meta.designed_by {
            put_text(&mut drawing.source_settings, "designed_by", v);
        }
        if let Some(v) = &sheet_meta.approved_by {
            put_text(&mut drawing.source_settings, "approved_by", v);
        }
        if let Some(v) = &sheet_meta.issue_date {
            put_text(&mut drawing.source_settings, "issue_date", v);
        }
        if let Some(sched) = sheet_meta.scheduled {
            put_bool(&mut drawing.source_settings, "scheduled", sched);
        }
        put_id_list(
            &mut drawing.source_settings,
            "revision_ids",
            &sheet_meta.revision_ids,
        );
        if let Some(gg) = sheet_meta.guide_grid_id {
            put_u64(&mut drawing.source_settings, "guide_grid_id", gg);
        }
        // Attach detail numbers & title settings from placed viewports in order.
        if let Some(vps) = viewports_by_sheet.get(&view.id) {
            let mut vp_meta = Vec::new();
            for vp in vps {
                let Some(vid) = vp.view_id else {
                    continue;
                };
                if !emitted_drawing_ids.contains(&vid) {
                    continue;
                }
                let style = vp.attr_id.and_then(|aid| vdata.viewport_styles.get(&aid));
                let mut parts = vec![format!("vp{}:v{vid}", vp.id)];
                if let Some(det) = &vp.detail_number {
                    parts.push(format!("det={det}"));
                }
                if let Some(sc) = vp.scale {
                    parts.push(format!("scale={sc}"));
                }
                if let Some(st) = style {
                    if let Some(lbl) = st.show_label {
                        parts.push(format!("title={}", lbl != 0));
                    }
                    if let Some(ext) = st.show_extension_line {
                        parts.push(format!("ext={ext}"));
                    }
                }
                vp_meta.push(NativeOption::text(parts.join(":")));
            }
            if !vp_meta.is_empty() {
                put_opt(
                    &mut drawing.native_options,
                    "viewports",
                    NativeOption::List(vp_meta),
                );
            }
        }
        ir.model.drawings.push(drawing);
        emitted_drawing_ids.insert(view.id);
        emitted_sheet_ids.insert(view.id);
        sheet_count += 1;
    }

    // Emit grids as PMI Datum annotations (never building solids).
    for grid in vdata.grids.values() {
        let mut ann = PmiAnnotation::new(
            ids::pmi_id(grid.doc, grid.id, 0),
            Vec::new(),
            PmiDefinition::Datum {
                identification: NonBlankString::new(grid.name.clone()),
            },
        );
        if !grid.name.is_empty() {
            ann.name = Some(grid.name.clone());
        }
        put_elem_id(&mut ann.source_settings, grid.id);
        put_text(&mut ann.source_settings, "kind", "grid");
        match &grid.geometry {
            Some(GridGeometry::Line {
                start_ft,
                end_ft,
                reach_z_ft,
            }) => {
                put_text(&mut ann.native_options, "curve", "line");
                put_opt(
                    &mut ann.native_options,
                    "start_mm",
                    NativeOption::List(vec![
                        NativeOption::Real(ParamDim::Literal(
                            FiniteReal::new(space::feet_to_mm(start_ft[0]))
                                .unwrap_or(FiniteReal::ZERO),
                        )),
                        NativeOption::Real(ParamDim::Literal(
                            FiniteReal::new(space::feet_to_mm(start_ft[1]))
                                .unwrap_or(FiniteReal::ZERO),
                        )),
                    ]),
                );
                put_opt(
                    &mut ann.native_options,
                    "end_mm",
                    NativeOption::List(vec![
                        NativeOption::Real(ParamDim::Literal(
                            FiniteReal::new(space::feet_to_mm(end_ft[0]))
                                .unwrap_or(FiniteReal::ZERO),
                        )),
                        NativeOption::Real(ParamDim::Literal(
                            FiniteReal::new(space::feet_to_mm(end_ft[1]))
                                .unwrap_or(FiniteReal::ZERO),
                        )),
                    ]),
                );
                put_real(
                    &mut ann.native_options,
                    "z_min_mm",
                    space::feet_to_mm(reach_z_ft[0]),
                );
                put_real(
                    &mut ann.native_options,
                    "z_max_mm",
                    space::feet_to_mm(reach_z_ft[1]),
                );
            }
            Some(GridGeometry::Arc {
                center_ft,
                radius_ft,
                anticlockwise,
                reach_z_ft,
                ..
            }) => {
                put_text(&mut ann.native_options, "curve", "arc");
                put_opt(
                    &mut ann.native_options,
                    "center_mm",
                    NativeOption::List(vec![
                        NativeOption::Real(ParamDim::Literal(
                            FiniteReal::new(space::feet_to_mm(center_ft[0]))
                                .unwrap_or(FiniteReal::ZERO),
                        )),
                        NativeOption::Real(ParamDim::Literal(
                            FiniteReal::new(space::feet_to_mm(center_ft[1]))
                                .unwrap_or(FiniteReal::ZERO),
                        )),
                    ]),
                );
                put_real(
                    &mut ann.native_options,
                    "radius_mm",
                    space::feet_to_mm(*radius_ft),
                );
                put_bool(&mut ann.native_options, "anticlockwise", *anticlockwise);
                put_real(
                    &mut ann.native_options,
                    "z_min_mm",
                    space::feet_to_mm(reach_z_ft[0]),
                );
                put_real(
                    &mut ann.native_options,
                    "z_max_mm",
                    space::feet_to_mm(reach_z_ft[1]),
                );
            }
            None => {
                losses.push(RvtLossCode::GridGeometryUnreadable.note(format!(
                    "`Grid` element {} lacks a readable upright plane or cylinder",
                    grid.id
                )));
            }
        }
        ir.model.pmi.push(ann);
    }

    // Emit dimensions as PMI semantic Dimension + Presentation.
    for dim in vdata.dimensions.values() {
        emit_dimension(
            dim,
            &emitted_drawing_ids,
            &emitted_sheet_ids,
            &emitted_occs,
            &emitted_defs,
            ir,
        );
    }

    // Emit tags as PMI Presentation annotations referencing the tagged element IDs.
    for tag in vdata.tags.values() {
        let targets: Vec<InstanceTarget<PmiTarget>> = tag
            .tagged_elem_ids
            .iter()
            .filter_map(|&id| resolve_pmi_target(tag.doc, id, &emitted_occs, &emitted_defs))
            .collect();
        let placement = make_annotation_placement(
            tag.doc,
            tag.owner_view_id,
            tag.head_pos_ft,
            tag.rotation_rad,
            &emitted_drawing_ids,
        );
        let mut pres = Presentation::new(tag.text.clone(), placement, Vec::new());
        pres.form = Some(if tag.text.is_some() {
            PresentationForm::Note
        } else {
            PresentationForm::Symbol
        });
        let mut ann = PmiAnnotation::new(
            ids::pmi_id(tag.doc, tag.id, 0),
            targets,
            PmiDefinition::Presentation(pres),
        );
        put_elem_id(&mut ann.source_settings, tag.id);
        put_text(&mut ann.source_settings, "kind", "tag");
        put_text(&mut ann.source_settings, "class", &tag.class_name);
        put_id_list(&mut ann.native_options, "tagged_ids", &tag.tagged_elem_ids);
        if let Some(sid) = tag.symbol_id {
            put_u64(&mut ann.native_options, "symbol_id", sid);
        }
        if tag.has_leader {
            put_bool(&mut ann.native_options, "has_leader", true);
        }
        ir.model.pmi.push(ann);
    }

    // Emit text notes as PMI Presentation notes (never building geometry).
    for tn in vdata.text_notes.values() {
        let font_from_style = tn
            .attr_id
            .and_then(|aid| vdata.text_note_styles.get(&aid))
            .and_then(|s| s.font_id)
            .and_then(|fid| vdata.fonts.get(&fid));
        let font_family = tn
            .font_name
            .clone()
            .or_else(|| font_from_style.and_then(|f| f.name.clone()));
        let height_mm = tn
            .height_ft
            .map(space::feet_to_mm)
            .or_else(|| tn.rtf_font_size_pt.map(|pt| pt * MM_PER_POINT))
            .or_else(|| font_from_style.and_then(|f| f.size_ft.map(space::feet_to_mm)))
            .and_then(PositiveLength::new);
        let style = TextStyle {
            height: height_mm,
            font_family,
            ..TextStyle::new()
        };
        let rotation_rad = tn
            .base_vec
            .map(|b| libm::atan2(b[1], b[0]))
            .filter(|a| a.is_finite() && a.abs() > MIN_ANGLE_RAD);
        let placement = make_annotation_placement(
            tn.doc,
            tn.owner_view_id,
            tn.origin_ft,
            rotation_rad,
            &emitted_drawing_ids,
        );
        let mut pres = Presentation::new(tn.text.clone(), placement, Vec::new());
        pres.form = Some(PresentationForm::Note);
        if !style.is_empty() {
            pres.text_style = Some(style);
        }
        let mut ann = PmiAnnotation::new(
            ids::pmi_id(tn.doc, tn.id, 0),
            Vec::new(),
            PmiDefinition::Presentation(pres),
        );
        put_elem_id(&mut ann.source_settings, tn.id);
        put_text(&mut ann.source_settings, "kind", "text_note");
        if let Some(w) = tn.width_ft {
            put_real(&mut ann.native_options, "width_mm", space::feet_to_mm(w));
        }
        if let Some(lw) = tn.line_width_ft {
            put_real(
                &mut ann.native_options,
                "line_width_mm",
                space::feet_to_mm(lw),
            );
        }
        put_bool(&mut ann.native_options, "no_wrapping", tn.no_wrapping);
        if let Ok(cnt) = i64::try_from(tn.leaders.len()) {
            if cnt > 0 {
                put_i64(&mut ann.native_options, "leader_count", cnt);
            }
        }
        ir.model.pmi.push(ann);
    }

    // Emit model text (`Text3dElem`) as PMI note with explicit flag (never building geometry).
    for mt in vdata.model_texts.values() {
        let style = mt.attr_id.and_then(|aid| vdata.model_text_styles.get(&aid));
        let font = style
            .and_then(|s| s.font_id)
            .and_then(|fid| vdata.fonts.get(&fid));
        let placement = mt
            .origin_ft
            .and_then(|o| FinitePoint3::new(space::xyz_ft_to_mm(o).into()))
            .map(Placement::Point);
        let mut pres = Presentation::new(mt.text.clone(), placement, Vec::new());
        pres.form = Some(PresentationForm::Note);
        let font_family = mt
            .font_name
            .clone()
            .or_else(|| font.and_then(|f| f.name.clone()));
        let height_mm = mt
            .height_ft
            .or_else(|| font.and_then(|f| f.size_ft))
            .map(space::feet_to_mm)
            .and_then(PositiveLength::new);
        let text_style = TextStyle {
            height: height_mm,
            font_family,
            ..TextStyle::new()
        };
        if !text_style.is_empty() {
            pres.text_style = Some(text_style);
        }
        let mut ann = PmiAnnotation::new(
            ids::pmi_id(mt.doc, mt.id, 0),
            Vec::new(),
            PmiDefinition::Presentation(pres),
        );
        put_elem_id(&mut ann.source_settings, mt.id);
        put_text(&mut ann.source_settings, "kind", "model_text");
        if let Some(d) = mt.extrusion_height_ft {
            put_real(&mut ann.native_options, "depth_mm", space::feet_to_mm(d));
        }
        if let Some(hid) = mt.host_id {
            put_u64(&mut ann.native_options, "host_id", hid);
        }
        if mt.bold {
            put_bool(&mut ann.native_options, "bold", true);
        }
        if mt.italic {
            put_bool(&mut ann.native_options, "italic", true);
        }
        ir.model.pmi.push(ann);
    }

    // Emit external/embedded media assets for imports, images/PDFs, point clouds, decals.
    let mut external_asset_count = 0_usize;
    let mut embedded_image_count = 0_usize;
    for imp in vdata.imports.values() {
        let sym = imp.symbol_id.and_then(|sid| vdata.import_symbols.get(&sid));
        let master = sym
            .and_then(|s| s.master_symbol_id)
            .and_then(|mid| vdata.import_symbols.get(&mid))
            .or(sym);
        let path_str = imp
            .path
            .as_deref()
            .or_else(|| master.and_then(|m| m.path.as_deref()));
        let name = imp
            .file_name
            .clone()
            .or_else(|| master.and_then(|m| m.file_name.clone().or_else(|| m.name.clone())));
        if let Some(path) = path_str.and_then(NonBlankString::new) {
            if let Ok(asset) = Asset::try_new(
                asset_id_for(imp.doc, imp.id),
                name,
                None,
                AssetContent::External { uri: path },
                None,
            ) {
                ir.model.assets.push(asset);
                external_asset_count += 1;
            }
        }
    }
    if !vdata.imports.is_empty() {
        losses.push(RvtLossCode::ImportDrawingGeometryPending.note(format!(
            "{} imported/linked CAD drawing instance(s) recorded without decoded 2D/3D vector geometry",
            vdata.imports.len()
        )));
    }
    for sym in vdata.image_symbols.values() {
        let holder_bytes = sym
            .image_holder_id
            .and_then(|hid| vdata.image_holders.get(&hid))
            .and_then(|h| h.embedded_bytes.as_deref());
        let bytes_opt = sym.embedded_bytes.as_deref().or(holder_bytes);
        if let Some(bytes) = bytes_opt {
            let media = image_media_type_from_bytes(bytes)
                .or_else(|| sym.name.as_deref().and_then(image_media_type))
                .or_else(|| sym.page_number.is_some().then_some("application/pdf"));
            match Asset::embed(
                ctx,
                "embed Revit image asset",
                asset_id_for(DocKey::Main, sym.id),
                sym.name.as_deref(),
                media,
                bytes,
            )? {
                Some(asset) => {
                    ir.model.assets.push(asset);
                    embedded_image_count += 1;
                }
                None => {
                    losses.push(RvtLossCode::MediaAssetUnresolved.note(format!(
                        "`ImageSymbol` {} embedded payload could not be attached",
                        sym.id
                    )));
                }
            }
        } else if let Some(path) = sym.path.as_deref().and_then(NonBlankString::new) {
            if let Ok(asset) = Asset::try_new(
                asset_id_for(DocKey::Main, sym.id),
                sym.name.clone(),
                sym.name
                    .as_deref()
                    .and_then(image_media_type)
                    .map(str::to_owned),
                AssetContent::External { uri: path },
                None,
            ) {
                ir.model.assets.push(asset);
                external_asset_count += 1;
            }
        }
    }
    if !vdata.images.is_empty() && embedded_image_count == 0 {
        losses.push(RvtLossCode::MediaAssetUnresolved.note(format!(
            "{} placed image/PDF instance(s) have no embedded raster payload",
            vdata.images.len()
        )));
    }
    for pct in vdata.point_cloud_types.values() {
        if let Some(path) = pct.path.as_deref().and_then(NonBlankString::new) {
            if let Ok(asset) = Asset::try_new(
                asset_id_for(DocKey::Main, pct.id),
                pct.name.clone(),
                None,
                AssetContent::External { uri: path },
                None,
            ) {
                ir.model.assets.push(asset);
                external_asset_count += 1;
            }
        }
    }
    if !vdata.point_clouds.is_empty() {
        losses.push(RvtLossCode::MediaAssetUnresolved.note(format!(
            "{} `PointCloudInstance` record(s) reference external point-cloud scans",
            vdata.point_clouds.len()
        )));
    }
    for dt in vdata.decal_types.values() {
        if let Some(path) = dt.path.as_deref().and_then(NonBlankString::new) {
            if let Ok(asset) = Asset::try_new(
                asset_id_for(DocKey::Main, dt.id),
                dt.name.clone(),
                dt.name
                    .as_deref()
                    .and_then(image_media_type)
                    .or_else(|| image_media_type(path.as_str()))
                    .map(str::to_owned),
                AssetContent::External { uri: path },
                None,
            ) {
                ir.model.assets.push(asset);
                external_asset_count += 1;
            }
        }
    }
    if !vdata.decals.is_empty() {
        losses.push(RvtLossCode::MediaAssetUnresolved.note(format!(
            "{} `DecalElement` record(s) are not projected as textured decals",
            vdata.decals.len()
        )));
    }

    // Named losses for parsed-but-unprojected view elements.
    if !vdata.filled_regions.is_empty() {
        losses.push(RvtLossCode::AnnotationGeometryPending.note(format!(
            "{} `FilledRegion` record(s) parsed without resolved sketch boundary loops",
            vdata.filled_regions.len()
        )));
    }
    if !vdata.revision_clouds.is_empty() {
        losses.push(RvtLossCode::AnnotationGeometryPending.note(format!(
            "{} `RevisionCloud` record(s) parsed without resolved sketch boundary loops",
            vdata.revision_clouds.len()
        )));
    }
    if !vdata.matchlines.is_empty() {
        losses.push(RvtLossCode::AnnotationGeometryPending.note(format!(
            "{} `Matchline` record(s) parsed without resolved sketch curves",
            vdata.matchlines.len()
        )));
    }
    if !vdata.legend_components.is_empty() {
        losses.push(RvtLossCode::AnnotationGeometryPending.note(format!(
            "{} `LegendComponent` record(s) parsed without projected legend graphics",
            vdata.legend_components.len()
        )));
    }
    if model_line_count > 0 {
        losses.push(RvtLossCode::AnnotationGeometryPending.note(format!(
            "{model_line_count} standalone model `CurveElem` line(s) are not yet placed into a 3D wireframe carrier"
        )));
    }
    if !vdata.settings_only_counts.is_empty() {
        let total: usize = vdata.settings_only_counts.values().sum();
        losses.push(RvtLossCode::SettingsRecordsOmitted.note(format!(
            "{total} program-settings/internal record(s) across {} class(es) omitted under common settings policy",
            vdata.settings_only_counts.len()
        )));
    }
    if unplaced_viewport_count > 0 {
        losses.push(RvtLossCode::AnnotationGeometryPending.note(format!(
            "{unplaced_viewport_count} placed `Viewport` record(s) reference a missing view drawing"
        )));
    }

    // Record summary attributes.
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.view_count"),
        view_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.sheet_count"),
        sheet_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.saved_view_count"),
        saved_view_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.viewport_count"),
        viewport_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.grid_count"),
        vdata.grids.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.schedule_count"),
        vdata.schedules.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.dimension_count"),
        vdata.dimensions.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.text_note_count"),
        vdata.text_notes.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.tag_count"),
        vdata.tags.len().to_string(),
    );
    if external_asset_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.external_media_count"),
            external_asset_count.to_string(),
        );
    }

    Ok(())
}

fn populate_view_settings(
    view: &ViewRecord,
    viewer: Option<&ViewerRecord>,
    vdata: &super::types::ViewsData,
    opts: &mut NativeOptions,
) {
    put_text(opts, "view_kind", view.kind.as_str());
    put_text(opts, "view_class", &view.class_name);
    if let Some(desc) = &view.description {
        put_text(opts, "description", desc);
    }
    if let Some(v) = view.detail_level {
        put_i64(opts, "detail_level", v);
    }
    if let Some(v) = view.discipline {
        put_i64(opts, "discipline", v);
    }
    if let Some(v) = view.display_mode {
        put_i64(opts, "display_mode", v);
    }
    if let Some(v) = view.phase_id {
        put_u64(opts, "phase_id", v);
    }
    if let Some(v) = view.phase_filter_id {
        put_u64(opts, "phase_filter_id", v);
    }
    if let Some(v) = view.template_id {
        put_u64(opts, "template_id", v);
    }
    if let Some(v) = view.is_template {
        put_bool(opts, "is_template", v);
    }
    if let Some(v) = view.assoc_level_id.or(view.gen_elem_id) {
        put_u64(opts, "level_id", v);
    }
    if let Some(v) = view.parts_visibility {
        put_i64(opts, "parts_visibility", v);
    }
    if let Some(v) = view.use_true_north {
        put_bool(opts, "use_true_north", v);
    }
    if let Some(r) = &view.view_range {
        put_real(opts, "range_top_mm", space::feet_to_mm(r.top));
        put_real(opts, "range_cut_mm", space::feet_to_mm(r.cut_plane));
        put_real(opts, "range_bottom_mm", space::feet_to_mm(r.bottom));
        put_real(opts, "range_depth_mm", space::feet_to_mm(r.view_depth));
    }
    put_id_list(opts, "hidden_element_ids", &view.hidden_element_ids);
    if !view.excluded_category_ids.is_empty() {
        let items: Vec<NativeOption> = view
            .excluded_category_ids
            .iter()
            .map(|&c| NativeOption::Integer(ParamDim::Literal(c)))
            .collect();
        put_opt(opts, "excluded_category_ids", NativeOption::List(items));
    }
    if let Some(vw) = viewer {
        if let Some(pm) = vw.proj_method {
            put_i64(opts, "projection_method", pm);
        }
        if let Some(pd) = vw.proj_dist_ft {
            put_real(opts, "projection_distance_mm", space::feet_to_mm(pd));
        }
        put_bool(opts, "crop_active", vw.crop_on);
        if let Some(reflected) = vw.reflected {
            put_bool(opts, "reflected", reflected);
        }
        if let Some(bs) = &vw.bounded_space {
            if vw.crop_on {
                let vals = [
                    bs.bounds_ft[0][0],
                    bs.bounds_ft[0][1],
                    bs.bounds_ft[1][0],
                    bs.bounds_ft[1][1],
                    bs.bounds_ft[2][0],
                    bs.bounds_ft[2][1],
                ]
                .into_iter()
                .filter_map(|v| FiniteReal::new(space::feet_to_mm(v)))
                .map(|r| NativeOption::Real(ParamDim::Literal(r)))
                .collect::<Vec<_>>();
                if vals.len() == 6 {
                    put_opt(opts, "crop_box_mm", NativeOption::List(vals));
                }
            }
        }
        if vw.annotation_crop_active {
            if let Some(ac) = &vw.annotation_crop {
                let vals = [ac.left, ac.right, ac.top, ac.bottom]
                    .into_iter()
                    .filter_map(|v| FiniteReal::new(space::feet_to_mm(v)))
                    .map(|r| NativeOption::Real(ParamDim::Literal(r)))
                    .collect::<Vec<_>>();
                if vals.len() == 4 {
                    put_opt(opts, "annotation_crop_mm", NativeOption::List(vals));
                }
            }
        }
        if let Some(cb_id) = vw.model_clip_box_id {
            if let Some(cb) = vdata.model_clip_boxes.get(&cb_id) {
                put_bool(opts, "section_box_active", cb.is_on.unwrap_or(false));
            }
        }
    }
}

fn populate_schedule_options(
    sched: &ScheduleRecord,
    opts: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) {
    if let Some(cat) = sched.category_id {
        put_i64(opts, "schedule_category_id", cat);
    }
    if let Some(it) = sched.itemized {
        put_bool(opts, "schedule_itemized", it);
    }
    if sched.is_key_schedule() {
        put_bool(opts, "schedule_is_key", true);
    }
    if sched.is_material_takeoff() {
        put_bool(opts, "schedule_is_material_takeoff", true);
    }
    if sched.includes_linked_files() {
        put_bool(opts, "schedule_includes_linked_files", true);
    }
    if sched.filter_by_sheet() {
        put_bool(opts, "schedule_filter_by_sheet", true);
    }
    if !sched.fields.is_empty() {
        let cols: Vec<NativeOption> = sched
            .fields
            .iter()
            .map(|f| {
                let mut parts = vec![format!("f{}:{}", f.id, f.heading)];
                if f.hidden {
                    parts.push("hidden".to_owned());
                }
                if let Some(pid) = f.param_id {
                    parts.push(format!("param={pid}"));
                }
                NativeOption::text(parts.join(":"))
            })
            .collect();
        put_opt(opts, "schedule_columns", NativeOption::List(cols));
    }
    if !sched.filters.is_empty() {
        let flts: Vec<NativeOption> = sched
            .filters
            .iter()
            .map(|f| {
                NativeOption::text(format!(
                    "f{}:op{}:{}",
                    f.field_id, f.filter_type, f.value_summary
                ))
            })
            .collect();
        put_opt(opts, "schedule_filters", NativeOption::List(flts));
    }
    if !sched.sorts.is_empty() {
        let srts: Vec<NativeOption> = sched
            .sorts
            .iter()
            .map(|s| {
                NativeOption::text(format!(
                    "f{}:{}",
                    s.field_id,
                    if s.descending { "desc" } else { "asc" }
                ))
            })
            .collect();
        put_opt(opts, "schedule_sorts", NativeOption::List(srts));
    }
    if !sched.rows.is_empty() {
        let mut emitted_rows = Vec::with_capacity(sched.rows.len().min(MAX_SCHEDULE_EMITTED_ROWS));
        let mut editable_cells = 0_usize;
        for row in sched.rows.iter().take(MAX_SCHEDULE_EMITTED_ROWS) {
            let cells: Vec<NativeOption> = row
                .iter()
                .map(|c| match c {
                    ScheduleCell::Text(t) | ScheduleCell::Computed(t) => {
                        NativeOption::text(t.clone())
                    }
                    ScheduleCell::Editable => {
                        editable_cells += 1;
                        NativeOption::text("<editable>")
                    }
                    ScheduleCell::Blank => NativeOption::text(""),
                    ScheduleCell::Other(code) => NativeOption::text(format!("<cell:{code}>")),
                })
                .collect();
            emitted_rows.push(NativeOption::List(cells));
        }
        put_opt(opts, "schedule_rows", NativeOption::List(emitted_rows));
        if sched.rows_truncated || sched.rows.len() > MAX_SCHEDULE_EMITTED_ROWS {
            losses.push(RvtLossCode::ScheduleContentPartial.note(format!(
                "schedule `{}` truncated from {} row(s) to {MAX_SCHEDULE_EMITTED_ROWS}",
                sched.name,
                sched.rows.len()
            )));
        }
        if editable_cells > 0 {
            losses.push(RvtLossCode::ScheduleContentPartial.note(format!(
                "schedule `{}` contains {editable_cells} editable cell(s) whose live values are not stored in the table cache",
                sched.name
            )));
        }
    }
}

fn build_saved_view(
    view: &ViewRecord,
    viewer: Option<&ViewerRecord>,
    vdata: &super::types::ViewsData,
) -> Option<SavedView> {
    let vw = viewer?;
    let camera = build_camera(view, vw);
    let section = vw
        .model_clip_box_id
        .and_then(|id| vdata.model_clip_boxes.get(&id))
        .and_then(build_section_box);
    if camera.is_none() && section.is_none() {
        return None;
    }
    let mut sv = SavedView::new(ids::saved_view_id(view.doc, view.id), false);
    if !view.name.is_empty() {
        sv.name = Some(view.name.clone());
    }
    sv.camera = camera;
    sv.section = section;
    Some(sv)
}

fn build_camera(view: &ViewRecord, vw: &ViewerRecord) -> Option<ViewCamera> {
    let bs = vw.bounded_space.as_ref()?;
    let right = bs.basis[0];
    let up_raw = bs.basis[1];
    let look_raw = bs.basis[2];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let len = |v: [f64; 3]| libm::sqrt(dot(v, v));
    for axis in [right, up_raw, look_raw] {
        if !(0.99..=1.01).contains(&len(axis)) {
            return None;
        }
    }
    if dot(right, up_raw).abs() > ORTHO_DOT_TOL
        || dot(right, look_raw).abs() > ORTHO_DOT_TOL
        || dot(up_raw, look_raw).abs() > ORTHO_DOT_TOL
    {
        return None;
    }
    if let Some(plane) = &view.plane {
        if dot(right, plane.horz_dir) < 1.0 - ORTHO_DOT_TOL
            || dot(up_raw, plane.vert_dir) < 1.0 - ORTHO_DOT_TOL
            || dot(
                look_raw,
                [-plane.view_dir[0], -plane.view_dir[1], -plane.view_dir[2]],
            ) < 1.0 - ORTHO_DOT_TOL
        {
            return None;
        }
    }
    let eye_mm = space::xyz_ft_to_mm(bs.origin_ft);
    let look_len = len(look_raw);
    let look = [
        look_raw[0] / look_len,
        look_raw[1] / look_len,
        look_raw[2] / look_len,
    ];
    let target_mm = vw
        .target_pos_ft
        .and_then(|t| {
            let delta = [
                t[0] - bs.origin_ft[0],
                t[1] - bs.origin_ft[1],
                t[2] - bs.origin_ft[2],
            ];
            let d = len(delta);
            (d > MIN_DIR_LEN_FT
                && dot([delta[0] / d, delta[1] / d, delta[2] / d], look) >= 1.0 - ORTHO_DOT_TOL)
                .then(|| space::xyz_ft_to_mm(t))
        })
        .unwrap_or_else(|| {
            let dist_mm = vw
                .proj_dist_ft
                .filter(|&d| d.is_finite() && d > GRID_Z_REACH_TOL_FT)
                .map_or(1000.0, space::feet_to_mm);
            [
                eye_mm[0] + look[0] * dist_mm,
                eye_mm[1] + look[1] * dist_mm,
                eye_mm[2] + look[2] * dist_mm,
            ]
        });
    let eye = FinitePoint3::new(eye_mm.into())?;
    let target = FinitePoint3::new(target_mm.into())?;
    // Orthogonalize `up` against the actual `eye -> target` sight line so
    // `ViewCamera` exactness holds even when `target_pos_ft` is slightly off `look`.
    let sight_raw = [
        target_mm[0] - eye_mm[0],
        target_mm[1] - eye_mm[1],
        target_mm[2] - eye_mm[2],
    ];
    let sight_len = len(sight_raw);
    if !sight_len.is_finite() || sight_len <= MIN_DIR_LEN_FT {
        return None;
    }
    let sight = [
        sight_raw[0] / sight_len,
        sight_raw[1] / sight_len,
        sight_raw[2] / sight_len,
    ];
    let ul = dot(up_raw, sight);
    let up_ortho = [
        up_raw[0] - ul * sight[0],
        up_raw[1] - ul * sight[1],
        up_raw[2] - ul * sight[2],
    ];
    let up = UnitVector3::normalized(up_ortho.into())?;
    let height_ft = (bs.bounds_ft[1][1] - bs.bounds_ft[1][0]).abs();
    let projection = if vw.proj_method == Some(2) {
        let proj_dist_ft = vw
            .proj_dist_ft
            .filter(|&d| d.is_finite() && d > MIN_PROJ_DIST_FT)?;
        if !(height_ft.is_finite() && height_ft > MIN_VEC_LEN_FT) {
            return None;
        }
        let vfov = 2.0 * libm::atan((height_ft * 0.5) / proj_dist_ft);
        ViewProjection::Perspective {
            field_of_view: InteriorAngle::new(vfov)?,
        }
    } else {
        let height = PositiveLength::new(if height_ft > MIN_VIEW_EXTENT_FT {
            space::feet_to_mm(height_ft)
        } else {
            10_000.0
        })?;
        ViewProjection::Orthographic { height }
    };
    Some(ViewCamera {
        eye,
        target,
        up,
        projection,
    })
}

fn build_section_box(cb: &BoundedSpace) -> Option<ViewSection> {
    if cb.is_on != Some(true) {
        return None;
    }
    let mut planes = Vec::with_capacity(6);
    for axis in 0..3 {
        let dir = cb.basis[axis];
        let dlen = libm::sqrt(dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]);
        if !dlen.is_finite() || dlen <= MIN_VEC_LEN_FT {
            return None;
        }
        let u = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
        for (side, sign) in [(0usize, -1.0_f64), (1usize, 1.0_f64)] {
            if !cb.active[axis][side] {
                continue;
            }
            let offset = cb.bounds_ft[axis][side];
            let pt_ft = [
                cb.origin_ft[0] + u[0] * offset,
                cb.origin_ft[1] + u[1] * offset,
                cb.origin_ft[2] + u[2] * offset,
            ];
            let origin = FinitePoint3::new(space::xyz_ft_to_mm(pt_ft).into())?;
            // Normal points outward (to the hidden side).
            let normal = UnitVector3::normalized([u[0] * sign, u[1] * sign, u[2] * sign].into())?;
            planes.push(SectionPlane::new(origin, normal, true));
        }
    }
    if planes.is_empty() {
        return None;
    }
    let mut section = ViewSection::new(false);
    section.planes = planes;
    Some(section)
}

fn view_level_z_ft(view: &ViewRecord, model: &RvtModel) -> Option<f64> {
    view.assoc_level_id
        .or(view.gen_elem_id)
        .and_then(|lid| model.levels.get(&lid))
        .and_then(|lvl| lvl.elevation_ft)
        .or_else(|| view.plane.as_ref().map(|p| p.origin_ft[2]))
}

fn project_to_view_2d_mm(pt_ft: [f64; 3], view: &ViewRecord) -> Option<[f64; 2]> {
    let plane = view.plane.as_ref()?;
    let d = [
        pt_ft[0] - plane.origin_ft[0],
        pt_ft[1] - plane.origin_ft[1],
        pt_ft[2] - plane.origin_ft[2],
    ];
    let x = d[0] * plane.horz_dir[0] + d[1] * plane.horz_dir[1] + d[2] * plane.horz_dir[2];
    let y = d[0] * plane.vert_dir[0] + d[1] * plane.vert_dir[1] + d[2] * plane.vert_dir[2];
    let x_mm = space::feet_to_mm(x);
    let y_mm = space::feet_to_mm(y);
    (x_mm.is_finite() && y_mm.is_finite()).then_some([x_mm, y_mm])
}

fn project_curve_to_view(
    curve: Option<&RawCurve3d>,
    view: &ViewRecord,
) -> Option<DrawingCurveGeometry> {
    match curve? {
        RawCurve3d::Line { start_ft, end_ft } => {
            let s = project_to_view_2d_mm(*start_ft, view)?;
            let e = project_to_view_2d_mm(*end_ft, view)?;
            let dx = e[0] - s[0];
            let dy = e[1] - s[1];
            if dx * dx + dy * dy <= MIN_VEC_NORM_SQ {
                return None;
            }
            Some(DrawingCurveGeometry::Line {
                start: FiniteVector::new(s)?,
                end: FiniteVector::new(e)?,
            })
        }
        RawCurve3d::Arc {
            center_ft,
            x_vec,
            y_vec,
            radius_ft,
            param_range,
        } => {
            let pt_at = |t: f64| {
                let s = libm::sin(t);
                let c = libm::cos(t);
                [
                    center_ft[0] + radius_ft * (c * x_vec[0] + s * y_vec[0]),
                    center_ft[1] + radius_ft * (c * x_vec[1] + s * y_vec[1]),
                    center_ft[2] + radius_ft * (c * x_vec[2] + s * y_vec[2]),
                ]
            };
            let sweep = (param_range[1] - param_range[0]).abs();
            let center = FiniteVector::new(project_to_view_2d_mm(*center_ft, view)?)?;
            let radius = PositiveLength::new(space::feet_to_mm(*radius_ft))?;
            if sweep >= std::f64::consts::TAU - FULL_CIRCLE_SWEEP_TOL {
                return Some(DrawingCurveGeometry::Circle { center, radius });
            }
            let start = FiniteVector::new(project_to_view_2d_mm(pt_at(param_range[0]), view)?)?;
            let middle = FiniteVector::new(project_to_view_2d_mm(
                pt_at(0.5 * (param_range[0] + param_range[1])),
                view,
            )?)?;
            let end = FiniteVector::new(project_to_view_2d_mm(pt_at(param_range[1]), view)?)?;
            let geom = DrawingCurveGeometry::Arc {
                center,
                radius,
                start,
                middle,
                end,
            };
            geom.is_valid().then_some(geom)
        }
        RawCurve3d::Polyline { points_ft } => {
            let pts: Vec<FiniteVector<2>> = points_ft
                .iter()
                .filter_map(|p| project_to_view_2d_mm(*p, view).and_then(FiniteVector::new))
                .collect();
            match pts.len().cmp(&2) {
                std::cmp::Ordering::Equal => Some(DrawingCurveGeometry::Line {
                    start: pts[0],
                    end: pts[1],
                }),
                std::cmp::Ordering::Greater => Some(DrawingCurveGeometry::Polyline { points: pts }),
                std::cmp::Ordering::Less => None,
            }
        }
        RawCurve3d::Ellipse => None,
    }
}

fn project_grid_to_view(
    geom: Option<&GridGeometry>,
    view: &ViewRecord,
    plan_z_ft: Option<f64>,
) -> Option<DrawingCurveGeometry> {
    let z = plan_z_ft.unwrap_or(0.0);
    match geom? {
        GridGeometry::Line {
            start_ft,
            end_ft,
            reach_z_ft,
        } => {
            if let Some(pz) = plan_z_ft {
                if pz < reach_z_ft[0] - GRID_Z_REACH_TOL_FT
                    || pz > reach_z_ft[1] + GRID_Z_REACH_TOL_FT
                {
                    return None;
                }
            }
            let s = FiniteVector::new(project_to_view_2d_mm([start_ft[0], start_ft[1], z], view)?)?;
            let e = FiniteVector::new(project_to_view_2d_mm([end_ft[0], end_ft[1], z], view)?)?;
            Some(DrawingCurveGeometry::Line { start: s, end: e })
        }
        GridGeometry::Arc {
            center_ft,
            radius_ft,
            start_ft,
            middle_ft,
            end_ft,
            reach_z_ft,
            ..
        } => {
            if let Some(pz) = plan_z_ft {
                if pz < reach_z_ft[0] - GRID_Z_REACH_TOL_FT
                    || pz > reach_z_ft[1] + GRID_Z_REACH_TOL_FT
                {
                    return None;
                }
            }
            let center = FiniteVector::new(project_to_view_2d_mm(
                [center_ft[0], center_ft[1], z],
                view,
            )?)?;
            let radius = PositiveLength::new(space::feet_to_mm(*radius_ft))?;
            let start =
                FiniteVector::new(project_to_view_2d_mm([start_ft[0], start_ft[1], z], view)?)?;
            let middle = FiniteVector::new(project_to_view_2d_mm(
                [middle_ft[0], middle_ft[1], z],
                view,
            )?)?;
            let end = FiniteVector::new(project_to_view_2d_mm([end_ft[0], end_ft[1], z], view)?)?;
            let geom = DrawingCurveGeometry::Arc {
                center,
                radius,
                start,
                middle,
                end,
            };
            geom.is_valid().then_some(geom)
        }
    }
}

fn make_annotation_placement(
    doc: DocKey,
    owner_view_id: Option<u64>,
    origin_ft: Option<[f64; 3]>,
    rotation_rad: Option<f64>,
    emitted_drawing_ids: &BTreeSet<u64>,
) -> Option<Placement> {
    let rotation = rotation_rad
        .filter(|a| a.is_finite() && a.abs() > MIN_ANGLE_RAD)
        .and_then(Angle::new);
    if let Some(vid) = owner_view_id.filter(|id| emitted_drawing_ids.contains(id)) {
        let at = origin_ft
            .and_then(|o| FiniteVector::new([space::feet_to_mm(o[0]), space::feet_to_mm(o[1])]));
        return Some(Placement::Drawing {
            on: ids::drawing_id(doc, vid),
            at,
            rotation,
        });
    }
    origin_ft
        .and_then(|o| FinitePoint3::new(space::xyz_ft_to_mm(o).into()))
        .map(Placement::Point)
}

fn emit_dimension(
    dim: &super::types::DimensionRecord,
    emitted_drawing_ids: &BTreeSet<u64>,
    emitted_sheet_ids: &BTreeSet<u64>,
    emitted_occs: &BTreeSet<String>,
    emitted_defs: &BTreeSet<String>,
    ir: &mut CadIr,
) {
    let targets: Vec<InstanceTarget<PmiTarget>> = dim
        .ref_elem_ids
        .iter()
        .filter_map(|&eid| resolve_pmi_target(dim.doc, eid, emitted_occs, emitted_defs))
        .collect();
    let (pmi_kind, quantity) = match dim.kind {
        DimKind::Linear => (PmiDimensionKind::Linear, PmiQuantity::Length),
        DimKind::Angular => (PmiDimensionKind::Angular, PmiQuantity::Angle),
        DimKind::Radial => (PmiDimensionKind::Radius, PmiQuantity::Length),
        DimKind::ArcLength => (
            PmiDimensionKind::CurveLength { path: Vec::new() },
            PmiQuantity::Length,
        ),
        DimKind::SpotElevation => (PmiDimensionKind::Ordinate, PmiQuantity::Length),
        DimKind::SpotCoordinate => (PmiDimensionKind::Ordinate, PmiQuantity::Length),
        DimKind::SpotSlope => (
            match CodecId::new("rvt") {
                Some(codec) => {
                    PmiDimensionKind::Native(cadmpeg_ir::design::names::NativeName::text(
                        codec,
                        cadmpeg_core::nonblank_const!("spot_slope"),
                    ))
                }
                None => PmiDimensionKind::Ordinate,
            },
            PmiQuantity::Ratio,
        ),
    };
    let measured = dim
        .owner_view_id
        .filter(|id| emitted_drawing_ids.contains(id))
        .map(|id| {
            let did = ids::drawing_id(dim.doc, id);
            if emitted_sheet_ids.contains(&id) {
                MeasuredIn::Sheet(did)
            } else {
                MeasuredIn::View(did)
            }
        });

    let first_seg = dim.segments.first();
    let mut sem = PmiDimension::new(pmi_kind);
    sem.measured = measured;
    let nominal_val = first_seg.and_then(|s| s.value).or(dim.display_elevation);
    if let Some(raw) = nominal_val {
        let converted = match quantity {
            PmiQuantity::Length => space::feet_to_mm(raw),
            PmiQuantity::Angle | PmiQuantity::Ratio | PmiQuantity::Area => raw,
        };
        sem.nominal = PmiValue::new(converted, quantity).map(ParamDim::Literal);
    }
    let sem_id: PmiId = ids::pmi_id(dim.doc, dim.id, 0);
    let mut sem_ann = PmiAnnotation::new(sem_id.clone(), targets, PmiDefinition::Dimension(sem));
    put_elem_id(&mut sem_ann.source_settings, dim.id);
    put_text(&mut sem_ann.source_settings, "kind", dim.kind.as_str());
    put_text(&mut sem_ann.source_settings, "class", &dim.class_name);
    if let Some(sid) = dim.style_id {
        put_u64(&mut sem_ann.native_options, "style_id", sid);
    }
    if let Ok(cnt) = i64::try_from(dim.segments.len()) {
        if cnt > 1 {
            put_i64(&mut sem_ann.native_options, "segment_count", cnt);
        }
    }
    ir.model.pmi.push(sem_ann);

    // Emit presentation when override text, prefix/suffix, or placement is present.
    let override_text = first_seg.and_then(|s| {
        if let Some(ovr) = &s.value_override {
            return Some(ovr.clone());
        }
        let parts: Vec<&str> = [
            s.above.as_deref(),
            s.prefix.as_deref(),
            s.suffix.as_deref(),
            s.below.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    });
    let placement = make_annotation_placement(
        dim.doc,
        dim.owner_view_id,
        dim.origin_ft,
        None,
        emitted_drawing_ids,
    );
    if override_text.is_some() || placement.is_some() {
        let mut pres = Presentation::new(override_text, placement, vec![sem_id]);
        pres.form = Some(PresentationForm::Note);
        let mut pres_ann = PmiAnnotation::new(
            ids::pmi_id(dim.doc, dim.id, 1),
            Vec::new(),
            PmiDefinition::Presentation(pres),
        );
        put_elem_id(&mut pres_ann.source_settings, dim.id);
        ir.model.pmi.push(pres_ann);
    }
}
