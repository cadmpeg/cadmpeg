// SPDX-License-Identifier: Apache-2.0
//! Occurrence-aware transfer of exact-shape topology into neutral CADIR.

use cadmpeg_ir::index::FastBuildHasher;
type HashMap<K, V> = std::collections::HashMap<K, V, FastBuildHasher>;
type HashSet<T> = std::collections::HashSet<T, FastBuildHasher>;

mod locations;
mod ring_order;
use crate::brep::location_identity::LocationIdentityError;
use locations::{Located, Locations};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsError;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::pcurve::{PcurveMetadata, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::sampled::{
    PolygonalSurface, PolylineCurve, PolylineSamples, PolylineVertex,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, Point, Region, Sense, Shell, ShellMember, Vertex,
};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::units::NonzeroPoint2;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::SourceObjectAssociation;

use crate::brep::{
    surface_parameter_affine, ShapePayloadRecord, SurfaceParameterAffine, Tables, TextCurve2d,
    TextEdgeRepresentation, TextOrientation, TextShapeKind, TextShapeUse, TextSurface, TextTShape,
    TextTShapeGeometry,
};
use crate::loss::FreecadLossCode;

use cadmpeg_ir::report::loss::LossNote;

const EMPTY_SHELL: &str = "FreeCAD shell has no faces and no wire edges";

const EPS_TOPOLOGY_TRANSFER_GEOMETRY: f64 = 1.0e-9;
const EPS_TOPOLOGY_TRANSFER_DEGENERATE: f64 = 1.0e-10;
const EPS_TOPOLOGY_TRANSFER_EXACT_GEOMETRY: f64 = 1.0e-12;
const EPS_TOPOLOGY_TRANSFER_KNOT_ENDPOINT: f64 = 1.0e-12;

struct IndexedPolygon {
    samples: PolylineSamples<FiniteReal, FinitePoint3>,
    deflection: cadmpeg_ir::scalar::NonNegativeReal,
}

impl IndexedPolygon {
    /// Pair the polygon's two native lanes into sample rows.
    ///
    /// `FreeCAD` states nodes and parameters as two properties, so the codec
    /// pairs them here and refuses a polygon whose lanes disagree. The IR
    /// carries the rows only.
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

pub(crate) struct TopologyOccurrence {
    pub(crate) property: String,
    pub(crate) indexed_name: &'static str,
    pub(crate) source_index: usize,
    pub(crate) topology_id: String,
}

/// Transfer text or binary shape-set topology with placements applied once.
pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: &ShapePayloadRecord,
    source_object: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<TopologyOccurrence>, CodecError> {
    let mut occurrences = Vec::new();
    let mut positions = ArenaPositions::default();
    let Some(tables) = Tables::from_payload(payload) else {
        return Ok(occurrences);
    };
    let source_object = source_object.to_owned();
    let source_object = cadmpeg_core::text::NonBlankString::new(source_object)
        .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?;
    let mut builder = match Builder::new(ctx, payload, tables, source_object, &mut positions) {
        Ok(builder) => builder,
        Err(LocationIdentityError::Decode(error)) => return Err(error),
        Err(LocationIdentityError::Bounded) => {
            losses.push(FreecadLossCode::TopologyLocationIdentityBounded.note(format!(
                    "shape payload {} retains native topology because location identity expansion reached its local work bound",
                    payload.id,
                )));
            return Ok(occurrences);
        }
    };
    let starts = RepeatableStarts::of(ir);
    builder.emit_pcurves(ir)?;
    for root in builder.body_roots()? {
        builder.append_body(ctx, ir, root)?;
    }
    builder.emit_unowned_triangulations(ir)?;
    occurrences.extend(builder.occurrences);
    losses.extend(builder.losses);
    starts.keep_first(ir, payload, losses);
    retain_wire_owners(
        &mut ir.geometry.shells[starts.shells..],
        &ir.geometry.coedges[starts.coedges..],
        losses,
    );
    let coedges = &mut ir.geometry.coedges[starts.coedges..];
    close_radial_rings(coedges);
    let mut referenced_pcurves = referenced_pcurve_ids(coedges);
    for face in &ir.geometry.faces[starts.faces..] {
        for wire in &face.non_boundary_wires {
            for edge in &wire.edges {
                referenced_pcurves.extend(edge.pcurves.iter().map(|use_| &use_.pcurve));
            }
        }
    }
    retain_suffix(&mut ir.geometry.pcurves, starts.pcurves, |pcurve| {
        referenced_pcurves.contains(&pcurve.id)
    });
    Ok(occurrences)
}

fn retain_suffix<T>(items: &mut Vec<T>, start: usize, mut keep: impl FnMut(&T) -> bool) {
    let mut dest = start;
    for i in start..items.len() {
        if keep(&items[i]) {
            if dest != i {
                items.swap(dest, i);
            }
            dest += 1;
        }
    }
    items.truncate(dest);
}
/// The lengths of the topology arenas whose ids a repeated shape listing can
/// restate, before one payload is transferred.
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
    fn keep_first(&self, ir: &mut CadIr, payload: &ShapePayloadRecord, losses: &mut Vec<LossNote>) {
        let geometry = &mut ir.geometry;
        keep_first_from(
            &mut geometry.regions,
            self.regions,
            |r| r.id.as_str(),
            payload,
            losses,
        );
        keep_first_from(
            &mut geometry.shells,
            self.shells,
            |r| r.id.as_str(),
            payload,
            losses,
        );
        keep_first_from(
            &mut geometry.faces,
            self.faces,
            |r| r.id.as_str(),
            payload,
            losses,
        );
        keep_first_from(
            &mut geometry.loops,
            self.loops,
            |r| r.id.as_str(),
            payload,
            losses,
        );
        keep_first_from(
            &mut geometry.coedges,
            self.coedges,
            |r| r.id.as_str(),
            payload,
            losses,
        );
    }
}

fn keep_first_from<T: PartialEq>(
    arena: &mut Vec<T>,
    start: usize,
    id: impl Fn(&T) -> &str,
    payload: &ShapePayloadRecord,
    losses: &mut Vec<LossNote>,
) {
    let mut stated = HashMap::default();
    let mut repeated = Vec::new();
    let appended = if start == 0 {
        let records = std::mem::take(arena);
        *arena = Vec::with_capacity(records.len());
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
        losses.push(FreecadLossCode::TopologyRecordRepeated.note(format!(
            "shape payload {} lists one shape twice at one location: {id} is stated once and its later copy is not stated",
            payload.id,
        )));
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
    fn location(
        &self,
        index: impl Into<crate::brep::LocationRef>,
    ) -> Result<Transform, CodecError> {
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

/// An edge occurrence and its start and end vertex occurrences.
#[derive(Clone)]
struct PlacedEdge {
    id: EdgeId,
    start: VertexId,
    end: VertexId,
}

impl PlacedEdge {
    /// The vertices a use of this edge runs from and to.
    fn oriented_ends(&self, sense: Sense) -> (&VertexId, &VertexId) {
        match sense {
            Sense::Forward => (&self.start, &self.end),
            Sense::Reversed => (&self.end, &self.start),
        }
    }
}

/// Positions of curve, surface, and procedural curve arena entries by identity.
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

/// The first position of each identity in an append-only arena.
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

struct Builder<'a, 'c, 'r, 'p> {
    positions: &'p mut ArenaPositions,
    procedural_admission: Option<cadmpeg_ir::document::procedural::ProceduralAdmission>,
    ctx: &'c DecodeContext<'r>,
    payload: &'a ShapePayloadRecord,
    tables: Tables<'a>,
    vertices: HashMap<OccurrenceKey, VertexId>,
    edges: HashMap<OccurrenceKey, PlacedEdge>,
    emitted_curves: HashSet<CurveId>,
    emitted_surfaces: HashSet<SurfaceId>,
    emitted_triangulations: HashSet<usize>,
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

impl<'a, 'c, 'r, 'p> Builder<'a, 'c, 'r, 'p> {
    fn new(
        ctx: &'c DecodeContext<'r>,
        payload: &'a ShapePayloadRecord,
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
            tables,
            vertices: HashMap::default(),
            edges: HashMap::default(),
            emitted_curves: HashSet::default(),
            emitted_surfaces: HashSet::default(),
            emitted_triangulations: HashSet::default(),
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

    fn location(&self, index: impl Into<crate::brep::LocationRef>) -> Result<Located, CodecError> {
        self.locations.source(self.tables, index)
    }

    fn compose(&self, left: Located, right: Located) -> Result<Located, CodecError> {
        self.locations.compose(left, right)
    }

    fn source_association(&self) -> Result<SourceObjectAssociation, CodecError> {
        Ok(SourceObjectAssociation {
            geometry_role: None,
            format: cadmpeg_ir::codec_id!("fcstd"),
            object_id: cadmpeg_core::text::NonBlankString::new(
                self.source_object.as_str().to_owned(),
            )
            .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?,
            instance_path: Vec::new(),
        })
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
            property: self.payload.property.clone(),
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
                let (primary, secondary, surface, parameter_range) = match representation {
                    TextEdgeRepresentation::Pcurve {
                        curve,
                        surface,
                        parameter_range,
                        ..
                    } => (*curve, None, *surface, *parameter_range),
                    TextEdgeRepresentation::PcurvePair {
                        curves,
                        surface,
                        parameter_range,
                        ..
                    } => (curves[0], Some(curves[1]), *surface, *parameter_range),
                    _ => continue,
                };
                let parameter_affine = self
                    .tables
                    .surfaces
                    .get(surface - 1)
                    .map(|surface| surface_parameter_affine(face_support_surface(surface)));
                let primary_read =
                    match pcurve_geometry(self.ctx, &self.tables.curve2ds[primary - 1]) {
                        Ok(geometry) => geometry,
                        Err(PcurveGeometryError::Resource(error)) => return Err(error),
                        Err(error) => {
                            self.losses
                                .push(pcurve_loss(&self.payload.id, primary, Some(&error)));
                            continue;
                        }
                    };
                let Some(primary_geometry) = primary_read
                    .and_then(|geometry| transformed_pcurve_geometry(geometry, parameter_affine))
                else {
                    self.losses
                        .push(pcurve_loss(&self.payload.id, primary, None));
                    continue;
                };
                let primary_range =
                    normalize_pcurve_parameter_range(&primary_geometry, Some(parameter_range));
                ir.geometry.pcurves.push(Pcurve {
                    id: self.pcurve_id(position + 1, representation_index, false)?,
                    geometry: primary_geometry,
                    metadata: PcurveMetadata::general(None, primary_range.map(Into::into), None),
                });
                if let Some(secondary) = secondary {
                    let secondary_read =
                        match pcurve_geometry(self.ctx, &self.tables.curve2ds[secondary - 1]) {
                            Ok(geometry) => geometry,
                            Err(PcurveGeometryError::Resource(error)) => return Err(error),
                            Err(error) => {
                                self.losses.push(pcurve_loss(
                                    &self.payload.id,
                                    secondary,
                                    Some(&error),
                                ));
                                continue;
                            }
                        };
                    let Some(secondary_geometry) = secondary_read.and_then(|geometry| {
                        transformed_pcurve_geometry(geometry, parameter_affine)
                    }) else {
                        self.losses
                            .push(pcurve_loss(&self.payload.id, secondary, None));
                        continue;
                    };
                    let secondary_range = normalize_pcurve_parameter_range(
                        &secondary_geometry,
                        Some(parameter_range),
                    );
                    ir.geometry.pcurves.push(Pcurve {
                        id: self.pcurve_id(position + 1, representation_index, true)?,
                        geometry: secondary_geometry,
                        metadata: PcurveMetadata::general(
                            None,
                            secondary_range.map(Into::into),
                            None,
                        ),
                    });
                }
            }
        }

        Ok(())
    }

    fn emit_unowned_triangulations(&self, ir: &mut CadIr) -> Result<(), CodecError> {
        for (offset, triangulation) in self.tables.triangulations.iter().enumerate() {
            let index = offset + 1;
            if self.emitted_triangulations.contains(&index) {
                continue;
            }
            ir.model.tessellations.push(
                Tessellation::from_parts(
                    cadmpeg_ir::tessellation::TessellationId::mint(crate::native::model_id(
                        "tessellation",
                        &self.payload.id,
                        index.to_string(),
                    ))
                    .map_err(|error| CodecError::malformed(error.to_string()))?,
                    cadmpeg_ir::tessellation::TessellationMesh::from_checked_list_lanes(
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
        let key = format!(
            "{}:{}:{}",
            edge,
            representation + 1,
            usize::from(secondary) + 1
        );
        PcurveId::mint(crate::native::model_id("pcurve", &self.payload.id, &key))
            .map_err(CodecError::malformed)
    }

    fn shell_component_id(&self, key: &str, component_index: usize) -> Result<ShellId, CodecError> {
        let child = format!("{key}:component:{}", component_index + 1);
        ShellId::mint(crate::native::model_id("shell", &self.payload.id, &child))
            .map_err(CodecError::malformed)
    }

    fn body_roots(&self) -> Result<Vec<BodyRoot>, CodecError> {
        let has_multiple_roots = self.tables.roots.len() > 1;
        let mut roots = Vec::new();
        for (index, root) in self.tables.roots.iter().enumerate() {
            self.shape(root.shape)?;
            let transform = self.location(root.location)?;
            roots.push(BodyRoot {
                shape: root.shape,
                transform,
                reversed: is_reversed(root.orientation),
                root_ordinal: has_multiple_roots.then_some(index + 1),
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
        let body_id = BodyId::mint(crate::native::model_id("body", &self.payload.id, &body_key))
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
        retain_free_vertex_incidence(ir, &topology_start, edge_start, &mut self.losses);
        if ir.geometry.regions.len() == topology_start.regions {
            ir.model.tessellations.truncate(tessellation_start);
            return Ok(());
        }
        ir.geometry.bodies.push(Body {
            id: body_id.clone(),
            kind,
            transform: (!is_identity(root.transform.transform)).then_some(root.transform.transform),
            name: None,
            color: None,
            visible: None,
            unstated: None,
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
        let region_id = RegionId::mint(crate::native::model_id("region", &self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        let mut shells = Vec::new();
        if shape.kind() == TextShapeKind::Solid {
            for child in shape
                .children
                .iter()
                .filter(|child| self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Shell)
            {
                let added = self.append_shell(ctx, ir, &region_id, child, transform, reversed)?;
                shells.extend(added);
            }
        } else {
            let added =
                self.append_shell_shape(ctx, ir, &region_id, shape_index, transform, reversed)?;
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
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        region: &RegionId,
        shell_use: &TextShapeUse,
        parent: Located,
        reversed: bool,
    ) -> Result<Vec<ShellId>, CodecError> {
        if !is_boundary(shell_use.orientation) {
            self.losses.push(
                FreecadLossCode::TopologyNonBoundaryIncidenceRetained.note(format!(
                    "shell shape {} retains its non-boundary region role natively",
                    shell_use.shape
                )),
            );
        }
        let transform = self.compose(parent, self.location(shell_use.location)?)?;
        self.append_shell_shape(
            ctx,
            ir,
            region,
            shell_use.shape,
            transform,
            reversed ^ is_reversed(shell_use.orientation),
        )
    }

    fn append_shell_shape(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        region: &RegionId,
        shape_index: usize,
        transform: Located,
        reversed: bool,
    ) -> Result<Vec<ShellId>, CodecError> {
        let shape = self.shape(shape_index)?.clone();
        let key = self.topology_label(shape_index, transform)?;
        let shell_id = ShellId::mint(crate::native::model_id("shell", &self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        if shape.kind() == TextShapeKind::Shell {
            let mut face_uses = Vec::new();
            for child in shape
                .children
                .iter()
                .filter(|child| self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Face)
            {
                self.note_zero_area_face(child, transform)?;
                face_uses.push(child);
            }
            let components = self.face_components(ctx, &face_uses, transform)?;
            let mut shell_ids = Vec::new();
            for (component_index, component) in components.iter().enumerate() {
                let component_id = if component_index == 0 {
                    shell_id.clone()
                } else {
                    self.shell_component_id(&key, component_index)?
                };
                let mut faces = Vec::new();
                let mut wire_edges = Vec::new();
                let coedge_start = ir.geometry.coedges.len();
                for &face_index in component {
                    if let Some(face) = self.append_face(
                        ir,
                        &component_id,
                        face_uses[face_index],
                        transform,
                        reversed,
                        &mut wire_edges,
                    )? {
                        faces.push(face);
                    }
                }
                retain_wire_edges(&ir.geometry.coedges[coedge_start..], &mut wire_edges);
                if faces.is_empty() && wire_edges.is_empty() {
                    return Err(cadmpeg_core::CodecError::malformed(EMPTY_SHELL));
                }
                ir.geometry.shells.push(Shell::with_members(
                    component_id.clone(),
                    region.clone(),
                    wire_edges,
                    Vec::new(),
                ));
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
        let mut faces = Vec::new();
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
                if let Some(face) = self.append_face(
                    ir,
                    &shell_id,
                    &shape_use,
                    transform,
                    reversed,
                    &mut wire_edges,
                )? {
                    faces.push(face);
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
        if faces.is_empty() && wire_edges.is_empty() {
            return Err(cadmpeg_core::CodecError::malformed(EMPTY_SHELL));
        }
        ir.geometry.shells.push(Shell::with_members(
            shell_id.clone(),
            region.clone(),
            wire_edges,
            Vec::new(),
        ));
        if shape.kind() == TextShapeKind::Wire {
            self.bind_topology(shape.kind(), shape_index, transform, shell_id.as_str())?;
        }
        Ok(vec![shell_id])
    }

    fn face_components(
        &mut self,
        ctx: &DecodeContext<'_>,
        face_uses: &[&TextShapeUse],
        parent: Located,
    ) -> Result<Vec<Vec<usize>>, CodecError> {
        if face_uses.is_empty() {
            return Ok(vec![Vec::new()]);
        }
        let mut connectivity = Vec::new();
        for face_use in face_uses {
            if !is_boundary(face_use.orientation) {
                self.losses
                    .push(
                        FreecadLossCode::TopologyNonBoundaryIncidenceRetained.note(format!(
                            "face shape {} retains its non-boundary shell role natively",
                            face_use.shape
                        )),
                    );
            }
            let face_transform = self.compose(parent, self.location(face_use.location)?)?;
            let face = self.shape(face_use.shape)?;
            let mut keys = HashSet::default();
            for wire_use in face
                .children
                .iter()
                .filter(|child| self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Wire)
            {
                let wire_transform =
                    self.compose(face_transform, self.location(wire_use.location)?)?;
                let wire = self.shape(wire_use.shape)?;
                for edge_use in wire.children.iter().filter(|child| {
                    self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Edge
                }) {
                    let edge_transform =
                        self.compose(wire_transform, self.location(edge_use.location)?)?;
                    let edge_key = OccurrenceKey::new(
                        edge_use.shape,
                        self.compose(self.body_scope, edge_transform)?,
                    );
                    let key = format!("edge:{}", edge_key.0);
                    keys.insert(key);
                    let edge = self.shape(edge_use.shape)?;
                    for vertex_use in edge.children.iter().filter(|child| {
                        self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Vertex
                    }) {
                        let vertex_transform =
                            self.compose(edge_transform, self.location(vertex_use.location)?)?;
                        let vertex_key = OccurrenceKey::new(
                            vertex_use.shape,
                            self.compose(self.body_scope, vertex_transform)?,
                        );
                        let key = format!("vertex:{}", vertex_key.0);
                        keys.insert(key);
                    }
                }
            }
            connectivity.push(keys);
        }

        connected_components(ctx, &connectivity)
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
        if !is_boundary(face_use.orientation) {
            self.losses.push(
                FreecadLossCode::TopologyNonBoundaryIncidenceRetained.note(format!(
                    "face shape {} retains its non-boundary shell role natively",
                    face_use.shape
                )),
            );
        }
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
        let (face_key, first_use) = self.face_use_key(&occurrence_key, shell, face_reversed);
        let face_id = FaceId::mint(crate::native::model_id("face", &self.payload.id, &face_key))
            .map_err(CodecError::malformed)?;
        // OCCT triangulation nodes are already expressed in the face's surface-location frame.
        // Only the owning topological face placement remains to be applied here.
        let located_triangulation = triangulation
            .map(|index| {
                let triangulation = index.resolve(self.tables.triangulations)?;
                let index = index.index();
                let mut vertices = Vec::new();
                for point in triangulation.nodes() {
                    vertices.push(face_transform.transform.apply_point(point.get()).ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "placed triangulation node for face {} contains a non-finite coordinate",
                            face_use.shape
                        ))
                    })?);
                }
                let triangles = triangulation.triangles().to_vec();
                let scale = uniform_scale(face_transform.transform)?;
                Ok::<_, CodecError>((index, triangulation, vertices, triangles, scale))
            })
            .transpose()?;
        // A left-handed OCCT frame turns the neutral surface normal around, so
        // the face's sense against it turns too; its wires keep their sense.
        let mut normal_reversed = false;
        let surface_id = if let Some(surface) = surface {
            normal_reversed = surface.resolve(self.tables.surfaces)?.normal_reversed();
            let mut support = surface.resolve(self.tables.surfaces)?;
            let mut trimmed_layers = 0;
            while let TextSurface::Trimmed { basis, .. } = support {
                trimmed_layers += 1;
                support = basis.surface();
            }
            self.located_surface(
                ir,
                surface.index(),
                trimmed_layers,
                surface_transform.transform,
            )?
        } else if let Some((index, triangulation, vertices, triangles, deflection_scale)) =
            &located_triangulation
        {
            let key = format!("triangulation:{index}@{occurrence_key}");
            let id = SurfaceId::mint(crate::native::model_id("surface", &self.payload.id, &key))
                .map_err(CodecError::malformed)?;
            let new_surface = !self.emitted_surfaces.contains(&id);
            if new_surface {
                self.emitted_surfaces.insert(
                    SurfaceId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?,
                );

                ir.geometry.surfaces.push(Surface {
                    id: SurfaceId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?,
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
                        PolygonalSurface::from_admitted_scaled_deflection(
                            vertices.clone(),
                            triangles.clone(),
                            triangulation.deflection,
                            *deflection_scale,
                        )
                        .map_err(|error| CodecError::Malformed(error.to_string()))?,
                    )),
                    source_object: Some(self.source_association()?),
                });
            }
            id
        } else {
            return Ok(None);
        };
        if let Some((index, triangulation, vertices, triangles, deflection_scale)) =
            located_triangulation
        {
            self.emitted_triangulations.insert(index);
            let tessellation_key = format!("{index}@{face_key}");
            let faces =
                vec![FaceId::mint(face_id.as_str().to_owned()).map_err(CodecError::malformed)?];
            // An unshaded mesh is stated by absence, not by an empty lane.
            let normals = if let Some(native_normals) = triangulation.normals() {
                let mut normals = Vec::new();
                for normal in native_normals {
                    normals.push(transform_normalized_vector(face_transform.transform, normal.get()).ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "placed triangulation normal for face {face_key} contains a non-finite component"
                        ))
                    })?);
                }
                Some(normals)
            } else {
                None
            };
            ir.model.tessellations.push(
                Tessellation::from_parts(
                    cadmpeg_ir::tessellation::TessellationId::mint(crate::native::model_id("tessellation", &self.payload.id, &tessellation_key))
                        .map_err(|error| CodecError::malformed(error.to_string()))?,
                    cadmpeg_ir::tessellation::TessellationMesh::from_checked_list_lanes(
                        vertices, triangles, normals,
                    )?,
                    Vec::new(),
                )
                .map_err(|error| {
                    CodecError::malformed(format_args!("invalid triangulation: {error}"))
                })?
                .with_of(match self.current_body.as_ref() {
                    Some(body) => Meshed::Body {
                        body: BodyId::mint(body.as_str().to_owned()).map_err(CodecError::malformed)?,
                        faces,
                    },
                    None => Meshed::Unresolved,
                })
                .with_admitted_chordal_deflection(Some(
                    triangulation
                        .deflection
                        .scaled(deflection_scale)
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "invalid triangulation deflection: chordal_deflection must be finite and non-negative"
                            ))
                        })?,
                ))
                .with_source_object(Some(self.source_association()?)),
            );
        }
        let mut loops = Vec::new();
        let mut non_boundary_wires = Vec::new();
        let mut unbounding_wires = Vec::new();
        for (loop_index, wire_use) in shape
            .children
            .iter()
            .filter(|child| self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Wire)
            .enumerate()
        {
            let wire_transform = self.compose(face_transform, self.location(wire_use.location)?)?;
            let wire = self.shape(wire_use.shape)?.clone();
            let mut edge_uses = Vec::new();
            let loop_key = format!("{}:{}", face_key, loop_index + 1);
            let loop_id =
                LoopId::mint(crate::native::model_id("loop", &self.payload.id, &loop_key))
                    .map_err(CodecError::malformed)?;
            let mut non_boundary_edges = Vec::new();
            for (source_order, child) in wire
                .children
                .iter()
                .filter(|child| self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Edge)
                .enumerate()
            {
                if is_boundary(wire_use.orientation) && is_boundary(child.orientation) {
                    edge_uses.push(child.clone());
                } else {
                    let edge = self.ensure_edge(ir, child, wire_transform)?;
                    wire_edges.push(edge.id.clone());
                    let edge_transform =
                        self.compose(wire_transform, self.location(child.location)?)?;
                    let mut pcurve: Vec<_> = self
                        .face_pcurve(child, edge_transform, surface, surface_transform)?
                        .into_iter()
                        .collect();
                    let paired = if let (
                        Some(surface),
                        TextTShapeGeometry::Edge {
                            representations, ..
                        },
                    ) = (surface, &self.tables.tshapes[child.shape - 1].geometry)
                    {
                        matches!(
                            select_pcurve_representation(
                                representations,
                                &self.tables,
                                &self.locations,
                                edge_transform,
                                surface.index(),
                                surface_transform
                            )?,
                            PcurveSelection::Selected(_, TextEdgeRepresentation::PcurvePair { .. })
                        )
                    } else {
                        false
                    };
                    if paired {
                        let mut other = child.clone();
                        other.orientation = if child.orientation == TextOrientation::Reversed {
                            TextOrientation::Forward
                        } else {
                            TextOrientation::Reversed
                        };
                        if let Some(image) =
                            self.face_pcurve(&other, edge_transform, surface, surface_transform)?
                        {
                            pcurve.push(image);
                        }
                    }
                    let pcurves = pcurve.into_iter().map(|(pcurve, parameter_range)| {
                        Ok(cadmpeg_ir::topology::PcurveUse {
                            pcurve,
                            isoparametric: None,
                            parameter_range: parameter_range
                                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::from_finite_endpoints)
                                .transpose().map_err(CodecError::malformed)?,
                        })
                    }).collect::<Result<Vec<_>, CodecError>>()?;
                    let effective = if is_boundary(wire_use.orientation) {
                        child.orientation
                    } else {
                        wire_use.orientation
                    };
                    non_boundary_edges.push(cadmpeg_ir::topology::FaceEdgeUse {
                        edge: edge.id,
                        role: if effective == TextOrientation::Internal {
                            cadmpeg_ir::topology::NonBoundaryRole::Internal
                        } else {
                            cadmpeg_ir::topology::NonBoundaryRole::External
                        },
                        orientation: use_orientation(child.orientation),
                        source_order,
                        pcurves,
                    });
                }
            }
            if !non_boundary_edges.is_empty() {
                non_boundary_wires.push(cadmpeg_ir::topology::FaceWireUse {
                    source_order: loop_index,
                    orientation: use_orientation(wire_use.orientation),
                    boundary_loop: (!edge_uses.is_empty()).then(|| loop_id.clone()),
                    edges: non_boundary_edges,
                });
            }
            let wire_reversed = face_reversed ^ is_reversed(wire_use.orientation);
            if wire_reversed {
                edge_uses.reverse();
            }
            if edge_uses.is_empty() {
                unbounding_wires.push(wire_use.shape.to_string());
                continue;
            }
            let mut coedge_ids = Vec::new();
            for index in 0..edge_uses.len() {
                let key = format!("{}:{}:{}", face_key, loop_index + 1, index + 1);
                coedge_ids.push(
                    CoedgeId::mint(crate::native::model_id("coedge", &self.payload.id, &key))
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
                    id: id.clone(),
                    owner_loop: loop_id.clone(),
                    edge: edge.id.clone(),
                    radial_next: id,
                    sense: use_sense,
                    use_curve: None,
                    pcurves: pcurve
                        .into_iter()
                        .map(|(pcurve, parameter_range)| {
                            Ok(cadmpeg_ir::topology::PcurveUse {
                                pcurve,
                                isoparametric: None,
                                parameter_range: (parameter_range)
                                    .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::from_finite_endpoints)
                                    .transpose()
                                    .map_err(CodecError::malformed)?,
                            })
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?,
                    });
                placed_uses.push((edge, use_sense));
            }
            let ends = placed_uses
                .iter()
                .map(|(edge, use_sense)| edge.oriented_ends(*use_sense))
                .collect::<Vec<_>>();
            let ring = ring_order::traversal_order(&ends)
                .into_iter()
                .map(|position| coedge_ids[position].clone())
                .collect();
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(ring, Vec::new()).map_err(|error| {
                        CodecError::malformed(format_args!(
                            "FCStd face {} loop {} has invalid ring: {error}",
                            face_id,
                            loop_index + 1,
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
            self.losses.push(FreecadLossCode::TopologyFaceBoundaryUnstated.note(format!(
                "payload {} face shape {} states no boundary wire{wires} on a {kind}, which no face covers whole: face {face_id} is stated partial",
                self.payload.id, face_use.shape,
            )));
        }
        ir.geometry.faces.push(Face {
            non_boundary_wires,
            id: face_id.clone(),
            shell: shell.clone(),
            surface: surface_id,
            sense: sense(face_reversed ^ normal_reversed),
            loops: face_loops,
            name: None,
            color: None,
            tolerance: PositiveLength::from_assigned_real(tolerance),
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

    /// The key of a face listed at `occurrence` under `shell` with sense
    /// `reversed`, and whether it is the occurrence's first use. A face shape
    /// listed again at one location identity under another shell, or with
    /// the other sense, is another face, as the two sides of a face that two
    /// solids share: its key appends `~use<n>`, `n` numbering the distinct
    /// uses in listing order from 2. A listing that repeats an earlier use
    /// restates that use's face. Only the first use binds the element name.
    fn face_use_key(
        &mut self,
        occurrence: &str,
        shell: &ShellId,
        reversed: bool,
    ) -> (String, bool) {
        let uses = self.face_uses.entry(occurrence.to_owned()).or_default();
        let position = match uses
            .iter()
            .position(|(used, sense)| used == shell && *sense == reversed)
        {
            Some(position) => position,
            None => {
                uses.push((shell.clone(), reversed));
                uses.len() - 1
            }
        };
        match position {
            0 => (occurrence.to_owned(), true),
            position => (format!("{occurrence}~use{}", position + 1), false),
        }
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
        let id = EdgeId::mint(crate::native::model_id("edge", &self.payload.id, &label))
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
        let param_range = curve_representation
            .and_then(|(_, representation)| representation.parameter_range())
            .or_else(|| {
                polygon_representation.and_then(|(_, representation)| {
                    self.polygon_parameters(representation)
                        .and_then(|parameters| Some([*parameters.first()?, *parameters.last()?]))
                })
            });
        let subset_range = curve_representation
            .and_then(|(_, representation)| match representation {
                TextEdgeRepresentation::Curve3d { curve, .. } => Some(*curve),
                _ => None,
            })
            .and_then(|source| {
                let base = CurveId::mint(crate::native::model_id(
                    "curve",
                    &self.payload.id,
                    format!("{source}"),
                ))
                .ok()?;
                occt_subset_local_range(ir, self.positions, &base, param_range?)
            });
        let param_range = match subset_range {
            Some(range) => Some(range),
            None => curve
                .as_ref()
                .and_then(|curve| self.positions.curve(ir, curve))
                .map_or(param_range, |curve| {
                    normalize_occt_curve_range(curve.geometry.solved()?, param_range)
                }),
        };
        let placed = PlacedEdge {
            id: id.clone(),
            start: start.clone(),
            end: end.clone(),
        };
        ir.geometry.edges.push(Edge {
            id: id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::from_finite_parts(curve, param_range)
                .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            tolerance: PositiveLength::from_assigned_real(tolerance),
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
                let polygon = &self.tables.polygons3d[polygon - 1];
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
        let id = Self::polygon_curve_id(edge, ordinal, false)?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: CurveId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Polyline({
                place_polyline_samples(&mut samples, carrier_transform)?;
                PolylineCurve::from_scaled_deflection(samples, deflection, scale)
                    .map_err(|error| CodecError::Malformed(error.to_string()))?
            })),
            source_object: Some(self.source_association()?),
        });
        if let TextEdgeRepresentation::PolygonPair {
            polygons,
            triangulation,
            ..
        } = representation
        {
            let IndexedPolygon {
                mut samples,
                deflection,
            } = self.indexed_polygon(polygons[1], *triangulation)?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: Self::polygon_curve_id(edge, ordinal, true)?,
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Polyline({
                    place_polyline_samples(&mut samples, carrier_transform)?;
                    PolylineCurve::from_scaled_deflection(samples, deflection, scale)
                        .map_err(|error| CodecError::Malformed(error.to_string()))?
                })),
                source_object: Some(self.source_association()?),
            });
        }
        Ok(id)
    }

    fn polygon_curve_id(
        edge: &EdgeId,
        ordinal: usize,
        secondary: bool,
    ) -> Result<CurveId, CodecError> {
        let id = if secondary {
            format!("{}:polygon:{}:secondary", edge.as_str(), ordinal + 1)
        } else {
            format!("{}:polygon:{}", edge.as_str(), ordinal + 1)
        };
        CurveId::mint(id).map_err(CodecError::malformed)
    }

    fn indexed_polygon(
        &self,
        index: usize,
        triangulation_index: usize,
    ) -> Result<IndexedPolygon, CodecError> {
        let polygon = &self.tables.polygons_on_triangulations[index - 1];
        let triangulation = &self.tables.triangulations[triangulation_index - 1];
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

    fn polygon_parameters(&self, representation: &TextEdgeRepresentation) -> Option<&[FiniteReal]> {
        match representation {
            TextEdgeRepresentation::Polygon3d { polygon, .. } => {
                self.tables.polygons3d[polygon - 1].parameters.as_deref()
            }
            TextEdgeRepresentation::PolygonOnTriangulation { polygon, .. } => {
                self.tables.polygons_on_triangulations[polygon - 1]
                    .parameters
                    .as_deref()
            }
            TextEdgeRepresentation::PolygonPair { polygons, .. } => {
                self.tables.polygons_on_triangulations[polygons[0] - 1]
                    .parameters
                    .as_deref()
            }
            _ => None,
        }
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
        let point_id = PointId::mint(crate::native::model_id("point", &self.payload.id, &label))
            .map_err(CodecError::malformed)?;
        let vertex_id = VertexId::mint(crate::native::model_id("vertex", &self.payload.id, &label))
            .map_err(CodecError::malformed)?;
        // A finite point and a finite location still multiply and add to a
        // non-finite coordinate, which states no position.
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
            id: vertex_id.clone(),
            point: point_id,
            tolerance: positive_tolerance(
                tolerance.get() * uniform_scale(transform.transform)?.get(),
            ),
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
        let base_id = CurveId::mint(crate::native::model_id(
            "curve",
            &self.payload.id,
            &base_key,
        ))
        .map_err(CodecError::malformed)?;
        if is_identity(transform) {
            return Ok(base_id);
        }
        let key = format!("{}@{}", source, transform_digest(transform));
        let id = CurveId::mint(crate::native::model_id("curve", &self.payload.id, &key))
            .map_err(CodecError::malformed)?;
        let cached_id = CurveId::mint(id.as_str().to_owned()).map_err(CodecError::malformed)?;
        if self.emitted_curves.insert(cached_id) {
            let base = self.positions.curve(ir, &base_id).ok_or_else(|| {
                CodecError::malformed(format_args!("missing curve table entry {source}"))
            })?;
            let geometry = transform_curve(&base.geometry, transform)?;
            let source_object = base.source_object.clone();
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry,
                source_object,
            });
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
        let mut base_id = SurfaceId::mint(crate::native::model_id(
            "surface",
            &self.payload.id,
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
            base_id = SurfaceId::mint(crate::native::model_id(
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
        let id = SurfaceId::mint(crate::native::model_id("surface", &self.payload.id, &key))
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
                id: id.clone(),
                geometry,
                source_object,
            });
            if has_procedural_construction {
                let admission = match self.procedural_admission.take() {
                    Some(admission) => admission,
                    None => {
                        cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
                    }
                };
                self.procedural_admission
                    .insert(admission)
                    .add_surface(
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

    /// Charge the loss for a face that encloses no (u, v) area.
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
            self.losses.push(FreecadLossCode::TopologyZeroAreaSeamFace.note(format!(
                "payload {} face shape {} runs each boundary wire out and back along one seam edge on one parameter-space curve, so it encloses no (u, v) area: the face is kept as stored",
                self.payload.id, face_use.shape,
            )));
        }
        Ok(())
    }

    /// Whether each boundary wire of a face uses one edge forward and reversed,
    /// and both uses read the same parameter-space curve on the face surface.
    fn encloses_no_area(
        &self,
        face: &TextTShape,
        face_transform: Located,
        surface: crate::brep::TableRef<TextSurface>,
        surface_transform: Located,
    ) -> Result<bool, CodecError> {
        let mut wires = 0_usize;
        for wire_use in face
            .children
            .iter()
            .filter(|child| self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Wire)
        {
            if !is_boundary(wire_use.orientation) {
                continue;
            }
            let wire_transform = self.compose(face_transform, self.location(wire_use.location)?)?;
            let uses = self
                .shape(wire_use.shape)?
                .children
                .iter()
                .filter(|child| {
                    self.tables.tshapes[child.shape - 1].kind() == TextShapeKind::Edge
                        && is_boundary(child.orientation)
                })
                .collect::<Vec<_>>();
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
            } = &self.tables.tshapes[first.shape - 1].geometry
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
            if self.tables.curve2ds[curves[0] - 1] != self.tables.curve2ds[curves[1] - 1] {
                return Ok(false);
            }
            wires += 1;
        }
        Ok(wires > 0)
    }

    fn face_pcurve(
        &mut self,
        edge_use: &TextShapeUse,
        edge_transform: Located,
        surface: Option<crate::brep::TableRef<TextSurface>>,
        surface_transform: Located,
    ) -> Result<Option<FacePcurve>, CodecError> {
        let Some(surface) = surface else {
            return Ok(None);
        };
        let TextTShapeGeometry::Edge {
            degenerated,
            representations,
            ..
        } = &self.tables.tshapes[edge_use.shape - 1].geometry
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
                self.losses
                    .push(FreecadLossCode::PcurveLocationAmbiguous.note(format!(
                    "edge TShape {} has equal-matrix pcurves but no matching native location chain",
                    edge_use.shape,
                )));
                return Ok(None);
            }
        };
        let reversed = is_reversed(edge_use.orientation);
        let (curve_index, parameter_range, secondary) = match representation {
            TextEdgeRepresentation::Pcurve {
                curve,
                parameter_range,
                ..
            } => (*curve, *parameter_range, false),
            TextEdgeRepresentation::PcurvePair {
                curves,
                parameter_range,
                ..
            } => {
                let secondary = reversed;
                (
                    if secondary { curves[1] } else { curves[0] },
                    *parameter_range,
                    secondary,
                )
            }
            _ => return Ok(None),
        };
        let read = match pcurve_geometry(self.ctx, &self.tables.curve2ds[curve_index - 1]) {
            Ok(geometry) => geometry,
            Err(PcurveGeometryError::Resource(error)) => return Err(error),
            Err(error) => {
                self.losses
                    .push(pcurve_loss(&self.payload.id, curve_index, Some(&error)));
                return Ok(None);
            }
        };
        let Some(geometry) = read else {
            self.losses
                .push(pcurve_loss(&self.payload.id, curve_index, None));
            return Ok(None);
        };
        let parameter_range = normalize_pcurve_parameter_range(&geometry, Some(parameter_range));
        Ok(Some((
            self.pcurve_id(edge_use.shape, index, secondary)?,
            bounded_pcurve_range(*degenerated, parameter_range),
        )))
    }

    /// The kind of the topology under `index`: a solid whose shells are all
    /// closed is `Solid`, a solid with an open shell is `Sheet`, and a solid
    /// with no shell or a non-shell child is `General`. A compound or compsolid
    /// has the kind its member shapes share, or `General` when they differ.
    /// `None` for a container with no members. Each distinct shape is visited
    /// once.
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
                // A solid bounds a volume only when every shell it owns is
                // closed; an open one leaves a sheet.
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
                TextShapeKind::Wire | TextShapeKind::Edge => BodyKind::Wire,
                TextShapeKind::Shell | TextShapeKind::Face => BodyKind::Sheet,
                TextShapeKind::Vertex => BodyKind::General,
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

    /// Whether the shell under `index` is closed: every non-degenerate edge
    /// occurrence of its faces' wires is used as often forward as reversed,
    /// in the orientation its face and wire give it. An edge where two parts
    /// of the boundary touch bounds four faces, two each way.
    /// An occurrence is an edge shape at its composed face, wire, and edge
    /// location, so one shape placed at two locations is two edges.
    fn shell_closed(&self, index: usize, shell: Located) -> Result<bool, CodecError> {
        let mut uses = HashMap::<OccurrenceKey, [u32; 2]>::default();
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
                        let sense = usize::from(is_reversed(edge_use.orientation) ^ wire_reversed);
                        let count = &mut uses
                            .entry(OccurrenceKey::new(edge_use.shape, edge_transform))
                            .or_default()[sense];
                        *count = count.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("shell edge use count overflows u32")
                        })?;
                    }
                }
            }
        }
        Ok(!uses.is_empty()
            && uses
                .values()
                .all(|&[forward, reversed]| forward > 0 && forward == reversed))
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

fn face_support_surface(mut surface: &TextSurface) -> &TextSurface {
    while let TextSurface::Trimmed { basis, .. } = surface {
        surface = basis.surface();
    }
    surface
}

fn bounded_pcurve_range(
    degenerated: bool,
    range: Option<[FiniteReal; 2]>,
) -> Option<[FiniteReal; 2]> {
    (!degenerated)
        .then_some(range)
        .flatten()
        .filter(|range| range[0] < range[1])
}

fn normalize_pcurve_parameter_range(
    geometry: &PcurveGeometry,
    range: Option<[FiniteReal; 2]>,
) -> Option<[FiniteReal; 2]> {
    let mut range = range?;
    let domain = match geometry {
        PcurveGeometry::Nurbs { nurbs } if nurbs.periodic() => return Some(range),
        PcurveGeometry::Nurbs { nurbs } => {
            let degree = usize::try_from(nurbs.degree()).ok()?;
            [
                *nurbs.knots().get(degree)?,
                *nurbs
                    .knots()
                    .get(nurbs.knots().len().checked_sub(degree + 1)?)?,
            ]
        }
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            let parameter_range = trimmed_pcurve.parameter_range();
            parameter_range.endpoints()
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
        .chain(domain)
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    // Snap neighborhoods must not overlap, even on a small or translated domain.
    let tolerance =
        (scale * EPS_TOPOLOGY_TRANSFER_GEOMETRY).min((0.25 * domain[1] - 0.25 * domain[0]).abs());
    for value in &mut range {
        if (domain[0]..=domain[1]).contains(&value.get()) {
            continue;
        }
        let lower_distance = (value.get() - domain[0]).abs();
        let upper_distance = (value.get() - domain[1]).abs();
        if lower_distance < upper_distance && lower_distance <= tolerance {
            *value = FiniteReal::new(domain[0])?;
        } else if upper_distance < lower_distance && upper_distance <= tolerance {
            *value = FiniteReal::new(domain[1])?;
        }
    }
    Some(range)
}

/// Partition faces into the classes of the transitive "shares a key" relation.
///
/// Components are ordered by their lowest face index, and each lists its faces
/// in ascending order.
fn connected_components(
    ctx: &DecodeContext<'_>,
    connectivity: &[HashSet<String>],
) -> Result<Vec<Vec<usize>>, CodecError> {
    let mut parent = ctx.alloc_filled(
        connectivity.len(),
        0_usize,
        "freecad connected-component parent",
    )?;
    for (face, slot) in parent.iter_mut().enumerate() {
        *slot = face;
    }
    let mut first_face_by_key = HashMap::<&str, usize>::default();
    for (face, keys) in connectivity.iter().enumerate() {
        for key in keys {
            match first_face_by_key.entry(key.as_str()) {
                std::collections::hash_map::Entry::Occupied(first) => {
                    let left = component_root(&mut parent, *first.get());
                    let right = component_root(&mut parent, face);
                    parent[left.max(right)] = left.min(right);
                }
                std::collections::hash_map::Entry::Vacant(first) => {
                    first.insert(face);
                }
            }
        }
    }
    let mut component_by_root = ctx.alloc_filled(
        connectivity.len(),
        None::<usize>,
        "freecad connected-component index",
    )?;
    let mut components = Vec::<Vec<usize>>::new();
    for face in 0..connectivity.len() {
        let root = component_root(&mut parent, face);
        let component = if let Some(component) = component_by_root[root] {
            component
        } else {
            let component = components.len();
            components.push(Vec::new());
            component_by_root[root] = Some(component);
            component
        };
        components[component].push(face);
    }
    Ok(components)
}

/// Root of `face` in a union-find forest, halving the path on the way.
fn component_root(parent: &mut [usize], mut face: usize) -> usize {
    while parent[face] != face {
        parent[face] = parent[parent[face]];
        face = parent[face];
    }
    face
}

/// The pcurve placed onto its support's parameter frame.
///
/// The affine coefficients come off the document, so a scale or offset that
/// drives one non-finite is a source the transform carrier refuses; `None`
/// then states that the placement is not representable, rather than panicking.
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
    FreecadLossCode::PcurveNotTransferred.note(message)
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

/// Read a 2D curve record into neutral geometry. `Ok(None)` states a record
/// the neutral model cannot carry; `Err` states a B-spline record whose lanes
/// the carrier refuses.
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

fn ensure_similarity(transform: Transform) -> Result<(), CodecError> {
    uniform_scale(transform).map(|_| ())
}

fn uniform_scale(transform: Transform) -> Result<cadmpeg_ir::scalar::PositiveReal, CodecError> {
    let columns = transform.linear_columns();
    let scale = cadmpeg_ir::scalar::PositiveReal::new(columns[0].norm()).ok_or_else(|| {
        CodecError::Malformed("B-rep location is not a finite similarity transform".into())
    })?;
    let lengths = columns.map(|column| column.norm());
    let units = columns.map(cadmpeg_ir::units::FiniteVector3::unit_nonzero);
    if lengths.iter().any(|length| {
        !length.is_finite()
            || (*length / scale.get() - 1.0).abs() > EPS_TOPOLOGY_TRANSFER_DEGENERATE
    }) || units.iter().any(Option::is_none)
        || units[0]
            .zip(units[1])
            .is_some_and(|(a, b)| a.dot(b).abs() > EPS_TOPOLOGY_TRANSFER_DEGENERATE)
        || units[0]
            .zip(units[2])
            .is_some_and(|(a, b)| a.dot(b).abs() > EPS_TOPOLOGY_TRANSFER_DEGENERATE)
        || units[1]
            .zip(units[2])
            .is_some_and(|(a, b)| a.dot(b).abs() > EPS_TOPOLOGY_TRANSFER_DEGENERATE)
    {
        return Err(CodecError::Malformed(
            "B-rep location is not a finite similarity transform".into(),
        ));
    }
    Ok(scale)
}

fn transform_curve(
    geometry: &CurveGeometry,
    transform: Transform,
) -> Result<CurveGeometry, CodecError> {
    ensure_similarity(transform)?;
    let solved = geometry.solved().ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented("carrier has no solved geometry".into())
    })?;
    let basis = solved.clone();
    Ok(CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedCurve::try_new(Box::new(basis), transform)
            .map_err(cadmpeg_core::CodecError::malformed)?,
    )))
}

fn transform_surface(
    geometry: &SurfaceGeometry,
    transform: Transform,
) -> Result<SurfaceGeometry, CodecError> {
    ensure_similarity(transform)?;
    let solved = geometry.solved().ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented("carrier has no solved geometry".into())
    })?;
    let basis = solved.clone();
    Ok(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(Box::new(basis), transform)
            .map_err(cadmpeg_core::CodecError::malformed)?,
    )))
}

/// Places every polyline sample, refusing a sample the transform sends out of
/// the finite range.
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

fn transform_normalized_vector(transform: Transform, vector: Vector3) -> Option<FiniteVector3> {
    UnitVector3::normalized_nonzero(transform.apply_vector(vector)?).map(FiniteVector3::from)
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
        let mut next_index = 1;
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
                let shape = &tables.tshapes[shape_use.shape - 1];
                if shape.kind() == target {
                    let key = (target, SourceOccurrenceKey::new(shape_use.shape, transform));
                    indices
                        .try_reserve(1)
                        .map_err(|_| locations::allocation_failed(ctx))?;
                    if let std::collections::hash_map::Entry::Vacant(e) = indices.entry(key) {
                        e.insert(next_index);
                        next_index += 1;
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
            let canonical = if value == 0.0 { 0.0 } else { value };
            bytes.extend_from_slice(&canonical.to_bits().to_le_bytes());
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
            losses.push(FreecadLossCode::TopologyFreeVertexIncidenceRetained.note(format!(
                "shell {} vertex {id} retains its additional free use in the native shape record; neutral incidence uses the edge endpoint",
                shell.id,
            )));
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

fn use_orientation(orientation: TextOrientation) -> cadmpeg_ir::topology::UseOrientation {
    use cadmpeg_ir::topology::UseOrientation;
    match orientation {
        TextOrientation::Forward => UseOrientation::Forward,
        TextOrientation::Reversed => UseOrientation::Reversed,
        TextOrientation::Internal => UseOrientation::Internal,
        TextOrientation::External => UseOrientation::External,
    }
}

fn retain_wire_owners(shells: &mut [Shell], coedges: &[Coedge], losses: &mut Vec<LossNote>) {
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
            losses.push(FreecadLossCode::TopologyWireOwnershipRetained.note(format!(
                "shell {} edge {id} retains additional wire incidence natively; boundary ownership or the first wire owner supplies neutral ownership",
                shell.id,
            )));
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

fn close_radial_rings(coedges: &mut [Coedge]) {
    let mut by_edge: HashMap<EdgeId, Vec<usize>> = HashMap::default();
    for (index, coedge) in coedges.iter().enumerate() {
        if !by_edge.contains_key(&coedge.edge) {
            let key = coedge.edge.clone();
            by_edge.insert(key, Vec::new());
        }
        if let Some(indices) = by_edge.get_mut(&coedge.edge) {
            indices.push(index);
        }
    }
    for indices in by_edge.values() {
        if let [first, second] = indices.as_slice() {
            coedges[*first].radial_next = coedges[*second].id.clone();
            coedges[*second].radial_next = coedges[*first].id.clone();
        }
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
    let mut matrix_match = false;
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
            matrix_match = true;
        }
    }
    if matches!(matched, PcurveSelection::Missing) && matrix_match {
        return Ok(PcurveSelection::AmbiguousLocation);
    }
    Ok(matched)
}

fn select_exact_curve_representation<'a>(
    edge: usize,
    representations: &'a [TextEdgeRepresentation],
    tables: &Tables<'_>,
) -> Result<Option<(usize, &'a TextEdgeRepresentation)>, CodecError> {
    let mut matches = representations
        .iter()
        .enumerate()
        .filter(|(_, representation)| {
            matches!(representation, TextEdgeRepresentation::Curve3d { .. })
        });
    let Some(first) = matches.next() else {
        return Ok(None);
    };
    if matches.any(|(_, representation)| {
        !equivalent_exact_curve_representation(first.1, representation, tables)
    }) {
        return Err(CodecError::malformed(format_args!(
            "edge TShape {edge} has non-equivalent 3D curve representations"
        )));
    }
    Ok(Some(first))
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
    let mut matches = representations
        .iter()
        .enumerate()
        .filter(|(_, representation)| {
            matches!(
                representation,
                TextEdgeRepresentation::Polygon3d { .. }
                    | TextEdgeRepresentation::PolygonOnTriangulation { .. }
                    | TextEdgeRepresentation::PolygonPair { .. }
            )
        });
    let Some(first) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "edge TShape {edge} has multiple fallback polygon representations"
        )));
    }
    Ok(Some(first))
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
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(subset) =
        procedural.definition()
    else {
        return None;
    };
    let [first, last] = subset.parameter_range().endpoints();
    let span = last - first;
    let period = positions
        .curve(ir, subset.source())
        .and_then(|source| source.geometry.solved())
        .and_then(occt_curve_period);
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
                let wrapped = local.rem_euclid(period);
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

fn occt_curve_period(geometry: &SolvedCurveGeometry) -> Option<f64> {
    match geometry {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            Some(std::f64::consts::TAU)
        }
        SolvedCurveGeometry::Nurbs(nurbs) if nurbs.periodic() => {
            let [lower, upper] = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints();
            Some(upper - lower).filter(|period| period.is_finite() && *period > 0.0)
        }
        SolvedCurveGeometry::Transformed(placed) => occt_curve_period(placed.basis()),
        _ => None,
    }
}

pub(crate) fn normalize_occt_curve_range(
    geometry: &SolvedCurveGeometry,
    range: Option<[FiniteReal; 2]>,
) -> Option<[FiniteReal; 2]> {
    match geometry {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            let [start, end] = range?;
            let sweep = end.get() - start.get();
            let tau = std::f64::consts::TAU;
            if !sweep.is_finite() || (sweep - tau).abs() <= EPS_TOPOLOGY_TRANSFER_GEOMETRY {
                return Some([start, end]);
            }
            let canonical_start = start.get().rem_euclid(tau);
            let canonical_start =
                if (tau - canonical_start).abs() <= EPS_TOPOLOGY_TRANSFER_EXACT_GEOMETRY {
                    0.0
                } else {
                    canonical_start
                };
            Some([
                FiniteReal::new(canonical_start)?,
                FiniteReal::new(canonical_start + sweep)?,
            ])
        }
        SolvedCurveGeometry::Parabola(parabola_curve) => {
            let focal_distance = parabola_curve.focal_distance().magnitude();
            let [start, end] = range?;
            Some([
                cadmpeg_ir::math::multiply_divide(start, FiniteReal::HALF, focal_distance)?,
                cadmpeg_ir::math::multiply_divide(end, FiniteReal::HALF, focal_distance)?,
            ])
        }
        SolvedCurveGeometry::Transformed(placed) => {
            normalize_occt_curve_range(placed.basis(), range)
        }
        SolvedCurveGeometry::Nurbs(nurbs) if !nurbs.periodic() => {
            let Some(domain) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs) else {
                return range;
            };
            let domain = domain.endpoints();
            let mut range = range?;
            let neighborhood = (0.25 * domain[1] - 0.25 * domain[0]).abs();
            for parameter in &mut range {
                let value = parameter.get();
                if (domain[0]..=domain[1]).contains(&value) {
                    continue;
                }
                let boundary = if value < domain[0] {
                    domain[0]
                } else {
                    domain[1]
                };
                let tolerance = (EPS_TOPOLOGY_TRANSFER_KNOT_ENDPOINT * boundary.abs().max(1.0))
                    .min(neighborhood);
                if (value - boundary).abs() <= tolerance {
                    *parameter = FiniteReal::new(boundary)?;
                }
            }
            Some(range)
        }
        _ => range,
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod admission_tests;

#[cfg(test)]
mod face_connectivity_tests;

#[cfg(test)]
mod numerical_range_tests;

#[cfg(test)]
mod located_geometry_tests;

#[cfg(test)]
mod pcurve_selection_tests;

#[cfg(test)]
mod trimmed_support_tests;
