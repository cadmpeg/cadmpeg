// SPDX-License-Identifier: Apache-2.0
//! Square sheet bodies and their display meshes.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{
    Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};

const SQUARE: [[f64; 2]; 4] = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];

/// A one-face sheet body on the plane at height `z`, bounded by a square.
pub(crate) fn add_sheet(ir: &mut CadIr, name: &str, z: f64) {
    let id = |kind: &str| format!("catia:test:{kind}#{name}");
    let corner = |kind: &str, index: usize| format!("catia:test:{kind}#{name}:{index}");
    let body = BodyId::mint(id("body")).expect("body");
    let region = RegionId::mint(id("region")).expect("region");
    let shell = ShellId::mint(id("shell")).expect("shell");
    let surface = SurfaceId::mint(id("surface")).expect("surface");
    let face = FaceId::mint(id("face")).expect("face");
    let ring = LoopId::mint(id("loop")).expect("loop");
    ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
        id: body.clone(),
        kind: cadmpeg_ir::topology::BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
        region.clone(),
        body,
        vec![shell.clone()],
    ));
    ir.geometry
        .shells
        .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: surface.clone(),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            ),
        ),
        source_object: None,
    });
    let vertex = |index| VertexId::mint(corner("vertex", index)).expect("vertex");
    let mut coedges = Vec::new();
    for (index, [x, y]) in SQUARE.into_iter().enumerate() {
        let point = PointId::mint(corner("point", index)).expect("point");
        let edge = EdgeId::mint(corner("edge", index)).expect("edge");
        let coedge = CoedgeId::mint(corner("coedge", index)).expect("coedge");
        ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
            point.clone(),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, y, z)).expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
            id: vertex(index),
            point,
            tolerance: None,
        });
        ir.geometry.edges.push(cadmpeg_ir::topology::Edge {
            id: edge.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::Free,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex(index),
                vertex((index + 1) % SQUARE.len()),
            )),
            tolerance: None,
        });
        ir.geometry.coedges.push(cadmpeg_ir::topology::Coedge {
            id: coedge.clone(),
            owner_loop: ring.clone(),
            edge,
            radial_next: coedge.clone(),
            sense: cadmpeg_ir::topology::Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
        coedges.push(coedge);
    }
    ir.geometry.loops.push(cadmpeg_ir::topology::Loop {
        id: ring.clone(),
        face: face.clone(),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).expect("ring"),
        ),
    });
    ir.geometry.faces.push(cadmpeg_ir::topology::Face {
        id: face,
        shell,
        surface,
        sense: cadmpeg_ir::topology::Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![ring]),
        name: None,
        color: None,
        tolerance: None,
    });
}

/// The square at height `z` with one inner point at height `inner`.
pub(crate) fn add_mesh(ir: &mut CadIr, z: f64, inner: f64) {
    add_mesh_turned(ir, z, inner, false);
}

/// The mesh of [`add_mesh`], with its triangles turned over when `reversed` is
/// set.
pub(crate) fn add_mesh_turned(ir: &mut CadIr, z: f64, inner: f64, reversed: bool) {
    let mut positions = SQUARE
        .iter()
        .map(|&[x, y]| Point3::new(x, y, z))
        .collect::<Vec<_>>();
    positions.push(Point3::new(5.0, 5.0, inner));
    let mut triangles = vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]];
    if reversed {
        for triangle in &mut triangles {
            triangle.reverse();
        }
    }
    let mesh = TessellationMesh::from_list_lanes(positions, triangles, None).expect("mesh");
    let id = TessellationId::mint(format!(
        "catia:test:tessellation#{}",
        ir.model.tessellations.len()
    ))
    .expect("id");
    ir.model.tessellations.push(
        Tessellation::new(id, mesh, Vec::new())
            .expect("tessellation")
            .with_of(Meshed::Unresolved)
            .with_triangle_groups(vec![TessellationTriangleGroup::new(
                Some("0".to_owned()),
                vec![0, 1, 2, 3],
            )])
            .expect("groups")
            .with_chordal_deflection(Some(0.2))
            .expect("deflection"),
    );
}
