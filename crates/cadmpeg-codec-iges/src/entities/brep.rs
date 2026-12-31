// SPDX-License-Identifier: Apache-2.0
//! Explicit IGES B-rep topology projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::composite::CompositeIndex;
use super::curve_uses::AgreedRange;
use super::geometry::ProjectionOutcome;
use super::pointer;
use super::trimming::{chain_ends, mapped_pcurve_ends, pcurve_geometry};
use cadmpeg_ir::topology::edge_balance::SenseUses;
use cadmpeg_ir::unknown::part::Cause;

use crate::directory::{DirectoryEntry, UseFlag};
use crate::global::ProjectedGlobal;
use crate::loss::IgesLossCode;
use crate::parameter::{pointers::CurveUses, ParameterRecord};
use cadmpeg_check::draft::{CommitSession, ModelDraft};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::end_order::{EndMisses, EndOrder};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId, Identity, PointId, SurfaceId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    radial_rings, AnchoredVertexUse, Body, BodyKind, Coedge, Edge, Face, Loop, LoopBoundary,
    PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

mod face_senses;
mod vertex_gaps;

use vertex_gaps::{GapCheckpoint, VertexGaps};

#[derive(Clone, Copy)]
struct EdgeDefinition {
    curve: u32,
    start_list: u32,
    start_index: usize,
    end_list: u32,
    end_index: usize,
}

#[derive(Clone)]
enum LoopUse {
    Edge {
        edge_list: u32,
        edge_index: usize,
        sense: Sense,
        pcurves: Vec<(bool, u32)>,
    },
    Vertex {
        vertex_list: u32,
        vertex_index: usize,
        pcurves: Vec<(bool, u32)>,
    },
}

#[derive(Clone)]
struct FaceDefinition {
    /// A loop that the record names is not read.
    partial: bool,
    surface: u32,
    loops: FaceLoopPointers,
}

#[derive(Clone)]
enum FaceLoopPointers {
    OuterFirst { outer: u32, inner: Vec<u32> },
    Unclassified { first: u32, rest: Vec<u32> },
}

impl FaceLoopPointers {
    fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let (first, rest) = match self {
            Self::OuterFirst { outer, inner } => (outer, inner),
            Self::Unclassified { first, rest } => (first, rest),
        };
        std::iter::once(*first).chain(rest.iter().copied())
    }
}

#[derive(Clone)]
struct ShellDefinition {
    form: i64,
    faces: Vec<(u32, Sense)>,
}

struct BodyDefinition<'a> {
    entry: &'a DirectoryEntry,
    kind: BodyKind,
    shells: Vec<(u32, Sense)>,
    closed: bool,
    transform: Option<cadmpeg_ir::transform::Transform>,
}

struct SurfaceSupport<'a> {
    sequence: u32,
    id: &'a SurfaceId,
    geometry: &'a cadmpeg_ir::geometry::SurfaceGeometry,
    factor: f64,
}

#[derive(Debug)]
enum PcurveProjectionError {
    Invalid(&'static str),
    Resource(CodecError),
}

impl From<CodecError> for PcurveProjectionError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

fn compose_sense(left: Sense, right: Sense) -> Sense {
    if left == right {
        Sense::Forward
    } else {
        Sense::Reversed
    }
}

/// The coedge a pole-vertex use follows in the face-use traversal. A traversal
/// that runs the source loop backward puts the use after the next edge use of
/// the source order.
fn vertex_use_anchor(
    coedge_by_use: &BTreeMap<usize, CoedgeId>,
    use_index: usize,
    use_count: usize,
    loop_sense: Sense,
) -> Option<&CoedgeId> {
    (1..=use_count).find_map(|distance| {
        let neighbour = match loop_sense {
            Sense::Forward => use_index
                .checked_add(use_count.checked_sub(distance)?)?
                .checked_rem(use_count)?,
            Sense::Reversed => use_index.checked_add(distance)?.checked_rem(use_count)?,
        };
        coedge_by_use.get(&neighbour)
    })
}

/// Whether a closed shell states its loops about the normals of its face uses.
/// Type 508 puts them about the support normals. The shell must break the
/// edge-use rule in that reading and keep it in the other.
fn loops_run_about_face_use_normals(
    shell: &ShellDefinition,
    faces: &BTreeMap<u32, FaceDefinition>,
    loops: &BTreeMap<u32, Vec<LoopUse>>,
) -> bool {
    let mut about_supports = BTreeMap::<_, Vec<Sense>>::new();
    let mut about_face_uses = BTreeMap::<_, Vec<Sense>>::new();
    for (face, face_sense) in &shell.faces {
        for use_ in faces[face]
            .loops
            .iter()
            .flat_map(|sequence| &loops[&sequence])
        {
            let LoopUse::Edge {
                edge_list,
                edge_index,
                sense,
                ..
            } = use_
            else {
                continue;
            };
            let edge = (*edge_list, *edge_index);
            about_supports
                .entry(edge)
                .or_default()
                .push(compose_sense(*sense, *face_sense));
            about_face_uses.entry(edge).or_default().push(*sense);
        }
    }
    closed_shell_radial_is_inconsistent(&about_supports)
        && !closed_shell_radial_is_inconsistent(&about_face_uses)
}

fn closed_shell_radial_is_inconsistent<K>(radial: &BTreeMap<K, Vec<Sense>>) -> bool {
    radial
        .values()
        .any(|uses| !uses.iter().copied().collect::<SenseUses>().once_each_way())
}

fn list_index(record: &ParameterRecord, index: usize) -> Option<usize> {
    record
        .integer(index)
        .and_then(|value| usize::try_from(value).ok())
        .and_then(|value| value.checked_sub(1))
}

fn topology_vertex(
    candidate: &mut ModelDraft,
    vertex_ids: &mut BTreeMap<(u32, usize), VertexId>,
    vertex_lists: &BTreeMap<u32, Vec<Point3>>,
    stem: &crate::ids::Stem,
    vertex_key: (u32, usize),
    recorded_points: &mut Vec<(PointId, crate::ids::Stem)>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(VertexId, bool)>, CodecError> {
    let (list, index) = vertex_key;
    if let Some(existing) = vertex_ids.get(&(list, index)) {
        return Ok(Some((existing.clone(), false)));
    }
    let Some(position) = FinitePoint3::new(vertex_lists[&list][index]) else {
        return Ok(None);
    };

    let slot = index
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("IGES vertex slot overflows"))?;
    let point_id = crate::ids::point(&stem.child(list).slot(slot));
    let point = Point::new(point_id.clone(), position, None);
    recorded_points.push((point_id.clone(), stem.clone()));
    let vertex_id = crate::ids::vertex(&stem.child(list).slot(slot));
    ctx.charge_entities(1, "iges_geometry_brep")?;
    candidate.geometry_mut().points.push(point);
    ctx.charge_entities(1, "iges_geometry_brep")?;
    candidate
        .geometry_mut()
        .vertices
        .push(Vertex::new(vertex_id.clone(), point_id));
    Ok(Some((
        vertex_ids.entry((list, index)).or_insert(vertex_id).clone(),
        true,
    )))
}

/// The neutral uses of one Type 508 parameter-curve collection, in the
/// traversal order of its owner. `traversal` is that traversal relative to the
/// source order: a backward traversal lists the uses in reverse source order,
/// and each use states the reversed interval of its parameter curve.
fn project_pcurve_uses(
    candidate: &mut ModelDraft,
    uses: &[(bool, u32)],
    resolved: Vec<(PcurveGeometry, [f64; 2])>,
    traversal: Sense,
    fit_tolerance: Option<f64>,
    id_stem: &crate::ids::Stem,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<PcurveUse>, PcurveProjectionError> {
    let mut projected = Vec::new();
    for (index, ((isoparametric, _), (geometry, range))) in uses.iter().zip(resolved).enumerate() {
        let parameter_range = cadmpeg_ir::scalar::FiniteVector::new(range).ok_or(
            PcurveProjectionError::Invalid(PcurveMetadata::NON_FINITE_PARAMETER_RANGE),
        )?;
        let use_range = match traversal {
            Sense::Forward => None,
            Sense::Reversed => Some(
                cadmpeg_ir::scalar::DirectedParameterRange::new([range[1], range[0]]).map_err(
                    |_| {
                        PcurveProjectionError::Invalid(
                            "a parameter curve has no interval whose reversal a use can state",
                        )
                    },
                )?,
            ),
        };
        let checked_tolerance = fit_tolerance
            .map(|value| {
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value).map_err(|_| {
                    PcurveProjectionError::Invalid(PcurveMetadata::INVALID_FIT_TOLERANCE)
                })
            })
            .transpose()?;

        let id = crate::ids::pcurve(&id_stem.slot(index));
        ctx.charge_entities(1, "iges_geometry_brep")?;
        candidate.geometry_mut().pcurves.push(Pcurve {
            id: id.clone(),
            geometry,
            metadata: PcurveMetadata::general(None, Some(parameter_range), checked_tolerance),
        });
        projected.push(PcurveUse {
            isoparametric: Some(*isoparametric),
            parameter_range: use_range,
            ..PcurveUse::new(id)
        });
    }
    if traversal == Sense::Reversed {
        projected.reverse();
    }
    Ok(projected)
}

type ResolvedPcurveUses = Vec<(PcurveGeometry, [f64; 2])>;

#[derive(Clone)]
struct ResolvedPcurve {
    use_: (PcurveGeometry, [f64; 2]),
    ends: (FinitePoint3, FinitePoint3),
    support: super::trimming::PcurveBounds,
}

type BodyPcurves = BTreeMap<(u32, u32), Option<ResolvedPcurve>>;
type PrecomputedPcurves = std::collections::HashMap<(u32, u32), Option<ResolvedPcurve>>;

struct BodyPcurveIndexes<'a> {
    model: Option<cadmpeg_ir::index::ModelIndex<'a>>,
    composite: Option<CompositeIndex>,
}

#[derive(Clone, Copy)]
struct PcurveEndpointCheck {
    start: Point3,
    end: Point3,
    tolerance: f64,
    allow_reversed: bool,
}

fn resolve_pcurve(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    sequence: u32,
    support: &SurfaceSupport<'_>,
    shared: &BrepSharedContext<'_, '_>,
    ctx: &DecodeContext<'_>,
    composite_index: Option<&CompositeIndex>,
) -> Result<Option<ResolvedPcurve>, super::composite::CompositeCurveError> {
    let tolerance = shared.tolerance;
    let Some((geometry, range)) = pcurve_geometry(
        index,
        sequence,
        &super::trimming::PcurveSupport {
            surface_id: support.id,
            geometry: support.geometry,
            factor: support.factor,
        },
        Some(tolerance),
        ctx,
        composite_index,
    )?
    else {
        return Ok(None);
    };
    let use_ = (geometry, range);
    let Some(ends) = mapped_pcurve_ends(index, support.id, &use_, tolerance, ctx)? else {
        return Ok(None);
    };
    let support_bounds = super::trimming::surface_parameter_bounds(index, support.id, ctx)?
        .or_else(|| {
            super::trimming::nurbs_support_domain(index, support.id)
                .map(|[u, v]| [Some(u[0]), Some(u[1]), Some(v[0]), Some(v[1])])
        });
    let intervals = super::trimming::surface_parameter_bound_intervals(
        support_bounds,
        support.id,
        shared.entries,
        shared.records,
        shared.precision,
    );
    let periodic = super::trimming::periodic_surface_parameters(support.geometry);
    let pcurve_curve_id = crate::ids::curve(&crate::ids::Stem::directory(sequence));
    let support_check = super::trimming::pcurve_bounds_on_support_with_source(
        index,
        &super::trimming::PcurveSupport {
            surface_id: support.id,
            geometry: support.geometry,
            factor: support.factor,
        },
        &pcurve_curve_id,
        (&use_.0, use_.1),
        (intervals, periodic, tolerance),
        &super::trimming::PcurveSource {
            entries: shared.entries,
            records: shared.records,
            precision: shared.precision,
        },
        ctx,
    )?;
    Ok(Some(ResolvedPcurve {
        use_,
        ends,
        support: support_check,
    }))
}

/// A face or a point of a body, with what names its source entry.
type FaceRecord = (FaceId, u32);
type PointRecord = (PointId, crate::ids::Stem);
/// The vertex or edge of each place in a source list.
type ListedVertices = BTreeMap<(u32, usize), VertexId>;
type ListedEdges = BTreeMap<(u32, usize), EdgeId>;

/// What a face, or one of its loops, adds to a body, so that one that fails
/// leaves nothing behind.
struct Attempt {
    /// The lengths of the arenas and of the two records at the start.
    marks: [usize; 9],
    vertex_keys: Vec<(u32, usize)>,
    edge_keys: Vec<(u32, usize)>,
    consumed: Vec<u32>,
    radial: Vec<(u32, u32, usize)>,
    added_curves: Vec<String>,
    gaps: GapCheckpoint,
}

impl Attempt {
    fn begin(
        candidate: &mut ModelDraft,
        (faces, points): (&[FaceRecord], &[PointRecord]),
        vertex_gaps: &VertexGaps,
    ) -> Self {
        let geometry = candidate.geometry_mut();
        Self {
            marks: [
                geometry.points.len(),
                geometry.vertices.len(),
                geometry.edges.len(),
                geometry.pcurves.len(),
                geometry.coedges.len(),
                geometry.loops.len(),
                geometry.faces.len(),
                faces.len(),
                points.len(),
            ],
            vertex_keys: Vec::new(),
            edge_keys: Vec::new(),
            consumed: Vec::new(),
            radial: Vec::new(),
            added_curves: Vec::new(),
            gaps: vertex_gaps.begin_face(),
        }
    }

    /// Keeps what a later attempt added as part of this one.
    fn absorb(&mut self, later: Self) {
        self.vertex_keys.extend(later.vertex_keys);
        self.edge_keys.extend(later.edge_keys);
        self.consumed.extend(later.consumed);
        self.radial.extend(later.radial);
        self.added_curves.extend(later.added_curves);
        self.gaps.absorb(later.gaps);
    }

    fn undo(
        self,
        candidate: &mut ModelDraft,
        (faces, points): (&mut Vec<FaceRecord>, &mut Vec<PointRecord>),
        (vertex_ids, edge_ids): (&mut ListedVertices, &mut ListedEdges),
        (consumed, added_curves): (&mut BTreeSet<u32>, &mut BTreeSet<String>),
        radial: &mut BTreeMap<(u32, u32, usize), Vec<Sense>>,
        vertex_gaps: &mut VertexGaps,
    ) {
        let [point, vertex, edge, pcurve, coedge, loop_, face, face_record, point_record] =
            self.marks;
        let geometry = candidate.geometry_mut();
        geometry.points.truncate(point);
        geometry.vertices.truncate(vertex);
        geometry.edges.truncate(edge);
        geometry.pcurves.truncate(pcurve);
        geometry.coedges.truncate(coedge);
        geometry.loops.truncate(loop_);
        geometry.faces.truncate(face);
        faces.truncate(face_record);
        points.truncate(point_record);
        for key in self.vertex_keys {
            vertex_ids.remove(&key);
        }
        for key in self.edge_keys {
            edge_ids.remove(&key);
        }
        for sequence in self.consumed {
            consumed.remove(&sequence);
        }
        for key in self.radial.into_iter().rev() {
            if let Some(senses) = radial.get_mut(&key) {
                senses.pop();
                if senses.is_empty() {
                    radial.remove(&key);
                }
            }
        }
        for curve in self.added_curves {
            added_curves.remove(&curve);
        }
        vertex_gaps.rollback(self.gaps);
    }
}

#[derive(Default)]
struct EdgesByCurve {
    indexed: usize,
    positions: std::collections::HashMap<String, Vec<usize>>,
}

impl EdgesByCurve {
    fn from_edges(edges: &[Edge]) -> Self {
        let mut out = Self::default();
        out.advance(edges);
        out
    }

    fn advance(&mut self, edges: &[Edge]) {
        for (position, edge) in edges.iter().enumerate().skip(self.indexed) {
            if let Some(carrier) = edge.curve() {
                match self.positions.get_mut(carrier.as_str()) {
                    Some(indexed) => indexed.push(position),
                    None => {
                        self.positions
                            .insert(carrier.as_str().to_owned(), vec![position]);
                    }
                }
            }
        }
        self.indexed = edges.len();
    }

    fn get(&mut self, edges: &[Edge], curve: &str) -> Option<&[usize]> {
        self.advance(edges);
        self.positions.get(curve).map(Vec::as_slice)
    }

    fn get_readonly(&self, curve: &str) -> Option<&[usize]> {
        self.positions.get(curve).map(Vec::as_slice)
    }
}

enum BrepPcurveLookup<'a, 'b> {
    Owned(&'b mut BodyPcurveIndexes<'a>),
    Shared {
        source: &'a CadIr,
        cache: &'b std::sync::OnceLock<(cadmpeg_ir::index::ModelIndex<'a>, CompositeIndex)>,
    },
}

enum BrepEdgesLookup<'b> {
    Owned(&'b mut EdgesByCurve),
    ReadOnly(&'b EdgesByCurve),
}

impl BrepEdgesLookup<'_> {
    fn get(&mut self, edges: &[Edge], curve: &str) -> Option<&[usize]> {
        match self {
            Self::Owned(map) => map.get(edges, curve),
            Self::ReadOnly(map) => map.get_readonly(curve),
        }
    }
}

fn missing_pcurve(ir: &CadIr, uses: &[(bool, u32)]) -> Option<u32> {
    uses.iter().map(|(_, sequence)| *sequence).find(|sequence| {
        let id = crate::ids::curve(&crate::ids::Stem::directory(*sequence));
        !ir.geometry.curves.iter().any(|curve| curve.id == id)
    })
}

struct PcurveCache<'p> {
    seen: &'p mut BodyPcurves,
    precomputed: Option<&'p PrecomputedPcurves>,
}

fn resolve_pcurve_uses<'a>(
    shared: &BrepSharedContext<'a, '_>,
    uses: &[(bool, u32)],
    support: &SurfaceSupport<'_>,
    endpoints: PcurveEndpointCheck,
    ctx: &DecodeContext<'_>,
    indexes: &mut BrepPcurveLookup<'a, '_>,
    cache: &mut PcurveCache<'_>,
) -> Result<
    Option<(ResolvedPcurveUses, Sense, super::trimming::PcurveBounds)>,
    super::composite::CompositeCurveError,
> {
    let source = shared.ir;
    let PcurveEndpointCheck {
        start: expected_start,
        end: expected_end,
        tolerance,
        allow_reversed,
    } = endpoints;
    if uses.is_empty() {
        return Ok(Some((
            Vec::new(),
            Sense::Forward,
            super::trimming::PcurveBounds::Within,
        )));
    }
    let (index, composite_index) = match indexes {
        BrepPcurveLookup::Owned(owned) => {
            if owned.model.is_none() {
                owned.model = Some(cadmpeg_ir::index::ModelIndex::new_model_only(source));
            }
            if owned.composite.is_none() {
                owned.composite = Some(CompositeIndex::from_ir(source));
            }
            let Some(index) = owned.model.as_ref() else {
                return Ok(None);
            };
            (index, owned.composite.as_ref())
        }
        BrepPcurveLookup::Shared { source, cache } => {
            let (index, composite) = cache.get_or_init(|| {
                (
                    cadmpeg_ir::index::ModelIndex::new_model_only(source),
                    CompositeIndex::from_ir(source),
                )
            });
            (index, Some(composite))
        }
    };
    let mut resolved = Vec::new();
    let mut mapped = Vec::new();
    let mut checked = super::trimming::PcurveBounds::Within;
    for (_, sequence) in uses {
        let key = (*sequence, support.sequence);
        let pcurve = if let Some(pre) = cache.precomputed.and_then(|map| map.get(&key)) {
            let Some(pcurve) = pre.as_ref() else {
                return Ok(None);
            };
            pcurve.clone()
        } else {
            match cache.seen.get(&key) {
                Some(Some(pcurve)) => pcurve.clone(),
                seen => {
                    let repeated = seen.is_some();
                    let Some(pcurve) =
                        resolve_pcurve(index, *sequence, support, shared, ctx, composite_index)?
                    else {
                        return Ok(None);
                    };
                    cache.seen.insert(key, repeated.then(|| pcurve.clone()));
                    pcurve
                }
            }
        };
        checked = checked.worse(pcurve.support);
        resolved.push(pcurve.use_);
        mapped.push(pcurve.ends);
    }
    let Some((start, end)) = chain_ends(&mapped, tolerance) else {
        return Ok(None);
    };
    let order = EndMisses::new(
        [start, end].map(FinitePoint3::get),
        [expected_start, expected_end],
    )
    .within(tolerance);
    let sense = match order {
        Some(EndOrder::Along | EndOrder::Either) => Sense::Forward,
        Some(EndOrder::Against) if allow_reversed => Sense::Reversed,
        _ => return Ok(None),
    };
    Ok(Some((resolved, sense, checked)))
}

struct BrepSharedContext<'a, 'entry> {
    ir: &'a CadIr,
    surface_positions: &'a BTreeMap<String, usize>,
    curve_positions: &'a BTreeMap<String, usize>,
    shell_definitions: &'a BTreeMap<u32, ShellDefinition>,
    faces: &'a BTreeMap<u32, FaceDefinition>,
    loops: &'a BTreeMap<u32, Vec<LoopUse>>,
    vertex_lists: &'a BTreeMap<u32, Vec<Point3>>,
    edge_lists: &'a BTreeMap<u32, Vec<EdgeDefinition>>,
    entries: &'a crate::directory::SeqIndex<&'entry DirectoryEntry>,
    records: &'a BTreeMap<u32, &'entry ParameterRecord>,
    precision: crate::global::RealPrecision,
    factor: f64,
    tolerance: f64,
    _marker: std::marker::PhantomData<&'entry DirectoryEntry>,
}

struct StagedBrepBody<'entry> {
    entry: &'entry DirectoryEntry,
    losses: Vec<LossNote>,
    recorded_body: (BodyId, u32, crate::ids::Stem),
    recorded_faces: Vec<(FaceId, u32)>,
    recorded_points: Vec<(PointId, crate::ids::Stem)>,
    consumed: BTreeSet<u32>,
    edge_list_sequences: Vec<u32>,
    vertex_list_sequences: Vec<u32>,
    read_curves: BTreeSet<String>,
    added_curves: BTreeSet<String>,
    candidate: Option<ModelDraft>,
}

fn stage_brep_body<'a, 'entry>(
    definition: &BodyDefinition<'entry>,
    shared: &BrepSharedContext<'a, 'entry>,
    edges_by_curve: &mut BrepEdgesLookup<'_>,
    pcurve_indexes: &mut BrepPcurveLookup<'a, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<StagedBrepBody<'entry>, CodecError> {
    stage_brep_body_with_precomputed(
        definition,
        shared,
        edges_by_curve,
        pcurve_indexes,
        None,
        ctx,
    )
}

fn stage_brep_body_with_precomputed<'a, 'entry>(
    definition: &BodyDefinition<'entry>,
    shared: &BrepSharedContext<'a, 'entry>,
    edges_by_curve: &mut BrepEdgesLookup<'_>,
    pcurve_indexes: &mut BrepPcurveLookup<'a, '_>,
    precomputed: Option<&PrecomputedPcurves>,
    ctx: &DecodeContext<'_>,
) -> Result<StagedBrepBody<'entry>, CodecError> {
    let ir = shared.ir;
    let entry = definition.entry;
    let mut losses = Vec::new();
    let mut body_pcurves = BodyPcurves::new();
    let mut candidate = ModelDraft::new();
    let stem = crate::ids::Stem::directory(entry.sequence);
    let body_id = crate::ids::body(&stem);
    let recorded_body = (body_id.clone(), entry.sequence, stem.clone());
    let mut recorded_faces = Vec::new();
    let mut recorded_points = Vec::new();
    let projected: Identity = if entry.entity_type == 186 {
        body_id.clone().into()
    } else {
        crate::ids::shell(&stem).into()
    };
    let region_id = crate::ids::region(&stem);
    let mut vertex_ids = BTreeMap::<(u32, usize), VertexId>::new();
    let mut edge_ids = BTreeMap::<(u32, usize), EdgeId>::new();
    let mut radial = BTreeMap::<(u32, u32, usize), Vec<Sense>>::new();
    let mut region_shells = Vec::new();
    let mut consumed = BTreeSet::new();
    let mut read_curves = BTreeSet::new();
    let mut added_curves = BTreeSet::new();
    let mut vertex_gaps = VertexGaps::default();
    let mut assumed_loop_shells = Vec::new();
    let mut valid = true;
    let mut needs = None;
    let mut body_incomplete = false;
    for (shell_sequence, shell_sense) in definition.shells.iter().copied() {
        let shell_definition = &shared.shell_definitions[&shell_sequence];
        let shell_stem = if shell_sequence == entry.sequence && definition.shells.len() == 1 {
            std::borrow::Cow::Borrowed(&stem)
        } else {
            std::borrow::Cow::Owned(stem.child(shell_sequence))
        };
        let shell_id = crate::ids::shell(&shell_stem);
        let about_face_uses = definition.closed
            && loops_run_about_face_use_normals(shell_definition, shared.faces, shared.loops);
        if about_face_uses {
            assumed_loop_shells.push(shell_sequence);
        }
        let mut shell_faces_kept = 0_usize;
        let mut shell_incomplete = false;
        for &(face_sequence, native_face_sense) in &shell_definition.faces {
            let mut face = Attempt::begin(
                &mut candidate,
                (&recorded_faces, &recorded_points),
                &vertex_gaps,
            );
            // The first use that leaves the support, and the first left unchecked.
            let mut face_pcurve_outside: Option<&'static str> = None;
            let mut face_pcurve_unchecked: Option<&'static str> = None;
            let face_sense = compose_sense(native_face_sense, shell_sense);
            let loop_sense = if about_face_uses {
                shell_sense
            } else {
                face_sense
            };
            let face_definition = &shared.faces[&face_sequence];
            let surface_id =
                crate::ids::surface(&crate::ids::Stem::directory(face_definition.surface));
            let Some(support_geometry) = shared
                .surface_positions
                .get(surface_id.as_str())
                .and_then(|position| ir.geometry.surfaces.get(*position))
                .map(|surface| &surface.geometry)
            else {
                needs = Some(face_definition.surface);
                shell_incomplete = true;
                continue;
            };
            let face_id = crate::ids::face(&shell_stem.child(face_sequence));
            recorded_faces.push((face_id.clone(), face_sequence));
            let loop_id_for = |sequence| crate::ids::r#loop(&shell_stem.child(sequence));
            let mut face_valid = true;
            let mut face_partial = face_definition.partial;
            let mut kept_loops = Vec::new();
            for loop_sequence in face_definition.loops.iter() {
                let mut attempt = Attempt::begin(
                    &mut candidate,
                    (&recorded_faces, &recorded_points),
                    &vertex_gaps,
                );
                let support_before = (face_pcurve_outside, face_pcurve_unchecked);
                let built = 'built: {
                    let mut valid = true;
                    let uses = &shared.loops[&loop_sequence];
                    let loop_id = loop_id_for(loop_sequence);
                    let mut edge_use_indices = Vec::new();
                    let mut coedge_ids = Vec::new();
                    let mut coedge_by_use = BTreeMap::new();
                    for (index, use_) in uses.iter().enumerate() {
                        if matches!(use_, LoopUse::Edge { .. }) {
                            edge_use_indices.push(index);
                            let coedge_id =
                                crate::ids::coedge(&shell_stem.child(loop_sequence).slot(index));
                            coedge_by_use.insert(index, coedge_id.clone());
                            coedge_ids.push(coedge_id);
                        }
                    }
                    let mut loop_vertex_uses = Vec::new();
                    for (use_index, use_) in uses.iter().enumerate() {
                        let LoopUse::Edge {
                            edge_list,
                            edge_index,
                            sense,
                            pcurves,
                        } = use_
                        else {
                            let LoopUse::Vertex {
                                vertex_list,
                                vertex_index,
                                pcurves,
                            } = use_
                            else {
                                continue;
                            };
                            let Some((vertex, inserted)) = topology_vertex(
                                &mut candidate,
                                &mut vertex_ids,
                                shared.vertex_lists,
                                &stem,
                                (*vertex_list, *vertex_index),
                                &mut recorded_points,
                                ctx,
                            )?
                            else {
                                super::push_geometry_loss(
                                    &mut losses,
                                    entry,
                                    Cause::Undecoded,
                                    format_args!(
                                        "a loop vertex position states a non-finite coordinate"
                                    ),
                                );
                                valid = false;
                                break;
                            };
                            if inserted {
                                attempt.vertex_keys.push((*vertex_list, *vertex_index));
                            }
                            let after = vertex_use_anchor(
                                &coedge_by_use,
                                use_index,
                                uses.len(),
                                loop_sense,
                            )
                            .cloned();
                            let expected = shared.vertex_lists[vertex_list][*vertex_index];
                            for &(_, pc_seq) in pcurves {
                                read_curves.insert(
                                    crate::ids::curve(&crate::ids::Stem::directory(pc_seq))
                                        .as_str()
                                        .to_owned(),
                                );
                            }
                            let Some((resolved, _, support)) = (match resolve_pcurve_uses(
                                shared,
                                pcurves,
                                &SurfaceSupport {
                                    sequence: face_definition.surface,
                                    id: &surface_id,
                                    geometry: support_geometry,
                                    factor: shared.factor,
                                },
                                PcurveEndpointCheck {
                                    start: expected,
                                    end: expected,
                                    tolerance: shared.tolerance,
                                    allow_reversed: false,
                                },
                                ctx,
                                pcurve_indexes,
                                &mut PcurveCache {
                                    seen: &mut body_pcurves,
                                    precomputed,
                                },
                            ) {
                                Ok(resolved) => resolved,
                                Err(error) => {
                                    let error = error.non_resource()?;
                                    super::push_geometry_loss(
                                        &mut losses,
                                        entry,
                                        Cause::Undecoded,
                                        format_args!(
                                            "a loop vertex-use pcurve states no carrier: {error}"
                                        ),
                                    );
                                    valid = false;
                                    break;
                                }
                            }) else {
                                needs = missing_pcurve(ir, pcurves);
                                super::give_up_needing(
                                    &mut losses,
                                    entry,
                                    Some(projected.clone()),
                                    needs,
                                    Cause::Undecoded,
                                    super::geometry_note(
                                        entry,
                                        format_args!(
                                            "loop vertex-use pcurves disagree with the pole vertex"
                                        ),
                                    ),
                                );
                                valid = false;
                                break;
                            };
                            support.note(
                                "loop vertex-use",
                                &mut face_pcurve_outside,
                                &mut face_pcurve_unchecked,
                            );
                            let projected = match project_pcurve_uses(
                                &mut candidate,
                                pcurves,
                                resolved,
                                loop_sense,
                                Some(shared.tolerance),
                                &shell_stem.child(loop_sequence).slot(use_index),
                                ctx,
                            ) {
                                Ok(projected) => projected,
                                Err(PcurveProjectionError::Invalid(error)) => {
                                    super::push_geometry_loss(
                                        &mut losses,
                                        entry,
                                        Cause::Undecoded,
                                        format_args!("{error}"),
                                    );
                                    valid = false;
                                    break;
                                }
                                Err(PcurveProjectionError::Resource(error)) => return Err(error),
                            };
                            loop_vertex_uses.push((vertex, after, projected));
                            continue;
                        };
                        let edge_definition = shared.edge_lists[edge_list][*edge_index];
                        let mut placed = true;
                        for (list, index) in [
                            (edge_definition.start_list, edge_definition.start_index),
                            (edge_definition.end_list, edge_definition.end_index),
                        ] {
                            let vertex_placed = topology_vertex(
                                &mut candidate,
                                &mut vertex_ids,
                                shared.vertex_lists,
                                &stem,
                                (list, index),
                                &mut recorded_points,
                                ctx,
                            )?;
                            if matches!(vertex_placed, Some((_, true))) {
                                attempt.vertex_keys.push((list, index));
                            }
                            placed = vertex_placed.is_some() && placed;
                        }
                        if !placed {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!(
                                    "an edge vertex position states a non-finite coordinate"
                                ),
                            );
                            valid = false;
                            break;
                        }
                        let edge_key = (*edge_list, *edge_index);
                        let natural_start = shared.vertex_lists[&edge_definition.start_list]
                            [edge_definition.start_index];
                        let natural_end = shared.vertex_lists[&edge_definition.end_list]
                            [edge_definition.end_index];
                        let (expected_start, expected_end) = if *sense == Sense::Forward {
                            (natural_start, natural_end)
                        } else {
                            (natural_end, natural_start)
                        };
                        for &(_, pc_seq) in pcurves {
                            read_curves.insert(
                                crate::ids::curve(&crate::ids::Stem::directory(pc_seq))
                                    .as_str()
                                    .to_owned(),
                            );
                        }
                        let Some((resolved, mut pcurve_traversal, support)) =
                            (match resolve_pcurve_uses(
                                shared,
                                pcurves,
                                &SurfaceSupport {
                                    sequence: face_definition.surface,
                                    id: &surface_id,
                                    geometry: support_geometry,
                                    factor: shared.factor,
                                },
                                PcurveEndpointCheck {
                                    start: expected_start,
                                    end: expected_end,
                                    tolerance: shared.tolerance,
                                    allow_reversed: *sense == Sense::Reversed,
                                },
                                ctx,
                                pcurve_indexes,
                                &mut PcurveCache {
                                    seen: &mut body_pcurves,
                                    precomputed,
                                },
                            ) {
                                Ok(resolved) => resolved,
                                Err(error) => {
                                    let error = error.non_resource()?;
                                    super::push_geometry_loss(
                                        &mut losses,
                                        entry,
                                        Cause::Undecoded,
                                        format_args!(
                                            "a loop edge-use pcurve states no carrier: {error}"
                                        ),
                                    );
                                    valid = false;
                                    break;
                                }
                            })
                        else {
                            needs = missing_pcurve(ir, pcurves);
                            super::give_up_needing(
                                &mut losses,
                                entry,
                                Some(projected.clone()),
                                needs,
                                Cause::Undecoded,
                                super::geometry_note(
                                    entry,
                                    format_args!(
                                        "loop edge-use pcurves disagree with the edge vertices"
                                    ),
                                ),
                            );
                            valid = false;
                            break;
                        };
                        support.note(
                            "loop edge-use",
                            &mut face_pcurve_outside,
                            &mut face_pcurve_unchecked,
                        );
                        let edge_id = if let Some(id) = edge_ids.get(&edge_key) {
                            id.clone()
                        } else {
                            let curve_id = crate::ids::curve(&crate::ids::Stem::directory(
                                edge_definition.curve,
                            ));
                            read_curves.insert(curve_id.as_str().to_owned());
                            let Some(candidates) =
                                edges_by_curve.get(&ir.geometry.edges, curve_id.as_str())
                            else {
                                needs = Some(edge_definition.curve);
                                valid = false;
                                break;
                            };
                            let Some(curve) = shared
                                .curve_positions
                                .get(curve_id.as_str())
                                .and_then(|position| ir.geometry.curves.get(*position))
                            else {
                                super::push_geometry_loss(
                                    &mut losses,
                                    entry,
                                    Cause::Undecoded,
                                    format_args!(
                                        "edge curve endpoints disagree with the vertex-list points"
                                    ),
                                );
                                valid = false;
                                break;
                            };
                            let ranges = || {
                                candidates.iter().filter_map(|position| {
                                    ir.geometry.edges.get(*position)?.param_range()
                                })
                            };
                            let vertices = [
                                (edge_definition.start_list, edge_definition.start_index),
                                (edge_definition.end_list, edge_definition.end_index),
                            ];
                            let agreed = match curve.geometry.solved() {
                                Some(geometry) => vertex_gaps.agreed_range(
                                    ctx,
                                    geometry,
                                    ranges,
                                    [(vertices[0], natural_start), (vertices[1], natural_end)],
                                    shared.tolerance,
                                    &mut attempt.gaps,
                                )?,
                                None => AgreedRange::Unstated,
                            };
                            let range = match agreed {
                                AgreedRange::Stated(range, ()) => range,
                                AgreedRange::Unstated => {
                                    super::push_geometry_loss(
                                        &mut losses,
                                        entry,
                                        Cause::Undecoded,
                                        format_args!(
                                        "edge curve endpoints disagree with the vertex-list points"
                                    ),
                                    );
                                    valid = false;
                                    break;
                                }
                                AgreedRange::Different => {
                                    super::push_geometry_loss(
                                        &mut losses,
                                        entry,
                                        Cause::Undecoded,
                                        format_args!(
                                        "edge curve maps to multiple ambiguous edge occurrences"
                                    ),
                                    );
                                    valid = false;
                                    break;
                                }
                            };
                            let slot = edge_key
                                .1
                                .checked_add(1)
                                .ok_or_else(|| CodecError::malformed("IGES edge slot overflows"))?;
                            let id = crate::ids::edge(&stem.child(edge_key.0).slot(slot));
                            if added_curves.insert(curve_id.as_str().to_owned()) {
                                attempt.added_curves.push(curve_id.as_str().to_owned());
                            }
                            let carrier = match cadmpeg_ir::topology::EdgeCarrier::new(
                                Some(curve_id),
                                Some(range.get()),
                            ) {
                                Ok(carrier) => carrier,
                                Err(error) => {
                                    super::push_geometry_loss(
                                        &mut losses,
                                        entry,
                                        Cause::Undecoded,
                                        format_args!("{error}"),
                                    );
                                    valid = false;
                                    break;
                                }
                            };

                            ctx.charge_entities(1, "iges_geometry_brep")?;
                            candidate.geometry_mut().edges.push(Edge {
                                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                                    vertex_ids[&(
                                        edge_definition.start_list,
                                        edge_definition.start_index,
                                    )]
                                        .clone(),
                                    vertex_ids
                                        [&(edge_definition.end_list, edge_definition.end_index)]
                                        .clone(),
                                )),
                                ..Edge::new(id.clone(), carrier)
                            });
                            edge_ids.insert(edge_key, id.clone());
                            attempt.edge_keys.push(edge_key);
                            id
                        };
                        if *sense == Sense::Reversed
                            && expected_start.distance(expected_end) <= shared.tolerance
                            && resolved.len() == 1
                        {
                            if let Some(edge_record) = candidate
                                .geometry()
                                .edges
                                .iter()
                                .find(|edge| edge.id == edge_id)
                            {
                                let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
                                if super::trimming::closed_pcurve_direction(
                                    edge_record,
                                    &model_index,
                                    &surface_id,
                                    &resolved,
                                    shared.tolerance,
                                    ctx,
                                )? == Some(Sense::Forward)
                                {
                                    pcurve_traversal = Sense::Reversed;
                                }
                            }
                        }
                        let projected = match project_pcurve_uses(
                            &mut candidate,
                            pcurves,
                            resolved,
                            compose_sense(loop_sense, pcurve_traversal),
                            Some(shared.tolerance),
                            &shell_stem.child(loop_sequence).slot(use_index),
                            ctx,
                        ) {
                            Ok(projected) => projected,
                            Err(PcurveProjectionError::Invalid(error)) => {
                                super::push_geometry_loss(
                                    &mut losses,
                                    entry,
                                    Cause::Undecoded,
                                    format_args!("{error}"),
                                );
                                valid = false;
                                break;
                            }
                            Err(PcurveProjectionError::Resource(error)) => return Err(error),
                        };
                        let Some(coedge_position) = edge_use_indices
                            .iter()
                            .position(|index| *index == use_index)
                        else {
                            valid = false;
                            break;
                        };
                        let coedge_id = coedge_ids[coedge_position].clone();
                        let use_sense = compose_sense(*sense, loop_sense);
                        let radial_key = (shell_sequence, edge_key.0, edge_key.1);
                        radial.entry(radial_key).or_default().push(use_sense);
                        attempt.radial.push(radial_key);

                        ctx.charge_entities(1, "iges_geometry_brep")?;
                        candidate.geometry_mut().coedges.push(Coedge {
                            pcurves: projected,
                            ..Coedge::new(
                                coedge_id.clone(),
                                loop_id.clone(),
                                edge_id,
                                coedge_id,
                                use_sense,
                            )
                        });
                    }
                    if !valid {
                        break 'built false;
                    }
                    let boundary = if coedge_ids.is_empty() {
                        let mut uses = loop_vertex_uses.into_iter();
                        let Some((vertex, None, pcurves)) = uses.next() else {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!(
                                "vertex-only loop does not contain exactly one unanchored vertex"
                            ),
                            );
                            break 'built false;
                        };
                        if uses.next().is_some() {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!(
                                "vertex-only loop does not contain exactly one unanchored vertex"
                            ),
                            );
                            break 'built false;
                        }
                        LoopBoundary::Vertex { vertex, pcurves }
                    } else {
                        if loop_sense == Sense::Reversed {
                            coedge_ids.reverse();
                            loop_vertex_uses.reverse();
                        }
                        let Some(vertex_uses) = loop_vertex_uses
                            .into_iter()
                            .map(|(vertex, after, pcurves)| {
                                let after = after?;
                                coedge_ids.contains(&after).then_some(AnchoredVertexUse {
                                    pcurves,
                                    ..AnchoredVertexUse::new(vertex, after)
                                })
                            })
                            .collect::<Option<Vec<_>>>()
                        else {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!("edge loop contains an unanchored vertex use"),
                            );
                            break 'built false;
                        };
                        let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(coedge_ids, vertex_uses)
                        else {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!("edge loop has no coedges"),
                            );
                            break 'built false;
                        };
                        LoopBoundary::Ring(ring)
                    };

                    ctx.charge_entities(1, "iges_geometry_brep")?;
                    candidate.geometry_mut().loops.push(Loop {
                        id: loop_id.clone(),
                        face: face_id.clone(),
                        boundary,
                    });
                    if consumed.insert(loop_sequence) {
                        attempt.consumed.push(loop_sequence);
                    }
                    true
                };
                if built {
                    face.absorb(attempt);
                    kept_loops.push(loop_sequence);
                    continue;
                }
                let outer_lost = matches!(
                    face_definition.loops,
                    FaceLoopPointers::OuterFirst { outer, .. } if outer == loop_sequence
                );
                attempt.undo(
                    &mut candidate,
                    (&mut recorded_faces, &mut recorded_points),
                    (&mut vertex_ids, &mut edge_ids),
                    (&mut consumed, &mut added_curves),
                    &mut radial,
                    &mut vertex_gaps,
                );
                (face_pcurve_outside, face_pcurve_unchecked) = support_before;
                face_partial = true;
                if outer_lost {
                    face_valid = false;
                    break;
                }
            }
            if !face_valid || kept_loops.is_empty() {
                face.undo(
                    &mut candidate,
                    (&mut recorded_faces, &mut recorded_points),
                    (&mut vertex_ids, &mut edge_ids),
                    (&mut consumed, &mut added_curves),
                    &mut radial,
                    &mut vertex_gaps,
                );
                shell_incomplete = true;
                continue;
            }
            shell_incomplete |= face_partial;
            if let Some(kind) = face_pcurve_outside {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::BoundaryPcurveOutsideSupportDomain,
                    format_args!(
                        "{kind} parameter curve on face D{face_sequence} \
                         leaves the support surface parameter domain"
                    ),
                );
            }
            if let Some(kind) = face_pcurve_unchecked {
                super::push_retained_geometry_loss(
                    &mut losses,
                    entry,
                    format_args!(
                        "checking a {kind} parameter curve on face D{face_sequence} against \
                         the support parameter bounds exceeds MAX_BEZIER_BLENDS"
                    ),
                );
            }
            let mut loop_ids = kept_loops.into_iter().map(loop_id_for);
            let face_loops = match &face_definition.loops {
                FaceLoopPointers::OuterFirst { .. } => {
                    let outer = loop_ids.next();
                    let inner = loop_ids.collect();
                    match outer {
                        Some(outer) if !face_partial => {
                            cadmpeg_ir::topology::FaceLoops::classified(outer, inner)
                        }
                        outer => {
                            cadmpeg_ir::topology::FaceLoops::PartialClassified { outer, inner }
                        }
                    }
                }
                FaceLoopPointers::Unclassified { .. } if face_partial => {
                    cadmpeg_ir::topology::FaceLoops::PartialUnspecified {
                        loops: loop_ids.collect(),
                    }
                }
                FaceLoopPointers::Unclassified { .. } => {
                    cadmpeg_ir::topology::FaceLoops::unspecified(loop_ids.collect())
                }
            };

            shell_faces_kept = shell_faces_kept
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("IGES shell face count overflows"))?;
            ctx.charge_entities(1, "iges_geometry_brep")?;
            candidate.geometry_mut().faces.push(Face::new(
                face_id.clone(),
                shell_id.clone(),
                surface_id,
                face_sense,
                face_loops,
            ));
            consumed.insert(face_sequence);
        }
        if shell_faces_kept == 0 {
            valid = false;
            break;
        }
        body_incomplete |= shell_incomplete;

        ctx.charge_entities(1, "iges_geometry_brep")?;
        candidate
            .geometry_mut()
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        region_shells.push(shell_id);
        consumed.insert(shell_sequence);
    }
    if valid && !vertex_gaps.keep_edge_ends_apart() {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("edge curve endpoints disagree with the vertex-list points"),
        );
        valid = false;
    }
    let edge_list_sequences: Vec<u32> = edge_ids.keys().map(|key| key.0).collect();
    let vertex_list_sequences: Vec<u32> = vertex_ids.keys().map(|key| key.0).collect();
    if !valid {
        super::give_up_needing(
            &mut losses,
            entry,
            Some(projected),
            needs,
            Cause::Undecoded,
            super::geometry_note(
                entry,
                format_args!("shell topology references missing geometry"),
            ),
        );
        return Ok(StagedBrepBody {
            entry,
            losses,
            recorded_body,
            recorded_faces,
            recorded_points,
            consumed,
            edge_list_sequences,
            vertex_list_sequences,
            read_curves,
            added_curves,
            candidate: None,
        });
    }
    if definition.closed && !body_incomplete && closed_shell_radial_is_inconsistent(&radial) {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("closed shell does not use every edge exactly twice with opposite senses"),
        );
        return Ok(StagedBrepBody {
            entry,
            losses,
            recorded_body,
            recorded_faces,
            recorded_points,
            consumed,
            edge_list_sequences,
            vertex_list_sequences,
            read_curves,
            added_curves,
            candidate: None,
        });
    }
    if definition.closed && !body_incomplete {
        for (opposed, agreeing) in face_senses::settle(&mut candidate, shared, ctx)? {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::FaceSenseAssumed,
                format_args!(
                    "IGES entity type {} form {}: {opposed} face uses of a closed shell state a \
                     sense opposite the winding of their loops about the support normal, and \
                     {agreeing} state the sense of their loops; the loops use each edge once in \
                     each direction, so those {opposed} faces take the sense of their loops",
                    entry.entity_type, entry.form,
                ),
            );
        }
    }
    radial_rings::link(&mut candidate.geometry_mut().coedges);
    for shell in assumed_loop_shells {
        super::push_attributed_loss(
            &mut losses,
            entry,
            IgesLossCode::LoopOrientationAssumed,
            format_args!(
                "IGES entity type {} form {}: the loops of shell D{shell} use each edge once in \
                 each direction only when they run about the normals of its face uses, and are \
                 read so",
                entry.entity_type, entry.form,
            ),
        );
    }
    if vertex_gaps.count() > 0 {
        let gaps = vertex_ids
            .iter()
            .filter_map(|(key, id)| Some((id, PositiveLength::new(vertex_gaps.gap(*key)?)?)))
            .collect::<BTreeMap<_, _>>();
        for vertex in &mut candidate.geometry_mut().vertices {
            vertex.tolerance = gaps.get(&vertex.id).copied();
        }
        super::push_attributed_loss(
            &mut losses,
            entry,
            IgesLossCode::EdgeVertexDisagrees,
            format_args!(
                "IGES entity type {} form {}: {} vertices lie up to {:e} millimetres from the \
                 ends of their edge curves; each keeps its stated edges and takes that distance \
                 as its tolerance",
                entry.entity_type,
                entry.form,
                vertex_gaps.count(),
                vertex_gaps.widest(),
            ),
        );
    }

    ctx.charge_entities(1, "iges_geometry_brep")?;
    candidate.geometry_mut().regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        region_shells,
    ));

    let body_kind = if body_incomplete {
        super::push_retained_geometry_loss(
            &mut losses,
            entry,
            format_args!("shell topology retained readable faces after skipping damaged faces"),
        );
        BodyKind::Sheet
    } else {
        definition.kind
    };
    ctx.charge_entities(1, "iges_geometry_brep")?;
    candidate.geometry_mut().bodies.push(Body {
        transform: definition.transform,
        ..Body::new(body_id, body_kind)
    });
    candidate.model_mut().finalize();
    Ok(StagedBrepBody {
        entry,
        losses,
        recorded_body,
        recorded_faces,
        recorded_points,
        consumed,
        edge_list_sequences,
        vertex_list_sequences,
        read_curves,
        added_curves,
        candidate: Some(candidate),
    })
}

fn commit_staged_brep_body(
    staged: StagedBrepBody<'_>,
    commit_session: &mut CommitSession<'_, &mut CadIr>,
    sequences: &mut super::geometry::SourceSequences,
    losses: &mut Vec<LossNote>,
    decoded: &mut BTreeSet<u32>,
) -> Result<(), CodecError> {
    losses.extend(staged.losses);
    let (body_id, body_seq, body_stem) = staged.recorded_body;
    sequences.record_body(&body_id, body_seq, &body_stem);
    for (face_id, face_seq) in staged.recorded_faces {
        sequences.record_face(&face_id, face_seq);
    }
    for (point_id, point_stem) in staged.recorded_points {
        sequences.record_point(&point_id, &point_stem);
    }
    let Some(candidate) = staged.candidate else {
        return Ok(());
    };
    if commit_session.commit_model(candidate)?.is_err() {
        super::push_geometry_loss(
            losses,
            staged.entry,
            Cause::Undecoded,
            format_args!("shell candidate failed neutral validation"),
        );
        return Ok(());
    }
    decoded.insert(staged.entry.sequence);
    for sequence in staged
        .consumed
        .into_iter()
        .chain(staged.edge_list_sequences)
        .chain(staged.vertex_list_sequences)
    {
        decoded.insert(sequence);
    }
    Ok(())
}

pub(super) fn project(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
    supports: &mut BTreeMap<u32, BTreeSet<u32>>,
) -> Result<ProjectionOutcome, CodecError> {
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let factor = global.length_factor_mm();
    let tolerance = global.minimum_resolution_mm();
    let mut vertex_lists = BTreeMap::<u32, Vec<Point3>>::new();
    let mut edge_lists = BTreeMap::<u32, Vec<EdgeDefinition>>::new();
    let mut loops = BTreeMap::<u32, Vec<LoopUse>>::new();
    let mut faces = BTreeMap::<u32, FaceDefinition>::new();

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 502 && entry.form == 1)
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("vertex lists cannot carry a transformation"),
            );
            continue;
        }
        let Some(count) = record.count(1).filter(|count| *count > 0) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("vertex-list count is not positive"),
            );
            continue;
        };
        let mut points = Vec::new();
        for index in 0..count {
            let Some(start) = index
                .checked_mul(3)
                .and_then(|offset| 2_usize.checked_add(offset))
            else {
                points.clear();
                break;
            };
            let values = [
                record.number(start),
                start.checked_add(1).and_then(|at| record.number(at)),
                start.checked_add(2).and_then(|at| record.number(at)),
            ];
            let [Some(x), Some(y), Some(z)] = values else {
                points.clear();
                break;
            };
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                points.clear();
                break;
            }
            let point = Point3::new(x * factor, y * factor, z * factor);
            if !point.is_finite() {
                points.clear();
                break;
            }
            points.push(point);
        }
        if points.len() != count {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("vertex-list coordinates are truncated or non-finite"),
            );
            continue;
        }
        vertex_lists.insert(entry.sequence, points);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 504 && entry.form == 1)
    {
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("edge lists cannot carry a transformation"),
            );
            continue;
        }
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(count) = record.count(1).filter(|count| *count > 0) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("edge-list count is not positive"),
            );
            continue;
        };
        let mut edges = Vec::new();
        let mut needs = None;
        for item in 0..count {
            let Some(start) = item
                .checked_mul(5)
                .and_then(|offset| 2_usize.checked_add(offset))
            else {
                edges.clear();
                break;
            };
            let Some(edge) = pointer(record, start)
                .zip(start.checked_add(1).and_then(|at| pointer(record, at)))
                .zip(start.checked_add(2).and_then(|at| list_index(record, at)))
                .zip(start.checked_add(3).and_then(|at| pointer(record, at)))
                .zip(start.checked_add(4).and_then(|at| list_index(record, at)))
                .map(
                    |((((curve, start_list), start_index), end_list), end_index)| EdgeDefinition {
                        curve,
                        start_list,
                        start_index,
                        end_list,
                        end_index,
                    },
                )
            else {
                edges.clear();
                break;
            };
            for list in [edge.start_list, edge.end_list] {
                if vertex_lists.contains_key(&list) {
                    supports.entry(list).or_default().insert(entry.sequence);
                }
            }
            if vertex_lists
                .get(&edge.start_list)
                .is_none_or(|list| edge.start_index >= list.len())
                || vertex_lists
                    .get(&edge.end_list)
                    .is_none_or(|list| edge.end_index >= list.len())
            {
                needs = [edge.start_list, edge.end_list]
                    .into_iter()
                    .find(|list| !vertex_lists.contains_key(list));
                edges.clear();
                break;
            }
            edges.push(edge);
        }
        if edges.len() != count {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                needs,
                Cause::Unreadable,
                format_args!("edge-list tuple is invalid or names a missing vertex"),
            );
            continue;
        }
        edge_lists.insert(entry.sequence, edges);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 508 && entry.form == 1)
    {
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("loops cannot carry a transformation"),
            );
            continue;
        }
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(count) = record
            .count(CurveUses::LOOP.count)
            .filter(|count| *count > 0)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("loop edge-use count is not positive"),
            );
            continue;
        };
        let mut index = CurveUses::LOOP.first();
        let mut uses = Vec::new();
        let mut needs = None;
        for _ in 0..count {
            let Some(use_type) = record.integer(index) else {
                uses.clear();
                break;
            };
            let Some(list) = index.checked_add(1).and_then(|at| pointer(record, at)) else {
                uses.clear();
                break;
            };
            if (use_type == 0 && edge_lists.contains_key(&list))
                || (use_type == 1 && vertex_lists.contains_key(&list))
            {
                supports.entry(list).or_default().insert(entry.sequence);
            }
            let Some(item_index) = index.checked_add(2).and_then(|at| list_index(record, at))
            else {
                uses.clear();
                break;
            };
            let Some(pcurve_count) = CurveUses::LOOP
                .pcurve_count(index)
                .and_then(|at| record.count(at))
            else {
                uses.clear();
                break;
            };
            let mut pcurves = Vec::new();
            for pcurve_index in 0..pcurve_count {
                let Some(at) = CurveUses::LOOP.pcurve(index, pcurve_index) else {
                    pcurves.clear();
                    break;
                };
                let isoparametric = match at.checked_sub(1).and_then(|pos| record.integer(pos)) {
                    Some(1) => true,
                    Some(0) => false,
                    _ => {
                        pcurves.clear();
                        break;
                    }
                };
                let Some(sequence) = pointer(record, at) else {
                    pcurves.clear();
                    break;
                };
                if entries.get(sequence).is_none_or(|target| {
                    target.status.use_flag(global.global_table()) != Some(UseFlag::Parametric)
                }) {
                    if entries.contains_key(sequence) {
                        super::push_attributed_loss(
                            &mut losses,
                            entry,
                            IgesLossCode::DirectoryMetadataNoncanonical,
                            format_args!(
                                "IGES Type 508 loop D{} parameter curve D{sequence} declares \
                                 non-parametric Entity Use Flag; retained",
                                entry.sequence,
                            ),
                        );
                    } else {
                        needs = Some(sequence);
                        pcurves.clear();
                        break;
                    }
                }
                pcurves.push((isoparametric, sequence));
            }
            if pcurves.len() != pcurve_count {
                uses.clear();
                break;
            }
            let use_ = match use_type {
                0 => {
                    let sense = match index.checked_add(3).and_then(|at| record.integer(at)) {
                        Some(1) => Sense::Forward,
                        Some(0) => Sense::Reversed,
                        _ => {
                            uses.clear();
                            break;
                        }
                    };
                    if edge_lists
                        .get(&list)
                        .is_none_or(|items| item_index >= items.len())
                    {
                        if !edge_lists.contains_key(&list) {
                            needs = Some(list);
                        }
                        uses.clear();
                        break;
                    }
                    LoopUse::Edge {
                        edge_list: list,
                        edge_index: item_index,
                        sense,
                        pcurves,
                    }
                }
                1 => {
                    if vertex_lists
                        .get(&list)
                        .is_none_or(|items| item_index >= items.len())
                    {
                        if !vertex_lists.contains_key(&list) {
                            needs = Some(list);
                        }
                        uses.clear();
                        break;
                    }
                    LoopUse::Vertex {
                        vertex_list: list,
                        vertex_index: item_index,
                        pcurves,
                    }
                }
                _ => {
                    uses.clear();
                    break;
                }
            };
            uses.push(use_);
            let Some(next) = CurveUses::LOOP.next(index, pcurve_count) else {
                break;
            };
            index = next;
        }
        if uses.len() != count {
            match needs {
                Some(sequence) => super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    Some(sequence),
                    Cause::Unreadable,
                    format_args!(
                        "loop edge use names D{sequence}, which the projection does not hold"
                    ),
                ),
                None => super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("loop edge-use tuple is invalid"),
                ),
            }
            continue;
        }
        loops.insert(entry.sequence, uses);
    }

    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 510 && entry.form == 1)
    {
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("faces cannot carry a transformation"),
            );
            continue;
        }
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(surface) = pointer(record, 1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("face surface pointer is invalid"),
            );
            continue;
        };
        let Some(count) = record.count(2).filter(|count| *count > 0) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("face loop count is not positive"),
            );
            continue;
        };
        let has_outer_loop = match record.integer(3) {
            Some(1) => true,
            Some(0) => false,
            _ => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("face outer-loop flag is not logical"),
                );
                continue;
            }
        };
        let Some(first) = pointer(record, 4) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("face loop pointer is invalid"),
            );
            continue;
        };
        let mut pointers = vec![Some(first)];
        pointers.extend((1..count).map(|index| {
            4_usize
                .checked_add(index)
                .and_then(|at| pointer(record, at))
        }));
        if pointers.contains(&None) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("face loop pointer is invalid"),
            );
        }
        for sequence in pointers.iter().flatten() {
            if loops.contains_key(sequence) {
                supports
                    .entry(*sequence)
                    .or_default()
                    .insert(entry.sequence);
            }
        }
        if let Some(missing) =
            (pointers.iter().flatten()).find(|sequence| !loops.contains_key(sequence))
        {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                Some(*missing),
                Cause::Unreadable,
                format_args!("face loop is missing"),
            );
        }
        let mut read = (pointers.iter().flatten().copied())
            .filter(|sequence| loops.contains_key(sequence))
            .collect::<Vec<_>>();
        let partial = read.len() < pointers.len();
        // A face without its outer loop has no boundary to keep.
        if read.is_empty() || (has_outer_loop && read[0] != first) {
            continue;
        }
        let first = read.remove(0);
        let face_loops = if has_outer_loop {
            FaceLoopPointers::OuterFirst {
                outer: first,
                inner: read,
            }
        } else {
            FaceLoopPointers::Unclassified { first, rest: read }
        };
        faces.insert(
            entry.sequence,
            FaceDefinition {
                partial,
                surface,
                loops: face_loops,
            },
        );
    }

    let mut shell_definitions = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 514 && matches!(entry.form, 1 | 2))
    {
        if entry.transform != 0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("shells cannot carry a transformation"),
            );
            continue;
        }
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(count) = record.count(1).filter(|count| *count > 0) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("shell face count is not positive"),
            );
            continue;
        };
        let mut face_uses = Vec::new();
        let mut needs = None;
        for index in 0..count {
            let Some(face) = index
                .checked_mul(2)
                .and_then(|offset| 2_usize.checked_add(offset))
                .and_then(|at| pointer(record, at))
            else {
                face_uses.clear();
                break;
            };
            let sense = match index
                .checked_mul(2)
                .and_then(|offset| 3_usize.checked_add(offset))
                .and_then(|at| record.integer(at))
            {
                Some(1) => Sense::Forward,
                Some(0) => Sense::Reversed,
                _ => {
                    face_uses.clear();
                    break;
                }
            };
            if !faces.contains_key(&face) {
                needs = Some(face);
                face_uses.clear();
                break;
            }
            supports.entry(face).or_default().insert(entry.sequence);
            face_uses.push((face, sense));
        }
        if face_uses.len() != count {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                needs,
                Cause::Unreadable,
                format_args!("shell face-use tuple is invalid"),
            );
            continue;
        }
        shell_definitions.insert(
            entry.sequence,
            ShellDefinition {
                form: entry.form,
                faces: face_uses,
            },
        );
    }

    let mut body_definitions = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 514 && entry.form == 2)
    {
        if shell_definitions.contains_key(&entry.sequence) {
            let shells = vec![(entry.sequence, Sense::Forward)];

            body_definitions.push(BodyDefinition {
                entry,
                kind: BodyKind::Sheet,
                shells,
                closed: false,
                transform: None,
            });
        }
    }
    let mut referenced_closed_shells = BTreeSet::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 186 && entry.form == 0)
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some(outer) = pointer(record, 1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("solid outer-shell pointer is invalid"),
            );
            continue;
        };
        let outer_sense = match record.integer(2) {
            Some(1) => Sense::Forward,
            Some(0) => Sense::Reversed,
            _ => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("solid outer-shell orientation is not logical"),
                );
                continue;
            }
        };
        let Some(void_count) = record.count(3) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("solid void-shell count is invalid"),
            );
            continue;
        };
        let mut shell_uses = vec![(outer, outer_sense)];
        let mut valid = true;
        for index in 0..void_count {
            let Some(shell) = index
                .checked_mul(2)
                .and_then(|offset| 4_usize.checked_add(offset))
                .and_then(|at| pointer(record, at))
            else {
                valid = false;
                break;
            };
            let sense = match index
                .checked_mul(2)
                .and_then(|offset| 5_usize.checked_add(offset))
                .and_then(|at| record.integer(at))
            {
                Some(1) => Sense::Forward,
                Some(0) => Sense::Reversed,
                _ => {
                    valid = false;
                    break;
                }
            };
            shell_uses.push((shell, sense));
        }
        if !valid
            || shell_uses.iter().any(|(sequence, _)| {
                shell_definitions
                    .get(sequence)
                    .is_none_or(|shell| shell.form != 1)
            })
        {
            let needs = valid
                .then(|| {
                    shell_uses
                        .iter()
                        .find(|(sequence, _)| !shell_definitions.contains_key(sequence))
                        .map(|(sequence, _)| *sequence)
                })
                .flatten();
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                needs,
                Cause::Undecoded,
                format_args!("solid shell-use tuple is invalid or not closed"),
            );
            continue;
        }
        for (sequence, _) in &shell_uses {
            referenced_closed_shells.insert(*sequence);
        }
        let Some(transform) =
            super::require_geometry_transform(entry, &entries, &records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let transform = (entry.transform != 0).then_some(transform);

        body_definitions.push(BodyDefinition {
            entry,
            kind: BodyKind::Solid,
            shells: shell_uses,
            closed: true,
            transform,
        });
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 514 && entry.form == 1)
    {
        if shell_definitions.contains_key(&entry.sequence)
            && !referenced_closed_shells.contains(&entry.sequence)
        {
            let shells = vec![(entry.sequence, Sense::Forward)];

            body_definitions.push(BodyDefinition {
                entry,
                kind: BodyKind::Sheet,
                shells,
                closed: true,
                transform: None,
            });
        }
    }

    let mut surface_positions = BTreeMap::<String, usize>::new();
    let mut curve_positions = BTreeMap::<String, usize>::new();
    if !body_definitions.is_empty() {
        for (position, surface) in ir.geometry.surfaces.iter().enumerate() {
            if !surface_positions.contains_key(surface.id.as_str()) {
                let key = format!("{}", surface.id);
                surface_positions.insert(key, position);
            }
        }
        for (position, curve) in ir.geometry.curves.iter().enumerate() {
            if !curve_positions.contains_key(curve.id.as_str()) {
                let key = format!("{}", curve.id);
                curve_positions.insert(key, position);
            }
        }
    }

    let schedule = cadmpeg_core::parallelism::Schedule::default();
    let mut pre_staged = Vec::new();
    let mut committed_bodies = 0_usize;
    let mut single_body_precomputed: Option<PrecomputedPcurves> = None;
    let body_face_count = |definition: &BodyDefinition<'_>| -> usize {
        definition
            .shells
            .iter()
            .filter_map(|(sequence, _)| shell_definitions.get(sequence))
            .map(|shell| shell.faces.len())
            .sum()
    };
    if body_definitions.len() == 1
        && body_face_count(&body_definitions[0]) >= 64
        && !schedule.runs_serially()
    {
        let definition = &body_definitions[0];
        let shared = BrepSharedContext {
            ir,
            surface_positions: &surface_positions,
            curve_positions: &curve_positions,
            shell_definitions: &shell_definitions,
            faces: &faces,
            loops: &loops,
            vertex_lists: &vertex_lists,
            edge_lists: &edge_lists,
            entries: &entries,
            records: &records,
            precision: global.real_precision(),
            factor,
            tolerance,
            _marker: std::marker::PhantomData,
        };
        let mut seen_keys = BTreeSet::<(u32, u32)>::new();
        let mut face_pcurve_jobs: Vec<(u32, u32)> = Vec::new();
        for &(shell_sequence, _) in &definition.shells {
            let Some(shell_def) = shell_definitions.get(&shell_sequence) else {
                continue;
            };
            for &(face_sequence, _) in &shell_def.faces {
                let face_def = &faces[&face_sequence];
                for loop_sequence in face_def.loops.iter() {
                    for use_ in &loops[&loop_sequence] {
                        let pcurves = match use_ {
                            LoopUse::Edge { pcurves, .. } | LoopUse::Vertex { pcurves, .. } => {
                                pcurves
                            }
                        };
                        for &(_, pc_seq) in pcurves {
                            let key = (pc_seq, face_def.surface);
                            if seen_keys.insert(key) {
                                face_pcurve_jobs.push(key);
                            }
                        }
                    }
                }
            }
        }
        if !face_pcurve_jobs.is_empty() {
            let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
            let composite_index = CompositeIndex::from_ir(ir);
            let computed =
                ctx.try_map_chunks(&face_pcurve_jobs, 32, |fork_ctx, &(pc_seq, surface_seq)| {
                    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(surface_seq));
                    let Some(support_geometry) = surface_positions
                        .get(surface_id.as_str())
                        .and_then(|position| ir.geometry.surfaces.get(*position))
                        .map(|surface| &surface.geometry)
                    else {
                        return Ok::<_, CodecError>(None);
                    };
                    let support = SurfaceSupport {
                        sequence: surface_seq,
                        id: &surface_id,
                        geometry: support_geometry,
                        factor,
                    };
                    match resolve_pcurve(
                        &model_index,
                        pc_seq,
                        &support,
                        &shared,
                        fork_ctx,
                        Some(&composite_index),
                    ) {
                        Ok(resolved) => Ok(Some(((pc_seq, surface_seq), resolved))),
                        Err(error) => {
                            error.non_resource()?;
                            Ok(None)
                        }
                    }
                })?;
            let mut map = PrecomputedPcurves::with_capacity(face_pcurve_jobs.len());
            for (key, value) in computed.flatten() {
                map.insert(key, value);
            }
            single_body_precomputed = Some(map);
        }
    } else if body_definitions.len() >= 2 && !schedule.runs_serially() {
        let base_edges_by_curve = EdgesByCurve::from_edges(&ir.geometry.edges);
        let pcurve_cache = std::sync::OnceLock::new();
        let shared = BrepSharedContext {
            ir,
            surface_positions: &surface_positions,
            curve_positions: &curve_positions,
            shell_definitions: &shell_definitions,
            faces: &faces,
            loops: &loops,
            vertex_lists: &vertex_lists,
            edge_lists: &edge_lists,
            entries: &entries,
            records: &records,
            precision: global.real_precision(),
            factor,
            tolerance,
            _marker: std::marker::PhantomData,
        };
        let mut order: Vec<usize> = (0..body_definitions.len()).collect();
        order.sort_by(|&left, &right| {
            body_face_count(&body_definitions[right])
                .cmp(&body_face_count(&body_definitions[left]))
                .then_with(|| left.cmp(&right))
        });
        let forks = ctx.fork_each(schedule.workers, &order, |fork_ctx, &orig_idx| {
            let definition = &body_definitions[orig_idx];
            let mut edges_lookup = BrepEdgesLookup::ReadOnly(&base_edges_by_curve);
            let mut pcurve_lookup = BrepPcurveLookup::Shared {
                source: ir,
                cache: &pcurve_cache,
            };
            Some((
                orig_idx,
                stage_brep_body(
                    definition,
                    &shared,
                    &mut edges_lookup,
                    &mut pcurve_lookup,
                    fork_ctx,
                ),
            ))
        });
        let mut ordered_forks: Vec<Option<_>> = (0..body_definitions.len()).map(|_| None).collect();
        for forked in forks {
            let orig_idx = forked.value.0;
            ordered_forks[orig_idx] = Some(forked);
        }
        let mut potential_edge_curves = BTreeSet::<String>::new();
        for slot in ordered_forks {
            let Some(forked) = slot else {
                break;
            };
            let Ok(ref staged) = forked.value.1 else {
                break;
            };
            if !staged.read_curves.is_disjoint(&potential_edge_curves) || !ctx.commit_fork(&forked)
            {
                break;
            }
            if let Ok(staged) = forked.value.1 {
                if staged.candidate.is_some() {
                    potential_edge_curves.extend(staged.added_curves.iter().cloned());
                }
                pre_staged.push(staged);
                committed_bodies = committed_bodies
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("IGES committed body count overflows"))?;
            }
        }
    }

    let mut edges_by_curve = EdgesByCurve::default();
    let mut commit_session = CommitSession::new(ir, ctx, None)?;
    for staged in pre_staged {
        commit_staged_brep_body(
            staged,
            &mut commit_session,
            sequences,
            &mut losses,
            &mut decoded,
        )?;
    }
    for definition in &body_definitions[committed_bodies..] {
        let ir = commit_session.document();
        let mut pcurve_indexes = BodyPcurveIndexes {
            model: None,
            composite: None,
        };
        let shared = BrepSharedContext {
            ir,
            surface_positions: &surface_positions,
            curve_positions: &curve_positions,
            shell_definitions: &shell_definitions,
            faces: &faces,
            loops: &loops,
            vertex_lists: &vertex_lists,
            edge_lists: &edge_lists,
            entries: &entries,
            records: &records,
            precision: global.real_precision(),
            factor,
            tolerance,
            _marker: std::marker::PhantomData,
        };
        let mut edges_lookup = BrepEdgesLookup::Owned(&mut edges_by_curve);
        let mut pcurve_lookup = BrepPcurveLookup::Owned(&mut pcurve_indexes);
        let staged = stage_brep_body_with_precomputed(
            definition,
            &shared,
            &mut edges_lookup,
            &mut pcurve_lookup,
            single_body_precomputed.as_ref(),
            ctx,
        )?;
        drop(pcurve_indexes);
        commit_staged_brep_body(
            staged,
            &mut commit_session,
            sequences,
            &mut losses,
            &mut decoded,
        )?;
    }

    Ok(ProjectionOutcome { decoded, losses })
}

#[cfg(test)]
mod tests;
