// SPDX-License-Identifier: Apache-2.0
//! Historical topology rows, shell ranks, and body design links.

use super::body_closures::stable_ref;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalRow, AsmHistoricalTopology, PrimaryKey, SharedVec,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Point3;
use std::collections::{BTreeMap, HashMap};

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

/// Smallest radial slope of a cone row, and the largest departure of its
/// cross-section ratio from one.
const EPS_CONE_SLOPE: f64 = 1.0e-9;

/// The first row rank and the occupied keys in a block of 64 consecutive slots.
struct RankBlock {
    first: usize,
    keys: u64,
}

/// Zero-copy view over either a contiguous slice or a block-chunked [`SharedVec`].
pub(super) enum RowSource<'a, T> {
    Flat(&'a [T]),
    Paged(&'a SharedVec<T>),
    /// Flattened reference view over a multi-page [`SharedVec`] for O(1) indexed
    /// reads without `prefix.partition_point` overhead.
    Refs(Vec<&'a T>),
}

impl<'a, T> From<&'a [T]> for RowSource<'a, T> {
    #[inline]
    fn from(rows: &'a [T]) -> Self {
        Self::Flat(rows)
    }
}

impl<'a, T> From<&'a Vec<T>> for RowSource<'a, T> {
    #[inline]
    fn from(rows: &'a Vec<T>) -> Self {
        Self::Flat(rows.as_slice())
    }
}

impl<'a, T> From<&'a SharedVec<T>> for RowSource<'a, T> {
    #[inline]
    fn from(rows: &'a SharedVec<T>) -> Self {
        let pages = rows.pages();
        if pages.is_empty() {
            Self::Flat(&[])
        } else if pages.len() == 1 {
            Self::Flat(pages[0].as_slice())
        } else {
            Self::Paged(rows)
        }
    }
}

impl<'a, T> RowSource<'a, T> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Flat(rows) => rows.len(),
            Self::Paged(rows) => rows.len(),
            Self::Refs(refs) => refs.len(),
        }
    }

    #[inline]
    fn get(&self, index: usize) -> &'a T {
        match self {
            Self::Flat(rows) => &rows[index],
            Self::Paged(rows) => &rows[index],
            Self::Refs(refs) => refs[index],
        }
    }

    #[inline]
    fn materialize_refs(&mut self) {
        if let Self::Paged(rows) = self {
            let mut refs = Vec::new();
            drop(refs.try_reserve(rows.len()));
            for page in rows.pages() {
                refs.extend(page.iter());
            }
            *self = Self::Refs(refs);
        }
    }

    #[inline]
    fn is_sorted_by_key<K: Ord>(&self, f: impl FnMut(&T) -> K) -> bool {
        match self {
            Self::Flat(rows) => rows.is_sorted_by_key(f),
            Self::Paged(rows) => rows.is_sorted_by_key(f),
            Self::Refs(refs) => refs.iter().copied().is_sorted_by_key(f),
        }
    }

    #[inline]
    fn partition_point(&self, mut pred: impl FnMut(&T) -> bool) -> usize {
        match self {
            Self::Flat(rows) => rows.partition_point(pred),
            Self::Paged(rows) => rows.partition_point(pred),
            Self::Refs(refs) => refs.partition_point(|row| pred(row)),
        }
    }

    #[inline]
    fn iter(&self) -> RowSourceIter<'a, '_, T> {
        match self {
            Self::Flat(rows) => RowSourceIter::Flat(rows.iter()),
            Self::Paged(rows) => RowSourceIter::Paged(rows.iter()),
            Self::Refs(refs) => RowSourceIter::Refs(refs.iter()),
        }
    }
}

enum RowSourceIter<'a, 'r, T> {
    Flat(std::slice::Iter<'a, T>),
    Paged(crate::history_records::SharedVecIter<'a, T>),
    Refs(std::slice::Iter<'r, &'a T>),
}

impl<'a, T> Iterator for RowSourceIter<'a, '_, T> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Flat(iter) => iter.next(),
            Self::Paged(iter) => iter.next(),
            Self::Refs(iter) => iter.next().copied(),
        }
    }
}

/// Among rows that share a key the last one wins.
pub(super) struct KeyedRows<'a, T> {
    rows: RowSource<'a, T>,
    /// Row positions in key order, when the rows are not already in key order.
    order: Option<Vec<usize>>,
    blocks: Vec<RankBlock>,
}

impl<'a, T: AsmHistoricalRow> KeyedRows<'a, T> {
    pub(super) fn new(rows: impl Into<RowSource<'a, T>>) -> Self {
        let mut rows = rows.into();
        let order = (!rows.is_sorted_by_key(T::key)).then(|| {
            let mut order = (0..rows.len()).collect::<Vec<_>>();
            order.sort_by_key(|&row| rows.get(row).key());
            order
        });
        rows.materialize_refs();
        Self {
            rows,
            order,
            blocks: Vec::new(),
        }
    }

    /// Build `KeyedRows` using the cached `PrimaryKey` sorted flag when backed
    /// by a [`SharedVec`].
    pub(super) fn new_primary(rows: &'a SharedVec<T>) -> Self
    where
        T: PrimaryKey,
    {
        let sorted = rows.is_sorted_by_primary_key();
        let mut source: RowSource<'a, T> = rows.into();
        source.materialize_refs();
        let order = (!sorted).then(|| {
            let mut order = (0..source.len()).collect::<Vec<_>>();
            order.sort_by_key(|&row| source.get(row).key());
            order
        });
        Self {
            rows: source,
            order,
            blocks: Vec::new(),
        }
    }

    /// Index sorted unique-key families with 64-slot bitmaps (`<= 2` blocks
    /// per row), falling back to O(log N) binary search over direct refs.
    pub(super) fn indexed(rows: impl Into<RowSource<'a, T>>) -> Self {
        let mut keyed = Self::new(rows);
        Self::populate_blocks(&mut keyed);
        keyed
    }

    /// Like [`Self::indexed`], but reuses the cached `PrimaryKey` sorted flag.
    pub(super) fn indexed_primary(rows: &'a SharedVec<T>) -> Self
    where
        T: PrimaryKey,
    {
        let mut keyed = Self::new_primary(rows);
        Self::populate_blocks(&mut keyed);
        keyed
    }

    fn populate_blocks(keyed: &mut Self) {
        if keyed.rows.len() < 64 || keyed.order.is_some() {
            return;
        }
        let first = keyed.rows.get(0).key();
        let last = keyed.rows.get(keyed.rows.len() - 1).key();
        let span = last.abs_diff(first);
        let dense_count = usize::try_from(span / 64 + 1)
            .ok()
            .filter(|&count| count <= keyed.rows.len() * 2);
        let Some(count) = dense_count else {
            return;
        };
        let mut blocks = Vec::new();
        drop(blocks.try_reserve(count));
        for (rank, row) in keyed.rows.iter().enumerate() {
            let offset = row.key().abs_diff(first);
            let Ok(index) = usize::try_from(offset / 64) else {
                return;
            };
            while blocks.len() <= index {
                blocks.push(RankBlock {
                    first: rank,
                    keys: 0,
                });
            }
            let bit = 1_u64 << (offset % 64);
            if blocks[index].keys & bit != 0 {
                return;
            }
            blocks[index].keys |= bit;
        }
        keyed.blocks = blocks;
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    /// The row at `rank` in key order.
    #[inline]
    pub(super) fn at(&self, rank: usize) -> &'a T {
        self.rows
            .get(self.order.as_ref().map_or(rank, |order| order[rank]))
    }

    /// The key-order rank of the row with `key`; distinct keys have distinct
    /// ranks below `len`.
    #[inline]
    pub(super) fn rank(&self, key: i64) -> Option<usize> {
        if !self.blocks.is_empty() {
            let first = self.rows.get(0).key();
            if key < first {
                return None;
            }
            let offset = key.abs_diff(first);
            let block = self.blocks.get(usize::try_from(offset / 64).ok()?)?;
            let bit = 1_u64 << (offset % 64);
            if block.keys & bit == 0 {
                return None;
            }
            let preceding = (block.keys & (bit - 1)).count_ones();
            return Some(block.first + usize::try_from(preceding).ok()?);
        }
        let after = match &self.order {
            Some(order) => order.partition_point(|&row| self.rows.get(row).key() <= key),
            None => self.rows.partition_point(|row| row.key() <= key),
        };
        let rank = after.checked_sub(1)?;
        (self.at(rank).key() == key).then_some(rank)
    }

    /// Reuse a related family's rank only when it selects the last matching row.
    #[inline]
    pub(super) fn get_at_rank(&self, key: i64, rank: usize) -> Option<&'a T> {
        if rank < self.len() {
            let row = self.at(rank);
            if row.key() == key && (rank + 1 == self.len() || self.at(rank + 1).key() != key) {
                return Some(row);
            }
        }
        self.get(key)
    }

    pub(super) fn get(&self, key: i64) -> Option<&'a T> {
        self.rank(key).map(|rank| self.at(rank))
    }

    /// The row with `key`, where only one row has it.
    pub(super) fn sole(&self, key: i64) -> Option<&'a T> {
        let rank = self.rank(key)?;
        let repeated = rank
            .checked_sub(1)
            .is_some_and(|before| self.at(before).key() == key);
        (!repeated).then(|| self.at(rank))
    }
}

impl<'a> KeyedRows<'a, AsmHistoricalRelation> {
    pub(super) fn members(&self, owner: i64) -> Option<&'a [i64]> {
        self.get(owner)
            .map(|relation| relation.member_refs.as_slice())
    }
}

/// The distinct row ranks one shell reaches, in first-visit order.
pub(super) struct ShellRanks {
    /// The shell visit that last reached each rank.
    pub(super) visits: Vec<usize>,
    pub(super) shell: usize,
    pub(super) ranks: Vec<usize>,
}

impl ShellRanks {
    pub(super) fn new<T: AsmHistoricalRow>(rows: &KeyedRows<'_, T>) -> Self {
        Self {
            visits: vec![0; rows.len()],
            shell: 0,
            ranks: Vec::new(),
        }
    }

    pub(super) fn start_shell(&mut self) {
        self.shell += 1;
        self.ranks.clear();
    }

    pub(super) fn visit(&mut self, rank: usize) {
        if self.visits[rank] != self.shell {
            self.visits[rank] = self.shell;
            self.ranks.push(rank);
        }
    }
}

pub(super) fn historical_topology(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    macro_rules! topology_some {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }

    fn refs<'a>(ids: impl Iterator<Item = &'a str>) -> Option<Vec<i64>> {
        ids.map(stable_ref).collect::<Option<Vec<_>>>()
    }

    fn relations<'a, M>(
        items: impl Iterator<Item = (&'a str, M)>,
    ) -> Option<Vec<AsmHistoricalRelation>>
    where
        M: Iterator<Item = &'a str>,
    {
        let mut collected = Vec::new();
        for (owner, members) in items {
            let owner_ref = stable_ref(owner)?;
            let member_refs = refs(members)?;

            collected.push(AsmHistoricalRelation {
                owner_ref,
                member_refs,
            });
        }
        Some(collected)
    }

    let mut surface_radii = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
            let radius = match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
                    cylinder_surface.radius().get()
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
                    sphere_surface.radius().get()
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                    torus_surface.minor_radius().get()
                }
                _ => return None,
            };
            Some(crate::history_records::AsmHistoricalSurfaceRadius {
                surface: stable_ref(surface.id.as_str())?,
                radius: radius.abs(),
            })
        })
        .collect::<Vec<_>>();
    let mut blend_radii = FastMap::default();
    for (owner, procedural) in &brep.procedural_surfaces {
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(
            definition_payload,
        ) = procedural.definition()
        else {
            continue;
        };
        let radius = definition_payload.radius();

        let cadmpeg_ir::geometry::blends::BlendRadiusLaw::Constant { signed_radius } = radius
        else {
            continue;
        };
        let Some(surface) = stable_ref(owner.as_str()) else {
            continue;
        };
        blend_radii.insert(surface, signed_radius.get().abs());
    }

    surface_radii.retain(|candidate| !blend_radii.contains_key(&candidate.surface));
    for (surface, radius) in blend_radii {
        surface_radii.push(crate::history_records::AsmHistoricalSurfaceRadius { surface, radius });
    }
    surface_radii.sort_by_key(|a| a.surface);
    let mut surface_cylinders = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
            else {
                return None;
            };
            let origin = cylinder_surface.origin().get();
            let axis = *cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            Some(crate::history_records::AsmHistoricalCylinder {
                surface: stable_ref(surface.id.as_str())?,
                origin,
                axis,
                radius: radius.abs(),
            })
        })
        .collect::<Vec<_>>();
    surface_cylinders.sort_by_key(|a| a.surface);
    let mut surface_planes = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = surface.geometry.solved()
            else {
                return None;
            };
            let origin = plane_surface.origin().get();
            let normal = *plane_surface.frame().axis().as_raw();
            Some(crate::history_records::AsmHistoricalPlane {
                surface: stable_ref(surface.id.as_str())?,
                origin,
                normal,
            })
        })
        .collect::<Vec<_>>();
    surface_planes.sort_by_key(|a| a.surface);
    let mut surface_cones = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) =
                &surface.geometry
            else {
                return None;
            };
            let half_angle = cone_surface.half_angle().get();
            let slope = half_angle.tan();
            if slope.abs() <= EPS_CONE_SLOPE
                || (cone_surface.ratio().get() - 1.0).abs() > EPS_CONE_SLOPE
            {
                return None;
            }
            let origin = cone_surface.origin().get();
            let axis = *cone_surface.frame().axis().as_raw();
            let reach = -cone_surface.radius().get() / slope;
            Some(crate::history_records::AsmHistoricalCone {
                surface: stable_ref(surface.id.as_str())?,
                apex: Point3::new(
                    origin.x + axis.x * reach,
                    origin.y + axis.y * reach,
                    origin.z + axis.z * reach,
                ),
                axis,
                half_angle,
            })
        })
        .collect::<Vec<_>>();
    surface_cones.sort_by_key(|a| a.surface);
    let mut surface_axes = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
            let (origin, direction) = match surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
                    let origin = cylinder_surface.origin().get();
                    let axis = *cylinder_surface.frame().axis().as_raw();
                    (origin, axis)
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
                    let origin = cone_surface.origin().get();
                    let axis = *cone_surface.frame().axis().as_raw();
                    (origin, axis)
                }
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                    let center = torus_surface.center().get();
                    let axis = *torus_surface.frame().axis().as_raw();
                    (center, axis)
                }
                _ => return None,
            };
            Some(crate::history_records::AsmHistoricalSurfaceAxis {
                surface: stable_ref(surface.id.as_str())?,
                origin,
                direction,
            })
        })
        .collect::<Vec<_>>();
    surface_axes.sort_by_key(|a| a.surface);

    let mut regions_by_body = FastMap::<&str, Vec<&str>>::default();
    for region in &brep.regions {
        regions_by_body
            .entry(region.body.as_str())
            .or_default()
            .push(region.id.as_str());
    }
    for body in &brep.bodies {
        if let Some(chain) = stable_ref(body.id.as_str())
            .and_then(|record| brep.chain_order.body_regions.get(&record))
        {
            regions_by_body.insert(
                body.id.as_str(),
                chain
                    .iter()
                    .map(cadmpeg_ir::ids::RegionId::as_str)
                    .collect(),
            );
        }
    }
    let mut faces_by_shell = FastMap::<&str, Vec<&str>>::default();
    for face in &brep.faces {
        faces_by_shell
            .entry(face.shell.as_str())
            .or_default()
            .push(face.id.as_str());
    }
    for shell in &brep.shells {
        if let Some(chain) = stable_ref(shell.id.as_str())
            .and_then(|record| brep.chain_order.shell_faces.get(&record))
        {
            faces_by_shell.insert(
                shell.id.as_str(),
                chain.iter().map(cadmpeg_ir::ids::FaceId::as_str).collect(),
            );
        }
    }
    let mut ring_neighbors = FastMap::default();
    for loop_ in &brep.loops {
        let ring = loop_.coedges();
        for (ordinal, coedge) in ring.iter().enumerate() {
            let key = (&loop_.id, coedge);

            ring_neighbors.entry(key).or_insert((
                &ring[(ordinal + 1) % ring.len()],
                &ring[(ordinal + ring.len() - 1) % ring.len()],
            ));
        }
    }

    let (face_envelopes, edge_envelopes) = super::face_envelopes::derive(brep);
    let mut topology = AsmHistoricalTopology {
        face_envelopes: face_envelopes.into(),
        edge_envelopes: edge_envelopes.into(),
        bodies: topology_some!(refs(brep.bodies.iter().map(|entity| entity.id.as_str()))).into(),
        regions: topology_some!(refs(brep.regions.iter().map(|entity| entity.id.as_str()))).into(),
        shells: topology_some!(refs(brep.shells.iter().map(|entity| entity.id.as_str()))).into(),
        faces: topology_some!(refs(brep.faces.iter().map(|entity| entity.id.as_str()))).into(),
        loops: topology_some!(refs(brep.loops.iter().map(|entity| entity.id.as_str()))).into(),
        coedges: topology_some!(refs(brep.coedges.iter().map(|entity| entity.id.as_str()))).into(),
        edges: topology_some!(refs(brep.edges.iter().map(|entity| entity.id.as_str()))).into(),
        vertices: topology_some!(refs(brep.vertices.iter().map(|entity| entity.id.as_str())))
            .into(),
        points: topology_some!(refs(brep.points.iter().map(|entity| entity.id.as_str()))).into(),
        surfaces: topology_some!(refs(brep.surfaces.iter().map(|entity| entity.id.as_str())))
            .into(),
        surface_radii: surface_radii.into(),
        surface_cylinders: surface_cylinders.into(),
        surface_planes: surface_planes.into(),
        surface_cones: surface_cones.into(),
        surface_axes: surface_axes.into(),
        curves: topology_some!(refs(brep.curves.iter().map(|entity| entity.id.as_str()))).into(),
        curve_axes: brep
            .curves
            .iter()
            .filter_map(|curve| {
                use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
                let (origin, direction) = match curve.geometry {
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
                        let origin = line_curve.origin().get();
                        let direction = *line_curve.direction().as_raw();
                        (origin, direction)
                    }
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
                        let center = circle_curve.center().get();
                        let axis = *circle_curve.frame().axis().as_raw();
                        (center, axis)
                    }
                    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
                        let center = ellipse_curve.center().get();
                        let axis = *ellipse_curve.frame().axis().as_raw();
                        (center, axis)
                    }
                    _ => return None,
                };
                Some(crate::history_records::AsmHistoricalCurveAxis {
                    curve: stable_ref(curve.id.as_str())?,
                    origin,
                    direction,
                })
            })
            .collect(),
        pcurves: topology_some!(refs(brep.pcurves.iter().map(|entity| entity.id.as_str()))).into(),
        persistent_subentity_tags: crate::history_records::SharedVec::default(),
        body_regions: topology_some!(relations(brep.bodies.iter().map(|body| {
            (
                body.id.as_str(),
                regions_by_body
                    .get(body.id.as_str())
                    .into_iter()
                    .flatten()
                    .copied(),
            )
        })))
        .into(),
        region_shells: topology_some!(relations(brep.regions.iter().map(|region| {
            (
                region.id.as_str(),
                region.stated_shells().map(cadmpeg_ir::ids::ShellId::as_str),
            )
        })))
        .into(),
        shell_faces: topology_some!(relations(brep.shells.iter().map(|shell| {
            (
                shell.id.as_str(),
                faces_by_shell
                    .get(shell.id.as_str())
                    .into_iter()
                    .flatten()
                    .copied(),
            )
        })))
        .into(),
        shell_wire_edges: topology_some!(relations(brep.shells.iter().map(|shell| {
            (
                shell.id.as_str(),
                shell.wire_edges().map(cadmpeg_ir::ids::EdgeId::as_str),
            )
        })))
        .into(),
        shell_free_vertices: topology_some!(relations(brep.shells.iter().map(|shell| {
            (
                shell.id.as_str(),
                shell.free_vertices().map(cadmpeg_ir::ids::VertexId::as_str),
            )
        })))
        .into(),
        face_loops: topology_some!(relations(brep.faces.iter().map(|face| {
            (
                face.id.as_str(),
                face.loops.stated().map(cadmpeg_ir::ids::LoopId::as_str),
            )
        })))
        .into(),
        loop_coedges: topology_some!(relations(brep.loops.iter().map(|loop_| {
            (
                loop_.id.as_str(),
                loop_
                    .coedges()
                    .iter()
                    .map(cadmpeg_ir::ids::CoedgeId::as_str),
            )
        })))
        .into(),
        coedge_topology: topology_some!(brep
            .coedges
            .iter()
            .map(|coedge| {
                let (next, previous) = ring_neighbors
                    .get(&(&coedge.owner_loop, &coedge.id))
                    .copied()?;
                Some(AsmHistoricalCoedge {
                    coedge: stable_ref(coedge.id.as_str())?,
                    owner_loop: stable_ref(coedge.owner_loop.as_str())?,
                    edge: stable_ref(coedge.edge.as_str())?,
                    next: stable_ref(next.as_str())?,
                    previous: stable_ref(previous.as_str())?,
                    radial_next: stable_ref(coedge.radial_next.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        edge_vertices: topology_some!(brep
            .edges
            .iter()
            .map(|edge| {
                Some(AsmHistoricalEdge {
                    edge: stable_ref(edge.id.as_str())?,
                    start_vertex: stable_ref(edge.start()?.as_str())?,
                    end_vertex: stable_ref(edge.end()?.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        face_surfaces: topology_some!(brep
            .faces
            .iter()
            .map(|face| {
                Some(AsmHistoricalCarrierBinding {
                    entity: stable_ref(face.id.as_str())?,
                    carrier: stable_ref(face.surface.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        face_senses: topology_some!(brep
            .faces
            .iter()
            .map(|face| {
                Some(crate::history_records::AsmHistoricalFaceSense {
                    face: stable_ref(face.id.as_str())?,
                    forward: face.sense == cadmpeg_ir::topology::Sense::Forward,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        edge_curves: topology_some!(brep
            .edges
            .iter()
            .map(|edge| {
                Some(AsmHistoricalOptionalCarrierBinding {
                    entity: stable_ref(edge.id.as_str())?,
                    carrier: match edge.curve() {
                        Some(curve) => Some(stable_ref(curve.as_str())?),
                        None => None,
                    },
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        coedge_pcurves: topology_some!(brep
            .coedges
            .iter()
            .map(|coedge| {
                Some(AsmHistoricalOptionalCarrierBinding {
                    entity: stable_ref(coedge.id.as_str())?,
                    carrier: match coedge.pcurves.first() {
                        Some(use_) => Some(stable_ref(use_.pcurve.as_str())?),
                        None => None,
                    },
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        vertex_points: topology_some!(brep
            .vertices
            .iter()
            .map(|vertex| {
                Some(AsmHistoricalCarrierBinding {
                    entity: stable_ref(vertex.id.as_str())?,
                    carrier: stable_ref(vertex.point.as_str())?,
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        point_positions: topology_some!(brep
            .points
            .iter()
            .map(|point| {
                Some(AsmHistoricalPoint {
                    point: stable_ref(point.id.as_str())?,
                    position: point.position().get(),
                })
            })
            .collect::<Option<Vec<_>>>())
        .into(),
        edge_samples: super::edge_samples::historical_edge_samples_compact(brep)?.into(),
        face_samples: super::face_samples::historical_face_samples(brep).into(),
        body_design_links: last_body_design_links(&body_design_links(brep)?).into(),
    };
    // Transitions diff each family in key order. The decoder appends the
    // containers it builds for saved free edges after the containers it walks,
    // and the curves it builds for tolerant coedges after the curves it walks.
    topology.bodies.sort_unstable();
    topology.regions.sort_unstable();
    topology.shells.sort_unstable();
    topology.curves.sort_unstable();
    topology.curve_axes.sort_by_key(|axis| axis.curve);
    for family in [
        &mut topology.body_regions,
        &mut topology.region_shells,
        &mut topology.shell_faces,
        &mut topology.shell_wire_edges,
        &mut topology.shell_free_vertices,
    ] {
        family.sort_by_key(|relation| relation.owner_ref);
    }
    Ok(Some(topology))
}

pub(crate) fn historical_topology_with_tags(
    brep: &crate::brep::Brep,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let Some(mut topology) = historical_topology(&brep.asm)? else {
        return Ok(None);
    };
    for tag in &brep.persistent_subentity_tags {
        let (entity_kind, entity_ref) = match &tag.target {
            cadmpeg_ir::attributes::AttributeTarget::Face(face) => {
                (AsmHistoricalEntityKind::Face, stable_ref(face.as_str()))
            }
            cadmpeg_ir::attributes::AttributeTarget::Edge(edge) => {
                (AsmHistoricalEntityKind::Edge, stable_ref(edge.as_str()))
            }
            _ => continue,
        };
        let Some(entity_ref) = entity_ref else {
            continue;
        };
        let design_references = std::sync::Arc::from(tag.design_references.as_slice());
        let token = crate::history_records::SharedStr::from(tag.token.as_str());

        topology.persistent_subentity_tags.push(
            crate::history_records::AsmHistoricalPersistentSubentityTag {
                entity_kind,
                entity_ref,
                selector: tag.selector,
                token,
                token_integer: tag.token_integer,
                discriminator: tag.discriminator,
                design_references,
                ordinal: tag.ordinal,
            },
        );
    }
    topology
        .persistent_subentity_tags
        .sort_by_key(|tag| tag.entity_ref);
    Ok(Some(topology))
}

/// The persistent design links attached to the bodies of `brep`.
pub(super) fn body_design_links(
    brep: &cadmpeg_asm::brep::AsmBrep,
) -> Result<Vec<crate::brep::BodyLinkGroup>, cadmpeg_core::CodecError> {
    let mut links = Vec::new();
    for attribute in &brep.attributes {
        links.extend(crate::brep::body_link_groups(attribute)?);
    }
    Ok(links)
}

/// The highest-ordinal persistent design link of each body, in body order.
pub(super) fn last_body_design_links(
    groups: &[crate::brep::BodyLinkGroup],
) -> Vec<crate::history_records::AsmHistoricalBodyDesignLink> {
    let mut last = BTreeMap::<i64, &crate::brep::BodyLinkGroup>::new();
    for group in groups {
        let cadmpeg_ir::attributes::AttributeTarget::Body(body) = &group.link.target else {
            continue;
        };
        let Some(body) = stable_ref(body.as_str()) else {
            continue;
        };
        last.entry(body)
            .and_modify(|previous| {
                if group.link.ordinal > previous.link.ordinal {
                    *previous = group;
                }
            })
            .or_insert(group);
    }
    last.into_iter()
        .map(
            |(body, group)| crate::history_records::AsmHistoricalBodyDesignLink {
                body,
                design_id: group.link.design_id.as_str().to_owned(),
                design_reference: group.link.design_reference,
                length_assumed: !group.states_length,
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{AsmHistoricalCarrierBinding, KeyedRows};

    fn binding(entity: i64) -> AsmHistoricalCarrierBinding {
        AsmHistoricalCarrierBinding {
            entity,
            carrier: entity,
        }
    }

    #[test]
    fn dense_ranks_span_gaps_and_signed_slot_boundaries() {
        for first in [i64::MIN, -71, i64::MAX - 255] {
            let rows = (0..=255)
                .filter(|offset| !(64..128).contains(offset) && offset % 5 != 2)
                .map(|offset| binding(first + offset))
                .collect::<Vec<_>>();
            let indexed = KeyedRows::indexed(&rows);
            assert_eq!(indexed.blocks.len(), 4);
            for key in (first..=first + 255).chain([i64::MIN, i64::MAX]) {
                assert_eq!(
                    indexed.rank(key),
                    rows.iter().position(|row| row.entity == key)
                );
            }
        }
    }

    #[test]
    fn related_ranks_resolve_the_last_matching_row_even_when_keys_differ() {
        let mut rows = (0..128).map(binding).collect::<Vec<_>>();
        rows.insert(
            64,
            AsmHistoricalCarrierBinding {
                entity: 63,
                carrier: -1,
            },
        );
        for reverse in [false, true] {
            if reverse {
                rows.reverse();
            }
            let indexed = KeyedRows::indexed(&rows);
            assert!(indexed.blocks.is_empty());
            for key in [0, 63, 64, 127, 128] {
                let last = rows.iter().rfind(|row| row.entity == key);
                for rank in [0, 63, 64, 65, 128, usize::MAX] {
                    assert_eq!(indexed.get_at_rank(key, rank), last);
                }
            }
        }
    }

    #[test]
    fn sparse_keys_stay_searchable_without_a_slot_index() {
        let mut rows = (0..128).map(binding).collect::<Vec<_>>();
        rows[0].entity = i64::MIN;
        rows[127].entity = i64::MAX;
        let indexed = KeyedRows::indexed(&rows);
        assert!(indexed.blocks.is_empty());
        assert_eq!(indexed.rank(i64::MIN), Some(0));
        assert_eq!(indexed.rank(i64::MAX), Some(127));
        assert_eq!(indexed.rank(-1), None);
    }
}
