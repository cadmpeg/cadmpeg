// SPDX-License-Identifier: Apache-2.0
//! Occurrence-aware transfer of exact-shape topology into neutral CADIR.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::identity_hash::FastBuildHasher;
type HashMap<K, V> = std::collections::HashMap<K, V, FastBuildHasher>;
type HashSet<T> = std::collections::HashSet<T, FastBuildHasher>;

mod locations;
use crate::location_identity::LocationIdentityError;
use locations::{Located, Locations};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::edge_range::{canonical_conic_range, snap_to_domain};
use cadmpeg_ir::geometry::analytic::ParabolaCurve;
use cadmpeg_ir::geometry::nurbs::NurbsError;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::pcurve::{PcurveMetadata, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::sampled::{
    PolygonalSurface, PolylineCurve, PolylineSamples, PolylineVertex,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::NonzeroPoint2;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::edge_balance::EdgeBalance;
use cadmpeg_ir::topology::loop_order::loop_order;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, Face, Loop, PcurveUse, Point, Region, Sense, Shell,
    ShellMember, Unstated, Vertex,
};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::SourceObjectAssociation;

use crate::{
    surface_parameter_affine, BrepLoss, BrepPayloadRef, SurfaceParameterAffine, Tables,
    TextCurve2d, TextEdgeRepresentation, TextOrientation, TextShapeKind, TextShapeUse, TextSurface,
    TextTShape, TextTShapeGeometry, TransferProfile,
};

use cadmpeg_ir::report::loss::LossNote;

const EPS_TOPOLOGY_TRANSFER_GEOMETRY: f64 = 1.0e-9;
const EPS_LOCATION_SIMILARITY: f64 = 2.0e-10;
const EPS_TOPOLOGY_TRANSFER_EXACT_GEOMETRY: f64 = 1.0e-12;
const EPS_TOPOLOGY_TRANSFER_KNOT_ENDPOINT: f64 = 1.0e-12;

struct IndexedPolygon {
    samples: PolylineSamples<FiniteReal, FinitePoint3>,
    deflection: cadmpeg_ir::scalar::NonNegativeReal,
}

impl IndexedPolygon {
    fn try_new(
        nodes: Vec<FinitePoint3>,
        parameters: Option<Vec<FiniteReal>>,
        deflection: cadmpeg_ir::scalar::NonNegativeReal,
    ) -> Result<Self, CodecError> {
        let samples = match parameters {
            None => PolylineSamples::Unparameterized {
                points: nodes.try_into().map_err(|error| {
                    CodecError::malformed(format_args!("polygon states no node: {error}"))
                })?,
            },
            Some(parameters) => {
                if parameters.len() != nodes.len() {
                    return Err(CodecError::Malformed(
                        "polygon parameters length must equal nodes length".into(),
                    ));
                }
                let mut vertices = Vec::new();
                for (point, parameter) in nodes.into_iter().zip(parameters) {
                    vertices.push(PolylineVertex { parameter, point });
                }
                PolylineSamples::Parameterized {
                    vertices: vertices.try_into().map_err(|error| {
                        CodecError::malformed(format_args!("polygon states no node: {error}"))
                    })?,
                }
            }
        };
        Ok(Self {
            samples,
            deflection,
        })
    }
}
type FacePcurve = (PcurveId, Option<[FiniteReal; 2]>);

type PcurveRepresentation = (usize, usize, bool);

/// Mapping from one indexed OCCT subshape occurrence to its neutral topology ID.
pub struct TopologyOccurrence {
    /// Owning property identifier supplied by the caller.
    pub property: String,
    /// OCCT subelement family name (`Vertex`, `Edge`, `Face`, etc.).
    pub indexed_name: &'static str,
    /// One-based subelement index within the owning shape.
    pub source_index: usize,
    /// Neutral CADIR topology entity identifier.
    pub topology_id: String,
}

/// Transfers parsed OCCT B-rep topology and triangulations into `ir`.
pub fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: BrepPayloadRef<'_>,
    source_object: &str,
    profile: &TransferProfile<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<TopologyOccurrence>, CodecError> {
    transfer_shape(ctx, ir, payload, source_object, profile, losses, true)
}

/// Transfers a shape restricted by [`crate::selection::restrict`] into `ir`.
///
/// Triangulations that no selected face owns stay out of `ir`.
pub fn transfer_selection(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: BrepPayloadRef<'_>,
    source_object: &str,
    profile: &TransferProfile<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<TopologyOccurrence>, CodecError> {
    transfer_shape(ctx, ir, payload, source_object, profile, losses, false)
}

fn transfer_shape(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: BrepPayloadRef<'_>,
    source_object: &str,
    profile: &TransferProfile<'_>,
    losses: &mut Vec<LossNote>,
    include_unowned_triangulations: bool,
) -> Result<Vec<TopologyOccurrence>, CodecError> {
    let mut occurrences = Vec::new();
    let mut positions = ArenaPositions::default();
    let Some(tables) = Tables::from_shape(payload.payload) else {
        return Ok(occurrences);
    };
    let source_object = source_object.to_owned();
    let source_object = cadmpeg_core::text::NonBlankString::new(source_object)
        .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?;
    let mut builder = match Builder::new(
        ctx,
        payload,
        profile,
        tables,
        source_object,
        &mut positions,
    ) {
        Ok(builder) => builder,
        Err(LocationIdentityError::Decode(error)) => return Err(error),
        Err(LocationIdentityError::Bounded) => {
            losses.push((profile.make_loss)(BrepLoss::LocationIdentityBounded {
                message: format!(
                    "shape payload {} retains native topology because location identity expansion reached its local work bound",
                    payload.id,
                ),
            }));
            return Ok(occurrences);
        }
    };
    let starts = RepeatableStarts::of(ir);
    let pcurves_start = ir.geometry.pcurves.len();
    if let Err(error) = ctx.run_part(|| builder.emit_pcurves(ir))? {
        ir.geometry.pcurves.truncate(pcurves_start);
        builder.losses.push(
            cadmpeg_ir::unknown::part::Cause::Unreadable
                .of(&error)
                .note(format!(
                    "shape payload {} pcurves skipped: {error}",
                    payload.id
                )),
        );
    }
    let body_roots = ctx.run_part(|| builder.body_roots())?;
    let body_roots = match body_roots {
        Ok(roots) => roots,
        Err(error) => {
            builder.losses.push(
                cadmpeg_ir::unknown::part::Cause::Unreadable
                    .of(&error)
                    .note(format!(
                        "shape payload {} roots skipped: {error}",
                        payload.id
                    )),
            );
            Vec::new()
        }
    };
    for root in body_roots {
        let bodies_start = ir.geometry.bodies.len();
        let edges_start = ir.geometry.edges.len();
        let vertices_start = ir.geometry.vertices.len();
        let points_start = ir.geometry.points.len();
        let tess_start = ir.model.tessellations.len();
        let topo_start = RepeatableStarts::of(ir);
        let occ_start = builder.occurrences.len();
        if let Err(error) = ctx.run_part(|| builder.append_body(ctx, ir, root))? {
            ir.geometry.bodies.truncate(bodies_start);
            ir.geometry.regions.truncate(topo_start.regions);
            ir.geometry.shells.truncate(topo_start.shells);
            ir.geometry.faces.truncate(topo_start.faces);
            ir.geometry.loops.truncate(topo_start.loops);
            ir.geometry.coedges.truncate(topo_start.coedges);
            ir.geometry.edges.truncate(edges_start);
            ir.geometry.vertices.truncate(vertices_start);
            ir.geometry.points.truncate(points_start);
            ir.geometry.pcurves.truncate(topo_start.pcurves);
            ir.model.tessellations.truncate(tess_start);
            builder.occurrences.truncate(occ_start);
            builder.losses.push(
                cadmpeg_ir::unknown::part::Cause::Unreadable
                    .of(&error)
                    .note(format!(
                        "shape payload {} root shape {} skipped: {error}",
                        payload.id, root.shape
                    )),
            );
        }
    }
    if include_unowned_triangulations {
        let tess_start = ir.model.tessellations.len();
        if let Err(error) = ctx.run_part(|| builder.emit_unowned_triangulations(ir))? {
            ir.model.tessellations.truncate(tess_start);
            builder.losses.push(
                cadmpeg_ir::unknown::part::Cause::Unreadable
                    .of(&error)
                    .note(format!(
                        "shape payload {} unowned triangulations skipped: {error}",
                        payload.id
                    )),
            );
        }
    }
    occurrences.extend(builder.occurrences);
    losses.extend(builder.losses);
    starts.keep_first(ir, payload, profile, losses);
    if let (Some(shells), Some(coedges)) = (
        ir.geometry.shells.get_mut(starts.shells..),
        ir.geometry.coedges.get(starts.coedges..),
    ) {
        retain_wire_owners(shells, coedges, profile, losses);
    }
    if let Some(coedges) = ir.geometry.coedges.get_mut(starts.coedges..) {
        radial_rings::link(coedges);
        let referenced_pcurves = referenced_pcurve_ids(coedges);
        retain_suffix(&mut ir.geometry.pcurves, starts.pcurves, |pcurve| {
            referenced_pcurves.contains(&pcurve.id)
        });
    }
    Ok(occurrences)
}

fn retain_suffix<T>(items: &mut Vec<T>, start: usize, mut keep: impl FnMut(&T) -> bool) {
    let len = items.len();
    let mut slots = start..=len;
    let Some(mut dest) = slots.next() else {
        return;
    };
    for i in start..len {
        if keep(&items[i]) {
            if dest != i {
                items.swap(dest, i);
            }
            // `slots` covers `start..=len`, so one slot remains for every element in `start..len`.
            if let Some(next) = slots.next() {
                dest = next;
            }
        }
    }
    items.truncate(dest);
}
struct RepeatableStarts {
    regions: usize,
    shells: usize,
    faces: usize,
    loops: usize,
    pcurves: usize,
    coedges: usize,
}

impl RepeatableStarts {
    fn of(ir: &CadIr) -> Self {
        Self {
            regions: ir.geometry.regions.len(),
            shells: ir.geometry.shells.len(),
            faces: ir.geometry.faces.len(),
            loops: ir.geometry.loops.len(),
            pcurves: ir.geometry.pcurves.len(),
            coedges: ir.geometry.coedges.len(),
        }
    }

    /// A compound or a shell that lists one shape twice at one location
    /// restates the ids of that shape's records, since an id is its shape and
    /// location (`freecad_fcstd.md` §7). The first record of each id the
    /// payload added stands; each later one is read and not stated, and is
    /// charged (CADIR §2.2).
    fn keep_first(
        &self,
        ir: &mut CadIr,
        payload: BrepPayloadRef<'_>,
        profile: &TransferProfile<'_>,
        losses: &mut Vec<LossNote>,
    ) {
        let geometry = &mut ir.geometry;
        keep_first_from(
            &mut geometry.regions,
            self.regions,
            |r| r.id.as_str(),
            payload,
            profile,
            losses,
        );
        keep_first_from(
            &mut geometry.shells,
            self.shells,
            |r| r.id.as_str(),
            payload,
            profile,
            losses,
        );
        keep_first_from(
            &mut geometry.faces,
            self.faces,
            |r| r.id.as_str(),
            payload,
            profile,
            losses,
        );
        keep_first_from(
            &mut geometry.loops,
            self.loops,
            |r| r.id.as_str(),
            payload,
            profile,
            losses,
        );
        keep_first_from(
            &mut geometry.coedges,
            self.coedges,
            |r| r.id.as_str(),
            payload,
            profile,
            losses,
        );
    }
}

fn keep_first_from<T: PartialEq>(
    arena: &mut Vec<T>,
    start: usize,
    id: impl Fn(&T) -> &str,
    payload: BrepPayloadRef<'_>,
    profile: &TransferProfile<'_>,
    losses: &mut Vec<LossNote>,
) {
    let mut stated = HashMap::default();
    let mut repeated = Vec::new();
    let appended = if start == 0 {
        let records = std::mem::take(arena);
        *arena = Vec::new();
        records
    } else {
        arena.split_off(start)
    };
    for record in appended {
        match stated.get(id(&record)) {
            Some(&first) if arena[first] == record => {
                repeated.push(id(&record).to_owned());
                continue;
            }
            Some(_) => {}
            None => {
                stated.insert(id(&record).to_owned(), arena.len());
            }
        }
        arena.push(record);
    }
    for id in repeated {
        losses.push((profile.make_loss)(BrepLoss::RecordRepeated {
            message: format!(
                "shape payload {} lists one shape twice at one location: {id} is stated once and its later copy is not stated",
                payload.id,
            ),
        }));
    }
}

fn referenced_pcurve_ids(coedges: &[Coedge]) -> HashSet<&PcurveId> {
    let mut referenced = HashSet::default();
    for coedge in coedges {
        for pcurve in &coedge.pcurves {
            referenced.insert(&pcurve.pcurve);
        }
    }
    referenced
}

impl Tables<'_> {
    fn location(&self, index: impl Into<crate::LocationRef>) -> Result<Transform, CodecError> {
        index.into().resolve(self.locations)
    }
}

#[derive(Clone, Copy)]
struct BodyRoot {
    shape: usize,
    transform: Located,
    reversed: bool,
    root_ordinal: Option<usize>,
}

#[derive(Clone, Copy)]
struct RegionTraversal {
    shape_index: usize,
    transform: Located,
    reversed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct OccurrenceKey(String);

impl OccurrenceKey {
    fn new(shape: usize, transform: Located) -> Self {
        Self(occurrence_label(shape, transform))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SourceOccurrenceKey(String);

impl SourceOccurrenceKey {
    fn new(shape: usize, transform: Located) -> Self {
        Self(format!("{}@{}", shape, transform.identity))
    }
}

#[derive(Clone)]
struct PlacedEdge {
    id: EdgeId,
    start: VertexId,
    end: VertexId,
}

impl PlacedEdge {
    fn oriented_ends(&self, sense: Sense) -> (&VertexId, &VertexId) {
        sense.along([&self.start, &self.end]).into()
    }
}

#[derive(Default)]
struct ArenaPositions {
    curves: Positions<CurveId>,
    surfaces: Positions<SurfaceId>,
    procedural_curves: Positions<ProceduralCurveId>,
}

impl ArenaPositions {
    fn curve<'i>(&mut self, ir: &'i CadIr, id: &CurveId) -> Option<&'i Curve> {
        let index = self
            .curves
            .find(&ir.geometry.curves, id, |curve| &curve.id)?;
        ir.geometry.curves.get(index)
    }

    fn surface<'i>(&mut self, ir: &'i CadIr, id: &SurfaceId) -> Option<&'i Surface> {
        ir.geometry.surfaces.get(self.surface_index(ir, id)?)
    }

    fn surface_index(&mut self, ir: &CadIr, id: &SurfaceId) -> Option<usize> {
        self.surfaces
            .find(&ir.geometry.surfaces, id, |surface| &surface.id)
    }

    fn procedural_curve<'i>(
        &mut self,
        ir: &'i CadIr,
        id: &ProceduralCurveId,
    ) -> Option<&'i ProceduralCurve> {
        let index = self
            .procedural_curves
            .find(&ir.geometry.procedural_curves, id, |curve| &curve.id)?;
        ir.geometry.procedural_curves.get(index)
    }
}

struct Positions<I> {
    indexed: usize,
    first: HashMap<I, usize>,
}

impl<I> Default for Positions<I> {
    fn default() -> Self {
        Self {
            indexed: 0,
            first: HashMap::default(),
        }
    }
}

impl<I: Clone + Eq + std::hash::Hash> Positions<I> {
    fn find<T>(&mut self, arena: &[T], id: &I, identity: impl Fn(&T) -> &I) -> Option<usize> {
        debug_assert!(arena.len() >= self.indexed, "indexed arena shrank");
        for (index, item) in arena.iter().enumerate().skip(self.indexed) {
            self.first.entry(identity(item).clone()).or_insert(index);
        }
        self.indexed = arena.len();
        self.first.get(id).copied()
    }
}

struct Builder<'a, 'c, 'r, 'p, 't> {
    positions: &'p mut ArenaPositions,
    procedural_admission: Option<cadmpeg_ir::brep::procedural::ProceduralIndex>,
    ctx: &'c DecodeContext<'r>,
    payload: BrepPayloadRef<'a>,
    profile: &'t TransferProfile<'t>,
    tables: Tables<'a>,
    vertices: HashMap<OccurrenceKey, VertexId>,
    edges: HashMap<OccurrenceKey, PlacedEdge>,
    emitted_curves: HashSet<CurveId>,
    emitted_surfaces: HashSet<SurfaceId>,
    emitted_triangulations: HashSet<usize>,
    pcurve_ranges: HashMap<PcurveRepresentation, Option<[FiniteReal; 2]>>,
    body_scope: Located,
    locations: Locations,
    root_discriminator: Option<usize>,
    face_uses: HashMap<String, Vec<(ShellId, bool)>>,
    current_body: Option<BodyId>,
    source_object: cadmpeg_core::text::NonBlankString,
    source_indices: HashMap<(TextShapeKind, SourceOccurrenceKey), usize>,
    occurrences: Vec<TopologyOccurrence>,
    losses: Vec<LossNote>,
}

impl<'a, 'c, 'r, 'p, 't> Builder<'a, 'c, 'r, 'p, 't> {
    fn new(
        ctx: &'c DecodeContext<'r>,
        payload: BrepPayloadRef<'a>,
        profile: &'t TransferProfile<'t>,
        tables: Tables<'a>,
        source_object: cadmpeg_core::text::NonBlankString,
        positions: &'p mut ArenaPositions,
    ) -> Result<Self, LocationIdentityError> {
        let mut locations = Locations::new(ctx, tables)?;
        admit_topology_locations(ctx, tables, &mut locations)?;
        let source_indices = source_topology_indices(ctx, tables, &mut locations)?;
        Ok(Self {
            positions,
            ctx,
            procedural_admission: None,
            payload,
            profile,
            tables,
            vertices: HashMap::default(),
            edges: HashMap::default(),
            emitted_curves: HashSet::default(),
            emitted_surfaces: HashSet::default(),
            emitted_triangulations: HashSet::default(),
            pcurve_ranges: HashMap::default(),
            body_scope: Located::identity(),
            root_discriminator: None,
            face_uses: HashMap::default(),
            current_body: None,
            source_object,
            source_indices,
            locations,
            occurrences: Vec::new(),
            losses: Vec::new(),
        })
    }

    fn location(&self, index: impl Into<crate::LocationRef>) -> Result<Located, CodecError> {
        self.locations.source(self.tables, index)
    }

    fn compose(&self, left: Located, right: Located) -> Result<Located, CodecError> {
        self.locations.compose(left, right)
    }

    fn source_association(&self) -> Result<SourceObjectAssociation, CodecError> {
        (self.profile.association)(self.source_object.as_str())
    }

    fn bind_topology(
        &mut self,
        kind: TextShapeKind,
        shape: usize,
        local: Located,
        topology_id: &str,
    ) -> Result<(), CodecError> {
        let key = SourceOccurrenceKey::new(shape, self.compose(self.body_scope, local)?);
        let Some(source_index) = self.source_indices.get(&(kind, key)).copied() else {
            return Ok(());
        };
        self.occurrences.push(TopologyOccurrence {
            property: self.payload.property.to_owned(),
            indexed_name: indexed_name(kind),
            source_index,
            topology_id: topology_id.to_owned(),
        });
        Ok(())
    }

    fn emit_pcurves(&mut self, ir: &mut CadIr) -> Result<(), CodecError> {
        for (position, shape) in self.tables.tshapes.iter().enumerate() {
            let TextTShapeGeometry::Edge {
                representations, ..
            } = &shape.geometry
            else {
                continue;
            };
            for (representation_index, representation) in representations.iter().enumerate() {
                let (curves, surface, parameter_range) = match representation {
                    TextEdgeRepresentation::Pcurve {
                        curve,
                        surface,
                        parameter_range,
                        ..
                    } => (std::slice::from_ref(curve), *surface, *parameter_range),
                    TextEdgeRepresentation::PcurvePair {
                        curves,
                        surface,
                        parameter_range,
                        ..
                    } => (curves.as_slice(), *surface, *parameter_range),
                    _ => continue,
                };
                let parameter_affine = surface
                    .checked_sub(1)
                    .and_then(|index| self.tables.surfaces.get(index))
                    .map(|surface| surface_parameter_affine(face_support_surface(surface)));
                let shape_index = position
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("edge TShape index overflow".into()))?;
                for (curve, secondary) in curves.iter().zip([false, true]) {
                    self.emit_pcurve(
                        ir,
                        (shape_index, representation_index, secondary),
                        *curve,
                        parameter_affine,
                        parameter_range,
                    )?;
                }
            }
        }

        Ok(())
    }

    fn emit_pcurve(
        &mut self,
        ir: &mut CadIr,
        representation: PcurveRepresentation,
        curve: usize,
        parameter_affine: Option<SurfaceParameterAffine>,
        parameter_range: [FiniteReal; 2],
    ) -> Result<(), CodecError> {
        let curve2d = curve
            .checked_sub(1)
            .and_then(|index| self.tables.curve2ds.get(index))
            .ok_or_else(|| CodecError::malformed(format_args!("missing 2D curve {curve}")))?;
        let geometry = match pcurve_geometry(self.ctx, curve2d) {
            Ok(geometry) => geometry
                .and_then(|geometry| transformed_pcurve_geometry(geometry, parameter_affine)),
            Err(PcurveGeometryError::Resource(error)) => return Err(error),
            Err(error) => {
                self.losses.push(pcurve_loss(
                    self.profile.make_loss,
                    self.payload.id,
                    curve,
                    Some(&error),
                ));
                return Ok(());
            }
        };
        let Some(geometry) = geometry else {
            self.losses.push(pcurve_loss(
                self.profile.make_loss,
                self.payload.id,
                curve,
                None,
            ));
            return Ok(());
        };
        let range = normalize_pcurve_parameter_range(&geometry, Some(parameter_range));
        let (edge, index, secondary) = representation;
        ir.geometry.pcurves.push(Pcurve {
            id: self.pcurve_id(edge, index, secondary)?,
            geometry,
            metadata: PcurveMetadata::general(None, range.map(Into::into), None),
        });
        self.pcurve_ranges.insert(representation, range);
        Ok(())
    }

    fn emit_unowned_triangulations(&self, ir: &mut CadIr) -> Result<(), CodecError> {
        for (offset, triangulation) in self.tables.triangulations.iter().enumerate() {
            let index = offset
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("triangulation index overflow".into()))?;
            if self.emitted_triangulations.contains(&index) {
                continue;
            }
            ir.model.tessellations.push(
                Tessellation::from_parts(
                    cadmpeg_ir::ids::TessellationId::mint((self.profile.model_id)(
                        "tessellation",
                        self.payload.id,
                        &index.to_string(),
                    ))
                    .map_err(|error| CodecError::malformed(error.to_string()))?,
                    TessellationMesh::from_list_lanes(
                        triangulation.nodes().to_vec(),
                        triangulation.triangles().to_vec(),
                        triangulation.normals().map(<[_]>::to_vec),
                    )?,
                    Vec::new(),
                )
                .map_err(|error| {
                    CodecError::malformed(format_args!("invalid triangulation: {error}"))
                })?
                .with_admitted_chordal_deflection(Some(triangulation.deflection))
                .with_source_object(Some(self.source_association()?)),
            );
        }
        Ok(())
    }

    fn pcurve_id(
        &self,
        edge: usize,
        representation: usize,
        secondary: bool,
    ) -> Result<PcurveId, CodecError> {
        let representation_ordinal = representation
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("pcurve representation index overflow".into()))?;
        let side_ordinal: u8 = if secondary { 2 } else { 1 };
        let key = format!("{edge}:{representation_ordinal}:{side_ordinal}");
        PcurveId::mint((self.profile.model_id)("pcurve", self.payload.id, &key))
            .map_err(CodecError::malformed)
    }

    fn shell_component_id(&self, key: &str, component_index: usize) -> Result<ShellId, CodecError> {
        let ordinal = component_index
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("shell component index overflow".into()))?;
        let child = format!("{key}:component:{ordinal}");
        ShellId::mint((self.profile.model_id)("shell", self.payload.id, &child))
            .map_err(CodecError::malformed)
    }

    fn body_roots(&self) -> Result<Vec<BodyRoot>, CodecError> {
        let has_multiple_roots = self.tables.roots.len() > 1;
        let mut roots = Vec::new();
        for (index, root) in self.tables.roots.iter().enumerate() {
            self.shape(root.shape)?;
            let transform = self.location(root.location)?;
            let root_ordinal = if has_multiple_roots {
                Some(
                    index
                        .checked_add(1)
                        .ok_or_else(|| CodecError::Malformed("root shape index overflow".into()))?,
                )
            } else {
                None
            };
            roots.push(BodyRoot {
                shape: root.shape,
                transform,
                reversed: is_reversed(root.orientation),
                root_ordinal,
            });
        }
        Ok(roots)
    }

    fn append_body(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        root: BodyRoot,
    ) -> Result<(), CodecError> {
        self.body_scope = root.transform;
        self.root_discriminator = root.root_ordinal;
        self.vertices.clear();
        self.edges.clear();
        let root_shape = self.shape(root.shape)?;
        let root_kind = root_shape.kind();
        if let TextTShapeGeometry::Edge {
            degenerated,
            representations,
            ..
        } = &root_shape.geometry
        {
            if root_shape.children.is_empty() {
                if !degenerated
                    && !representations.iter().any(|representation| {
                        matches!(representation, TextEdgeRepresentation::Curve3d { .. })
                    })
                {
                    return Err(CodecError::malformed(format_args!(
                        "unbounded edge TShape {} has no exact curve",
                        root.shape
                    )));
                }
                return Ok(());
            }
        }
        let body_key = self.topology_label(root.shape, Located::identity())?;
        let body_id = BodyId::mint((self.profile.model_id)("body", self.payload.id, &body_key))
            .map_err(CodecError::malformed)?;
        self.current_body = Some(body_id.clone());
        let kind = self.body_kind(root.shape)?.unwrap_or(BodyKind::General);
        let tessellation_start = ir.model.tessellations.len();
        let topology_start = RepeatableStarts::of(ir);
        let edge_start = ir.geometry.edges.len();
        let mut regions = Vec::new();
        self.append_shape_regions(
            ctx,
            ir,
            &body_id,
            RegionTraversal {
                shape_index: root.shape,
                transform: Located::identity(),
                reversed: root.reversed,
            },
            &mut regions,
        )?;
        retain_free_vertex_incidence(
            ir,
            &topology_start,
            edge_start,
            self.profile,
            &mut self.losses,
        );
        if ir.geometry.regions.len() == topology_start.regions {
            ir.model.tessellations.truncate(tessellation_start);
            return Ok(());
        }
        ir.geometry.bodies.push(Body {
            transform: (!is_identity(root.transform.transform)).then_some(root.transform.transform),
            ..Body::new(body_id.clone(), kind)
        });
        if matches!(
            root_kind,
            TextShapeKind::Compound | TextShapeKind::CompSolid
        ) {
            self.bind_topology(root_kind, root.shape, Located::identity(), body_id.as_str())?;
        }
        Ok(())
    }

    fn append_shape_regions(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        body: &BodyId,
        traversal: RegionTraversal,
        output: &mut Vec<RegionId>,
    ) -> Result<(), CodecError> {
        let RegionTraversal {
            shape_index,
            transform,
            reversed,
        } = traversal;
        let _depth = ctx.enter_nested("transfer FCStd topology nesting")?;
        let shape = self.shape(shape_index)?.clone();
        if matches!(
            shape.kind(),
            TextShapeKind::Compound | TextShapeKind::CompSolid
        ) {
            for child in &shape.children {
                self.append_shape_regions(
                    ctx,
                    ir,
                    body,
                    RegionTraversal {
                        shape_index: child.shape,
                        transform: self.compose(transform, self.location(child.location)?)?,
                        reversed: reversed ^ is_reversed(child.orientation),
                    },
                    output,
                )?;
            }
            return Ok(());
        }
        let key = self.topology_label(shape_index, transform)?;
        let region_id = RegionId::mint((self.profile.model_id)("region", self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        let mut shells = Vec::new();
        if shape.kind() == TextShapeKind::Solid {
            for child in &shape.children {
                if self.shape(child.shape)?.kind() != TextShapeKind::Shell {
                    continue;
                }
                let added = self.append_shell(ir, &region_id, child, transform, reversed)?;
                shells.extend(added);
            }
        } else {
            let added =
                self.append_shell_shape(ir, &region_id, shape_index, transform, reversed)?;
            shells.extend(added);
        }
        if !shells.is_empty() {
            ir.geometry
                .regions
                .push(Region::new(region_id.clone(), body.clone(), shells));
            if shape.kind() == TextShapeKind::Solid {
                self.bind_topology(
                    TextShapeKind::Solid,
                    shape_index,
                    transform,
                    region_id.as_str(),
                )?;
            }
            output.push(region_id);
        }
        Ok(())
    }

    fn append_shell(
        &mut self,
        ir: &mut CadIr,
        region: &RegionId,
        shell_use: &TextShapeUse,
        parent: Located,
        reversed: bool,
    ) -> Result<Vec<ShellId>, CodecError> {
        let transform = self.compose(parent, self.location(shell_use.location)?)?;
        self.append_shell_shape(
            ir,
            region,
            shell_use.shape,
            transform,
            reversed ^ is_reversed(shell_use.orientation),
        )
    }

    fn append_shell_shape(
        &mut self,
        ir: &mut CadIr,
        region: &RegionId,
        shape_index: usize,
        transform: Located,
        reversed: bool,
    ) -> Result<Vec<ShellId>, CodecError> {
        let shape = self.shape(shape_index)?.clone();
        let key = self.topology_label(shape_index, transform)?;
        let shell_id = ShellId::mint((self.profile.model_id)("shell", self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        if shape.kind() == TextShapeKind::Shell {
            let mut face_uses = Vec::new();
            for child in &shape.children {
                if self.shape(child.shape)?.kind() != TextShapeKind::Face {
                    continue;
                }
                self.note_zero_area_face(child, transform)?;
                face_uses.push(child);
            }
            if face_uses.is_empty() {
                return Err(CodecError::malformed(self.profile.empty_shell_message));
            }
            let components = self.face_components(&face_uses, transform)?;
            let mut shell_ids = Vec::new();
            for (component_index, component) in components.iter().enumerate() {
                let component_id = if component_index == 0 {
                    shell_id.clone()
                } else {
                    self.shell_component_id(&key, component_index)?
                };
                let mut wire_edges = Vec::new();
                let mut unstated = None;
                let coedge_start = ir.geometry.coedges.len();
                for &face_index in component {
                    let face = self.append_face(
                        ir,
                        &component_id,
                        face_uses[face_index],
                        transform,
                        reversed,
                        &mut wire_edges,
                    )?;
                    if face.is_none() {
                        unstated = Some(Unstated::Members);
                    }
                }
                retain_wire_edges(&ir.geometry.coedges[coedge_start..], &mut wire_edges);
                let mut shell = Shell::with_members(
                    component_id.clone(),
                    region.clone(),
                    wire_edges,
                    Vec::new(),
                );
                shell.unstated = unstated;
                ir.geometry.shells.push(shell);
                self.bind_topology(
                    TextShapeKind::Shell,
                    shape_index,
                    transform,
                    component_id.as_str(),
                )?;
                shell_ids.push(component_id);
            }
            return Ok(shell_ids);
        }
        let mut unstated = None;
        let mut wire_edges = Vec::new();
        let coedge_start = ir.geometry.coedges.len();
        match shape.kind() {
            TextShapeKind::Face => {
                let shape_use = TextShapeUse {
                    shape: shape_index,
                    orientation: TextOrientation::Forward,
                    location: 0.into(),
                };
                self.note_zero_area_face(&shape_use, transform)?;
                let face = self.append_face(
                    ir,
                    &shell_id,
                    &shape_use,
                    transform,
                    reversed,
                    &mut wire_edges,
                )?;
                if face.is_none() {
                    unstated = Some(Unstated::Members);
                }
            }
            TextShapeKind::Wire => {
                for child in &shape.children {
                    if self.shape(child.shape)?.kind() == TextShapeKind::Edge {
                        let edge = self.ensure_edge(ir, child, transform)?;
                        wire_edges.push(edge.id);
                    }
                }
            }
            TextShapeKind::Edge => {
                let edge_use = TextShapeUse {
                    shape: shape_index,
                    orientation: if reversed {
                        TextOrientation::Reversed
                    } else {
                        TextOrientation::Forward
                    },
                    location: 0.into(),
                };
                let edge = self.ensure_edge(ir, &edge_use, transform)?;
                wire_edges.push(edge.id);
            }
            TextShapeKind::Vertex => {
                let vertex_use = TextShapeUse {
                    shape: shape_index,
                    orientation: TextOrientation::Forward,
                    location: 0.into(),
                };
                let vertex = self.ensure_vertex(ir, &vertex_use, transform)?;
                ir.geometry.shells.push(Shell::with_members(
                    shell_id.clone(),
                    region.clone(),
                    wire_edges,
                    vec![vertex],
                ));
                return Ok(vec![shell_id]);
            }
            _ => {}
        }
        retain_wire_edges(&ir.geometry.coedges[coedge_start..], &mut wire_edges);
        if shape.kind() != TextShapeKind::Face && wire_edges.is_empty() {
            return Err(CodecError::malformed(self.profile.empty_shell_message));
        }
        let mut shell =
            Shell::with_members(shell_id.clone(), region.clone(), wire_edges, Vec::new());
        shell.unstated = unstated;
        ir.geometry.shells.push(shell);
        if shape.kind() == TextShapeKind::Wire {
            self.bind_topology(shape.kind(), shape_index, transform, shell_id.as_str())?;
        }
        Ok(vec![shell_id])
    }

    fn face_components(
        &self,
        face_uses: &[&TextShapeUse],
        parent: Located,
    ) -> Result<Vec<Vec<usize>>, CodecError> {
        let mut shared = Vec::new();
        for (position, face_use) in face_uses.iter().enumerate() {
            let face_transform = self.compose(parent, self.location(face_use.location)?)?;
            let face = self.shape(face_use.shape)?;
            for wire_use in &face.children {
                if self.shape(wire_use.shape)?.kind() != TextShapeKind::Wire {
                    continue;
                }
                let wire_transform =
                    self.compose(face_transform, self.location(wire_use.location)?)?;
                let wire = self.shape(wire_use.shape)?;
                for edge_use in &wire.children {
                    if self.shape(edge_use.shape)?.kind() != TextShapeKind::Edge {
                        continue;
                    }
                    let edge_transform =
                        self.compose(wire_transform, self.location(edge_use.location)?)?;
                    let edge_key = OccurrenceKey::new(
                        edge_use.shape,
                        self.compose(self.body_scope, edge_transform)?,
                    );
                    shared.push((position, edge_key));
                    let edge = self.shape(edge_use.shape)?;
                    for vertex_use in &edge.children {
                        if self.shape(vertex_use.shape)?.kind() != TextShapeKind::Vertex {
                            continue;
                        }
                        let vertex_transform =
                            self.compose(edge_transform, self.location(vertex_use.location)?)?;
                        let vertex_key = OccurrenceKey::new(
                            vertex_use.shape,
                            self.compose(self.body_scope, vertex_transform)?,
                        );
                        shared.push((position, vertex_key));
                    }
                }
            }
        }
        let labels = disjoint_set::labels(face_uses.len(), shared);
        Ok(disjoint_set::groups(&labels))
    }

    fn append_face(
        &mut self,
        ir: &mut CadIr,
        shell: &ShellId,
        face_use: &TextShapeUse,
        parent: Located,
        reversed: bool,
        wire_edges: &mut Vec<EdgeId>,
    ) -> Result<Option<FaceId>, CodecError> {
        let face_transform = self.compose(parent, self.location(face_use.location)?)?;
        let face_reversed = reversed ^ is_reversed(face_use.orientation);
        let shape = self.shape(face_use.shape)?.clone();
        let TextTShapeGeometry::Face {
            tolerance,
            surface,
            location,
            triangulation,
            ..
        } = shape.geometry
        else {
            return Ok(None);
        };
        let surface_transform = self.compose(face_transform, self.location(location)?)?;
        let occurrence_key = self.topology_label(face_use.shape, face_transform)?;
        let (face_key, first_use) = self.face_use_key(&occurrence_key, shell, face_reversed)?;
        let face_id = FaceId::mint((self.profile.model_id)("face", self.payload.id, &face_key))
            .map_err(CodecError::malformed)?;
        // OCCT triangulation nodes are already expressed in the face's surface-location frame.
        // Only the owning topological face placement remains to be applied here.
        let located_triangulation = triangulation
            .map(|index| {
                let triangulation = index.resolve(self.tables.triangulations)?;
                let index = index.index();
                let mesh = TessellationMesh::from_list_lanes(
                    triangulation.nodes().to_vec(),
                    triangulation.triangles().to_vec(),
                    triangulation.normals().map(<[_]>::to_vec),
                )?;
                let id = TessellationId::mint((self.profile.model_id)(
                    "tessellation",
                    self.payload.id,
                    &format!("{index}@{face_key}"),
                ))
                .map_err(CodecError::malformed)?;
                let mesh = Tessellation::from_parts(id, mesh, Vec::new())
                    .map_err(|error| {
                        CodecError::malformed(format_args!("invalid triangulation: {error}"))
                    })?
                    .with_admitted_chordal_deflection(Some(triangulation.deflection))
                    .placed(face_transform.transform)
                    .map_err(|error| {
                        CodecError::malformed(format_args!(
                            "triangulation of face {}: {error}",
                            face_use.shape
                        ))
                    })?;
                let scale = uniform_scale(face_transform.transform)?;
                Ok::<_, CodecError>((index, triangulation, mesh, scale))
            })
            .transpose()?;
        // A left-handed OCCT frame turns the neutral surface normal around, so
        // the face's sense against it turns too; its wires keep their sense.
        let mut normal_reversed = false;
        let surface_id = if let Some(surface) = surface {
            normal_reversed = surface.resolve(self.tables.surfaces)?.normal_reversed();
            let mut support = surface.resolve(self.tables.surfaces)?;
            let mut trimmed_layers = 0_usize;
            while let TextSurface::Trimmed { basis, .. } = support {
                trimmed_layers = trimmed_layers.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("trimmed surface depth overflow".into())
                })?;
                support = basis.surface();
            }
            self.located_surface(
                ir,
                surface.index(),
                trimmed_layers,
                surface_transform.transform,
            )?
        } else if let Some((index, triangulation, mesh, deflection_scale)) = &located_triangulation
        {
            let key = format!("triangulation:{index}@{occurrence_key}");
            let id = SurfaceId::mint((self.profile.model_id)("surface", self.payload.id, &key))
                .map_err(CodecError::malformed)?;
            let new_surface = !self.emitted_surfaces.contains(&id);
            if new_surface {
                self.emitted_surfaces.insert(
                    SurfaceId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?,
                );

                ir.geometry.surfaces.push(Surface {
                    source_object: Some(self.source_association()?),
                    ..Surface::new(
                        SurfaceId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
                            PolygonalSurface::from_scaled_deflection(
                                mesh.vertices(),
                                mesh.triangles(),
                                triangulation.deflection,
                                *deflection_scale,
                            )
                            .map_err(|error| CodecError::Malformed(error.to_string()))?,
                        )),
                    )
                });
            }
            id
        } else {
            self.losses.push((self.profile.make_loss)(BrepLoss::FaceSurfaceUnstated {
                message: format!(
                    "payload {} face shape {} states no surface and no triangulation: the face is not stated",
                    self.payload.id, face_use.shape,
                ),
            }));
            return Ok(None);
        };
        if let Some((index, _, mesh, _)) = located_triangulation {
            self.emitted_triangulations.insert(index);
            let faces =
                vec![FaceId::mint(face_id.as_str().to_owned()).map_err(CodecError::malformed)?];
            ir.model.tessellations.push(
                mesh.with_of(match self.current_body.as_ref() {
                    Some(body) => Meshed::Body {
                        body: BodyId::mint(body.as_str().to_owned())
                            .map_err(CodecError::malformed)?,
                        faces,
                    },
                    None => Meshed::Unresolved,
                })
                .with_source_object(Some(self.source_association()?)),
            );
        }
        let mut loops = Vec::new();
        let mut unbounding_wires = Vec::new();
        let mut loop_index = 0_usize;
        for wire_use in &shape.children {
            if self.shape(wire_use.shape)?.kind() != TextShapeKind::Wire {
                continue;
            }
            let current_loop_index = loop_index;
            loop_index = loop_index
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("face loop index overflow".into()))?;
            let wire_transform = self.compose(face_transform, self.location(wire_use.location)?)?;
            let wire = self.shape(wire_use.shape)?.clone();
            let mut edge_uses = Vec::new();
            let mut non_boundary_count = 0_usize;
            for child in &wire.children {
                if self.shape(child.shape)?.kind() != TextShapeKind::Edge {
                    continue;
                }
                if is_boundary(wire_use.orientation) && is_boundary(child.orientation) {
                    edge_uses.push(child.clone());
                } else {
                    let edge = self.ensure_edge(ir, child, wire_transform)?;
                    wire_edges.push(edge.id);
                    non_boundary_count = non_boundary_count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("non-boundary edge count overflow".into())
                    })?;
                }
            }
            if non_boundary_count > 0 {
                self.losses.push((self.profile.make_loss)(BrepLoss::NonBoundaryIncidenceRetained {
                    message: format!(
                        "face {face_id} wire {} retains {non_boundary_count} non-boundary edge use(s) as edge geometry; face incidence remains native",
                        wire_use.shape,
                    ),
                }));
            }
            let wire_reversed = face_reversed ^ is_reversed(wire_use.orientation);
            if wire_reversed {
                edge_uses.reverse();
            }
            if edge_uses.is_empty() {
                unbounding_wires.push(wire_use.shape.to_string());
                continue;
            }
            let loop_ordinal = current_loop_index
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("face loop index overflow".into()))?;
            let loop_key = format!("{face_key}:{loop_ordinal}");
            let loop_id = LoopId::mint((self.profile.model_id)("loop", self.payload.id, &loop_key))
                .map_err(CodecError::malformed)?;
            let mut coedge_ids = Vec::new();
            for index in 0..edge_uses.len() {
                let coedge_ordinal = index
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("loop coedge index overflow".into()))?;
                let key = format!("{face_key}:{loop_ordinal}:{coedge_ordinal}");
                coedge_ids.push(
                    CoedgeId::mint((self.profile.model_id)("coedge", self.payload.id, &key))
                        .map_err(CodecError::malformed)?,
                );
            }
            let mut placed_uses = Vec::new();
            for (index, edge_use) in edge_uses.iter().enumerate() {
                let edge_transform =
                    self.compose(wire_transform, self.location(edge_use.location)?)?;
                let edge = self.ensure_edge(ir, edge_use, wire_transform)?;
                let pcurve =
                    self.face_pcurve(edge_use, edge_transform, surface, surface_transform)?;
                let id: CoedgeId = coedge_ids[index].clone();
                let use_sense = sense(is_reversed(edge_use.orientation) ^ wire_reversed);
                ir.geometry.coedges.push(Coedge {
                    pcurves: pcurve
                        .into_iter()
                        .map(|(pcurve, edge_interval)| match edge_interval {
                            Some(interval) => PcurveUse::over(
                                pcurve,
                                interval.map(FiniteReal::get),
                                use_sense == Sense::Reversed,
                            )
                            .map_err(CodecError::malformed),
                            None => Ok(PcurveUse::new(pcurve)),
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?,
                    ..Coedge::new(id.clone(), loop_id.clone(), edge.id.clone(), id, use_sense)
                });
                placed_uses.push((edge, use_sense));
            }
            let ends = placed_uses
                .iter()
                .map(|(edge, use_sense)| edge.oriented_ends(*use_sense))
                .collect::<Vec<_>>();
            let ring = loop_order(&ends)
                .unwrap_or_else(|_| (0..ends.len()).collect())
                .into_iter()
                .map(|position| coedge_ids[position].clone())
                .collect();
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(ring, Vec::new()).map_err(|error| {
                        CodecError::malformed(format_args!(
                            "FCStd face {face_id} loop {loop_ordinal} has invalid ring: {error}",
                        ))
                    })?,
                ),
            });
            if first_use {
                self.bind_topology(
                    TextShapeKind::Wire,
                    wire_use.shape,
                    wire_transform,
                    loop_id.as_str(),
                )?;
            }
            loops.push(loop_id);
        }
        let support_geometry = if loops.is_empty() {
            self.positions
                .surface(ir, &surface_id)
                .map(|surface| &surface.geometry)
        } else {
            None
        };
        let (face_loops, unstated_on) =
            cadmpeg_ir::topology::FaceLoops::unspecified_on(loops, support_geometry);
        if let Some(kind) = unstated_on {
            let wires = if unbounding_wires.is_empty() {
                String::new()
            } else {
                format!(
                    " (wire shape {} holds no boundary edge use)",
                    unbounding_wires.join(", ")
                )
            };
            self.losses.push((self.profile.make_loss)(BrepLoss::FaceBoundaryUnstated {
                message: format!(
                    "payload {} face shape {} states no boundary wire{wires} on a {kind}, which no face covers whole: face {face_id} is stated partial",
                    self.payload.id, face_use.shape,
                ),
            }));
        }
        ir.geometry.faces.push(Face {
            tolerance: PositiveLength::from_assigned_real(tolerance),
            ..Face::new(
                face_id.clone(),
                shell.clone(),
                surface_id,
                sense(face_reversed ^ normal_reversed),
                face_loops,
            )
        });
        if first_use {
            self.bind_topology(
                TextShapeKind::Face,
                face_use.shape,
                face_transform,
                face_id.as_str(),
            )?;
        }
        Ok(Some(face_id))
    }

    fn face_use_key(
        &mut self,
        occurrence: &str,
        shell: &ShellId,
        reversed: bool,
    ) -> Result<(String, bool), CodecError> {
        let uses = self.face_uses.entry(occurrence.to_owned()).or_default();
        let position = match uses
            .iter()
            .position(|(used, sense)| used == shell && *sense == reversed)
        {
            Some(position) => position,
            None => {
                let position = uses.len();
                uses.push((shell.clone(), reversed));
                position
            }
        };
        Ok(match position {
            0 => (occurrence.to_owned(), true),
            position => {
                let ordinal = position
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("face use index overflow".into()))?;
                (format!("{occurrence}~use{ordinal}"), false)
            }
        })
    }

    fn ensure_edge(
        &mut self,
        ir: &mut CadIr,
        edge_use: &TextShapeUse,
        parent: Located,
    ) -> Result<PlacedEdge, CodecError> {
        let transform = self.compose(parent, self.location(edge_use.location)?)?;
        let key = OccurrenceKey::new(edge_use.shape, self.compose(self.body_scope, transform)?);
        if let Some(placed) = self.edges.get(&key) {
            let placed = placed.clone();
            self.bind_topology(
                TextShapeKind::Edge,
                edge_use.shape,
                transform,
                placed.id.as_str(),
            )?;
            return Ok(placed);
        }
        let shape = self.shape(edge_use.shape)?.clone();
        let TextTShapeGeometry::Edge {
            tolerance,
            degenerated,
            representations,
            ..
        } = shape.geometry
        else {
            return Err(CodecError::malformed(format_args!(
                "TShape {} is not an edge",
                edge_use.shape
            )));
        };
        let (start_use, end_use) = edge_endpoint_uses(edge_use.shape, &shape.children)?;
        let start = self.ensure_vertex(ir, start_use, transform)?;
        let end = self.ensure_vertex(ir, end_use, transform)?;
        let label = self.topology_label(edge_use.shape, transform)?;
        let id = EdgeId::mint((self.profile.model_id)("edge", self.payload.id, &label))
            .map_err(CodecError::malformed)?;
        let curve_representation =
            select_exact_curve_representation(edge_use.shape, &representations, &self.tables)?;
        let polygon_representation = if curve_representation.is_none() {
            unique_fallback_polygon_representation(edge_use.shape, &representations)?
        } else {
            None
        };
        let curve = if degenerated {
            None
        } else if let Some((
            _,
            TextEdgeRepresentation::Curve3d {
                curve, location, ..
            },
        )) = curve_representation
        {
            let carrier_transform = self.compose(transform, self.location(*location)?)?;
            Some(self.located_curve(ir, *curve, carrier_transform.transform)?)
        } else if let Some((ordinal, representation)) = polygon_representation {
            Some(self.polygon_curve(ir, &id, ordinal, representation, transform)?)
        } else {
            None
        };
        let param_range = if let Some(range) =
            curve_representation.and_then(|(_, representation)| representation.parameter_range())
        {
            Some(range)
        } else if let Some((_, representation)) = polygon_representation {
            polygon_parameters(self.tables, representation)?
                .and_then(|parameters| parameters.first().zip(parameters.last()))
                .map(|(&start, &end)| [start, end])
        } else {
            None
        };
        let subset_range = curve_representation
            .and_then(|(_, representation)| match representation {
                TextEdgeRepresentation::Curve3d { curve, .. } => Some(*curve),
                _ => None,
            })
            .and_then(|source| {
                let base = CurveId::mint((self.profile.model_id)(
                    "curve",
                    self.payload.id,
                    &format!("{source}"),
                ))
                .ok()?;
                occt_subset_local_range(ir, self.positions, &base, param_range?)
            });
        let param_range = match subset_range {
            Some(range) => Some(range),
            None => curve
                .as_ref()
                .and_then(|curve| self.positions.curve(ir, curve))
                .and_then(|curve| curve.geometry.solved())
                .map_or(param_range, |curve| {
                    normalize_occt_curve_range(curve, param_range)
                }),
        };
        let placed = PlacedEdge {
            id: id.clone(),
            start: start.clone(),
            end: end.clone(),
        };
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            tolerance: PositiveLength::from_assigned_real(tolerance),
            ..Edge::new(
                id.clone(),
                cadmpeg_ir::topology::EdgeCarrier::from_finite_parts(curve, param_range)
                    .map_err(CodecError::malformed)?,
            )
        });
        self.bind_topology(TextShapeKind::Edge, edge_use.shape, transform, id.as_str())?;
        self.edges.insert(key, placed.clone());
        Ok(placed)
    }

    fn polygon_curve(
        &mut self,
        ir: &mut CadIr,
        edge: &EdgeId,
        ordinal: usize,
        representation: &TextEdgeRepresentation,
        transform: Located,
    ) -> Result<CurveId, CodecError> {
        let carrier_transform = self
            .compose(transform, self.location(representation.location())?)?
            .transform;
        let scale = uniform_scale(carrier_transform)?;
        let IndexedPolygon {
            mut samples,
            deflection,
        } = match representation {
            TextEdgeRepresentation::Polygon3d { polygon, .. } => {
                let polygon = polygon
                    .checked_sub(1)
                    .and_then(|index| self.tables.polygons3d.get(index))
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!("missing 3D polygon {polygon}"))
                    })?;
                IndexedPolygon::try_new(
                    polygon.nodes.clone(),
                    polygon.parameters.clone(),
                    polygon.deflection,
                )?
            }
            TextEdgeRepresentation::PolygonOnTriangulation {
                polygon,
                triangulation,
                ..
            } => self.indexed_polygon(*polygon, *triangulation)?,
            TextEdgeRepresentation::PolygonPair {
                polygons,
                triangulation,
                ..
            } => self.indexed_polygon(polygons[0], *triangulation)?,
            _ => {
                return Err(CodecError::Malformed(
                    "non-polygon edge representation reached polygon transfer".into(),
                ));
            }
        };
        let next_ordinal = ordinal
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("polygon curve index overflow".into()))?;
        let id = CurveId::mint(format!("{}:polygon:{next_ordinal}", edge.as_str()))
            .map_err(CodecError::malformed)?;
        ir.geometry.curves.push(Curve {
            source_object: Some(self.source_association()?),
            ..Curve::new(
                CurveId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?,
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline({
                    place_polyline_samples(&mut samples, carrier_transform)?;
                    PolylineCurve::from_scaled_deflection(samples, deflection, scale)
                        .map_err(|error| CodecError::Malformed(error.to_string()))?
                })),
            )
        });
        if let TextEdgeRepresentation::PolygonPair {
            polygons,
            triangulation,
            ..
        } = representation
        {
            // discarded-value: validate the secondary seam polygon bounds without emitting an unreferenced curve.
            let _ = self.indexed_polygon(polygons[1], *triangulation)?;
        }
        Ok(id)
    }

    fn indexed_polygon(
        &self,
        index: usize,
        triangulation_index: usize,
    ) -> Result<IndexedPolygon, CodecError> {
        let polygon = index
            .checked_sub(1)
            .and_then(|index| self.tables.polygons_on_triangulations.get(index))
            .ok_or_else(|| {
                CodecError::malformed(format_args!("missing polygon on triangulation {index}"))
            })?;
        let triangulation = triangulation_index
            .checked_sub(1)
            .and_then(|index| self.tables.triangulations.get(index))
            .ok_or_else(|| {
                CodecError::malformed(format_args!("missing triangulation {triangulation_index}"))
            })?;
        let mut points = Vec::new();
        for node in &polygon.nodes {
            let point = usize::try_from(*node)
                .ok()
                .and_then(|node| node.checked_sub(1))
                .and_then(|node| triangulation.nodes().get(node).copied())
                .ok_or_else(|| {
                    CodecError::Malformed("polygon-on-triangulation node is out of bounds".into())
                })?;
            points.push(point);
        }
        let parameters = polygon.parameters.clone();
        IndexedPolygon::try_new(points, parameters, polygon.deflection)
    }

    fn ensure_vertex(
        &mut self,
        ir: &mut CadIr,
        vertex_use: &TextShapeUse,
        parent: Located,
    ) -> Result<VertexId, CodecError> {
        let transform = self.compose(parent, self.location(vertex_use.location)?)?;
        let key = OccurrenceKey::new(vertex_use.shape, self.compose(self.body_scope, transform)?);
        if let Some(id) = self.vertices.get(&key) {
            let id: VertexId = id.clone();
            self.bind_topology(
                TextShapeKind::Vertex,
                vertex_use.shape,
                transform,
                id.as_str(),
            )?;
            return Ok(id);
        }
        let shape = self.shape(vertex_use.shape)?;
        let TextTShapeGeometry::Vertex {
            tolerance, point, ..
        } = shape.geometry
        else {
            return Err(CodecError::malformed(format_args!(
                "TShape {} is not a vertex",
                vertex_use.shape
            )));
        };
        let label = self.topology_label(vertex_use.shape, transform)?;
        let point_id = PointId::mint((self.profile.model_id)("point", self.payload.id, &label))
            .map_err(CodecError::malformed)?;
        let vertex_id = VertexId::mint((self.profile.model_id)("vertex", self.payload.id, &label))
            .map_err(CodecError::malformed)?;
        let Some(position) = transform.transform.apply_point(point.get()) else {
            return Err(CodecError::malformed(format_args!(
                "placed vertex {} position contains a non-finite coordinate",
                vertex_use.shape
            )));
        };
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            position,
            Some(self.source_association()?),
        ));
        ir.geometry.vertices.push(Vertex {
            tolerance: positive_tolerance(
                tolerance.get() * uniform_scale(transform.transform)?.get(),
            ),
            ..Vertex::new(vertex_id.clone(), point_id)
        });
        self.bind_topology(
            TextShapeKind::Vertex,
            vertex_use.shape,
            transform,
            vertex_id.as_str(),
        )?;
        let cached_id =
            VertexId::mint(vertex_id.as_str().to_owned()).map_err(CodecError::malformed)?;
        self.vertices.insert(key, cached_id);
        Ok(vertex_id)
    }

    fn located_curve(
        &mut self,
        ir: &mut CadIr,
        source: usize,
        transform: Transform,
    ) -> Result<CurveId, CodecError> {
        let base_key = format!("{source}");
        let base_id = CurveId::mint((self.profile.model_id)("curve", self.payload.id, &base_key))
            .map_err(CodecError::malformed)?;
        if is_identity(transform) {
            return Ok(base_id);
        }
        let key = format!("{}@{}", source, transform_digest(transform));
        let id = CurveId::mint((self.profile.model_id)("curve", self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        let cached_id = CurveId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?;
        if self.emitted_curves.insert(cached_id) {
            let base = self.positions.curve(ir, &base_id).ok_or_else(|| {
                CodecError::malformed(format_args!("missing curve table entry {source}"))
            })?;
            let source_object = base.source_object.clone();
            let construction = ProceduralCurveId::compose(
                &cadmpeg_ir::identity_namespace!("fcstd", "model", "curve"),
                id.key().colon(cadmpeg_ir::identity_key!("construction")),
            );
            let placed = transform_curve(&base.geometry, transform)?;
            let unsolved = placed.is_none();
            let geometry = placed.unwrap_or_else(|| CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            });
            ir.geometry.curves.push(Curve {
                source_object,
                ..Curve::new(id.clone(), geometry)
            });
            if unsolved {
                let admission = match self.procedural_admission.take() {
                    Some(admission) => admission,
                    None => cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry),
                };
                self.procedural_admission
                    .insert(admission)
                    .add(
                        &mut ir.geometry,
                        &id,
                        ProceduralCurve::new(
                            construction,
                            ProceduralCurveDefinition::Replica {
                                source: base_id,
                                transform,
                            },
                        ),
                    )?
                    .map_err(|error| CodecError::malformed(error.to_string()))?;
            }
        }
        Ok(id)
    }

    fn located_surface(
        &mut self,
        ir: &mut CadIr,
        source: usize,
        trimmed_layers: usize,
        transform: Transform,
    ) -> Result<SurfaceId, CodecError> {
        let mut base_key = source.to_string();
        let mut base_id = SurfaceId::mint((self.profile.model_id)(
            "surface",
            self.payload.id,
            &base_key,
        ))
        .map_err(CodecError::malformed)?;
        for _ in 0..trimmed_layers {
            let wrapper = self
                .positions
                .surface_index(ir, &base_id)
                .map(|index| &mut ir.geometry.surfaces[index])
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("missing trimmed surface {base_id}"))
                })?;
            wrapper
                .source_object
                .get_or_insert(self.source_association()?)
                .geometry_role = Some(cadmpeg_ir::SourceGeometryRole::Support);
            base_key.push_str(":basis");
            base_id = SurfaceId::mint((self.profile.model_id)(
                "surface",
                base_id.as_str(),
                "basis",
            ))
            .map_err(CodecError::malformed)?;
        }
        if is_identity(transform) {
            return Ok(base_id);
        }
        let key = format!("{}@{}", base_key, transform_digest(transform));
        let id = SurfaceId::mint((self.profile.model_id)("surface", self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        let cached_id = SurfaceId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?;
        if self.emitted_surfaces.insert(cached_id) {
            let base = self.positions.surface(ir, &base_id).ok_or_else(|| {
                CodecError::malformed(format_args!("missing surface table entry {source}"))
            })?;
            let geometry = transform_surface(&base.geometry, transform)?;
            let source_object = base.source_object.clone();
            let has_procedural_construction = base.geometry.procedural_construction().is_some();
            ir.geometry.surfaces.push(Surface {
                source_object,
                ..Surface::new(id.clone(), geometry)
            });
            if has_procedural_construction {
                let admission = match self.procedural_admission.take() {
                    Some(admission) => admission,
                    None => cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry),
                };
                self.procedural_admission
                    .insert(admission)
                    .add(
                        &mut ir.geometry,
                        &id.clone(),
                        ProceduralSurface::new(
                            ProceduralSurfaceId::compose(
                                &cadmpeg_ir::identity_namespace!("fcstd", "model", "surface"),
                                id.key().colon(cadmpeg_ir::identity_key!("construction")),
                            ),
                            ProceduralSurfaceDefinition::Replica {
                                source: base_id,
                                transform,
                            },
                            None,
                        ),
                    )?
                    .map_err(|error| CodecError::malformed(error.to_string()))?;
            }
        }
        Ok(id)
    }

    fn note_zero_area_face(
        &mut self,
        face_use: &TextShapeUse,
        parent: Located,
    ) -> Result<(), CodecError> {
        let face_transform = self.compose(parent, self.location(face_use.location)?)?;
        let face = self.shape(face_use.shape)?;
        let TextTShapeGeometry::Face {
            surface: Some(surface),
            location,
            ..
        } = face.geometry
        else {
            return Ok(());
        };
        let surface_transform = self.compose(face_transform, self.location(location)?)?;
        if self.encloses_no_area(face, face_transform, surface, surface_transform)? {
            self.losses.push((self.profile.make_loss)(BrepLoss::ZeroAreaSeamFace {
                message: format!(
                    "payload {} face shape {} runs each boundary wire out and back along one seam edge on one parameter-space curve, so it encloses no (u, v) area: the face is kept as stored",
                    self.payload.id, face_use.shape,
                ),
            }));
        }
        Ok(())
    }

    fn encloses_no_area(
        &self,
        face: &TextTShape,
        face_transform: Located,
        surface: crate::TableRef<TextSurface>,
        surface_transform: Located,
    ) -> Result<bool, CodecError> {
        let mut wires = 0_usize;
        for wire_use in &face.children {
            if self.shape(wire_use.shape)?.kind() != TextShapeKind::Wire {
                continue;
            }
            if !is_boundary(wire_use.orientation) {
                continue;
            }
            let wire_transform = self.compose(face_transform, self.location(wire_use.location)?)?;
            let mut uses = Vec::new();
            for child in &self.shape(wire_use.shape)?.children {
                if self.shape(child.shape)?.kind() == TextShapeKind::Edge
                    && is_boundary(child.orientation)
                {
                    uses.push(child);
                }
            }
            let [first, second] = uses.as_slice() else {
                return Ok(false);
            };
            if first.shape != second.shape
                || first.location != second.location
                || is_reversed(first.orientation) == is_reversed(second.orientation)
            {
                return Ok(false);
            }
            let TextTShapeGeometry::Edge {
                representations, ..
            } = &self.shape(first.shape)?.geometry
            else {
                return Ok(false);
            };
            let edge_transform = self.compose(wire_transform, self.location(first.location)?)?;
            let PcurveSelection::Selected(_, TextEdgeRepresentation::PcurvePair { curves, .. }) =
                select_pcurve_representation(
                    representations,
                    &self.tables,
                    &self.locations,
                    edge_transform,
                    surface.index(),
                    surface_transform,
                )?
            else {
                return Ok(false);
            };
            let first_curve = curves[0]
                .checked_sub(1)
                .and_then(|index| self.tables.curve2ds.get(index))
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("missing 2D curve {}", curves[0]))
                })?;
            let second_curve = curves[1]
                .checked_sub(1)
                .and_then(|index| self.tables.curve2ds.get(index))
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("missing 2D curve {}", curves[1]))
                })?;
            if first_curve != second_curve {
                return Ok(false);
            }
            wires = wires
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("face wire count overflow".into()))?;
        }
        Ok(wires > 0)
    }

    fn face_pcurve(
        &mut self,
        edge_use: &TextShapeUse,
        edge_transform: Located,
        surface: Option<crate::TableRef<TextSurface>>,
        surface_transform: Located,
    ) -> Result<Option<FacePcurve>, CodecError> {
        let Some(surface) = surface else {
            return Ok(None);
        };
        let TextTShapeGeometry::Edge {
            representations, ..
        } = &self.shape(edge_use.shape)?.geometry
        else {
            return Ok(None);
        };
        let selection = select_pcurve_representation(
            representations,
            &self.tables,
            &self.locations,
            edge_transform,
            surface.index(),
            surface_transform,
        )?;
        let (index, representation) = match selection {
            PcurveSelection::Missing => return Ok(None),
            PcurveSelection::Selected(index, representation) => (index, representation),
            PcurveSelection::AmbiguousLocation => {
                self.losses.push((self.profile.make_loss)(BrepLoss::PcurveLocationAmbiguous {
                    message: format!(
                        "edge TShape {} has equal-matrix pcurves but no matching native location chain",
                        edge_use.shape,
                    ),
                }));
                return Ok(None);
            }
        };
        let reversed = is_reversed(edge_use.orientation);
        let secondary = match representation {
            TextEdgeRepresentation::Pcurve { .. } => false,
            TextEdgeRepresentation::PcurvePair { .. } => reversed,
            _ => return Ok(None),
        };
        let Some(&parameter_range) = self.pcurve_ranges.get(&(edge_use.shape, index, secondary))
        else {
            return Ok(None);
        };
        Ok(Some((
            self.pcurve_id(edge_use.shape, index, secondary)?,
            bounded_pcurve_range(parameter_range),
        )))
    }

    fn body_kind(&self, index: usize) -> Result<Option<BodyKind>, CodecError> {
        let mut shared = None;
        let mut pending = vec![(index, Located::identity())];
        let mut visited = HashSet::default();
        while let Some((index, local)) = pending.pop() {
            if !visited.insert(index) {
                continue;
            }
            let shape = self.shape(index)?;
            let kind = match shape.kind() {
                TextShapeKind::Solid => {
                    let mut kind = (!shape.children.is_empty()).then_some(BodyKind::Solid);
                    for child in &shape.children {
                        if self.shape(child.shape)?.kind() != TextShapeKind::Shell {
                            kind = None;
                            break;
                        }
                        let shell = self.compose(local, self.location(child.location)?)?;
                        if !self.shell_closed(child.shape, shell)? {
                            kind = Some(BodyKind::Sheet);
                        }
                    }
                    kind.unwrap_or(BodyKind::General)
                }
                TextShapeKind::Wire | TextShapeKind::Edge | TextShapeKind::Vertex => BodyKind::Wire,
                TextShapeKind::Shell | TextShapeKind::Face => BodyKind::Sheet,
                TextShapeKind::Compound | TextShapeKind::CompSolid => {
                    for child in &shape.children {
                        pending.push((
                            child.shape,
                            self.compose(local, self.location(child.location)?)?,
                        ));
                    }
                    continue;
                }
            };
            match shared {
                None => shared = Some(kind),
                Some(existing) if existing == kind => {}
                Some(_) => return Ok(Some(BodyKind::General)),
            }
        }
        Ok(shared)
    }

    fn shell_closed(&self, index: usize, shell: Located) -> Result<bool, CodecError> {
        let mut uses = EdgeBalance::default();
        for face_use in &self.shape(index)?.children {
            let face_transform = self.compose(shell, self.location(face_use.location)?)?;
            let face_reversed = is_reversed(face_use.orientation);
            for wire_use in &self.shape(face_use.shape)?.children {
                let wire = self.shape(wire_use.shape)?;
                if wire.kind() != TextShapeKind::Wire || !is_boundary(wire_use.orientation) {
                    continue;
                }
                let wire_transform =
                    self.compose(face_transform, self.location(wire_use.location)?)?;
                let wire_reversed = face_reversed ^ is_reversed(wire_use.orientation);
                for edge_use in wire
                    .children
                    .iter()
                    .filter(|child| is_boundary(child.orientation))
                {
                    if let TextTShapeGeometry::Edge {
                        degenerated: false, ..
                    } = self.shape(edge_use.shape)?.geometry
                    {
                        let edge_transform =
                            self.compose(wire_transform, self.location(edge_use.location)?)?;
                        let reversed = is_reversed(edge_use.orientation) ^ wire_reversed;
                        uses.add(
                            OccurrenceKey::new(edge_use.shape, edge_transform),
                            if reversed {
                                Sense::Reversed
                            } else {
                                Sense::Forward
                            },
                        );
                    }
                }
            }
        }
        Ok(uses.closes() == Some(true))
    }

    fn shape(&self, index: usize) -> Result<&TextTShape, CodecError> {
        self.tables.tshapes.resolve(index)
    }

    fn topology_label(&self, shape: usize, local: Located) -> Result<String, CodecError> {
        let label = occurrence_label(shape, self.compose(self.body_scope, local)?);
        Ok(match self.root_discriminator {
            Some(ordinal) => format!("{label}~root{ordinal}"),
            None => label,
        })
    }
}

fn polygon_parameters<'a>(
    tables: Tables<'a>,
    representation: &TextEdgeRepresentation,
) -> Result<Option<&'a [FiniteReal]>, CodecError> {
    match representation {
        TextEdgeRepresentation::Polygon3d { polygon, .. } => polygon
            .checked_sub(1)
            .and_then(|index| tables.polygons3d.get(index))
            .map(|polygon| polygon.parameters.as_deref())
            .ok_or_else(|| CodecError::malformed(format_args!("missing 3D polygon {polygon}"))),
        TextEdgeRepresentation::PolygonOnTriangulation { polygon, .. } => polygon
            .checked_sub(1)
            .and_then(|index| tables.polygons_on_triangulations.get(index))
            .map(|polygon| polygon.parameters.as_deref())
            .ok_or_else(|| {
                CodecError::malformed(format_args!("missing polygon on triangulation {polygon}"))
            }),
        TextEdgeRepresentation::PolygonPair {
            polygons: [polygon, _],
            ..
        } => polygon
            .checked_sub(1)
            .and_then(|index| tables.polygons_on_triangulations.get(index))
            .map(|polygon| polygon.parameters.as_deref())
            .ok_or_else(|| {
                CodecError::malformed(format_args!("missing polygon on triangulation {polygon}"))
            }),
        _ => Ok(None),
    }
}

fn face_support_surface(mut surface: &TextSurface) -> &TextSurface {
    while let TextSurface::Trimmed { basis, .. } = surface {
        surface = basis.surface();
    }
    surface
}

fn bounded_pcurve_range(range: Option<[FiniteReal; 2]>) -> Option<[FiniteReal; 2]> {
    range.filter(|range| range[0] < range[1])
}

fn snap_range_to_domain(
    range: [FiniteReal; 2],
    domain: IncreasingParameterInterval,
    tolerances: [f64; 2],
) -> Option<[FiniteReal; 2]> {
    let neighborhood = 0.25 * domain.upper() - 0.25 * domain.lower();
    let allowances = tolerances.map(|tolerance| tolerance.min(neighborhood));
    let [start, end] = range.map(|parameter| snap_to_domain(parameter.get(), domain, allowances));
    Some([FiniteReal::new(start)?, FiniteReal::new(end)?])
}

fn normalize_pcurve_parameter_range(
    geometry: &PcurveGeometry,
    range: Option<[FiniteReal; 2]>,
) -> Option<[FiniteReal; 2]> {
    let range = range?;
    let domain = match geometry {
        PcurveGeometry::Nurbs { nurbs } if nurbs.periodic() => return Some(range),
        PcurveGeometry::Nurbs { nurbs } => {
            cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
                nurbs.degree(),
                nurbs.knots(),
                nurbs.pole_rows().count(),
            )?
        }
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            let stated = trimmed_pcurve.parameter_range().endpoints();
            let Some(domain) = IncreasingParameterInterval::new(stated) else {
                return Some(range);
            };
            domain
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            let basis = offset_pcurve.basis();
            return normalize_pcurve_parameter_range(basis, Some(range));
        }
        PcurveGeometry::Transformed(placed) => {
            return normalize_pcurve_parameter_range(placed.basis(), Some(range));
        }
        _ => return Some(range),
    };
    let scale = range
        .into_iter()
        .map(FiniteReal::get)
        .chain(domain.endpoints())
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    let tolerance = scale * EPS_TOPOLOGY_TRANSFER_GEOMETRY;
    snap_range_to_domain(range, domain, [tolerance; 2])
}

fn transformed_pcurve_geometry(
    geometry: PcurveGeometry,
    affine: Option<SurfaceParameterAffine>,
) -> Option<PcurveGeometry> {
    let Some(affine) = affine else {
        return Some(geometry);
    };
    if affine
        == (SurfaceParameterAffine {
            u_scale: 1.0,
            u_offset: 0.0,
            v_scale: 1.0,
            v_offset: 0.0,
        })
    {
        return Some(geometry);
    }
    Some(PcurveGeometry::Transformed(
        cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(
            Box::new(geometry),
            Transform2::affine([
                [affine.u_scale, 0.0, affine.u_offset],
                [0.0, affine.v_scale, affine.v_offset],
            ])?,
        )
        .ok()?,
    ))
}

fn positive_tolerance(value: f64) -> Option<cadmpeg_ir::scalar::PositiveLength> {
    cadmpeg_ir::scalar::PositiveLength::new(value)
}

#[derive(Debug)]
pub(crate) enum PcurveGeometryError {
    Nurbs(NurbsError),
    Resource(CodecError),
}

fn pcurve_loss(
    make_loss: &dyn Fn(BrepLoss) -> LossNote,
    payload_id: &str,
    curve_index: usize,
    error: Option<&PcurveGeometryError>,
) -> LossNote {
    let message = match error {
        Some(error) => format!(
            "payload {payload_id} curve2ds index {curve_index} could not enter neutral geometry: {error}"
        ),
        None => format!(
            "payload {payload_id} curve2ds index {curve_index} could not enter neutral geometry"
        ),
    };
    (make_loss)(BrepLoss::PcurveNotTransferred { message })
}

impl std::fmt::Display for PcurveGeometryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nurbs(error) => error.fmt(formatter),
            Self::Resource(error) => error.fmt(formatter),
        }
    }
}

impl From<NurbsError> for PcurveGeometryError {
    fn from(error: NurbsError) -> Self {
        Self::Nurbs(error)
    }
}

impl From<CodecError> for PcurveGeometryError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

impl From<PcurveGeometryError> for CodecError {
    fn from(error: PcurveGeometryError) -> Self {
        match error {
            PcurveGeometryError::Nurbs(error) => error.into(),
            PcurveGeometryError::Resource(error) => error,
        }
    }
}

pub(crate) fn pcurve_geometry(
    ctx: &DecodeContext<'_>,
    curve: &TextCurve2d,
) -> Result<Option<PcurveGeometry>, PcurveGeometryError> {
    let _depth = ctx.enter_nested("FreeCAD pcurve geometry nesting")?;
    Ok(match curve {
        TextCurve2d::Line { origin, direction } => NonzeroPoint2::new(direction.get())
            .map(|direction| cadmpeg_ir::geometry::pcurve::LinePcurve::new(*origin, direction))
            .map(PcurveGeometry::Line),
        TextCurve2d::Circle {
            center,
            x_axis,
            y_axis,
            radius,
        } => PositiveReal::from_finite(*radius)
            .and_then(|radius| {
                cadmpeg_ir::geometry::pcurve::CirclePcurve::from_parts(
                    *center, *x_axis, *y_axis, radius,
                )
            })
            .map(PcurveGeometry::Circle),
        TextCurve2d::Ellipse {
            center,
            x_axis,
            y_axis,
            major_radius,
            minor_radius,
        } => PositiveReal::from_finite(*major_radius)
            .zip(PositiveReal::from_finite(*minor_radius))
            .and_then(|(major_radius, minor_radius)| {
                cadmpeg_ir::geometry::pcurve::EllipsePcurve::from_parts(
                    *center,
                    *x_axis,
                    *y_axis,
                    major_radius,
                    minor_radius,
                )
            })
            .map(PcurveGeometry::Ellipse),
        TextCurve2d::Parabola {
            vertex,
            x_axis,
            y_axis,
            focal_distance,
        } => PositiveReal::from_finite(*focal_distance)
            .and_then(|focal_distance| {
                cadmpeg_ir::geometry::pcurve::ParabolaPcurve::from_parts(
                    *vertex,
                    *x_axis,
                    *y_axis,
                    focal_distance,
                )
            })
            .map(PcurveGeometry::Parabola),
        TextCurve2d::Hyperbola {
            center,
            x_axis,
            y_axis,
            major_radius,
            minor_radius,
        } => PositiveReal::from_finite(*major_radius)
            .zip(PositiveReal::from_finite(*minor_radius))
            .and_then(|(major_radius, minor_radius)| {
                cadmpeg_ir::geometry::pcurve::HyperbolaPcurve::from_parts(
                    *center,
                    *x_axis,
                    *y_axis,
                    major_radius,
                    minor_radius,
                )
            })
            .map(PcurveGeometry::Hyperbola),
        TextCurve2d::Nurbs(nurbs) => {
            let poles = if let Some(weights) = &nurbs.weights {
                if weights.len() != nurbs.control_points.len() {
                    return Err(NurbsError::WeightLaneLength {
                        field: "pcurve poles".into(),
                        poles: nurbs.control_points.len(),
                        weights: weights.len(),
                    }
                    .into());
                }
                let mut rows = Vec::new();
                for (index, (point, weight)) in nurbs.control_points.iter().zip(weights).enumerate()
                {
                    let Some(weight) = NonZeroReal::from_finite(*weight) else {
                        return Err(NurbsError::UnusableWeight {
                            field: "pcurve poles".into(),
                            index,
                            weight: weight.get(),
                        }
                        .into());
                    };
                    rows.push(WeightedPole2 {
                        point: *point,
                        weight,
                    });
                }
                PcurveNurbsPoles::Rational { points: rows }
            } else {
                PcurveNurbsPoles::Polynomial {
                    points: nurbs.control_points.clone(),
                }
            };
            let mut knots = Vec::new();
            knots.extend(nurbs.knots.iter().map(|knot| knot.get()));
            Some(PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    nurbs.degree,
                    cadmpeg_ir::geometry::nurbs::KnotVector::new(knots)?,
                    poles,
                    nurbs.periodic,
                )?,
            })
        }
        TextCurve2d::Trimmed {
            parameter_range,
            basis,
        } => {
            let Some(basis) = pcurve_geometry(ctx, basis.curve())? else {
                return Ok(None);
            };
            cadmpeg_ir::geometry::pcurve::TrimmedPcurve::from_finite_parts(
                *parameter_range,
                true,
                Box::new(basis),
            )
            .ok()
            .map(PcurveGeometry::Trimmed)
        }
        TextCurve2d::Offset { distance, basis } => {
            let Some(basis) = pcurve_geometry(ctx, basis.curve())? else {
                return Ok(None);
            };
            cadmpeg_ir::geometry::pcurve::OffsetPcurve::from_finite_parts(
                *distance,
                Box::new(basis),
            )
            .ok()
            .map(PcurveGeometry::Offset)
        }
    })
}

fn uniform_scale(transform: Transform) -> Result<cadmpeg_ir::scalar::PositiveReal, CodecError> {
    transform
        .similarity(EPS_LOCATION_SIMILARITY)
        .map(|similarity| similarity.scale)
        .ok_or_else(|| {
            CodecError::Malformed("B-rep location is not a finite similarity transform".into())
        })
}

fn place_solved<S: Clone, G, E: std::fmt::Display>(
    solved: Option<&S>,
    transform: Transform,
    place: impl FnOnce(Box<S>, Transform) -> Result<G, E>,
) -> Result<Option<G>, CodecError> {
    uniform_scale(transform)?;
    let Some(basis) = solved.cloned() else {
        return Ok(None);
    };
    place(Box::new(basis), transform)
        .map(Some)
        .map_err(CodecError::malformed)
}

fn transform_curve(
    geometry: &CurveGeometry,
    transform: Transform,
) -> Result<Option<CurveGeometry>, CodecError> {
    place_solved(geometry.solved(), transform, |basis, transform| {
        cadmpeg_ir::geometry::PlacedCurve::try_new(basis, transform)
            .map(|placed| CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed)))
    })
}

fn transform_surface(
    geometry: &SurfaceGeometry,
    transform: Transform,
) -> Result<SurfaceGeometry, CodecError> {
    Ok(
        place_solved(geometry.solved(), transform, |basis, transform| {
            cadmpeg_ir::geometry::PlacedSurface::try_new(basis, transform)
                .map(|placed| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed)))
        })?
        .unwrap_or(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        })),
    )
}

fn place_polyline_samples(
    samples: &mut PolylineSamples<FiniteReal, FinitePoint3>,
    transform: Transform,
) -> Result<(), CodecError> {
    samples.edit_admitted_points(|point| match transform.apply_point(point.get()) {
        Some(point) => Ok(point),
        None => Err(CodecError::Malformed(
            "placed polyline sample contains a non-finite coordinate".to_owned(),
        )),
    })?;
    Ok(())
}

fn occurrence_label(shape: usize, transform: Located) -> String {
    if transform.identity == 0 {
        shape.to_string()
    } else {
        format!("{}@location{}", shape, transform.identity)
    }
}

fn admit_topology_locations(
    ctx: &DecodeContext<'_>,
    tables: Tables<'_>,
    locations: &mut Locations,
) -> Result<(), LocationIdentityError> {
    for root in tables.roots {
        let root_location = locations.source(tables, root.location)?;
        let mut visited = HashSet::default();
        let mut stack = vec![(root.shape, Located::identity())];
        while let Some((shape_index, local)) = stack.pop() {
            if !locations.visit(ctx, &mut visited, shape_index, local)? {
                continue;
            }
            locations.admit(ctx, tables, root_location, local)?;
            let shape = tables.tshapes.resolve(shape_index)?;
            match &shape.geometry {
                TextTShapeGeometry::Face { location, .. } => {
                    let support = locations.source(tables, *location)?;
                    locations.admit(ctx, tables, local, support)?;
                }
                TextTShapeGeometry::Edge {
                    representations, ..
                } => {
                    for representation in representations {
                        let carrier = locations.source(tables, representation.location())?;
                        locations.admit(ctx, tables, local, carrier)?;
                    }
                }
                _ => {}
            }
            for child in &shape.children {
                let child_location = locations.source(tables, child.location)?;
                let child_location = locations.admit(ctx, tables, local, child_location)?;
                stack
                    .try_reserve(1)
                    .map_err(|_| locations::allocation_failed(ctx))?;
                stack.push((child.shape, child_location));
            }
        }
    }
    Ok(())
}

fn source_topology_indices(
    ctx: &DecodeContext<'_>,
    tables: Tables<'_>,
    locations: &mut Locations,
) -> Result<HashMap<(TextShapeKind, SourceOccurrenceKey), usize>, LocationIdentityError> {
    let mut indices = HashMap::default();
    for target in [
        TextShapeKind::Vertex,
        TextShapeKind::Edge,
        TextShapeKind::Wire,
        TextShapeKind::Face,
        TextShapeKind::Shell,
        TextShapeKind::Solid,
        TextShapeKind::CompSolid,
        TextShapeKind::Compound,
    ] {
        let mut next_index: usize = 1;
        let mut visited = HashSet::default();
        for root in tables.roots {
            let mut stack = Vec::new();
            stack.push((root.clone(), Located::identity()));
            while let Some((shape_use, parent)) = stack.pop() {
                let local = locations.source(tables, shape_use.location)?;
                let transform = locations.admit(ctx, tables, parent, local)?;
                if !locations.visit(ctx, &mut visited, shape_use.shape, transform)? {
                    continue;
                }
                let shape = tables.tshapes.resolve(shape_use.shape)?;
                if shape.kind() == target {
                    let key = (target, SourceOccurrenceKey::new(shape_use.shape, transform));
                    indices
                        .try_reserve(1)
                        .map_err(|_| locations::allocation_failed(ctx))?;
                    if let std::collections::hash_map::Entry::Vacant(e) = indices.entry(key) {
                        e.insert(next_index);
                        next_index = next_index.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("source topology index overflow".into())
                        })?;
                    }
                    continue;
                }
                if topology_rank(shape.kind()) < topology_rank(target) {
                    stack
                        .try_reserve(shape.children.len())
                        .map_err(|_| locations::allocation_failed(ctx))?;
                    stack.extend(
                        shape
                            .children
                            .iter()
                            .rev()
                            .cloned()
                            .map(|child| (child, transform)),
                    );
                }
            }
        }
    }
    Ok(indices)
}

fn topology_rank(kind: TextShapeKind) -> u8 {
    match kind {
        TextShapeKind::Compound => 0,
        TextShapeKind::CompSolid => 1,
        TextShapeKind::Solid => 2,
        TextShapeKind::Shell => 3,
        TextShapeKind::Face => 4,
        TextShapeKind::Wire => 5,
        TextShapeKind::Edge => 6,
        TextShapeKind::Vertex => 7,
    }
}

fn indexed_name(kind: TextShapeKind) -> &'static str {
    match kind {
        TextShapeKind::Vertex => "Vertex",
        TextShapeKind::Edge => "Edge",
        TextShapeKind::Wire => "Wire",
        TextShapeKind::Face => "Face",
        TextShapeKind::Shell => "Shell",
        TextShapeKind::Solid => "Solid",
        TextShapeKind::CompSolid => "CompSolid",
        TextShapeKind::Compound => "Compound",
    }
}

fn transform_digest(transform: Transform) -> String {
    // TopLoc_Location equality is exact; neutral identities must not merge
    // source-distinct placements at a decoder tolerance boundary.
    let mut bytes = Vec::new();
    for row in transform.rows() {
        for value in row {
            bytes.extend_from_slice(
                &cadmpeg_ir::math::normalize_zero(value)
                    .to_bits()
                    .to_le_bytes(),
            );
        }
    }
    sha256_hex(&bytes)[..16].to_owned()
}

fn is_identity(transform: Transform) -> bool {
    exact_transforms_equal(transform, Transform::identity())
}

fn exact_transforms_equal(left: Transform, right: Transform) -> bool {
    left.rows()
        .into_iter()
        .flatten()
        .zip(right.rows().into_iter().flatten())
        .all(|(left, right)| left == right)
}

fn retain_free_vertex_incidence(
    ir: &mut CadIr,
    starts: &RepeatableStarts,
    edge_start: usize,
    profile: &TransferProfile<'_>,
    losses: &mut Vec<LossNote>,
) {
    let endpoints: HashSet<_> = ir.geometry.edges[edge_start..]
        .iter()
        .filter_map(|edge| edge.ends.as_ref())
        .flat_map(|ends| [ends.start.clone(), ends.end.clone()])
        .collect();
    if endpoints.is_empty()
        || !ir.geometry.shells[starts.shells..]
            .iter()
            .any(|shell| shell.free_vertices().any(|id| endpoints.contains(id)))
    {
        return;
    }
    let mut with_faces = None;
    let mut removed_shells = HashSet::default();
    for shell in &mut ir.geometry.shells[starts.shells..] {
        let before = shell.members.len();
        shell.members.retain(|member| {
            let ShellMember::FreeVertex { id } = member else {
                return true;
            };
            if !endpoints.contains(id) {
                return true;
            }
            losses.push((profile.make_loss)(BrepLoss::FreeVertexIncidenceRetained {
                message: format!(
                    "shell {} vertex {id} retains its additional free use in the native shape record; neutral incidence uses the edge endpoint",
                    shell.id,
                ),
            }));
            false
        });
        if shell.members.len() != before
            && shell.members.is_empty()
            && !with_faces
                .get_or_insert_with(|| {
                    ir.geometry.faces[starts.faces..]
                        .iter()
                        .map(|face| &face.shell)
                        .collect::<HashSet<_>>()
                })
                .contains(&shell.id)
        {
            removed_shells.insert(shell.id.clone());
        }
    }
    if removed_shells.is_empty() {
        return;
    }
    retain_suffix(&mut ir.geometry.shells, starts.shells, |shell| {
        !removed_shells.contains(&shell.id)
    });
    let mut removed_regions = HashSet::default();
    for region in &mut ir.geometry.regions[starts.regions..] {
        let before = region.stated_shells().count();
        region.retain_stated_shells(|id| !removed_shells.contains(id));
        if before != 0 && region.stated_shells().next().is_none() {
            removed_regions.insert(region.id.clone());
        }
    }
    if !removed_regions.is_empty() {
        retain_suffix(&mut ir.geometry.regions, starts.regions, |region| {
            !removed_regions.contains(&region.id)
        });
    }
}

fn retain_wire_edges(coedges: &[Coedge], edges: &mut Vec<EdgeId>) {
    if edges.is_empty() {
        return;
    }
    let boundary: HashSet<_> = coedges.iter().map(|coedge| &coedge.edge).collect();
    let mut retained = HashSet::default();
    edges.retain(|edge| !boundary.contains(edge) && retained.insert(edge.clone()));
}

fn retain_wire_owners(
    shells: &mut [Shell],
    coedges: &[Coedge],
    profile: &TransferProfile<'_>,
    losses: &mut Vec<LossNote>,
) {
    let boundary: HashSet<_> = coedges.iter().map(|coedge| &coedge.edge).collect();
    let mut owned = HashSet::default();
    for shell in shells {
        shell.members.retain(|member| {
            let ShellMember::WireEdge { id } = member else {
                return true;
            };
            if !boundary.contains(id) && owned.insert(id.clone()) {
                return true;
            }
            losses.push((profile.make_loss)(BrepLoss::WireOwnershipRetained {
                message: format!(
                    "shell {} edge {id} retains additional wire incidence natively; boundary ownership or the first wire owner supplies neutral ownership",
                    shell.id,
                ),
            }));
            false
        });
    }
}

fn is_boundary(orientation: TextOrientation) -> bool {
    matches!(
        orientation,
        TextOrientation::Forward | TextOrientation::Reversed
    )
}

fn is_reversed(orientation: TextOrientation) -> bool {
    orientation == TextOrientation::Reversed
}

fn sense(reversed: bool) -> Sense {
    if reversed {
        Sense::Reversed
    } else {
        Sense::Forward
    }
}

fn edge_endpoint_uses(
    edge: usize,
    children: &[TextShapeUse],
) -> Result<(&TextShapeUse, &TextShapeUse), CodecError> {
    let mut start = None;
    let mut end = None;
    for child in children {
        match child.orientation {
            TextOrientation::Forward => {
                if start.replace(child).is_some() {
                    return Err(CodecError::malformed(format_args!(
                        "edge TShape {edge} has multiple forward endpoint uses"
                    )));
                }
            }
            TextOrientation::Reversed => {
                if end.replace(child).is_some() {
                    return Err(CodecError::malformed(format_args!(
                        "edge TShape {edge} has multiple reversed endpoint uses"
                    )));
                }
            }
            TextOrientation::Internal | TextOrientation::External => {}
        }
    }
    start.zip(end).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "edge TShape {edge} does not have both forward and reversed endpoint uses"
        ))
    })
}

#[derive(Debug)]
enum PcurveSelection<'a> {
    Missing,
    Selected(usize, &'a TextEdgeRepresentation),
    AmbiguousLocation,
}

fn select_pcurve_representation<'a>(
    representations: &'a [TextEdgeRepresentation],
    tables: &Tables<'_>,
    locations: &Locations,
    edge_transform: Located,
    surface: usize,
    surface_transform: Located,
) -> Result<PcurveSelection<'a>, CodecError> {
    let mut matched = PcurveSelection::Missing;
    let mut matrix_matches = 0_usize;
    let mut unique_identity_free = None;
    let mut identity_free_matches = 0_usize;
    for (index, representation) in representations.iter().enumerate() {
        let (candidate_surface, location) = match representation {
            TextEdgeRepresentation::Pcurve {
                surface, location, ..
            }
            | TextEdgeRepresentation::PcurvePair {
                surface, location, ..
            } => (*surface, *location),
            _ => continue,
        };
        if candidate_surface != surface {
            continue;
        }
        let local = locations.source(*tables, location)?;
        let candidate = locations.compose(edge_transform, local)?;
        if candidate.identity == surface_transform.identity {
            matched = PcurveSelection::Selected(index, representation);
        } else if exact_transforms_equal(candidate.transform, surface_transform.transform) {
            matrix_matches = matrix_matches.checked_add(1).ok_or_else(|| {
                CodecError::Malformed("pcurve matrix match count overflow".into())
            })?;
            if locations.same_without_identity_datums(*tables, candidate, surface_transform) {
                identity_free_matches = identity_free_matches.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("pcurve identity-free match count overflow".into())
                })?;
                unique_identity_free = Some((index, representation));
            }
        }
    }
    if matches!(matched, PcurveSelection::Missing) && matrix_matches > 0 {
        if let (1, 1, Some((index, representation))) =
            (matrix_matches, identity_free_matches, unique_identity_free)
        {
            return Ok(PcurveSelection::Selected(index, representation));
        }
        return Ok(PcurveSelection::AmbiguousLocation);
    }
    Ok(matched)
}

fn select_edge_representation<'a>(
    edge: usize,
    representations: &'a [TextEdgeRepresentation],
    matches_kind: impl Fn(&TextEdgeRepresentation) -> bool,
    equivalent: impl Fn(&TextEdgeRepresentation, &TextEdgeRepresentation) -> bool,
    conflict_msg: &str,
) -> Result<Option<(usize, &'a TextEdgeRepresentation)>, CodecError> {
    let mut matches = representations
        .iter()
        .enumerate()
        .filter(|(_, representation)| matches_kind(representation));
    let Some(first) = matches.next() else {
        return Ok(None);
    };
    if matches.any(|(_, representation)| !equivalent(first.1, representation)) {
        return Err(CodecError::malformed(format_args!(
            "edge TShape {edge} has {conflict_msg}"
        )));
    }
    Ok(Some(first))
}

fn select_exact_curve_representation<'a>(
    edge: usize,
    representations: &'a [TextEdgeRepresentation],
    tables: &Tables<'_>,
) -> Result<Option<(usize, &'a TextEdgeRepresentation)>, CodecError> {
    select_edge_representation(
        edge,
        representations,
        |representation| matches!(representation, TextEdgeRepresentation::Curve3d { .. }),
        |left, right| equivalent_exact_curve_representation(left, right, tables),
        "non-equivalent 3D curve representations",
    )
}

fn equivalent_exact_curve_representation(
    left: &TextEdgeRepresentation,
    right: &TextEdgeRepresentation,
    tables: &Tables<'_>,
) -> bool {
    let (
        TextEdgeRepresentation::Curve3d {
            curve: left_curve,
            location: left_location,
            parameter_range: left_range,
        },
        TextEdgeRepresentation::Curve3d {
            curve: right_curve,
            location: right_location,
            parameter_range: right_range,
        },
    ) = (left, right)
    else {
        return false;
    };
    let Some(left_curve) = left_curve.checked_sub(1) else {
        return false;
    };
    let Some(right_curve) = right_curve.checked_sub(1) else {
        return false;
    };
    tables.curves.get(left_curve) == tables.curves.get(right_curve)
        && tables
            .location(*left_location)
            .ok()
            .zip(tables.location(*right_location).ok())
            .is_some_and(|(left, right)| left == right)
        && left_range == right_range
}

fn unique_fallback_polygon_representation(
    edge: usize,
    representations: &[TextEdgeRepresentation],
) -> Result<Option<(usize, &TextEdgeRepresentation)>, CodecError> {
    select_edge_representation(
        edge,
        representations,
        |representation| {
            matches!(
                representation,
                TextEdgeRepresentation::Polygon3d { .. }
                    | TextEdgeRepresentation::PolygonOnTriangulation { .. }
                    | TextEdgeRepresentation::PolygonPair { .. }
            )
        },
        |_, _| false,
        "multiple fallback polygon representations",
    )
}

/// An OCCT trimmed curve keeps its basis parameter, and a CADIR subset curve
/// runs on the local parameter from its first trim. The local interval of an
/// OCCT edge range on `curve` when `curve` is a subset; on a periodic basis an
/// endpoint moves by whole periods into the subset.
fn occt_subset_local_range(
    ir: &CadIr,
    positions: &mut ArenaPositions,
    curve: &CurveId,
    range: [FiniteReal; 2],
) -> Option<[FiniteReal; 2]> {
    let construction = positions
        .curve(ir, curve)?
        .geometry
        .procedural_construction()?;
    let procedural = positions.procedural_curve(ir, construction)?;
    let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
        return None;
    };
    let [first, last] = subset.parameter_range().endpoints();
    let span = last - first;
    let source = positions
        .curve(ir, subset.source())
        .and_then(|source| source.geometry.solved());
    let period = source
        .and_then(SolvedCurveGeometry::period)
        .map(|period| period.upper() - period.lower())
        .filter(|period| period.is_finite());
    let range = match source {
        Some(source) if is_parabola(source) => normalize_occt_curve_range(source, Some(range))?,
        _ => range,
    };
    let local = |parameter: f64| {
        let local = if *subset.sense() {
            parameter - first
        } else {
            last - parameter
        };
        let local = match period {
            Some(period)
                if local < -EPS_TOPOLOGY_TRANSFER_GEOMETRY
                    || local > span + EPS_TOPOLOGY_TRANSFER_GEOMETRY =>
            {
                let wrapped = f64::rem_euclid(local, period);
                if period - wrapped <= EPS_TOPOLOGY_TRANSFER_GEOMETRY {
                    0.0
                } else {
                    wrapped
                }
            }
            _ => local,
        };
        if local.abs() <= EPS_TOPOLOGY_TRANSFER_GEOMETRY {
            0.0
        } else if (local - span).abs() <= EPS_TOPOLOGY_TRANSFER_GEOMETRY {
            span
        } else {
            local
        }
    };
    let [start, end] = range.map(|parameter| local(parameter.get()));
    let (start, end) = if *subset.sense() {
        (start, end)
    } else {
        (end, start)
    };
    let end = match period {
        Some(period) if end <= start => end + period,
        _ => end,
    };
    Some([FiniteReal::new(start)?, FiniteReal::new(end)?])
}

fn is_parabola(geometry: &SolvedCurveGeometry) -> bool {
    matches!(geometry.unplaced(), SolvedCurveGeometry::Parabola(_))
}

/// The OCCT parameters `u = 2ft` of the neutral `range` of `parabola`, whose
/// focal distance is `f`. [`normalize_occt_curve_range`] is the inverse.
/// Converts a neutral parabola range back into OCCT parabola parameterization.
pub fn occt_parabola_range(parabola: &ParabolaCurve, range: [f64; 2]) -> Option<[f64; 2]> {
    let focal_distance = parabola.focal_distance().get();
    let [start, end] =
        range.map(|t| cadmpeg_ir::scalar::product_quotient([2.0, focal_distance, t], []));
    Some([start?.get(), end?.get()])
}

/// Normalizes an OCCT curve parameter range onto the neutral curve parameterization.
pub fn normalize_occt_curve_range(
    geometry: &SolvedCurveGeometry,
    range: Option<[FiniteReal; 2]>,
) -> Option<[FiniteReal; 2]> {
    match geometry.unplaced() {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            let range = range?;
            let seam = EPS_TOPOLOGY_TRANSFER_EXACT_GEOMETRY;
            let Some([start, end]) = canonical_conic_range(range.map(FiniteReal::get), seam) else {
                return Some(range);
            };
            Some([FiniteReal::new(start)?, FiniteReal::new(end)?])
        }
        SolvedCurveGeometry::Parabola(parabola_curve) => {
            let focal_distance = parabola_curve.focal_distance().magnitude();
            let [start, end] = range?;
            Some([
                cadmpeg_ir::scalar::multiply_divide(start, FiniteReal::HALF, focal_distance)?,
                cadmpeg_ir::scalar::multiply_divide(end, FiniteReal::HALF, focal_distance)?,
            ])
        }
        SolvedCurveGeometry::Nurbs(nurbs) if !nurbs.periodic() => {
            let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
            else {
                return range;
            };
            let [lower, upper] = domain.endpoints();
            let allowances = [lower, upper]
                .map(|boundary| EPS_TOPOLOGY_TRANSFER_KNOT_ENDPOINT * boundary.abs().max(1.0));
            snap_range_to_domain(range?, domain, allowances)
        }
        _ => range,
    }
}

#[cfg(test)]
mod numerical_range_tests;

#[cfg(test)]
mod located_geometry_tests;

#[cfg(test)]
mod tests;
