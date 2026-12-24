// SPDX-License-Identifier: Apache-2.0
//! Lookups by ID and the ownership maps between topology entities.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{Curve, ProceduralSurface, Surface};
use cadmpeg_ir::ids::{BodyId, ShellId};
use cadmpeg_ir::index::{FastBuildHasher, ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Region, Sense, Shell, Vertex};
use cadmpeg_ir::CadIr;

/// Borrowed or owned [`ModelIndex`] for one document's topology and carriers.
pub(crate) enum IndexRef<'a, 'ir> {
    Owned(Box<ModelIndex<'ir>>),
    Borrowed(&'a ModelIndex<'ir>),
}

impl<'ir> std::ops::Deref for IndexRef<'_, 'ir> {
    type Target = ModelIndex<'ir>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Owned(index) => index,
            Self::Borrowed(index) => index,
        }
    }
}

/// Lookups of one document's topology and carriers.
pub(crate) struct Owners<'a, 'ir> {
    pub(crate) ir: &'ir CadIr,
    pub(crate) index: IndexRef<'a, 'ir>,
    inner: std::sync::Arc<OwnerIndex<'ir>>,
    pub(crate) sampled:
        Option<&'ir BTreeMap<String, (cadmpeg_ir::geometry::SolvedSurfaceGeometry, f64)>>,
}
impl<'ir> std::ops::Deref for Owners<'_, 'ir> {
    type Target = OwnerIndex<'ir>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
#[derive(Default)]
pub(crate) struct OwnerIndex<'ir> {
    pub(crate) surface_faces: crate::FastMap<&'ir str, Vec<&'ir Face>>,
    /// Coedges of each edge, in coedge arena order.
    edge_coedges: HashMap<&'ir str, Vec<&'ir Coedge>, FastBuildHasher>,
    /// Edges of each body, sorted.
    body_edges: BTreeMap<&'ir str, Vec<&'ir str>>,
    /// The first body in ID order that owns each edge.
    edge_owner: HashMap<&'ir str, &'ir str, FastBuildHasher>,
    /// Vertices of each body, sorted.
    body_vertices: BTreeMap<&'ir str, Vec<&'ir str>>,
    /// Faces of each body, sorted.
    body_faces: BTreeMap<&'ir str, Vec<&'ir str>>,
}

impl<'a, 'ir> Owners<'a, 'ir> {
    pub(crate) fn with_samples<'s>(
        &'s self,
        sampled: &'s BTreeMap<String, (cadmpeg_ir::geometry::SolvedSurfaceGeometry, f64)>,
    ) -> Owners<'s, 's> {
        Owners {
            ir: self.ir,
            index: IndexRef::Owned(Box::new(ModelIndex::new_model_only(self.ir))),
            inner: self.inner.clone(),
            sampled: Some(sampled),
        }
    }

    pub(crate) fn new(ir: &'ir CadIr) -> Self {
        Self::build(
            ir,
            IndexRef::Owned(Box::new(ModelIndex::new_model_only(ir))),
        )
    }

    pub(crate) fn with_index(ir: &'ir CadIr, index: &'a ModelIndex<'ir>) -> Self {
        Self::build(ir, IndexRef::Borrowed(index))
    }

    fn build(ir: &'ir CadIr, index: IndexRef<'a, 'ir>) -> Self {
        let geometry = &ir.geometry;
        let mut owners = Self {
            ir,
            index,
            sampled: None,
            inner: std::sync::Arc::default(),
        };
        let mut maps = OwnerIndex {
            surface_faces: crate::fast_map(),
            edge_coedges: HashMap::with_capacity_and_hasher(
                geometry.edges.len(),
                FastBuildHasher::default(),
            ),
            body_edges: BTreeMap::new(),
            edge_owner: HashMap::with_capacity_and_hasher(
                geometry.edges.len(),
                FastBuildHasher::default(),
            ),
            body_vertices: BTreeMap::new(),
            body_faces: BTreeMap::new(),
        };
        for face in &geometry.faces {
            maps.surface_faces
                .entry(face.surface.as_str())
                .or_default()
                .push(face);
        }
        for coedge in &geometry.coedges {
            maps.edge_coedges
                .entry(coedge.edge.as_str())
                .or_default()
                .push(coedge);
        }
        for body in &geometry.bodies {
            let id = body.id.as_str();
            maps.body_edges.insert(id, Vec::new());
            maps.body_vertices.insert(id, Vec::new());
            maps.body_faces.insert(id, Vec::new());
        }
        for shell in &geometry.shells {
            let Some(body) = owners.shell_body(shell.id.as_str()) else {
                continue;
            };
            let mut shell_edges = Vec::new();
            let mut shell_faces = Vec::new();
            let mut shell_vertices = Vec::new();
            for face in owners.stated_shell_faces(&shell.id) {
                shell_faces.push(face.id.as_str());
                for loop_id in face.loops.stated() {
                    let Some(face_loop) = owners.loop_(loop_id.as_str()) else {
                        continue;
                    };
                    shell_vertices
                        .extend(face_loop.vertices().map(cadmpeg_ir::ids::VertexId::as_str));
                    for coedge in face_loop.coedges() {
                        let Some(coedge) = owners.coedge(coedge.as_str()) else {
                            continue;
                        };
                        shell_edges.push(coedge.edge.as_str());
                    }
                }
            }
            shell_edges.extend(shell.wire_edges().map(cadmpeg_ir::ids::EdgeId::as_str));
            shell_vertices.extend(shell.free_vertices().map(cadmpeg_ir::ids::VertexId::as_str));
            for &edge_id in &shell_edges {
                if let Some(edge) = owners.edge(edge_id) {
                    shell_vertices.extend(edge.vertices().map(cadmpeg_ir::ids::VertexId::as_str));
                }
            }
            if let Some(list) = maps.body_faces.get_mut(body) {
                list.extend(shell_faces);
            }
            if let Some(list) = maps.body_edges.get_mut(body) {
                list.extend(shell_edges);
            }
            if let Some(list) = maps.body_vertices.get_mut(body) {
                list.extend(shell_vertices);
            }
        }
        for list in maps.body_faces.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        for list in maps.body_edges.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        for list in maps.body_vertices.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        for (body, edges) in &maps.body_edges {
            for edge in edges {
                maps.edge_owner.entry(*edge).or_insert(*body);
            }
        }
        owners.inner = std::sync::Arc::new(maps);
        owners
    }

    pub(crate) fn body(&self, id: &str) -> Option<&'ir Body> {
        self.index.bodies(id, StandardIndex)
    }

    pub(crate) fn region(&self, id: &str) -> Option<&'ir Region> {
        self.index.regions(id, StandardIndex)
    }

    pub(crate) fn shell(&self, id: &str) -> Option<&'ir Shell> {
        self.index.shells(id, StandardIndex)
    }

    pub(crate) fn face(&self, id: &str) -> Option<&'ir Face> {
        self.index.faces(id, StandardIndex)
    }

    pub(crate) fn loop_(&self, id: &str) -> Option<&'ir Loop> {
        self.index.loops(id, StandardIndex)
    }

    pub(crate) fn coedge(&self, id: &str) -> Option<&'ir Coedge> {
        self.index.coedges(id, StandardIndex)
    }

    pub(crate) fn edge(&self, id: &str) -> Option<&'ir Edge> {
        self.index.edges(id, StandardIndex)
    }

    pub(crate) fn vertex(&self, id: &str) -> Option<&'ir Vertex> {
        self.index.vertices(id, StandardIndex)
    }

    pub(crate) fn surface(&self, id: &str) -> Option<&'ir Surface> {
        self.index.surfaces(id, StandardIndex)
    }

    pub(crate) fn curve(&self, id: &str) -> Option<&'ir Curve> {
        self.index.curves(id, StandardIndex)
    }

    pub(crate) fn pcurve(&self, id: &str) -> Option<&'ir Pcurve> {
        self.index.pcurves(id, StandardIndex)
    }

    pub(crate) fn procedural_surface(&self, id: &str) -> Option<&'ir ProceduralSurface> {
        self.index.procedural_surfaces(id, StandardIndex)
    }

    /// Every face whose shell is `shell`, in arena order.
    pub(crate) fn stated_shell_faces(&self, shell: &ShellId) -> &[&'ir Face] {
        self.index.child_lists().stated_shell_faces(shell)
    }

    /// The shells of each region of `body`, the exterior first, where the
    /// body states every region, shell, face and loop; `None` under a mark or
    /// a partial face, where no volume or closure is stated (§5.6, Unstated
    /// children).
    pub(crate) fn complete_body_shells(&self, body: &BodyId) -> Option<Vec<&'ir [ShellId]>> {
        let children = self.index.child_lists();
        children
            .complete_body_regions(body)?
            .iter()
            .map(|region| children.complete_shells(region))
            .collect()
    }

    /// The fit tolerance a procedural curve's solved cache states.
    pub(crate) fn curve_cache_fit(&self, curve: &Curve) -> Option<f64> {
        let cadmpeg_ir::geometry::CurveGeometry::Procedural {
            construction,
            cache: Some(_),
        } = &curve.geometry
        else {
            return None;
        };
        self.index
            .procedural_curves(construction.as_str(), StandardIndex)
            .and_then(cadmpeg_ir::geometry::ProceduralCurve::cache_fit_tolerance)
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
    }

    /// The body-local position of a vertex.
    pub(crate) fn vertex_position(&self, id: &str) -> Option<Point3> {
        let vertex = self.vertex(id)?;
        self.index
            .points(vertex.point.as_str(), StandardIndex)
            .map(|point| point.position().get())
    }

    /// The body that owns a shell.
    pub(crate) fn shell_body(&self, shell: &str) -> Option<&'ir str> {
        let shell = self.shell(shell)?;
        let region = self.region(shell.region.as_str())?;
        Some(self.body(region.body.as_str())?.id.as_str())
    }

    /// The body that owns a face.
    pub(crate) fn face_body(&self, face: &Face) -> Option<&'ir str> {
        self.shell_body(face.shell.as_str())
    }

    /// The face that owns a coedge.
    pub(crate) fn coedge_face(&self, coedge: &Coedge) -> Option<&'ir str> {
        let owner = self.loop_(coedge.owner_loop.as_str())?;
        Some(self.face(owner.face.as_str())?.id.as_str())
    }

    /// The vertices a coedge starts and ends at, in traversal direction. An
    /// edge with no vertex starts and ends at its own identity.
    pub(crate) fn oriented_ends(&self, coedge: &'ir Coedge) -> (&'ir str, &'ir str) {
        let Some(edge) = self.edge(coedge.edge.as_str()) else {
            return (coedge.id.as_str(), coedge.edge.as_str());
        };
        let Some(ends) = &edge.ends else {
            return (edge.id.as_str(), edge.id.as_str());
        };
        match coedge.sense {
            Sense::Forward => (ends.start.as_str(), ends.end.as_str()),
            Sense::Reversed => (ends.end.as_str(), ends.start.as_str()),
        }
    }

    /// The coedges of an edge.
    pub(crate) fn edge_coedges(&self, edge: &str) -> &[&'ir Coedge] {
        self.edge_coedges.get(edge).map_or(&[], Vec::as_slice)
    }

    /// The faces that use an edge, sorted and distinct.
    pub(crate) fn edge_faces(&self, edge: &str) -> Vec<String> {
        let faces: BTreeSet<&str> = self
            .edge_coedges(edge)
            .iter()
            .filter_map(|coedge| self.coedge_face(coedge))
            .collect();
        faces.into_iter().map(str::to_owned).collect()
    }

    /// The body an edge belongs to, the first in ID order.
    pub(crate) fn edge_body(&self, edge: &str) -> Option<&'ir str> {
        self.edge_owner.get(edge).copied()
    }

    pub(crate) fn body_faces(&self, body: &str) -> impl Iterator<Item = &'ir str> + '_ {
        self.body_faces.get(body).into_iter().flatten().copied()
    }

    pub(crate) fn body_edges(&self, body: &str) -> impl Iterator<Item = &'ir str> + '_ {
        self.body_edges.get(body).into_iter().flatten().copied()
    }

    pub(crate) fn body_vertex_count(&self, body: &str) -> usize {
        self.body_vertices.get(body).map_or(0, Vec::len)
    }

    /// The largest stored tolerance of a body's vertices.
    pub(crate) fn body_vertex_tolerance(&self, body: &str) -> Option<f64> {
        self.body_vertices
            .get(body)
            .into_iter()
            .flatten()
            .filter_map(|vertex| self.vertex(vertex)?.tolerance)
            .map(cadmpeg_ir::scalar::PositiveLength::get)
            .reduce(f64::max)
    }

    /// The body-local positions of a body's vertices, in vertex ID order.
    pub(crate) fn body_vertex_points(&self, body: &str) -> Vec<Point3> {
        self.body_vertices
            .get(body)
            .into_iter()
            .flatten()
            .filter_map(|vertex| self.vertex_position(vertex))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ids::{BodyId, EdgeId, RegionId, ShellId};
    use cadmpeg_ir::topology::Shell;

    use super::Owners;
    use crate::test_support::builders::cuboid;

    /// An edge that two bodies own belongs to the body with the smaller ID,
    /// also when that body comes later in the arena.
    #[test]
    fn shared_edge_belongs_to_first_body_in_id_order() {
        let mut ir = cuboid([0.0; 3], [1.0; 3]);
        let later = BodyId::mint("test:model:body#0002").expect("body id");
        let first = BodyId::mint("test:model:body#0001").expect("body id");
        ir.geometry.bodies[0].id = later.clone();
        ir.geometry.regions[0].body = later.clone();

        let shell = ShellId::mint("test:model:shell#0001").expect("shell id");
        let region = RegionId::mint("test:model:region#0001").expect("region id");
        let edges: Vec<EdgeId> = ir
            .geometry
            .edges
            .iter()
            .map(|edge| edge.id.clone())
            .collect();
        ir.geometry.shells.push(Shell::with_members(
            shell.clone(),
            region.clone(),
            edges.clone(),
            Vec::new(),
        ));
        let mut first_region = ir.geometry.regions[0].clone();
        first_region.id = region;
        first_region.body = first.clone();
        first_region.set_shells(vec![shell]);
        ir.geometry.regions.push(first_region);
        let mut first_body = ir.geometry.bodies[0].clone();
        first_body.id = first.clone();
        ir.geometry.bodies.push(first_body);

        let owners = Owners::new(&ir);

        assert_eq!(owners.body_edges(later.as_str()).count(), edges.len());
        assert_eq!(owners.body_edges(first.as_str()).count(), edges.len());
        for edge in &edges {
            assert_eq!(owners.edge_body(edge.as_str()), Some(first.as_str()));
        }
        assert_eq!(owners.edge_body("test:model:edge#9999"), None);
    }
}
