// SPDX-License-Identifier: Apache-2.0
//! Triangle meshes as boundary representation with one plane face per
//! triangle.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    derive_reference_direction, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

use crate::collect::collect;
use crate::mesh::{area_vector, unit_normal, Mesh};

/// One connected set of triangles.
struct Component {
    triangles: Vec<[u32; 3]>,
    closed: bool,
    volume: f64,
    low: [f64; 3],
    high: [f64; 3],
}

fn sides([a, b, c]: [u32; 3]) -> [[u32; 2]; 3] {
    [[a, b], [b, c], [c, a]]
}

fn key([from, to]: [u32; 2]) -> [u32; 2] {
    [from.min(to), from.max(to)]
}

/// Splits a mesh at its shared sides into connected sets, and turns the
/// triangles of each set into one direction.
fn components(mesh: &Mesh) -> Vec<Component> {
    let mut uses: HashMap<[u32; 2], Vec<usize>> = HashMap::with_capacity(mesh.triangles.len() * 2);
    for (at, triangle) in mesh.triangles.iter().enumerate() {
        for side in sides(*triangle) {
            uses.entry(key(side)).or_default().push(at);
        }
    }
    let mut triangles = mesh.triangles.clone();
    let mut seen = vec![false; triangles.len()];
    let mut found = Vec::new();
    for start in 0..triangles.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut pending = vec![start];
        let mut members = Vec::new();
        let mut closed = true;
        while let Some(at) = pending.pop() {
            members.push(at);
            for side in sides(triangles[at]) {
                let neighbours = &uses[&key(side)];
                if neighbours.len() != 2 {
                    closed = false;
                    continue;
                }
                let other = neighbours[usize::from(neighbours[0] == at)];
                let agrees = sides(triangles[other]).contains(&[side[1], side[0]]);
                if !seen[other] {
                    seen[other] = true;
                    if !agrees {
                        let [a, b, c] = triangles[other];
                        triangles[other] = [a, c, b];
                    }
                    pending.push(other);
                } else if !agrees {
                    closed = false;
                }
            }
        }
        members.sort_unstable();
        let mut component = Component {
            triangles: members.into_iter().map(|at| triangles[at]).collect(),
            closed,
            volume: 0.0,
            low: [f64::INFINITY; 3],
            high: [f64::NEG_INFINITY; 3],
        };
        for triangle in &component.triangles {
            let corners = mesh.corners(*triangle);
            let area = area_vector(corners);
            component.volume +=
                (corners[0].x * area[0] + corners[0].y * area[1] + corners[0].z * area[2]) / 6.0;
            for corner in corners {
                for (axis, value) in [corner.x, corner.y, corner.z].into_iter().enumerate() {
                    component.low[axis] = component.low[axis].min(value);
                    component.high[axis] = component.high[axis].max(value);
                }
            }
        }
        found.push(component);
    }
    found
}

fn encloses(outer: &Component, inner: &Component) -> bool {
    (0..3).all(|axis| outer.low[axis] <= inner.low[axis] && outer.high[axis] >= inner.high[axis])
}

/// The bodies of a mesh: each closed set with the cavities inside it, and
/// each open set alone.
fn bodies(components: Vec<Component>) -> Vec<(BodyKind, Vec<Component>)> {
    let (closed, open): (Vec<_>, Vec<_>) = components
        .into_iter()
        .partition(|component| component.closed && component.volume != 0.0);
    let (outer, inner): (Vec<_>, Vec<_>) = closed
        .into_iter()
        .partition(|component| component.volume > 0.0);
    let mut bodies: Vec<(BodyKind, Vec<Component>)> = outer
        .into_iter()
        .map(|component| (BodyKind::Solid, vec![component]))
        .collect();
    for mut component in inner {
        let host = bodies
            .iter_mut()
            .filter(|(_, shells)| encloses(&shells[0], &component))
            .min_by(|(_, a), (_, b)| a[0].volume.total_cmp(&b[0].volume));
        if let Some((_, shells)) = host {
            shells.push(component);
        } else {
            for triangle in &mut component.triangles {
                triangle.swap(1, 2);
            }
            component.volume = -component.volume;
            bodies.push((BodyKind::Solid, vec![component]));
        }
    }
    bodies.extend(
        open.into_iter()
            .map(|component| (BodyKind::Sheet, vec![component])),
    );
    bodies
}

fn refused(message: impl std::fmt::Display) -> CodecError {
    CodecError::InvalidInput(format!("a mesh facet has no exact form: {message}"))
}

#[derive(Default)]
struct Counters {
    vertex: usize,
    edge: usize,
    face: usize,
    shell: usize,
    body: usize,
}

macro_rules! record {
    ($type:ident, $kind:literal, $key:expr) => {
        $type::compose(
            &cadmpeg_ir::identity_namespace!("mesh", "facet", $kind),
            $key,
        )
    };
}

struct Builder<'a> {
    ir: &'a mut CadIr,
    counters: Counters,
}

impl Builder<'_> {
    fn vertex(&mut self, position: Point3) -> Result<VertexId, CodecError> {
        let at = self.counters.vertex;
        self.counters.vertex += 1;
        let point = record!(PointId, "point", at);
        self.ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(position).ok_or_else(|| refused(Point::NON_FINITE_POSITION))?,
            None,
        ));
        let id = record!(VertexId, "vertex", at);
        self.ir.geometry.vertices.push(Vertex {
            id: id.clone(),
            point,
            tolerance: None,
        });
        Ok(id)
    }

    fn edge(&mut self, ends: [(&VertexId, Point3); 2]) -> Result<EdgeId, CodecError> {
        let at = self.counters.edge;
        self.counters.edge += 1;
        let [(from, a), (to, b)] = ends;
        let along = Vector3::new(b.x - a.x, b.y - a.y, b.z - a.z);
        let length = along.norm();
        let unit = Vector3::new(along.x / length, along.y / length, along.z / length);
        let curve = record!(CurveId, "curve", at);
        self.ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(a, unit).map_err(refused)?,
            )),
            source_object: None,
        });
        let id = record!(EdgeId, "edge", at);
        self.ir.geometry.edges.push(Edge {
            id: id.clone(),
            carrier: EdgeCarrier::new(Some(curve), Some([0.0, length])).map_err(refused)?,
            ends: Some(EdgeEnds::new(from.clone(), to.clone())),
            tolerance: None,
        });
        Ok(id)
    }

    fn face(
        &mut self,
        shell: &ShellId,
        corners: [Point3; 3],
        edges: [(EdgeId, Sense); 3],
    ) -> Result<(), CodecError> {
        let at = self.counters.face;
        self.counters.face += 1;
        let [x, y, z] = unit_normal(corners);
        let normal = Vector3::new(x, y, z);
        let surface = record!(SurfaceId, "surface", at);
        self.ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(corners[0], normal, derive_reference_direction(normal))
                    .map_err(refused)?,
            )),
            source_object: None,
        });
        let face = record!(FaceId, "face", at);
        let ring = record!(LoopId, "loop", at);
        let mut uses = Vec::with_capacity(3);
        for (step, (edge, sense)) in edges.into_iter().enumerate() {
            let id = record!(CoedgeId, "coedge", at * 3 + step);
            uses.push(id.clone());
            self.ir.geometry.coedges.push(Coedge {
                id: id.clone(),
                owner_loop: ring.clone(),
                edge,
                radial_next: id,
                sense,
                pcurves: Vec::new(),
                use_curve: None,
            });
        }
        self.ir.geometry.loops.push(Loop {
            id: ring.clone(),
            face: face.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(uses, Vec::new()).map_err(refused)?),
        });
        self.ir.geometry.faces.push(Face {
            id: face,
            shell: shell.clone(),
            surface,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(vec![ring]),
            name: None,
            color: None,
            tolerance: None,
        });
        Ok(())
    }

    fn body(
        &mut self,
        mesh: &Mesh,
        kind: BodyKind,
        shells: &[Component],
    ) -> Result<BodyId, CodecError> {
        let at = self.counters.body;
        self.counters.body += 1;
        let id = record!(BodyId, "body", at);
        let region = record!(RegionId, "region", at);
        let mut shell_ids = Vec::new();
        for component in shells {
            let shell = record!(ShellId, "shell", self.counters.shell);
            self.counters.shell += 1;
            let mut vertices: BTreeMap<u32, VertexId> = BTreeMap::new();
            let mut edges: BTreeMap<[u32; 2], EdgeId> = BTreeMap::new();
            for triangle in &component.triangles {
                for corner in triangle {
                    if !vertices.contains_key(corner) {
                        let vertex = self.vertex(mesh.positions[index_from_u32(*corner)])?;
                        vertices.insert(*corner, vertex);
                    }
                }
                let mut uses = Vec::with_capacity(3);
                for side in sides(*triangle) {
                    let stored = key(side);
                    let edge = if let Some(edge) = edges.get(&stored) {
                        edge.clone()
                    } else {
                        let edge = self.edge(stored.map(|corner| {
                            (&vertices[&corner], mesh.positions[index_from_u32(corner)])
                        }))?;
                        edges.insert(stored, edge.clone());
                        edge
                    };
                    uses.push((
                        edge,
                        if stored == side {
                            Sense::Forward
                        } else {
                            Sense::Reversed
                        },
                    ));
                }
                let uses = uses.try_into().map_err(|_| refused("three sides"))?;
                self.face(&shell, mesh.corners(*triangle), uses)?;
            }
            self.ir
                .geometry
                .shells
                .push(Shell::new(shell.clone(), region.clone()));
            shell_ids.push(shell);
        }
        self.ir
            .geometry
            .regions
            .push(Region::new(region, id.clone(), shell_ids));
        self.ir.geometry.bodies.push(Body {
            unstated: None,
            id: id.clone(),
            kind,
            transform: None,
            name: mesh.name.clone(),
            color: None,
            visible: None,
        });
        Ok(id)
    }
}

/// States the meshes of `ir` as boundary representation: one plane face per
/// triangle, a solid for each closed mesh, and a sheet for each open one.
///
/// The result holds one root definition that owns the bodies, and no mesh. A
/// document whose root definition is absent, or which shows no mesh, is
/// returned unchanged.
pub fn faceted(ctx: &DecodeContext<'_>, ir: CadIr) -> Result<CadIr, CodecError> {
    let meshes = collect(ctx, &ir)?.meshes;
    if meshes.is_empty()
        || !ir
            .model
            .product_definitions
            .iter()
            .any(ProductDefinition::is_root)
    {
        return Ok(ir);
    }
    let mut ir = ir;
    ir.model.tessellations.clear();
    let mut builder = Builder {
        ir: &mut ir,
        counters: Counters::default(),
    };
    let mut owned = Vec::new();
    for mut mesh in meshes {
        mesh.triangles = std::mem::take(&mut mesh.triangles)
            .into_iter()
            .filter(|triangle| unit_normal(mesh.corners(*triangle)) != [0.0; 3])
            .collect();
        ctx.charge_entities(u64_from_index(mesh.triangles.len()), "mesh facet")?;
        for (kind, shells) in bodies(components(&mesh)) {
            owned.push(builder.body(&mesh, kind, &shells)?);
        }
    }
    radial_rings::link(&mut ir.geometry.coedges);
    if let Some(root) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    {
        root.bodies.extend(owned);
    }
    ir.finalize();
    Ok(ir)
}
