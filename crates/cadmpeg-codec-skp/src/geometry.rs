// SPDX-License-Identifier: Apache-2.0
//! Conversion of [`SkpModel`] planar faces, straight edges, curves, arcs, and
//! display flags into neutral CADIR B-rep topology and carriers.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, EllipseCurve, LineCurve, OrderedMajorRadius, PlaneSurface, PrincipalAxes,
};
use cadmpeg_ir::geometry::{
    derive_reference_direction, CompositeCurveSegment, CompositeCurveSegments,
    CompositeCurveTransition, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, Identity, IdentityKey, LayerId, RegionId, VertexId,
};
use cadmpeg_ir::math::point_plane::PointPlane;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::radial_rings;
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::wire_body::WireBodyIds;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops,
    IncreasingParameterInterval, Loop, LoopBoundary, LoopRing, ParameterInterval, Point, Region,
    Sense, Shell, Vertex,
};
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3};
use cadmpeg_ir::{SourceGeometryRole, SourceObjectAssociation};

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{DefIdx, Definition, DrawFlags, EdgeIdx, FaceIdx, SkpModel, VertexIdx};

/// Exact millimetre length of one international inch.
const MM_PER_INCH: f64 = 25.4;

/// Default CADIR linear tolerance in millimetres.
const DOCUMENT_LINEAR_TOL_MM: f64 = 1.0e-6;

/// `SketchUp` planar modeling tolerance (0.001 in) expressed in millimetres.
const SKP_PLANAR_TOL_MM: f64 = 0.001 * MM_PER_INCH;

/// Minimum acceptable unit-vector norm when normalizing stored normals or axes.
const MIN_NORM: f64 = 1.0e-12;

/// Minimum edge length in millimetres admitted for a straight `LineCurve`.
const MIN_EDGE_LEN_MM: f64 = 1.0e-12;

/// Relative tolerance for recognizing an arc frame as circular.
const CIRCLE_AXIS_REL_TOL: f64 = 1.0e-6;

/// Relative tolerance for checking curve vertices against a stored conic frame.
const CONIC_FIT_REL_TOL: f64 = 1.0e-4;

/// Minimum minor-to-major radius ratio admitted for an analytic ellipse.
const MIN_ELLIPSE_RATIO: f64 = 1.0e-12;

/// Tolerance for classifying an arc angle sweep as zero or a full turn.
const FULL_TURN_ANGLE_TOL: f64 = 1.0e-6;
const ZERO_SWEEP_ANGLE_TOL: f64 = 1.0e-9;

/// Name assigned to the dedicated layer that hides individual faces or edges.
const HIDDEN_LAYER_NAME: &str = "Hidden Geometry";

/// Source attribute name storing non-default edge display flags.
const EDGE_DISPLAY_ATTR: &str = "skp.edge.display";

/// Per-definition emitted body list handed back to document wiring.
#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct DefinitionBodies {
    pub(crate) def_key: u64,
    pub(crate) bodies: Vec<BodyId>,
}

/// Summary of emitted geometry records returned alongside per-definition bodies.
#[derive(Debug, Default)]
pub(crate) struct GeometryOutput {
    #[cfg(test)]
    pub(crate) definition_bodies: Vec<DefinitionBodies>,
    pub(crate) faces: usize,
    pub(crate) edges: usize,
    pub(crate) solids: usize,
    pub(crate) sheets: usize,
    pub(crate) wires: usize,
}

/// Converts every definition's faces, edges, curves, arcs, isolated vertices,
/// and display attributes from `model` into `ir`.
pub(crate) fn emit(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<GeometryOutput, CodecError> {
    let mut out = GeometryOutput::default();
    if ctx.container_only() || !ctx.depth().scope().holds(ArenaClass::Model) {
        return Ok(out);
    }
    let retain_model = true;
    let mut hidden_items: BTreeSet<InstanceTarget<PresentationItem>> = BTreeSet::new();

    let mut state = EmitState {
        retain_model,
        hidden_items: &mut hidden_items,
        losses,
        out: &mut out,
    };

    for (raw_idx, def) in model.definitions.iter().enumerate() {
        let Some(def_idx) = DefIdx::from_usize(raw_idx) else {
            state.losses.push(
                SkpLossCode::GeometryRecordSkipped
                    .note("definition index exceeded u32 range; definition geometry skipped"),
            );
            continue;
        };
        let def_key = ids::definition_key(def_idx, def);
        let bodies = emit_definition(ctx, def_key, def, ir, &mut state)?;
        #[cfg(test)]
        state
            .out
            .definition_bodies
            .push(DefinitionBodies { def_key, bodies });
        #[cfg(not(test))]
        drop(bodies);
    }

    if retain_model && !hidden_items.is_empty() {
        let layer_bytes = u64_from_index(hidden_items.len())
            .checked_mul(64)
            .ok_or_else(|| CodecError::Malformed("hidden layer byte count overflow".to_owned()))?;
        ctx.retain_bytes(layer_bytes, "skp hidden geometry layer")?;
        ctx.charge_entities(1, "skp hidden geometry layer")?;
        ir.model.presentation_layers.push(PresentationLayer {
            description: Some("Individually hidden SketchUp faces and edges".to_owned()),
            visible: Some(false),
            items: hidden_items,
            ..PresentationLayer::new(hidden_layer_id(), HIDDEN_LAYER_NAME.to_owned())
        });
    }

    sort_emitted_arenas(ir);

    Ok(out)
}

fn sort_emitted_arenas(ir: &mut CadIr) {
    ir.geometry
        .bodies
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .regions
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .shells
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .faces
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .loops
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .coedges
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .edges
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .vertices
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .points
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .surfaces
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .curves
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .attributes
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .presentation_layers
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
}

fn hidden_layer_id() -> LayerId {
    LayerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "layer"),
        cadmpeg_ir::identity_key!("hidden"),
    ))
}

fn region_id(def_key: u64, part_key: u64) -> RegionId {
    let key = IdentityKey::encode_key_text(&format!("d{def_key}-p{part_key}"));
    RegionId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "geom", "region"),
        key,
    )
}

struct PreparedEdge {
    start_v: VertexIdx,
    end_v: VertexIdx,
    len_mm: f64,
    dir: Vector3,
}

struct PreparedLoop {
    source_ordinal: u32,
    coedges: Vec<(EdgeIdx, bool)>,
    points_mm: Vec<Point3>,
}

struct PreparedFace {
    face_idx: FaceIdx,
    entity_id: u64,
    plane: PlaneSurface,
    tolerance_mm: Option<f64>,
    loops: Vec<PreparedLoop>,
    classified: bool,
    dropped_inner: bool,
    hidden: bool,
}

struct DisjointSet {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl DisjointSet {
    fn new(ctx: &DecodeContext<'_>, len: usize) -> Result<Self, CodecError> {
        Ok(Self {
            parent: (0..len).collect(),
            rank: ctx.alloc_filled(len, 0u8, "skp geometry dsu ranks")?,
        })
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            let grand = self.parent[self.parent[x]];
            self.parent[x] = grand;
            x = grand;
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        match self.rank[ra].cmp(&self.rank[rb]) {
            std::cmp::Ordering::Less => self.parent[ra] = rb,
            std::cmp::Ordering::Greater => self.parent[rb] = ra,
            std::cmp::Ordering::Equal => {
                self.parent[rb] = ra;
                if let Some(next) = self.rank[ra].checked_add(1) {
                    self.rank[ra] = next;
                }
            }
        }
    }
}

/// Compact CSR adjacency table mapping each edge index to its face uses.
struct EdgeFaceCsr {
    offsets: Vec<usize>,
    entries: Vec<(usize, bool)>,
}

impl EdgeFaceCsr {
    fn build(
        ctx: &DecodeContext<'_>,
        edge_count: usize,
        faces: &[PreparedFace],
    ) -> Result<Self, CodecError> {
        let mut counts = ctx.alloc_filled(edge_count, 0usize, "skp edge-face csr counts")?;
        for face in faces {
            for lp in &face.loops {
                for &(edge_idx, _) in &lp.coedges {
                    counts[edge_idx.index()] += 1;
                }
            }
        }
        let mut offsets = Vec::with_capacity(edge_count + 1);
        let mut total = 0usize;
        for count in counts {
            offsets.push(total);
            total = total
                .checked_add(count)
                .ok_or_else(|| CodecError::Malformed("edge-face adjacency overflow".to_owned()))?;
        }
        offsets.push(total);
        let mut cursor = offsets[..edge_count].to_vec();
        let mut entries = ctx.alloc_filled(total, (0usize, false), "skp edge-face csr entries")?;
        for (fi, face) in faces.iter().enumerate() {
            for lp in &face.loops {
                for &(edge_idx, reversed) in &lp.coedges {
                    let slot = &mut cursor[edge_idx.index()];
                    entries[*slot] = (fi, reversed);
                    *slot += 1;
                }
            }
        }
        Ok(Self { offsets, entries })
    }

    fn uses(&self, edge_idx: usize) -> &[(usize, bool)] {
        let start = self.offsets[edge_idx];
        let end = self.offsets[edge_idx + 1];
        &self.entries[start..end]
    }
}

struct DefEmitter<'a> {
    ctx: &'a DecodeContext<'a>,
    def_key: u64,
    def: &'a Definition,
    vertex_pts: Vec<Option<Point3>>,
    edges: Vec<Option<PreparedEdge>>,
    emitted_vertices: Vec<Option<VertexId>>,
    emitted_edges: Vec<Option<(EdgeId, CurveId)>>,
    used_vertex_ids: HashSet<u64>,
    used_edge_ids: HashSet<u64>,
    used_face_ids: HashSet<u64>,
    used_curve_ids: HashSet<u64>,
    retain_model: bool,
    hidden_items: &'a mut BTreeSet<InstanceTarget<PresentationItem>>,
    losses: &'a mut Vec<LossNote>,
}

type ValidatedLoop = (u32, Vec<(EdgeIdx, bool)>, Vec<Point3>);

impl DefEmitter<'_> {
    fn ensure_vertex(&mut self, v_idx: VertexIdx, ir: &mut CadIr) -> Option<VertexId> {
        let i = v_idx.index();
        if let Some(id) = &self.emitted_vertices[i] {
            return Some(id.clone());
        }
        let pos = self.vertex_pts[i]?;
        let finite = FinitePoint3::new(pos)?;
        let raw = &self.def.vertices[i];
        let key = unique_entity_key(raw.entity_id, raw_idx_tag(i), &mut self.used_vertex_ids);
        let vid = ids::vertex_id(self.def_key, key);
        let pid = ids::point_id(self.def_key, key);
        ir.geometry
            .points
            .push(Point::new(pid.clone(), finite, None));
        ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
        self.emitted_vertices[i] = Some(vid.clone());
        Some(vid)
    }

    fn ensure_edge(
        &mut self,
        e_idx: EdgeIdx,
        ir: &mut CadIr,
        emit_edge_hidden_to_layer: bool,
        out: &mut GeometryOutput,
    ) -> Option<(EdgeId, CurveId)> {
        let i = e_idx.index();
        if let Some(pair) = &self.emitted_edges[i] {
            return Some(pair.clone());
        }
        let edge_geom = self.edges.get(i).and_then(Option::as_ref)?;
        let start_v = edge_geom.start_v;
        let end_v = edge_geom.end_v;
        let len_mm = edge_geom.len_mm;
        let dir = edge_geom.dir;
        let start_id = self.ensure_vertex(start_v, ir)?;
        let end_id = self.ensure_vertex(end_v, ir)?;
        let start_pt = self.vertex_pts[start_v.index()]?;
        let line = LineCurve::try_new(start_pt, dir).ok()?;
        let interval = ParameterInterval::new([0.0, len_mm]).ok()?;
        let raw = &self.def.edges[i];
        let key = unique_entity_key(raw.entity_id, raw_idx_tag(i), &mut self.used_edge_ids);
        self.used_curve_ids.insert(key);
        let eid = ids::edge_id(self.def_key, key);
        let cid = ids::curve_id(self.def_key, key);

        ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(start_id, end_id)),
            ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid.clone(), interval))
        });
        if self.retain_model {
            if emit_edge_hidden_to_layer && raw.flags.is_hidden() {
                self.hidden_items
                    .insert(PresentationItem::Edge { edge: eid.clone() }.into());
            }
            push_edge_display_attribute(self.def_key, key, raw.flags, &eid, ir);
        }
        out.edges += 1;
        let pair = (eid, cid);
        self.emitted_edges[i] = Some(pair.clone());
        Some(pair)
    }
}

fn push_edge_display_attribute(
    def_key: u64,
    edge_key: u64,
    flags: DrawFlags,
    edge_id: &EdgeId,
    ir: &mut CadIr,
) {
    let soft = flags.is_soft();
    let smooth = flags.is_smooth();
    let casts_shadows = flags.casts_shadows();
    // Only record non-default edge flags when soft/smooth is set or casts_shadows is
    // explicitly cleared alongside any other flag bit; zero-initialized default flags
    // omit the attribute to keep memory lean.
    let explicit_no_shadow = !casts_shadows && flags.bits() != 0;
    if !soft && !smooth && !explicit_no_shadow {
        return;
    }
    let scope = format!("edge-d{def_key}");
    ir.model.attributes.push(SourceAttribute {
        values: vec![
            Some(AttributeValue::Boolean(soft)),
            Some(AttributeValue::Boolean(smooth)),
            Some(AttributeValue::Boolean(casts_shadows)),
        ],
        ..SourceAttribute::new(
            ids::attribute_id(&scope, edge_key, "display"),
            AttributeTarget::Edge(edge_id.clone()).into(),
            EDGE_DISPLAY_ATTR.to_owned(),
        )
    });
}

fn raw_idx_tag(index: usize) -> u64 {
    0x8000_0000_0000_0000_u64 | u64_from_index(index)
}

fn unique_entity_key(entity_id: u64, fallback: u64, seen: &mut HashSet<u64>) -> u64 {
    if entity_id != 0 && seen.insert(entity_id) {
        return entity_id;
    }
    let mut candidate = fallback;
    while !seen.insert(candidate) {
        candidate = candidate.checked_add(1).unwrap_or(0);
    }
    candidate
}

struct EmitState<'a> {
    retain_model: bool,
    hidden_items: &'a mut BTreeSet<InstanceTarget<PresentationItem>>,
    losses: &'a mut Vec<LossNote>,
    out: &'a mut GeometryOutput,
}

fn emit_definition(
    ctx: &DecodeContext<'_>,
    def_key: u64,
    def: &Definition,
    ir: &mut CadIr,
    state: &mut EmitState<'_>,
) -> Result<Vec<BodyId>, CodecError> {
    let retain_model = state.retain_model;
    let hidden_items = &mut *state.hidden_items;
    let losses = &mut *state.losses;
    let out = &mut *state.out;
    let mut vertex_pts = Vec::with_capacity(def.vertices.len());
    for (vi, v) in def.vertices.iter().enumerate() {
        let scaled = [
            v.pos[0] * MM_PER_INCH,
            v.pos[1] * MM_PER_INCH,
            v.pos[2] * MM_PER_INCH,
        ];
        if scaled.iter().all(|c| c.is_finite()) {
            vertex_pts.push(Some(Point3::new(scaled[0], scaled[1], scaled[2])));
        } else {
            vertex_pts.push(None);
            losses.push(SkpLossCode::GeometryVertexInvalid.note(format!(
                "non-finite vertex coordinates skipped in definition {def_key} index {vi}"
            )));
        }
    }

    let mut edges = Vec::with_capacity(def.edges.len());
    for (ei, e) in def.edges.iter().enumerate() {
        let Some(p0) = vertex_pts.get(e.start.index()).and_then(|p| *p) else {
            edges.push(None);
            losses.push(SkpLossCode::GeometryEdgeDropped.note(format!(
                "edge {} in definition {def_key} references missing start vertex",
                e.entity_id
            )));
            continue;
        };
        let Some(p1) = vertex_pts.get(e.end.index()).and_then(|p| *p) else {
            edges.push(None);
            losses.push(SkpLossCode::GeometryEdgeDropped.note(format!(
                "edge {} in definition {def_key} references missing end vertex",
                e.entity_id
            )));
            continue;
        };
        if e.start == e.end {
            edges.push(None);
            losses.push(SkpLossCode::GeometryZeroLengthEdge.note(format!(
                "self-loop edge {} (index {ei}) in definition {def_key} skipped",
                e.entity_id
            )));
            continue;
        }
        let delta = p1.vector_from(p0);
        let len_mm = delta.norm();
        if !len_mm.is_finite() || len_mm <= MIN_EDGE_LEN_MM {
            edges.push(None);
            losses.push(SkpLossCode::GeometryZeroLengthEdge.note(format!(
                "zero-length edge {} (index {ei}) in definition {def_key} skipped",
                e.entity_id
            )));
            continue;
        }
        let Some(dir) = delta.unit() else {
            edges.push(None);
            losses.push(SkpLossCode::GeometryZeroLengthEdge.note(format!(
                "degenerate edge direction {} in definition {def_key} skipped",
                e.entity_id
            )));
            continue;
        };
        edges.push(Some(PreparedEdge {
            start_v: e.start,
            end_v: e.end,
            len_mm,
            dir,
        }));
    }

    let mut prepared_faces = Vec::with_capacity(def.faces.len());
    for (fi, face) in def.faces.iter().enumerate() {
        let Some(face_idx) = FaceIdx::from_usize(fi) else {
            losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
                "face index {fi} in definition {def_key} exceeded u32 range"
            )));
            continue;
        };
        if let Some(pf) = prepare_face(def_key, face_idx, face, def, &vertex_pts, &edges, losses) {
            prepared_faces.push(pf);
        }
    }

    let edge_entities = u64_from_index(def.edges.len())
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("edge entity estimate overflow".to_owned()))?;
    let face_entities = u64_from_index(prepared_faces.len())
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("face entity estimate overflow".to_owned()))?;
    let est_entities = u64_from_index(def.vertices.len())
        .checked_add(edge_entities)
        .and_then(|n| n.checked_add(face_entities))
        .ok_or_else(|| CodecError::Malformed("geometry entity estimate overflow".to_owned()))?;
    let est_bytes = est_entities
        .checked_mul(160)
        .ok_or_else(|| CodecError::Malformed("geometry byte estimate overflow".to_owned()))?;
    ctx.charge_entities(est_entities, "skp definition geometry")?;
    ctx.retain_bytes(est_bytes, "skp definition geometry")?;

    let csr = EdgeFaceCsr::build(ctx, def.edges.len(), &prepared_faces)?;
    let mut dsu = DisjointSet::new(ctx, prepared_faces.len())?;
    for ei in 0..def.edges.len() {
        let uses = csr.uses(ei);
        if uses.len() >= 2 {
            let first = uses[0].0;
            for &(other, _) in &uses[1..] {
                dsu.union(first, other);
            }
        }
    }

    let mut comp_map: HashMap<usize, Vec<usize>> = HashMap::new();
    for fi in 0..prepared_faces.len() {
        comp_map.entry(dsu.find(fi)).or_default().push(fi);
    }
    let mut components: Vec<(u64, Vec<usize>)> = comp_map
        .into_values()
        .map(|indices| {
            let part_key = indices
                .iter()
                .map(|&fi| prepared_faces[fi].entity_id)
                .min()
                .unwrap_or(0);
            (part_key, indices)
        })
        .collect();
    components.sort_by_key(|(part_key, _)| *part_key);

    let mut emitter = DefEmitter {
        ctx,
        def_key,
        def,
        vertex_pts,
        edges,
        emitted_vertices: vec![None; def.vertices.len()],
        emitted_edges: vec![None; def.edges.len()],
        used_vertex_ids: HashSet::with_capacity(def.vertices.len()),
        used_edge_ids: HashSet::with_capacity(def.edges.len()),
        used_face_ids: HashSet::with_capacity(prepared_faces.len()),
        used_curve_ids: HashSet::with_capacity(def.edges.len() + def.curves.len()),
        retain_model,
        hidden_items,
        losses,
    };
    let attrs_start = ir.model.attributes.len();

    let mut emitted_bodies = Vec::new();
    let mut comp_seen_edges = HashSet::new();
    let mut used_body_keys = HashSet::new();

    for (raw_part_key, face_indices) in components {
        comp_seen_edges.clear();
        let mut is_closed_manifold = true;
        let mut any_dropped_inner = false;
        let mut all_hidden = true;
        for &fi in &face_indices {
            let pf = &prepared_faces[fi];
            any_dropped_inner |= pf.dropped_inner;
            all_hidden &= pf.hidden;
            for lp in &pf.loops {
                for &(e_idx, _) in &lp.coedges {
                    if comp_seen_edges.insert(e_idx.index()) {
                        let uses = csr.uses(e_idx.index());
                        if uses.len() != 2 || uses[0].1 == uses[1].1 {
                            is_closed_manifold = false;
                        }
                    }
                }
            }
        }

        let mut flip_solid = false;
        let mut kind = BodyKind::Sheet;
        if is_closed_manifold && !any_dropped_inner {
            let mut vol = ShellVolume::default();
            let mut ok = true;
            for &fi in &face_indices {
                let pf = &prepared_faces[fi];
                let rings: Vec<&[Point3]> =
                    pf.loops.iter().map(|lp| lp.points_mm.as_slice()).collect();
                if vol.add_face(&rings, None).is_none() {
                    ok = false;
                    break;
                }
            }
            if ok {
                if let Some(signed_vol) = vol.signed() {
                    kind = BodyKind::Solid;
                    if signed_vol < 0.0 {
                        flip_solid = true;
                        emitter
                            .losses
                            .push(SkpLossCode::GeometrySolidInverted.note(format!(
                                "closed manifold component {raw_part_key} in definition {def_key} \
                                 had negative signed volume and was inverted outward"
                            )));
                    }
                }
            }
        }

        let part_key = unique_entity_key(
            raw_part_key,
            raw_idx_tag(face_indices[0]),
            &mut used_body_keys,
        );
        let b_id = ids::body_id(def_key, part_key);
        let r_id = region_id(def_key, part_key);
        let s_id = ids::shell_id(def_key, part_key);

        ir.geometry.bodies.push(Body {
            visible: all_hidden.then_some(false),
            ..Body::new(b_id.clone(), kind)
        });
        ir.geometry
            .regions
            .push(Region::new(r_id.clone(), b_id.clone(), vec![s_id.clone()]));
        ir.geometry.shells.push(Shell::new(s_id.clone(), r_id));

        match kind {
            BodyKind::Solid => out.solids += 1,
            BodyKind::Sheet => out.sheets += 1,
            BodyKind::Wire => out.wires += 1,
            BodyKind::General => {}
        }

        let mut comp_coedges: Vec<Coedge> = Vec::new();
        for &fi in &face_indices {
            let pf = &prepared_faces[fi];
            let face_key = unique_entity_key(
                pf.entity_id,
                raw_idx_tag(pf.face_idx.index()),
                &mut emitter.used_face_ids,
            );
            let f_id = ids::face_id(def_key, face_key);
            let surf_id = ids::surface_id(def_key, face_key);

            ir.geometry.surfaces.push(Surface::new(
                surf_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(pf.plane)),
            ));

            let mut loop_ids = Vec::with_capacity(pf.loops.len());
            for lp in &pf.loops {
                let l_id = ids::loop_id(def_key, face_key, lp.source_ordinal);
                let n_co = lp.coedges.len();
                let mut ring_coedge_ids: Vec<CoedgeId> = Vec::with_capacity(n_co);
                for co_ord in 0..n_co {
                    let (e_idx, raw_rev) = if flip_solid {
                        lp.coedges[n_co - 1 - co_ord]
                    } else {
                        lp.coedges[co_ord]
                    };
                    let Some((e_id, _)) = emitter.ensure_edge(e_idx, ir, !all_hidden, out) else {
                        continue;
                    };
                    let ord_u32 = u32::try_from(co_ord).map_err(|_| {
                        CodecError::Malformed("coedge ordinal exceeds u32 range".to_owned())
                    })?;
                    let c_id = ids::coedge_id(def_key, face_key, lp.source_ordinal, ord_u32);
                    let reversed = if flip_solid { !raw_rev } else { raw_rev };
                    let sense = if reversed {
                        Sense::Reversed
                    } else {
                        Sense::Forward
                    };
                    comp_coedges.push(Coedge::new(
                        c_id.clone(),
                        l_id.clone(),
                        e_id,
                        c_id.clone(),
                        sense,
                    ));
                    ring_coedge_ids.push(c_id);
                }
                if let Ok(ring) = LoopRing::new(ring_coedge_ids, Vec::new()) {
                    ir.geometry.loops.push(Loop {
                        id: l_id.clone(),
                        face: f_id.clone(),
                        boundary: LoopBoundary::Ring(ring),
                    });
                    loop_ids.push(l_id);
                }
            }

            let face_loops = if pf.classified && !loop_ids.is_empty() {
                let outer = loop_ids.remove(0);
                FaceLoops::classified(outer, loop_ids)
            } else {
                FaceLoops::unspecified(loop_ids)
            };
            let sense = if flip_solid {
                Sense::Reversed
            } else {
                Sense::Forward
            };
            let tolerance = pf.tolerance_mm.and_then(PositiveLength::new);
            ir.geometry.faces.push(Face {
                tolerance,
                ..Face::new(f_id.clone(), s_id.clone(), surf_id, sense, face_loops)
            });
            if emitter.retain_model && !all_hidden && pf.hidden {
                emitter
                    .hidden_items
                    .insert(PresentationItem::Face { face: f_id }.into());
            }
            out.faces += 1;
        }

        radial_rings::link(&mut comp_coedges);
        ir.geometry.coedges.extend(comp_coedges);
        emitted_bodies.push(b_id);
    }

    // Loose edges (no emitted face uses them) grouped by curve or ungrouped per definition.
    let mut curve_loose_edges: HashMap<u32, Vec<EdgeIdx>> = HashMap::new();
    let mut ungrouped_loose_edges: Vec<EdgeIdx> = Vec::new();
    for (ei, raw_edge) in def.edges.iter().enumerate() {
        if emitter.edges[ei].is_none() || !csr.uses(ei).is_empty() {
            continue;
        }
        let Some(e_idx) = EdgeIdx::from_usize(ei) else {
            continue;
        };
        if let Some(c_idx) = raw_edge.curve {
            curve_loose_edges.entry(c_idx.0).or_default().push(e_idx);
        } else {
            ungrouped_loose_edges.push(e_idx);
        }
    }

    let mut loose_groups: Vec<(u64, Vec<EdgeIdx>)> = Vec::new();
    for (_, group) in curve_loose_edges {
        if !group.is_empty() {
            let min_eid = group
                .iter()
                .map(|idx| def.edges[idx.index()].entity_id)
                .min()
                .unwrap_or(0);
            loose_groups.push((min_eid, group));
        }
    }
    if !ungrouped_loose_edges.is_empty() {
        let min_eid = ungrouped_loose_edges
            .iter()
            .map(|idx| def.edges[idx.index()].entity_id)
            .min()
            .unwrap_or(0);
        loose_groups.push((min_eid, ungrouped_loose_edges));
    }
    loose_groups.sort_by_key(|(key, _)| *key);

    for (raw_part_key, group) in loose_groups {
        let all_hidden = group
            .iter()
            .all(|idx| def.edges[idx.index()].flags.is_hidden());
        let mut wire_edge_ids = Vec::with_capacity(group.len());
        for e_idx in &group {
            if let Some((e_id, _)) = emitter.ensure_edge(*e_idx, ir, !all_hidden, out) {
                wire_edge_ids.push(e_id);
            }
        }
        if wire_edge_ids.is_empty() {
            continue;
        }
        let part_key = unique_entity_key(
            raw_part_key,
            raw_idx_tag(group[0].index()),
            &mut used_body_keys,
        );
        let b_id = ids::body_id(def_key, part_key);
        let r_id = region_id(def_key, part_key);
        let s_id = ids::shell_id(def_key, part_key);
        if let Some(body) = ir.geometry.push_wire_body(
            WireBodyIds {
                body: b_id.clone(),
                region: r_id,
                shell: s_id,
            },
            wire_edge_ids,
            Vec::new(),
        ) {
            if all_hidden {
                body.visible = Some(false);
            }
            emitted_bodies.push(b_id);
            out.wires += 1;
        }
    }

    // Isolated vertices referenced by no emitted edge.
    let mut free_vertex_ids = Vec::new();
    let mut min_free_eid: Option<u64> = None;
    let mut first_free_idx = 0usize;
    for (vi, raw_v) in def.vertices.iter().enumerate() {
        if emitter.emitted_vertices[vi].is_some() || emitter.vertex_pts[vi].is_none() {
            continue;
        }
        let Some(v_idx) = VertexIdx::from_usize(vi) else {
            continue;
        };
        if let Some(v_id) = emitter.ensure_vertex(v_idx, ir) {
            if min_free_eid.is_none() {
                first_free_idx = vi;
            }
            min_free_eid = Some(min_free_eid.map_or(raw_v.entity_id, |m| m.min(raw_v.entity_id)));
            free_vertex_ids.push(v_id);
        }
    }
    if let Some(raw_part_key) = min_free_eid {
        let part_key = unique_entity_key(
            raw_part_key,
            raw_idx_tag(first_free_idx),
            &mut used_body_keys,
        );
        let b_id = ids::body_id(def_key, part_key);
        let r_id = region_id(def_key, part_key);
        let s_id = ids::shell_id(def_key, part_key);
        if ir
            .geometry
            .push_wire_body(
                WireBodyIds {
                    body: b_id.clone(),
                    region: r_id,
                    shell: s_id,
                },
                Vec::new(),
                free_vertex_ids,
            )
            .is_some()
        {
            emitted_bodies.push(b_id);
            out.wires += 1;
        }
    }

    // Support carriers for true arcs/circles and grouped polyline curves.
    let support_start = ir.geometry.curves.len();
    emit_support_curves(&mut emitter, ir);
    let support_added = ir
        .geometry
        .curves
        .len()
        .checked_sub(support_start)
        .ok_or_else(|| CodecError::Malformed("support curve count underflow".to_owned()))?;
    if support_added > 0 {
        let count = u64_from_index(support_added);
        let bytes = count
            .checked_mul(160)
            .ok_or_else(|| CodecError::Malformed("support curve byte count overflow".to_owned()))?;
        emitter.ctx.charge_entities(count, "skp support curves")?;
        emitter.ctx.retain_bytes(bytes, "skp support curves")?;
    }
    let attrs_added = ir
        .model
        .attributes
        .len()
        .checked_sub(attrs_start)
        .ok_or_else(|| CodecError::Malformed("edge attribute count underflow".to_owned()))?;
    if attrs_added > 0 {
        let count = u64_from_index(attrs_added);
        let bytes = count.checked_mul(96).ok_or_else(|| {
            CodecError::Malformed("edge attribute byte count overflow".to_owned())
        })?;
        emitter
            .ctx
            .charge_entities(count, "skp edge display attributes")?;
        emitter
            .ctx
            .retain_bytes(bytes, "skp edge display attributes")?;
    }

    Ok(emitted_bodies)
}

fn prepare_face(
    def_key: u64,
    face_idx: FaceIdx,
    face: &crate::model::Face,
    def: &Definition,
    vertex_pts: &[Option<Point3>],
    edges: &[Option<PreparedEdge>],
    losses: &mut Vec<LossNote>,
) -> Option<PreparedFace> {
    let raw_loops = face.loops.slice(&def.loops);
    if raw_loops.is_empty() {
        losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
            "face {} in definition {def_key} has no boundary loops",
            face.entity_id
        )));
        return None;
    }

    let mut valid_loops: Vec<ValidatedLoop> = Vec::with_capacity(raw_loops.len());
    let mut dropped_inner = false;

    for (ord, raw_loop) in raw_loops.iter().enumerate() {
        let Ok(ord_u32) = u32::try_from(ord) else {
            losses.push(SkpLossCode::GeometryLoopDropped.note(format!(
                "face {} in definition {def_key} loop ordinal {ord} exceeded u32 range",
                face.entity_id
            )));
            dropped_inner = true;
            continue;
        };
        let uses = raw_loop.edge_uses.slice(&def.edge_uses);
        match validate_loop(uses, def, vertex_pts, edges) {
            Ok((coedges, points_mm)) => valid_loops.push((ord_u32, coedges, points_mm)),
            Err(reason) => {
                if ord == 0 {
                    losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
                        "face {} in definition {def_key} outer loop invalid: {reason}",
                        face.entity_id
                    )));
                    return None;
                }
                dropped_inner = true;
                losses.push(SkpLossCode::GeometryLoopDropped.note(format!(
                    "face {} in definition {def_key} inner loop {ord} dropped: {reason}",
                    face.entity_id
                )));
            }
        }
    }

    let outer_pts = &valid_loops[0].2;
    let stored_n = Vector3::new(face.plane[0], face.plane[1], face.plane[2]);
    let stored_d_in = face.plane[3];
    let mut derived_plane = false;
    let normal =
        if stored_n.norm().is_finite() && stored_n.norm() > MIN_NORM && stored_d_in.is_finite() {
            stored_n.unit()?
        } else if let Some(fitted) = PointPlane::through(outer_pts) {
            derived_plane = true;
            losses.push(SkpLossCode::GeometryPlaneDerived.note(format!(
            "face {} in definition {def_key} had degenerate stored plane; derived from vertices",
            face.entity_id
        )));
            fitted.normal
        } else {
            losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
                "face {} in definition {def_key} has degenerate plane and collinear vertices",
                face.entity_id
            )));
            return None;
        };

    let centroid = mean_point(outer_pts)?;
    let (origin_mm, max_err_mm, flipped_d) = if derived_plane {
        let gap = outer_pts
            .iter()
            .map(|p| p.vector_from(centroid).dot(normal).abs())
            .fold(0.0_f64, f64::max);
        (centroid, gap, false)
    } else {
        let d_mm = stored_d_in * MM_PER_INCH;
        let max_plus = valid_loops
            .iter()
            .flat_map(|(_, _, pts)| pts.iter())
            .map(|p| (normal.dot(Vector3::new(p.x, p.y, p.z)) + d_mm).abs())
            .fold(0.0_f64, f64::max);
        let max_minus = valid_loops
            .iter()
            .flat_map(|(_, _, pts)| pts.iter())
            .map(|p| (normal.dot(Vector3::new(p.x, p.y, p.z)) - d_mm).abs())
            .fold(0.0_f64, f64::max);
        let flipped = max_plus > SKP_PLANAR_TOL_MM && max_minus <= SKP_PLANAR_TOL_MM;
        let effective_err = if flipped { max_minus } else { max_plus };
        let origin = if max_plus > SKP_PLANAR_TOL_MM {
            centroid
        } else {
            let signed_dist = normal.dot(Vector3::new(centroid.x, centroid.y, centroid.z)) + d_mm;
            centroid.translated(normal, -signed_dist)
        };
        (origin, effective_err, flipped)
    };

    if flipped_d || max_err_mm > SKP_PLANAR_TOL_MM {
        losses.push(SkpLossCode::GeometryFaceOffPlane.note(format!(
            "face {} in definition {def_key} deviates from stored plane by {max_err_mm:.6} mm",
            face.entity_id
        )));
    }
    let tolerance_mm =
        (max_err_mm > DOCUMENT_LINEAR_TOL_MM && max_err_mm.is_finite()).then_some(max_err_mm);

    let u_axis = derive_reference_direction(normal);
    let plane = PlaneSurface::try_new(origin_mm, normal, u_axis).ok()?;

    let mut loops = Vec::with_capacity(valid_loops.len());
    let mut classified = true;
    for (idx, (source_ordinal, coedges, points_mm)) in valid_loops.into_iter().enumerate() {
        let signed_area = polygon_signed_area(&points_mm, normal);
        if idx == 0 {
            if signed_area <= 0.0 {
                classified = false;
            }
        } else if signed_area >= 0.0 {
            classified = false;
        }
        loops.push(PreparedLoop {
            source_ordinal,
            coedges,
            points_mm,
        });
    }
    if !classified {
        losses.push(SkpLossCode::GeometryLoopUnclassified.note(format!(
            "face {} in definition {def_key} loop winding did not match outer-CCW/inner-CW",
            face.entity_id
        )));
    }

    Some(PreparedFace {
        face_idx,
        entity_id: face.entity_id,
        plane,
        tolerance_mm,
        loops,
        classified,
        dropped_inner,
        hidden: face.flags.is_hidden(),
    })
}

type LoopBuild = (Vec<(EdgeIdx, bool)>, Vec<Point3>);

fn validate_loop(
    uses: &[crate::model::EdgeUse],
    def: &Definition,
    vertex_pts: &[Option<Point3>],
    edges: &[Option<PreparedEdge>],
) -> Result<LoopBuild, &'static str> {
    if uses.is_empty() {
        return Err("empty loop");
    }
    let mut coedges = Vec::with_capacity(uses.len());
    let mut points = Vec::with_capacity(uses.len());
    let mut first_start: Option<VertexIdx> = None;
    let mut prev_end: Option<VertexIdx> = None;
    for use_ in uses {
        let Some(Some(edge)) = edges.get(use_.edge.index()) else {
            if let Some(raw) = def.edges.get(use_.edge.index()) {
                if raw.start == raw.end {
                    continue;
                }
            }
            return Err("loop references invalid or zero-length edge");
        };
        let (sv, ev) = if use_.reversed {
            (edge.end_v, edge.start_v)
        } else {
            (edge.start_v, edge.end_v)
        };
        let Some(Some(pt)) = vertex_pts.get(sv.index()) else {
            return Err("loop references invalid vertex");
        };
        if let Some(expected) = prev_end {
            if sv != expected {
                return Err("loop has an open joint");
            }
        } else {
            first_start = Some(sv);
        }
        prev_end = Some(ev);
        coedges.push((use_.edge, use_.reversed));
        points.push(*pt);
    }
    if coedges.len() < 3 {
        return Err("loop has fewer than three edges");
    }
    if first_start != prev_end {
        return Err("loop does not close");
    }
    Ok((coedges, points))
}

fn mean_point(points: &[Point3]) -> Option<Point3> {
    let count = f64_from_index(points.len()).filter(|c| *c > 0.0)?;
    let inv = 1.0 / count;
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut sz = 0.0;
    for p in points {
        sx += p.x;
        sy += p.y;
        sz += p.z;
    }
    let pt = Point3::new(sx * inv, sy * inv, sz * inv);
    (pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()).then_some(pt)
}

fn polygon_signed_area(points: &[Point3], normal: Vector3) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let origin = points[0];
    let mut acc = Vector3::new(0.0, 0.0, 0.0);
    for pair in points[1..].windows(2) {
        let u = pair[0].vector_from(origin);
        let v = pair[1].vector_from(origin);
        acc = acc + u.cross(v);
    }
    0.5 * acc.dot(normal)
}

fn emit_support_curves(emitter: &mut DefEmitter<'_>, ir: &mut CadIr) {
    let def_key = emitter.def_key;
    for (ci, skp_curve) in emitter.def.curves.iter().enumerate() {
        let raw_edges = skp_curve.edges.slice(&emitter.def.curve_edges);
        if raw_edges.is_empty() {
            continue;
        }
        let ordered = order_curve_edges(raw_edges, &emitter.edges);
        let key = unique_entity_key(
            skp_curve.entity_id,
            raw_idx_tag(ci),
            &mut emitter.used_curve_ids,
        );
        let c_id = ids::curve_id(def_key, key);
        let Some(object_id) = NonBlankString::new(format!("d{def_key}-c{}", skp_curve.entity_id))
        else {
            continue;
        };
        let assoc = SourceObjectAssociation {
            geometry_role: Some(SourceGeometryRole::Support),
            ..SourceObjectAssociation::new(cadmpeg_ir::codec_id!("skp"), object_id)
        };

        if let Some(arc) = skp_curve.arc {
            match build_arc_curve(&arc, raw_edges, &emitter.vertex_pts, &emitter.edges) {
                Some((geom, range)) => {
                    ir.geometry.curves.push(Curve {
                        parameter_range: Some(range),
                        source_object: Some(assoc),
                        ..Curve::new(c_id, CurveGeometry::Solved(geom))
                    });
                    continue;
                }
                None => {
                    emitter
                        .losses
                        .push(SkpLossCode::GeometryArcFrameMismatch.note(format!(
                        "arc curve {} in definition {def_key} did not match vertices or frame; \
                         retained as composite polyline",
                        skp_curve.entity_id
                    )));
                }
            }
        }

        emit_composite_polyline(c_id, assoc, &ordered, emitter, ir);
    }
}

/// Orders curve member edges into connected chains with forward/reverse flags.
fn order_curve_edges(
    edges_in: &[EdgeIdx],
    prepared: &[Option<PreparedEdge>],
) -> Vec<(EdgeIdx, bool, bool)> {
    let valid: Vec<EdgeIdx> = edges_in
        .iter()
        .copied()
        .filter(|e| prepared.get(e.index()).and_then(Option::as_ref).is_some())
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }
    let mut adj: HashMap<VertexIdx, Vec<usize>> = HashMap::new();
    for (local, e_idx) in valid.iter().enumerate() {
        if let Some(e) = &prepared[e_idx.index()] {
            adj.entry(e.start_v).or_default().push(local);
            adj.entry(e.end_v).or_default().push(local);
        }
    }
    let mut visited = vec![false; valid.len()];
    let mut out = Vec::with_capacity(valid.len());
    for start_local in 0..valid.len() {
        if visited[start_local] {
            continue;
        }
        // Prefer starting at a degree-1 endpoint so open chains walk end to end.
        let mut seed = start_local;
        if let Some(e) = &prepared[valid[start_local].index()] {
            let deg_s = adj.get(&e.start_v).map_or(0, Vec::len);
            let deg_e = adj.get(&e.end_v).map_or(0, Vec::len);
            if deg_s > 1 && deg_e > 1 {
                if let Some((cand, _)) = valid.iter().enumerate().find(|(l, idx)| {
                    !visited[*l]
                        && prepared[idx.index()].as_ref().is_some_and(|pe| {
                            adj.get(&pe.start_v).map_or(0, Vec::len) == 1
                                || adj.get(&pe.end_v).map_or(0, Vec::len) == 1
                        })
                }) {
                    seed = cand;
                }
            }
        }
        visited[seed] = true;
        let Some(first_e) = prepared[valid[seed].index()].as_ref() else {
            continue;
        };
        let start_rev = adj.get(&first_e.end_v).map_or(0, Vec::len) == 1
            && adj.get(&first_e.start_v).map_or(0, Vec::len) > 1;
        let mut cur_end = if start_rev {
            first_e.start_v
        } else {
            first_e.end_v
        };
        out.push((valid[seed], !start_rev, true));
        loop {
            let next_opt = adj
                .get(&cur_end)
                .and_then(|list| list.iter().copied().find(|&l| !visited[l]));
            let Some(next_l) = next_opt else {
                break;
            };
            visited[next_l] = true;
            let Some(ne) = prepared[valid[next_l].index()].as_ref() else {
                break;
            };
            let same_sense = ne.start_v == cur_end;
            cur_end = if same_sense { ne.end_v } else { ne.start_v };
            out.push((valid[next_l], same_sense, true));
        }
        if let Some(last) = out.last_mut() {
            last.2 = false;
        }
    }
    out
}

fn emit_composite_polyline(
    curve_id: CurveId,
    assoc: SourceObjectAssociation,
    ordered: &[(EdgeIdx, bool, bool)],
    emitter: &DefEmitter<'_>,
    ir: &mut CadIr,
) {
    let mut segments = Vec::with_capacity(ordered.len());
    let mut total_len = 0.0_f64;
    let mut all_continuous = true;
    for (idx, &(e_idx, same_sense, cont_next)) in ordered.iter().enumerate() {
        let Some((_, line_cid)) = &emitter.emitted_edges[e_idx.index()] else {
            continue;
        };
        let Some(pe) = &emitter.edges[e_idx.index()] else {
            continue;
        };
        total_len += pe.len_mm;
        let is_last = idx + 1 == ordered.len();
        let transition = if cont_next || is_last {
            CompositeCurveTransition::Continuous
        } else {
            all_continuous = false;
            CompositeCurveTransition::Discontinuous
        };
        segments.push(CompositeCurveSegment {
            curve: line_cid.clone(),
            same_sense,
            transition,
        });
    }
    let Ok(segments) = CompositeCurveSegments::try_from(segments) else {
        return;
    };
    let parameter_range = all_continuous
        .then(|| IncreasingParameterInterval::new([0.0, total_len]))
        .flatten();
    ir.geometry.curves.push(Curve {
        parameter_range,
        source_object: Some(assoc),
        ..Curve::new(
            curve_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments,
                self_intersect: None,
            }),
        )
    });
}

fn build_arc_curve(
    arc: &crate::model::ArcParams,
    raw_edges: &[EdgeIdx],
    vertex_pts: &[Option<Point3>],
    edges: &[Option<PreparedEdge>],
) -> Option<(SolvedCurveGeometry, IncreasingParameterInterval)> {
    let center_in = Point3::new(arc.center[0], arc.center[1], arc.center[2]);
    let raw_x_in = Vector3::new(arc.x_axis[0], arc.x_axis[1], arc.x_axis[2]);
    let raw_y_in = Vector3::new(arc.y_axis[0], arc.y_axis[1], arc.y_axis[2]);
    let n_in = Vector3::new(arc.normal[0], arc.normal[1], arc.normal[2]);
    if ![
        center_in.x,
        center_in.y,
        center_in.z,
        raw_x_in.x,
        raw_x_in.y,
        raw_x_in.z,
        raw_y_in.x,
        raw_y_in.y,
        raw_y_in.z,
        n_in.x,
        n_in.y,
        n_in.z,
        arc.radius,
        arc.start_angle,
        arc.end_angle,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }

    let raw_x_len = raw_x_in.norm();
    let raw_y_len = raw_y_in.norm();
    if raw_x_len <= MIN_NORM || raw_y_len <= MIN_NORM {
        return None;
    }
    // Readers may store either scaled conjugate axes (|x| = rx, |y| = ry) or
    // unit axes paired with `radius` and optional `minor_radius`.
    let (x_in, y_in) = if (raw_x_len - 1.0).abs() <= CIRCLE_AXIS_REL_TOL
        && (raw_y_len - 1.0).abs() <= CIRCLE_AXIS_REL_TOL
        && arc.radius > MIN_NORM
    {
        let ry = arc
            .minor_radius
            .filter(|r| r.is_finite() && *r > MIN_NORM)
            .unwrap_or(arc.radius);
        (raw_x_in.scale(arc.radius), raw_y_in.scale(ry))
    } else {
        (raw_x_in, raw_y_in)
    };
    let x_len_in = x_in.norm();
    let y_len_in = y_in.norm();
    let max_axis_in = x_len_in.max(y_len_in);
    let fit_tol_in = CONIC_FIT_REL_TOL * max_axis_in.max(1.0);

    let is_circle = arc.radius > MIN_NORM
        && (x_len_in - arc.radius).abs() <= CIRCLE_AXIS_REL_TOL * arc.radius
        && (y_len_in - arc.radius).abs() <= CIRCLE_AXIS_REL_TOL * arc.radius
        && x_in.dot(y_in).abs() <= CIRCLE_AXIS_REL_TOL * arc.radius * arc.radius;

    // Collect vertex positions in inches and detect whether the curve forms a closed cycle.
    let mut deg: HashMap<VertexIdx, usize> = HashMap::new();
    let mut v_seen = HashSet::new();
    let mut pts_in = Vec::new();
    for e_idx in raw_edges {
        let Some(Some(pe)) = edges.get(e_idx.index()) else {
            continue;
        };
        *deg.entry(pe.start_v).or_insert(0) += 1;
        *deg.entry(pe.end_v).or_insert(0) += 1;
        for vid in [pe.start_v, pe.end_v] {
            if v_seen.insert(vid) {
                let p_mm = vertex_pts.get(vid.index()).and_then(|p| *p)?;
                pts_in.push(Point3::new(
                    p_mm.x / MM_PER_INCH,
                    p_mm.y / MM_PER_INCH,
                    p_mm.z / MM_PER_INCH,
                ));
            }
        }
    }
    if pts_in.is_empty() {
        return None;
    }
    let is_closed_cycle = !deg.is_empty() && deg.values().all(|&d| d == 2);

    let sweep = arc.end_angle - arc.start_angle;
    let is_full_turn = (sweep.abs() < ZERO_SWEEP_ANGLE_TOL && is_closed_cycle)
        || (sweep.abs() - TAU).abs() < FULL_TURN_ANGLE_TOL;

    let center_mm = FinitePoint3::new(Point3::new(
        center_in.x * MM_PER_INCH,
        center_in.y * MM_PER_INCH,
        center_in.z * MM_PER_INCH,
    ))?;

    if is_circle {
        let r_in = arc.radius;
        for p in &pts_in {
            let err = (p.vector_from(center_in).norm() - r_in).abs();
            if err > fit_tol_in {
                return None;
            }
        }
        let u_dir = x_in.unit()?;
        let mut axis = x_in.cross(y_in).unit()?;
        let radius_mm = PositiveLength::new(r_in * MM_PER_INCH)?;
        let (a0, a1) = if is_full_turn {
            (0.0, TAU)
        } else if sweep >= 0.0 {
            normalize_increasing_arc(arc.start_angle, arc.end_angle)?
        } else {
            axis = axis.scale(-1.0);
            normalize_increasing_arc(-arc.start_angle, -arc.end_angle)?
        };
        let frame = OrthonormalFrame3::new(axis, u_dir)?;
        let range = IncreasingParameterInterval::new([a0, a1])?;
        return Some((
            SolvedCurveGeometry::Circle(CircleCurve::new(center_mm, frame, radius_mm)),
            range,
        ));
    }

    // General affine arc: verify vertices against the conjugate-axis ellipse.
    let xx = x_in.dot(x_in);
    let xy = x_in.dot(y_in);
    let yy = y_in.dot(y_in);
    let det = xx * yy - xy * xy;
    if det <= 1.0e-24 {
        return None;
    }
    for p in &pts_in {
        let rel = p.vector_from(center_in);
        let px = rel.dot(x_in);
        let py = rel.dot(y_in);
        let u = (yy * px - xy * py) / det;
        let w = (-xy * px + xx * py) / det;
        let rad = u.hypot(w);
        let err = if rad > MIN_NORM {
            let proj = x_in.scale(u / rad) + y_in.scale(w / rad);
            (rel - proj).norm()
        } else {
            max_axis_in
        };
        if err > fit_tol_in {
            return None;
        }
    }

    let principal = PrincipalAxes::of_conjugate(x_in, y_in);
    let mut major = principal.major;
    let mut minor = principal.minor;
    let mut phase = principal.phase;
    let mut major_len_in = major.norm();
    let mut minor_len_in = minor.norm();
    if minor_len_in > major_len_in {
        let old_major = major;
        major = minor;
        minor = old_major.scale(-1.0);
        std::mem::swap(&mut major_len_in, &mut minor_len_in);
        phase += std::f64::consts::FRAC_PI_2;
    }
    if major_len_in <= MIN_NORM || minor_len_in / major_len_in < MIN_ELLIPSE_RATIO {
        return None;
    }
    let major_dir = major.unit()?;
    let mut axis = major.cross(minor).unit()?;
    let major_mm = PositiveLength::new(major_len_in * MM_PER_INCH)?;
    let minor_mm = PositiveLength::new(minor_len_in * MM_PER_INCH)?;
    let radii = OrderedMajorRadius::new(major_mm, minor_mm)?;
    let (a0, a1) = if is_full_turn {
        (0.0, TAU)
    } else if sweep >= 0.0 {
        normalize_increasing_arc(arc.start_angle - phase, arc.end_angle - phase)?
    } else {
        axis = axis.scale(-1.0);
        normalize_increasing_arc(-(arc.start_angle - phase), -(arc.end_angle - phase))?
    };
    let frame = OrthonormalFrame3::new(axis, major_dir)?;
    let range = IncreasingParameterInterval::new([a0, a1])?;
    Some((
        SolvedCurveGeometry::Ellipse(EllipseCurve::new(center_mm, frame, radii)),
        range,
    ))
}

fn normalize_increasing_arc(start: f64, end: f64) -> Option<(f64, f64)> {
    let span = end - start;
    if !span.is_finite() || span <= 0.0 || span > TAU + FULL_TURN_ANGLE_TOL {
        return None;
    }
    let raw_base = start.rem_euclid(TAU);
    let base = if raw_base >= TAU { 0.0 } else { raw_base };
    Some((base, base + span))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::test_support::service_decode_context;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
    use cadmpeg_ir::validate::validate_neutral;

    use super::*;
    use crate::model::builder::ModelBuilder;
    use crate::model::{ArcParams, CurveKind, DefinitionKind, SkpFamily};

    fn attach_bodies(out: &GeometryOutput, ir: &mut CadIr) {
        for entry in &out.definition_bodies {
            let def_id = ids::definition_id(entry.def_key);
            let def = if entry.def_key == 0 {
                ProductDefinition::root(def_id, ExternalDocument::default())
            } else {
                ProductDefinition::new(def_id, cadmpeg_ir::products::Storage::Embedded)
            };
            ir.model.product_definitions.push(def);
            if let Some(target) = ir.model.product_definitions.last_mut() {
                target.bodies.extend(entry.bodies.iter().cloned());
            }
        }
        ir.model
            .product_definitions
            .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    }

    type BoxFaceSpec = ([f64; 4], [(usize, bool); 4]);

    fn add_box(b: &mut ModelBuilder, def: DefIdx, base_id: u64, size_in: f64, invert: bool) {
        let coords = [
            [0.0, 0.0, 0.0],
            [size_in, 0.0, 0.0],
            [size_in, size_in, 0.0],
            [0.0, size_in, 0.0],
            [0.0, 0.0, size_in],
            [size_in, 0.0, size_in],
            [size_in, size_in, size_in],
            [0.0, size_in, size_in],
        ];
        let v: Vec<VertexIdx> = coords
            .iter()
            .enumerate()
            .map(|(i, &p)| b.add_vertex(def, base_id + u64_from_index(i), p))
            .collect();
        let edge_pairs = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let e: Vec<EdgeIdx> = edge_pairs
            .iter()
            .enumerate()
            .map(|(i, &(a, c))| {
                b.add_edge(
                    def,
                    base_id + 100 + u64_from_index(i),
                    v[a],
                    v[c],
                    DrawFlags::default(),
                    None,
                )
            })
            .collect();
        let faces: [BoxFaceSpec; 6] = [
            (
                [0.0, 0.0, -1.0, 0.0],
                [(3, true), (2, true), (1, true), (0, true)],
            ),
            (
                [0.0, 0.0, 1.0, -size_in],
                [(4, false), (5, false), (6, false), (7, false)],
            ),
            (
                [0.0, -1.0, 0.0, 0.0],
                [(0, false), (9, false), (4, true), (8, true)],
            ),
            (
                [1.0, 0.0, 0.0, -size_in],
                [(1, false), (10, false), (5, true), (9, true)],
            ),
            (
                [0.0, 1.0, 0.0, -size_in],
                [(2, false), (11, false), (6, true), (10, true)],
            ),
            (
                [-1.0, 0.0, 0.0, 0.0],
                [(3, false), (8, false), (7, true), (11, true)],
            ),
        ];
        for (i, (plane, raw_loop)) in faces.iter().enumerate() {
            let mut loop_vec: Vec<(EdgeIdx, bool)> =
                raw_loop.iter().map(|&(ei, rev)| (e[ei], rev)).collect();
            let mut plane = *plane;
            if invert {
                loop_vec.reverse();
                for item in &mut loop_vec {
                    item.1 = !item.1;
                }
                plane = plane.map(|c| -c);
            }
            b.add_face(
                def,
                base_id + 200 + u64_from_index(i),
                plane,
                &[&loop_vec],
                [None, None],
                None,
            );
        }
    }

    #[test]
    fn box_decodes_as_exact_positive_solid_and_inverted_box_flips_outward() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        add_box(&mut b, DefIdx::ROOT, 1, 2.0, false);
        let model = b.build();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let out = emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        attach_bodies(&out, &mut ir);
        assert_eq!(out.solids, 1);
        assert_eq!(out.faces, 6);
        assert_eq!(out.edges, 12);
        let report = validate_neutral(&ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);

        let mut b2 = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        add_box(&mut b2, DefIdx::ROOT, 1, 2.0, true);
        let model2 = b2.build();
        let mut ir2 = CadIr::empty();
        let mut losses2 = Vec::new();
        let out2 = emit(&ctx, &model2, &mut ir2, &mut losses2).expect("emit succeeds");
        attach_bodies(&out2, &mut ir2);
        assert_eq!(out2.solids, 1);
        assert!(losses2
            .iter()
            .any(|n| SkpLossCode::GeometrySolidInverted.matches(n)));
        let report2 = validate_neutral(&ir2).expect("validate runs");
        assert!(report2.is_ok(), "{:?}", report2.findings);
    }

    #[test]
    fn hole_face_pinched_loop_nonmanifold_and_support_curves_validate() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Classic, "20.0.0");
        // Square with square hole (sheet).
        let outer = [
            b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]),
            b.add_vertex(DefIdx::ROOT, 2, [10.0, 0.0, 0.0]),
            b.add_vertex(DefIdx::ROOT, 3, [10.0, 10.0, 0.0]),
            b.add_vertex(DefIdx::ROOT, 4, [0.0, 10.0, 0.0]),
        ];
        let hole = [
            b.add_vertex(DefIdx::ROOT, 5, [3.0, 3.0, 0.0]),
            b.add_vertex(DefIdx::ROOT, 6, [3.0, 7.0, 0.0]),
            b.add_vertex(DefIdx::ROOT, 7, [7.0, 7.0, 0.0]),
            b.add_vertex(DefIdx::ROOT, 8, [7.0, 3.0, 0.0]),
        ];
        let eo: Vec<EdgeIdx> = (0..4)
            .map(|i| {
                b.add_edge(
                    DefIdx::ROOT,
                    10 + u64_from_index(i),
                    outer[i],
                    outer[(i + 1) % 4],
                    DrawFlags::default(),
                    None,
                )
            })
            .collect();
        let eh: Vec<EdgeIdx> = (0..4)
            .map(|i| {
                b.add_edge(
                    DefIdx::ROOT,
                    20 + u64_from_index(i),
                    hole[i],
                    hole[(i + 1) % 4],
                    DrawFlags::default(),
                    None,
                )
            })
            .collect();
        b.add_face(
            DefIdx::ROOT,
            30,
            [0.0, 0.0, 1.0, 0.0],
            &[
                &[
                    (eo[0], false),
                    (eo[1], false),
                    (eo[2], false),
                    (eo[3], false),
                ],
                &[
                    (eh[0], false),
                    (eh[1], false),
                    (eh[2], false),
                    (eh[3], false),
                ],
            ],
            [None, None],
            None,
        );
        // Loose full circle with zero sweep.
        let n = 8usize;
        let cv: Vec<VertexIdx> = (0..n)
            .map(|i| {
                let a = TAU * f64_from_index(i).expect("index fits f64")
                    / f64_from_index(n).expect("len fits f64");
                b.add_vertex(
                    DefIdx::ROOT,
                    100 + u64_from_index(i),
                    [20.0 + 2.0 * a.cos(), 2.0 * a.sin(), 0.0],
                )
            })
            .collect();
        let ce: Vec<EdgeIdx> = (0..n)
            .map(|i| {
                b.add_edge(
                    DefIdx::ROOT,
                    200 + u64_from_index(i),
                    cv[i],
                    cv[(i + 1) % n],
                    DrawFlags::from_bits(DrawFlags::HIDDEN),
                    None,
                )
            })
            .collect();
        b.add_curve(
            DefIdx::ROOT,
            300,
            CurveKind::Arc,
            &ce,
            true,
            Some(ArcParams {
                center: [20.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                x_axis: [2.0, 0.0, 0.0],
                y_axis: [0.0, 2.0, 0.0],
                radius: 2.0,
                minor_radius: None,
                start_angle: 0.0,
                end_angle: 0.0,
                num_segments: 8,
            }),
        );
        let def2 = b.add_definition(500, DefinitionKind::Component, "Tri");
        let tv0 = b.add_vertex(def2, 501, [0.0, 0.0, 0.0]);
        let tv1 = b.add_vertex(def2, 502, [1.0, 0.0, 0.0]);
        let tv2 = b.add_vertex(def2, 503, [0.0, 1.0, 0.0]);
        let te0 = b.add_edge(
            def2,
            510,
            tv0,
            tv1,
            DrawFlags::from_bits(DrawFlags::SOFT | DrawFlags::SMOOTH),
            None,
        );
        let te1 = b.add_edge(def2, 511, tv1, tv2, DrawFlags::default(), None);
        let te2 = b.add_edge(def2, 512, tv2, tv0, DrawFlags::default(), None);
        b.add_face(
            def2,
            520,
            [0.0, 0.0, 1.0, 0.0],
            &[&[(te0, false), (te1, false), (te2, false)]],
            [None, None],
            None,
        );

        let model = b.build();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let out = emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        attach_bodies(&out, &mut ir);
        assert_eq!(out.sheets, 2);
        assert_eq!(out.wires, 1);
        let report = validate_neutral(&ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            (&c.geometry, &c.source_object),
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)),
                Some(_)
            )
        )));
    }

    #[test]
    fn nonmanifold_same_sense_pinched_loop_and_fallbacks_validate() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");

        // Three faces sharing one edge (degree-3 non-manifold T-junction -> Sheet).
        let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
        let v1 = b.add_vertex(DefIdx::ROOT, 2, [4.0, 0.0, 0.0]);
        let v2 = b.add_vertex(DefIdx::ROOT, 3, [2.0, 4.0, 0.0]);
        let v3 = b.add_vertex(DefIdx::ROOT, 4, [2.0, -4.0, 0.0]);
        let v4 = b.add_vertex(DefIdx::ROOT, 5, [2.0, 0.0, 4.0]);
        let shared = b.add_edge(DefIdx::ROOT, 10, v0, v1, DrawFlags::default(), None);
        let e12 = b.add_edge(DefIdx::ROOT, 11, v1, v2, DrawFlags::default(), None);
        let e20 = b.add_edge(DefIdx::ROOT, 12, v2, v0, DrawFlags::default(), None);
        let e13 = b.add_edge(DefIdx::ROOT, 13, v1, v3, DrawFlags::default(), None);
        let e30 = b.add_edge(DefIdx::ROOT, 14, v3, v0, DrawFlags::default(), None);
        let e14 = b.add_edge(DefIdx::ROOT, 15, v1, v4, DrawFlags::default(), None);
        let e40 = b.add_edge(DefIdx::ROOT, 16, v4, v0, DrawFlags::default(), None);
        b.add_face(
            DefIdx::ROOT,
            20,
            [0.0, 0.0, 1.0, 0.0],
            &[&[(shared, false), (e12, false), (e20, false)]],
            [None, None],
            None,
        );
        b.add_face(
            DefIdx::ROOT,
            21,
            [0.0, 0.0, -1.0, 0.0],
            &[&[(shared, false), (e13, false), (e30, false)]],
            [None, None],
            None,
        );
        b.add_face(
            DefIdx::ROOT,
            22,
            [0.0, -1.0, 0.0, 0.0],
            &[&[(shared, false), (e14, false), (e40, false)]],
            [None, None],
            None,
        );

        // Pinched figure-8 loop sharing one vertex twice.
        let p0 = b.add_vertex(DefIdx::ROOT, 30, [10.0, 0.0, 0.0]);
        let p1 = b.add_vertex(DefIdx::ROOT, 31, [12.0, 0.0, 0.0]);
        let p2 = b.add_vertex(DefIdx::ROOT, 32, [12.0, 2.0, 0.0]);
        let p3 = b.add_vertex(DefIdx::ROOT, 33, [14.0, 2.0, 0.0]);
        let p4 = b.add_vertex(DefIdx::ROOT, 34, [14.0, 4.0, 0.0]);
        let p5 = b.add_vertex(DefIdx::ROOT, 35, [12.0, 4.0, 0.0]);
        let pe = [
            b.add_edge(DefIdx::ROOT, 40, p0, p1, DrawFlags::default(), None),
            b.add_edge(DefIdx::ROOT, 41, p1, p2, DrawFlags::default(), None),
            b.add_edge(DefIdx::ROOT, 42, p2, p3, DrawFlags::default(), None),
            b.add_edge(DefIdx::ROOT, 43, p3, p4, DrawFlags::default(), None),
            b.add_edge(DefIdx::ROOT, 44, p4, p5, DrawFlags::default(), None),
            b.add_edge(DefIdx::ROOT, 45, p5, p2, DrawFlags::default(), None),
            b.add_edge(DefIdx::ROOT, 46, p2, p0, DrawFlags::default(), None),
        ];
        b.add_face(
            DefIdx::ROOT,
            50,
            [0.0, 0.0, 1.0, 0.0],
            &[&pe.map(|e| (e, false))],
            [None, None],
            None,
        );

        // Affine ellipse arc and off-radius fallback arc + plain polyline.
        let ev0 = b.add_vertex(DefIdx::ROOT, 60, [23.0, 0.0, 0.0]);
        let ev1 = b.add_vertex(DefIdx::ROOT, 61, [20.0, 1.5, 0.0]);
        let ev2 = b.add_vertex(DefIdx::ROOT, 62, [17.0, 0.0, 0.0]);
        let ee0 = b.add_edge(DefIdx::ROOT, 70, ev0, ev1, DrawFlags::default(), None);
        let ee1 = b.add_edge(DefIdx::ROOT, 71, ev1, ev2, DrawFlags::default(), None);
        b.add_curve(
            DefIdx::ROOT,
            80,
            CurveKind::Arc,
            &[ee0, ee1],
            false,
            Some(ArcParams {
                center: [20.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                x_axis: [3.0, 0.0, 0.0],
                y_axis: [0.0, 1.5, 0.0],
                radius: 3.0,
                minor_radius: Some(1.5),
                start_angle: 0.0,
                end_angle: std::f64::consts::PI,
                num_segments: 2,
            }),
        );
        let ov0 = b.add_vertex(DefIdx::ROOT, 90, [30.0, 0.0, 0.0]);
        let ov1 = b.add_vertex(DefIdx::ROOT, 91, [30.0, 5.0, 0.0]);
        let oe0 = b.add_edge(DefIdx::ROOT, 92, ov0, ov1, DrawFlags::default(), None);
        b.add_curve(
            DefIdx::ROOT,
            93,
            CurveKind::Arc,
            &[oe0],
            false,
            Some(ArcParams {
                center: [28.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                x_axis: [2.0, 0.0, 0.0],
                y_axis: [0.0, 2.0, 0.0],
                radius: 2.0,
                minor_radius: None,
                start_angle: 0.0,
                end_angle: std::f64::consts::FRAC_PI_2,
                num_segments: 1,
            }),
        );
        // Plain loose polyline curve (edges provided in reverse order).
        let lv0 = b.add_vertex(DefIdx::ROOT, 94, [60.0, 0.0, 0.0]);
        let lv1 = b.add_vertex(DefIdx::ROOT, 95, [62.0, 0.0, 0.0]);
        let lv2 = b.add_vertex(DefIdx::ROOT, 96, [62.0, 2.0, 0.0]);
        let le0 = b.add_edge(DefIdx::ROOT, 97, lv0, lv1, DrawFlags::default(), None);
        let le1 = b.add_edge(DefIdx::ROOT, 98, lv1, lv2, DrawFlags::default(), None);
        b.add_curve(DefIdx::ROOT, 99, CurveKind::Plain, &[le1, le0], false, None);

        // Off-plane face + degenerate-plane derived face + zero-length self-loop edge + bad open loop.
        let xv0 = b.add_vertex(DefIdx::ROOT, 100, [40.0, 0.0, 0.0]);
        let xv1 = b.add_vertex(DefIdx::ROOT, 101, [42.0, 0.0, 0.0]);
        let xv2 = b.add_vertex(DefIdx::ROOT, 102, [40.0, 2.0, 0.0]);
        let xe0 = b.add_edge(DefIdx::ROOT, 110, xv0, xv1, DrawFlags::default(), None);
        let xe1 = b.add_edge(DefIdx::ROOT, 111, xv1, xv2, DrawFlags::default(), None);
        let xe2 = b.add_edge(DefIdx::ROOT, 112, xv2, xv0, DrawFlags::default(), None);
        let xe_self = b.add_edge(DefIdx::ROOT, 113, xv0, xv0, DrawFlags::default(), None);
        b.add_face(
            DefIdx::ROOT,
            120,
            [0.0, 0.0, 1.0, 5.0],
            &[&[(xe0, false), (xe1, false), (xe2, false), (xe_self, false)]],
            [None, None],
            None,
        );
        b.add_face(
            DefIdx::ROOT,
            121,
            [0.0, 0.0, 0.0, 0.0],
            &[&[(xe0, false), (xe1, false)]],
            [None, None],
            None,
        );
        let dv0 = b.add_vertex(DefIdx::ROOT, 130, [50.0, 0.0, 0.0]);
        let dv1 = b.add_vertex(DefIdx::ROOT, 131, [52.0, 0.0, 0.0]);
        let dv2 = b.add_vertex(DefIdx::ROOT, 132, [50.0, 2.0, 0.0]);
        let de0 = b.add_edge(DefIdx::ROOT, 133, dv0, dv1, DrawFlags::default(), None);
        let de1 = b.add_edge(DefIdx::ROOT, 134, dv1, dv2, DrawFlags::default(), None);
        let de2 = b.add_edge(DefIdx::ROOT, 135, dv2, dv0, DrawFlags::default(), None);
        b.add_face(
            DefIdx::ROOT,
            136,
            [0.0, 0.0, 0.0, 0.0],
            &[&[(de0, false), (de1, false), (de2, false)]],
            [None, None],
            None,
        );

        // Unit-axis ellipse arc matching readers that normalize x_axis/y_axis.
        let uv0 = b.add_vertex(DefIdx::ROOT, 140, [74.0, 0.0, 0.0]);
        let uv1 = b.add_vertex(DefIdx::ROOT, 141, [70.0, 2.0, 0.0]);
        let uv2 = b.add_vertex(DefIdx::ROOT, 142, [66.0, 0.0, 0.0]);
        let ue0 = b.add_edge(DefIdx::ROOT, 143, uv0, uv1, DrawFlags::default(), None);
        let ue1 = b.add_edge(DefIdx::ROOT, 144, uv1, uv2, DrawFlags::default(), None);
        b.add_curve(
            DefIdx::ROOT,
            145,
            CurveKind::Arc,
            &[ue0, ue1],
            false,
            Some(ArcParams {
                center: [70.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
                radius: 4.0,
                minor_radius: Some(2.0),
                start_angle: 0.0,
                end_angle: std::f64::consts::PI,
                num_segments: 2,
            }),
        );

        let model = b.build();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let out = emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        attach_bodies(&out, &mut ir);
        let report = validate_neutral(&ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);
        assert_eq!(
            ir.geometry
                .curves
                .iter()
                .filter(|c| matches!(
                    c.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
                ))
                .count(),
            2
        );
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryArcFrameMismatch.matches(n)));
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryFaceOffPlane.matches(n)));
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryZeroLengthEdge.matches(n)));
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryFaceDropped.matches(n)));
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryPlaneDerived.matches(n)));
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
        )));
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
        )));
    }

    #[test]
    fn hidden_and_edge_display_attributes_follow_cadir_contract() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
        let v1 = b.add_vertex(DefIdx::ROOT, 2, [5.0, 0.0, 0.0]);
        let v2 = b.add_vertex(DefIdx::ROOT, 3, [0.0, 5.0, 0.0]);
        let v3 = b.add_vertex(DefIdx::ROOT, 4, [5.0, 5.0, 0.0]);
        let e0 = b.add_edge(
            DefIdx::ROOT,
            10,
            v0,
            v1,
            DrawFlags::from_bits(DrawFlags::SOFT | DrawFlags::SMOOTH | DrawFlags::CASTS_SHADOWS),
            None,
        );
        let e1 = b.add_edge(
            DefIdx::ROOT,
            11,
            v1,
            v2,
            DrawFlags::from_bits(DrawFlags::HIDDEN | DrawFlags::CASTS_SHADOWS),
            None,
        );
        let e2 = b.add_edge(
            DefIdx::ROOT,
            12,
            v2,
            v0,
            DrawFlags::from_bits(DrawFlags::CASTS_SHADOWS),
            None,
        );
        let e3 = b.add_edge(
            DefIdx::ROOT,
            13,
            v1,
            v3,
            DrawFlags::from_bits(DrawFlags::RECEIVES_SHADOWS),
            None,
        );
        let e4 = b.add_edge(
            DefIdx::ROOT,
            14,
            v3,
            v2,
            DrawFlags::from_bits(DrawFlags::CASTS_SHADOWS),
            None,
        );
        b.add_face(
            DefIdx::ROOT,
            20,
            [0.0, 0.0, 1.0, 0.0],
            &[&[(e0, false), (e1, false), (e2, false)]],
            [None, None],
            None,
        );
        let f_hidden = b.add_face(
            DefIdx::ROOT,
            21,
            [0.0, 0.0, 1.0, 0.0],
            &[&[(e1, true), (e3, false), (e4, false)]],
            [None, None],
            None,
        );
        let mut model = b.build();
        model.definitions[0].faces[f_hidden.index()].flags =
            DrawFlags::from_bits(DrawFlags::HIDDEN | DrawFlags::CASTS_SHADOWS);

        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let out = emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        attach_bodies(&out, &mut ir);
        let report = validate_neutral(&ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);

        // Component is visible overall, with one hidden face and one hidden edge on the layer.
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.bodies[0].visible, None);
        assert_eq!(ir.model.presentation_layers.len(), 1);
        let layer = &ir.model.presentation_layers[0];
        assert_eq!(layer.visible, Some(false));
        assert_eq!(layer.items.len(), 2);

        // Two edges carry non-default attributes (soft+smooth and explicit casts_shadows=false).
        assert_eq!(ir.model.attributes.len(), 2);
        let display = cadmpeg_ir::display::DisplayIndex::of(&ir);
        assert!(!display.is_shown(&ids::face_id(0, 21)));
        assert!(!display.is_shown(&ids::edge_id(0, 11)));
        assert!(display.is_shown(&ids::face_id(0, 20)));
    }

    #[test]
    fn many_disjoint_solids_partition_deterministically_within_budget() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let box_count = 200usize;
        for i in 0..box_count {
            let def = b.add_definition(1000 + u64_from_index(i), DefinitionKind::Component, "B");
            add_box(&mut b, def, u64_from_index(i) * 1000 + 10_000, 1.0, false);
        }
        let model = b.build();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let out = emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        attach_bodies(&out, &mut ir);
        assert_eq!(out.solids, box_count);
        assert_eq!(out.faces, box_count * 6);
        assert_eq!(out.edges, box_count * 12);
        let report = validate_neutral(&ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);
    }

    #[test]
    fn dropped_inner_loop_isolated_vertex_and_hidden_wire_validate() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
        let v1 = b.add_vertex(DefIdx::ROOT, 2, [4.0, 0.0, 0.0]);
        let v2 = b.add_vertex(DefIdx::ROOT, 3, [0.0, 4.0, 0.0]);
        let e0 = b.add_edge(DefIdx::ROOT, 10, v0, v1, DrawFlags::default(), None);
        let e1 = b.add_edge(DefIdx::ROOT, 11, v1, v2, DrawFlags::default(), None);
        let e2 = b.add_edge(DefIdx::ROOT, 12, v2, v0, DrawFlags::default(), None);
        // CW outer loop triggers unclassified + valid outer, damaged inner loop drops only inner.
        b.add_face(
            DefIdx::ROOT,
            20,
            [0.0, 0.0, 1.0, 0.0],
            &[
                &[(e0, true), (e2, true), (e1, true)],
                &[(e0, false), (e1, false)],
            ],
            [None, None],
            None,
        );
        // Isolated vertex -> FreeVertex wire body.
        let _iso = b.add_vertex(DefIdx::ROOT, 30, [9.0, 9.0, 9.0]);
        // All-hidden loose wire edge -> hidden wire body.
        let hv0 = b.add_vertex(DefIdx::ROOT, 40, [1.0, 1.0, 1.0]);
        let hv1 = b.add_vertex(DefIdx::ROOT, 41, [2.0, 1.0, 1.0]);
        let _he = b.add_edge(
            DefIdx::ROOT,
            42,
            hv0,
            hv1,
            DrawFlags::from_bits(DrawFlags::HIDDEN),
            None,
        );

        let model = b.build();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let out = emit(&ctx, &model, &mut ir, &mut losses).expect("emit succeeds");
        attach_bodies(&out, &mut ir);
        let report = validate_neutral(&ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);
        assert_eq!(out.sheets, 1);
        assert_eq!(out.wires, 2);
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryLoopDropped.matches(n)));
        assert!(losses
            .iter()
            .any(|n| SkpLossCode::GeometryLoopUnclassified.matches(n)));
        assert!(ir
            .geometry
            .bodies
            .iter()
            .any(|bd| bd.id == ids::body_id(0, 42) && bd.visible == Some(false)));
        assert!(ir.model.presentation_layers.is_empty());
    }
}
