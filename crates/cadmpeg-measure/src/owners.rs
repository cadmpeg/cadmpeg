// SPDX-License-Identifier: Apache-2.0
//! Lookups by ID and the ownership maps between topology entities.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition as Definition;
use cadmpeg_ir::geometry::{Curve, ProceduralSurface, Surface};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{BodyId, ShellId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::queries::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::topology::owners::BodyOwners;
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Shell, Vertex};
use cadmpeg_ir::CadIr;

use crate::checked_fit::CheckedFit;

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

pub(crate) struct Owners<'a, 'ir> {
    pub(crate) ir: &'ir CadIr,
    pub(crate) index: IndexRef<'a, 'ir>,
    inner: std::sync::Arc<OwnerIndex<'ir>>,
    pub(crate) sampled: Option<&'ir BTreeMap<String, CheckedFit>>,
}
impl<'ir> std::ops::Deref for Owners<'_, 'ir> {
    type Target = OwnerIndex<'ir>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
#[derive(Default)]
pub(crate) struct OwnerIndex<'ir> {
    pub(crate) body_owners: BodyOwners<'ir>,
    pub(crate) surface_faces: crate::FastMap<&'ir str, Vec<&'ir Face>>,
    edge_coedges: HashMap<&'ir str, Vec<&'ir Coedge>, FastBuildHasher>,
    body_edges: BTreeMap<&'ir str, Vec<&'ir str>>,
    edge_owner: HashMap<&'ir str, &'ir str, FastBuildHasher>,
    body_vertices: BTreeMap<&'ir str, Vec<&'ir str>>,
    body_faces: BTreeMap<&'ir str, Vec<&'ir str>>,
}

impl<'a, 'ir> Owners<'a, 'ir> {
    pub(crate) fn with_samples<'s>(
        &'s self,
        sampled: &'s BTreeMap<String, CheckedFit>,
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
            body_owners: geometry.body_owners(),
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
        let body_index = BodyIndex::new(geometry);
        for shell in &geometry.shells {
            let Some(body) = maps.body_owners.of_shell(&shell.id).map(BodyId::as_str) else {
                continue;
            };
            let mut faces = Vec::new();
            let mut edges = Vec::new();
            let mut vertices = Vec::new();
            body_index.walk(UsedRecord::Shell(&shell.id), |record| match record {
                UsedRecord::Face(id) => {
                    faces.push(id.as_str());
                    true
                }
                UsedRecord::Edge(id) => {
                    edges.push(id.as_str());
                    true
                }
                UsedRecord::Vertex(id) => {
                    vertices.push(id.as_str());
                    false
                }
                UsedRecord::Coedge(_) | UsedRecord::Loop(_) | UsedRecord::Shell(_) => true,
                _ => false,
            });
            for (lists, found) in [
                (&mut maps.body_faces, faces),
                (&mut maps.body_edges, edges),
                (&mut maps.body_vertices, vertices),
            ] {
                if let Some(list) = lists.get_mut(body) {
                    list.extend(found);
                }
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

    pub(crate) fn stated_shell_faces(&self, shell: &ShellId) -> &[&'ir Face] {
        self.index.child_lists().stated_shell_faces(shell)
    }

    /// The shells of each region of `body`, the exterior first, where the
    /// body states every region, shell, face and loop; `None` under a mark or
    /// a partial face, where no volume or closure is stated (§5.6, Unstated
    /// children).
    pub(crate) fn complete_body_shells(&self, body: &BodyId) -> Option<Vec<&'ir [ShellId]>> {
        self.index.child_lists().complete_body_shells(body)
    }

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

    /// Whether `curve` is measured on a cache that nothing bounds: its
    /// construction is not exact and states no fit tolerance.
    pub(crate) fn curve_cache_unbounded(&self, curve: &str) -> bool {
        let Some(cadmpeg_ir::geometry::CurveGeometry::Procedural {
            construction,
            cache: Some(_),
        }) = self.curve(curve).map(|curve| &curve.geometry)
        else {
            return false;
        };
        self.index
            .procedural_curves(construction.as_str(), StandardIndex)
            .is_some_and(|procedural| {
                procedural.cache_fit_tolerance().is_none()
                    && !matches!(
                        procedural.definition(),
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Exact {
                            ..
                        }
                    )
            })
    }

    /// The curves that the carrier of `surface` reads: the spine of a blend and
    /// of its zero-radius supports and the directrix of a sweep, through
    /// offsets and curve bounds.
    pub(crate) fn surface_curves(&self, surface: &str, into: &mut BTreeSet<&'ir str>) {
        let mut pending = vec![self.surface(surface)];
        let mut seen = BTreeSet::new();
        while let Some(next) = pending.pop() {
            let Some(surface) = next else { continue };
            if !seen.insert(surface.id.as_str()) {
                continue;
            }
            let cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } =
                &surface.geometry
            else {
                continue;
            };
            let Some(definition) = self
                .procedural_surface(construction.as_str())
                .map(ProceduralSurface::definition)
            else {
                continue;
            };
            let curve = match definition {
                Definition::Blend(blend) => {
                    pending.extend(
                        blend
                            .supports()
                            .iter()
                            .flatten()
                            .map(|support| self.surface(support.surface.as_str())),
                    );
                    blend.spine().as_ref()
                }
                Definition::LinearSweep(sweep) => Some(sweep.directrix()),
                Definition::Extrusion(extrusion) => Some(extrusion.directrix()),
                Definition::AxisRevolution(revolution) => Some(revolution.directrix()),
                Definition::CurveBounded { support, .. } => {
                    pending.push(self.surface(support.as_str()));
                    None
                }
                _ => {
                    pending.push(
                        definition
                            .uniform_offset()
                            .and_then(|(support, _)| self.surface(support.as_str())),
                    );
                    None
                }
            };
            if let Some(curve) = curve.and_then(|curve| self.curve(curve.as_str())) {
                into.insert(curve.id.as_str());
            }
        }
    }

    pub(crate) fn vertex_position(&self, id: &str) -> Option<Point3> {
        let vertex = self.vertex(id)?;
        self.index
            .points(vertex.point.as_str(), StandardIndex)
            .map(|point| point.position().get())
    }

    pub(crate) fn face_body(&self, face: &Face) -> Option<&'ir str> {
        let body = self.body_owners.of_face(face)?;
        Some(self.body(body.as_str())?.id.as_str())
    }

    pub(crate) fn coedge_face(&self, coedge: &Coedge) -> Option<&'ir str> {
        let owner = self.loop_(coedge.owner_loop.as_str())?;
        Some(self.face(owner.face.as_str())?.id.as_str())
    }

    pub(crate) fn oriented_ends(&self, coedge: &'ir Coedge) -> (&'ir str, &'ir str) {
        let Some(edge) = self.edge(coedge.edge.as_str()) else {
            return (coedge.id.as_str(), coedge.edge.as_str());
        };
        let Some(ends) = &edge.ends else {
            return (edge.id.as_str(), edge.id.as_str());
        };
        let (start, end) = ends.along(coedge.sense);
        (start.as_str(), end.as_str())
    }

    pub(crate) fn edge_coedges(&self, edge: &str) -> &[&'ir Coedge] {
        self.edge_coedges.get(edge).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn is_seam_edge(&self, edge: &str) -> bool {
        let coedges = self.edge_coedges(edge);
        let Some((first, rest)) = coedges.split_first() else {
            return false;
        };
        if rest.is_empty() {
            return false;
        }
        let Some(face) = self.coedge_face(first) else {
            return false;
        };
        rest.iter()
            .all(|coedge| self.coedge_face(coedge) == Some(face))
    }

    pub(crate) fn edge_faces(&self, edge: &str) -> Vec<String> {
        let faces: BTreeSet<&str> = self
            .edge_coedges(edge)
            .iter()
            .filter_map(|coedge| self.coedge_face(coedge))
            .collect();
        faces.into_iter().map(str::to_owned).collect()
    }

    pub(crate) fn edge_body(&self, edge: &str) -> Option<&'ir str> {
        self.edge_owner.get(edge).copied()
    }

    pub(crate) fn face_edges<'b>(&'b self, face: &'b Face) -> impl Iterator<Item = &'ir str> + 'b {
        face.loops
            .stated()
            .filter_map(|loop_id| self.loop_(loop_id.as_str()))
            .flat_map(cadmpeg_ir::topology::Loop::coedges)
            .filter_map(|coedge| self.coedge(coedge.as_str()))
            .map(|coedge| coedge.edge.as_str())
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

    pub(crate) fn body_vertex_tolerance(&self, body: &str) -> Option<f64> {
        self.body_vertices
            .get(body)
            .into_iter()
            .flatten()
            .filter_map(|vertex| self.vertex(vertex)?.tolerance)
            .map(cadmpeg_ir::scalar::PositiveLength::get)
            .reduce(f64::max)
    }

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
