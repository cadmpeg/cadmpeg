// SPDX-License-Identifier: Apache-2.0
//! Whether faces close at the edges they use, and the body kinds that follow.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::owners::{loops_from_faces, BodyOwners};
use super::{Body, BodyKind, Coedge, Face, Loop, LoopBoundary, Region, Sense, Shell, ShellMember};
use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, CoedgeId, EdgeId, FaceId, LoopId, ShellId, SurfaceId};

/// The uses of each edge by a set of faces: the forward uses less the
/// reversed uses.
#[derive(Debug, Clone)]
pub struct EdgeBalance<K> {
    edges: HashMap<K, i64, FastBuildHasher>,
}

impl<K> Default for EdgeBalance<K> {
    fn default() -> Self {
        Self {
            edges: HashMap::default(),
        }
    }
}

impl<K: Eq + Hash> EdgeBalance<K> {
    /// Adds one use of `edge` in the direction `sense`. The caller leaves out
    /// the uses of an edge that collapses to a point, which bounds no area.
    pub fn add(&mut self, edge: K, sense: Sense) {
        *self.edges.entry(edge).or_default() += i64::from(sense.sign());
    }

    /// Whether the faces close at every edge: each edge is used as often
    /// forward as reversed. An edge where two parts of a boundary touch has
    /// two uses each way and closes them as an edge of two faces does. `None`
    /// where no use was added.
    #[must_use]
    pub fn closes(&self) -> Option<bool> {
        (!self.edges.is_empty()).then(|| self.edges.values().all(|balance| *balance == 0))
    }
}

/// The uses of one edge in each direction, for a closed shell that uses each
/// edge once forward and once reversed.
#[derive(Debug, Clone, Copy, Default)]
pub struct SenseUses {
    forward: usize,
    reversed: usize,
}

impl SenseUses {
    /// Adds one use in the direction `sense`.
    pub fn add(&mut self, sense: Sense) {
        match sense {
            Sense::Forward => self.forward += 1,
            Sense::Reversed => self.reversed += 1,
        }
    }

    /// Whether `uses` uses of an edge close it in a boundary that states no
    /// directions: there are two.
    #[must_use]
    pub const fn twice(uses: usize) -> bool {
        uses == 2
    }

    /// The uses in both directions.
    #[must_use]
    pub fn count(self) -> usize {
        self.forward + self.reversed
    }

    /// Whether the edge is used as often forward as reversed.
    #[must_use]
    pub fn as_often_each_way(self) -> bool {
        self.forward == self.reversed
    }

    /// Whether the edge has one use in each direction and no other.
    #[must_use]
    pub fn once_each_way(self) -> bool {
        self.forward == 1 && self.reversed == 1
    }
}

impl FromIterator<Sense> for SenseUses {
    fn from_iter<I: IntoIterator<Item = Sense>>(senses: I) -> Self {
        let mut uses = Self::default();
        for sense in senses {
            uses.add(sense);
        }
        uses
    }
}

/// Whether every edge among `uses` occurs an even number of times: the uses of
/// a boundary that states no directions can pair at every edge.
#[must_use]
pub fn every_edge_used_evenly<K: Eq + Hash>(uses: impl IntoIterator<Item = K>) -> bool {
    let mut odd = HashSet::<K, FastBuildHasher>::default();
    for edge in uses {
        if let Some(edge) = odd.replace(edge) {
            odd.remove(&edge);
        }
    }
    odd.is_empty()
}

/// The kind of a body of `parts` separate parts, `closed` of which close: a
/// sheet where none does, a solid where all do, and general otherwise.
#[must_use]
pub const fn kind_of_closed_parts(closed: usize, parts: usize) -> BodyKind {
    match closed {
        0 => BodyKind::Sheet,
        _ if closed == parts => BodyKind::Solid,
        _ => BodyKind::General,
    }
}

/// The kind of a body: without a face it is a wire, with faces and wire edges
/// or free vertices it is general, with faces that close it is a solid, and
/// otherwise it is a sheet.
#[must_use]
pub const fn body_kind(faces: bool, wires: bool, closes: bool) -> BodyKind {
    match (faces, wires, closes) {
        (false, _, _) => BodyKind::Wire,
        (true, true, _) => BodyKind::General,
        (true, false, true) => BodyKind::Solid,
        (true, false, false) => BodyKind::Sheet,
    }
}

/// The kind of one body that takes the members of two: their kind where they
/// agree, and general otherwise.
#[must_use]
pub fn joined_kind(first: BodyKind, second: BodyKind) -> BodyKind {
    if first == second {
        first
    } else {
        BodyKind::General
    }
}

/// Whether the whole of an analytic surface closes in itself, so that a face
/// on it that only points bound has no open side: a sphere or a torus.
#[must_use]
pub fn closes_over_points(surface: &SurfaceGeometry) -> bool {
    matches!(
        surface.solved(),
        Some(SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_))
    )
}

/// How one loop bounds its face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopExtent {
    /// The loop is one vertex.
    Vertex,
    /// The edges of the loop all collapse to points.
    Points,
    /// The loop runs over an edge, or its edges are not all known.
    Edges,
}

/// Whether a face with these loops has no open side: its loops are stated in
/// full, and each is one vertex, or collapses to points on a surface for which
/// [`closes_over_points`] holds. A face with no loop is the whole surface.
pub fn closes_in_itself(
    partial: bool,
    loops: impl IntoIterator<Item = LoopExtent>,
    closed_surface: bool,
) -> bool {
    !partial
        && loops.into_iter().all(|extent| match extent {
            LoopExtent::Vertex => true,
            LoopExtent::Points => closed_surface,
            LoopExtent::Edges => false,
        })
}

/// The records that state the boundaries of bodies.
#[derive(Debug, Clone, Copy)]
pub struct Boundaries<'a> {
    /// The bodies.
    pub bodies: &'a [Body],
    /// Their regions.
    pub regions: &'a [Region],
    /// Their shells.
    pub shells: &'a [Shell],
    /// Their faces.
    pub faces: &'a [Face],
    /// The surfaces of the faces.
    pub surfaces: &'a [Surface],
    /// The loops of the faces.
    pub loops: &'a [Loop],
    /// The edge uses of the loops.
    pub coedges: &'a [Coedge],
}

/// What the boundary of one body has.
#[derive(Default)]
struct Boundary<'a> {
    faces: bool,
    wires: bool,
    /// A face does not close in itself.
    open_faces: bool,
    uses: EdgeBalance<&'a EdgeId>,
}

impl Boundary<'_> {
    fn closes(&self) -> bool {
        self.uses.closes().unwrap_or(!self.open_faces)
    }

    fn kind(&self) -> BodyKind {
        body_kind(self.faces, self.wires, self.closes())
    }
}

impl Boundaries<'_> {
    /// The kind of each body by the balance of its edge uses, in the order of
    /// the bodies: a body without a face is a wire, one with faces and wire
    /// edges or free vertices is general, one whose faces close is a solid, one
    /// of which some shells close and others do not is general, and any other
    /// is a sheet. A face whose stated boundary has no loop, or only
    /// loops of one vertex, is a whole closed surface, so it closes in itself,
    /// except where `open` holds. A sphere or torus face also closes in itself
    /// where each of its loops is one vertex or runs only over edges for which
    /// `collapsed` holds. Such an edge is a point and bounds no area.
    #[must_use]
    pub fn kinds(
        &self,
        open: impl Fn(&FaceId) -> bool,
        collapsed: impl Fn(&EdgeId) -> bool,
    ) -> Vec<BodyKind> {
        let ordinals: HashMap<&BodyId, usize, FastBuildHasher> = (self.bodies.iter())
            .enumerate()
            .map(|(ordinal, body)| (&body.id, ordinal))
            .collect();
        let owners = BodyOwners::new(self.regions, self.shells);
        let mut boundaries: Vec<_> = self.bodies.iter().map(|_| Boundary::default()).collect();
        for shell in self.shells {
            let wire = |member: &ShellMember| {
                matches!(
                    member,
                    ShellMember::WireEdge { .. } | ShellMember::FreeVertex { .. }
                )
            };
            if let Some(&body) = owners.of_shell(&shell.id).and_then(|id| ordinals.get(id)) {
                boundaries[body].wires |= shell.members.iter().any(wire);
            }
        }
        let mut faces: HashMap<&FaceId, usize, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(self.faces.len(), FastBuildHasher::default());
        let vertex_loops: HashSet<&LoopId, FastBuildHasher> = (self.loops.iter())
            .filter(|loop_| matches!(loop_.boundary, LoopBoundary::Vertex { .. }))
            .map(|loop_| &loop_.id)
            .collect();
        let point_rings = self.point_rings(&collapsed);
        let closed_surfaces: HashSet<&SurfaceId, FastBuildHasher> = if point_rings.is_empty() {
            HashSet::default()
        } else {
            (self.surfaces.iter())
                .filter(|surface| closes_over_points(&surface.geometry))
                .map(|surface| &surface.id)
                .collect()
        };
        let whole = |face: &Face| {
            let extents = face.loops.stated().map(|loop_| {
                if vertex_loops.contains(loop_) {
                    LoopExtent::Vertex
                } else if point_rings.contains(loop_) {
                    LoopExtent::Points
                } else {
                    LoopExtent::Edges
                }
            });
            let closed_surface = closed_surfaces.contains(&face.surface);
            closes_in_itself(face.loops.is_partial(), extents, closed_surface)
        };
        for face in self.faces {
            if let Some(&body) = owners.of_face(face).and_then(|id| ordinals.get(id)) {
                faces.insert(&face.id, body);
                let boundary = &mut boundaries[body];
                boundary.faces = true;
                boundary.open_faces |= !whole(face) || open(&face.id);
            }
        }
        let loops = loops_from_faces(&faces, self.loops);
        for coedge in self.coedges {
            if let Some(&body) = loops.get(&coedge.owner_loop) {
                if !collapsed(&coedge.edge) {
                    boundaries[body].uses.add(&coedge.edge, coedge.sense);
                }
            }
        }
        let mut kinds: Vec<_> = boundaries.iter().map(Boundary::kind).collect();

        // The shells of a body that does not close as a whole can close on
        // their own.
        let sheets: HashMap<&FaceId, (usize, &ShellId), FastBuildHasher> = (self.faces.iter())
            .filter_map(|face| {
                let body = *faces.get(&face.id)?;
                (kinds[body] == BodyKind::Sheet).then_some((&face.id, (body, &face.shell)))
            })
            .collect();
        if sheets.is_empty() {
            return kinds;
        }
        let mut shells: HashMap<(usize, &ShellId), Boundary, FastBuildHasher> = HashMap::default();
        for face in self.faces {
            if let Some(&shell) = sheets.get(&face.id) {
                shells.entry(shell).or_default().open_faces |= !whole(face) || open(&face.id);
            }
        }
        let loops = loops_from_faces(&sheets, self.loops);
        for coedge in self.coedges {
            if let Some(boundary) = (loops.get(&coedge.owner_loop))
                .and_then(|shell| shells.get_mut(shell))
                .filter(|_| !collapsed(&coedge.edge))
            {
                boundary.uses.add(&coedge.edge, coedge.sense);
            }
        }
        let mut parts = vec![(0_usize, 0_usize); kinds.len()];
        for (&(body, _), boundary) in &shells {
            let (closed, all) = &mut parts[body];
            *closed += usize::from(boundary.closes());
            *all += 1;
        }
        for (kind, (closed, all)) in kinds.iter_mut().zip(parts) {
            if all > 0 {
                *kind = kind_of_closed_parts(closed, all);
            }
        }
        kinds
    }

    /// The loops whose edges all collapse to points. A ring with a missing edge
    /// use, or with one that names another loop, is not among them.
    fn point_rings(
        &self,
        collapsed: impl Fn(&EdgeId) -> bool,
    ) -> HashSet<&LoopId, FastBuildHasher> {
        let points: HashMap<&CoedgeId, &LoopId, FastBuildHasher> = (self.coedges.iter())
            .filter(|coedge| collapsed(&coedge.edge))
            .map(|coedge| (&coedge.id, &coedge.owner_loop))
            .collect();
        if points.is_empty() {
            return HashSet::default();
        }
        (self.loops.iter())
            .filter(|loop_| match &loop_.boundary {
                LoopBoundary::Vertex { .. } => false,
                LoopBoundary::Ring(ring) => (ring.coedges().iter())
                    .all(|coedge| points.get(coedge).is_some_and(|owner| **owner == loop_.id)),
            })
            .map(|loop_| &loop_.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Boundaries, EdgeBalance};
    use crate::brep::Topology;
    use crate::examples::unit_cube;
    use crate::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface, TorusSurface};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::{CoedgeId, EdgeId, FaceId, LoopId, ShellId, SurfaceId};
    use crate::math::{Point3, Vector3};
    use crate::topology::Sense::{self, Forward, Reversed};
    use crate::topology::{BodyKind, FaceLoops, LoopBoundary, LoopRing};

    fn kind(geometry: &Topology, open: bool, collapsed: &str) -> BodyKind {
        let boundaries = Boundaries {
            bodies: &geometry.bodies,
            regions: &geometry.regions,
            shells: &geometry.shells,
            faces: &geometry.faces,
            surfaces: &geometry.surfaces,
            loops: &geometry.loops,
            coedges: &geometry.coedges,
        };
        let kinds = boundaries.kinds(|_| open, |edge| edge.as_str() == collapsed);
        assert_eq!(kinds.len(), 1);
        kinds[0]
    }

    #[test]
    fn a_body_has_the_kind_that_its_faces_and_wires_give() {
        let cube = unit_cube().expect("the example builds").geometry;
        assert_eq!(kind(&cube, false, ""), BodyKind::Solid);

        let mut open = cube.clone();
        let coedge = open.coedges.pop().expect("the cube has coedges");
        assert_eq!(kind(&open, false, ""), BodyKind::Sheet);
        assert_eq!(kind(&open, false, coedge.edge.as_str()), BodyKind::Solid);

        let mut whole = cube.clone();
        for face in &mut whole.faces {
            face.loops = FaceLoops::unspecified(Vec::new());
        }
        whole.loops.clear();
        assert_eq!(kind(&whole, false, ""), BodyKind::Solid);
        assert_eq!(kind(&whole, true, ""), BodyKind::Sheet);

        let mut at_a_vertex = whole.clone();
        at_a_vertex.faces.truncate(1);
        let mut point_loop = cube.loops[0].clone();
        point_loop.boundary = LoopBoundary::Vertex {
            vertex: cube.vertices[0].id.clone(),
            pcurves: Vec::new(),
        };
        at_a_vertex.faces[0].loops = cube.faces[0].loops.clone();
        at_a_vertex.loops = vec![point_loop];
        at_a_vertex.coedges.clear();
        assert_eq!(kind(&at_a_vertex, false, ""), BodyKind::Solid);
        assert_eq!(kind(&at_a_vertex, true, ""), BodyKind::Sheet);

        let mut disagreeing = open.clone();
        disagreeing.faces.clone_from(&whole.faces);
        assert_eq!(kind(&disagreeing, false, ""), BodyKind::Sheet);

        let mut mixed = cube.clone();
        mixed.shells[0]
            .members
            .push(crate::topology::ShellMember::FreeVertex {
                id: cube.vertices[0].id.clone(),
            });
        assert_eq!(kind(&mixed, false, ""), BodyKind::General);
        mixed.faces.clear();
        assert_eq!(kind(&mixed, false, ""), BodyKind::Wire);
    }

    /// A face without a loop on a surface without an end does not close, so its
    /// boundary is not stated in full.
    #[test]
    fn a_face_without_a_loop_makes_a_solid_only_where_it_closes_in_itself() {
        let center = Point3::new(1.0, 2.0, 3.0);
        let (axis, reference) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
        let plane = PlaneSurface::try_new(center, axis, reference).unwrap();
        let cylinder = CylinderSurface::try_new(center, axis, reference, 2.0).unwrap();
        let sphere = SphereSurface::try_new(center, axis, reference, 2.0).unwrap();
        let torus = TorusSurface::try_new(center, axis, reference, 5.0, 2.0).unwrap();
        for (surface, single, double) in [
            (
                SolvedSurfaceGeometry::Plane(plane),
                BodyKind::Sheet,
                BodyKind::Sheet,
            ),
            (
                SolvedSurfaceGeometry::Cylinder(cylinder),
                BodyKind::Sheet,
                BodyKind::Sheet,
            ),
            (
                SolvedSurfaceGeometry::Sphere(sphere),
                BodyKind::Solid,
                BodyKind::Sheet,
            ),
            (
                SolvedSurfaceGeometry::Torus(torus),
                BodyKind::Solid,
                BodyKind::Sheet,
            ),
        ] {
            let mut one = unit_cube().expect("the example builds").geometry;
            let surface = SurfaceGeometry::Solved(surface);
            one.faces.truncate(1);
            one.faces[0].loops = FaceLoops::unspecified_on(Vec::new(), Some(&surface)).0;
            one.loops.clear();
            one.coedges.clear();
            assert_eq!(kind(&one, false, ""), single, "{surface:?}");
            assert_eq!(kind(&one, true, ""), double, "{surface:?}");
        }
    }

    /// The one face of a body, bounded by one ring over one edge.
    fn face_over_one_edge() -> Topology {
        let mut one = unit_cube().expect("the example builds").geometry;
        one.faces.truncate(1);
        let loop_id = one.faces[0].loops.stated().next().unwrap().clone();
        one.faces[0].loops = FaceLoops::unspecified(vec![loop_id.clone()]);
        one.loops.retain(|lp| lp.id == loop_id);
        let coedge_id = one.loops[0].coedges()[0].clone();
        one.coedges.retain(|coedge| coedge.id == coedge_id);
        one.loops[0].boundary = LoopBoundary::Ring(LoopRing::single(coedge_id));
        one
    }

    #[test]
    fn a_closed_shell_beside_an_open_one_makes_a_general_body() {
        let mut two = unit_cube().expect("the example builds").geometry;
        let open = face_over_one_edge();
        let mut shell = two.shells[0].clone();
        shell.id = ShellId::mint("test:open:shell#0").unwrap();
        two.regions[0].push_shell(shell.id.clone());
        let mut face = open.faces[0].clone();
        face.id = FaceId::mint("test:open:face#0").unwrap();
        face.shell = shell.id.clone();
        let mut loop_ = open.loops[0].clone();
        loop_.id = LoopId::mint("test:open:loop#0").unwrap();
        loop_.face = face.id.clone();
        let mut coedge = open.coedges[0].clone();
        coedge.id = CoedgeId::mint("test:open:coedge#0").unwrap();
        coedge.edge = EdgeId::mint("test:open:edge#0").unwrap();
        coedge.owner_loop = loop_.id.clone();
        loop_.boundary = LoopBoundary::Ring(LoopRing::single(coedge.id.clone()));
        face.loops = FaceLoops::unspecified(vec![loop_.id.clone()]);
        two.shells.push(shell);
        two.faces.push(face);
        two.loops.push(loop_);
        two.coedges.push(coedge);
        assert_eq!(kind(&two, false, ""), BodyKind::General);
    }

    #[test]
    fn point_boundaries_close_only_whole_spheres_and_tori() {
        let mut one = face_over_one_edge();
        let loop_id = one.loops[0].id.clone();
        let collapsed = one.coedges[0].edge.to_string();
        let center = Point3::new(0.0, 0.0, 0.0);
        let (axis, reference) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
        for (surface, expected) in [
            (
                SolvedSurfaceGeometry::Sphere(
                    SphereSurface::try_new(center, axis, reference, 2.0).unwrap(),
                ),
                BodyKind::Solid,
            ),
            (
                SolvedSurfaceGeometry::Torus(
                    TorusSurface::try_new(center, axis, reference, 5.0, 2.0).unwrap(),
                ),
                BodyKind::Solid,
            ),
            (
                SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(center, axis, reference).unwrap(),
                ),
                BodyKind::Sheet,
            ),
        ] {
            one.surfaces = vec![Surface::new(
                one.faces[0].surface.clone(),
                SurfaceGeometry::Solved(surface),
            )];
            assert_eq!(kind(&one, false, &collapsed), expected);
            assert_eq!(kind(&one, true, &collapsed), BodyKind::Sheet);
            assert_eq!(kind(&one, false, ""), BodyKind::Sheet);
            let mut incomplete = one.clone();
            incomplete.coedges.clear();
            assert_eq!(kind(&incomplete, false, &collapsed), BodyKind::Sheet);
            incomplete = one.clone();
            incomplete.faces[0].loops = FaceLoops::PartialUnspecified {
                loops: vec![loop_id.clone()],
            };
            assert_eq!(kind(&incomplete, false, &collapsed), BodyKind::Sheet);
        }
    }

    #[test]
    fn a_sphere_bounded_by_a_point_does_not_close_an_open_shell_beside_it() {
        let cube = unit_cube().expect("the example builds").geometry;
        let mut sphere = face_over_one_edge();
        let center = Point3::new(0.0, 0.0, 9.0);
        let (axis, reference) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
        let collapsed = EdgeId::mint("test:pole:edge#0").unwrap();
        let surface = SurfaceId::mint("test:pole:surface#0").unwrap();
        let loop_id = LoopId::mint("test:pole:loop#0").unwrap();
        let face = FaceId::mint("test:pole:face#0").unwrap();
        let coedge = CoedgeId::mint("test:pole:coedge#0").unwrap();
        sphere.coedges[0].id = coedge.clone();
        sphere.coedges[0].edge = collapsed.clone();
        sphere.coedges[0].owner_loop = loop_id.clone();
        sphere.loops[0].id = loop_id.clone();
        sphere.loops[0].face = face.clone();
        sphere.loops[0].boundary = LoopBoundary::Ring(LoopRing::single(coedge));
        sphere.faces[0].id = face;
        sphere.faces[0].surface = surface.clone();
        sphere.faces[0].loops = FaceLoops::unspecified(vec![loop_id]);
        let carrier = Surface::new(
            surface,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(center, axis, reference, 2.0).unwrap(),
            )),
        );

        let mut beside = cube;
        beside.faces.push(sphere.faces[0].clone());
        beside.surfaces.push(carrier);
        beside.loops.push(sphere.loops[0].clone());
        beside.coedges.push(sphere.coedges[0].clone());
        assert_eq!(kind(&beside, false, collapsed.as_str()), BodyKind::Solid);

        let missing = beside.faces.remove(0);
        beside.loops.retain(|lp| lp.face != missing.id);
        let kept: Vec<_> = beside.loops.iter().map(|lp| lp.id.clone()).collect();
        (beside.coedges).retain(|coedge| kept.contains(&coedge.owner_loop));
        assert_eq!(kind(&beside, false, collapsed.as_str()), BodyKind::Sheet);

        beside.faces.drain(1..beside.faces.len() - 1);
        beside.faces[0].loops = FaceLoops::PartialUnspecified { loops: Vec::new() };
        beside.loops = sphere.loops;
        beside.coedges = sphere.coedges;
        assert_eq!(kind(&beside, false, collapsed.as_str()), BodyKind::Sheet);
        beside.faces.remove(0);
        assert_eq!(kind(&beside, false, collapsed.as_str()), BodyKind::Solid);
    }

    fn closes(uses: &[(&str, Sense)]) -> Option<bool> {
        let mut balance = EdgeBalance::default();
        for (edge, sense) in uses {
            balance.add(*edge, *sense);
        }
        balance.closes()
    }

    #[test]
    fn faces_close_where_each_edge_is_used_as_often_each_way() {
        let touching = [
            ("shared", Forward),
            ("shared", Reversed),
            ("touching", Forward),
            ("touching", Reversed),
            ("touching", Forward),
            ("touching", Reversed),
        ];
        assert_eq!(closes(&touching), Some(true));
        assert_eq!(closes(&touching[..5]), Some(false));
        assert_eq!(closes(&[("edge", Forward), ("edge", Forward)]), Some(false));
        assert_eq!(closes(&[("edge", Reversed)]), Some(false));
        assert_eq!(closes(&[]), None);
    }
}
