// SPDX-License-Identifier: Apache-2.0
//! The records that a body uses, and the part of a topology that holds them.

use std::collections::HashSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::brep::Topology;
use crate::geometry::pcurve::{Pcurve, PcurveMetadata};
use crate::geometry::{
    CompositeCurveSegments, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SubdId, SurfaceId, VertexId,
};
use crate::index::records::TopologyRecords;
use crate::schema::EntitySchema;
use crate::topology::{Coedge, ShellMember};

/// The identities of the records that a walk met.
pub type ReachedIds<'a> = HashSet<&'a str, FastBuildHasher>;

/// One record that a body uses, or the body. The carriers and the records on
/// them come first, each after the records that it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UsedRecord<'a> {
    /// A point.
    Point(&'a PointId),
    /// A surface.
    Surface(&'a SurfaceId),
    /// A parameter-space curve.
    Pcurve(&'a PcurveId),
    /// A curve.
    Curve(&'a CurveId),
    /// A vertex.
    Vertex(&'a VertexId),
    /// An edge.
    Edge(&'a EdgeId),
    /// A coedge.
    Coedge(&'a CoedgeId),
    /// A loop.
    Loop(&'a LoopId),
    /// A face.
    Face(&'a FaceId),
    /// A subdivision surface.
    Subd(&'a SubdId),
    /// A shell.
    Shell(&'a ShellId),
    /// A region.
    Region(&'a RegionId),
    /// The body.
    Body(&'a BodyId),
}

impl<'a> UsedRecord<'a> {
    /// The identity of the record.
    #[must_use]
    pub fn as_str(self) -> &'a str {
        match self {
            Self::Point(id) => id.as_str(),
            Self::Surface(id) => id.as_str(),
            Self::Pcurve(id) => id.as_str(),
            Self::Curve(id) => id.as_str(),
            Self::Vertex(id) => id.as_str(),
            Self::Edge(id) => id.as_str(),
            Self::Coedge(id) => id.as_str(),
            Self::Loop(id) => id.as_str(),
            Self::Face(id) => id.as_str(),
            Self::Subd(id) => id.as_str(),
            Self::Shell(id) => id.as_str(),
            Self::Region(id) => id.as_str(),
            Self::Body(id) => id.as_str(),
        }
    }

    /// The word for a record of this kind.
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Point(_) => "point",
            Self::Surface(_) => "surface",
            Self::Pcurve(_) => "pcurve",
            Self::Curve(_) => "curve",
            Self::Vertex(_) => "vertex",
            Self::Edge(_) => "edge",
            Self::Coedge(_) => "coedge",
            Self::Loop(_) => "loop",
            Self::Face(_) => "face",
            Self::Subd(_) => "subd",
            Self::Shell(_) => "shell",
            Self::Region(_) => "region",
            Self::Body(_) => "body",
        }
    }
}

macro_rules! used_arenas {
    ($apply:ident) => {
        $apply!(
            points Point,
            surfaces Surface,
            pcurves Pcurve,
            curves Curve,
            vertices Vertex,
            edges Edge,
            coedges Coedge,
            loops Loop,
            faces Face,
            subds Subd,
            shells Shell,
            regions Region,
            bodies Body
        )
    };
}

/// One index of a topology, shared by every body walked in it.
///
/// A body uses its stated regions, their shells, faces, wire edges, free
/// vertices and subdivision surfaces, the loops, coedges, edges and vertices
/// below them, and the carriers that these name: the surface of a face, the
/// curve of an edge, the use curve of a coedge, the parameter curves of a
/// coedge and of a vertex in a loop, the support that a parameter curve
/// states, the segments of a composite curve and the point of a vertex. The
/// walk follows neither a parent pointer nor the radial link of a coedge, which
/// can lead to another body, nor a procedural construction.
pub struct BodyIndex<'a>(TopologyRecords<'a>);

impl<'a> BodyIndex<'a> {
    /// Indexes the records of `geometry`.
    #[must_use]
    pub const fn new(geometry: &'a Topology) -> Self {
        Self(TopologyRecords::new(geometry))
    }

    /// The records of the topology.
    #[must_use]
    pub const fn records(&self) -> &TopologyRecords<'a> {
        &self.0
    }

    /// Visits each record that `record` names below it. A record that names
    /// another one twice visits it twice.
    pub fn names(&self, record: UsedRecord<'a>, mut visit: impl FnMut(UsedRecord<'a>)) {
        let Self(records) = self;
        match record {
            UsedRecord::Body(id) => {
                for region in records.children().stated_body_regions(id) {
                    visit(UsedRecord::Region(&region.id));
                }
            }
            UsedRecord::Region(id) => {
                if let Some(region) = records.regions(id.as_str()) {
                    region
                        .stated_shells()
                        .for_each(|id| visit(UsedRecord::Shell(id)));
                }
            }
            UsedRecord::Shell(id) => {
                for face in records.children().stated_shell_faces(id) {
                    visit(UsedRecord::Face(&face.id));
                }
                if let Some(shell) = records.shells(id.as_str()) {
                    for member in &shell.members {
                        visit(match member {
                            ShellMember::WireEdge { id } => UsedRecord::Edge(id),
                            ShellMember::FreeVertex { id } => UsedRecord::Vertex(id),
                            ShellMember::Subd { id } => UsedRecord::Subd(id),
                        });
                    }
                }
            }
            UsedRecord::Face(id) => {
                if let Some(face) = records.faces(id.as_str()) {
                    visit(UsedRecord::Surface(&face.surface));
                    face.loops
                        .stated()
                        .for_each(|id| visit(UsedRecord::Loop(id)));
                }
            }
            UsedRecord::Loop(id) => {
                if let Some(loop_) = records.loops(id.as_str()) {
                    for id in loop_.coedges() {
                        visit(UsedRecord::Coedge(id));
                    }
                    loop_
                        .vertices()
                        .for_each(|id| visit(UsedRecord::Vertex(id)));
                    for use_ in loop_.vertex_pcurves() {
                        visit(UsedRecord::Pcurve(&use_.pcurve));
                    }
                }
            }
            UsedRecord::Coedge(id) => {
                if let Some(coedge) = records.coedges(id.as_str()) {
                    visit(UsedRecord::Edge(&coedge.edge));
                    for use_ in &coedge.pcurves {
                        visit(UsedRecord::Pcurve(&use_.pcurve));
                    }
                    if let Some(use_) = &coedge.use_curve {
                        visit(UsedRecord::Curve(&use_.curve));
                    }
                }
            }
            UsedRecord::Edge(id) => {
                if let Some(edge) = records.edges(id.as_str()) {
                    edge.curve()
                        .into_iter()
                        .for_each(|id| visit(UsedRecord::Curve(id)));
                    edge.vertices().for_each(|id| visit(UsedRecord::Vertex(id)));
                }
            }
            UsedRecord::Vertex(id) => {
                if let Some(vertex) = records.vertices(id.as_str()) {
                    visit(UsedRecord::Point(&vertex.point));
                }
            }
            UsedRecord::Curve(id) => {
                let curve = records.curves(id.as_str());
                if let Some(segments) = curve.and_then(|curve| composite_segments(&curve.geometry))
                {
                    for segment in segments {
                        visit(UsedRecord::Curve(&segment.curve));
                    }
                }
            }
            UsedRecord::Pcurve(id) => {
                if let Some(support) = records.pcurves(id.as_str()).and_then(stated_support) {
                    visit(UsedRecord::Surface(support));
                }
            }
            UsedRecord::Point(_) | UsedRecord::Surface(_) | UsedRecord::Subd(_) => {}
        }
    }

    /// Visits `start` and each record that it uses. `visit` returns whether
    /// the record is new to it; the walk does not go below one that is not.
    /// It visits a named record that the topology lacks too.
    pub fn walk(&self, start: UsedRecord<'a>, mut visit: impl FnMut(UsedRecord<'a>) -> bool) {
        let mut pending = vec![start];
        while let Some(record) = pending.pop() {
            if visit(record) {
                self.names(record, |named| pending.push(named));
            }
        }
    }

    /// The identities of `start` and of each record that it uses.
    #[must_use]
    pub fn reach(&self, start: UsedRecord<'a>) -> ReachedIds<'a> {
        let mut reached = ReachedIds::default();
        self.walk(start, |record| reached.insert(record.as_str()));
        reached
    }

    /// The records with `identities`, as [`Topology::subset`] gives them. Of
    /// records of one arena that share an identity, this keeps the last and
    /// [`Topology::subset`] keeps all. The cost is that of the chosen records,
    /// not of the topology.
    #[must_use]
    pub fn subset(&self, identities: &ReachedIds<'_>) -> Topology {
        let records = self.records();
        let mut subset = Topology::default();
        macro_rules! copy {
            ($($arena:ident $record:ident),*) => {$(
                let mut held: Vec<_> = (identities.iter())
                    .filter_map(|id| records.$arena(id))
                    .collect();
                held.sort_unstable_by_key(|record| std::ptr::from_ref(*record));
                subset.$arena = held.into_iter().cloned().collect();
            )*};
        }
        crate::topology_arenas!(copy);
        close_rings(records, &mut subset.coedges, identities.clone());
        subset
    }

    /// The records that `starts` use, in the order of their arenas, with each
    /// radial ring closed past the coedges left out. A coedge whose ring does
    /// not lead back to the part names itself.
    #[must_use]
    pub fn part(&self, starts: impl IntoIterator<Item = UsedRecord<'a>>) -> Topology {
        let mut met = Vec::new();
        let mut reached = ReachedIds::default();
        for start in starts {
            self.walk(start, |record| {
                let new = reached.insert(record.as_str());
                if new {
                    met.push(record);
                }
                new
            });
        }
        let records = self.records();
        let mut part = Topology::default();
        macro_rules! copy {
            ($($arena:ident $record:ident),*) => {$(
                let mut held: Vec<_> = (met.iter())
                    .filter_map(|record| match record {
                        UsedRecord::$record(id) => records.$arena(id.as_str()),
                        _ => None,
                    })
                    .collect();
                held.sort_unstable_by_key(|record| std::ptr::from_ref(*record));
                part.$arena = held.into_iter().cloned().collect();
            )*};
        }
        used_arenas!(copy);
        close_rings(records, &mut part.coedges, reached);
        let held: ReachedIds<'_> = met.iter().map(|record| record.as_str()).collect();
        for coedge in &mut part.coedges {
            if !held.contains(coedge.radial_next.as_str()) {
                coedge.radial_next = coedge.id.clone();
            }
        }
        part
    }
}

/// Closes each radial ring of `coedges` past the uses that `held` does not
/// name, reading only the uses that a ring leads through.
fn close_rings<'h, 'a: 'h>(
    records: &TopologyRecords<'a>,
    coedges: &mut [Coedge],
    mut held: ReachedIds<'h>,
) {
    let mut left_out = Vec::new();
    for coedge in coedges.iter() {
        let mut next = &coedge.radial_next;
        while !held.contains(next.as_str()) {
            let Some(record) = records.coedges(next.as_str()) else {
                break;
            };
            held.insert(record.id.as_str());
            left_out.push((record.id.as_str(), &record.radial_next));
            next = &record.radial_next;
        }
    }
    crate::topology::radial_rings::close(coedges, left_out);
}

pub(crate) fn composite_segments(geometry: &CurveGeometry) -> Option<&CompositeCurveSegments> {
    match geometry.solved()?.unplaced() {
        SolvedCurveGeometry::Composite { segments, .. } => Some(segments),
        _ => None,
    }
}

/// The support surface stated by a parameter curve, if any.
#[must_use]
pub const fn stated_support(pcurve: &Pcurve) -> Option<&SurfaceId> {
    match &pcurve.metadata {
        PcurveMetadata::General { form } => form.support_surface.as_ref(),
        PcurveMetadata::AsmInline { .. } => None,
    }
}

/// Whether `geometry` holds each record of `reached` once, and none of them
/// names a record outside `reached`. What a surface, a curve or a subdivision
/// surface names is not looked at.
///
/// # Errors
///
/// Returns the refusal of reading a record's references.
pub fn is_self_contained(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    reached: &ReachedIds<'_>,
) -> Result<bool, CodecError> {
    let mut held = 0;
    let mut inside = true;
    macro_rules! read {
        ($($arena:ident),*) => {$(
            for record in &geometry.$arena {
                if reached.contains(record.identity()) {
                    held += 1;
                    record.visit_references(ctx, &mut |target| {
                        inside &= reached.contains(target);
                        Ok(())
                    })?;
                }
            }
        )*};
    }
    macro_rules! count {
        ($($arena:ident),*) => {$(
            held += geometry
                .$arena
                .iter()
                .filter(|record| reached.contains(record.identity()))
                .count();
        )*};
    }
    read!(bodies, regions, shells, faces, loops, coedges, edges, vertices, points, pcurves);
    count!(surfaces, curves, subds);
    Ok(inside && held == reached.len())
}

/// Whether each surface and each curve of `reached` has a solved form, its own
/// or the cache of its construction, that is not unknown.
#[must_use]
pub fn has_solved_geometry(geometry: &Topology, reached: &ReachedIds<'_>) -> bool {
    let surface = |surface: &Surface| {
        !matches!(
            surface.geometry.solved(),
            None | Some(SolvedSurfaceGeometry::Unknown { .. })
        )
    };
    let curve = |curve: &Curve| {
        !matches!(
            curve.geometry.solved(),
            None | Some(SolvedCurveGeometry::Unknown { .. })
        )
    };
    let holds = |id: &str| reached.contains(id);
    (geometry.surfaces.iter().filter(|at| holds(at.identity()))).all(surface)
        && (geometry.curves.iter().filter(|at| holds(at.identity()))).all(curve)
}

pub(crate) fn select_where(geometry: &Topology, keep: impl Fn(&str) -> bool) -> Topology {
    let mut selected = Topology::default();
    macro_rules! copy {
        ($($field:ident $arm:ident),*) => {
            $(selected.$field = geometry.$field.iter()
                .filter(|record| keep(crate::schema::ArenaRecord::record_identity(*record)))
                .cloned()
                .collect();)*
        };
    }
    crate::topology_arenas!(copy);
    selected
}

impl Topology {
    /// Each record that a body can use, and each body.
    pub(crate) fn used_records(&self) -> impl Iterator<Item = UsedRecord<'_>> {
        let records = std::iter::empty();
        macro_rules! chain {
            ($($arena:ident $record:ident),*) => {
                records$(.chain(self.$arena.iter().map(|at| UsedRecord::$record(&at.id))))*
            };
        }
        used_arenas!(chain)
    }

    /// The records whose identities `keep` accepts, in the order of their
    /// arenas, with each radial ring closed past the coedges left out.
    #[must_use]
    pub fn subset(&self, keep: impl Fn(&str) -> bool) -> Self {
        let mut subset = select_where(self, &keep);
        if (subset.coedges.iter()).any(|coedge| !keep(coedge.radial_next.as_str())) {
            crate::topology::radial_rings::close(
                &mut subset.coedges,
                self.coedges
                    .iter()
                    .filter(|coedge| !keep(coedge.id.as_str()))
                    .map(|coedge| (coedge.id.as_str(), &coedge.radial_next)),
            );
        }
        subset
    }

    /// [`Self::subset`] with each surface and each curve that has a cached
    /// construction in its solved form, and without references to source
    /// objects.
    #[must_use]
    pub fn solved_subset(&self, keep: impl Fn(&str) -> bool) -> Self {
        let mut subset = self.subset(keep);
        for surface in &mut subset.surfaces {
            surface.source_object = None;
            if let SurfaceGeometry::Procedural { cache, .. } = &mut surface.geometry {
                if let Some(cache) = cache.take() {
                    surface.geometry = SurfaceGeometry::Solved(cache);
                }
            }
        }
        for curve in &mut subset.curves {
            curve.source_object = None;
            if let CurveGeometry::Procedural { cache, .. } = &mut curve.geometry {
                if let Some(cache) = cache.take() {
                    curve.geometry = CurveGeometry::Solved(cache);
                }
            }
        }
        subset
    }

    /// [`Self::subset`] in place, without copies of the records that stay.
    pub fn cut_to(&mut self, keep: impl Fn(&str) -> bool) {
        let left_out: Vec<_> = self
            .coedges
            .iter()
            .filter(|coedge| !keep(coedge.id.as_str()))
            .map(|coedge| (coedge.id.clone(), coedge.radial_next.clone()))
            .collect();
        self.retain_records(&keep);
        if !left_out.is_empty() {
            crate::topology::radial_rings::close(
                &mut self.coedges,
                left_out.iter().map(|(id, next)| (id.as_str(), next)),
            );
        }
    }
}

#[cfg(test)]
mod tests;
