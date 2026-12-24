// SPDX-License-Identifier: Apache-2.0
//! The records that a body uses, and the part of a topology that holds them.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{ChildLists, Coedge, Edge, Face, Loop, Region, Shell, ShellMember, Vertex};
use crate::document::Topology;
use crate::geometry::pcurve::{Pcurve, PcurveMetadata};
use crate::geometry::{CompositeCurveSegments, CurveGeometry, SolvedCurveGeometry};
use crate::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SubdId, SurfaceId, VertexId,
};
use crate::index::FastBuildHasher;
use crate::schema::EntitySchema;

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

type Records<'a, Id, T> = HashMap<&'a Id, T, FastBuildHasher>;

/// One index of a topology, shared by every body walked in it. Where two
/// records have one identity, the index holds the first.
///
/// A body uses its stated regions, their shells, faces, wire edges, free
/// vertices and subdivision surfaces, the loops, coedges, edges and vertices
/// below them, and the carriers that these name: the surface of a face, the
/// curve of an edge, the use curve of a coedge, the parameter curves of a
/// coedge and of a vertex in a loop, the support that a parameter curve
/// states, the segments of a composite curve and the point of a vertex. The
/// walk follows neither a parent pointer nor [`Coedge::radial_next`], which can
/// lead to another body, nor a procedural construction.
pub struct BodyIndex<'a> {
    children: ChildLists<'a>,
    regions: Records<'a, RegionId, &'a Region>,
    shells: Records<'a, ShellId, &'a Shell>,
    faces: Records<'a, FaceId, &'a Face>,
    loops: Records<'a, LoopId, &'a Loop>,
    coedges: Records<'a, CoedgeId, &'a Coedge>,
    edges: Records<'a, EdgeId, &'a Edge>,
    vertices: Records<'a, VertexId, &'a Vertex>,
    composites: Records<'a, CurveId, &'a CompositeCurveSegments>,
    supports: Records<'a, PcurveId, &'a SurfaceId>,
}

impl<'a> BodyIndex<'a> {
    /// Indexes the records of `geometry`.
    #[must_use]
    pub fn new(geometry: &'a Topology) -> Self {
        fn first<'a, Id: Eq + std::hash::Hash, T>(
            records: impl Iterator<Item = (&'a Id, T)>,
        ) -> Records<'a, Id, T> {
            let mut index = Records::with_capacity_and_hasher(
                records.size_hint().0,
                FastBuildHasher::default(),
            );
            for (id, record) in records {
                index.entry(id).or_insert(record);
            }
            index
        }
        Self {
            children: geometry.child_lists(),
            regions: first(geometry.regions.iter().map(|record| (&record.id, record))),
            shells: first(geometry.shells.iter().map(|record| (&record.id, record))),
            faces: first(geometry.faces.iter().map(|record| (&record.id, record))),
            loops: first(geometry.loops.iter().map(|record| (&record.id, record))),
            coedges: first(geometry.coedges.iter().map(|record| (&record.id, record))),
            edges: first(geometry.edges.iter().map(|record| (&record.id, record))),
            vertices: first(geometry.vertices.iter().map(|record| (&record.id, record))),
            composites: first(
                geometry
                    .curves
                    .iter()
                    .filter_map(|curve| Some((&curve.id, composite_segments(&curve.geometry)?))),
            ),
            supports: first(
                geometry
                    .pcurves
                    .iter()
                    .filter_map(|pcurve| Some((&pcurve.id, stated_support(pcurve)?))),
            ),
        }
    }

    /// Visits each record that `record` names below it. A record that names
    /// another one twice visits it twice.
    pub fn names(&self, record: UsedRecord<'a>, mut visit: impl FnMut(UsedRecord<'a>)) {
        match record {
            UsedRecord::Body(id) => {
                for region in self.children.stated_body_regions(id) {
                    visit(UsedRecord::Region(&region.id));
                }
            }
            UsedRecord::Region(id) => {
                if let Some(region) = self.regions.get(id) {
                    region
                        .stated_shells()
                        .for_each(|id| visit(UsedRecord::Shell(id)));
                }
            }
            UsedRecord::Shell(id) => {
                for face in self.children.stated_shell_faces(id) {
                    visit(UsedRecord::Face(&face.id));
                }
                if let Some(shell) = self.shells.get(id) {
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
                if let Some(face) = self.faces.get(id) {
                    visit(UsedRecord::Surface(&face.surface));
                    face.loops
                        .stated()
                        .for_each(|id| visit(UsedRecord::Loop(id)));
                }
            }
            UsedRecord::Loop(id) => {
                if let Some(loop_) = self.loops.get(id) {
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
                if let Some(coedge) = self.coedges.get(id) {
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
                if let Some(edge) = self.edges.get(id) {
                    edge.curve()
                        .into_iter()
                        .for_each(|id| visit(UsedRecord::Curve(id)));
                    edge.vertices().for_each(|id| visit(UsedRecord::Vertex(id)));
                }
            }
            UsedRecord::Vertex(id) => {
                if let Some(vertex) = self.vertices.get(id) {
                    visit(UsedRecord::Point(&vertex.point));
                }
            }
            UsedRecord::Curve(id) => {
                if let Some(segments) = self.composites.get(id) {
                    for segment in segments.iter() {
                        visit(UsedRecord::Curve(&segment.curve));
                    }
                }
            }
            UsedRecord::Pcurve(id) => {
                if let Some(support) = self.supports.get(id) {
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
}

/// The segments of a composite curve, also of one below placements.
pub(crate) fn composite_segments(geometry: &CurveGeometry) -> Option<&CompositeCurveSegments> {
    let mut solved = geometry.solved()?;
    while let SolvedCurveGeometry::Transformed(placed) = solved {
        solved = placed.basis();
    }
    match solved {
        SolvedCurveGeometry::Composite { segments, .. } => Some(segments),
        _ => None,
    }
}

/// The surface that the metadata of `pcurve` states as its support.
pub(crate) const fn stated_support(pcurve: &Pcurve) -> Option<&SurfaceId> {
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

/// The records of `geometry` whose identities `keep` accepts, in the order of
/// their arenas.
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
    /// The records whose identities `keep` accepts, in the order of their
    /// arenas, with each radial ring closed past the coedges left out.
    #[must_use]
    pub fn subset(&self, keep: impl Fn(&str) -> bool) -> Self {
        let mut subset = select_where(self, &keep);
        if (subset.coedges.iter()).any(|coedge| !keep(coedge.radial_next.as_str())) {
            super::radial_rings::close(
                &mut subset.coedges,
                self.coedges
                    .iter()
                    .filter(|coedge| !keep(coedge.id.as_str()))
                    .map(|coedge| (coedge.id.as_str(), &coedge.radial_next)),
            );
        }
        subset
    }
}

#[cfg(test)]
pub(super) mod tests;
