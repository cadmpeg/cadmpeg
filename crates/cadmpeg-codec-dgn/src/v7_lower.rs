// SPDX-License-Identifier: Apache-2.0
//! Lowering of parsed Bentley `MicroStation` DGN V7 (ISFF) elements into `CadIr`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsCurve, NurbsPoles, WeightedPole};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LayerId, LoopId,
    PmiId, PointId, ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{covers_full_turn, FinitePoint3, NonZeroReal, ParameterInterval};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::v7::V7WorkingUnits;
use crate::v7_elements::{V7ColorTable, V7Element, V7GraphicHeader};
use crate::v7_solid_lower::lower_surface_or_solid;
use crate::v7_surface_lower::{
    lower_bspline_surface, lower_parametric_curve, lower_point_string, lower_truncated_cone,
    SurfaceLowerEnv, SurfaceLowerOutcome,
};

const DEGENERATE_LEN_TOL: f64 = 1e-9;
const CIRCLE_RATIO_TOL: f64 = 1e-9;
const FULL_SWEEP_TOL_RAD: f64 = 1e-6;
const PLANAR_TOL_MM: f64 = 1e-4;
const MATRIX_DET_TOL: f64 = 1e-12;
// resource-cap: MAX_BSPLINE_DEGREE_USIZE = 1
const MAX_BSPLINE_DEGREE_USIZE: usize = 32;
const SEGMENT_ON_TOL: f64 = 1e-9;
const SEGMENT_ORIENT_TOL: f64 = 1e-12;

/// Summary returned after lowering parsed V7 graphic elements into `CadIr`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct V7LowerSummary {
    pub(crate) lowered_bodies: usize,
    pub(crate) lowered_point_clouds: usize,
    pub(crate) lowered_tessellations: usize,
    pub(crate) lowered_annotations: usize,
    pub(crate) lowered_occurrences: usize,
    pub(crate) lower_failures: usize,
    pub(crate) pending_notes: Vec<String>,
}

struct CellSpec<'a> {
    header: &'a V7GraphicHeader,
    name: &'a str,
    matrix: [[f64; 3]; 3],
    origin_uor: [f64; 3],
    children: &'a [V7Element],
}

#[derive(Debug, Clone, Copy)]
struct LocalTransform {
    /// Inverse 3x3 linear matrix mapping world deltas -> cell-local deltas.
    inv_linear: [[f64; 3]; 3],
    /// Cell origin in world millimeters.
    origin_mm: [f64; 3],
}

impl LocalTransform {
    fn identity() -> Self {
        Self {
            inv_linear: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin_mm: [0.0, 0.0, 0.0],
        }
    }

    fn point_to_local(&self, world: [f64; 3]) -> [f64; 3] {
        let d = [
            world[0] - self.origin_mm[0],
            world[1] - self.origin_mm[1],
            world[2] - self.origin_mm[2],
        ];
        mat3_mul_vec(self.inv_linear, d)
    }

    fn vec_to_local(&self, world_vec: [f64; 3]) -> [f64; 3] {
        mat3_mul_vec(self.inv_linear, world_vec)
    }

    fn is_uniform_orthonormal(&self) -> Option<f64> {
        let c0 = col(self.inv_linear, 0);
        let c1 = col(self.inv_linear, 1);
        let c2 = col(self.inv_linear, 2);
        let l0 = vec_norm(c0);
        let l1 = vec_norm(c1);
        let l2 = vec_norm(c2);
        if l0 <= MATRIX_DET_TOL || l1 <= MATRIX_DET_TOL || l2 <= MATRIX_DET_TOL {
            return None;
        }
        let max_l = l0.max(l1).max(l2);
        if (l0 - l1).abs() > 1e-5 * max_l || (l0 - l2).abs() > 1e-5 * max_l {
            return None;
        }
        let n0 = scale_vec(c0, 1.0 / l0);
        let n1 = scale_vec(c1, 1.0 / l1);
        let n2 = scale_vec(c2, 1.0 / l2);
        if vec_dot(n0, n1).abs() > 1e-4
            || vec_dot(n0, n2).abs() > 1e-4
            || vec_dot(n1, n2).abs() > 1e-4
        {
            return None;
        }
        Some(l0)
    }
}

struct Lowerer<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    ir: &'a mut CadIr,
    units: V7WorkingUnits,
    color_table: &'a V7ColorTable,
    appearances: BTreeMap<[u8; 3], AppearanceId>,
    layers: BTreeMap<u8, usize>,
    def_indices: BTreeMap<ProductDefinitionId, usize>,
    next_id: u64,
    summary: V7LowerSummary,
}

/// Lowers parsed V7 ISFF elements into canonical CADIR geometry, layers, appearances,
/// annotations, and product occurrences.
pub(crate) fn lower_elements(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root_def_id: &ProductDefinitionId,
    units: V7WorkingUnits,
    color_table: &V7ColorTable,
    elements: &[V7Element],
) -> Result<V7LowerSummary, CodecError> {
    if elements.is_empty() {
        return Ok(V7LowerSummary::default());
    }
    let mut lowerer = Lowerer {
        ctx,
        ir,
        units,
        color_table,
        appearances: BTreeMap::new(),
        layers: BTreeMap::new(),
        def_indices: BTreeMap::new(),
        next_id: 0,
        summary: V7LowerSummary::default(),
    };
    lowerer.ensure_root_definition(root_def_id.clone());
    let xform = LocalTransform::identity();
    for elem in elements {
        lowerer.lower_element(root_def_id, elem, &xform)?;
    }
    Ok(lowerer.summary)
}

impl Lowerer<'_, '_> {
    fn alloc_seq(&mut self) -> Result<u64, CodecError> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("DGN V7 entity id overflow".to_owned()))?;
        Ok(id)
    }

    fn ensure_root_definition(&mut self, id: ProductDefinitionId) {
        if self.def_indices.contains_key(&id) {
            return;
        }
        let idx = self.ir.model.product_definitions.len();
        self.ir
            .model
            .product_definitions
            .push(ProductDefinition::root(
                id.clone(),
                ExternalDocument::default(),
            ));
        self.def_indices.insert(id, idx);
    }

    fn create_cell_definition(&mut self, name: &str) -> Result<ProductDefinitionId, CodecError> {
        let seq = self.alloc_seq()?;
        let id = ProductDefinitionId::mint(format!("dgn:model:product-definition#cell-{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid cell definition id: {e}")))?;
        let mut def = ProductDefinition::new(id.clone(), Storage::Embedded);
        def.source_name = Some(name.to_owned());
        def.label = Some(name.to_owned());
        let idx = self.ir.model.product_definitions.len();
        self.ir.model.product_definitions.push(def);
        self.def_indices.insert(id.clone(), idx);
        Ok(id)
    }

    fn ensure_layer(&mut self, level: u8) -> Result<usize, CodecError> {
        if let Some(&idx) = self.layers.get(&level) {
            return Ok(idx);
        }
        let id = LayerId::mint(format!("dgn:model:layer#level-{level}"))
            .map_err(|e| CodecError::Malformed(format!("invalid layer id: {e}")))?;
        let idx = self.ir.model.presentation_layers.len();
        self.ir
            .model
            .presentation_layers
            .push(PresentationLayer::new(id, format!("Level {level}")));
        self.layers.insert(level, idx);
        Ok(idx)
    }

    fn assign_layer(&mut self, level: u8, item: PresentationItem) -> Result<(), CodecError> {
        let idx = self.ensure_layer(level)?;
        self.ir.model.presentation_layers[idx]
            .items
            .insert(InstanceTarget::new(item));
        Ok(())
    }

    fn ensure_appearance(&mut self, rgb: [u8; 3]) -> Result<AppearanceId, CodecError> {
        if let Some(id) = self.appearances.get(&rgb) {
            return Ok(id.clone());
        }
        let id = AppearanceId::mint(format!(
            "dgn:model:appearance#rgb-{:02x}{:02x}{:02x}",
            rgb[0], rgb[1], rgb[2]
        ))
        .map_err(|e| CodecError::Malformed(format!("invalid appearance id: {e}")))?;
        let color = Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255);
        let mut app = Appearance::of_color(id.clone(), "dgn.v7.color", color);
        app.name = Some(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
        self.ir.model.appearances.push(app);
        self.appearances.insert(rgb, id.clone());
        Ok(id)
    }

    fn bind_body_appearance(&mut self, body_id: &BodyId, rgb: [u8; 3]) -> Result<(), CodecError> {
        let app_id = self.ensure_appearance(rgb)?;
        let seq = self.alloc_seq()?;
        let binding_id = AppearanceBindingId::mint(format!("dgn:model:appearance-binding#{seq}"))
            .map_err(|e| {
            CodecError::Malformed(format!("invalid appearance binding id: {e}"))
        })?;
        self.ir
            .model
            .appearance_bindings
            .push(AppearanceBinding::new(
                binding_id,
                AppearanceTarget::Body(body_id.clone()),
                app_id,
            ));
        Ok(())
    }

    fn alloc_vertex(&mut self, p: [f64; 3]) -> Result<VertexId, CodecError> {
        let seq = self.alloc_seq()?;
        let pid = PointId::mint(format!("dgn:geometry:point#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid point id: {e}")))?;
        let vid = VertexId::mint(format!("dgn:geometry:vertex#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid vertex id: {e}")))?;
        let fp = FinitePoint3::new(Point3::new(p[0], p[1], p[2]))
            .ok_or_else(|| CodecError::Malformed("non-finite vertex position".to_owned()))?;
        self.ctx.charge_entities(2, "DGN V7 point and vertex")?;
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

    fn push_curve_edge(
        &mut self,
        geom: SolvedCurveGeometry,
        carrier_range: Option<ParameterInterval>,
        ends: Option<EdgeEnds>,
    ) -> Result<EdgeId, CodecError> {
        let seq = self.alloc_seq()?;
        let cid = CurveId::mint(format!("dgn:geometry:curve#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid curve id: {e}")))?;
        let eid = EdgeId::mint(format!("dgn:geometry:edge#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid edge id: {e}")))?;
        self.ctx.charge_entities(2, "DGN V7 curve and edge")?;
        self.ir
            .geometry
            .curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom)));
        let carrier = match carrier_range {
            Some(range) => EdgeCarrier::Bounded(cid, range),
            None => EdgeCarrier::Curve(cid),
        };
        let mut edge = Edge::new(eid.clone(), carrier);
        edge.ends = ends;
        self.ir.geometry.edges.push(edge);
        Ok(eid)
    }

    fn push_wire_body(
        &mut self,
        def_id: &ProductDefinitionId,
        header: &V7GraphicHeader,
        name: &str,
        edges: Vec<EdgeId>,
    ) -> Result<(), CodecError> {
        if edges.is_empty() {
            return Ok(());
        }
        let seq = self.alloc_seq()?;
        let ids = WireBodyIds {
            body: BodyId::mint(format!("dgn:geometry:body#{seq}"))
                .map_err(|e| CodecError::Malformed(format!("invalid body id: {e}")))?,
            region: RegionId::mint(format!("dgn:geometry:region#{seq}"))
                .map_err(|e| CodecError::Malformed(format!("invalid region id: {e}")))?,
            shell: ShellId::mint(format!("dgn:geometry:shell#{seq}"))
                .map_err(|e| CodecError::Malformed(format!("invalid shell id: {e}")))?,
        };
        let body_id = ids.body.clone();
        let rgb = self.color_table.rgb(header.color_index);
        self.ctx.charge_entities(3, "DGN V7 wire body")?;
        if let Some(body) = self.ir.geometry.push_wire_body(ids, edges, Vec::new()) {
            body.name = Some(name.to_owned());
            body.color = Some(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
        }
        self.bind_body_appearance(&body_id, rgb)?;
        if let Some(&def_idx) = self.def_indices.get(def_id) {
            self.ir.model.product_definitions[def_idx]
                .bodies
                .push(body_id.clone());
        }
        self.assign_layer(header.level, PresentationItem::Body { body: body_id })?;
        if let Some(next) = self.summary.lowered_bodies.checked_add(1) {
            self.summary.lowered_bodies = next;
        }
        Ok(())
    }

    fn push_sheet_body(
        &mut self,
        def_id: &ProductDefinitionId,
        header: &V7GraphicHeader,
        name: &str,
        ring: &[[f64; 3]],
        normal: [f64; 3],
        u_axis: [f64; 3],
    ) -> Result<(), CodecError> {
        let Ok(plane) = PlaneSurface::try_new(
            Point3::new(ring[0][0], ring[0][1], ring[0][2]),
            Vector3::new(normal[0], normal[1], normal[2]),
            Vector3::new(u_axis[0], u_axis[1], u_axis[2]),
        ) else {
            return self.lower_closed_wire_ring(def_id, header, name, ring);
        };

        let seq = self.alloc_seq()?;
        let body_id = BodyId::mint(format!("dgn:geometry:body#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid body id: {e}")))?;
        let region_id = RegionId::mint(format!("dgn:geometry:region#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid region id: {e}")))?;
        let shell_id = ShellId::mint(format!("dgn:geometry:shell#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid shell id: {e}")))?;
        let face_id = FaceId::mint(format!("dgn:geometry:face#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid face id: {e}")))?;
        let loop_id = LoopId::mint(format!("dgn:geometry:loop#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid loop id: {e}")))?;
        let surf_id = SurfaceId::mint(format!("dgn:geometry:surface#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid surface id: {e}")))?;

        let mut vertices = Vec::with_capacity(ring.len());
        for &pt in ring {
            vertices.push(self.alloc_vertex(pt)?);
        }

        let mut coedge_ids = Vec::with_capacity(ring.len());
        let count = ring.len();
        for i in 0..count {
            let next = next_ring_index(i, count);
            let p0 = ring[i];
            let p1 = ring[next];
            let Some(eid) =
                self.emit_line_edge_with_vertices(p0, p1, &vertices[i], &vertices[next])?
            else {
                continue;
            };
            let ce_seq = self.alloc_seq()?;
            let ce_id = CoedgeId::mint(format!("dgn:geometry:coedge#{ce_seq}"))
                .map_err(|e| CodecError::Malformed(format!("invalid coedge id: {e}")))?;
            self.ctx.charge_entities(1, "DGN V7 shape coedge")?;
            self.ir.geometry.coedges.push(Coedge::new(
                ce_id.clone(),
                loop_id.clone(),
                eid,
                ce_id.clone(),
                Sense::Forward,
            ));
            coedge_ids.push(ce_id);
        }
        if coedge_ids.is_empty() {
            return Ok(());
        }
        let Ok(loop_ring) = LoopRing::new(coedge_ids, Vec::new()) else {
            return Ok(());
        };
        let rgb = self.color_table.rgb(header.color_index);
        let color = Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255);
        self.ctx.charge_entities(6, "DGN V7 shape sheet body")?;
        self.ir.geometry.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        self.ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(loop_ring),
        });
        let mut face = Face::new(
            face_id,
            shell_id.clone(),
            surf_id,
            Sense::Forward,
            FaceLoops::Classified {
                outer: loop_id,
                inner: Vec::new(),
            },
        );
        face.name = Some(name.to_owned());
        face.color = Some(color);
        self.ir.geometry.faces.push(face);
        self.ir
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        let mut body = Body::new(body_id.clone(), BodyKind::Sheet);
        body.name = Some(name.to_owned());
        body.color = Some(color);
        self.ir.geometry.bodies.push(body);
        self.bind_body_appearance(&body_id, rgb)?;
        if let Some(&def_idx) = self.def_indices.get(def_id) {
            self.ir.model.product_definitions[def_idx]
                .bodies
                .push(body_id.clone());
        }
        self.assign_layer(header.level, PresentationItem::Body { body: body_id })?;
        if let Some(next) = self.summary.lowered_bodies.checked_add(1) {
            self.summary.lowered_bodies = next;
        }
        Ok(())
    }

    fn lower_closed_wire_ring(
        &mut self,
        def_id: &ProductDefinitionId,
        header: &V7GraphicHeader,
        name: &str,
        ring: &[[f64; 3]],
    ) -> Result<(), CodecError> {
        let mut edges = Vec::with_capacity(ring.len());
        let count = ring.len();
        for i in 0..count {
            let next = next_ring_index(i, count);
            if let Some(eid) = self.emit_line_edge(ring[i], ring[next])? {
                edges.push(eid);
            }
        }
        self.push_wire_body(def_id, header, name, edges)
    }

    fn point_mm(&self, uor: [f64; 3], xform: &LocalTransform) -> [f64; 3] {
        xform.point_to_local(self.units.point_uor_to_mm(uor))
    }

    fn emit_line_edge_with_vertices(
        &mut self,
        p0: [f64; 3],
        p1: [f64; 3],
        v0: &VertexId,
        v1: &VertexId,
    ) -> Result<Option<EdgeId>, CodecError> {
        let d = sub(p1, p0);
        let len = vec_norm(d);
        if !len.is_finite() || len <= DEGENERATE_LEN_TOL {
            return Ok(None);
        }
        let dir = scale_vec(d, 1.0 / len);
        let Ok(line) = LineCurve::try_new(
            Point3::new(p0[0], p0[1], p0[2]),
            Vector3::new(dir[0], dir[1], dir[2]),
        ) else {
            return Ok(None);
        };
        let Ok(range) = ParameterInterval::new([0.0, len]) else {
            return Ok(None);
        };
        let eid = self.push_curve_edge(
            SolvedCurveGeometry::Line(line),
            Some(range),
            Some(EdgeEnds::new(v0.clone(), v1.clone())),
        )?;
        Ok(Some(eid))
    }

    fn emit_line_edge(&mut self, p0: [f64; 3], p1: [f64; 3]) -> Result<Option<EdgeId>, CodecError> {
        let d = sub(p1, p0);
        let len = vec_norm(d);
        if !len.is_finite() || len <= DEGENERATE_LEN_TOL {
            return Ok(None);
        }
        let v0 = self.alloc_vertex(p0)?;
        let v1 = self.alloc_vertex(p1)?;
        self.emit_line_edge_with_vertices(p0, p1, &v0, &v1)
    }

    fn lower_element(
        &mut self,
        def_id: &ProductDefinitionId,
        elem: &V7Element,
        xform: &LocalTransform,
    ) -> Result<(), CodecError> {
        match elem {
            V7Element::Line {
                header,
                p0_uor,
                p1_uor,
            } => {
                let p0 = self.point_mm(*p0_uor, xform);
                let p1 = self.point_mm(*p1_uor, xform);
                if let Some(eid) = self.emit_line_edge(p0, p1)? {
                    self.push_wire_body(def_id, header, "LINE", vec![eid])?;
                }
            }
            V7Element::LineString {
                header,
                vertices_uor,
            } => {
                let pts: Vec<[f64; 3]> = vertices_uor
                    .iter()
                    .map(|&v| self.point_mm(v, xform))
                    .collect();
                if let Some(eid) = self.emit_polyline_edge(&pts)? {
                    self.push_wire_body(def_id, header, "LINESTRING", vec![eid])?;
                }
            }
            V7Element::Shape {
                header,
                vertices_uor,
            } => {
                let pts: Vec<[f64; 3]> = vertices_uor
                    .iter()
                    .map(|&v| self.point_mm(v, xform))
                    .collect();
                self.lower_shape(def_id, header, &pts)?;
            }
            V7Element::Ellipse {
                header,
                primary_uor,
                secondary_uor,
                frame,
                origin_uor,
            } => {
                let origin = self.point_mm(*origin_uor, xform);
                if let Some((eid, label)) =
                    self.emit_conic_edge(origin, *frame, *primary_uor, *secondary_uor, None, xform)?
                {
                    self.push_wire_body(def_id, header, label, vec![eid])?;
                }
            }
            V7Element::Arc {
                header,
                start_rad,
                sweep_rad,
                primary_uor,
                secondary_uor,
                frame,
                origin_uor,
            } => {
                let origin = self.point_mm(*origin_uor, xform);
                if let Some((eid, _)) = self.emit_conic_edge(
                    origin,
                    *frame,
                    *primary_uor,
                    *secondary_uor,
                    Some((*start_rad, *sweep_rad)),
                    xform,
                )? {
                    self.push_wire_body(def_id, header, "ARC", vec![eid])?;
                }
            }
            V7Element::Text { header, text, .. } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    self.emit_note(header, "TEXT", trimmed)?;
                }
            }
            V7Element::TextNode {
                header,
                node_number,
                children,
                ..
            } => {
                let mut lines = Vec::new();
                for child in children {
                    if let V7Element::Text { text, .. } = child {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            lines.push(trimmed);
                        }
                    }
                }
                if !lines.is_empty() {
                    let joined = lines.join("\n");
                    self.emit_note(header, &format!("TEXT_NODE_{node_number}"), &joined)?;
                }
            }
            V7Element::ComplexChain { header, children } => {
                let mut edges = Vec::new();
                self.collect_complex_edges(def_id, children, xform, &mut edges)?;
                self.push_wire_body(def_id, header, "COMPLEX_CHAIN", edges)?;
            }
            V7Element::ComplexShape { header, children } => {
                let mut edges = Vec::new();
                self.collect_complex_edges(def_id, children, xform, &mut edges)?;
                self.push_wire_body(def_id, header, "COMPLEX_SHAPE", edges)?;
            }
            V7Element::Cell {
                header,
                name,
                matrix,
                origin_uor,
                children,
                ..
            } => {
                let cell = CellSpec {
                    header,
                    name,
                    matrix: *matrix,
                    origin_uor: *origin_uor,
                    children,
                };
                self.lower_cell(def_id, &cell, xform)?;
            }
            V7Element::BSplineCurve {
                header,
                order,
                closed,
                rational,
                poles_uor,
                knots,
                weights,
            } => {
                let poles: Vec<[f64; 3]> =
                    poles_uor.iter().map(|&v| self.point_mm(v, xform)).collect();
                if let Some(eid) = self.emit_bspline_edge(
                    *order,
                    *closed,
                    *rational,
                    &poles,
                    knots.as_deref(),
                    weights.as_deref(),
                )? {
                    self.push_wire_body(def_id, header, "BSPLINE", vec![eid])?;
                }
            }
            V7Element::ParametricCurve {
                header,
                vertices_uor,
            } => {
                let outcome = self.with_surface_env(header, xform, |env| {
                    lower_parametric_curve(env, header, vertices_uor)
                })?;
                self.record_surface_outcome(def_id, header, outcome)?;
            }
            V7Element::PointString { header, points_uor } => {
                let outcome = self.with_surface_env(header, xform, |env| {
                    lower_point_string(env, def_id, points_uor)
                })?;
                self.record_surface_outcome(def_id, header, outcome)?;
            }
            V7Element::TruncatedCone { header, data } => {
                let outcome =
                    self.with_surface_env(header, xform, |env| lower_truncated_cone(env, data))?;
                self.record_surface_outcome(def_id, header, outcome)?;
            }
            V7Element::BSplineSurface { header, data } => {
                let outcome =
                    self.with_surface_env(header, xform, |env| lower_bspline_surface(env, data))?;
                self.record_surface_outcome(def_id, header, outcome)?;
            }
            V7Element::SurfaceOrSolid {
                header,
                is_solid,
                subtype,
                sweep_rad,
                children,
                ..
            } => {
                let outcome = self.with_surface_env(header, xform, |env| {
                    lower_surface_or_solid(env, def_id, *is_solid, *subtype, *sweep_rad, children)
                })?;
                self.record_surface_outcome(def_id, header, outcome)?;
            }
        }
        Ok(())
    }

    fn with_surface_env<F>(
        &mut self,
        header: &V7GraphicHeader,
        xform: &LocalTransform,
        run: F,
    ) -> Result<SurfaceLowerOutcome, CodecError>
    where
        F: FnOnce(&mut SurfaceLowerEnv<'_, '_, '_>) -> Result<SurfaceLowerOutcome, CodecError>,
    {
        let rgb = self.color_table.rgb(header.color_index);
        let units = self.units;
        let xform_copy = *xform;
        let linear_scale = xform_copy.is_uniform_orthonormal().unwrap_or(1.0);
        let mut next_id = self.next_id;
        let mut alloc_seq = || -> Result<u64, CodecError> {
            let id = next_id;
            next_id = next_id
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("DGN V7 entity id overflow".to_owned()))?;
            Ok(id)
        };
        let point_mm = |uor: [f64; 3]| xform_copy.point_to_local(units.point_uor_to_mm(uor));
        let vec_to_local = |v: [f64; 3]| xform_copy.vec_to_local(v);
        let length_mm = |uor: f64| units.length_uor_to_mm(uor) * linear_scale;
        let mut env = SurfaceLowerEnv {
            ctx: self.ctx,
            ir: self.ir,
            alloc_seq: &mut alloc_seq,
            point_mm: &point_mm,
            vec_to_local: &vec_to_local,
            length_mm: &length_mm,
            rgb,
        };
        let res = run(&mut env);
        self.next_id = next_id;
        res
    }

    fn record_surface_outcome(
        &mut self,
        def_id: &ProductDefinitionId,
        header: &V7GraphicHeader,
        outcome: SurfaceLowerOutcome,
    ) -> Result<(), CodecError> {
        let rgb = self.color_table.rgb(header.color_index);
        for body_id in outcome.body_ids {
            self.bind_body_appearance(&body_id, rgb)?;
            if let Some(&def_idx) = self.def_indices.get(def_id) {
                self.ir.model.product_definitions[def_idx]
                    .bodies
                    .push(body_id.clone());
            }
            self.assign_layer(header.level, PresentationItem::Body { body: body_id })?;
        }
        for pc_id in outcome.point_cloud_ids {
            let app_id = self.ensure_appearance(rgb)?;
            let seq = self.alloc_seq()?;
            let binding_id = AppearanceBindingId::mint(format!(
                "dgn:model:appearance-binding#{seq}"
            ))
            .map_err(|e| CodecError::Malformed(format!("invalid appearance binding id: {e}")))?;
            if let Some(arena) = cadmpeg_core::text::NonBlankString::new("point_clouds") {
                self.ir
                    .model
                    .appearance_bindings
                    .push(AppearanceBinding::new(
                        binding_id,
                        AppearanceTarget::Record {
                            arena,
                            id: pc_id.clone().into(),
                        },
                        app_id,
                    ));
            }
            self.assign_layer(
                header.level,
                PresentationItem::PointCloud { point_cloud: pc_id },
            )?;
        }
        for tess_id in outcome.tessellation_ids {
            let app_id = self.ensure_appearance(rgb)?;
            let seq = self.alloc_seq()?;
            let binding_id = AppearanceBindingId::mint(format!(
                "dgn:model:appearance-binding#{seq}"
            ))
            .map_err(|e| CodecError::Malformed(format!("invalid appearance binding id: {e}")))?;
            self.ir
                .model
                .appearance_bindings
                .push(AppearanceBinding::new(
                    binding_id,
                    AppearanceTarget::Tessellation(tess_id.clone()),
                    app_id,
                ));
            self.assign_layer(
                header.level,
                PresentationItem::Tessellation {
                    tessellation: tess_id,
                },
            )?;
        }
        if let Some(next) = self.summary.lowered_bodies.checked_add(outcome.bodies) {
            self.summary.lowered_bodies = next;
        }
        if let Some(next) = self
            .summary
            .lowered_point_clouds
            .checked_add(outcome.point_clouds)
        {
            self.summary.lowered_point_clouds = next;
        }
        if let Some(next) = self
            .summary
            .lowered_tessellations
            .checked_add(outcome.tessellations)
        {
            self.summary.lowered_tessellations = next;
        }
        if let Some(next) = self.summary.lower_failures.checked_add(outcome.failures) {
            self.summary.lower_failures = next;
        }
        self.summary.pending_notes.extend(outcome.pending_notes);
        Ok(())
    }

    fn collect_complex_edges(
        &mut self,
        def_id: &ProductDefinitionId,
        children: &[V7Element],
        xform: &LocalTransform,
        edges: &mut Vec<EdgeId>,
    ) -> Result<(), CodecError> {
        for child in children {
            match child {
                V7Element::Line { p0_uor, p1_uor, .. } => {
                    let p0 = self.point_mm(*p0_uor, xform);
                    let p1 = self.point_mm(*p1_uor, xform);
                    if let Some(eid) = self.emit_line_edge(p0, p1)? {
                        edges.push(eid);
                    }
                }
                V7Element::LineString { vertices_uor, .. } => {
                    let pts: Vec<[f64; 3]> = vertices_uor
                        .iter()
                        .map(|&v| self.point_mm(v, xform))
                        .collect();
                    if let Some(eid) = self.emit_polyline_edge(&pts)? {
                        edges.push(eid);
                    }
                }
                V7Element::Ellipse {
                    primary_uor,
                    secondary_uor,
                    frame,
                    origin_uor,
                    ..
                } => {
                    let origin = self.point_mm(*origin_uor, xform);
                    if let Some((eid, _)) = self.emit_conic_edge(
                        origin,
                        *frame,
                        *primary_uor,
                        *secondary_uor,
                        None,
                        xform,
                    )? {
                        edges.push(eid);
                    }
                }
                V7Element::Arc {
                    start_rad,
                    sweep_rad,
                    primary_uor,
                    secondary_uor,
                    frame,
                    origin_uor,
                    ..
                } => {
                    let origin = self.point_mm(*origin_uor, xform);
                    if let Some((eid, _)) = self.emit_conic_edge(
                        origin,
                        *frame,
                        *primary_uor,
                        *secondary_uor,
                        Some((*start_rad, *sweep_rad)),
                        xform,
                    )? {
                        edges.push(eid);
                    }
                }
                V7Element::BSplineCurve {
                    order,
                    closed,
                    rational,
                    poles_uor,
                    knots,
                    weights,
                    ..
                } => {
                    let poles: Vec<[f64; 3]> =
                        poles_uor.iter().map(|&v| self.point_mm(v, xform)).collect();
                    if let Some(eid) = self.emit_bspline_edge(
                        *order,
                        *closed,
                        *rational,
                        &poles,
                        knots.as_deref(),
                        weights.as_deref(),
                    )? {
                        edges.push(eid);
                    }
                }
                V7Element::ComplexChain {
                    children: nested, ..
                }
                | V7Element::ComplexShape {
                    children: nested, ..
                } => {
                    self.collect_complex_edges(def_id, nested, xform, edges)?;
                }
                other => {
                    self.lower_element(def_id, other, xform)?;
                }
            }
        }
        Ok(())
    }

    fn emit_polyline_edge(&mut self, raw: &[[f64; 3]]) -> Result<Option<EdgeId>, CodecError> {
        let pts = dedup_consecutive(raw, DEGENERATE_LEN_TOL);
        if pts.len() < 2 {
            return Ok(None);
        }
        let point3s: Vec<Point3> = pts.iter().map(|&p| Point3::new(p[0], p[1], p[2])).collect();
        let Ok(non_empty) = cadmpeg_ir::members::NonEmptyMembers::try_from(point3s) else {
            self.bump_failure();
            return Ok(None);
        };
        let Ok(poly) =
            PolylineCurve::new(PolylineSamples::Unparameterized { points: non_empty }, 0.0)
        else {
            self.bump_failure();
            return Ok(None);
        };
        let first = pts[0];
        let Some(&last) = pts.last() else {
            return Ok(None);
        };
        let v_first = self.alloc_vertex(first)?;
        let v_last = if vec_norm(sub(last, first)) <= DEGENERATE_LEN_TOL {
            v_first.clone()
        } else {
            self.alloc_vertex(last)?
        };
        let eid = self.push_curve_edge(
            SolvedCurveGeometry::Polyline(poly),
            None,
            Some(EdgeEnds::new(v_first, v_last)),
        )?;
        Ok(Some(eid))
    }

    fn lower_shape(
        &mut self,
        def_id: &ProductDefinitionId,
        header: &V7GraphicHeader,
        raw: &[[f64; 3]],
    ) -> Result<(), CodecError> {
        let mut ring = dedup_consecutive(raw, DEGENERATE_LEN_TOL);
        if ring.len() >= 2 {
            if let (Some(&first), Some(&last)) = (ring.first(), ring.last()) {
                if vec_norm(sub(last, first)) <= DEGENERATE_LEN_TOL {
                    ring.pop();
                }
            }
        }
        if ring.len() < 3 {
            return Ok(());
        }
        if let Some((normal, u_axis)) = validate_planar_simple_polygon(&ring) {
            self.push_sheet_body(def_id, header, "SHAPE", &ring, normal, u_axis)
        } else {
            self.lower_closed_wire_ring(def_id, header, "SHAPE", &ring)
        }
    }

    fn emit_conic_edge(
        &mut self,
        origin: [f64; 3],
        frame: [[f64; 3]; 3],
        primary_uor: f64,
        secondary_uor: f64,
        arc: Option<(f64, f64)>,
        xform: &LocalTransform,
    ) -> Result<Option<(EdgeId, &'static str)>, CodecError> {
        let linear_scale = xform.is_uniform_orthonormal().unwrap_or(1.0);
        let x_raw = xform.vec_to_local(col(frame, 0));
        let y_raw = xform.vec_to_local(col(frame, 1));
        let z_raw = xform.vec_to_local(col(frame, 2));
        let Some((x_axis, y_axis, z_axis)) = orthonormalize_frame(x_raw, y_raw, z_raw) else {
            self.bump_failure();
            return Ok(None);
        };
        let r_prim = self.units.length_uor_to_mm(primary_uor) * linear_scale;
        let r_sec = self.units.length_uor_to_mm(secondary_uor) * linear_scale;
        if !r_prim.is_finite()
            || !r_sec.is_finite()
            || r_prim <= DEGENERATE_LEN_TOL
            || r_sec <= DEGENERATE_LEN_TOL
        {
            return Ok(None);
        }

        let is_circle = (r_prim - r_sec).abs() <= CIRCLE_RATIO_TOL * r_prim.max(r_sec);
        let (geom, label, major_r, minor_r, u_axis, v_axis, angle_shift) = if is_circle {
            let Ok(circle) = CircleCurve::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(z_axis[0], z_axis[1], z_axis[2]),
                Vector3::new(x_axis[0], x_axis[1], x_axis[2]),
                r_prim,
            ) else {
                self.bump_failure();
                return Ok(None);
            };
            (
                SolvedCurveGeometry::Circle(circle),
                "CIRCLE",
                r_prim,
                r_prim,
                x_axis,
                y_axis,
                0.0,
            )
        } else if r_prim >= r_sec {
            let Ok(ellipse) = EllipseCurve::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(z_axis[0], z_axis[1], z_axis[2]),
                Vector3::new(x_axis[0], x_axis[1], x_axis[2]),
                r_prim,
                r_sec,
            ) else {
                self.bump_failure();
                return Ok(None);
            };
            (
                SolvedCurveGeometry::Ellipse(ellipse),
                "ELLIPSE",
                r_prim,
                r_sec,
                x_axis,
                y_axis,
                0.0,
            )
        } else {
            let neg_x = scale_vec(x_axis, -1.0);
            let Ok(ellipse) = EllipseCurve::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(z_axis[0], z_axis[1], z_axis[2]),
                Vector3::new(y_axis[0], y_axis[1], y_axis[2]),
                r_sec,
                r_prim,
            ) else {
                self.bump_failure();
                return Ok(None);
            };
            (
                SolvedCurveGeometry::Ellipse(ellipse),
                "ELLIPSE",
                r_sec,
                r_prim,
                y_axis,
                neg_x,
                -FRAC_PI_2,
            )
        };

        let Some((start_rad, sweep_rad)) = arc else {
            let eid = self.push_curve_edge(geom, None, None)?;
            return Ok(Some((eid, label)));
        };

        if covers_full_turn(sweep_rad, FULL_SWEEP_TOL_RAD) {
            let eid = self.push_curve_edge(geom, None, None)?;
            return Ok(Some((eid, label)));
        }

        let t_start = start_rad + angle_shift;
        let t_end = t_start + sweep_rad;
        let sweep = (t_end - t_start).abs();
        let mut t0 = t_start.min(t_end).rem_euclid(TAU);
        if t0 >= TAU {
            t0 = 0.0;
        }
        let t1 = t0 + sweep;
        let Ok(range) = ParameterInterval::new([t0, t1]) else {
            self.bump_failure();
            return Ok(None);
        };
        let eval_conic = |t: f64| {
            let (s, c) = t.sin_cos();
            [
                origin[0] + major_r * c * u_axis[0] + minor_r * s * v_axis[0],
                origin[1] + major_r * c * u_axis[1] + minor_r * s * v_axis[1],
                origin[2] + major_r * c * u_axis[2] + minor_r * s * v_axis[2],
            ]
        };
        let v0 = self.alloc_vertex(eval_conic(t0))?;
        let v1 = self.alloc_vertex(eval_conic(t1))?;
        let eid = self.push_curve_edge(geom, Some(range), Some(EdgeEnds::new(v0, v1)))?;
        Ok(Some((eid, label)))
    }

    fn emit_bspline_edge(
        &mut self,
        order: u8,
        closed: bool,
        rational: bool,
        poles: &[[f64; 3]],
        raw_knots: Option<&[f64]>,
        raw_weights: Option<&[f64]>,
    ) -> Result<Option<EdgeId>, CodecError> {
        let order_usize = usize::from(order);
        let Some(degree_usize) = order_usize.checked_sub(1) else {
            self.bump_failure();
            return Ok(None);
        };
        if degree_usize == 0 || degree_usize > MAX_BSPLINE_DEGREE_USIZE || poles.len() < order_usize
        {
            self.bump_failure();
            return Ok(None);
        }
        let Ok(degree) = u32::try_from(degree_usize) else {
            self.bump_failure();
            return Ok(None);
        };
        let Some(expected_full_knots) = poles.len().checked_add(order_usize) else {
            self.bump_failure();
            return Ok(None);
        };
        let knots_vec = build_knot_vector(poles.len(), order_usize, expected_full_knots, raw_knots);
        let Some(knots_vec) = knots_vec else {
            self.bump_failure();
            return Ok(None);
        };
        let Ok(knots) = KnotVector::new(knots_vec.clone()) else {
            self.bump_failure();
            return Ok(None);
        };

        let mut finite_poles = Vec::with_capacity(poles.len());
        for &p in poles {
            let Some(fp) = FinitePoint3::new(Point3::new(p[0], p[1], p[2])) else {
                self.bump_failure();
                return Ok(None);
            };
            finite_poles.push(fp);
        }

        let nurbs_poles = if rational {
            let Some(ws) = raw_weights.filter(|w| w.len() == poles.len()) else {
                self.bump_failure();
                return Ok(None);
            };
            let mut weighted = Vec::with_capacity(poles.len());
            for (fp, &w) in finite_poles.into_iter().zip(ws.iter()) {
                let Some(nz) = NonZeroReal::new(w).filter(|_| w > 0.0) else {
                    self.bump_failure();
                    return Ok(None);
                };
                weighted.push(WeightedPole {
                    point: fp,
                    weight: nz,
                });
            }
            NurbsPoles::Rational { points: weighted }
        } else {
            NurbsPoles::Polynomial {
                points: finite_poles,
            }
        };

        let Ok(nurbs) = NurbsCurve::new(degree, knots, nurbs_poles, false) else {
            self.bump_failure();
            return Ok(None);
        };
        let (Some(&t0), Some(&t1)) = (knots_vec.get(degree_usize), knots_vec.get(poles.len()))
        else {
            self.bump_failure();
            return Ok(None);
        };
        let Ok(range) = ParameterInterval::new([t0, t1]) else {
            self.bump_failure();
            return Ok(None);
        };
        let weights_opt = if rational { raw_weights } else { None };
        let Some(p0) = eval_bspline_point(degree_usize, &knots_vec, poles, weights_opt, t0) else {
            self.bump_failure();
            return Ok(None);
        };
        let Some(p1) = eval_bspline_point(degree_usize, &knots_vec, poles, weights_opt, t1) else {
            self.bump_failure();
            return Ok(None);
        };
        let v0 = self.alloc_vertex(p0)?;
        let v1 = if closed || vec_norm(sub(p1, p0)) <= DEGENERATE_LEN_TOL {
            v0.clone()
        } else {
            self.alloc_vertex(p1)?
        };
        let eid = self.push_curve_edge(
            SolvedCurveGeometry::Nurbs(nurbs),
            Some(range),
            Some(EdgeEnds::new(v0, v1)),
        )?;
        Ok(Some(eid))
    }

    fn emit_note(
        &mut self,
        header: &V7GraphicHeader,
        name: &str,
        text: &str,
    ) -> Result<(), CodecError> {
        let seq = self.alloc_seq()?;
        let id = PmiId::mint(format!("dgn:model:pmi#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid pmi id: {e}")))?;
        self.ctx.charge_entities(1, "DGN V7 text note")?;
        let mut ann = PmiAnnotation::new(
            id.clone(),
            Vec::new(),
            PmiDefinition::Note {
                text: text.to_owned(),
            },
        );
        ann.name = Some(name.to_owned());
        self.ir.model.pmi.push(ann);
        self.assign_layer(header.level, PresentationItem::Pmi { annotation: id })?;
        if let Some(next) = self.summary.lowered_annotations.checked_add(1) {
            self.summary.lowered_annotations = next;
        }
        Ok(())
    }

    fn lower_cell(
        &mut self,
        parent_def_id: &ProductDefinitionId,
        cell: &CellSpec<'_>,
        parent_xform: &LocalTransform,
    ) -> Result<(), CodecError> {
        let cell_def_id = self.create_cell_definition(cell.name)?;
        let cell_origin_mm = self.point_mm(cell.origin_uor, parent_xform);
        let matrix = cell.matrix;
        let (occ_xf, child_xform) = if let Some(inv_linear) = invert_mat3(matrix) {
            let local_xf = LocalTransform {
                inv_linear,
                origin_mm: cell_origin_mm,
            };
            let xf_opt = Transform::affine([
                [matrix[0][0], matrix[0][1], matrix[0][2], cell_origin_mm[0]],
                [matrix[1][0], matrix[1][1], matrix[1][2], cell_origin_mm[1]],
                [matrix[2][0], matrix[2][1], matrix[2][2], cell_origin_mm[2]],
            ]);
            if let Some(xf) = xf_opt {
                (xf, local_xf)
            } else {
                (Transform::identity(), *parent_xform)
            }
        } else {
            (Transform::identity(), *parent_xform)
        };

        for child in cell.children {
            self.lower_element(&cell_def_id, child, &child_xform)?;
        }

        let seq = self.alloc_seq()?;
        let occ_id = cadmpeg_ir::ids::OccurrenceId::mint(format!("dgn:model:occurrence#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid occurrence id: {e}")))?;
        self.ctx.charge_entities(1, "DGN V7 cell occurrence")?;
        let mut occ = Occurrence::new(occ_id.clone(), cell_def_id, Some(occ_xf));
        occ.name = Some(cell.name.to_owned());
        self.ir.model.occurrences.push(occ);
        if let Some(&parent_idx) = self.def_indices.get(parent_def_id) {
            self.ir.model.product_definitions[parent_idx]
                .occurrences
                .push(occ_id.clone());
        }
        self.assign_layer(
            cell.header.level,
            PresentationItem::Occurrence { occurrence: occ_id },
        )?;
        if let Some(next) = self.summary.lowered_occurrences.checked_add(1) {
            self.summary.lowered_occurrences = next;
        }
        Ok(())
    }

    fn bump_failure(&mut self) {
        if let Some(next) = self.summary.lower_failures.checked_add(1) {
            self.summary.lower_failures = next;
        }
    }
}

fn build_knot_vector(
    num_poles: usize,
    order: usize,
    full_len: usize,
    raw_knots: Option<&[f64]>,
) -> Option<Vec<f64>> {
    if let Some(rk) = raw_knots {
        if rk.len() == full_len {
            if is_non_decreasing(rk) && rk[order.checked_sub(1)?] < rk[num_poles] {
                return Some(rk.to_vec());
            }
            return None;
        }
        if let Some(internal_len) = num_poles.checked_sub(order) {
            if rk.len() == internal_len {
                let first_int = rk.first().copied().unwrap_or(0.5);
                let last_int = rk.last().copied().unwrap_or(0.5);
                let lo = first_int.min(0.0);
                let hi = last_int.max(1.0);
                let mut out = Vec::with_capacity(full_len);
                out.extend(std::iter::repeat_n(lo, order));
                out.extend_from_slice(rk);
                out.extend(std::iter::repeat_n(hi, order));
                if is_non_decreasing(&out) && out[order.checked_sub(1)?] < out[num_poles] {
                    return Some(out);
                }
                return None;
            }
        }
    }
    // Clamped uniform knot vector over [0.0, 1.0].
    let spans = num_poles.checked_sub(order)?.checked_add(1)?;
    let spans_f = u32::try_from(spans).ok().map(f64::from)?;
    let mut out = Vec::with_capacity(full_len);
    out.extend(std::iter::repeat_n(0.0, order));
    for i in 1..spans {
        let i_f = u32::try_from(i).ok().map(f64::from)?;
        out.push(i_f / spans_f);
    }
    out.extend(std::iter::repeat_n(1.0, order));
    if out.len() == full_len {
        Some(out)
    } else {
        None
    }
}

fn is_non_decreasing(knots: &[f64]) -> bool {
    knots
        .windows(2)
        .all(|pair| pair[0].is_finite() && pair[1].is_finite() && pair[0] <= pair[1])
}

/// Evaluates a clamped B-spline (polynomial or rational) at parameter `param` via Cox–de Boor.
fn eval_bspline_point(
    degree: usize,
    knots: &[f64],
    poles: &[[f64; 3]],
    weights: Option<&[f64]>,
    param: f64,
) -> Option<[f64; 3]> {
    let pole_count = poles.len();
    if pole_count == 0
        || degree >= pole_count
        || knots.len() < pole_count.checked_add(degree)?.checked_add(1)?
    {
        return None;
    }
    let last_span_max = pole_count.checked_sub(1)?;
    let span = if param >= knots[pole_count] {
        last_span_max
    } else if param <= knots[degree] {
        degree
    } else {
        let mut idx = degree;
        while idx < last_span_max && param >= knots[idx.checked_add(1)?] {
            idx = idx.checked_add(1)?;
        }
        idx
    };

    let order = degree.checked_add(1)?;
    let mut work = Vec::with_capacity(order);
    for col_idx in 0..order {
        let pole_idx = span.checked_sub(degree)?.checked_add(col_idx)?;
        let pole = poles[pole_idx];
        let weight = weights
            .and_then(|ws| ws.get(pole_idx).copied())
            .unwrap_or(1.0);
        work.push([pole[0] * weight, pole[1] * weight, pole[2] * weight, weight]);
    }
    for level in 1..=degree {
        for col_idx in (level..=degree).rev() {
            let idx_left = span.checked_add(col_idx)?.checked_sub(degree)?;
            let idx_right = span
                .checked_add(1)?
                .checked_add(col_idx)?
                .checked_sub(level)?;
            let denom = knots[idx_right] - knots[idx_left];
            let alpha = if denom.abs() > 1e-15 {
                (param - knots[idx_left]) / denom
            } else {
                0.0
            };
            let prev = work[col_idx.checked_sub(1)?];
            let curr = work[col_idx];
            work[col_idx] = [
                (1.0 - alpha) * prev[0] + alpha * curr[0],
                (1.0 - alpha) * prev[1] + alpha * curr[1],
                (1.0 - alpha) * prev[2] + alpha * curr[2],
                (1.0 - alpha) * prev[3] + alpha * curr[3],
            ];
        }
    }
    let [hx, hy, hz, hw] = work[degree];
    if !hw.is_finite() || hw.abs() <= 1e-15 {
        return None;
    }
    let pt = [hx / hw, hy / hw, hz / hw];
    pt.iter().all(|v| v.is_finite()).then_some(pt)
}

fn validate_planar_simple_polygon(ring: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    if ring.len() < 3 {
        return None;
    }
    // Newell normal.
    let mut n = [0.0_f64; 3];
    let count = ring.len();
    for i in 0..count {
        let next = next_ring_index(i, count);
        let a = ring[i];
        let b = ring[next];
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let n_len = vec_norm(n);
    if !n_len.is_finite() || n_len <= DEGENERATE_LEN_TOL {
        return None;
    }
    let normal = scale_vec(n, 1.0 / n_len);
    let edge0 = sub(ring[1], ring[0]);
    let edge0_proj = sub(edge0, scale_vec(normal, vec_dot(edge0, normal)));
    let u_len = vec_norm(edge0_proj);
    if !u_len.is_finite() || u_len <= DEGENERATE_LEN_TOL {
        return None;
    }
    let u_axis = scale_vec(edge0_proj, 1.0 / u_len);
    let v_axis = vec_cross(normal, u_axis);
    let origin = ring[0];
    let mut pts2d = Vec::with_capacity(count);
    for &p in ring {
        let rel = sub(p, origin);
        if vec_dot(rel, normal).abs() > PLANAR_TOL_MM {
            return None;
        }
        pts2d.push([vec_dot(rel, u_axis), vec_dot(rel, v_axis)]);
    }
    // Reject self-intersecting polygons (skip adjacent edge pairs).
    let last_edge = count.checked_sub(1);
    for i in 0..count {
        let i_next = next_ring_index(i, count);
        for j in i.checked_add(2).unwrap_or(count)..count {
            if i == 0 && last_edge == Some(j) {
                continue;
            }
            let j_next = next_ring_index(j, count);
            if segments_intersect_2d(pts2d[i], pts2d[i_next], pts2d[j], pts2d[j_next]) {
                return None;
            }
        }
    }
    Some((normal, u_axis))
}

fn next_ring_index(idx: usize, count: usize) -> usize {
    idx.checked_add(1).filter(|&next| next < count).unwrap_or(0)
}

fn orient_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn on_segment_2d(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    let eps = SEGMENT_ON_TOL;
    p[0] >= a[0].min(b[0]) - eps
        && p[0] <= a[0].max(b[0]) + eps
        && p[1] >= a[1].min(b[1]) - eps
        && p[1] <= a[1].max(b[1]) + eps
}

fn segments_intersect_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let eps = SEGMENT_ORIENT_TOL;
    let o1 = orient_2d(a, b, c);
    let o2 = orient_2d(a, b, d);
    let o3 = orient_2d(c, d, a);
    let o4 = orient_2d(c, d, b);
    if ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps))
        && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps))
    {
        return true;
    }
    (o1.abs() <= eps && on_segment_2d(a, b, c))
        || (o2.abs() <= eps && on_segment_2d(a, b, d))
        || (o3.abs() <= eps && on_segment_2d(c, d, a))
        || (o4.abs() <= eps && on_segment_2d(c, d, b))
}

fn dedup_consecutive(raw: &[[f64; 3]], tol: f64) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = Vec::with_capacity(raw.len());
    for &p in raw {
        if let Some(&prev) = out.last() {
            if vec_norm(sub(p, prev)) <= tol {
                continue;
            }
        }
        out.push(p);
    }
    out
}

fn orthonormalize_frame(
    x_raw: [f64; 3],
    _y_raw: [f64; 3],
    z_raw: [f64; 3],
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let x_len = vec_norm(x_raw);
    if !x_len.is_finite() || x_len <= MATRIX_DET_TOL {
        return None;
    }
    let x_axis = scale_vec(x_raw, 1.0 / x_len);
    let z_orth = sub(z_raw, scale_vec(x_axis, vec_dot(z_raw, x_axis)));
    let z_len = vec_norm(z_orth);
    if !z_len.is_finite() || z_len <= MATRIX_DET_TOL {
        return None;
    }
    let z_axis = scale_vec(z_orth, 1.0 / z_len);
    let y_axis = vec_cross(z_axis, x_axis);
    Some((x_axis, y_axis, z_axis))
}

fn col(m: [[f64; 3]; 3], c: usize) -> [f64; 3] {
    [m[0][c], m[1][c], m[2][c]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale_vec(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn vec_norm(v: [f64; 3]) -> f64 {
    vec_dot(v, v).sqrt()
}

fn mat3_mul_vec(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn invert_mat3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if !det.is_finite() || det.abs() <= MATRIX_DET_TOL {
        return None;
    }
    let inv_det = 1.0 / det;
    let inv = [
        [
            c00 * inv_det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_det,
        ],
        [
            c01 * inv_det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_det,
        ],
        [
            c02 * inv_det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_det,
        ],
    ];
    inv.iter().flatten().all(|v| v.is_finite()).then_some(inv)
}
