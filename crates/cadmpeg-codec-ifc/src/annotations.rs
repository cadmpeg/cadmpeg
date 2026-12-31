// SPDX-License-Identifier: Apache-2.0
//! Wave 5 lowering for:
//! - `IFCGEOMETRICCURVESET` / `IFCGEOMETRICSET` wireframes (`BodyKind::Wire`) and
//!   point clouds (`PointCloud`),
//! - `IFCGRID` / `IFCGRIDAXIS` labeled wire axes and `"IFCGRID"` layer,
//! - `IFCANNOTATION` (`IFCTEXTLITERAL` / `IFCTEXTLITERALWITHEXTENT`) -> `PmiAnnotation`,
//! - `IFCPRESENTATIONLAYERASSIGNMENT` / `IFCPRESENTATIONLAYERWITHSTYLE` -> `PresentationLayer`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, LayerId, PmiId, PointCloudId, PointId, ProductDefinitionId, RegionId,
    ShellId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::part21::strings::DirectText;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiTarget};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3, ParameterInterval, PositiveLength};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

use crate::curves::decode_curve_3d;
use crate::geom_math::{
    axis2_placement_2d, axis2_placement_3d, cartesian_point_3d, cross, direction_3d, dot,
    normalize, one_based_usize, read_point_list_2d, read_point_list_3d, scale, sub,
    to_finite_point, Vec3,
};
use crate::nurbs_eval::{decode_ifc_nurbs_curve, eval_nurbs_curve_3d, nurbs_curve_domain};
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

// resource-cap: MAX_WIRE_CURVE_DEPTH = 1
const MAX_WIRE_CURVE_DEPTH: usize = 16;

const MIN_SEG_LEN_SQ: f64 = 1e-18;
const MIN_LINE_MAGNITUDE: f64 = 1e-9;
const ARC_COLLINEAR_TOL: f64 = 1e-12;
const TRIM_FULL_TOL: f64 = 1e-9;

/// Returns `true` for entity types whose geometry is handled directly by this module.
pub(crate) fn is_wire_or_text_item(type_name: &str) -> bool {
    matches!(
        type_name,
        "IFCGEOMETRICCURVESET"
            | "IFCGEOMETRICSET"
            | "IFCTEXTLITERAL"
            | "IFCTEXTLITERALWITHEXTENT"
            | "IFCPOLYLINE"
            | "IFCLINE"
            | "IFCCIRCLE"
            | "IFCELLIPSE"
            | "IFCTRIMMEDCURVE"
            | "IFCCOMPOSITECURVE"
            | "IFCINDEXEDPOLYCURVE"
            | "IFCBSPLINECURVEWITHKNOTS"
            | "IFCRATIONALBSPLINECURVEWITHKNOTS"
            | "IFCCARTESIANPOINT"
    )
}

/// Tracks mapping from Part 21 entity `#id` (representation or item) to emitted
/// CADIR `PresentationItem` targets for `IFCPRESENTATIONLAYERASSIGNMENT`.
#[derive(Debug, Default)]
pub(crate) struct LayerTargetMap {
    pub(crate) by_entity: BTreeMap<u64, Vec<PresentationItem>>,
    pub(crate) grid_items: Vec<PresentationItem>,
}

impl LayerTargetMap {
    pub(crate) fn record(&mut self, item_id: u64, rep_id: u64, target: PresentationItem) {
        self.by_entity
            .entry(item_id)
            .or_default()
            .push(target.clone());
        self.by_entity.entry(rep_id).or_default().push(target);
    }
}

/// Emitted auxiliary annotation/wireframe products for a single `IFCREPRESENTATIONITEM`.
pub(crate) enum WireOutcome {
    WireBody(BodyId),
    PointCloud(PointCloudId),
    TextNote(PmiId),
    Unsupported,
    Invalid(&'static str),
}

/// Context for emitting wire bodies, point clouds, and text annotations.
pub(crate) struct WireEmitCtx<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) graph: &'a EntityGraph,
    pub(crate) owner_def_id: &'a ProductDefinitionId,
    pub(crate) owner_name: Option<&'a str>,
    pub(crate) length_to_mm: f64,
    pub(crate) angle_to_rad: f64,
    pub(crate) direct: DirectText,
    pub(crate) losses: &'a mut Vec<LossNote>,
}

struct WireBuilder {
    tag: String,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    curves: Vec<Curve>,
    edges: Vec<Edge>,
    free_vertices: Vec<VertexId>,
    seq: usize,
}

impl WireBuilder {
    fn new(tag: String) -> Self {
        Self {
            tag,
            points: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            edges: Vec::new(),
            free_vertices: Vec::new(),
            seq: 0,
        }
    }

    fn next_id(&mut self) -> Result<usize, &'static str> {
        let cur = self.seq;
        self.seq = cur.checked_add(1).ok_or("wire id overflow")?;
        Ok(cur)
    }

    fn add_vertex(&mut self, p: Vec3) -> Result<VertexId, &'static str> {
        let s = self.next_id()?;
        let fp = to_finite_point(p).ok_or("non-finite wire vertex")?;
        let pid = PointId::mint(format!("ifc:model:point#{}-{s}", self.tag))
            .map_err(|_| "invalid wire point id")?;
        let vid = VertexId::mint(format!("ifc:model:vertex#{}-{s}", self.tag))
            .map_err(|_| "invalid wire vertex id")?;
        self.points.push(Point::new(pid.clone(), fp, None));
        self.vertices.push(Vertex::new(vid.clone(), pid));
        Ok(vid)
    }

    fn add_bounded_edge(
        &mut self,
        solved: SolvedCurveGeometry,
        interval: [f64; 2],
        start: Vec3,
        end: Vec3,
    ) -> Result<(), &'static str> {
        let v0 = self.add_vertex(start)?;
        let v1 = if dist_sq(start, end) <= MIN_SEG_LEN_SQ {
            v0.clone()
        } else {
            self.add_vertex(end)?
        };
        let s = self.next_id()?;
        let cid = CurveId::mint(format!("ifc:model:curve#{}-{s}", self.tag))
            .map_err(|_| "invalid wire curve id")?;
        let eid = EdgeId::mint(format!("ifc:model:edge#{}-{s}", self.tag))
            .map_err(|_| "invalid wire edge id")?;
        let iv = ParameterInterval::new(interval).map_err(|_| "invalid wire interval")?;
        self.curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(solved)));
        self.edges.push(Edge {
            ends: Some(EdgeEnds::new(v0, v1)),
            ..Edge::new(eid, EdgeCarrier::Bounded(cid, iv))
        });
        Ok(())
    }

    fn add_line_segment(&mut self, p0: Vec3, p1: Vec3) -> Result<(), &'static str> {
        let diff = sub(p1, p0);
        let len_sq = dot(diff, diff);
        if !len_sq.is_finite() || len_sq <= MIN_SEG_LEN_SQ {
            return Ok(());
        }
        let len = len_sq.sqrt();
        let udir = normalize(diff).ok_or("degenerate line segment")?;
        let line = LineCurve::try_new(
            Point3::new(p0[0], p0[1], p0[2]),
            Vector3::new(udir[0], udir[1], udir[2]),
        )
        .map_err(|_| "invalid line curve")?;
        self.add_bounded_edge(SolvedCurveGeometry::Line(line), [0.0, len], p0, p1)
    }

    fn add_polyline(&mut self, pts: &[Vec3]) -> Result<(), &'static str> {
        if pts.len() < 2 {
            return Ok(());
        }
        let mut clean = Vec::with_capacity(pts.len());
        for &p in pts {
            if clean
                .last()
                .is_none_or(|prev: &Vec3| dist_sq(*prev, p) > MIN_SEG_LEN_SQ)
            {
                clean.push(p);
            }
        }
        if clean.len() < 2 {
            return Ok(());
        }
        // Emit connected line edges sharing corner vertices.
        let mut prev_v = self.add_vertex(clean[0])?;
        let mut prev_p = clean[0];
        let is_closed = clean.len() >= 3
            && clean
                .first()
                .zip(clean.last())
                .is_some_and(|(&a, &b)| dist_sq(a, b) <= MIN_SEG_LEN_SQ);
        let first_v = prev_v.clone();
        let seg_count = clean.len().checked_sub(1).ok_or("empty polyline")?;
        for (i, &cur_p) in clean.iter().enumerate().skip(1) {
            let diff = sub(cur_p, prev_p);
            let len_sq = dot(diff, diff);
            if !len_sq.is_finite() || len_sq <= MIN_SEG_LEN_SQ {
                continue;
            }
            let len = len_sq.sqrt();
            let udir = normalize(diff).ok_or("degenerate polyline segment")?;
            let cur_v = if is_closed && i == seg_count {
                first_v.clone()
            } else {
                self.add_vertex(cur_p)?
            };
            let s = self.next_id()?;
            let cid = CurveId::mint(format!("ifc:model:curve#{}-{s}", self.tag))
                .map_err(|_| "invalid wire curve id")?;
            let eid = EdgeId::mint(format!("ifc:model:edge#{}-{s}", self.tag))
                .map_err(|_| "invalid wire edge id")?;
            let line = LineCurve::try_new(
                Point3::new(prev_p[0], prev_p[1], prev_p[2]),
                Vector3::new(udir[0], udir[1], udir[2]),
            )
            .map_err(|_| "invalid polyline line")?;
            let iv = ParameterInterval::new([0.0, len]).map_err(|_| "invalid interval")?;
            self.curves.push(Curve::new(
                cid.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            ));
            self.edges.push(Edge {
                ends: Some(EdgeEnds::new(prev_v, cur_v.clone())),
                ..Edge::new(eid, EdgeCarrier::Bounded(cid, iv))
            });
            prev_v = cur_v;
            prev_p = cur_p;
        }
        Ok(())
    }

    fn finish(
        mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        name: Option<&str>,
    ) -> Result<Option<BodyId>, CodecError> {
        if self.edges.is_empty() && self.free_vertices.is_empty() {
            return Ok(None);
        }
        let body_id = BodyId::mint(format!("ifc:model:body#{}", self.tag))
            .map_err(|e| CodecError::malformed(format_args!("wire body id: {e}")))?;
        let region_id = RegionId::mint(format!("ifc:model:region#{}", self.tag))
            .map_err(|e| CodecError::malformed(format_args!("wire region id: {e}")))?;
        let shell_id = ShellId::mint(format!("ifc:model:shell#{}", self.tag))
            .map_err(|e| CodecError::malformed(format_args!("wire shell id: {e}")))?;
        let edge_ids: Vec<EdgeId> = self.edges.iter().map(|e| e.id.clone()).collect();
        let total = self
            .points
            .len()
            .checked_add(self.vertices.len())
            .and_then(|v| v.checked_add(self.curves.len()))
            .and_then(|v| v.checked_add(self.edges.len()))
            .and_then(|v| v.checked_add(3))
            .ok_or_else(|| CodecError::malformed("wire entity count overflow"))?;
        ctx.charge_entities(u64_from_index(total), "IFC wireframe topology")?;
        ir.geometry.points.append(&mut self.points);
        ir.geometry.vertices.append(&mut self.vertices);
        ir.geometry.curves.append(&mut self.curves);
        ir.geometry.edges.append(&mut self.edges);
        if let Some(body) = ir.geometry.push_wire_body(
            WireBodyIds {
                body: body_id.clone(),
                region: region_id,
                shell: shell_id,
            },
            edge_ids,
            self.free_vertices,
        ) {
            body.name = name.map(str::to_owned);
        }
        Ok(Some(body_id))
    }
}

/// Decodes one wireframe, point-set, or text-annotation representation item.
pub(crate) fn decode_wire_or_text_item(
    item: &EntityRecord,
    owner_tag: &str,
    wctx: &mut WireEmitCtx<'_, '_>,
) -> Result<Vec<WireOutcome>, CodecError> {
    match item.type_name.as_str() {
        "IFCTEXTLITERAL" | "IFCTEXTLITERALWITHEXTENT" => {
            let Some(literal) = item.string_arg(0, wctx.direct, wctx.losses) else {
                return Ok(vec![WireOutcome::Invalid("text literal missing or empty")]);
            };
            let pmi_id = PmiId::mint(format!("ifc:model:pmi#{owner_tag}-{}", item.id))
                .map_err(|e| CodecError::malformed(format_args!("pmi id: {e}")))?;
            let mut note = PmiAnnotation::new(
                pmi_id.clone(),
                vec![PmiTarget::Product {
                    product: wctx.owner_def_id.clone(),
                }
                .into()],
                PmiDefinition::Note { text: literal },
            );
            note.name = wctx.owner_name.map(str::to_owned);
            wctx.ctx.charge_entities(1, "IFC text annotation")?;
            wctx.ir.model.pmi.push(note);
            Ok(vec![WireOutcome::TextNote(pmi_id)])
        }
        "IFCGEOMETRICCURVESET" | "IFCGEOMETRICSET" => {
            let Some(elems) = item.list_arg(0) else {
                return Ok(vec![WireOutcome::Invalid("geometric set missing Elements")]);
            };
            let mut wb = WireBuilder::new(format!("wire-{owner_tag}-{}", item.id));
            let mut cloud_pts: Vec<FinitePoint3> = Vec::new();
            let mut any_unsupported = false;
            for elem_val in elems {
                let Some(eid) = elem_val.as_ref_id() else {
                    continue;
                };
                let Some(erec) = wctx.graph.get(eid) else {
                    continue;
                };
                if erec.type_name == "IFCCARTESIANPOINT" {
                    if let Some(p) = cartesian_point_3d(wctx.graph, eid, wctx.length_to_mm)
                        .and_then(to_finite_point)
                    {
                        cloud_pts.push(p);
                    }
                    continue;
                }
                if append_curve_to_wire(
                    &mut wb,
                    wctx.graph,
                    erec,
                    wctx.length_to_mm,
                    wctx.angle_to_rad,
                    0,
                )
                .is_err()
                {
                    any_unsupported = true;
                }
            }
            let mut outcomes = Vec::new();
            if let Some(bid) = wb.finish(wctx.ctx, wctx.ir, wctx.owner_name)? {
                outcomes.push(WireOutcome::WireBody(bid));
            }
            if !cloud_pts.is_empty() {
                let pc_id =
                    PointCloudId::mint(format!("ifc:model:point_cloud#{owner_tag}-{}", item.id))
                        .map_err(|e| CodecError::malformed(format_args!("point cloud id: {e}")))?;
                let mut pc = PointCloud::new(pc_id.clone(), wctx.owner_def_id.clone());
                pc.name = wctx
                    .owner_name
                    .and_then(|s| NonBlankString::new(s.to_owned()));
                pc.positions = cloud_pts;
                wctx.ctx
                    .charge_entities(1, "IFC geometric set point cloud")?;
                wctx.ir.model.point_clouds.push(pc);
                outcomes.push(WireOutcome::PointCloud(pc_id));
            }
            if outcomes.is_empty() && any_unsupported {
                outcomes.push(WireOutcome::Unsupported);
            }
            Ok(outcomes)
        }
        "IFCCARTESIANPOINT" => {
            let Some(p) = cartesian_point_3d(wctx.graph, item.id, wctx.length_to_mm)
                .and_then(to_finite_point)
            else {
                return Ok(vec![WireOutcome::Invalid("invalid cartesian point")]);
            };
            let pc_id =
                PointCloudId::mint(format!("ifc:model:point_cloud#{owner_tag}-{}", item.id))
                    .map_err(|e| CodecError::malformed(format_args!("point cloud id: {e}")))?;
            let mut pc = PointCloud::new(pc_id.clone(), wctx.owner_def_id.clone());
            pc.name = wctx
                .owner_name
                .and_then(|s| NonBlankString::new(s.to_owned()));
            pc.positions.push(p);
            wctx.ctx.charge_entities(1, "IFC point cloud")?;
            wctx.ir.model.point_clouds.push(pc);
            Ok(vec![WireOutcome::PointCloud(pc_id)])
        }
        _ => {
            let mut wb = WireBuilder::new(format!("wire-{owner_tag}-{}", item.id));
            if let Err(msg) = append_curve_to_wire(
                &mut wb,
                wctx.graph,
                item,
                wctx.length_to_mm,
                wctx.angle_to_rad,
                0,
            ) {
                return Ok(vec![WireOutcome::Invalid(msg)]);
            }
            match wb.finish(wctx.ctx, wctx.ir, wctx.owner_name)? {
                Some(bid) => Ok(vec![WireOutcome::WireBody(bid)]),
                None => Ok(vec![WireOutcome::Unsupported]),
            }
        }
    }
}

/// Decodes `IFCGRID` `UAxes` / `VAxes` / `WAxes` (`IFCGRIDAXIS` curves) into named
/// wire bodies, records them for the `"IFCGRID"` presentation layer, and attaches
/// `AxisTag` `PmiAnnotation` notes.
pub(crate) fn decode_grid_axes(
    grid_rec: &EntityRecord,
    layer_targets: &mut LayerTargetMap,
    wctx: &mut WireEmitCtx<'_, '_>,
) -> Result<Vec<BodyId>, CodecError> {
    if grid_rec.type_name != "IFCGRID" {
        return Ok(Vec::new());
    }
    let mut emitted_bodies = Vec::new();
    let mut seen_axes = BTreeSet::new();
    for slot in [7usize, 8usize, 9usize] {
        let Some(axis_refs) = grid_rec.list_arg(slot) else {
            continue;
        };
        for axis_val in axis_refs {
            let Some(axis_id) = axis_val.as_ref_id() else {
                continue;
            };
            if !seen_axes.insert(axis_id) {
                continue;
            }
            let Some(axis_rec) = wctx.graph.get(axis_id) else {
                continue;
            };
            if axis_rec.type_name != "IFCGRIDAXIS" {
                continue;
            }
            let tag = axis_rec.string_arg(0, wctx.direct, wctx.losses);
            let Some(curve_id) = axis_rec.ref_arg(1) else {
                continue;
            };
            let Some(curve_rec) = wctx.graph.get(curve_id) else {
                continue;
            };
            let mut wb = WireBuilder::new(format!("grid-{}-axis-{axis_id}", grid_rec.id));
            if append_curve_to_wire(
                &mut wb,
                wctx.graph,
                curve_rec,
                wctx.length_to_mm,
                wctx.angle_to_rad,
                0,
            )
            .is_err()
            {
                continue;
            }
            let Some(body_id) = wb.finish(wctx.ctx, wctx.ir, tag.as_deref())? else {
                continue;
            };
            layer_targets.grid_items.push(PresentationItem::Body {
                body: body_id.clone(),
            });
            layer_targets
                .by_entity
                .entry(axis_id)
                .or_default()
                .push(PresentationItem::Body {
                    body: body_id.clone(),
                });
            if let Some(axis_tag) = tag {
                let pmi_id =
                    PmiId::mint(format!("ifc:model:pmi#grid-{}-axis-{axis_id}", grid_rec.id))
                        .map_err(|e| CodecError::malformed(format_args!("grid pmi id: {e}")))?;
                let mut note = PmiAnnotation::new(
                    pmi_id.clone(),
                    vec![PmiTarget::Body {
                        body: body_id.clone(),
                    }
                    .into()],
                    PmiDefinition::Note {
                        text: axis_tag.clone(),
                    },
                );
                note.name = Some(axis_tag);
                wctx.ctx.charge_entities(1, "IFC grid axis label")?;
                wctx.ir.model.pmi.push(note);
                layer_targets
                    .grid_items
                    .push(PresentationItem::Pmi { annotation: pmi_id });
            }
            emitted_bodies.push(body_id);
        }
    }
    Ok(emitted_bodies)
}

/// Emits deduplicated CADIR `PresentationLayer` records from
/// `IFCPRESENTATIONLAYERASSIGNMENT`, `IFCPRESENTATIONLAYERWITHSTYLE`, and any
/// `IFCGRID` axis items.
pub(crate) fn emit_presentation_layers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    graph: &EntityGraph,
    targets: &LayerTargetMap,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut layer_map: BTreeMap<String, PresentationLayer> = BTreeMap::new();

    for layer_type in [
        "IFCPRESENTATIONLAYERASSIGNMENT",
        "IFCPRESENTATIONLAYERWITHSTYLE",
    ] {
        for &lid in graph.ids_of_type(layer_type) {
            let Some(rec) = graph.get(lid) else {
                continue;
            };
            let name = rec
                .string_arg(0, direct, losses)
                .unwrap_or_else(|| format!("Layer #{lid}"));
            let description = rec.string_arg(1, direct, losses);
            let visible = if layer_type == "IFCPRESENTATIONLAYERWITHSTYLE" {
                let on = rec.bool_arg(4).unwrap_or(true);
                let frozen = rec.bool_arg(5).unwrap_or(false);
                Some(on && !frozen)
            } else {
                None
            };
            let key = name.trim().to_owned();
            let entry = match layer_map.get_mut(&key) {
                Some(existing) => existing,
                None => {
                    let id_slug = sanitize_slug(&key, lid);
                    let layer_id = LayerId::mint(format!("ifc:model:layer#{id_slug}"))
                        .or_else(|_| LayerId::mint(format!("ifc:model:layer#l-{lid}")))
                        .map_err(|e| CodecError::malformed(format_args!("layer id: {e}")))?;
                    let mut l = PresentationLayer::new(layer_id, key.clone());
                    l.description = description;
                    l.visible = visible;
                    layer_map.entry(key.clone()).or_insert(l)
                }
            };
            if entry.visible.is_none() && visible.is_some() {
                entry.visible = visible;
            }
            if let Some(assigned) = rec.list_arg(2) {
                for item_val in assigned {
                    let Some(aid) = item_val.as_ref_id() else {
                        continue;
                    };
                    if let Some(found) = targets.by_entity.get(&aid) {
                        for pi in found {
                            entry.items.insert(pi.clone().into());
                        }
                    }
                }
            }
        }
    }

    if !targets.grid_items.is_empty() {
        let entry = match layer_map.get_mut("IFCGRID") {
            Some(existing) => existing,
            None => {
                let layer_id = LayerId::mint("ifc:model:layer#ifcgrid")
                    .map_err(|e| CodecError::malformed(format_args!("grid layer id: {e}")))?;
                layer_map
                    .entry("IFCGRID".to_owned())
                    .or_insert_with(|| PresentationLayer::new(layer_id, "IFCGRID".to_owned()))
            }
        };
        for pi in &targets.grid_items {
            entry.items.insert(pi.clone().into());
        }
    }

    for (_, layer) in layer_map {
        ctx.charge_entities(1, "IFC presentation layer")?;
        ir.model.presentation_layers.push(layer);
    }
    Ok(())
}

fn sanitize_slug(name: &str, fallback_id: u64) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        format!("l-{fallback_id}")
    } else {
        trimmed.to_owned()
    }
}

fn append_curve_to_wire(
    wb: &mut WireBuilder,
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    depth: usize,
) -> Result<(), &'static str> {
    if depth >= MAX_WIRE_CURVE_DEPTH {
        return Err("curve nesting limit exceeded");
    }
    match curve.type_name.as_str() {
        "IFCPOLYLINE" => {
            let refs = curve.list_arg(0).ok_or("IFCPOLYLINE missing Points")?;
            let mut pts = Vec::with_capacity(refs.len());
            for r in refs {
                let id = r.as_ref_id().ok_or("IFCPOLYLINE point not ref")?;
                let pt = cartesian_point_3d(graph, id, length_to_mm)
                    .ok_or("IFCPOLYLINE invalid point")?;
                pts.push(pt);
            }
            wb.add_polyline(&pts)
        }
        "IFCLINE" => {
            let p0 = curve
                .ref_arg(0)
                .and_then(|id| cartesian_point_3d(graph, id, length_to_mm))
                .ok_or("IFCLINE missing Pnt")?;
            let vec_rec = curve
                .ref_arg(1)
                .and_then(|id| graph.get(id))
                .ok_or("IFCLINE missing Dir")?;
            let dir = vec_rec
                .ref_arg(0)
                .and_then(|id| direction_3d(graph, id))
                .and_then(normalize)
                .ok_or("IFCLINE degenerate direction")?;
            let mag = vec_rec.number_arg(1).ok_or("IFCLINE missing Magnitude")? * length_to_mm;
            let eff_mag = if mag.is_finite() && mag.abs() > MIN_LINE_MAGNITUDE {
                mag.abs()
            } else {
                return Err("IFCLINE zero magnitude");
            };
            let eff_dir = if mag >= 0.0 {
                dir
            } else {
                [-dir[0], -dir[1], -dir[2]]
            };
            let p1 = [
                p0[0] + eff_dir[0] * eff_mag,
                p0[1] + eff_dir[1] * eff_mag,
                p0[2] + eff_dir[2] * eff_mag,
            ];
            wb.add_line_segment(p0, p1)
        }
        "IFCCIRCLE" => {
            let radius = curve.number_arg(1).ok_or("IFCCIRCLE missing Radius")? * length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                return Err("IFCCIRCLE non-positive radius");
            }
            let (origin, x_ax, y_ax) = curve_placement_3d(graph, curve.ref_arg(0), length_to_mm);
            let z_ax = normalize(cross(x_ax, y_ax)).unwrap_or([0.0, 0.0, 1.0]);
            let circ = CircleCurve::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(z_ax[0], z_ax[1], z_ax[2]),
                Vector3::new(x_ax[0], x_ax[1], x_ax[2]),
                radius,
            )
            .map_err(|_| "invalid circle")?;
            let seam = [
                origin[0] + radius * x_ax[0],
                origin[1] + radius * x_ax[1],
                origin[2] + radius * x_ax[2],
            ];
            wb.add_bounded_edge(SolvedCurveGeometry::Circle(circ), [0.0, TAU], seam, seam)
        }
        "IFCELLIPSE" => {
            let rx = curve.number_arg(1).ok_or("IFCELLIPSE missing SemiAxis1")? * length_to_mm;
            let ry = curve.number_arg(2).ok_or("IFCELLIPSE missing SemiAxis2")? * length_to_mm;
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return Err("IFCELLIPSE non-positive semi-axes");
            }
            let (o, x, y) = curve_placement_3d(graph, curve.ref_arg(0), length_to_mm);
            let z = normalize(cross(x, y)).unwrap_or([0.0, 0.0, 1.0]);
            let (major, minor, maj_dir) = if rx >= ry { (rx, ry, x) } else { (ry, rx, y) };
            let ell = EllipseCurve::try_new(
                Point3::new(o[0], o[1], o[2]),
                Vector3::new(z[0], z[1], z[2]),
                Vector3::new(maj_dir[0], maj_dir[1], maj_dir[2]),
                major,
                minor,
            )
            .map_err(|_| "invalid ellipse")?;
            let seam = [
                o[0] + major * maj_dir[0],
                o[1] + major * maj_dir[1],
                o[2] + major * maj_dir[2],
            ];
            wb.add_bounded_edge(SolvedCurveGeometry::Ellipse(ell), [0.0, TAU], seam, seam)
        }
        "IFCTRIMMEDCURVE" => append_trimmed_wire(wb, graph, curve, length_to_mm, angle_to_rad),
        "IFCCOMPOSITECURVE" => {
            let segs = curve
                .list_arg(0)
                .ok_or("IFCCOMPOSITECURVE missing Segments")?;
            let next_depth = depth.checked_add(1).ok_or("curve depth overflow")?;
            for seg_val in segs {
                let Some(seg_id) = seg_val.as_ref_id() else {
                    continue;
                };
                let Some(seg) = graph.get(seg_id) else {
                    continue;
                };
                if seg.type_name != "IFCCOMPOSITECURVESEGMENT" {
                    continue;
                }
                let Some(pid) = seg.ref_arg(2) else {
                    continue;
                };
                let Some(parent) = graph.get(pid) else {
                    continue;
                };
                append_curve_to_wire(wb, graph, parent, length_to_mm, angle_to_rad, next_depth)?;
            }
            Ok(())
        }
        "IFCINDEXEDPOLYCURVE" => append_indexed_polycurve_wire(wb, graph, curve, length_to_mm),
        "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => {
            let nurbs = decode_ifc_nurbs_curve(graph, curve, length_to_mm)
                .map_err(|_| "invalid NURBS curve")?;
            let [t0, t1] = nurbs_curve_domain(&nurbs).ok_or("NURBS domain unavailable")?;
            let p0 = eval_nurbs_curve_3d(&nurbs, t0).ok_or("NURBS start eval failed")?;
            let p1 = eval_nurbs_curve_3d(&nurbs, t1).ok_or("NURBS end eval failed")?;
            wb.add_bounded_edge(SolvedCurveGeometry::Nurbs(nurbs), [t0, t1], p0, p1)
        }
        _ => {
            let pts = decode_curve_3d(graph, curve, length_to_mm, angle_to_rad, depth)?;
            if pts.len() < 2 {
                return Err("curve produced fewer than 2 points");
            }
            let raw: Vec<Point3> = pts.iter().map(|&p| Point3::new(p[0], p[1], p[2])).collect();
            let points = raw.try_into().map_err(|_| "polyline requires points")?;
            let pl = PolylineCurve::new(PolylineSamples::Unparameterized { points }, 0.0)
                .map_err(|_| "invalid polyline curve")?;
            let start = pts[0];
            let end = pts.last().copied().unwrap_or(start);
            wb.add_bounded_edge(SolvedCurveGeometry::Polyline(pl), [0.0, 1.0], start, end)
        }
    }
}

fn append_trimmed_wire(
    wb: &mut WireBuilder,
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<(), &'static str> {
    let basis_id = curve.ref_arg(0).ok_or("missing BasisCurve")?;
    let basis = graph.get(basis_id).ok_or("BasisCurve not found")?;
    if basis.type_name == "IFCCIRCLE" {
        let radius = basis.number_arg(1).ok_or("missing Radius")? * length_to_mm;
        if radius.is_finite() && radius > 0.0 {
            let (origin, x_ax, y_ax) = curve_placement_3d(graph, basis.ref_arg(0), length_to_mm);
            let z_ax = normalize(cross(x_ax, y_ax)).unwrap_or([0.0, 0.0, 1.0]);
            let trim1 = curve.list_arg(1).ok_or("missing Trim1")?;
            let trim2 = curve.list_arg(2).ok_or("missing Trim2")?;
            let sense = curve.bool_arg(3).unwrap_or(true);
            let (p1, c1) = extract_trim(graph, trim1, length_to_mm);
            let (p2, c2) = extract_trim(graph, trim2, length_to_mm);
            let ang = |pt: Vec3| -> f64 {
                let rel = sub(pt, origin);
                dot(rel, y_ax).atan2(dot(rel, x_ax))
            };
            if let (Some(a1), Some(a2)) = (
                p1.map(|t| t * angle_to_rad).or_else(|| c1.map(ang)),
                p2.map(|t| t * angle_to_rad).or_else(|| c2.map(ang)),
            ) {
                let diff = if sense {
                    (a2 - a1).rem_euclid(TAU)
                } else {
                    (a1 - a2).rem_euclid(TAU)
                };
                let span = if diff <= TRIM_FULL_TOL { TAU } else { diff };
                let (t_start, t_end, x_ref) = if sense {
                    (0.0, span, rot_dir(x_ax, y_ax, a1))
                } else {
                    (0.0, span, rot_dir(x_ax, y_ax, a2))
                };
                let circ = CircleCurve::try_new(
                    Point3::new(origin[0], origin[1], origin[2]),
                    Vector3::new(z_ax[0], z_ax[1], z_ax[2]),
                    Vector3::new(x_ref[0], x_ref[1], x_ref[2]),
                    radius,
                )
                .map_err(|_| "invalid trimmed circle")?;
                let start = [
                    origin[0] + radius * x_ref[0],
                    origin[1] + radius * x_ref[1],
                    origin[2] + radius * x_ref[2],
                ];
                let end_dir = rot_dir(x_ref, cross(z_ax, x_ref), t_end);
                let end = [
                    origin[0] + radius * end_dir[0],
                    origin[1] + radius * end_dir[1],
                    origin[2] + radius * end_dir[2],
                ];
                return wb.add_bounded_edge(
                    SolvedCurveGeometry::Circle(circ),
                    [t_start, t_end],
                    start,
                    end,
                );
            }
        }
    }
    let pts = decode_curve_3d(graph, curve, length_to_mm, angle_to_rad, 0)?;
    wb.add_polyline(&pts)
}

fn append_indexed_polycurve_wire(
    wb: &mut WireBuilder,
    graph: &EntityGraph,
    curve: &EntityRecord,
    length_to_mm: f64,
) -> Result<(), &'static str> {
    let list_id = curve.ref_arg(0).ok_or("missing Points")?;
    let list_rec = graph.get(list_id).ok_or("point list not found")?;
    let pts: Vec<Vec3> = if list_rec.type_name == "IFCCARTESIANPOINTLIST2D" {
        read_point_list_2d(graph, list_id, length_to_mm)?
            .into_iter()
            .map(|[x, y]| [x, y, 0.0])
            .collect()
    } else {
        read_point_list_3d(graph, list_id, length_to_mm)?
    };
    let Some(segs) = curve.list_arg(1) else {
        return wb.add_polyline(&pts);
    };
    for seg in segs {
        let (name, inner) = seg.unwrap_typed();
        let Some(idxs) = inner.as_list() else {
            return Err("malformed segment index list");
        };
        match name {
            "IFCLINEINDEX" => {
                let mut line_pts = Vec::with_capacity(idxs.len());
                for v in idxs {
                    line_pts.push(pts[one_based_usize(v, pts.len())?]);
                }
                wb.add_polyline(&line_pts)?;
            }
            "IFCARCINDEX" => {
                if idxs.len() != 3 {
                    return Err("IFCARCINDEX must have 3 indices");
                }
                let p1 = pts[one_based_usize(&idxs[0], pts.len())?];
                let p2 = pts[one_based_usize(&idxs[1], pts.len())?];
                let p3 = pts[one_based_usize(&idxs[2], pts.len())?];
                if !try_add_arc_3pt_wire(wb, p1, p2, p3)? {
                    wb.add_polyline(&[p1, p2, p3])?;
                }
            }
            _ => return Err("unsupported IFCINDEXEDPOLYCURVE segment"),
        }
    }
    Ok(())
}

fn try_add_arc_3pt_wire(
    wb: &mut WireBuilder,
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
) -> Result<bool, &'static str> {
    let e1 = sub(p2, p1);
    let e2 = sub(p3, p1);
    let Some(normal) = normalize(cross(e1, e2)) else {
        return Ok(false);
    };
    let Some(u_ax) = normalize(e1) else {
        return Ok(false);
    };
    let v_ax = cross(normal, u_ax);
    let bx = dot(e1, u_ax);
    let cx = dot(e2, u_ax);
    let cy = dot(e2, v_ax);
    let denom = 2.0 * (bx * cy);
    if !denom.is_finite() || denom.abs() <= ARC_COLLINEAR_TOL {
        return Ok(false);
    }
    let ux = (bx * bx * cy) / denom;
    let uy = (bx * (cx * cx + cy * cy - bx * cx)) / denom;
    let radius = (ux * ux + uy * uy).sqrt();
    if !radius.is_finite() || radius <= ARC_COLLINEAR_TOL {
        return Ok(false);
    }
    let center = [
        p1[0] + ux * u_ax[0] + uy * v_ax[0],
        p1[1] + ux * u_ax[1] + uy * v_ax[1],
        p1[2] + ux * u_ax[2] + uy * v_ax[2],
    ];
    let Some(x_ref) = normalize(sub(p1, center)) else {
        return Ok(false);
    };
    let y_ref = cross(normal, x_ref);
    let r3 = sub(p3, center);
    let sweep = dot(r3, y_ref).atan2(dot(r3, x_ref)).rem_euclid(TAU);
    if sweep <= TRIM_FULL_TOL {
        return Ok(false);
    }
    let Some(frame) = OrthonormalFrame3::new(
        Vector3::new(normal[0], normal[1], normal[2]),
        Vector3::new(x_ref[0], x_ref[1], x_ref[2]),
    ) else {
        return Ok(false);
    };
    let Some(rad) = PositiveLength::new(radius) else {
        return Ok(false);
    };
    let Some(f_center) = to_finite_point(center) else {
        return Ok(false);
    };
    let circ = CircleCurve::new(f_center, frame, rad);
    wb.add_bounded_edge(SolvedCurveGeometry::Circle(circ), [0.0, sweep], p1, p3)?;
    Ok(true)
}

fn curve_placement_3d(
    graph: &EntityGraph,
    pos_ref: Option<u64>,
    length_to_mm: f64,
) -> (Vec3, Vec3, Vec3) {
    let Some(rec) = pos_ref.and_then(|id| graph.get(id)) else {
        return ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    };
    match rec.type_name.as_str() {
        "IFCAXIS2PLACEMENT2D" => {
            let (o, x, y) = axis2_placement_2d(graph, rec, length_to_mm);
            ([o[0], o[1], 0.0], [x[0], x[1], 0.0], [y[0], y[1], 0.0])
        }
        "IFCAXIS2PLACEMENT3D" => {
            let Some(tf) = axis2_placement_3d(graph, rec, length_to_mm) else {
                return ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            };
            let r = tf.rows();
            (
                [r[0][3], r[1][3], r[2][3]],
                [r[0][0], r[1][0], r[2][0]],
                [r[0][1], r[1][1], r[2][1]],
            )
        }
        _ => ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    }
}

fn extract_trim(
    graph: &EntityGraph,
    list: &[IfcValue],
    length_to_mm: f64,
) -> (Option<f64>, Option<Vec3>) {
    let mut param = None;
    let mut pt = None;
    for entry in list {
        match entry {
            IfcValue::Ref(id) => {
                if pt.is_none() {
                    pt = cartesian_point_3d(graph, *id, length_to_mm);
                }
            }
            val => {
                if param.is_none() {
                    param = val.as_number();
                }
            }
        }
    }
    (param, pt)
}

fn rot_dir(x: Vec3, y: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    let ax = scale(x, c);
    let ay = scale(y, s);
    [ax[0] + ay[0], ax[1] + ay[1], ax[2] + ay[2]]
}

fn dist_sq(a: Vec3, b: Vec3) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}
